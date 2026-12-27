// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use outlook_core::{Folder, MessageSummary};

use super::*;

const ACC: &str = "primary";

fn msg(id: &str) -> MessageSummary {
    MessageSummary {
        id: id.into(),
        folder_id: "inbox".into(),
        subject: format!("subject {id}"),
        received: 10,
        ..Default::default()
    }
}

fn kinds(s: &Store) -> Vec<(String, String)> {
    s.pending(ACC)
        .unwrap()
        .into_iter()
        .map(|r| (r.kind, r.target))
        .collect()
}

#[test]
fn ops_go_in_and_come_back_oldest_first() {
    let mut s = Store::open_in_memory().unwrap();
    s.pending_add(ACC, "a", &PendingOp::Read(true)).unwrap();
    s.pending_add(ACC, "b", &PendingOp::Move(Place::Folder("f1".into())))
        .unwrap();
    s.pending_add(ACC, "c", &PendingOp::Categories(vec!["Red".into()]))
        .unwrap();
    s.pending_add("other", "x", &PendingOp::Flag(true)).unwrap();
    let rows = s.pending(ACC).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].op().unwrap(), PendingOp::Read(true));
    assert_eq!(
        rows[1].op().unwrap(),
        PendingOp::Move(Place::Folder("f1".into()))
    );
    assert_eq!(
        rows[2].op().unwrap(),
        PendingOp::Categories(vec!["Red".into()])
    );
    assert_eq!(s.pending_first(ACC).unwrap().unwrap().target, "a");
    assert_eq!(s.pending_count("other").unwrap(), 1);
    assert_eq!(s.pending_clear(ACC).unwrap(), 3);
    assert_eq!(s.pending_count(ACC).unwrap(), 0);
}

#[test]
fn read_then_unread_is_nothing_and_the_same_twice_once() {
    let mut s = Store::open_in_memory().unwrap();
    assert!(matches!(
        s.pending_add(ACC, "a", &PendingOp::Read(true)).unwrap(),
        Added::Row(_)
    ));
    assert_eq!(
        s.pending_add(ACC, "a", &PendingOp::Read(false)).unwrap(),
        Added::Cancelled
    );
    assert!(kinds(&s).is_empty());
    s.pending_add(ACC, "a", &PendingOp::Flag(true)).unwrap();
    assert!(matches!(
        s.pending_add(ACC, "a", &PendingOp::Flag(true)).unwrap(),
        Added::Merged(_)
    ));
    // an other sort of change of the same mail stays apart
    s.pending_add(ACC, "a", &PendingOp::Read(false)).unwrap();
    assert_eq!(
        kinds(&s),
        vec![("flag".into(), "a".into()), ("unread".into(), "a".into())]
    );
}

#[test]
fn two_moves_is_the_last_move_on_the_old_place() {
    let mut s = Store::open_in_memory().unwrap();
    s.pending_add(ACC, "a", &PendingOp::Move(Place::Folder("f1".into())))
        .unwrap();
    s.pending_add(ACC, "b", &PendingOp::Read(true)).unwrap();
    s.pending_add(ACC, "a", &PendingOp::Move(Place::Archive))
        .unwrap();
    s.pending_add(ACC, "a", &PendingOp::Delete { permanent: false })
        .unwrap();
    let rows = s.pending(ACC).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].target, "a");
    assert_eq!(rows[0].op().unwrap(), PendingOp::Delete { permanent: false });
    assert_eq!(rows[1].target, "b");
}

#[test]
fn bad_input_is_refused() {
    let mut s = Store::open_in_memory().unwrap();
    assert!(s.pending_add("", "a", &PendingOp::Read(true)).is_err());
    assert!(s.pending_add(ACC, "", &PendingOp::Read(true)).is_err());
    let long = "x".repeat(MAX_TARGET + 1);
    assert!(s.pending_add(ACC, &long, &PendingOp::Read(true)).is_err());
    assert!(PendingOp::from_row("send", "{}").is_err());
    assert!(PendingOp::from_row("read", "{}").is_err());
    assert!(PendingOp::from_row("move", "not json").is_err());
}

#[test]
fn every_op_round_trips() {
    let all = [
        PendingOp::Read(true),
        PendingOp::Read(false),
        PendingOp::Flag(true),
        PendingOp::Flag(false),
        PendingOp::Focused(false),
        PendingOp::Categories(vec!["A".into(), "B".into()]),
        PendingOp::Move(Place::Folder("id/1".into())),
        PendingOp::Move(Place::Inbox),
        PendingOp::Move(Place::Archive),
        PendingOp::Move(Place::Junk),
        PendingOp::Move(Place::DeletedItems),
        PendingOp::Delete { permanent: true },
        PendingOp::Delete { permanent: false },
    ];
    for op in all {
        let back = PendingOp::from_row(op.kind(), &op.params().unwrap()).unwrap();
        assert_eq!(back, op);
        assert!(!op.label().is_empty());
    }
}

#[test]
fn failures_are_counted_only_when_refused() {
    let mut s = Store::open_in_memory().unwrap();
    let Added::Row(id) = s.pending_add(ACC, "a", &PendingOp::Read(true)).unwrap() else {
        panic!("a new row");
    };
    let sent = s.pending_first(ACC).unwrap().unwrap();
    assert_eq!(s.pending_failed(&sent, "timed out", false).unwrap(), 0);
    assert_eq!(s.pending_failed(&sent, "http 400", true).unwrap(), 1);
    let row = s.pending_first(ACC).unwrap().unwrap();
    assert_eq!(row.attempts, 1);
    assert_eq!(row.last_error.as_deref(), Some("http 400"));
    assert!(s.pending_remove(id).unwrap());
    assert!(!s.pending_remove(id).unwrap());
}

#[test]
fn a_refusal_does_not_count_for_a_newer_change() {
    let mut s = Store::open_in_memory().unwrap();
    s.pending_add(ACC, "a", &PendingOp::Delete { permanent: true }).unwrap();
    let sent = s.pending_first(ACC).unwrap().unwrap();
    s.pending_add(ACC, "a", &PendingOp::Move(Place::Archive)).unwrap();
    assert_eq!(s.pending_failed(&sent, "http 403", true).unwrap(), 0);
    let next = s.pending_first(ACC).unwrap().unwrap();
    assert_eq!((next.attempts, next.last_error), (0, None));
}

#[test]
fn a_newer_change_stays_when_the_older_one_was_sent() {
    let mut s = Store::open_in_memory().unwrap();
    let list = |n: &str| PendingOp::Categories(vec![n.to_owned()]);
    s.pending_add(ACC, "a", &list("Bills")).unwrap();
    let sent = s.pending_first(ACC).unwrap().unwrap();
    s.pending_add(ACC, "a", &list("Shops")).unwrap();
    assert!(!s.pending_sent(&sent).unwrap());
    let next = s.pending_first(ACC).unwrap().unwrap();
    assert_eq!(next.op().unwrap(), list("Shops"));
    assert!(s.pending_sent(&next).unwrap());
    assert!(s.pending_first(ACC).unwrap().is_none());
}

#[test]
fn a_sync_does_not_undo_the_offline_changes() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_folders(&[Folder {
        id: "inbox".into(),
        name: "Inbox".into(),
        ..Default::default()
    }])
    .unwrap();
    s.upsert_messages(&[msg("moved"), msg("read"), msg("flag"), msg("cat")])
        .unwrap();
    s.set_unread("inbox", 4).unwrap();
    s.pending_add(ACC, "moved", &PendingOp::Move(Place::Archive))
        .unwrap();
    s.pending_add(ACC, "read", &PendingOp::Read(true)).unwrap();
    s.pending_add(ACC, "flag", &PendingOp::Flag(true)).unwrap();
    s.pending_add(ACC, "cat", &PendingOp::Categories(vec!["Red".into()]))
        .unwrap();
    // the server does not know them yet: the sync brings the old state
    s.upsert_messages(&[msg("moved"), msg("read"), msg("flag"), msg("cat")])
        .unwrap();
    assert!(s.message("moved").unwrap().is_none());
    assert!(s.message("read").unwrap().unwrap().is_read);
    assert!(s.message("flag").unwrap().unwrap().flagged);
    assert_eq!(s.message("cat").unwrap().unwrap().categories, vec!["Red"]);
    let unread = |s: &Store| {
        s.folders()
            .unwrap()
            .into_iter()
            .find(|f| f.id == "inbox")
            .map(|f| f.unread)
    };
    // the moved one and the read one are off the count, once
    assert_eq!(unread(&s), Some(2));
    s.pending_reapply().unwrap();
    assert_eq!(unread(&s), Some(2));
    // sent: the next sync shows the server again
    s.pending_clear(ACC).unwrap();
    s.upsert_messages(&[msg("flag")]).unwrap();
    assert!(!s.message("flag").unwrap().unwrap().flagged);
}

#[test]
fn the_queue_survives_a_restart_of_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.db");
    let key = "ab".repeat(32);
    {
        let (mut s, _) = Store::open_encrypted(&path, &key).unwrap();
        s.pending_add(ACC, "a", &PendingOp::Move(Place::Junk)).unwrap();
        s.pending_add(ACC, "b", &PendingOp::Read(false)).unwrap();
    }
    let (s, _) = Store::open_encrypted(&path, &key).unwrap();
    let rows = s.pending(ACC).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].op().unwrap(), PendingOp::Move(Place::Junk));
    assert_eq!(rows[1].op().unwrap(), PendingOp::Read(false));
}
