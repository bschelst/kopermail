// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn today() -> Day {
    Day::new(2026, 12, 2).unwrap()
}

fn filters(text: &str) -> Vec<(bool, Filter)> {
    Query::parse(text, today())
        .terms
        .into_iter()
        .map(|t| (t.negated, t.filter))
        .collect()
}

fn one(text: &str) -> Filter {
    let mut f = filters(text);
    assert_eq!(f.len(), 1, "{text}: {f:?}");
    f.remove(0).1
}

#[test]
fn plain_words_are_text_and_no_operators() {
    let q = Query::parse("hello  world", today());
    assert_eq!(q.terms.len(), 2);
    assert!(!q.has_operators());
    assert_eq!(q.terms[0].filter, Filter::Text("hello".into()));
}

#[test]
fn empty_and_spaces_give_nothing() {
    assert!(Query::parse("", today()).is_empty());
    assert!(Query::parse("   \t ", today()).is_empty());
    assert!(Query::parse("-", today()).terms.len() == 1);
}

#[test]
fn keys_are_case_insensitive() {
    assert_eq!(one("FROM:ana"), Filter::From("ana".into()));
    assert_eq!(one("Subject:Report"), Filter::Subject("Report".into()));
    assert_eq!(one("IS:UNREAD"), Filter::Unread);
    assert_eq!(one("Has:Attachments"), Filter::HasAttachment);
}

#[test]
fn every_key() {
    assert_eq!(one("to:bob@x.com"), Filter::To("bob@x.com".into()));
    assert_eq!(one("cc:jan"), Filter::Cc("jan".into()));
    assert_eq!(one("body:invoice"), Filter::Body("invoice".into()));
    assert_eq!(one("is:read"), Filter::Read);
    assert_eq!(one("is:flagged"), Filter::Flagged);
    assert_eq!(one("is:pinned"), Filter::Pinned);
    assert_eq!(one("in:Archive"), Filter::In("Archive".into()));
    assert_eq!(one("folder:sent"), Filter::In("sent".into()));
    assert_eq!(one("category:Red"), Filter::Category("Red".into()));
}

#[test]
fn quoted_values_and_phrases() {
    assert_eq!(one("from:\"Ana Lopez\""), Filter::From("Ana Lopez".into()));
    assert_eq!(one("\"big deal\""), Filter::Text("big deal".into()));
    assert_eq!(
        filters("subject:\"q4 numbers\" is:unread"),
        vec![
            (false, Filter::Subject("q4 numbers".into())),
            (false, Filter::Unread)
        ]
    );
    // a colon inside a phrase is no key
    assert_eq!(one("\"re: hello\""), Filter::Text("re: hello".into()));
}

#[test]
fn unclosed_quote_takes_the_rest() {
    assert_eq!(one("subject:\"half open"), Filter::Subject("half open".into()));
}

#[test]
fn negation() {
    assert_eq!(filters("-is:read"), vec![(true, Filter::Read)]);
    assert_eq!(filters("-spam"), vec![(true, Filter::Text("spam".into()))]);
    assert_eq!(
        filters("-from:\"x y\""),
        vec![(true, Filter::From("x y".into()))]
    );
    assert!(Query::parse("-spam", today()).has_operators());
}

#[test]
fn unknown_key_is_plain_text() {
    assert_eq!(one("foo:bar"), Filter::Text("foo:bar".into()));
    assert_eq!(one("http://x.org"), Filter::Text("http://x.org".into()));
    assert_eq!(one("10:30"), Filter::Text("10:30".into()));
    assert!(!Query::parse("foo:bar", today()).has_operators());
}

#[test]
fn bad_value_is_plain_text() {
    assert_eq!(one("is:great"), Filter::Text("is:great".into()));
    assert_eq!(one("has:cat"), Filter::Text("has:cat".into()));
    assert_eq!(one("before:soon"), Filter::Text("before:soon".into()));
    assert_eq!(one("size:>lots"), Filter::Text("size:>lots".into()));
    assert_eq!(one("on:2026-02-30"), Filter::Text("on:2026-02-30".into()));
}

#[test]
fn a_key_without_value_is_ignored_while_typing() {
    assert!(Query::parse("from:", today()).is_empty());
    assert_eq!(filters("hello subject:"), vec![(false, Filter::Text("hello".into()))]);
}

#[test]
fn dates() {
    let d = |y, m, dd| Day::new(y, m, dd).unwrap();
    assert_eq!(one("before:2026-11-03"), Filter::Before(d(2026, 11, 3)));
    assert_eq!(one("after:2026/1/9"), Filter::After(d(2026, 1, 9)));
    assert_eq!(one("on:today"), Filter::On(today()));
    assert_eq!(one("on:Yesterday"), Filter::On(d(2026, 12, 1)));
    assert_eq!(one("before:2024-02-29"), Filter::Before(d(2024, 2, 29)));
    assert_eq!(one("before:2023-02-29"), Filter::Text("before:2023-02-29".into()));
    assert_eq!(one("after:26-01-01"), Filter::Text("after:26-01-01".into()));
}

#[test]
fn yesterday_over_new_year() {
    let q = Query::parse("on:yesterday", Day::new(2027, 1, 1).unwrap());
    assert_eq!(q.terms[0].filter, Filter::On(Day::new(2026, 12, 31).unwrap()));
}

#[test]
fn day_math() {
    let d = Day::new(1970, 1, 1).unwrap();
    assert_eq!(d.epoch_days(), 0);
    let x = Day::new(2026, 11, 3).unwrap();
    assert_eq!(Day::from_epoch_days(x.epoch_days()), Some(x));
    assert_eq!(x.epoch_days(), 20_760);
    assert_eq!(x.imap(), "3-Nov-2026");
    assert_eq!(x.iso(), "2026-11-03");
    assert_eq!(x.start_unix(3600), 20_760 * 86_400 - 3600);
    assert_eq!(x.plus_days(30), Day::new(2026, 12, 3));
    assert!(Day::new(2026, 13, 1).is_none());
    assert!(Day::new(2026, 4, 31).is_none());
}

#[test]
fn sizes() {
    assert_eq!(one("size:>10k"), Filter::Larger(10 * 1024));
    assert_eq!(one("size:<2MB"), Filter::Smaller(2 << 20));
    assert_eq!(one("size:500"), Filter::Larger(500));
    assert_eq!(one("larger:1m"), Filter::Larger(1 << 20));
    assert_eq!(one("smaller:3kb"), Filter::Smaller(3 << 10));
    // no overflow panic
    assert_eq!(
        one("size:>99999999999999999999g"),
        Filter::Text("size:>99999999999999999999g".into())
    );
    assert_eq!(
        one("size:>18446744073709551615g"),
        Filter::Text("size:>18446744073709551615g".into())
    );
}

#[test]
fn spans_point_at_the_term() {
    let text = "hello from:ana is:unread";
    let q = Query::parse(text, today());
    let (a, b) = q.terms[1].span;
    assert_eq!(&text[a..b], "from:ana");
    assert_eq!(without_span(text, q.terms[1].span), "hello is:unread");
    assert_eq!(without_span(text, (5, 999)), text);
}

#[test]
fn spans_with_multibyte_text() {
    let text = "héllo -subject:\"ça va\"";
    let q = Query::parse(text, today());
    assert_eq!(q.terms[1].filter, Filter::Subject("ça va".into()));
    assert_eq!(without_span(text, q.terms[1].span), "héllo");
}

#[test]
fn many_terms_are_capped() {
    let text = "w ".repeat(100);
    assert_eq!(Query::parse(&text, today()).terms.len(), MAX_TERMS);
}

#[test]
fn long_values_are_cut() {
    let text = format!("from:{}", "a".repeat(1000));
    match one(&text) {
        Filter::From(v) => assert_eq!(v.chars().count(), MAX_VALUE),
        f => panic!("{f:?}"),
    }
}

#[test]
fn control_chars_are_dropped() {
    assert_eq!(one("from:a\u{0}b"), Filter::From("ab".into()));
}

#[test]
fn operators_skip_plain_words() {
    let q = Query::parse("hi is:unread there", today());
    let ops: Vec<_> = q.operators().map(Term::label).collect();
    assert_eq!(ops, vec!["unread"]);
}

#[test]
fn labels() {
    let q = Query::parse(
        "-is:read size:>2m before:2026-01-02 \"a b\" from:x",
        today(),
    );
    let l: Vec<_> = q.terms.iter().map(Term::label).collect();
    assert_eq!(
        l,
        vec![
            "not read",
            "larger than 2 MB",
            "before 2026-01-02",
            "\"a b\"",
            "from: x"
        ]
    );
}

#[test]
fn completions_fit_the_last_word() {
    let c = completions("hello is:");
    assert!(c.iter().any(|(o, _)| *o == "is:unread"));
    assert!(c.iter().all(|(o, _)| o.starts_with("is:")));
    assert!(completions("hello ").is_empty());
    assert!(completions("").is_empty());
    assert!(completions("zzz").is_empty());
    assert!(completions("is:unread").is_empty());
    assert!(!completions("-fr").is_empty());
    assert!(!completions("SUB").is_empty());
}

#[test]
fn complete_replaces_the_last_word() {
    assert_eq!(complete("hello fr", "from:"), "hello from:");
    assert_eq!(complete("-is:u", "is:unread"), "-is:unread ");
    assert_eq!(complete("x size", "size:>"), "x size:>");
    assert_eq!(complete("", "in:"), "in:");
}
