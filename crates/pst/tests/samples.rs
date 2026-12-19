// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Real sample files, read with everything in them: PST_SAMPLES points to the folder.
//! Files named nc-* come with a manifest.json that says what a reader must do; the
//! other files must read without damage and, when PST_LSPST points to a lister
//! program, give the same folders and items as it. Runs with --ignored only.

#[path = "common/walk.rs"]
mod walk;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use walk::Outcome;

/// one file may take this long, a sound reader needs far less
const LIMIT: Duration = Duration::from_secs(10);

fn samples() -> Option<PathBuf> {
    std::env::var_os("PST_SAMPLES").map(PathBuf::from)
}

/// Reads a file in its own thread: a panic or a hang is a failure, not a crash.
fn read_guarded(path: &Path) -> Result<(Outcome, Duration), String> {
    let (tx, rx) = mpsc::channel();
    let p = path.to_owned();
    let start = Instant::now();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let r = std::panic::catch_unwind(|| walk::read_all(&p));
            let _ = tx.send(r.map_err(|_| "panicked".to_owned()));
        })
        .map_err(|e| e.to_string())?;
    match rx.recv_timeout(LIMIT) {
        Ok(Ok(o)) => Ok((o, start.elapsed())),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(format!("no end after {LIMIT:?}")),
    }
}

/// "6 messages in 8 folders" out of the expected text, when it says so.
fn expected_counts(text: &str) -> Option<(usize, usize)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let num = |w: &str| w.replace(',', "").parse::<usize>().ok();
    let at = words.windows(5).position(|w| w[1] == "messages" && w[2] == "in" && w[4] == "folders")?;
    Some((num(words[at])?, num(words[at + 3])?))
}

fn check_case(dir: &Path, case: &serde_json::Value) -> Result<String, String> {
    let rel = case["path"].as_str().unwrap_or_default();
    let name = format!("nc-{}", rel.trim_start_matches("files/").replace('/', "_"));
    let (open, read, expected) = (case["open"].as_str().unwrap_or(""), case["read"].as_str().unwrap_or(""), case["expected"].as_str().unwrap_or(""));
    let (o, took) = read_guarded(&dir.join(&name)).map_err(|e| format!("{name}: {e}"))?;
    let mut wrong = Vec::new();
    match (open, o.opened.is_ok()) {
        ("yes", false) => wrong.push(format!("does not open: {:?}", o.opened)),
        ("no", true) => wrong.push("opens, should be refused".into()),
        _ => {}
    }
    if o.opened.is_ok() {
        match (read, o.damage.is_empty()) {
            ("complete", false) => wrong.push(format!("damage: {:?}", o.damage)),
            ("damage", true) => wrong.push("no damage found".into()),
            _ => {}
        }
    }
    if let Some((messages, folders)) = expected_counts(expected)
        && (o.messages, o.folders) != (messages, folders)
    {
        wrong.push(format!("{} messages in {} folders, expected {messages} in {folders}", o.messages, o.folders));
    }
    let line = format!("{name}: open {open} read {read} -> opened {} damage {} ({took:.1?})", o.opened.is_ok(), o.damage.len());
    if wrong.is_empty() { Ok(line) } else { Err(format!("{line}\n    {}", wrong.join("\n    "))) }
}

#[test]
#[ignore]
fn corpus_files_do_what_the_manifest_says() {
    let Some(dir) = samples() else { return };
    let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut failed = Vec::new();
    for case in manifest["files"].as_array().unwrap() {
        match check_case(&dir, case) {
            Ok(line) => println!("ok   {line}"),
            Err(line) => {
                println!("FAIL {line}");
                failed.push(line);
            }
        }
    }
    assert!(failed.is_empty(), "{} files not as the manifest says", failed.len());
}

/// Folder name -> item count and the subjects, as the lister prints them.
fn listed(lister: &str, path: &Path) -> Vec<(String, Vec<String>)> {
    let out = std::process::Command::new(lister).arg(path).output().unwrap();
    let mut folders: Vec<(String, Vec<String>)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(name) = line.strip_prefix("Folder \"").and_then(|l| l.strip_suffix('"')) {
            folders.push((name.to_owned(), Vec::new()));
        } else if line.contains('\t')
            && let Some(f) = folders.last_mut()
        {
            let subject = line.split('\t').find_map(|p| p.strip_prefix("Subject: ")).unwrap_or_default();
            f.1.push(subject.to_owned());
        }
    }
    folders
}

/// Text the lister could not decode (an 8 bit name it printed as is).
fn undecoded(s: &str) -> bool {
    s.chars().any(|c| c == '\u{FFFD}' || ('\u{80}'..='\u{9F}').contains(&c))
}

/// Differences between our reading and the list of the outside program: its folders
/// must be there, its items too (it may put an item under another folder then the
/// table has it, and leaves out kinds it does not know, so we may have more).
fn compare(o: &Outcome, theirs: &[(String, Vec<String>)]) -> Vec<String> {
    let mut diff = Vec::new();
    for (name, _) in theirs.iter().filter(|(n, _)| !undecoded(n)) {
        if !o.tree.iter().any(|f| &f.name == name) {
            diff.push(format!("folder {name:?} missing"));
        }
    }
    let all: Vec<&str> = o.tree.iter().flat_map(|f| f.subjects.iter().map(|s| s.trim())).collect();
    let listed: Vec<&String> = theirs.iter().flat_map(|(_, items)| items).collect();
    if all.len() < listed.len() {
        diff.push(format!("{} items, lister has {}", all.len(), listed.len()));
    }
    for s in listed.iter().filter(|s| !s.is_empty() && !undecoded(s)) {
        if !all.contains(&s.trim()) {
            diff.push(format!("subject {s:?} missing"));
        }
    }
    diff
}

#[test]
#[ignore]
fn other_samples_read_like_the_lister() {
    let Some(dir) = samples() else { return };
    let lister = std::env::var("PST_LSPST").ok();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| x == "pst") && !p.file_name().unwrap().to_string_lossy().starts_with("nc-"));
    files.sort();
    let mut failed = Vec::new();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let (o, took) = match read_guarded(&f) {
            Ok(r) => r,
            Err(e) => {
                failed.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mut wrong: Vec<String> = o.damage.clone();
        if let Err(e) = &o.opened {
            wrong.push(format!("does not open: {e}"));
        }
        if let Some(l) = &lister {
            wrong.extend(compare(&o, &listed(l, &f)));
        }
        let line = format!("{name}: {} folders, {} items, {} attachments ({took:.1?})", o.folders, o.messages, o.attachments);
        if wrong.is_empty() {
            println!("ok   {line}");
        } else {
            println!("FAIL {line}\n    {}", wrong.join("\n    "));
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}

/// PST_DUMP=<file>: every folder with its properties and the items in it, to look at.
#[test]
#[ignore]
fn dump_one_file() {
    let Some(path) = std::env::var_os("PST_DUMP") else { return };
    let pst = pst::Pst::open(&path).unwrap();
    println!("store: {:?}", pst.store_properties().map(|p| p.iter().map(|(i, v)| format!("{i:#06x}={}", short(v))).collect::<Vec<_>>()));
    let mut todo = vec![pst.ipm_subtree().unwrap()];
    let mut seen = std::collections::HashSet::new();
    while let Some(f) = todo.pop() {
        if !seen.insert(f) {
            continue;
        }
        let p = pst.folder_properties(f).map(|p| p.iter().map(|(i, v)| format!("{i:#06x}={}", short(v))).collect::<Vec<_>>());
        println!("folder {f:#x}: {p:?}");
        if let Ok(Some(t)) = pst.contents_table(f) {
            for r in t.rows() {
                let m = pst.message(r.id()).map(|m| m.properties().iter().filter(|(i, _)| [0x001A, 0x0037, 0x0E07, 0x3FFD, 0x3FDE].contains(i)).map(|(i, v)| format!("{i:#06x}={}", short(v))).collect::<Vec<_>>());
                println!("  item {:#x}: {m:?}", r.id());
            }
        }
        if let Ok(Some(t)) = pst.hierarchy_table(f) {
            todo.extend(t.rows().iter().map(|r| r.id()));
        }
    }
}

fn short(v: &pst::PropertyValue) -> String {
    let s = format!("{v:?}");
    s.chars().take(90).collect()
}
