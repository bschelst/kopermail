// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reads all of a file with the public reader: every folder, message, recipient,
//! attachment and attached message. What can not be read is noted as damage and
//! the walk goes on.

use std::collections::HashSet;
use std::path::Path;

use pst::{AttachmentData, Message, PropertyValue, Pst, Table};

/// attached mails in attached mails, deeper than any real mail
const MAX_NESTED: usize = 200;
/// folders below each other
const MAX_DEPTH: usize = 5000;
const SUBJECT: u16 = 0x0037;
const DISPLAY_NAME: u16 = 0x3001;
const RTF_COMPRESSED: u16 = 0x1009;

pub struct Folder {
    pub name: String,
    pub subjects: Vec<String>,
}

pub struct Outcome {
    pub opened: Result<(), String>,
    pub damage: Vec<String>,
    /// folders below the top of the store, and the items in them
    pub folders: usize,
    pub messages: usize,
    pub attachments: usize,
    pub tree: Vec<Folder>,
}

pub fn read_all(path: &Path) -> Outcome {
    let mut o = Outcome { opened: Ok(()), damage: Vec::new(), folders: 0, messages: 0, attachments: 0, tree: Vec::new() };
    let pst = match Pst::open(path) {
        Ok(p) => p,
        Err(e) => {
            o.opened = Err(e.to_string());
            return o;
        }
    };
    if let Err(e) = pst.store_properties() {
        o.damage.push(format!("store: {e}"));
    }
    if let Err(e) = pst.named_properties() {
        o.damage.push(format!("named properties: {e}"));
    }
    match pst.ipm_subtree() {
        Ok(top) => folders(&pst, top, &mut o),
        Err(e) => o.damage.push(format!("top of the store: {e}")),
    }
    o
}

fn text(v: Option<&PropertyValue>) -> String {
    match v {
        Some(PropertyValue::String(s)) => s.clone(),
        Some(PropertyValue::String8(b)) => pst::decode_string8(b, 0),
        _ => String::new(),
    }
}

/// Every folder under `top` once: a folder seen before (a ring, a folder in itself)
/// is not gone into again.
fn folders(pst: &Pst, top: u32, o: &mut Outcome) {
    let mut seen = HashSet::from([top]);
    let mut todo: Vec<(u32, usize)> = subfolders(pst, top, o).into_iter().rev().map(|c| (c, 0)).collect();
    while let Some((nid, depth)) = todo.pop() {
        if depth > MAX_DEPTH || !seen.insert(nid) {
            continue;
        }
        o.folders += 1;
        let name = match pst.folder_properties(nid) {
            Ok(p) => text(p.get(DISPLAY_NAME)),
            Err(e) => {
                o.damage.push(format!("folder {nid:#x}: {e}"));
                String::new()
            }
        };
        let subjects = contents(pst, nid, o);
        o.tree.push(Folder { name, subjects });
        for c in subfolders(pst, nid, o).into_iter().rev() {
            todo.push((c, depth + 1));
        }
    }
}

fn subfolders(pst: &Pst, nid: u32, o: &mut Outcome) -> Vec<u32> {
    match pst.hierarchy_table(nid) {
        Ok(Some(t)) => t.rows().iter().map(|r| r.id()).collect(),
        Ok(None) => Vec::new(),
        Err(e) => {
            o.damage.push(format!("subfolders of {nid:#x}: {e}"));
            Vec::new()
        }
    }
}

/// Reads every cell of a table, so a damaged value shows.
fn all_cells(t: &Table, what: &str, o: &mut Outcome) {
    for r in t.rows() {
        for c in 0..t.columns().len() {
            if let Err(e) = t.value(r, c) {
                o.damage.push(format!("{what} row {:#x}: {e}", r.id()));
            }
        }
    }
}

fn contents(pst: &Pst, folder: u32, o: &mut Outcome) -> Vec<String> {
    let mut subjects = Vec::new();
    match pst.contents_table(folder) {
        Ok(Some(t)) => {
            all_cells(&t, "contents", o);
            for r in t.rows() {
                o.messages += 1;
                match pst.message(r.id()) {
                    Ok(m) => {
                        subjects.push(pst::display_subject(&text(m.properties().get(SUBJECT))).to_owned());
                        message(&m, &mut vec![m.data_id()], o);
                    }
                    Err(e) => o.damage.push(format!("message {:#x}: {e}", r.id())),
                }
            }
        }
        Ok(None) => {}
        Err(e) => o.damage.push(format!("contents of {folder:#x}: {e}")),
    }
    match pst.assoc_contents_table(folder) {
        Ok(Some(t)) => all_cells(&t, "hidden contents", o),
        Ok(None) => {}
        Err(e) => o.damage.push(format!("hidden contents of {folder:#x}: {e}")),
    }
    subjects
}

fn message(m: &Message, path: &mut Vec<(u64, u64)>, o: &mut Outcome) {
    values(m.properties(), o);
    match m.recipient_table() {
        Ok(Some(t)) => all_cells(&t, "recipients", o),
        Ok(None) => {}
        Err(e) => o.damage.push(format!("recipients: {e}")),
    }
    let mut rows: Vec<u32> = match m.attachment_table() {
        Ok(Some(t)) => {
            all_cells(&t, "attachments", o);
            t.rows().iter().map(|r| r.id()).collect()
        }
        Ok(None) => Vec::new(),
        Err(e) => {
            o.damage.push(format!("attachment table: {e}"));
            Vec::new()
        }
    };
    // also the attachment objects the table does not list
    for id in m.attachment_nodes() {
        if !rows.contains(&id) {
            rows.push(id);
        }
    }
    for id in rows {
        o.attachments += 1;
        let a = match m.attachment(id) {
            Ok(a) => a,
            Err(e) => {
                o.damage.push(format!("attachment {id:#x}: {e}"));
                continue;
            }
        };
        values(a.properties(), o);
        match a.data() {
            Ok(AttachmentData::Message(inner)) => attached(&inner, path, o),
            Ok(_) => {}
            Err(e) => o.damage.push(format!("attachment {id:#x} data: {e}")),
        }
    }
}

fn attached(inner: &Message, path: &mut Vec<(u64, u64)>, o: &mut Outcome) {
    if path.len() > MAX_NESTED || path.contains(&inner.data_id()) {
        o.damage.push("attached mails go round or too deep".into());
        return;
    }
    path.push(inner.data_id());
    message(inner, path, o);
    path.pop();
}

/// Checks on values a reader takes as times or decompresses.
fn values(p: &pst::Properties, o: &mut Outcome) {
    for (id, v) in p.iter() {
        if let PropertyValue::FloatingTime(d) = v
            && !(d.is_finite() && (-657_434.0..=2_958_465.999_999).contains(d))
        {
            o.damage.push(format!("property {id:#06x}: application time out of range"));
        }
    }
    if let Some(rtf) = p.get(RTF_COMPRESSED).and_then(PropertyValue::as_bytes)
        && let Err(e) = rtf_header(rtf)
    {
        o.damage.push(format!("compressed rtf: {e}"));
    }
}

/// The header of compressed RTF ([MS-OXRTFCP] 2.1.3.1): sizes that fit the bytes.
fn rtf_header(b: &[u8]) -> Result<(), String> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let (Some(comp), Some(raw), Some(kind)) = (u(0), u(4), u(8)) else { return Err("short header".into()) };
    if comp as usize != b.len() - 4 {
        return Err(format!("compressed size {comp} for {} bytes", b.len()));
    }
    match kind {
        // MELA: not compressed, the raw bytes follow the header (writers put the
        // raw size as the compressed size, so only no more then that)
        0x414C_454D if raw <= comp => Ok(()),
        // LZFu: each control bit gives at most 17 bytes, 8 per control byte
        0x7546_5A4C if (raw as u64) <= (comp as u64) * 17 => Ok(()),
        _ => Err(format!("kind {kind:#x}, raw size {raw}, compressed {comp}")),
    }
}
