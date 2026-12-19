// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A written file checked by an outside reader program: PST_READPST points to the one
//! that unpacks a file to .eml files, PST_LSPST to the one that lists it (optional).
//! Runs with --ignored only.

use std::path::Path;
use std::process::Command;

use pst::Crypt;
use pst::write::{AttachmentContent, NewAttachment, NewMessage, NewRecipient, Writer, WriterOptions};

fn write(path: &Path, crypt: Crypt) {
    let mut w = Writer::create(path, &WriterOptions { display_name: "Outside check".into(), crypt }).unwrap();
    let inbox = w.folder_path(&["Inbox"], "IPF.Note").unwrap();
    let sub = w.folder_path(&["Work", "Projects"], "IPF.Note").unwrap();
    for k in 0..40 {
        let m = NewMessage {
            subject: format!("Mail {k} café"),
            sender_name: "Ann".into(),
            sender_email: "ann@example.org".into(),
            body: format!("body {k}\n") + &"line\n".repeat(if k == 3 { 4000 } else { 3 }),
            delivery_time: 133_000_000_000_000_000,
            recipients: vec![NewRecipient { name: "Bob".into(), email: "bob@example.org".into(), ..Default::default() }],
            attachments: if k % 10 == 0 {
                vec![NewAttachment { filename: format!("file{k}.bin"), content: AttachmentContent::Bytes(vec![k as u8; 1_100_000]), ..Default::default() }]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        w.add_message(inbox, m.clone()).unwrap();
    }
    w.add_message(sub, NewMessage { subject: "Projectplan".into(), body: "plan".into(), ..Default::default() }).unwrap();
    w.add_message(inbox, wrapper()).unwrap();
    w.finish().unwrap();
}

/// A mail with an inline picture and an attached mail in it.
fn wrapper() -> NewMessage {
    let inner = NewMessage { subject: "Inner mail".into(), body: "inner text".into(), ..Default::default() };
    let picture = NewAttachment {
        filename: "dot.png".into(),
        mime_type: "image/png".into(),
        content_id: Some("pic1".into()),
        content: AttachmentContent::Bytes(b"\x89PNG\r\n\x1a\n".to_vec()),
        ..Default::default()
    };
    let attached = NewAttachment { filename: "Inner mail".into(), content: AttachmentContent::Message(Box::new(inner)), ..Default::default() };
    NewMessage {
        subject: "Wrapper".into(),
        body: "see the picture".into(),
        html: Some("<p>see <img src=\"cid:pic1\"></p>".into()),
        attachments: vec![picture, attached],
        ..Default::default()
    }
}

#[test]
#[ignore]
fn outside_reader_reads_what_we_write() {
    for crypt in [Crypt::None, Crypt::Permute, Crypt::Cyclic] {
        check(crypt);
    }
}

fn check(crypt: Crypt) {
    let Ok(reader) = std::env::var("PST_READPST") else { return };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("check.pst");
    write(&file, crypt);
    if let Ok(keep) = std::env::var("PST_KEEP") {
        std::fs::copy(&file, format!("{keep}.{crypt:?}")).unwrap();
    }
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let run = Command::new(&reader).arg("-D").arg("-e").arg("-j").arg("0").arg("-o").arg(&out).arg(&file).output().unwrap();
    let log = String::from_utf8_lossy(&run.stdout).into_owned() + &String::from_utf8_lossy(&run.stderr);
    println!("{log}");
    assert!(run.status.success(), "the outside reader failed: {log}");
    let mut mails = Vec::new();
    let mut stack = vec![out.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else if e.path().extension().is_some_and(|x| x == "eml") {
                mails.push(std::fs::read(e.path()).unwrap());
            }
        }
    }
    assert_eq!(mails.len(), 42, "{log}");
    let wrapper = mails.iter().map(|m| String::from_utf8_lossy(m)).find(|m| m.contains("Subject: Wrapper")).expect("the wrapper mail");
    assert!(wrapper.contains("Inner mail") && wrapper.contains("inner text"), "{wrapper}");
    assert!(wrapper.contains("pic1") && wrapper.contains("image/png"), "{wrapper}");
    if let Ok(lister) = std::env::var("PST_LSPST") {
        let run = Command::new(lister).arg(&file).output().unwrap();
        let list = String::from_utf8_lossy(&run.stdout);
        println!("{list}");
        assert!(list.contains("Mail 0") && list.contains("Projectplan"));
    }
}
