// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing a property context ([MS-PST] 2.3.3): a BTH of 2 byte ids to 6 byte records
//! (type + value or HNID).

use std::collections::BTreeMap;

use super::blocks::SubRef;
use super::bth;
use super::ctx::{Ctx, NodeOut};
use super::heap::HeapBuilder;
use crate::error::{Error, Result};
use crate::ltp::heap::CLIENT_PC;
use crate::ltp::prop_type::{self as t, fixed_size};
use crate::ltp::PropertyValue;

/// Writes a PC node. Ids that come twice: the last one wins. `subs` are subnodes the
/// node has anyway (tables, attachments); big values get added to them.
pub(crate) fn write(ctx: &mut Ctx, props: &[(u16, PropertyValue)], mut subs: Vec<SubRef>) -> Result<NodeOut> {
    let map: BTreeMap<u16, &PropertyValue> = props.iter().map(|(id, v)| (*id, v)).collect();
    let mut heap = HeapBuilder::new();
    // the bth header first, so it is HID 0x20 as in the files of the spec
    let mut records = Vec::with_capacity(map.len());
    let header = heap.alloc(&[0; 8])?;
    for (id, v) in &map {
        records.push(record(ctx, &mut heap, &mut subs, *id, v)?);
    }
    bth::fill(&mut heap, header, 2, 6, &records)?;
    ctx.heap_node(&heap, CLIENT_PC, header, &mut subs)
}

fn record(ctx: &mut Ctx, heap: &mut HeapBuilder, subs: &mut Vec<SubRef>, id: u16, v: &PropertyValue) -> Result<Vec<u8>> {
    let ptype = v.prop_type();
    if !t::is_known(ptype) {
        return Err(Error::Invalid("property type"));
    }
    let bytes = v.encoded()?;
    let raw = match fixed_size(ptype) {
        Some(n) if n <= 4 && ptype & t::MULTIPLE == 0 => {
            let mut b = [0u8; 4];
            b[..n].copy_from_slice(&bytes[..n]);
            u32::from_le_bytes(b)
        }
        _ => ctx.hnid(heap, subs, &bytes)?,
    };
    let mut r = Vec::with_capacity(8);
    r.extend_from_slice(&id.to_le_bytes());
    r.extend_from_slice(&ptype.to_le_bytes());
    r.extend_from_slice(&raw.to_le_bytes());
    Ok(r)
}
