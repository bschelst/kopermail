// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sample files of PST_SAMPLES through the read path of the app: folders, lists,
//! opened mails, attachments and mime copies. Every file ends in time and never
//! panics; the sound ones read without one error. Runs with --ignored only.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use pstmail::Cancel;

const LIMIT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Read {
    folders: Vec<(String, Vec<String>)>,
    errors: Vec<String>,
}

fn read_all(path: &Path) -> Read {
    let mut r = Read::default();
    let cancel = Cancel::default();
    if let Err(e) = pstmail::open_info(path) {
        r.errors.push(format!("open: {e:#}"));
        return r;
    }
    let folders = match pstmail::folders(path) {
        Ok(f) => f,
        Err(e) => {
            r.errors.push(format!("folders: {e:#}"));
            return r;
        }
    };
    for f in folders {
        let list = match pstmail::list_messages(path, 0, f.nid, &cancel) {
            Ok((list, _)) => list,
            Err(e) => {
                r.errors.push(format!("list {}: {e:#}", f.name));
                Vec::new()
            }
        };
        for m in &list {
            let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&m.id) else { continue };
            match pstmail::open_mail(path, 0, nid) {
                Ok(o) => {
                    for a in &o.attachments {
                        if let Err(e) = pstmail::attachment_bytes(path, nid, &a.id) {
                            r.errors.push(format!("attachment {} of {}: {e:#}", a.name, m.subject));
                        }
                    }
                }
                Err(e) => r.errors.push(format!("open {}: {e:#}", m.subject)),
            }
            if let Err(e) = pstmail::mail_as_mime(path, nid) {
                r.errors.push(format!("mime {}: {e:#}", m.subject));
            }
        }
        r.folders.push((f.name, list.into_iter().map(|m| m.subject).collect()));
    }
    r
}

fn guarded(path: &Path) -> Result<Read, String> {
    let (tx, rx) = mpsc::channel();
    let p = path.to_owned();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let _ = tx.send(std::panic::catch_unwind(|| read_all(&p)).map_err(|_| "panicked".to_owned()));
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(LIMIT).unwrap_or_else(|_| Err(format!("no end after {LIMIT:?}")))
}

/// Files that must read without an error: all but the damaged ones of the corpus.
fn sound(name: &str) -> bool {
    !name.starts_with("nc-damaged") || name.contains("bytes-appended") || name.contains("used-space-free") || name.contains("reference-count")
}

#[test]
#[ignore]
fn every_sample_reads_through_the_app_path() {
    let Some(dir) = std::env::var_os("PST_SAMPLES").map(PathBuf::from) else { return };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "pst")).collect();
    files.sort();
    let mut failed = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        match guarded(f) {
            Ok(r) if sound(&name) && !r.errors.is_empty() => {
                println!("FAIL {name}\n    {}", r.errors.join("\n    "));
                failed.push(name);
            }
            Ok(r) => {
                let mails: usize = r.folders.iter().map(|f| f.1.len()).sum();
                println!("ok   {name}: {} folders, {mails} mails, {} errors", r.folders.len(), r.errors.len());
            }
            Err(e) => {
                println!("FAIL {name}: {e}");
                failed.push(name);
            }
        }
    }
    let mixed = guarded(&dir.join("nc-sound_mixed.pst")).unwrap();
    let mails: usize = mixed.folders.iter().map(|f| f.1.len()).sum();
    assert_eq!((mixed.folders.len(), mails), (8, 6));
    assert!(mixed.folders.iter().any(|f| f.1.iter().any(|s| s == "Invoice März")));
    assert!(failed.is_empty(), "failed: {failed:?}");
    // the attached mails go all the way down: 64 levels
    let deep = dir.join("nc-hostile_attached-64-deep.pst");
    let folder = pstmail::folders(&deep).unwrap().into_iter().find(|f| f.total > 0).unwrap();
    let (list, _) = pstmail::list_messages(&deep, 0, folder.nid, &Cancel::default()).unwrap();
    let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&list[0].id) else { panic!() };
    let mime = pstmail::mail_as_mime(&deep, nid).unwrap();
    let levels = String::from_utf8_lossy(&mime.bytes).matches("Content-Type: message/rfc822").count();
    assert_eq!(levels, 64, "{} bytes", mime.bytes.len());
}

/// The same contact in an ANSI and in a Unicode file: the same Japanese names.
#[test]
#[ignore]
fn ansi_and_unicode_give_the_same_names() {
    let Some(dir) = std::env::var_os("PST_SAMPLES").map(PathBuf::from) else { return };
    let ansi = guarded(&dir.join("bv-contacts97-2002.pst")).unwrap();
    let wide = guarded(&dir.join("bv-contacts.pst")).unwrap();
    println!("ansi {:?}\nwide {:?}", ansi.folders, wide.folders);
    assert!(ansi.errors.is_empty() && wide.errors.is_empty());
    for (name, items) in &ansi.folders {
        let same = wide.folders.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no folder {name:?} in the Unicode file"));
        assert_eq!(items, &same.1, "{name}");
    }
    assert!(ansi.folders.iter().any(|(n, _)| n.contains("連絡先")));
}

#[test]
#[ignore]
fn categories_come_along_in_the_list() {
    let Some(dir) = std::env::var_os("PST_SAMPLES").map(PathBuf::from) else { return };
    for file in ["nc-sound_mixed.pst", "nc-sound_mixed-ansi.pst"] {
        let path = dir.join(file);
        let cancel = Cancel::default();
        let mut found = None;
        for f in pstmail::folders(&path).unwrap() {
            let (list, _) = pstmail::list_messages(&path, 0, f.nid, &cancel).unwrap();
            if let Some(m) = list.into_iter().find(|m| m.subject.starts_with("Invoice")) {
                found = Some(m);
            }
        }
        let m = found.unwrap_or_else(|| panic!("{file}: no invoice mail"));
        println!("{file}: categories {:?}", m.categories);
        // the corpus says the invoice has categories, the others have none
        assert!(!m.categories.is_empty(), "{file}");
    }
}

#[test]
#[ignore]
fn a_contact_opens_as_a_card() {
    let Some(dir) = std::env::var_os("PST_SAMPLES").map(PathBuf::from) else { return };
    for file in ["nc-sound_mixed.pst", "nc-sound_mixed-ansi.pst"] {
        let path = dir.join(file);
        let cancel = Cancel::default();
        let contacts = pstmail::folders(&path).unwrap().into_iter().find(|f| f.name == "Contacts").unwrap();
        let (list, _) = pstmail::list_messages(&path, 0, contacts.nid, &cancel).unwrap();
        let m = list.first().unwrap_or_else(|| panic!("{file}: no contact"));
        let Some(pstmail::PstId::Mail { nid, .. }) = pstmail::parse_id(&m.id) else { panic!("{file}: id") };
        let text = pstmail::open_mail(&path, 0, nid).unwrap().body.text;
        println!("{file}:\n{text}");
        assert!(text.contains("Name: Erica Mustermann"), "{file}");
        assert!(text.contains("Email: erica@example.com"), "{file}");
    }
}
