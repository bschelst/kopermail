// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Checks on what the writer puts in the file, read back with the reader layers.

use super::*;
use crate::ndb::reader::Ndb;

fn file_with_one_mail(path: &Path) -> (u32, u32) {
    let mut w = Writer::create(path, &WriterOptions::default()).unwrap();
    let top = w.ipm_subtree();
    let inbox = w.create_folder(top, "Inbox", "IPM.Note").unwrap();
    let att = NewAttachment {
        filename: "a.bin".into(),
        mime_type: "application/octet-stream".into(),
        content_id: Some("pic1".into()),
        content: AttachmentContent::Bytes(vec![7u8; 20_000]),
        properties: Vec::new(),
    };
    let m = NewMessage { subject: "big".into(), body: "x".repeat(10_000), attachments: vec![att], ..Default::default() };
    let id = w.add_message(inbox, m).unwrap();
    w.finish().unwrap();
    (inbox, id)
}

#[test]
fn queues_ids_and_subnodes_follow_the_spec() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.pst");
    let (inbox, msg) = file_with_one_mail(&path);
    let ndb = Ndb::open(&path, crate::DEFAULT_MAX_VALUE).unwrap();
    // empty queues still have a data block of 0 bytes
    for q in [nid::SEARCH_MANAGEMENT_QUEUE, nid::SEARCH_ACTIVITY_LIST] {
        let e = ndb.node(q).unwrap();
        assert_ne!(e.bid_data, 0);
        assert!(ndb.block(e.bid_data).unwrap().is_empty());
    }
    // rgnid holds the last index given out: 0x401..0x403 are the fixed folders
    let rgnid = ndb.header.rgnid;
    assert_eq!(inbox, nid::make(nid::TYPE_NORMAL_FOLDER, 0x404));
    assert_eq!(rgnid[usize::from(nid::TYPE_NORMAL_FOLDER)], 0x404);
    assert_eq!(msg, nid::make(nid::TYPE_NORMAL_MESSAGE, 0x10001));
    assert_eq!(rgnid[usize::from(nid::TYPE_NORMAL_MESSAGE)], 0x10001);
    // subnodes are local, the counters of their types are not touched
    assert_eq!(rgnid[usize::from(nid::TYPE_ATTACHMENT)], 0x400);
    assert_eq!(rgnid[usize::from(nid::TYPE_LTP)], 0x400);
    let subs = ndb.subnodes(ndb.node(msg).unwrap().bid_sub).unwrap();
    assert!(subs.contains_key(&nid::make(nid::TYPE_ATTACHMENT, 0x401)));
    assert!(subs.keys().any(|k| nid::kind(*k) == nid::TYPE_LTP));
}

#[test]
fn inline_attachment_gets_the_mhtml_flag() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.pst");
    let (_, msg) = file_with_one_mail(&path);
    let pst = crate::Pst::open(&path).unwrap();
    let m = pst.message(msg).unwrap();
    let table = m.attachment_table().unwrap().unwrap();
    let a = m.attachment(table.rows()[0].id()).unwrap();
    assert_eq!(a.properties().get(ATTACH_FLAGS).and_then(PropertyValue::as_i32), Some(4));
    assert_eq!(a.data_size().unwrap(), 20_000);
}

#[test]
fn an_existing_file_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("there.pst");
    std::fs::write(&path, b"keep me").unwrap();
    assert!(matches!(Writer::create(&path, &WriterOptions::default()), Err(Error::Io(_))));
    assert_eq!(std::fs::read(&path).unwrap(), b"keep me");
}

#[cfg(unix)]
#[test]
fn only_the_owner_may_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mine.pst");
    Writer::create(&path, &WriterOptions::default()).unwrap().finish().unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}
