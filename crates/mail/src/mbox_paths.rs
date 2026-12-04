// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! File names for an .mbox export: a folder name made safe for Linux, Windows and
//! macOS, and the tree of an account as relative paths (Inbox.mbox, Inbox/Sub.mbox).

use std::collections::HashSet;
use std::path::PathBuf;

use outlook_core::Folder;

/// one part of a path is cut at this many characters
const MAX_PART: usize = 80;
/// folders deeper then this start again at the top, so a path stays short
const MAX_DEPTH: usize = 12;

const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A name that is fine as one file or folder name everywhere: no separators, no
/// characters windows refuses, no leading dot (so no "." or ".."), no reserved device
/// name, no dot or space at the end, not too long, never empty.
pub fn safe_name(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(MAX_PART)
        .collect();
    let trimmed = mapped.trim().trim_end_matches(['.', ' ']).trim_start_matches('.');
    let mut out = trimmed.trim().to_owned();
    if out.is_empty() {
        out = "folder".into();
    }
    let stem = out.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    out
}

/// The .mbox file name for one folder export.
pub fn file_name(folder: &str) -> String {
    format!("{}.mbox", safe_name(folder))
}

/// Every folder with the relative path of its .mbox: a subfolder goes in a directory
/// named after its parent. Two folders with the same safe name get " (2)", " (3)".
/// Windows does not see case, so "Inbox" and "INBOX" count as the same name.
pub fn tree_paths(folders: &[Folder]) -> Vec<(String, PathBuf)> {
    let mut used: HashSet<String> = HashSet::new();
    let mut dir_of: std::collections::HashMap<String, PathBuf> = Default::default();
    let mut out = Vec::new();
    for f in parents_first(folders) {
        let parent_dir = f
            .parent_id
            .as_deref()
            .and_then(|p| dir_of.get(p).cloned())
            .unwrap_or_default();
        let depth = parent_dir.components().count();
        let base = if depth >= MAX_DEPTH { PathBuf::new() } else { parent_dir };
        let name = unique(&base, &safe_name(&f.name), &mut used);
        dir_of.insert(f.id.clone(), base.join(&name));
        out.push((f.id.clone(), base.join(format!("{name}.mbox"))));
    }
    out
}

fn unique(base: &std::path::Path, name: &str, used: &mut HashSet<String>) -> String {
    let key = |n: &str| base.join(n).to_string_lossy().to_lowercase();
    // the name is a dir (for subfolders) and a file with .mbox: both must be free,
    // a folder called "X.mbox" would else clash with the file of "X"
    let free = |n: &str, used: &HashSet<String>| {
        !used.contains(&key(n)) && !used.contains(&key(&format!("{n}.mbox")))
    };
    let mut pick = name.to_owned();
    let mut n = 2;
    while !free(&pick, used) {
        pick = format!("{name} ({n})");
        n += 1;
    }
    used.insert(key(&pick));
    used.insert(key(&format!("{pick}.mbox")));
    pick
}

/// The folders with every parent before its children; a loop in the parents or an
/// unknown parent makes a folder a top one.
fn parents_first(folders: &[Folder]) -> Vec<&Folder> {
    let known: HashSet<&str> = folders.iter().map(|f| f.id.as_str()).collect();
    let mut placed: HashSet<&str> = HashSet::new();
    let mut out: Vec<&Folder> = Vec::new();
    loop {
        let before = out.len();
        for f in folders {
            if placed.contains(f.id.as_str()) {
                continue;
            }
            let ready = match f.parent_id.as_deref() {
                Some(p) if known.contains(p) && p != f.id => placed.contains(p),
                _ => true,
            };
            if ready {
                placed.insert(&f.id);
                out.push(f);
            }
        }
        if out.len() == folders.len() {
            return out;
        }
        if out.len() == before {
            // only a loop is left: those go on top
            out.extend(folders.iter().filter(|f| !placed.contains(f.id.as_str())));
            return out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.into(),
            name: name.into(),
            unread: 0,
            parent_id: parent.map(str::to_owned),
            total: 0,
        }
    }

    #[test]
    fn names_lose_separators_and_traversal() {
        assert_eq!(safe_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_name(".."), "folder");
        assert_eq!(safe_name("."), "folder");
        assert_eq!(safe_name(".hidden"), "hidden");
        assert_eq!(safe_name("a\\b:c*d?e\"f<g>h|i"), "a_b_c_d_e_f_g_h_i");
        assert_eq!(safe_name("tab\there\u{0}"), "tab_here_");
        assert_eq!(safe_name("   "), "folder");
    }

    #[test]
    fn windows_reserved_and_trailing_dots() {
        assert_eq!(safe_name("CON"), "_CON");
        assert_eq!(safe_name("nul.txt"), "_nul.txt");
        assert_eq!(safe_name("Com1"), "_Com1");
        assert_eq!(safe_name("console"), "console");
        assert_eq!(safe_name("Notes. . ."), "Notes");
    }

    #[test]
    fn long_names_are_cut() {
        let long = "é".repeat(500);
        assert_eq!(safe_name(&long).chars().count(), MAX_PART);
        assert_eq!(file_name("Inbox"), "Inbox.mbox");
    }

    #[test]
    fn the_tree_mirrors_the_folders() {
        let fs = vec![
            folder("sub", "Project/Alpha", Some("inbox")),
            folder("inbox", "Inbox", None),
            folder("dup", "INBOX", None),
            folder("deep", "Deeper", Some("sub")),
            folder("odd", "Inbox.mbox", None),
        ];
        let paths: std::collections::HashMap<_, _> = tree_paths(&fs).into_iter().collect();
        assert_eq!(paths["inbox"], PathBuf::from("Inbox.mbox"));
        assert_eq!(paths["dup"], PathBuf::from("INBOX (2).mbox"));
        assert_eq!(paths["sub"], PathBuf::from("Inbox/Project_Alpha.mbox"));
        assert_eq!(paths["deep"], PathBuf::from("Inbox/Project_Alpha/Deeper.mbox"));
        assert_eq!(paths["odd"], PathBuf::from("Inbox.mbox (2).mbox"));
        for p in paths.values() {
            assert!(p.components().all(|c| matches!(c, std::path::Component::Normal(_))));
        }
    }

    #[test]
    fn a_parent_loop_does_not_hang() {
        let fs = vec![folder("a", "A", Some("b")), folder("b", "B", Some("a")), folder("c", "C", Some("c"))];
        assert_eq!(tree_paths(&fs).len(), 3);
    }

    #[test]
    fn very_deep_trees_stay_bounded() {
        let mut fs = vec![folder("0", "L0", None)];
        for i in 1..40 {
            fs.push(folder(&i.to_string(), &format!("L{i}"), Some(&(i - 1).to_string())));
        }
        let max = tree_paths(&fs).iter().map(|(_, p)| p.components().count()).max().unwrap();
        assert!(max <= MAX_DEPTH + 1, "{max}");
    }
}
