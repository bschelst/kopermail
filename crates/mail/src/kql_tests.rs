// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use outlook_core::search_query::Day;

fn q(text: &str) -> Query {
    Query::parse(text, Day::new(2026, 12, 2).unwrap())
}

#[test]
fn keys_map_to_kql() {
    assert_eq!(
        kql(&q("from:ana subject:\"q4 plan\" has:attachment")),
        r#"from:\"ana\" AND subject:\"q4 plan\" AND hasattachment:true"#
    );
    assert_eq!(
        kql(&q("before:2026-11-01 after:yesterday size:>1k")),
        "received<2026-11-01 AND received>=2026-12-01 AND size>1024"
    );
    assert_eq!(kql(&q("on:today")), "received:2026-12-02");
}

#[test]
fn negation_and_words() {
    assert_eq!(kql(&q("-cc:bob hello")), r#"NOT cc:\"bob\" AND \"hello\""#);
    // a typed OR is a word, not an operator
    assert_eq!(kql(&q("OR")), r#"\"OR\""#);
}

#[test]
fn quotes_and_backslashes_can_not_break_out() {
    let k = kql(&q(r#"from:a\b subject:x\"y"#));
    assert!(!k.contains(r#"\\"#), "{k}");
    assert_eq!(k.matches('"').count(), k.matches(r#"\""#).count());
}

#[test]
fn flags_are_left_for_the_hits() {
    assert_eq!(kql(&q("is:unread category:red in:archive is:pinned")), "");
    assert_eq!(
        flag_filter(&q("is:unread -is:flagged")),
        "IsRead eq false and Flag/FlagStatus ne 'Flagged'"
    );
}

#[test]
fn paths() {
    let p = search_path("from:ana", &q("from:ana"), false, 50, None).unwrap();
    assert!(p.starts_with("/api/beta/me/messages?$search=%22from%3A%5C%22ana%5C%22%22&$top=50"));
    let p = search_path("is:unread", &q("is:unread"), false, 50, None).unwrap();
    assert!(p.contains("$filter=IsRead%20eq%20false"));
    assert!(search_path("is:pinned", &q("is:pinned"), false, 50, None).is_err());
    let p = search_path("from:a b&c", &q("from:a b&c"), true, 9999, None).unwrap();
    assert_eq!(p, "/api/beta/me/messages?x-query=from%3Aa%20b%26c&$top=200");
}

#[test]
fn a_folder_search_asks_only_that_folder() {
    let p = search_path("from:ana", &q("from:ana"), false, 50, Some("AA/b=")).unwrap();
    assert!(p.starts_with("/api/beta/me/mailfolders/AA%2Fb%3D/messages?$search="), "{p}");
    // a mail server searches like before, the folder does not go in the path
    let p = search_path("from:ana", &q("from:ana"), true, 50, Some("AA")).unwrap();
    assert!(p.starts_with("/api/beta/me/messages?x-query="), "{p}");
}

#[test]
fn keeps_checks_the_rest() {
    let m = MessageSummary {
        id: "m1".into(),
        folder_id: "f1".into(),
        is_read: false,
        categories: vec!["Red".into()],
        ..Default::default()
    };
    let folder = |id: &str| (id == "f1").then(|| "Archive".to_owned());
    let pinned = |_: &str| false;
    let ok = |t: &str| keeps(&m, &q(t), &folder, &pinned);
    assert!(ok("is:unread category:red in:archive"));
    assert!(ok("from:whatever"));
    assert!(!ok("is:read"));
    assert!(!ok("-in:archive"));
    assert!(!ok("is:pinned"));
    assert!(ok("-is:flagged"));
    assert!(!ok("category:blue"));
}

#[test]
fn long_kql_is_cut_at_a_clause() {
    let text = format!("subject:{} ", "abcdefghijklmnopqrstuvwxyz".repeat(3));
    let text = text.repeat(32);
    let k = kql(&q(&text));
    assert!(k.len() <= MAX_KQL);
    assert!(k.len() > MAX_KQL / 2);
    assert!(k.ends_with(r#"\""#));
}
