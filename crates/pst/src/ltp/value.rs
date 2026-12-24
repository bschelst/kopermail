// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Property values: decoded from the bytes a PC or TC holds, and encoded back for the
//! writer. Multi valued ones follow [MS-PST] 2.3.3.4.

use super::prop_type as t;
use crate::error::{Error, Result};
use crate::le::{u16_at, u32_at, u64_at};

/// One property value. Times are FILETIME (100 ns since 1601).
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyValue {
    Integer16(i16),
    Integer32(i32),
    Floating32(f32),
    Floating64(f64),
    Currency(i64),
    FloatingTime(f64),
    ErrorCode(u32),
    Boolean(bool),
    Integer64(i64),
    /// 8 bit text, its code page is the one of the store or the mail
    String8(Vec<u8>),
    String(String),
    Time(i64),
    Guid([u8; 16]),
    Binary(Vec<u8>),
    /// a PtypObject: the subnode with the object and its size ([MS-PST] 2.3.3.5)
    Object { nid: u32, size: u32 },
    /// a multi valued property of base type `.0`
    Multiple(u16, Vec<PropertyValue>),
    /// a type we keep as bytes (server id, restriction, rule action, unknown)
    Other(u16, Vec<u8>),
}

impl PropertyValue {
    /// The property type this value is written with.
    pub fn prop_type(&self) -> u16 {
        match self {
            Self::Integer16(_) => t::INTEGER16,
            Self::Integer32(_) => t::INTEGER32,
            Self::Floating32(_) => t::FLOATING32,
            Self::Floating64(_) => t::FLOATING64,
            Self::Currency(_) => t::CURRENCY,
            Self::FloatingTime(_) => t::FLOATING_TIME,
            Self::ErrorCode(_) => t::ERROR_CODE,
            Self::Boolean(_) => t::BOOLEAN,
            Self::Integer64(_) => t::INTEGER64,
            Self::String8(_) => t::STRING8,
            Self::String(_) => t::STRING,
            Self::Time(_) => t::TIME,
            Self::Guid(_) => t::GUID,
            Self::Binary(_) => t::BINARY,
            Self::Object { .. } => t::OBJECT,
            Self::Multiple(base, _) => base | t::MULTIPLE,
            Self::Other(p, _) => *p,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Integer32(n) => Some(*n),
            Self::Integer16(n) => Some(i32::from(*n)),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        if let Self::Boolean(b) = self { Some(*b) } else { None }
    }

    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(s) = self { Some(s) } else { None }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Binary(b) | Self::String8(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_time(&self) -> Option<i64> {
        if let Self::Time(t) = self { Some(*t) } else { None }
    }

    /// Decodes `b` as a value of type `ptype`. Text that is no valid UTF-16 gets the
    /// replacement char, a value of the wrong length is an error.
    pub fn decode(ptype: u16, b: &[u8]) -> Result<PropertyValue> {
        if ptype & t::MULTIPLE != 0 {
            return decode_multiple(ptype & !t::MULTIPLE, b);
        }
        if let Some(n) = t::fixed_size(ptype)
            && b.len() < n
        {
            return Err(Error::Corrupt("fixed size value too short"));
        }
        let i64_at = |b: &[u8]| u64_at(b, 0, "value").map(|v| v as i64);
        Ok(match ptype {
            t::INTEGER16 => Self::Integer16(u16_at(b, 0, "value")? as i16),
            t::INTEGER32 => Self::Integer32(u32_at(b, 0, "value")? as i32),
            t::FLOATING32 => Self::Floating32(f32::from_bits(u32_at(b, 0, "value")?)),
            t::FLOATING64 => Self::Floating64(f64::from_bits(u64_at(b, 0, "value")?)),
            t::CURRENCY => Self::Currency(i64_at(b)?),
            t::FLOATING_TIME => Self::FloatingTime(f64::from_bits(u64_at(b, 0, "value")?)),
            t::ERROR_CODE => Self::ErrorCode(u32_at(b, 0, "value")?),
            t::BOOLEAN => Self::Boolean(b[0] != 0),
            t::INTEGER64 => Self::Integer64(i64_at(b)?),
            t::TIME => Self::Time(i64_at(b)?),
            t::GUID => {
                let mut g = [0u8; 16];
                g.copy_from_slice(&b[..16]);
                Self::Guid(g)
            }
            t::STRING8 => Self::String8(b.to_vec()),
            t::STRING => Self::String(utf16(b)),
            t::BINARY => Self::Binary(b.to_vec()),
            t::OBJECT => Self::Object { nid: u32_at(b, 0, "object")?, size: u32_at(b, 4, "object")? },
            other => Self::Other(other, b.to_vec()),
        })
    }

    /// Raw bytes under a type with a fixed size must have that size, a row or a property
    /// is cut to it later.
    fn check_size(&self) -> Result<()> {
        match self {
            Self::Other(p, b) if t::fixed_size(*p).is_some_and(|n| n != b.len()) => {
                Err(Error::Invalid("size of a raw value"))
            }
            _ => Ok(()),
        }
    }

    /// Same as `encode`, without a copy for the byte values.
    pub(crate) fn encoded(&self) -> Result<std::borrow::Cow<'_, [u8]>> {
        self.check_size()?;
        match self {
            Self::Binary(b) | Self::String8(b) | Self::Other(_, b) => Ok(std::borrow::Cow::Borrowed(b)),
            _ => self.encode().map(std::borrow::Cow::Owned),
        }
    }

    /// The bytes of the value as a PC or TC stores them (for an object: nid and size).
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check_size()?;
        Ok(match self {
            Self::Integer16(n) => n.to_le_bytes().to_vec(),
            Self::Integer32(n) => n.to_le_bytes().to_vec(),
            Self::Floating32(f) => f.to_bits().to_le_bytes().to_vec(),
            Self::Floating64(f) | Self::FloatingTime(f) => f.to_bits().to_le_bytes().to_vec(),
            Self::Currency(n) | Self::Integer64(n) | Self::Time(n) => n.to_le_bytes().to_vec(),
            Self::ErrorCode(n) => n.to_le_bytes().to_vec(),
            Self::Boolean(b) => vec![u8::from(*b)],
            Self::Guid(g) => g.to_vec(),
            Self::String8(b) | Self::Binary(b) | Self::Other(_, b) => b.clone(),
            Self::String(s) => s.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Object { nid, size } => [nid.to_le_bytes(), size.to_le_bytes()].concat(),
            Self::Multiple(base, items) => encode_multiple(*base, items)?,
        })
    }
}

/// UTF-16LE text; some writers end it with NULs, those go.
fn utf16(b: &[u8]) -> String {
    let mut units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16_lossy(&units)
}

impl PropertyValue {
    /// About the memory the value holds: its bytes, and a slot per item of a multi value.
    pub(crate) fn heap_size(&self) -> u64 {
        match self {
            Self::String(s) => s.len() as u64,
            Self::String8(b) | Self::Binary(b) | Self::Other(_, b) => b.len() as u64,
            Self::Multiple(_, items) => items.iter().map(|v| std::mem::size_of::<PropertyValue>() as u64 + v.heap_size()).sum(),
            _ => 0,
        }
    }
}

/// most items in one multi value; a real one has a handfull
pub(crate) const MAX_MULTI_ITEMS: usize = 1 << 16;

fn decode_multiple(base: u16, b: &[u8]) -> Result<PropertyValue> {
    if let Some(n) = t::fixed_size(base) {
        if !b.len().is_multiple_of(n) {
            return Err(Error::Corrupt("multi value size"));
        }
        if b.len() / n > MAX_MULTI_ITEMS {
            return Err(Error::TooLarge("multi value items"));
        }
        let items = b.chunks_exact(n).map(|c| PropertyValue::decode(base, c)).collect::<Result<Vec<_>>>()?;
        return Ok(PropertyValue::Multiple(base, items));
    }
    if !matches!(base, t::STRING8 | t::STRING | t::BINARY) {
        return Ok(PropertyValue::Other(base | t::MULTIPLE, b.to_vec()));
    }
    if b.is_empty() {
        return Ok(PropertyValue::Multiple(base, Vec::new()));
    }
    let count = u32_at(b, 0, "multi value count")? as usize;
    if count > (b.len() - 4) / 4 {
        return Err(Error::Corrupt("multi value count"));
    }
    if count > MAX_MULTI_ITEMS {
        return Err(Error::TooLarge("multi value items"));
    }
    let mut items = Vec::with_capacity(count);
    // items that overlap could give count x size bytes, so all of them together may
    // not be more then the value self
    let mut total = 0usize;
    for i in 0..count {
        let start = u32_at(b, 4 + i * 4, "multi value offset")? as usize;
        let end = if i + 1 == count { b.len() } else { u32_at(b, 8 + i * 4, "multi value offset")? as usize };
        let part = b.get(start..end).ok_or(Error::Corrupt("multi value offset"))?;
        total += part.len();
        if total > b.len() {
            return Err(Error::Corrupt("multi value items overlap"));
        }
        items.push(PropertyValue::decode(base, part)?);
    }
    Ok(PropertyValue::Multiple(base, items))
}

fn encode_multiple(base: u16, items: &[PropertyValue]) -> Result<Vec<u8>> {
    // a list in a list does not exist, and a lot of them in each other fill the stack
    if base & t::MULTIPLE != 0 {
        return Err(Error::Invalid("multi value in a multi value"));
    }
    if items.iter().any(|v| v.prop_type() != base) {
        return Err(Error::Invalid("multi value of mixed types"));
    }
    let parts = items.iter().map(PropertyValue::encode).collect::<Result<Vec<_>>>()?;
    if t::fixed_size(base).is_some() {
        return Ok(parts.concat());
    }
    let head = 4 + 4 * parts.len();
    let mut out = Vec::with_capacity(head + parts.iter().map(Vec::len).sum::<usize>());
    out.extend_from_slice(&u32::try_from(parts.len()).map_err(|_| Error::TooLarge("multi value"))?.to_le_bytes());
    let mut at = head;
    for p in &parts {
        out.extend_from_slice(&u32::try_from(at).map_err(|_| Error::TooLarge("multi value"))?.to_le_bytes());
        at += p.len();
    }
    for p in &parts {
        out.extend_from_slice(p);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(v: PropertyValue) {
        let b = v.encode().unwrap();
        assert_eq!(PropertyValue::decode(v.prop_type(), &b).unwrap(), v);
    }

    #[test]
    fn values_go_round() {
        round(PropertyValue::Integer16(-3));
        round(PropertyValue::Integer32(0x1234_5678));
        round(PropertyValue::Boolean(true));
        round(PropertyValue::Time(133_000_000_000_000_000));
        round(PropertyValue::Floating64(1.5));
        round(PropertyValue::String("Ω café".into()));
        round(PropertyValue::Binary(vec![1, 2, 3]));
        round(PropertyValue::Guid([7; 16]));
        round(PropertyValue::Object { nid: 0x21, size: 99 });
        round(PropertyValue::Multiple(t::INTEGER32, vec![PropertyValue::Integer32(1), PropertyValue::Integer32(2)]));
        round(PropertyValue::Multiple(t::STRING, vec![PropertyValue::String("a".into()), PropertyValue::String("bcd".into())]));
        round(PropertyValue::Multiple(t::BINARY, vec![]));
    }

    #[test]
    fn values_that_can_not_be_written_error() {
        for v in [PropertyValue::Other(t::INTEGER32, vec![1]), PropertyValue::Other(t::TIME, vec![0; 9])] {
            assert!(v.encode().is_err());
            assert!(v.encoded().is_err());
        }
        round(PropertyValue::Other(t::SERVER_ID, vec![1, 2, 3]));
        let one = PropertyValue::Multiple(t::INTEGER32, vec![]);
        assert!(PropertyValue::Multiple(t::MULTIPLE | t::INTEGER32, vec![one]).encode().is_err());
    }

    #[test]
    fn bad_values_error() {
        assert!(PropertyValue::decode(t::INTEGER32, &[1, 2]).is_err());
        assert!(PropertyValue::decode(t::MULTIPLE | t::INTEGER32, &[1, 2, 3]).is_err());
        // a count far bigger then the bytes
        assert!(PropertyValue::decode(t::MULTIPLE | t::STRING, &[0xFF, 0xFF, 0xFF, 0x7F, 0, 0, 0, 0]).is_err());
        // an offset past the end
        assert!(PropertyValue::decode(t::MULTIPLE | t::BINARY, &[1, 0, 0, 0, 99, 0, 0, 0]).is_err());
        let mixed = PropertyValue::Multiple(t::INTEGER32, vec![PropertyValue::Boolean(true)]);
        assert!(mixed.encode().is_err());
    }
}
