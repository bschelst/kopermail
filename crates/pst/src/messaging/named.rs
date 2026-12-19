// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The named property map ([MS-PST] 2.4.7): property sets with a number or a name,
//! mapped to the ids 0x8000 and up that the store uses for them.

use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::le::{u16_at, u32_at};
use crate::ltp::{Properties, PropertyValue};

const GUID_STREAM: u16 = 0x0002;
const ENTRY_STREAM: u16 = 0x0003;
const STRING_STREAM: u16 = 0x0004;
/// PS_MAPI and PS_PUBLIC_STRINGS, bytes as stored
pub const PS_MAPI: [u8; 16] = [0x28, 0x03, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
pub const PS_PUBLIC_STRINGS: [u8; 16] = [0x29, 0x03, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// a named string is never this long in a sane file
const MAX_NAME: usize = 4096;
/// the index of an entry is 15 bits ([MS-PST] 2.4.7.1), more entries can not be
const MAX_ENTRIES: usize = 1 << 15;
/// names may be used twice, but all names together stay near the string stream
const NAME_SLACK: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyName {
    Id(u32),
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedProperty {
    /// the property id in the store, 0x8000 + index
    pub prop_id: u16,
    pub guid: [u8; 16],
    pub name: PropertyName,
}

#[derive(Debug, Clone, Default)]
pub struct NameMap {
    entries: Vec<NamedProperty>,
}

fn bytes_of(props: &Properties, id: u16) -> &[u8] {
    props.get(id).and_then(PropertyValue::as_bytes).unwrap_or(&[])
}

fn guid_of(guids: &[u8], w: u16) -> Result<[u8; 16]> {
    match w {
        0 => Ok([0; 16]),
        1 => Ok(PS_MAPI),
        2 => Ok(PS_PUBLIC_STRINGS),
        n => {
            let at = usize::from(n - 3) * 16;
            let g = guids.get(at..at + 16).ok_or(Error::Corrupt("named property guid"))?;
            let mut out = [0u8; 16];
            out.copy_from_slice(g);
            Ok(out)
        }
    }
}

fn name_at(strings: &[u8], at: usize) -> Result<String> {
    let len = u32_at(strings, at, "named property string")? as usize;
    if len > MAX_NAME || !len.is_multiple_of(2) {
        return Err(Error::Corrupt("named property string"));
    }
    let start = at.checked_add(4).ok_or(Error::Corrupt("named property string"))?;
    let b = strings.get(start..start + len).ok_or(Error::Corrupt("named property string"))?;
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    Ok(String::from_utf16_lossy(&units))
}

/// The string stream, each name read once per offset and all of them counted.
struct Names<'a> {
    strings: &'a [u8],
    seen: HashMap<usize, String>,
    total: usize,
}

impl Names<'_> {
    fn at(&mut self, at: usize) -> Result<String> {
        let name = match self.seen.get(&at) {
            Some(n) => n.clone(),
            None => {
                let n = name_at(self.strings, at)?;
                self.seen.insert(at, n.clone());
                n
            }
        };
        self.total += name.len();
        if self.total > self.strings.len().saturating_mul(2) + NAME_SLACK {
            return Err(Error::TooLarge("named property names"));
        }
        Ok(name)
    }
}

impl NameMap {
    pub(crate) fn read(props: &Properties) -> Result<NameMap> {
        let guids = bytes_of(props, GUID_STREAM);
        let entries = bytes_of(props, ENTRY_STREAM);
        let strings = bytes_of(props, STRING_STREAM);
        if entries.len() / 8 > MAX_ENTRIES {
            return Err(Error::TooLarge("named property entries"));
        }
        let mut names = Names { strings, seen: HashMap::new(), total: 0 };
        let mut out = Vec::with_capacity(entries.len() / 8);
        for e in entries.as_chunks::<8>().0 {
            let value = u32_at(e, 0, "nameid")?;
            let flags = u16_at(e, 4, "nameid")?;
            let index = u16_at(e, 6, "nameid")?;
            let name = if flags & 1 == 1 { PropertyName::Name(names.at(value as usize)?) } else { PropertyName::Id(value) };
            let prop_id = 0x8000u16.checked_add(index).ok_or(Error::Corrupt("nameid index"))?;
            out.push(NamedProperty { prop_id, guid: guid_of(guids, flags >> 1)?, name });
        }
        Ok(NameMap { entries: out })
    }

    pub fn entries(&self) -> &[NamedProperty] {
        &self.entries
    }

    /// The store id of a named property, if the store knows it.
    pub fn find(&self, guid: &[u8; 16], name: &PropertyName) -> Option<u16> {
        self.entries.iter().find(|e| &e.guid == guid && &e.name == name).map(|e| e.prop_id)
    }

    /// The name of a store id 0x8000 and up.
    pub fn name_of(&self, prop_id: u16) -> Option<&NamedProperty> {
        self.entries.iter().find(|e| e.prop_id == prop_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_number_and_string_names() {
        let mut p = Properties::default();
        let own = [9u8; 16];
        p.insert(GUID_STREAM, PropertyValue::Binary(own.to_vec()));
        let mut entries = Vec::new();
        entries.extend_from_slice(&0x8501u32.to_le_bytes());
        entries.extend_from_slice(&(3u16 << 1).to_le_bytes());
        entries.extend_from_slice(&0u16.to_le_bytes());
        entries.extend_from_slice(&0u32.to_le_bytes());
        entries.extend_from_slice(&((2u16 << 1) | 1).to_le_bytes());
        entries.extend_from_slice(&1u16.to_le_bytes());
        p.insert(ENTRY_STREAM, PropertyValue::Binary(entries));
        let mut s = 4u32.to_le_bytes().to_vec();
        s.extend_from_slice(&[b'h', 0, b'i', 0]);
        p.insert(STRING_STREAM, PropertyValue::Binary(s));
        let map = NameMap::read(&p).unwrap();
        assert_eq!(map.find(&own, &PropertyName::Id(0x8501)), Some(0x8000));
        assert_eq!(map.find(&PS_PUBLIC_STRINGS, &PropertyName::Name("hi".into())), Some(0x8001));
        assert!(map.name_of(0x8002).is_none());
    }

    #[test]
    fn broken_maps_error() {
        let mut p = Properties::default();
        p.insert(ENTRY_STREAM, PropertyValue::Binary(vec![0, 0, 0, 0, 7 << 1, 0, 0, 0]));
        assert!(NameMap::read(&p).is_err());
        let mut p = Properties::default();
        p.insert(ENTRY_STREAM, PropertyValue::Binary(vec![0xFF, 0xFF, 0, 0, 1, 0, 0, 0]));
        assert!(NameMap::read(&p).is_err());
    }

    #[test]
    fn too_many_entries_or_names_are_refused() {
        let mut p = Properties::default();
        p.insert(ENTRY_STREAM, PropertyValue::Binary(vec![0u8; 8 * (MAX_ENTRIES + 1)]));
        assert!(matches!(NameMap::read(&p), Err(Error::TooLarge(_))));
        // 30000 entries all on the same long name: refused, not 120 MB of strings
        let mut s = 4000u32.to_le_bytes().to_vec();
        s.extend(std::iter::repeat_n(b'a', 4000));
        let one: Vec<u8> = [0u32.to_le_bytes().as_slice(), &1u16.to_le_bytes(), &0u16.to_le_bytes()].concat();
        p.insert(ENTRY_STREAM, PropertyValue::Binary(one.repeat(30000)));
        p.insert(STRING_STREAM, PropertyValue::Binary(s));
        assert!(matches!(NameMap::read(&p), Err(Error::TooLarge(_))));
        // a name offset near the end of the range must not overflow
        p.insert(ENTRY_STREAM, PropertyValue::Binary([u32::MAX.to_le_bytes().as_slice(), &1u16.to_le_bytes(), &0u16.to_le_bytes()].concat()));
        assert!(NameMap::read(&p).is_err());
    }
}
