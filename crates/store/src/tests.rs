// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn people_you_wrote_to_come_first_in_the_suggestions() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_folders(&[
        Folder {
            id: "in".into(),
            name: "Inbox".into(),
            ..Default::default()
        },
        Folder {
            id: "sent".into(),
            name: "Sent Items".into(),
            ..Default::default()
        },
    ])
    .unwrap();
    s.set_folder_ranks(&[("in".into(), 0), ("sent".into(), 2)])
        .unwrap();
    let mut a = msg("a", 10);
    a.folder_id = "in".into();
    a.from = "Andy Matthews".into();
    a.from_address = "andy.matthews@x.example".into();
    let mut b = msg("b", 5);
    b.folder_id = "sent".into();
    b.to = "matt.burrows@y.example; Mayur Chauhan <mayur@x.example>".into();
    s.upsert_messages(&[a, b]).unwrap();
    let got = s.suggest_addresses("matt", 6).unwrap();
    assert_eq!(
        got,
        ["matt.burrows@y.example", "Andy Matthews <andy.matthews@x.example>"]
    );
    assert_eq!(
        s.suggest_addresses("mayur", 6).unwrap(),
        ["Mayur Chauhan <mayur@x.example>"]
    );
    // a word in the middle of a address is no hit, like by the senders
    assert!(s.suggest_addresses("burrows", 6).unwrap().is_empty());
}

fn msg(id: &str, received: i64) -> MessageSummary {
    MessageSummary {
        id: id.into(),
        folder_id: "inbox".into(),
        subject: format!("subject {id}"),
        from: "a@example.com".into(),
        preview: "hi".into(),
        received,
        is_read: false,
        flagged: false,
        has_attachments: false,
        ..Default::default()
    }
}

#[test]
fn other_unread_counts_and_names_senders_once() {
    let mut s = Store::open_in_memory().unwrap();
    let other = |id: &str, from: &str, t: i64, read: bool| MessageSummary {
        from: from.into(),
        is_read: read,
        focused: false,
        ..msg(id, t)
    };
    let focused = MessageSummary {
        focused: true,
        ..msg("f", 50)
    };
    s.upsert_messages(&[
        other("1", "Shop", 10, false),
        other("2", "News", 30, false),
        other("3", "Shop", 40, false),
        other("4", "Old", 5, true),
        focused,
    ])
    .unwrap();
    let (n, who) = s.other_unread("inbox").unwrap();
    assert_eq!(n, 3);
    assert_eq!(who, ["Shop", "News"]);
}

#[test]
fn messages_newest_first_and_capped() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_messages(&[msg("1", 10), msg("2", 30), msg("3", 20)])
        .unwrap();
    let ids: Vec<_> = s
        .messages("inbox", 2)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["2", "3"]);
    assert_eq!(s.messages("inbox", 0).unwrap().len(), 1);
}

#[test]
fn upsert_updates_existing() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_messages(&[msg("1", 10)]).unwrap();
    s.upsert_messages(&[MessageSummary {
        is_read: true,
        ..msg("1", 10)
    }])
    .unwrap();
    assert!(s.message("1").unwrap().unwrap().is_read);
}

#[test]
fn read_flag_and_unread_count() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_folders(&[Folder {
        id: "inbox".into(),
        name: "Inbox".into(),
        unread: 1,
        ..Default::default()
    }])
    .unwrap();
    s.upsert_messages(&[msg("1", 10)]).unwrap();
    s.set_read("1", true).unwrap();
    s.set_read("1", true).unwrap();
    assert_eq!(s.folders().unwrap()[0].unread, 0);
    s.set_read("1", false).unwrap();
    assert_eq!(s.folders().unwrap()[0].unread, 1);
    s.set_flagged("1", true).unwrap();
    assert!(s.message("1").unwrap().unwrap().flagged);
    let f = s.flagged(10).unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].id, "1");
    s.remove_message("1").unwrap();
    assert!(s.message("1").unwrap().is_none());
    // it was unread, so the folder count went down with it
    assert_eq!(s.folders().unwrap()[0].unread, 0);
    s.set_unread("inbox", 7).unwrap();
    assert_eq!(s.folders().unwrap()[0].unread, 7);
}

#[test]
fn bodies_roundtrip() {
    let mut s = Store::open_in_memory().unwrap();
    let b = MessageBody {
        id: "1".into(),
        to: vec!["a@x".into(), "b@x".into()],
        cc: vec![],
        text: "hi".into(),
        ..Default::default()
    };
    s.put_body(&b).unwrap();
    assert_eq!(s.body("1").unwrap().unwrap(), b);
    assert!(s.body("2").unwrap().is_none());
}

#[test]
fn search_escapes_wildcards() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_messages(&[
        msg("1", 10),
        MessageSummary {
            subject: "100% done".into(),
            ..msg("2", 20)
        },
    ])
    .unwrap();
    assert_eq!(s.search("100%", 10).unwrap().len(), 1);
    assert_eq!(s.search("%", 10).unwrap().len(), 1);
    assert_eq!(s.search("subject", 10).unwrap().len(), 1);
    assert!(s.search("  ", 10).unwrap().is_empty());
}

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

#[test]
fn encrypted_cache_needs_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    {
        let (mut s, replaced) = Store::open_encrypted(&path, KEY).unwrap();
        assert!(!replaced);
        s.upsert_messages(&[msg("1", 10)]).unwrap();
        s.compact().unwrap();
        // sqlcipher answers page_size as text, that broke the storage page
        let st = s.stats().unwrap();
        assert!(st.bytes > 0 && st.messages == 1);
    }
    // no plain sqlite header and no readable subject on disk
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.starts_with(b"SQLite format 3"));
    assert!(!raw.windows(9).any(|w| w == b"subject 1"));
    let wrong = KEY.replace('0', "1");
    assert!(Store::open_encrypted(&path, &wrong).is_err());
    let (s, _) = Store::open_encrypted(&path, KEY).unwrap();
    assert_eq!(s.message("1").unwrap().unwrap().subject, "subject 1");
    assert!(Store::open_encrypted(&path, "short").is_err());
}

#[test]
fn reader_sees_writes_and_cannot_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let (mut s, _) = Store::open_encrypted(&path, KEY).unwrap();
    let spec = s.reader_spec().expect("on disk");
    let mut reader = spec.open().unwrap();
    s.upsert_messages(&[msg("1", 10)]).unwrap();
    // written after the reader opened, still seen
    assert_eq!(reader.search("subject", 10).unwrap().len(), 1);
    assert!(reader.upsert_messages(&[msg("2", 20)]).is_err());
    assert!(Store::open_in_memory().unwrap().reader_spec().is_none());
}

#[test]
fn old_plain_cache_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    {
        let mut plain = Store::open(&path).unwrap();
        plain.upsert_messages(&[msg("old", 10)]).unwrap();
    }
    let (s, replaced) = Store::open_encrypted(&path, KEY).unwrap();
    assert!(replaced);
    assert!(s.message("old").unwrap().is_none());
}

#[test]
fn prune_stats_and_clear() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_messages(&[msg("old", 10), msg("new", 1000), msg("newer", 2000)])
        .unwrap();
    for id in ["old", "new", "newer", "gone"] {
        s.put_body(&MessageBody {
            id: id.into(),
            to: vec![],
            cc: vec![],
            text: "t".into(),
            ..Default::default()
        })
        .unwrap();
    }
    let r = s.prune(500, 1).unwrap();
    assert_eq!(r.messages, 1);
    // old (with its message), gone (orphan) and new (over the limit of 1)
    assert!(s.body("newer").unwrap().is_some() && s.body("new").unwrap().is_none());
    let st = s.stats().unwrap();
    assert_eq!((st.messages, st.bodies), (2, 1));
    assert!(st.bytes > 0);
    s.clear().unwrap();
    assert_eq!(s.stats().unwrap().messages, 0);
}

#[test]
fn folders_roundtrip() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_folders(&[Folder {
        id: "inbox".into(),
        name: "Inbox".into(),
        unread: 3,
        ..Default::default()
    }])
    .unwrap();
    assert_eq!(s.folders().unwrap()[0].unread, 3);
}

#[test]
fn well_known_folders_come_first() {
    let mut s = Store::open_in_memory().unwrap();
    let f = |id: &str, name: &str| Folder {
        id: id.into(),
        name: name.into(),
        unread: 0,
        ..Default::default()
    };
    s.upsert_folders(&[f("a", "2020"), f("b", "Postvak IN"), f("c", "archief")])
        .unwrap();
    s.set_folder_ranks(&[("b".into(), 0)]).unwrap();
    let names: Vec<_> = s.folders().unwrap().into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["Postvak IN", "2020", "archief"]);
}

#[test]
fn old_database_gets_rank_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch("CREATE TABLE folders (id TEXT PRIMARY KEY, name TEXT NOT NULL, unread INTEGER NOT NULL DEFAULT 0);").unwrap();
    drop(old);
    let mut s = Store::open(&path).unwrap();
    s.upsert_folders(&[Folder {
        id: "x".into(),
        name: "X".into(),
        unread: 1,
        ..Default::default()
    }])
    .unwrap();
    s.set_folder_ranks(&[("x".into(), 0)]).unwrap();
    assert_eq!(s.folders().unwrap().len(), 1);
}

#[test]
fn draft_validation() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_messages(&[msg("1", 10)]).unwrap();
    assert!(s.propose_draft("1", "   ", "t").is_err());
    assert!(s.propose_draft("missing", "hello", "t").is_err());
    assert!(
        s.propose_draft("1", &"x".repeat(MAX_DRAFT_BYTES + 1), "t")
            .is_err()
    );
    let id = s.propose_draft("1", "hello", "agent").unwrap();
    assert_eq!(s.draft_proposals().unwrap().len(), 1);
    assert!(s.discard_draft(id).unwrap());
    assert!(s.draft_proposals().unwrap().is_empty());
}

#[test]
fn pins_snooze_focus_and_threads() {
    let mut s = Store::open_in_memory().unwrap();
    let other = MessageSummary {
        focused: false,
        conversation_id: "c".into(),
        ..msg("2", 30)
    };
    let first = MessageSummary {
        conversation_id: "c".into(),
        categories: vec!["Red".into(), "Blue".into()],
        ..msg("1", 10)
    };
    s.upsert_messages(&[first, other, msg("3", 20)]).unwrap();
    s.set_pinned("1", true).unwrap();
    let ids = |s: &Store, f| -> Vec<String> {
        s.messages_in("inbox", f, 10)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect()
    };
    assert_eq!(ids(&s, Focus::All), ["1", "2", "3"]);
    assert_eq!(ids(&s, Focus::Other), ["2"]);
    assert_eq!(s.message("1").unwrap().unwrap().categories, ["Red", "Blue"]);

    s.snooze("3", Some(i64::MAX)).unwrap();
    assert_eq!(ids(&s, Focus::Focused), ["1"]);
    s.snooze("3", Some(1)).unwrap();
    assert_eq!(s.take_woken().unwrap(), ["3"]);
    assert_eq!(ids(&s, Focus::Focused), ["1", "3"]);

    let thread: Vec<_> = s
        .conversation("c")
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(thread, ["1", "2"]);
    assert!(s.conversation("").unwrap().is_empty());
}

#[test]
fn conversation_over_folders_newest_first() {
    let mut s = Store::open_in_memory().unwrap();
    let in_conv = |id: &str, folder: &str, at: i64| MessageSummary {
        folder_id: folder.into(),
        conversation_id: "t".into(),
        ..msg(id, at)
    };
    s.upsert_messages(&[
        in_conv("a", "inbox", 10),
        in_conv("b", "sent", 30),
        in_conv("c", "inbox", 20),
        in_conv("d", "archive", 5),
        msg("x", 40),
    ])
    .unwrap();
    let ids: Vec<_> = s
        .conversation_newest("t")
        .unwrap()
        .into_iter()
        .map(|m| (m.id, m.folder_id))
        .collect();
    assert_eq!(
        ids,
        [
            ("b".to_owned(), "sent".to_owned()),
            ("c".into(), "inbox".into()),
            ("a".into(), "inbox".into()),
            ("d".into(), "archive".into())
        ]
    );
    assert!(s.conversation_newest("").unwrap().is_empty());
    // a snoozed one is not shown and not counted
    s.snooze("d", Some(i64::MAX)).unwrap();
    assert_eq!(s.conversation_newest("t").unwrap().len(), 3);
    let counts = s
        .conversation_counts(&["t".into(), "".into(), "none".into()])
        .unwrap();
    assert_eq!(counts.get("t"), Some(&3));
    assert_eq!(counts.len(), 1);
}

#[test]
fn address_suggestions() {
    let mut s = Store::open_in_memory().unwrap();
    let ann = MessageSummary {
        from: "Ann Smith".into(),
        from_address: "ann@example.com".into(),
        ..msg("1", 10)
    };
    let ann_again = MessageSummary {
        from_address: "ANN@example.com".into(),
        ..msg("2", 20)
    };
    s.upsert_messages(&[ann, ann_again]).unwrap();
    assert_eq!(s.suggest_addresses("smi", 5).unwrap().len(), 1);
    assert_eq!(s.suggest_addresses("ann", 5).unwrap().len(), 1);
    assert!(s.suggest_addresses("%", 5).unwrap().is_empty());
    assert!(s.suggest_addresses(" ", 5).unwrap().is_empty());
}

#[test]
fn retain_drops_gone_folders_with_mail() {
    let mut s = Store::open_in_memory().unwrap();
    let f = |id: &str| Folder {
        id: id.into(),
        name: id.into(),
        ..Default::default()
    };
    s.upsert_folders(&[f("inbox"), f("old")]).unwrap();
    s.upsert_messages(&[MessageSummary {
        folder_id: "old".into(),
        ..msg("x", 1)
    }])
    .unwrap();
    assert_eq!(s.retain_folders(&["inbox".into()]).unwrap(), 1);
    assert!(s.message("x").unwrap().is_none());
    assert_eq!(s.folders().unwrap().len(), 1);
}

#[test]
fn body_keeps_html_bcc_and_sender() {
    let mut s = Store::open_in_memory().unwrap();
    let b = MessageBody {
        id: "m".into(),
        to: vec!["a@x.com".into()],
        bcc: vec!["b@x.com".into()],
        from: "Ann <ann@x.com>".into(),
        text: "hi".into(),
        html: Some("<p>hi</p>".into()),
        ..Default::default()
    };
    s.put_body(&b).unwrap();
    assert_eq!(s.body("m").unwrap().unwrap(), b);
}

#[test]
fn local_bytes_counts_texts_and_files() {
    let mut s = Store::open_in_memory().unwrap();
    assert_eq!(s.local_bytes().unwrap(), LocalBytes::default());
    s.upsert_messages(&[msg("a", 100)]).unwrap();
    s.put_body(&MessageBody {
        id: "a".into(),
        text: "hello".into(),
        ..Default::default()
    })
    .unwrap();
    s.put_att_file("a", "f1", &[0u8; 10]).unwrap();
    assert_eq!(s.local_bytes().unwrap(), LocalBytes { texts: 5, files: 10 });
}

#[test]
fn folder_stats_count_only_that_folder() {
    let mut s = Store::open_in_memory().unwrap();
    let mut read = msg("b", 200);
    read.is_read = true;
    let mut other = msg("c", 300);
    other.folder_id = "sent".into();
    s.upsert_messages(&[msg("a", 100), read, other]).unwrap();
    s.put_body(&MessageBody {
        id: "a".into(),
        text: "t".into(),
        ..Default::default()
    })
    .unwrap();
    let f = s.folder_stats("inbox").unwrap();
    assert_eq!(
        (f.messages, f.unread, f.bodies, f.oldest, f.newest),
        (2, 1, 1, 100, 200)
    );
    assert_eq!(s.folder_stats("none").unwrap(), FolderStats::default());
}

#[test]
fn kv_keeps_a_blob_and_refuses_a_huge_one() {
    let mut st = Store::open(std::path::Path::new(":memory:")).unwrap();
    assert!(st.get_kv("todo:a").unwrap().is_none());
    st.put_kv("todo:a", b"one", 10).unwrap();
    st.put_kv("todo:a", b"two", 20).unwrap();
    assert_eq!(st.get_kv("todo:a").unwrap(), Some((b"two".to_vec(), 20)));
    assert!(st.put_kv("big", &vec![0; MAX_KV_BYTES + 1], 1).is_err());
}

/// the plan of a query as one string, for the index checks below
fn plan(s: &Store, sql: &str) -> String {
    let mut st = s.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let rows = st
        .query_map(params!["inbox", 100], |r| r.get::<_, String>(3))
        .unwrap();
    rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
}

#[test]
fn folder_list_goes_over_indexes_without_sorting() {
    let s = Store::open_in_memory().unwrap();
    let rest = plan(
        &s,
        &format!(
            "{SELECT} WHERE m.folder_id = ?1 AND {VISIBLE} AND COALESCE(l.pinned, 0) = 0
                 ORDER BY m.received DESC LIMIT ?2"
        ),
    );
    assert!(rest.contains("messages_by_folder"), "{rest}");
    assert!(!rest.contains("TEMP B-TREE"), "{rest}");
    let pinned = plan(
        &s,
        &format!(
            "{SELECT_PINNED} WHERE l.pinned = 1 AND m.folder_id = ?1 AND {VISIBLE}
                 ORDER BY m.received DESC LIMIT ?2"
        ),
    );
    assert!(pinned.contains("local_state_pinned"), "{pinned}");
    assert!(!pinned.contains("SCAN m"), "{pinned}");
    let other = plan(
        &s,
        &format!(
            "SELECT m.sender FROM messages m LEFT JOIN local_state l ON l.id = m.id
                 WHERE m.folder_id = ?1 AND m.focused = 0 AND m.is_read = 0 AND {VISIBLE}
                 ORDER BY m.received DESC LIMIT ?2"
        ),
    );
    assert!(other.contains("messages_unread_by_folder"), "{other}");
    assert!(!other.contains("TEMP B-TREE"), "{other}");
}

#[test]
fn pinned_first_then_newest_also_over_the_limit() {
    let mut s = Store::open_in_memory().unwrap();
    let all: Vec<_> = (0..10).map(|n| msg(&n.to_string(), n)).collect();
    s.upsert_messages(&all).unwrap();
    s.set_pinned("2", true).unwrap();
    s.set_pinned("5", true).unwrap();
    // a pin of an other folder does not come in
    let mut away = msg("x", 100);
    away.folder_id = "sent".into();
    s.upsert_messages(&[away]).unwrap();
    s.set_pinned("x", true).unwrap();
    let ids = |s: &Store, limit| -> Vec<String> {
        s.messages_in("inbox", Focus::All, limit)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect()
    };
    assert_eq!(ids(&s, 4), ["5", "2", "9", "8"]);
    assert_eq!(ids(&s, 1), ["5"]);
    assert_eq!(ids(&s, 100).len(), 10);
    s.set_pinned("5", false).unwrap();
    assert_eq!(ids(&s, 3), ["2", "9", "8"]);
}

#[test]
fn page_cache_is_raised() {
    let s = Store::open_in_memory().unwrap();
    assert_eq!(s.pragma_number("cache_size").unwrap(), -CACHE_KIB);
}

#[test]
fn reader_has_a_small_page_cache() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("c.db")).unwrap();
    let r = s.reader_spec().unwrap().open().unwrap();
    assert_eq!(r.pragma_number("cache_size").unwrap(), -READER_CACHE_KIB);
}

#[test]
fn a_background_account_has_a_small_page_cache() {
    let s = Store::open_in_memory().unwrap();
    s.set_background(true).unwrap();
    assert_eq!(s.pragma_number("cache_size").unwrap(), -BACKGROUND_CACHE_KIB);
    s.set_background(false).unwrap();
    assert_eq!(s.pragma_number("cache_size").unwrap(), -CACHE_KIB);
}
