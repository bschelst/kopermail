// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use outlook_core::MessageSummary;

use crate::{PendingOp, Place, Store};

const ACC: &str = "primary";
const GONE: PendingOp = PendingOp::Delete { permanent: true };

fn archive() -> PendingOp {
    PendingOp::Move(Place::Archive)
}

fn on_its_way(s: &Store) -> i64 {
    s.conn.query_row("SELECT COUNT(*) FROM sending_ops", [], |r| r.get(0)).unwrap()
}

fn queue(s: &Store, account: &str) -> Vec<(String, PendingOp)> {
    s.pending(account).unwrap().into_iter().map(|r| (r.target.clone(), r.op().unwrap())).collect()
}

fn folder_with(ids: &[&str]) -> Store {
    let mut s = Store::open_in_memory().unwrap();
    let mails: Vec<_> = ids
        .iter()
        .map(|id| MessageSummary { id: (*id).into(), folder_id: "in".into(), ..Default::default() })
        .collect();
    s.upsert_messages(&mails).unwrap();
    s
}

#[test]
fn a_answered_batch_leaves_nothing_and_never_shows_as_waiting() {
    let mut s = Store::open_in_memory().unwrap();
    let rows = s.sending_add(ACC, [("a", &GONE), ("b", &archive())]).unwrap();
    assert_eq!((rows.len(), on_its_way(&s)), (2, 2));
    assert_eq!(s.pending_count(ACC).unwrap(), 0);
    s.sending_done(&rows).unwrap();
    s.sending_done(&[]).unwrap();
    assert_eq!(on_its_way(&s), 0);
    assert_eq!(s.sending_recover(ACC).unwrap(), 0);
}

#[test]
fn only_moves_and_deletes_are_written() {
    let mut s = Store::open_in_memory().unwrap();
    let list = PendingOp::Categories(vec!["Bills".into()]);
    let ops = [("a", &PendingOp::Read(true)), ("a", &PendingOp::Flag(false)), ("a", &list), ("a", &GONE)];
    assert_eq!(s.sending_add(ACC, ops).unwrap().len(), 1);
}

#[test]
fn a_bad_id_writes_nothing_of_the_batch() {
    let mut s = Store::open_in_memory().unwrap();
    assert!(s.sending_add(ACC, [("a", &GONE), ("", &GONE)]).is_err());
    assert!(s.sending_add("", [("a", &GONE)]).is_err());
    assert_eq!(on_its_way(&s), 0);
}

#[test]
fn what_was_cut_off_waits_after_a_restart_and_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.db");
    let key = "ab".repeat(32);
    {
        let (mut s, _) = Store::open_encrypted(&path, &key).unwrap();
        s.pending_add(ACC, "z", &PendingOp::Read(true)).unwrap();
        s.sending_add(ACC, [("a", &GONE), ("b", &archive())]).unwrap();
    }
    let (mut s, _) = Store::open_encrypted(&path, &key).unwrap();
    assert_eq!(s.sending_recover(ACC).unwrap(), 2);
    assert_eq!(s.sending_recover(ACC).unwrap(), 0);
    let q = queue(&s, ACC);
    assert_eq!(q[1..], [("a".to_owned(), GONE), ("b".to_owned(), archive())]);
    // behind the row that waited, the replay reads up from there
    let first = s.pending_after(ACC, 0).unwrap().unwrap();
    assert_eq!(first.target, "z");
    assert_eq!(s.pending_after(ACC, first.id).unwrap().unwrap().target, "a");
}

/// Two batches for one mail: the last one counts, and a move that waits wins from both
#[test]
fn one_change_of_a_mail_comes_back() {
    let mut s = Store::open_in_memory().unwrap();
    s.sending_add(ACC, [("a", &archive()), ("b", &archive())]).unwrap();
    s.sending_add(ACC, [("a", &GONE)]).unwrap();
    s.pending_add(ACC, "b", &PendingOp::Move(Place::Junk)).unwrap();
    // a flag that waits is no move
    s.pending_add(ACC, "a", &PendingOp::Flag(true)).unwrap();
    assert_eq!(s.sending_recover(ACC).unwrap(), 1);
    assert_eq!(
        queue(&s, ACC),
        [
            ("b".to_owned(), PendingOp::Move(Place::Junk)),
            ("a".to_owned(), PendingOp::Flag(true)),
            ("a".to_owned(), GONE),
        ]
    );
    assert_eq!(on_its_way(&s), 0);
}

#[test]
fn a_other_account_is_left_alone() {
    let mut s = Store::open_in_memory().unwrap();
    s.sending_add("other", [("a", &GONE)]).unwrap();
    assert_eq!(s.sending_recover(ACC).unwrap(), 0);
    assert_eq!(on_its_way(&s), 1);
    s.pending_clear(ACC).unwrap();
    assert_eq!(on_its_way(&s), 1);
    s.pending_clear("other").unwrap();
    assert_eq!(on_its_way(&s), 0, "an old mailbox leaves nothing behind");
}

#[test]
fn a_late_answer_does_not_take_off_a_newer_row() {
    let mut s = Store::open_in_memory().unwrap();
    let old = s.sending_add(ACC, [("a", &GONE)]).unwrap();
    s.pending_clear(ACC).unwrap();
    s.sending_add(ACC, [("b", &GONE)]).unwrap();
    s.sending_done(&old).unwrap();
    assert_eq!(on_its_way(&s), 1);
}

#[test]
fn a_mail_the_sync_put_back_leaves_the_list_again() {
    let mut s = folder_with(&["a", "b"]);
    s.sending_add(ACC, [("a", &GONE)]).unwrap();
    // while it is on its way the sync works as always
    assert_eq!(s.messages("in", 10).unwrap().len(), 2);
    s.sending_recover(ACC).unwrap();
    let left: Vec<_> = s.messages("in", 10).unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(left, ["b"]);
}
