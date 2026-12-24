// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! An opened .pst read only: its name, its folder tree, the rows of a folder, a search.
//! The file is opened again for each call, that is cheap (the header and a few pages) and
//! keeps nothing of it in memory between calls.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result};
use outlook_core::MessageSummary;
use pst::{OpenOptions, Pst, Row};

use crate::props::*;
use crate::{Cancel, MAX_DEPTH, MAX_FOLDERS, MAX_LIST, MAX_VALUE, message_id};

pub(crate) fn open_store(path: &Path) -> Result<Pst> {
    match Pst::open_with(path, &OpenOptions { max_value: MAX_VALUE }) {
        Ok(p) => Ok(p),
        Err(pst::Error::Io(e)) => Err(e).with_context(|| format!("cannot open {}", path.display())),
        Err(e) => Err(e).context("this is no Outlook data file, or it is damaged"),
    }
}

/// What the folder pane shows on top of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PstInfo {
    pub name: String,
    pub ansi: bool,
}

pub fn open_info(path: &Path) -> Result<PstInfo> {
    let store = open_store(path)?;
    store.ipm_subtree().context("the file does not say where its folders are")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // "Outlook Data File" is what every new file says, the file name tells more
    let own = text_in(store.store_properties().context("the file has no readable store")?.get(DISPLAY_NAME), file_codepage(&store));
    let name = if own.is_empty() || own == "Outlook Data File" { stem } else { own };
    Ok(PstInfo { name, ansi: store.format() == pst::Format::Ansi })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PstFolderInfo {
    pub nid: u32,
    /// None for a folder right under the top of the file
    pub parent: Option<u32>,
    pub name: String,
    pub total: u32,
    pub unread: u32,
    /// IPF.Note, IPF.Appointment ... empty when the file says nothing
    pub class: String,
    pub depth: usize,
}

fn count(n: Option<i32>) -> u32 {
    n.and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

/// Every folder under the top of the file, parents before their children. A tree that
/// points back up or is very deep ends: each folder once, MAX_DEPTH deep, MAX_FOLDERS in all.
pub fn folders(path: &Path) -> Result<Vec<PstFolderInfo>> {
    let store = open_store(path)?;
    let top = store.ipm_subtree()?;
    let cp = file_codepage(&store);
    let mut out = Vec::new();
    let mut seen = HashSet::from([top]);
    // children in reverse on the stack, so they come off in their own order
    let mut todo: Vec<(u32, Option<u32>, usize)> = children(&store, top).into_iter().take(MAX_FOLDERS).rev().map(|c| (c, None, 0)).collect();
    let mut capped = false;
    while let Some((nid, parent, depth)) = todo.pop() {
        if out.len() >= MAX_FOLDERS {
            tracing::warn!("pst: more than {MAX_FOLDERS} folders, the rest is left out");
            break;
        }
        if depth >= MAX_DEPTH || !seen.insert(nid) {
            continue;
        }
        let p = match store.folder_properties(nid) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("pst: folder {nid:#x} not readable: {e}");
                continue;
            }
        };
        let p = &p;
        let mut name = short(text_in(p.get(DISPLAY_NAME), cp), MAX_FIELD);
        if name.is_empty() {
            name = "(no name)".into();
        }
        out.push(PstFolderInfo {
            nid,
            parent,
            name,
            total: count(int_of(p.get(CONTENT_COUNT))),
            unread: count(int_of(p.get(CONTENT_UNREAD))),
            class: short(text_in(p.get(CONTAINER_CLASS), cp), MAX_FIELD),
            depth,
        });
        // never more waiting then can still be listed: a folder with a million
        // children (or many of them) does not fill memory
        let room = MAX_FOLDERS.saturating_sub(out.len() + todo.len());
        let kids = children(&store, nid);
        if kids.len() > room && !capped {
            capped = true;
            tracing::warn!("pst: more than {MAX_FOLDERS} folders waiting, the rest is left out");
        }
        for c in kids.into_iter().take(room).rev() {
            todo.push((c, Some(nid), depth + 1));
        }
    }
    Ok(out)
}

/// folders and mails looked at to find the code page of an ANSI file
const CODEPAGE_LOOK: usize = 64;

/// 8 bit names of folders and table cells have no code page of their own. In an ANSI
/// file the one of the first mail that says it is taken (see `codepage_of`), a Unicode
/// file has no 8 bit text of its own.
pub(crate) fn file_codepage(store: &Pst) -> Option<u32> {
    if store.format() != pst::Format::Ansi {
        return None;
    }
    let mut todo = vec![store.ipm_subtree().ok()?];
    let mut looked = 0;
    while let Some(f) = todo.pop() {
        looked += 1;
        if looked > CODEPAGE_LOOK {
            break;
        }
        if let Ok(Some(t)) = store.contents_table(f) {
            for row in t.rows().iter().take(3) {
                let p = store.message_properties(row.id(), &[MESSAGE_CODEPAGE, INTERNET_CODEPAGE]);
                if let Some(cp) = p.ok().as_ref().and_then(codepage_of) {
                    return Some(cp);
                }
            }
        }
        todo.extend(children(store, f).into_iter().take(CODEPAGE_LOOK));
    }
    None
}

fn children(store: &Pst, nid: u32) -> Vec<u32> {
    match store.hierarchy_table(nid) {
        Ok(Some(t)) => t.rows().iter().map(Row::id).collect(),
        Ok(None) => Vec::new(),
        Err(e) => {
            tracing::warn!("pst: subfolders of {nid:#x} not readable: {e}");
            Vec::new()
        }
    }
}

/// up to this many mails in a folder the flag is read from each mail
const FLAG_READ_MAX: usize = 5000;

/// The ids a summary needs, read from the mail itself when the table lacks them.
const SUMMARY_PROPS: [u16; 11] =
    [SUBJECT, SENT_REPR_NAME, SENDER_EMAIL, DELIVERY_TIME, CLIENT_SUBMIT_TIME, MESSAGE_FLAGS, MESSAGE_SIZE, HAS_ATTACHMENTS, DISPLAY_TO, IMPORTANCE, FLAG_STATUS];

/// The id of the categories in this file: a named property (Keywords in
/// PS_PUBLIC_STRINGS), so every file has its own id. None when no mail has one.
pub(crate) fn keywords_id(store: &Pst) -> Option<u16> {
    let names = store.named_properties().ok()?;
    names.find(&pst::PS_PUBLIC_STRINGS, &pst::PropertyName::Name("Keywords".into()))
}

/// the categories of a mail in the list, a real one has a few
fn words(all: Vec<String>) -> Vec<String> {
    all.into_iter().take(50).map(|w| short(w, 255)).collect()
}

fn summary(slot: usize, folder_id: &str, nid: u32, cp: Option<u32>, keywords: u16, get: &dyn Fn(u16) -> Option<pst::PropertyValue>) -> MessageSummary {
    let t = |id| short(text_in(get(id).as_ref(), cp), MAX_FIELD);
    let flags = int_of(get(MESSAGE_FLAGS).as_ref()).unwrap_or(MSGFLAG_READ);
    let received = time_of(get(DELIVERY_TIME).as_ref()).or_else(|| time_of(get(CLIENT_SUBMIT_TIME).as_ref())).unwrap_or(0);
    let mut from = t(SENT_REPR_NAME);
    let addr = t(SENDER_EMAIL);
    if from.is_empty() {
        from.clone_from(&addr);
    }
    MessageSummary {
        id: message_id(slot, nid),
        folder_id: folder_id.to_owned(),
        subject: pst::display_subject(&t(SUBJECT)).to_owned(),
        from,
        // only a real address, an exchange one (/o=...) is no use for a reply
        from_address: if addr.contains('@') { addr } else { String::new() },
        received,
        is_read: flags & MSGFLAG_READ != 0,
        is_draft: flags & MSGFLAG_UNSENT != 0,
        flagged: int_of(get(FLAG_STATUS).as_ref()) == Some(FLAGGED),
        has_attachments: bool_of(get(HAS_ATTACHMENTS).as_ref()).unwrap_or(flags & 0x10 != 0),
        // longer, the filter on my own mail looks for my name in it
        to: short(text_in(get(DISPLAY_TO).as_ref(), cp), 8 * MAX_FIELD),
        size: int_of(get(MESSAGE_SIZE).as_ref()).and_then(|n| u64::try_from(n).ok()).unwrap_or(0),
        high_importance: int_of(get(IMPORTANCE).as_ref()) == Some(2),
        // a id of 0 is never a named property, the get finds nothing then
        categories: words(texts_in(get(keywords).as_ref(), cp)),
        ..MessageSummary::default()
    }
}

/// The mails of one folder for the list, newest first, at most MAX_LIST of them. True as
/// second when there were more.
pub fn list_messages(path: &Path, slot: usize, folder: u32, cancel: &Cancel) -> Result<(Vec<MessageSummary>, bool)> {
    let store = open_store(path)?;
    let Some(table) = store.contents_table(folder).context("this folder can not be read from the file")? else {
        return Ok((Vec::new(), false));
    };
    let folder_id = crate::folder_id(slot, folder);
    let cp = file_codepage(&store);
    let cols = Cols::in_codepage(&table, cp);
    let keywords = keywords_id(&store).unwrap_or(0);
    // a table without the subject is of some other program: then every mail is opened
    let from_table = cols.has(SUBJECT);
    // the flag and the categories are in few tables (not in ours either): then from the
    // mail, for a normal size folder only, a huge one would take too long
    let small = table.rows().len() <= FLAG_READ_MAX;
    let flag_apart = from_table && !cols.has(FLAG_STATUS) && small;
    let words_apart = from_table && keywords != 0 && !cols.has(keywords) && small;
    let apart: Vec<u16> = [(flag_apart, FLAG_STATUS), (words_apart, keywords)]
        .into_iter()
        .filter_map(|(want, id)| want.then_some(id))
        .collect();
    let mut summary_props = SUMMARY_PROPS.to_vec();
    if keywords != 0 {
        summary_props.push(keywords);
    }
    let mut out = Vec::new();
    let mut more = false;
    for row in table.rows() {
        cancel.check()?;
        let nid = row.id();
        let s = if from_table {
            let mut s = summary(slot, &folder_id, nid, cp, keywords, &|id| cols.get(row, id));
            if !apart.is_empty() && let Ok(p) = store.message_properties(nid, &apart) {
                if flag_apart {
                    s.flagged = int_of(p.get(FLAG_STATUS)) == Some(FLAGGED);
                }
                if words_apart {
                    s.categories = words(texts_in(p.get(keywords), codepage_of(&p).or(cp)));
                }
            }
            s
        } else {
            match store.message_properties(nid, &summary_props) {
                Ok(p) => summary(slot, &folder_id, nid, codepage_of(&p).or(cp), keywords, &|id| p.get(id).cloned()),
                Err(e) => {
                    tracing::debug!("pst: mail {nid:#x} not readable: {e}");
                    continue;
                }
            }
        };
        out.push(s);
        // only the newest ones stay on the way too, a folder can have millions of rows
        if out.len() >= MAX_LIST * 2 {
            more = true;
            out.sort_by_key(|m| std::cmp::Reverse(m.received));
            out.truncate(MAX_LIST);
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.received));
    more |= out.len() > MAX_LIST;
    out.truncate(MAX_LIST);
    Ok((out, more))
}

/// Mails of the whole file whose subject, sender or To has every word of `query` (case
/// blind), newest first, `max` at most. Only the folder tables are read, no bodies.
pub fn search(path: &Path, slot: usize, query: &str, max: usize, cancel: &Cancel) -> Result<Vec<MessageSummary>> {
    let words: Vec<String> = query.split_whitespace().take(16).map(str::to_lowercase).collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let store = open_store(path)?;
    let cp = file_codepage(&store);
    // only when the table has them, a search does not open every mail
    let keywords = keywords_id(&store).unwrap_or(0);
    let mut out = Vec::new();
    // all hits counted, `out` keeps only the newest ones (pruned on the way)
    let mut found = 0usize;
    let keep = max.max(1).saturating_mul(2);
    for f in folders(path)? {
        cancel.check()?;
        let Ok(Some(table)) = store.contents_table(f.nid) else { continue };
        let cols = Cols::in_codepage(&table, cp);
        let folder_id = crate::folder_id(slot, f.nid);
        for row in table.rows() {
            cancel.check()?;
            // per field, no joined copy; only a non ascii field is lowercased
            let hay = [SUBJECT, SENT_REPR_NAME, SENDER_EMAIL, DISPLAY_TO].map(|id| {
                let t = cols.text(row, id);
                if t.is_ascii() { t } else { t.to_lowercase() }
            });
            if words.iter().all(|w| hay.iter().any(|h| contains_blind(h, w))) {
                out.push(summary(slot, &folder_id, row.id(), cp, keywords, &|id| cols.get(row, id)));
                found += 1;
                if out.len() > keep {
                    out.sort_by_key(|m| std::cmp::Reverse(m.received));
                    out.truncate(max);
                }
            }
        }
        if found >= max.saturating_mul(4) {
            break;
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.received));
    out.truncate(max);
    Ok(out)
}

/// `hay` has `word` (already lowercase) in it, ascii case blind. A non ascii hay
/// comes here lowercased already, so its other bytes match as they are.
fn contains_blind(hay: &str, word: &str) -> bool {
    let (h, w) = (hay.as_bytes(), word.as_bytes());
    if w.is_empty() {
        return true;
    }
    h.len() >= w.len() && h.windows(w.len()).any(|win| win.eq_ignore_ascii_case(w))
}

#[cfg(test)]
mod tests {
    use super::contains_blind;

    #[test]
    fn blind_contains() {
        assert!(contains_blind("Hello World", "world"));
        assert!(contains_blind("ÉCOLE été".to_lowercase().as_str(), "école"));
        assert!(!contains_blind("abc", "abcd"));
        assert!(!contains_blind("Hello", "wor"));
    }
}
