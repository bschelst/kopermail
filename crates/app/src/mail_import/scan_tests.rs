// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn maildir(at: &Path) {
    for d in ["cur", "new", "tmp"] {
        fs::create_dir_all(at.join(d)).unwrap();
    }
}

#[test]
fn finds_maildir_with_subfolders() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Maildir");
    maildir(&root);
    maildir(&root.join(".Sent"));
    maildir(&root.join(".Archive.2020"));
    write(&root.join("cur/1.host:2,S"), "Subject: a\n\nx");
    write(&root.join("new/2.host"), "Subject: b\n\nx");
    write(&root.join("tmp/3.host"), "Subject: c\n\nx");
    let got = discover(&root).unwrap();
    let names: Vec<Vec<String>> = got.iter().map(|s| s.names.clone()).collect();
    assert_eq!(
        names,
        vec![
            vec!["Inbox".to_string()],
            vec!["Archive".into(), "2020".into()],
            vec!["Sent".into()]
        ]
    );
    let files = mail_files(&got[0]);
    assert_eq!(files.len(), 2, "tmp is left out");
    assert!(
        files
            .iter()
            .any(|(p, new)| *new && p.ends_with("new/2.host"))
    );
}

#[test]
fn thunderbird_profile_only_mail_and_no_msf() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(&root.join("prefs.js"), "user_pref();");
    write(&root.join("cache2/big"), "From x 10:00\n");
    write(
        &root.join("Mail/Local Folders/Inbox"),
        "From x Mon Jan  1 10:00:00 2024\nA: b\n\nc\n",
    );
    write(&root.join("Mail/Local Folders/Inbox.msf"), "// index");
    write(
        &root.join("Mail/Local Folders/Inbox.sbd/Work"),
        "From x Mon Jan  1 10:00:00 2024\nA: b\n\nc\n",
    );
    write(&root.join("Mail/Local Folders/filterlog.html"), "<p>");
    write(
        &root.join("ImapMail/imap.example.com/INBOX"),
        "From x Mon Jan  1 10:00:00 2024\nA: b\n\nc\n",
    );
    let got = discover(root).unwrap();
    let names: Vec<String> = got.iter().map(|s| s.names.join("/")).collect();
    assert_eq!(
        names,
        vec![
            "Local Folders/Inbox",
            "Local Folders/Inbox/Work",
            "imap_example_com/INBOX"
        ]
    );
    assert!(got.iter().all(|s| s.kind == Kind::Mbox));
}

#[test]
fn eml_folder_and_single_files() {
    let t = tempfile::tempdir().unwrap();
    write(&t.path().join("Saved/a.eml"), "Subject: a\n\nx");
    write(&t.path().join("Saved/notes.txt"), "no mail");
    let got = discover(&t.path().join("Saved")).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].kind, Kind::EmlDir);
    assert_eq!(mail_files(&got[0]).len(), 1);
    let one = discover(&t.path().join("Saved/a.eml")).unwrap();
    assert_eq!(one[0].kind, Kind::Eml);
    assert!(discover(&t.path().join("Saved/notes.txt")).is_err());
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed() {
    let t = tempfile::tempdir().unwrap();
    let outside = t.path().join("outside");
    write(&outside.join("secret.eml"), "Subject: x\n\ny");
    write(
        &outside.join("box"),
        "From x Mon Jan  1 10:00:00 2024\nA: b\n\nc\n",
    );
    let root = t.path().join("picked");
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("box"), root.join("box")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.eml"), root.join("s.eml")).unwrap();
    assert!(discover(&root).unwrap().is_empty());
    assert!(discover(&root.join("box")).is_err());
}

#[test]
fn names_are_cleaned() {
    assert_eq!(clean_name("a/b\\c.d"), "a_b_c_d");
    assert_eq!(clean_name("all*mail 100%"), "all_mail 100");
    assert_eq!(clean_name("  \u{7} "), "Folder");
    assert_eq!(clean_name(&"x".repeat(500)).len(), MAX_NAME);
}
