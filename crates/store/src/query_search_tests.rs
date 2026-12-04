// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use outlook_core::search_query::Day;
use outlook_core::{Folder, MessageBody};

fn today() -> Day {
    Day::new(2026, 12, 2).unwrap()
}

/// 2026-11-03 12:00 utc
const NOON: i64 = 20_760 * 86_400 + 12 * 3600;

fn add(s: &mut Store, id: &str, f: impl Fn(&mut MessageSummary)) {
    let mut m = MessageSummary {
        id: id.into(),
        folder_id: "inbox".into(),
        subject: "hello".into(),
        from: "Someone".into(),
        from_address: "someone@x.com".into(),
        preview: "nothing".into(),
        received: NOON,
        is_read: true,
        ..Default::default()
    };
    f(&mut m);
    s.upsert_messages(std::slice::from_ref(&m)).unwrap();
}

fn find(s: &Store, text: &str) -> Vec<String> {
    let q = Query::parse(text, today());
    let mut ids: Vec<String> = s
        .search_query(&q, 0, 100)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    ids.sort();
    ids
}

fn sample() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_folders(&[
        Folder {
            id: "inbox".into(),
            name: "Inbox".into(),
            ..Default::default()
        },
        Folder {
            id: "f-arch".into(),
            name: "Archive".into(),
            ..Default::default()
        },
    ])
    .unwrap();
    add(&mut s, "a", |m| {
        m.subject = "Quarterly report".into();
        m.from = "Ana Lopez".into();
        m.from_address = "ana@corp.com".into();
        m.is_read = false;
        m.has_attachments = true;
        m.size = 3 << 20;
        m.categories = vec!["Red".into(), "Blue team".into()];
        m.to = "Bob <bob@corp.com>".into();
    });
    add(&mut s, "b", |m| {
        m.subject = "Lunch".into();
        m.flagged = true;
        m.received = NOON - 86_400;
        m.size = 2000;
        m.folder_id = "f-arch".into();
    });
    add(&mut s, "c", |m| {
        m.subject = "Report draft".into();
        m.received = NOON + 86_400;
    });
    s.put_body(&MessageBody {
        id: "c".into(),
        to: vec!["Zed <zed@x.com>".into()],
        cc: vec!["Carl <carl@x.com>".into()],
        bcc: vec![],
        from: String::new(),
        text: "the secret word is pineapple".into(),
        html: None,
    })
    .unwrap();
    s.set_pinned("b", true).unwrap();
    s
}

#[test]
fn words_and_keys() {
    let s = sample();
    assert_eq!(find(&s, "report"), vec!["a", "c"]);
    assert_eq!(find(&s, "from:ana"), vec!["a"]);
    assert_eq!(find(&s, "from:corp.com"), vec!["a"]);
    assert_eq!(find(&s, "to:bob"), vec!["a"]);
    assert_eq!(find(&s, "cc:carl"), vec!["c"]);
    assert!(find(&s, "cc:zed").is_empty());
    assert_eq!(find(&s, "subject:lunch"), vec!["b"]);
    assert_eq!(find(&s, "body:pineapple"), vec!["c"]);
    assert_eq!(find(&s, "pineapple"), vec!["c"]);
    assert_eq!(find(&s, "\"report draft\""), vec!["c"]);
}

#[test]
fn flags() {
    let s = sample();
    assert_eq!(find(&s, "is:unread"), vec!["a"]);
    assert_eq!(find(&s, "is:read"), vec!["b", "c"]);
    assert_eq!(find(&s, "is:flagged"), vec!["b"]);
    assert_eq!(find(&s, "is:pinned"), vec!["b"]);
    assert_eq!(find(&s, "has:attachment"), vec!["a"]);
    assert_eq!(find(&s, "-is:pinned"), vec!["a", "c"]);
}

#[test]
fn and_and_not() {
    let s = sample();
    assert_eq!(find(&s, "report is:read"), vec!["c"]);
    assert_eq!(find(&s, "report -draft"), vec!["a"]);
    assert_eq!(find(&s, "-body:pineapple"), vec!["a", "b"]);
    assert_eq!(find(&s, "-cc:carl"), vec!["a", "b"]);
}

#[test]
fn folders_and_categories() {
    let s = sample();
    assert_eq!(find(&s, "in:archive"), vec!["b"]);
    assert_eq!(find(&s, "in:INBOX"), vec!["a", "c"]);
    assert_eq!(find(&s, "-in:inbox"), vec!["b"]);
    assert!(find(&s, "in:arch").is_empty());
    assert_eq!(find(&s, "category:red"), vec!["a"]);
    assert_eq!(find(&s, "category:\"blue team\""), vec!["a"]);
    assert!(find(&s, "category:blue").is_empty());
}

#[test]
fn dates() {
    let s = sample();
    assert_eq!(find(&s, "on:2026-11-03"), vec!["a"]);
    assert_eq!(find(&s, "before:2026-11-03"), vec!["b"]);
    assert_eq!(find(&s, "after:2026-11-03"), vec!["a", "c"]);
    assert_eq!(find(&s, "after:2026-11-03 before:2026-11-04"), vec!["a"]);
}

#[test]
fn zone_offset_moves_the_day() {
    let s = sample();
    // 13 hours east: noon utc of the 3rd is already the 4th there
    let q = Query::parse("on:2026-11-04", today());
    let hits = s.search_query(&q, 13 * 3600, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "a");
}

#[test]
fn sizes_leave_unknown_out() {
    let s = sample();
    assert_eq!(find(&s, "size:>1m"), vec!["a"]);
    assert_eq!(find(&s, "size:<10k"), vec!["b"]);
}

#[test]
fn injection_is_just_text() {
    let s = sample();
    assert!(find(&s, "from:\"x' OR 1=1 --\"").is_empty());
    assert!(find(&s, "in:\"%\"").is_empty());
    assert!(find(&s, "category:%").is_empty());
    assert!(find(&s, "subject:_").is_empty());
}

#[test]
fn empty_query_gives_nothing() {
    let s = sample();
    assert!(find(&s, "").is_empty());
    assert!(find(&s, "from:").is_empty());
}

#[test]
fn the_whole_query_cap_still_runs() {
    let s = sample();
    let text = "-zzz ".repeat(50);
    assert_eq!(find(&s, &text), vec!["a", "b", "c"]);
}

#[test]
fn fts5_is_in_the_build() {
    // the bundled sqlcipher has fts5, search still uses like for now (no index yet)
    let s = Store::open_in_memory().unwrap();
    let on: i64 = s
        .conn
        .query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(on, 1);
}
