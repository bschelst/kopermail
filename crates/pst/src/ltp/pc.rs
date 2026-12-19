// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Property contexts ([MS-PST] 2.3.3): a BTH of (prop id -> type, value or HNID).

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::bth;
use super::heap::{CLIENT_PC, Heap};
use super::node::{Budget, LtpNode};
use super::prop_type::{self as t, fixed_size};
use super::value::PropertyValue;
use crate::error::{Error, Result};
use crate::le::{u16_at, u32_at};

/// The properties of one object, by property id.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Properties {
    map: BTreeMap<u16, PropertyValue>,
}

impl Properties {
    pub fn get(&self, id: u16) -> Option<&PropertyValue> {
        self.map.get(&id)
    }

    pub fn contains(&self, id: u16) -> bool {
        self.map.contains_key(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u16, &PropertyValue)> {
        self.map.iter().map(|(k, v)| (*k, v))
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub(crate) fn insert(&mut self, id: u16, v: PropertyValue) {
        self.map.insert(id, v);
    }
}

/// The value of one PC record: inline for fixed types up to 4 bytes, else an HNID.
/// `resolve` takes the bytes of the HNID from `budget`, the decoded rest is taken here.
fn record_value<'a>(ptype: u16, raw: u32, resolve: &dyn Fn(u32) -> Result<Cow<'a, [u8]>>, budget: &Budget) -> Result<PropertyValue> {
    match fixed_size(ptype) {
        Some(n) if n <= 4 && ptype & t::MULTIPLE == 0 => PropertyValue::decode(ptype, &raw.to_le_bytes()[..n]),
        _ => {
            let bytes = resolve(raw)?;
            budget.decoded(PropertyValue::decode(ptype, &bytes)?, bytes.len())
        }
    }
}

/// The raw records of a PC heap: id, type and the 4 value bytes (value or HNID).
pub(crate) fn records(heap: &Heap) -> Result<Vec<(u16, u16, u32)>> {
    if heap.client != CLIENT_PC {
        return Err(Error::Corrupt("not a property context"));
    }
    let tree = bth::read(heap, heap.user_root)?;
    if tree.key_size != 2 || tree.data_size != 6 {
        return Err(Error::Corrupt("property context record size"));
    }
    tree.records
        .iter()
        .map(|rec| Ok((u16_at(rec, 0, "pc record")?, u16_at(rec, 2, "pc record")?, u32_at(rec, 4, "pc record")?)))
        .collect()
}

/// The properties of a PC heap for which `keep` says yes, so a list does not read
/// bodies and attachments it does not need.
pub(crate) fn read_with<'a>(heap: &Heap, resolve: &dyn Fn(u32) -> Result<Cow<'a, [u8]>>, keep: &dyn Fn(u16) -> bool, budget: &Budget) -> Result<Properties> {
    let mut out = Properties::default();
    for (id, ptype, raw) in records(heap)? {
        if keep(id) {
            out.insert(id, record_value(ptype, raw, resolve, budget)?);
        }
    }
    Ok(out)
}

/// The value of one raw record of this node, on a budget shared by the caller.
pub(crate) fn value(node: &LtpNode, ptype: u16, raw: u32, budget: &Budget) -> Result<PropertyValue> {
    record_value(ptype, raw, &|hnid| node.hnid_bytes(hnid, budget), budget)
}

/// All properties, or only the ids in `wanted`. All of them together on one budget.
pub(crate) fn read(node: &LtpNode, wanted: Option<&[u16]>) -> Result<Properties> {
    let budget = Budget::for_node(node);
    read_with(&node.heap, &|hnid| node.hnid_bytes(hnid, &budget), &|id| wanted.is_none_or(|w| w.contains(&id)), &budget)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltp::samples::SAMPLE_STORE_HN;

    #[test]
    fn sample_message_store_of_the_spec() {
        // [MS-PST] 3.10: the 9 properties of the sample message store
        let heap = Heap::parse(vec![SAMPLE_STORE_HN.to_vec()]).unwrap();
        let resolve = |hnid: u32| heap.item(hnid).map(Cow::Borrowed);
        let big = Budget::new(1 << 20);
        let p = read_with(&heap, &resolve, &|_| true, &big).unwrap();
        assert_eq!(p.len(), 11);
        assert_eq!(p.get(0x3001).and_then(PropertyValue::as_str), Some("UNICODE1"));
        assert_eq!(p.get(0x35DF).and_then(PropertyValue::as_i32), Some(0x89));
        assert_eq!(p.get(0x67FF).and_then(PropertyValue::as_i32), Some(0));
        let ipm = p.get(0x35E0).and_then(PropertyValue::as_bytes).unwrap();
        assert_eq!(ipm.len(), 24);
        assert_eq!(&ipm[20..], &0x8022u32.to_le_bytes());
        assert_eq!(p.get(0x0FF9).and_then(PropertyValue::as_bytes).map(<[u8]>::len), Some(16));
        let only = read_with(&heap, &resolve, &|id| id == 0x3001, &big).unwrap();
        assert_eq!(only.len(), 1);
        // a budget too small for the values: refused, not read
        let tiny = Budget::new(8);
        let charged = |hnid: u32| -> Result<Cow<'_, [u8]>> {
            let item = heap.item(hnid)?;
            tiny.spend(item.len() as u64)?;
            Ok(Cow::Borrowed(item))
        };
        assert!(matches!(read_with(&heap, &charged, &|_| true, &tiny), Err(Error::TooLarge(_))));
    }

    #[test]
    fn a_multi_value_is_charged_for_what_it_becomes() {
        let resolve = |_: u32| -> Result<Cow<'static, [u8]>> { Ok(Cow::Owned(vec![0u8; 2000])) };
        // 1000 numbers of 2 bytes: 2000 raw bytes, many times that in memory
        let b = Budget::new(10_000);
        assert!(matches!(record_value(t::INTEGER16 | t::MULTIPLE, 0x20, &resolve, &b), Err(Error::TooLarge(_))));
        let b = Budget::new(1 << 20);
        assert!(record_value(t::INTEGER16 | t::MULTIPLE, 0x20, &resolve, &b).is_ok());
    }
}
