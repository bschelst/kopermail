// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which local file is which file on the server draft. Every entry on the server stands
//! for one local file and the other way around, the chips, the save and the size check
//! all use the same pairs so they can not say something different.

use super::*;

/// What a local file is to the files the server put on a forward by itself
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CopyKind {
    /// put on by the user: never the server copy, also not with the same name and size
    Own,
    /// a file of the original, the server copy has the same name and size
    File,
    /// a .eml or .ics compose made of a attached mail or event, the server copy has a
    /// other name and size
    Item,
}

/// Which local files are a copy of a file of the original.
#[derive(Debug, Clone, Copy)]
pub struct ItemCopies<'a> {
    keys: &'a [u64],
    /// a old row: every file may be one
    all: bool,
    /// the other files of the original. None: not known, name and size decide
    files: Option<&'a [u64]>,
}

impl<'a> ItemCopies<'a> {
    pub fn of(d: &'a Draft) -> Self {
        Self { keys: &d.item_copies, all: d.is_old_row(), files: d.file_copies.as_deref() }
    }

    pub fn new(keys: &'a [u64], files: Option<&'a [u64]>) -> Self {
        Self { keys, all: false, files }
    }

    pub fn kind(&self, key: u64) -> CopyKind {
        if self.all || self.keys.contains(&key) {
            CopyKind::Item
        } else if self.files.is_none_or(|f| f.contains(&key)) {
            CopyKind::File
        } else {
            CopyKind::Own
        }
    }
}

/// A local file as the server entries are matched. Also kept for a file of the original
/// the user took off, see `Draft::taken_off`
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LocalFile {
    pub name: String,
    pub size: u64,
    /// `Attachment::content_key`
    pub key: u64,
    pub kind: CopyKind,
}

impl LocalFile {
    pub fn of(a: &Attachment, copies: ItemCopies<'_>) -> Self {
        let key = a.content_key();
        Self {
            name: clean_file_name(&a.name),
            size: a.bytes.len() as u64,
            key,
            kind: copies.kind(key),
        }
    }

    pub fn all(files: &[Attachment], copies: ItemCopies<'_>) -> Vec<Self> {
        files.iter().map(|a| Self::of(a, copies)).collect()
    }
}

impl UploadedAttachment {
    /// This entry on the server can be the local file `f`. One that went up from here is
    /// known by its content, one the server put there by name and size, or for a attached
    /// mail or event by the name compose gives it
    pub fn stands_for(&self, f: &LocalFile) -> bool {
        match self.hash {
            Some(h) => h == f.key,
            None if f.kind == CopyKind::Own => false,
            None if self.same_name_and_size(f) => true,
            None if f.kind == CopyKind::File => false,
            None => {
                let as_mail = clean_file_name(&crate::attachments::eml_name(&self.name));
                let (ics, _) = crate::attachments::item_file_kind(&self.name, "BEGIN:VCALENDAR");
                f.name == as_mail || f.name == clean_file_name(&ics)
            }
        }
    }

    fn same_name_and_size(&self, f: &LocalFile) -> bool {
        self.size == f.size && clean_file_name(&self.name) == f.name
    }

    /// A cloud link, not a file. A old row did not say it, there a size of 0 is one
    pub fn is_link(&self) -> bool {
        self.link.unwrap_or(self.hash.is_none() && self.size == 0)
    }
}

/// For every entry the local file it is (index in `local`), None when it is only on the
/// server. As much pairs as possible, so the order of the lists does not matter
pub fn pairs(entries: &[&UploadedAttachment], local: &[LocalFile]) -> Vec<Option<usize>> {
    let mut owner: Vec<Option<usize>> = vec![None; entries.len()];
    let mut used = vec![false; local.len()];
    // sure ones first and they stay: the same content
    for (e, u) in entries.iter().enumerate() {
        let hit = (0..local.len()).find(|&f| !used[f] && u.hash == Some(local[f].key));
        if let Some(f) = hit {
            owner[e] = Some(f);
            used[f] = true;
        }
    }
    // then name and size, a attached mail by only its name comes last
    let any = |e: usize, f: usize| entries[e].stands_for(&local[f]);
    let exact = |e: usize, f: usize| any(e, f) && entries[e].same_name_and_size(&local[f]);
    let rules: [&dyn Fn(usize, usize) -> bool; 2] = [&exact, &any];
    for fits in rules {
        for (f, used) in used.iter_mut().enumerate().filter(|(_, u)| !**u) {
            let mut seen: Vec<bool> = entries.iter().map(|u| u.hash.is_some()).collect();
            *used = place(f, fits, &mut seen, &mut owner);
        }
    }
    owner
}

/// Gives file `f` a entry, a file that has it already moves to a other one if it can
fn place(
    f: usize,
    fits: &dyn Fn(usize, usize) -> bool,
    seen: &mut [bool],
    owner: &mut [Option<usize>],
) -> bool {
    for e in 0..owner.len() {
        if seen[e] || !fits(e, f) {
            continue;
        }
        seen[e] = true;
        if owner[e].is_none_or(|o| place(o, fits, seen, owner)) {
            owner[e] = Some(f);
            return true;
        }
    }
    false
}

/// The pictures the text shows as `cid:...`, as they are written there, with the text
/// in front of it
fn cids(body: &str) -> impl Iterator<Item = (&str, String)> {
    body.match_indices("cid:").map(move |(at, mark)| {
        let rest = &body[at + mark.len()..];
        let end = rest
            .find(|c: char| matches!(c, '"' | '\'' | '<' | '>') || c.is_whitespace())
            .unwrap_or(rest.len());
        let one = rest[..end].split("&quot;").next().unwrap_or_default();
        (&body[..at], one.replace("&amp;", "&"))
    })
}

fn is_cid(written: &str, cid: &str) -> bool {
    written == cid || crate::unsubscribe::percent_decode(written) == cid
}

/// The text names this content id somewhere, also as background. The whole id: `logo1`
/// is not `logo10`
pub fn text_has_cid(body: &str, cid: &str) -> bool {
    // url(cid:x) ends with the bracket
    cids(body).any(|(_, c)| is_cid(&c, cid) || c.split(')').next().is_some_and(|c| is_cid(c, cid)))
}

/// How a `<img>` of the text writes this content id (`a@b` can be `a%40b` there), None
/// when no picture shows it. The editor finds its picture only on that same spelling
pub fn img_cid(body: &str, cid: &str) -> Option<String> {
    cids(body)
        .filter(|(before, _)| {
            // also `src = "cid:x"`
            let open = before.trim_end_matches(|c: char| matches!(c, '"' | '\'') || c.is_whitespace());
            let b = open.strip_suffix('=').map_or("", str::trim_end).as_bytes();
            b.len() >= 3 && b[b.len() - 3..].eq_ignore_ascii_case(b"src")
        })
        .map(|(_, c)| c)
        .find(|c| is_cid(c, cid))
}
