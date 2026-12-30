// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::VecDeque;
use std::sync::Mutex;

use store::{PendingOp, Place, Store};

use super::*;

const ACC: &str = "primary";

/// Answers from a script, in order, and writes down what it was asked.
#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Result<Option<String>, &'static str>>>,
    asked: Mutex<Vec<(String, PendingOp)>>,
}

impl Script {
    fn new(answers: &[Result<Option<String>, &'static str>]) -> Self {
        Self {
            answers: Mutex::new(answers.iter().cloned().collect()),
            ..Self::default()
        }
    }

    fn asked(&self) -> Vec<(String, PendingOp)> {
        self.asked.lock().unwrap().clone()
    }
}

impl Runner for Script {
    #[allow(clippy::manual_async_fn)]
    fn run(
        &self,
        id: &str,
        op: &PendingOp,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send {
        self.asked.lock().unwrap().push((id.to_owned(), op.clone()));
        let next = self.answers.lock().unwrap().pop_front().unwrap_or(Ok(None));
        async move { next.map_err(|e| anyhow::anyhow!("{e}")) }
    }
}

fn run<F: Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(f)
}

fn store_with(ops: &[(&str, PendingOp)]) -> Mutex<Store> {
    let mut s = Store::open_in_memory().unwrap();
    for (id, op) in ops {
        s.pending_add(ACC, id, op).unwrap();
    }
    Mutex::new(s)
}

fn left(store: &Mutex<Store>) -> Vec<String> {
    store
        .lock()
        .unwrap()
        .pending(ACC)
        .unwrap()
        .into_iter()
        .map(|r| r.target)
        .collect()
}

#[test]
fn all_go_oldest_first_and_leave_the_queue() {
    let store = store_with(&[
        ("a", PendingOp::Read(true)),
        ("b", PendingOp::Move(Place::Archive)),
        ("c", PendingOp::Flag(true)),
    ]);
    let api = Script::default();
    let r = run(replay(&api, &store, ACC));
    assert_eq!(r.done, 3);
    assert!(r.stopped.is_none() && r.dropped.is_empty());
    let order: Vec<String> = api.asked().into_iter().map(|a| a.0).collect();
    assert_eq!(order, vec!["a", "b", "c"]);
    assert!(left(&store).is_empty());
}

#[test]
fn a_network_error_stops_and_keeps_the_rest() {
    let store = store_with(&[
        ("a", PendingOp::Read(true)),
        ("b", PendingOp::Flag(true)),
        ("c", PendingOp::Read(false)),
    ]);
    let api = Script::new(&[Ok(None), Err("no answer within 30 s")]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!(r.done, 1);
    assert!(r.stopped.is_some());
    assert_eq!(api.asked().len(), 2);
    assert_eq!(left(&store), vec!["b", "c"]);
    // not a refusal: the try is not counted
    let row = store.lock().unwrap().pending_first(ACC).unwrap().unwrap();
    assert_eq!(row.attempts, 0);
    assert!(row.last_error.is_some());
}

#[test]
fn a_sign_in_error_stops_too() {
    let store = store_with(&[("a", PendingOp::Read(true))]);
    let api = Script::new(&[Err("the session is not running")]);
    let r = run(replay(&api, &store, ACC));
    assert!(r.stopped.is_some());
    assert_eq!(left(&store), vec!["a"]);
}

#[test]
fn a_refusal_is_tried_once_more_then_dropped() {
    let store = store_with(&[
        ("a", PendingOp::Categories(vec!["X".into()])),
        ("b", PendingOp::Read(true)),
    ]);
    let api = Script::new(&[Err("gave http 400: bad"), Err("gave http 400: bad")]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!(r.dropped.len(), 1);
    assert_eq!(r.done, 1);
    let order: Vec<String> = api.asked().into_iter().map(|a| a.0).collect();
    assert_eq!(order, vec!["a", "a", "b"]);
    assert!(left(&store).is_empty());
}

#[test]
fn a_refusal_then_ok_is_done() {
    let store = store_with(&[("a", PendingOp::Flag(false))]);
    let api = Script::new(&[Err("gave http 409: busy"), Ok(None)]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!((r.done, r.dropped.len()), (1, 0));
    assert!(left(&store).is_empty());
}

#[test]
fn a_move_of_a_mail_that_is_gone_counts_as_done() {
    let store = store_with(&[("a", PendingOp::Move(Place::Junk))]);
    let api = Script::new(&[Err("gave http 404: not found")]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!((r.done, r.dropped.len()), (1, 0));
    assert_eq!(api.asked().len(), 1);
}

#[test]
fn the_replay_never_touches_the_outbox() {
    let store = store_with(&[("a", PendingOp::Delete { permanent: false })]);
    let row = store
        .lock()
        .unwrap()
        .outbox_add(ACC, b"a waiting mail")
        .unwrap();
    let api = Script::default();
    let r = run(replay(&api, &store, ACC));
    assert_eq!(r.done, 1);
    // only the change went, the mail waits for the outbox (no second send from here)
    assert_eq!(api.asked().len(), 1);
    let outbox = store.lock().unwrap().outbox(ACC).unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].0, row);
    // and a send is no change the queue knows
    assert!(PendingOp::from_row("send", "{}").is_err());
}

#[test]
fn an_other_account_waits_for_its_own_turn() {
    let mut s = Store::open_in_memory().unwrap();
    s.pending_add("other", "x", &PendingOp::Read(true)).unwrap();
    let store = Mutex::new(s);
    let api = Script::default();
    let r = run(replay(&api, &store, ACC));
    assert_eq!(r.done, 0);
    assert!(api.asked().is_empty());
    assert_eq!(store.lock().unwrap().pending_count("other").unwrap(), 1);
}

#[test]
fn move_targets_round_trip() {
    for t in [
        MoveTarget::Folder("f".into()),
        MoveTarget::Inbox,
        MoveTarget::Archive,
        MoveTarget::Junk,
        MoveTarget::DeletedItems,
    ] {
        assert_eq!(target_of(&place_of(&t)), t);
    }
}

#[test]
fn a_mail_that_is_gone_gives_no_red_line_but_a_missing_folder_does() {
    let item = anyhow::anyhow!("http 404: Item 'AAMk' doesn't exist.");
    let folder = anyhow::anyhow!("http 404: The specified folder could not be found");
    let no = anyhow::anyhow!("http 403: Access is denied");
    let delete = PendingOp::Delete { permanent: false };
    let to_junk = PendingOp::Move(Place::Junk);
    assert!(mail_is_gone(&delete, &item));
    assert!(mail_is_gone(&to_junk, &item));
    assert!(mail_is_gone(&PendingOp::Read(true), &item));
    assert!(!mail_is_gone(&to_junk, &folder));
    assert!(!mail_is_gone(&delete, &no));
}

/// what a personal account says, see mail::owa_calls
const OWA_GONE: &str = "owa DeleteItem: owa refused it: ErrorItemNotFound The specified object was not found in the store.";
const OWA_NO_SERVICE: &str = "owa DeleteItem gave http 404: <html>not found</html>";

#[test]
fn a_personal_account_that_has_not_the_mail_anymore_counts_as_deleted() {
    for permanent in [true, false] {
        let delete = PendingOp::Delete { permanent };
        assert!(mail_is_gone(&delete, &anyhow::anyhow!(OWA_GONE)));
        let store = store_with(&[("a", delete)]);
        let api = Script::new(&[Err(OWA_GONE)]);
        let r = run(replay(&api, &store, ACC));
        assert_eq!((r.done, r.dropped.len()), (1, 0));
        assert_eq!(api.asked().len(), 1);
    }
}

const OWA_MOVE_GONE: &str = "owa MoveItem: owa refused it: ErrorItemNotFound ";

/// A move that was cut off can be done already, the old id is gone then
#[test]
fn a_replayed_move_that_was_done_already_is_no_refusal() {
    let e = || anyhow::anyhow!(OWA_MOVE_GONE);
    for to in [Place::Inbox, Place::Archive, Place::Junk, Place::DeletedItems] {
        assert!(gone_already(&PendingOp::Move(to), &e()));
    }
    // an own folder too, when that one is missing the server has an other code
    let own = PendingOp::Move(Place::Folder("f".into()));
    let no_folder = anyhow::anyhow!("owa MoveItem: owa refused it: ErrorToFolderNotFound ");
    assert!(gone_already(&own, &e()) && mail_is_gone(&own, &e()));
    assert!(!gone_already(&own, &no_folder) && !mail_is_gone(&own, &no_folder));
    // and the service itself is no mail
    let no_service = anyhow::anyhow!("owa MoveItem gave http 404: <html>");
    assert!(!gone_already(&PendingOp::Move(Place::Archive), &no_service));
    assert!(!gone_already(&own, &no_service));
    // work account: the mail is gone, or the folder is
    assert!(gone_already(&own, &anyhow::anyhow!("http 404: Item 'AAMk' doesn't exist.")));
    assert!(!gone_already(&own, &anyhow::anyhow!("http 404: The specified folder could not be found")));
}

/// A big batch on a personal account killed half way: the first half was done
#[test]
fn a_batch_that_was_cut_off_goes_on_without_refusals() {
    let ids: Vec<String> = (0..200).map(|i| format!("m{i}")).collect();
    let op = PendingOp::Move(Place::Archive);
    let mut s = Store::open_in_memory().unwrap();
    s.sending_add(ACC, ids.iter().map(|i| (i.as_str(), &op))).unwrap();
    assert_eq!(s.sending_recover(ACC).unwrap(), 200);
    let store = Mutex::new(s);
    let answers: Vec<_> = (0..200).map(|i| if i < 100 { Err(OWA_MOVE_GONE) } else { Ok(None) }).collect();
    let api = Script::new(&answers);
    let r = run(replay(&api, &store, ACC));
    assert_eq!((r.done, r.dropped.len(), r.stopped), (200, 0, None));
    assert_eq!(api.asked().len(), 200);
    assert!(left(&store).is_empty());
}

#[test]
fn what_can_not_be_kept_is_told_and_the_rest_waits() {
    let s = Mutex::new(Store::open_in_memory().unwrap());
    let delete = || PendingOp::Delete { permanent: false };
    // the empty id is refused by the cache, like a full disk would
    let batch = || vec![Change::new("a", delete()), Change::new("", delete())];
    let (kept, lost) = keep_all(Some(&s), ACC, batch());
    assert_eq!((kept, lost.len()), (1, 1));
    assert_eq!(lost[0].0.id, "");
    assert_eq!(s.lock().unwrap().pending_count(ACC).unwrap(), 1);
    // no cache at all: nothing waits
    let (kept, lost) = keep_all(None, ACC, batch());
    assert_eq!((kept, lost.len()), (0, 2));
}

#[test]
fn a_404_of_the_service_itself_is_no_deleted_mail() {
    let delete = PendingOp::Delete { permanent: true };
    assert!(!mail_is_gone(&delete, &anyhow::anyhow!(OWA_NO_SERVICE)));
    let store = store_with(&[("a", delete)]);
    let api = Script::new(&[Err(OWA_NO_SERVICE), Err(OWA_NO_SERVICE)]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!((r.done, r.dropped.len()), (0, 1));
}

#[test]
fn one_change_that_never_works_does_not_block_the_others() {
    let store = store_with(&[
        ("a", PendingOp::Move(Place::DeletedItems)),
        ("a", PendingOp::Flag(true)),
        ("b", PendingOp::Read(true)),
    ]);
    let api = Script::new(&[Err("/x gave http 502: no idea"), Ok(None)]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!(r.done, 1);
    assert!(r.stopped.is_some_and(|w| w.contains("no idea")));
    // the second change of the same mail was not tried, the order of one mail stays
    let order: Vec<String> = api.asked().into_iter().map(|a| a.0).collect();
    assert_eq!(order, vec!["a", "b"]);
    assert_eq!(left(&store), vec!["a", "a"]);
    // only what the server took, for the found mails
    assert!(matches!(&r.marked[..], [c] if c.id == "b" && c.op == PendingOp::Read(true)));
}

#[test]
fn a_delete_that_is_refused_twice_brings_the_mail_back() {
    let mut s = Store::open_in_memory().unwrap();
    let mail = |id: &str| outlook_core::MessageSummary {
        id: id.into(),
        folder_id: "inbox".into(),
        ..Default::default()
    };
    s.upsert_messages(&[mail("a"), mail("b")]).unwrap();
    for id in ["a", "b"] {
        s.remove_message(id).unwrap();
        s.pending_add(ACC, id, &PendingOp::Delete { permanent: true }).unwrap();
    }
    let store = Mutex::new(s);
    let api = Script::new(&[Err("http 403: no"), Err("http 403: no"), Ok(None)]);
    let r = run(replay(&api, &store, ACC));
    assert_eq!((r.done, r.dropped.len()), (1, 1));
    // for the found mails, also when the cache never had it
    assert_eq!(r.back, ["a"]);
    let s = store.lock().unwrap();
    assert!(s.message("a").unwrap().is_some());
    // this one the server did take
    assert!(s.message("b").unwrap().is_none());
}

#[test]
fn only_refused_removals_come_back() {
    let mut s = Store::open_in_memory().unwrap();
    let mail = outlook_core::MessageSummary {
        id: "a".into(),
        folder_id: "inbox".into(),
        ..Default::default()
    };
    s.upsert_messages(&[mail]).unwrap();
    s.remove_message("a").unwrap();
    let store = Mutex::new(s);
    assert!(bring_back(&store, &["a".to_owned()]));
    assert!(store.lock().unwrap().message("a").unwrap().is_some());
    // not known here: the caller asks the server
    assert!(!bring_back(&store, &["x".to_owned()]));
}

#[test]
fn a_list_asked_before_a_waiting_delete_was_sent_does_not_bring_the_mail_back() {
    let mut s = Store::open_in_memory().unwrap();
    let mail = outlook_core::MessageSummary {
        id: "a".into(),
        folder_id: "inbox".into(),
        ..Default::default()
    };
    s.upsert_messages(std::slice::from_ref(&mail)).unwrap();
    s.remove_message("a").unwrap();
    s.pending_add(ACC, "a", &PendingOp::Delete { permanent: true }).unwrap();
    let since = s.removals_so_far();
    let store = Mutex::new(s);
    assert_eq!(run(replay(&Script::new(&[Ok(None)]), &store, ACC)).done, 1);
    // nothing waits anymore, so only the answer keeps it away
    let mut s = store.lock().unwrap();
    s.upsert_page(&[mail], since).unwrap();
    assert!(s.message("a").unwrap().is_none());
}

#[test]
fn more_accounts_answer_once_and_after_the_last() {
    let mut all = Together::new(2, "then");
    let one = Sent { moved: vec!["new".into()], refused: vec![("a".into(), "no".into())], queued: 0 };
    assert!(all.answer(one).is_none());
    let (then, sent) = all.answer(Sent { queued: 2, ..Default::default() }).unwrap();
    assert_eq!(then, "then");
    assert_eq!(sent.refused, [("a".to_owned(), "no".to_owned())]);
    assert_eq!(sent.queued, 2);
    // the open account can not move these back
    assert!(sent.moved.is_empty());
    assert!(all.answer(Sent::default()).is_none());
}
