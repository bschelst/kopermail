// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use super::pass::{Ready, plan_changes, ready, without_text};

#[test]
fn a_rule_goes_there_and_back() {
    let r = LocalRule {
        id: "r1".into(),
        name: "News".into(),
        enabled: true,
        from: vec!["a@b.example".into()],
        me: RuleMe::OnlyMe,
        focus: Some(false),
        categories: vec!["Shops".into()],
        stop: true,
        ..LocalRule::default()
    };
    let m = to_rule(&r, 2);
    assert_eq!(m.sequence, 3);
    assert_eq!(m.me, SentMe::OnlyMe);
    assert_eq!(from_rule(&m), r);
}

#[test]
fn what_a_local_rule_needs() {
    let ok = Rule {
        name: "x".into(),
        subject_contains: vec!["a".into()],
        focus: Some(true),
        ..Rule::default()
    };
    assert!(check_local(&ok).is_ok());
    assert!(
        check_local(&Rule {
            name: " ".into(),
            ..ok.clone()
        })
        .is_err()
    );
    assert!(
        check_local(&Rule {
            focus: None,
            ..ok.clone()
        })
        .is_err()
    );
    assert!(
        check_local(&Rule {
            subject_contains: vec![],
            ..ok.clone()
        })
        .is_err()
    );
    assert!(
        check_local(&Rule {
            from: vec!["nope".into()],
            ..ok.clone()
        })
        .is_err()
    );
    // size alone is a condition, a range that can never match is not
    let size = Rule {
        subject_contains: vec![],
        size_over_kb: Some(100),
        ..ok.clone()
    };
    assert!(check_local(&size).is_ok());
    assert!(
        check_local(&Rule {
            size_under_kb: Some(100),
            ..size.clone()
        })
        .is_err()
    );
    assert!(
        check_local(&Rule {
            size_under_kb: Some(500),
            ..size.clone()
        })
        .is_ok()
    );
    assert!(
        check_local(&Rule {
            size_over_kb: Some(0),
            ..size
        })
        .is_err()
    );
    // a bad pattern is refused with the reason
    let bad = Rule {
        regex: true,
        subject_contains: vec!["(open".into()],
        ..ok.clone()
    };
    assert!(check_local(&bad).is_err_and(|why| why.starts_with("Subject contains: ")));
    assert!(
        check_local(&Rule {
            subject_contains: vec!["^in(voice|vite)$".into()],
            ..bad
        })
        .is_ok()
    );
    // round trip keeps the new fields
    let r = from_rule(&Rule {
        size_over_kb: Some(7),
        regex: true,
        ..ok
    });
    assert_eq!((r.size_over_kb, r.regex), (Some(7), true));
    assert_eq!(to_rule(&r, 0).size_over_kb, Some(7));
}

#[test]
fn facts_from_the_row_and_the_body() {
    let m = MessageSummary {
        from: "Ann".into(),
        from_address: "ann@example.com".into(),
        to: "Bob <bob@example.com>; carl@example.com".into(),
        subject: "Hi".into(),
        preview: "start".into(),
        ..MessageSummary::default()
    };
    let f = facts_of(
        &MessageSummary {
            size: 2048,
            ..m.clone()
        },
        None,
    );
    assert_eq!(f.size, 2048);
    let f = facts_of(&m, None);
    assert_eq!(f.to, ["Bob <bob@example.com>", "carl@example.com"]);
    assert_eq!(f.body, None, "the preview is no body");
    assert!(!f.sender_failed);
    let b = outlook_core::MessageBody {
        id: "1".into(),
        to: vec!["bob@example.com".into()],
        cc: vec!["me@example.com".into()],
        bcc: vec![],
        from: String::new(),
        text: "whole text".into(),
        html: None,
    };
    let f = facts_of(&m, Some(&b));
    assert_eq!(f.cc, ["me@example.com"]);
    assert_eq!(f.body.as_deref(), Some("whole text"));
}

#[test]
fn no_decision_on_missing_facts() {
    // no rule wants the text: always
    assert_eq!(ready(false, false, 10), Ready::All);
    assert_eq!(ready(true, true, 10), Ready::All);
    // wanted and small enough to fetch: wait for it
    assert_eq!(ready(true, false, 10), Ready::Later);
    assert_eq!(ready(true, false, MAX_RULE_FETCH), Ready::Later);
    // too big: without the rules that want it
    assert_eq!(ready(true, false, MAX_RULE_FETCH + 1), Ready::WithoutText);
    let body = Rule {
        name: "b".into(),
        enabled: true,
        body_contains: vec!["x".into()],
        ..Rule::default()
    };
    let only = Rule {
        name: "o".into(),
        enabled: true,
        me: SentMe::OnlyMe,
        ..Rule::default()
    };
    let subject = Rule {
        name: "s".into(),
        enabled: true,
        subject_contains: vec!["x".into()],
        ..Rule::default()
    };
    let left = without_text(&[body, only, subject]);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "s");
}

#[test]
fn the_bar_says_what_waits() {
    assert_eq!(rules_notice(Run::Auto, 2, 0), "Rules: 2 mails handled");
    let hand = Run::ByHand {
        capped: false,
        mark: false,
    };
    assert_eq!(
        rules_notice(hand, 0, 3),
        "Run rules: no mail matched, 3 wait for their text"
    );
    assert_eq!(rules_notice(hand, 12, 0), "Run rules: applied to 12 mails");
    assert_eq!(
        rules_notice(
            Run::ByHand {
                capped: true,
                mark: true
            },
            1,
            0
        ),
        "Run rules: applied to 1 mail (only the newest 5000 looked at)"
    );
}

#[test]
fn only_a_full_run_marks_mail_done() {
    assert!(Run::Auto.marks());
    assert!(
        Run::ByHand {
            capped: false,
            mark: true
        }
        .marks()
    );
    assert!(
        !Run::ByHand {
            capped: true,
            mark: false
        }
        .marks()
    );
    let mut s = Store::open_in_memory().unwrap();
    let m = MessageSummary {
        id: "1".into(),
        folder_id: "inbox".into(),
        subject: "Weekly deals".into(),
        received: 10,
        ..MessageSummary::default()
    };
    s.upsert_messages(std::slice::from_ref(&m)).unwrap();
    s.mark_local(&["1".to_owned()], false, now()).unwrap();
    let store = Mutex::new(s);
    let one = vec![Rule {
        id: "a".into(),
        name: "a".into(),
        enabled: true,
        subject_contains: vec!["deals".into()],
        flag: true,
        ..Rule::default()
    }];
    let unruled = |st: &Mutex<Store>| st.lock().unwrap().unruled_in("inbox", 0, i64::MAX, 50).unwrap();
    // one rule by hand: the other rules still have to run on it
    let out = rules_pass(None, &store, &one, None, std::slice::from_ref(&m), &[], false);
    assert_eq!(out.hit, 1);
    assert_eq!(unruled(&store).len(), 1);
    rules_pass(None, &store, &one, None, std::slice::from_ref(&m), &[], true);
    assert!(unruled(&store).is_empty());
}

#[test]
fn the_plan_goes_into_the_cache() {
    let mut s = Store::open_in_memory().unwrap();
    let m = MessageSummary {
        id: "1".into(),
        folder_id: "inbox".into(),
        focused: true,
        categories: vec!["Red".into()],
        ..MessageSummary::default()
    };
    s.upsert_messages(std::slice::from_ref(&m)).unwrap();
    let p = Plan {
        mark_read: true,
        flag: true,
        categories: vec!["red".into(), "Shops".into()],
        focus: Some(false),
        move_to: Some("f.News".into()),
        ..Plan::default()
    };
    let c = plan_changes(&mut s, &m, &p);
    let ops: Vec<_> = c.iter().map(|c| c.op.clone()).collect();
    assert_eq!(
        ops,
        [
            PendingOp::Read(true),
            PendingOp::Flag(true),
            PendingOp::Categories(vec!["Red".into(), "Shops".into()]),
            PendingOp::Focused(false),
            PendingOp::Move(Place::Folder("f.News".into())),
        ]
    );
    assert!(
        s.message("1").unwrap().is_none(),
        "moved out of the cache folder"
    );
}

// closed half way the pass, the move still has to go out the next time
#[test]
fn a_rule_move_is_in_the_queue_before_the_mail_counts_as_done() {
    let mut s = Store::open_in_memory().unwrap();
    let m = MessageSummary {
        id: "1".into(),
        folder_id: "inbox".into(),
        subject: "Weekly deals".into(),
        received: 10,
        ..MessageSummary::default()
    };
    s.upsert_messages(std::slice::from_ref(&m)).unwrap();
    let store = Mutex::new(s);
    let rules = vec![Rule {
        id: "a".into(),
        name: "a".into(),
        enabled: true,
        subject_contains: vec!["deals".into()],
        move_to: Some("shop".into()),
        ..Rule::default()
    }];
    let out = rules_pass(Some("acc"), &store, &rules, None, std::slice::from_ref(&m), &[], true);
    assert_eq!((out.hit, out.queued, out.changes.len()), (1, 1, 0));
    assert_eq!(out.gone, ["1"]);
    let waiting = store.lock().unwrap().pending("acc").unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].target, "1");
}

fn junk_store() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    let folder = |id: &str| outlook_core::Folder { id: id.into(), name: id.into(), ..Default::default() };
    s.upsert_folders(&[folder("inbox"), folder("spam")]).unwrap();
    s.set_folder_ranks(&[("inbox".into(), 0), ("spam".into(), 4)]).unwrap();
    let old: Vec<MessageSummary> = (0..30i64)
        .flat_map(|i| [prize("spam", i), notes("inbox", i)])
        .collect();
    s.upsert_messages(&old).unwrap();
    s
}

fn prize(folder: &str, i: i64) -> MessageSummary {
    MessageSummary {
        id: format!("p{i}"),
        folder_id: folder.into(),
        from_address: format!("x{i}@win{i}.example"),
        subject: "You won a prize".into(),
        preview: "Claim your free prize money today, click here".into(),
        received: 100 + i,
        ..MessageSummary::default()
    }
}

fn notes(folder: &str, i: i64) -> MessageSummary {
    MessageSummary {
        id: format!("n{i}"),
        folder_id: folder.into(),
        from_address: format!("col{i}@office.example"),
        subject: "Meeting notes".into(),
        preview: "Here are the notes of our project meeting this week".into(),
        received: 100 + i,
        is_read: true,
        ..MessageSummary::default()
    }
}

fn junk_run(s: Store, known: &[&str], rules: &[Rule], new: &[MessageSummary]) -> (PassOut, Mutex<Store>) {
    let store = Mutex::new(s);
    store.lock().unwrap().upsert_messages(new).unwrap();
    let known = known.iter().map(|k| (*k).to_owned()).collect();
    let junk = JunkPass::new("spam".into(), known, HashSet::from(["mine".to_owned()])).taught(&store);
    let out = rules_pass(Some("acc"), &store, rules, Some(&junk), new, &[], true);
    (out, store)
}

#[test]
fn the_junk_filter_moves_junk_and_leaves_the_rest() {
    let new = [prize("inbox", 500), notes("inbox", 501)];
    let (out, store) = junk_run(junk_store(), &[], &[], &new);
    assert_eq!((out.junk, out.hit, out.queued), (1, 0, 1));
    assert_eq!(out.gone, ["p500"]);
    let s = store.lock().unwrap();
    assert_eq!(s.pending("acc").unwrap()[0].op().unwrap(), PendingOp::Move(Place::Folder("spam".into())));
    assert!(s.message("n501").unwrap().is_some());
}

#[test]
fn people_i_know_and_my_conversations_never_go_to_junk() {
    let thread = MessageSummary { conversation_id: "mine".into(), ..prize("inbox", 501) };
    let (out, _) = junk_run(junk_store(), &["x500@win500.example"], &[], &[prize("inbox", 500), thread.clone()]);
    assert_eq!(out.junk, 0);
    // but a faked sender is nobody I know
    let faked = MessageSummary { sender_auth: outlook_core::sender_auth::FAILED, ..thread };
    let (out, _) = junk_run(junk_store(), &["x501@win501.example"], &[], &[faked]);
    assert_eq!(out.junk, 1);
}

#[test]
fn a_rule_wins_from_the_junk_filter() {
    let rules = vec![Rule {
        id: "a".into(),
        name: "a".into(),
        enabled: true,
        subject_contains: vec!["prize".into()],
        flag: true,
        ..Rule::default()
    }];
    let (out, store) = junk_run(junk_store(), &[], &rules, &[prize("inbox", 500)]);
    assert_eq!((out.junk, out.hit), (0, 1));
    assert!(store.lock().unwrap().message("p500").unwrap().is_some());
}

// on imap it has a new id then, and is not read
#[test]
fn a_mail_taken_out_of_junk_does_not_go_back() {
    let mut s = junk_store();
    s.learn_junk(1).unwrap();
    s.remove_message("p7").unwrap();
    let back = MessageSummary { id: "new-id".into(), folder_id: "inbox".into(), ..prize("inbox", 7) };
    let (out, _) = junk_run(s, &[], &[], &[back]);
    assert_eq!(out.junk, 0);
}

// weeks later, with more newer mails than the lessons look at
#[test]
fn an_old_mail_taken_out_of_junk_does_not_go_back_too() {
    let mut s = junk_store();
    let own = prize("inbox", 40);
    s.junk_by_filter(&own, 1).unwrap();
    let newer: Vec<_> = (1000..2100).map(|i| notes("inbox", i)).collect();
    s.upsert_messages(&newer).unwrap();
    let back = MessageSummary { id: "new-id".into(), ..own };
    let (out, _) = junk_run(s, &[], &[], &[back, prize("inbox", 41)]);
    // the other one shows that the filter is awake
    assert_eq!(out.gone, ["p41"]);
}
