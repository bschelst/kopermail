// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Write a file with folders, many messages, big bodies and attachments, then read it
//! back with the reader of this crate.

use pst::write::{AttachmentContent, NewAttachment, NewMessage, NewRecipient, RecipientKind, Writer, WriterOptions};
use pst::{AttachmentData, Crypt, Pst, PropertyValue};

const MESSAGES: usize = 1200;

fn text(p: &pst::Properties, id: u16) -> String {
    p.get(id).and_then(PropertyValue::as_str).unwrap_or_default().to_owned()
}

fn bytes(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn message(k: usize) -> NewMessage {
    let mut m = NewMessage {
        subject: format!("Bericht {k} Ω café"),
        sender_name: "Ann Peeters".into(),
        sender_email: "ann@example.org".into(),
        body: format!("body {k} ") + &"x".repeat(if k.is_multiple_of(100) { 20_000 } else { 10 }),
        delivery_time: 133_000_000_000_000_000 + k as i64,
        flags: if k.is_multiple_of(2) { 1 } else { 0 },
        recipients: vec![
            NewRecipient { name: "Bob".into(), email: "bob@example.org".into(), kind: RecipientKind::To, ..Default::default() },
            NewRecipient { name: String::new(), email: "cid@example.org".into(), kind: RecipientKind::Cc, ..Default::default() },
        ],
        ..Default::default()
    };
    if k % 300 == 7 {
        m.html = Some(format!("<b>wereld {k}</b>"));
        m.attachments = vec![
            NewAttachment { filename: "small.txt".into(), mime_type: "text/plain".into(), content: AttachmentContent::Bytes(b"hi".to_vec()), ..Default::default() },
            NewAttachment { filename: "mid.bin".into(), content: AttachmentContent::Bytes(bytes(50_000, k as u32)), ..Default::default() },
            NewAttachment { filename: "big.bin".into(), content: AttachmentContent::Bytes(bytes(1_300_000, 9)), ..Default::default() },
        ];
    }
    m
}

fn write_file(path: &std::path::Path, crypt: Crypt, count: usize) {
    let mut w = Writer::create(path, &WriterOptions { display_name: "Test export".into(), crypt }).unwrap();
    let inbox = w.folder_path(&["Inbox"], "IPF.Note").unwrap();
    let projects = w.folder_path(&["Work", "Projects"], "IPF.Note").unwrap();
    w.folder_path(&["Empty"], "IPF.Note").unwrap();
    for k in 0..count {
        w.add_message(inbox, message(k)).unwrap();
    }
    let inner = NewMessage { subject: "inner mail".into(), body: "inside".into(), ..Default::default() };
    let outer = NewMessage {
        subject: "Projectplan Ω".into(),
        attachments: vec![
            NewAttachment { filename: "report.pdf".into(), content: AttachmentContent::Bytes(b"%PDF-1.4\n".to_vec()), ..Default::default() },
            NewAttachment { filename: "fwd.eml".into(), content: AttachmentContent::Message(Box::new(inner)), ..Default::default() },
        ],
        ..Default::default()
    };
    w.add_message(projects, outer.clone()).unwrap();
    // bad input is refused, the file stays good
    assert!(w.create_folder(inbox, "", "IPF.Note").is_err());
    assert!(w.add_message(0x122, outer.clone()).is_err());
    w.finish().unwrap();
}

fn subfolder(pst: &Pst, parent: u32, name: &str) -> u32 {
    let t = pst.hierarchy_table(parent).unwrap().unwrap();
    for r in t.rows() {
        if t.get(r, 0x3001).unwrap().and_then(|v| v.as_str().map(str::to_owned)).as_deref() == Some(name) {
            return r.id;
        }
    }
    panic!("no folder {name}");
}

#[test]
fn many_messages_go_round() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.pst");
    write_file(&path, Crypt::None, MESSAGES);
    let pst = Pst::open(&path).unwrap();
    assert_eq!(text(&pst.store_properties().unwrap(), 0x3001), "Test export");
    let top = pst.ipm_subtree().unwrap();
    assert_eq!(top, 0x8022);
    let inbox = subfolder(&pst, top, "Inbox");
    let fp = pst.folder_properties(inbox).unwrap();
    assert_eq!(fp.get(0x3602).and_then(PropertyValue::as_i32), Some(MESSAGES as i32));
    assert_eq!(fp.get(0x3603).and_then(PropertyValue::as_i32), Some((MESSAGES / 2) as i32));
    let table = pst.contents_table(inbox).unwrap().unwrap();
    assert_eq!(table.rows().len(), MESSAGES);
    let mut seen = 0;
    for (k, row) in table.rows().iter().enumerate() {
        let subject = table.get(row, 0x0037).unwrap().unwrap();
        assert_eq!(subject.as_str(), Some(format!("Bericht {k} Ω café").as_str()));
        if k % 100 != 0 && k % 300 != 7 {
            continue;
        }
        let m = pst.message(row.id).unwrap();
        assert_eq!(text(m.properties(), 0x0C1A), "Ann Peeters");
        assert!(text(m.properties(), 0x1000).starts_with(&format!("body {k} ")));
        let rt = m.recipient_table().unwrap().unwrap();
        assert_eq!(rt.rows().len(), 2);
        let mail = rt.get(&rt.rows()[1], 0x3003).unwrap().unwrap();
        assert_eq!(mail.as_str(), Some("cid@example.org"));
        if k % 300 == 7 {
            let at = m.attachment_table().unwrap().unwrap();
            assert_eq!(at.rows().len(), 3);
            let big = m.attachment(at.rows()[2].id).unwrap();
            assert_eq!(big.data_size().unwrap(), 1_300_000);
            assert_eq!(m.attachment(at.rows()[0].id).unwrap().data_size().unwrap(), 2);
            match big.data().unwrap() {
                AttachmentData::Binary(b) => assert_eq!(b, bytes(1_300_000, 9)),
                _ => panic!("no bytes"),
            }
            let mid = m.attachment(at.rows()[1].id).unwrap();
            assert!(matches!(mid.data().unwrap(), AttachmentData::Binary(b) if b == bytes(50_000, k as u32)));
            assert_eq!(m.properties().get(0x1013).and_then(PropertyValue::as_bytes), Some(format!("<b>wereld {k}</b>").as_bytes()));
            seen += 1;
        }
    }
    assert_eq!(seen, 4);
    let work = subfolder(&pst, top, "Work");
    let projects = subfolder(&pst, work, "Projects");
    let t = pst.contents_table(projects).unwrap().unwrap();
    let m = pst.message(t.rows()[0].id).unwrap();
    let at = m.attachment_table().unwrap().unwrap();
    match m.attachment(at.rows()[1].id).unwrap().data().unwrap() {
        AttachmentData::Message(inner) => assert_eq!(text(inner.properties(), 0x0037), "inner mail"),
        _ => panic!("no embedded mail"),
    }
    let empty = subfolder(&pst, top, "Empty");
    assert_eq!(pst.contents_table(empty).unwrap().unwrap().rows().len(), 0);
    subfolder(&pst, top, "Deleted Items");
}

#[test]
fn encoded_files_go_round() {
    for crypt in [Crypt::Permute, Crypt::Cyclic] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pst");
        write_file(&path, crypt, 20);
        let pst = Pst::open(&path).unwrap();
        assert_eq!(pst.crypt(), crypt);
        let inbox = subfolder(&pst, pst.ipm_subtree().unwrap(), "Inbox");
        let t = pst.contents_table(inbox).unwrap().unwrap();
        assert_eq!(t.rows().len(), 20);
        let m = pst.message(t.rows()[7].id).unwrap();
        assert!(text(m.properties(), 0x1000).starts_with("body 7"));
        let at = m.attachment_table().unwrap().unwrap();
        assert!(matches!(m.attachment(at.rows()[2].id).unwrap().data().unwrap(), AttachmentData::Binary(b) if b.len() == 1_300_000));
    }
}

#[test]
fn big_file_gets_its_free_map_page() {
    // past 128 AMap sections (about 32 MB) the first FMap page comes in
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.pst");
    let mut w = Writer::create(&path, &WriterOptions::default()).unwrap();
    let inbox = w.folder_path(&["Inbox"], "IPF.Note").unwrap();
    for k in 0..30 {
        let a = NewAttachment { filename: "f".into(), content: AttachmentContent::Bytes(bytes(1_200_000, k + 1)), ..Default::default() };
        w.add_message(inbox, NewMessage { subject: format!("big {k}"), attachments: vec![a], ..Default::default() }).unwrap();
    }
    w.finish().unwrap();
    let file = std::fs::read(&path).unwrap();
    let section = 253_952usize;
    let fmap = 0x4400 + 128 * section + 1024; // after its AMap and PMap
    assert!(file.len() > fmap + 512);
    assert_eq!(file[fmap + 496], 0x82);
    assert_eq!(pst::crc32(&file[fmap..fmap + 496]).to_le_bytes(), file[fmap + 500..fmap + 504]);
    assert_eq!((file.len() - 0x4400) % section, 0);
    let pst = Pst::open(&path).unwrap();
    let t = pst.contents_table(inbox).unwrap().unwrap();
    let m = pst.message(t.rows()[29].id).unwrap();
    let at = m.attachment_table().unwrap().unwrap();
    assert!(matches!(m.attachment(at.rows()[0].id).unwrap().data().unwrap(), AttachmentData::Binary(b) if b == bytes(1_200_000, 30)));
}
