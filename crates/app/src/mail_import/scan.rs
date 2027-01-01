// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Finds the mail in what the user picked: one mbox or .eml file, a Maildir (cur/new/tmp,
//! with Maildir++ subfolders), a folder of .eml files, a Thunderbird profile (only its
//! Mail/ and ImapMail/) or any folder tree with those in it. Symlinks are never followed,
//! so nothing outside the picked folder is read.

use lang::tr;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

/// deeper then this is no mail folder anymore
const MAX_DEPTH: usize = 12;
/// directory entries looked at in one scan
const MAX_ENTRIES: usize = 500_000;
/// longest folder name we make
const MAX_NAME: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Mbox,
    Maildir,
    /// a folder with .eml files in it
    EmlDir,
    /// one .eml file
    Eml,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    pub path: PathBuf,
    pub kind: Kind,
    /// the folder path under "Imported", like ["Local Folders", "Inbox"]
    pub names: Vec<String>,
}

/// A folder name we can make on the server: no control chars, no / \ or . (the imap
/// delimiter of some servers), no * or % (wildcards of LIST), not empty and not too long.
pub(crate) fn clean_name(raw: &str) -> String {
    let s: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, '/' | '\\' | '.' | '*' | '%') {
                '_'
            } else {
                c
            }
        })
        .take(MAX_NAME)
        .collect();
    let s = s.trim().trim_matches('_').trim();
    if s.is_empty() {
        tr!("Folder").into()
    } else {
        s.to_owned()
    }
}

/// the file name without .mbox / .eml / .sbd
fn stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    for ext in [".mbox", ".mbx", ".eml", ".sbd"] {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return clean_name(&name[..name.len() - ext.len()]);
        }
    }
    clean_name(&name)
}

fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

pub(crate) fn is_maildir(dir: &Path) -> bool {
    is_dir(&dir.join("cur")) && is_dir(&dir.join("new"))
}

/// An mbox starts with "From ". Not a .msf index or another file of the mail program.
pub(crate) fn is_mbox(path: &Path) -> bool {
    let lower = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if lower.ends_with(".msf") || lower.ends_with(".eml") {
        return false;
    }
    let mut head = [0u8; 5];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"From "
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// a thunderbird profile has prefs.js and Mail/ or ImapMail/
fn is_thunderbird_profile(dir: &Path) -> bool {
    dir.join("prefs.js").is_file() && (is_dir(&dir.join("Mail")) || is_dir(&dir.join("ImapMail")))
}

struct Walk {
    out: Vec<Source>,
    entries: usize,
}

impl Walk {
    /// entries of a folder, sorted, symlinks left out
    fn list(&mut self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut v = Vec::new();
        for e in rd.flatten() {
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                break;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            if t.is_dir() || t.is_file() {
                v.push((e.path(), t.is_dir()));
            }
        }
        v.sort();
        v
    }

    fn maildir(&mut self, dir: &Path, names: Vec<String>) {
        self.out.push(Source {
            path: dir.to_owned(),
            kind: Kind::Maildir,
            names: names.clone(),
        });
        // Maildir++: ".Sent", ".Archive.2020" next to cur/new/tmp, beside the inbox
        let parent: Vec<String> = names[..names.len().saturating_sub(1)].to_vec();
        for (p, d) in self.list(dir) {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if d && n.len() > 1 && n.starts_with('.') && is_maildir(&p) {
                let mut sub = parent.clone();
                sub.extend(n[1..].split('.').filter(|s| !s.is_empty()).map(clean_name));
                self.out.push(Source {
                    path: p,
                    kind: Kind::Maildir,
                    names: sub,
                });
            }
        }
    }

    fn walk(&mut self, dir: &Path, names: Vec<String>, depth: usize) {
        if depth > MAX_DEPTH || self.entries > MAX_ENTRIES {
            return;
        }
        if is_maildir(dir) {
            return self.maildir(dir, names);
        }
        let mut emls = false;
        for (p, d) in self.list(dir) {
            let mut sub = names.clone();
            if d {
                sub.push(stem(&p));
                self.walk(&p, sub, depth + 1);
            } else if has_ext(&p, "eml") {
                emls = true;
            } else if is_mbox(&p) {
                sub.push(stem(&p));
                self.out.push(Source {
                    path: p,
                    kind: Kind::Mbox,
                    names: sub,
                });
            }
        }
        if emls {
            let names = if names.is_empty() {
                vec![stem(dir)]
            } else {
                names
            };
            self.out.push(Source {
                path: dir.to_owned(),
                kind: Kind::EmlDir,
                names,
            });
        }
    }
}

/// All the mail sources in `root`, in a stable order.
pub(crate) fn discover(root: &Path) -> Result<Vec<Source>> {
    let meta = fs::symlink_metadata(root)
        .with_context(|| tr!("{root} can not be read", root = root.display()))?;
    if meta.file_type().is_symlink() {
        bail!("{} is a link, pick the real file or folder", root.display());
    }
    if meta.is_file() {
        let kind = if has_ext(root, "eml") {
            Kind::Eml
        } else if is_mbox(root) {
            Kind::Mbox
        } else {
            bail!("{} is no mbox or .eml file", root.display());
        };
        let names = if kind == Kind::Eml {
            vec!["Inbox".into()]
        } else {
            vec![stem(root)]
        };
        return Ok(vec![Source {
            path: root.to_owned(),
            kind,
            names,
        }]);
    }
    let mut w = Walk {
        out: Vec::new(),
        entries: 0,
    };
    if is_thunderbird_profile(root) {
        // Mail/<account>/Inbox and ImapMail/<server>/INBOX: the account is the top folder
        for top in ["Mail", "ImapMail"] {
            let dir = root.join(top);
            if is_dir(&dir) {
                w.walk(&dir, Vec::new(), 0);
            }
        }
    } else if is_maildir(root) {
        let own = stem(root);
        let first = if own.eq_ignore_ascii_case("maildir") {
            "Inbox".to_owned()
        } else {
            own
        };
        w.maildir(root, vec![first]);
    } else {
        w.walk(root, Vec::new(), 0);
    }
    Ok(w.out)
}

/// The mail files of a Maildir (cur and new) or of an .eml folder, with "in new/".
/// Only plain files, no links.
pub(crate) fn mail_files(src: &Source) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    let mut add = |dir: &Path, new: bool, only_eml: bool| {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_file()) && (!only_eml || has_ext(&e.path(), "eml"))
            {
                out.push((e.path(), new));
            }
            if out.len() >= MAX_ENTRIES {
                break;
            }
        }
    };
    match src.kind {
        Kind::Maildir => {
            add(&src.path.join("cur"), false, false);
            add(&src.path.join("new"), true, false);
        }
        Kind::EmlDir => add(&src.path, false, true),
        Kind::Eml => out.push((src.path.clone(), false)),
        Kind::Mbox => {}
    }
    out.sort();
    out
}

/// bytes of a source, for the progress
pub(crate) fn source_size(src: &Source) -> u64 {
    match src.kind {
        Kind::Mbox | Kind::Eml => fs::metadata(&src.path).map(|m| m.len()).unwrap_or(0),
        Kind::Maildir | Kind::EmlDir => mail_files(src)
            .iter()
            .filter_map(|(p, _)| fs::metadata(p).ok())
            .map(|m| m.len())
            .sum(),
    }
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
