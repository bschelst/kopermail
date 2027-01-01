// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Rules that run in this app for imap and pop accounts: does a rule match a mail, and
//! what do the matching rules do together. Pure, the app does the actions.

use regex::{Regex, RegexBuilder};

use crate::mailbox::{Rule, SentMe};

/// longest regex pattern a rule takes, in chars
pub const MAX_PATTERN: usize = 500;
/// memory a built pattern may use, a hostile one gets an error and not the whole ram
const PATTERN_MEMORY: usize = 1 << 20;
/// how deep groups may nest in a pattern
const PATTERN_NEST: u32 = 50;

/// What a rule looks at of one mail. To and Cc hold "Name <addr>" or a bare address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// the From as shown ("Name" or "Name <addr>")
    pub from: String,
    pub from_address: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// None: not known here (not in the cache), a body condition does not match then
    pub body: Option<String>,
    /// the sender check of the server failed: the From can be faked
    pub sender_failed: bool,
    /// bytes of the whole mail, 0 when not known (a size condition never matches then)
    pub size: u64,
}

/// The actions of all rules that matched a mail, in rule order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub move_to: Option<String>,
    pub delete: bool,
    pub mark_read: bool,
    pub flag: bool,
    pub categories: Vec<String>,
    pub focus: Option<bool>,
    /// names of the rules that matched
    pub matched: Vec<String>,
}

impl Plan {
    pub fn does_something(&self) -> bool {
        self.move_to.is_some()
            || self.delete
            || self.mark_read
            || self.flag
            || !self.categories.is_empty()
            || self.focus.is_some()
    }
}

/// Body words need the text of the mail.
pub fn needs_body(r: &Rule) -> bool {
    r.enabled && !r.body_contains.is_empty()
}

/// Cc is only in the whole mail, the list has the To.
pub fn needs_cc(r: &Rule) -> bool {
    r.enabled
        && (matches!(r.me, SentMe::Cc | SentMe::ToOrCc | SentMe::OnlyMe)
            || !r.sent_to.is_empty()
            || !r.recipient_contains.is_empty())
}

/// The rule looks at who sent it (From or sender words).
pub fn on_sender(r: &Rule) -> bool {
    !r.from.is_empty() || !r.sender_contains.is_empty()
}

/// A rule without any condition would hit every mail, that is never meant.
pub fn has_condition(r: &Rule) -> bool {
    !(r.from.is_empty()
        && r.sender_contains.is_empty()
        && r.subject_contains.is_empty()
        && r.body_contains.is_empty()
        && r.sent_to.is_empty()
        && r.recipient_contains.is_empty()
        && r.me == SentMe::Any
        && r.size_over_kb.is_none()
        && r.size_under_kb.is_none())
}

/// Build one pattern of a rule: case-insensitive, length and memory capped. The error
/// is a short line for the editor.
pub fn build_pattern(p: &str) -> Result<Regex, String> {
    let p = p.trim();
    if p.is_empty() {
        return Err(lang::tr!("A regex pattern is empty").into());
    }
    if p.chars().count() > MAX_PATTERN {
        return Err(lang::tr!("A regex pattern can be {n} characters at most", n = MAX_PATTERN));
    }
    let re = RegexBuilder::new(p)
        .case_insensitive(true)
        .size_limit(PATTERN_MEMORY)
        .dfa_size_limit(PATTERN_MEMORY)
        .nest_limit(PATTERN_NEST)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => lang::tr!("A regex pattern is too big").to_owned(),
            // the first line says what is wrong, the rest is a drawing of it
            e => lang::tr!(
                "Bad regex pattern: {why}",
                why = e.to_string()
                    .lines()
                    .last()
                    .map(|l| l.trim().trim_start_matches("error:").trim())
                    .unwrap_or(lang::tr!("not valid"))
            ),
        })?;
    // a pattern that hits the empty text hits every mail (.* or a* or foo|), a delete
    // rule with it would clean out the whole inbox
    if re.is_match("") {
        return Err(lang::tr!("A regex pattern that matches every mail is not allowed").into());
    }
    Ok(re)
}

/// The first bad pattern of a regex rule, for the editor. Word rules are always fine.
// only the tests use it, not in the app
#[cfg(test)]
pub fn check_patterns(r: &Rule) -> Result<(), String> {
    if !r.regex {
        return Ok(());
    }
    text_fields(r)
        .into_iter()
        .flatten()
        .try_for_each(|p| build_pattern(p).map(|_| ()))
}

#[cfg(test)]
fn text_fields(r: &Rule) -> [&[String]; 4] {
    [
        &r.sender_contains,
        &r.subject_contains,
        &r.body_contains,
        &r.recipient_contains,
    ]
}

/// Bigger than / smaller than in KB. An unknown size (0) matches no size condition.
pub fn size_matches(over_kb: Option<u32>, under_kb: Option<u32>, size: u64) -> bool {
    if over_kb.is_none() && under_kb.is_none() {
        return true;
    }
    if size == 0 {
        return false;
    }
    let kb = |n: u32| u64::from(n).saturating_mul(1024);
    over_kb.is_none_or(|n| size > kb(n)) && under_kb.is_none_or(|n| size < kb(n))
}

fn lower(s: &str) -> String {
    s.trim().to_lowercase()
}

/// the bare address of "Name <addr>", lowercase, empty when there is none
fn address_of(s: &str) -> String {
    crate::bare_address(s).map(lower).unwrap_or_default()
}

/// One "contains" condition ready to test: lowercase words, or built patterns.
#[derive(Debug, Clone)]
enum Test {
    /// empty: the condition is not filled in
    Words(Vec<String>),
    /// a bad pattern is left out; none left means it never matches
    Patterns(Vec<Regex>),
}

impl Test {
    fn new(list: &[String], regex: bool) -> Self {
        if regex && !list.is_empty() {
            Test::Patterns(list.iter().filter_map(|p| build_pattern(p).ok()).collect())
        } else {
            Test::Words(
                list.iter()
                    .map(|w| lower(w))
                    .filter(|w| !w.is_empty())
                    .collect(),
            )
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, Test::Words(w) if w.is_empty())
    }

    /// Not filled in matches all, else one value in one of the texts is enough.
    fn hits(&self, texts: &[&str]) -> bool {
        match self {
            Test::Words(w) if w.is_empty() => true,
            Test::Words(w) => {
                let texts: Vec<String> = texts.iter().map(|t| t.to_lowercase()).collect();
                w.iter()
                    .any(|w| texts.iter().any(|t| t.contains(w.as_str())))
            }
            Test::Patterns(p) => p.iter().any(|re| texts.iter().any(|t| re.is_match(t))),
        }
    }
}

/// A rule with its patterns built once, for a whole run over many mails.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub rule: Rule,
    sender: Test,
    subject: Test,
    body: Test,
    rcpt: Test,
}

impl Prepared {
    pub fn new(r: &Rule) -> Self {
        Self {
            rule: r.clone(),
            sender: Test::new(&r.sender_contains, r.regex),
            subject: Test::new(&r.subject_contains, r.regex),
            body: Test::new(&r.body_contains, r.regex),
            rcpt: Test::new(&r.recipient_contains, r.regex),
        }
    }
}

/// The enabled rules of a run in their order, built once.
#[derive(Debug, Clone, Default)]
pub struct RuleSet(Vec<Prepared>);

impl RuleSet {
    pub fn new(rules: &[Rule]) -> Self {
        let mut list: Vec<Prepared> = rules
            .iter()
            .filter(|r| r.enabled)
            .map(Prepared::new)
            .collect();
        list.sort_by_key(|p| p.rule.sequence);
        Self(list)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn plan(&self, m: &Facts, me: &[String]) -> Plan {
        plan_prepared(&self.0, m, me)
    }
}

fn is_me(list: &[String], me: &[String]) -> bool {
    list.iter().any(|a| {
        let a = address_of(a);
        !a.is_empty() && me.iter().any(|m| lower(m) == a)
    })
}

fn me_matches(want: SentMe, m: &Facts, me: &[String]) -> bool {
    match want {
        SentMe::Any => true,
        SentMe::To => is_me(&m.to, me),
        SentMe::Cc => is_me(&m.cc, me),
        SentMe::ToOrCc => is_me(&m.to, me) || is_me(&m.cc, me),
        // the only one it went to (Bcc'd mails have me nowhere, those do not count)
        SentMe::OnlyMe => m.to.len() == 1 && m.cc.is_empty() && is_me(&m.to, me),
    }
}

/// Do all filled in conditions of the rule match? Inside one condition one value is
/// enough. `me` are the own addresses of the account.
pub fn matches(r: &Rule, m: &Facts, me: &[String]) -> bool {
    matches_prepared(&Prepared::new(r), m, me)
}

fn matches_prepared(p: &Prepared, m: &Facts, me: &[String]) -> bool {
    let r = &p.rule;
    if !has_condition(r) {
        return false;
    }
    // a faked From must not move or delete mail on behalf of a trusted sender
    if m.sender_failed && on_sender(r) {
        return false;
    }
    let from = {
        let a = lower(&m.from_address);
        if a.is_empty() { address_of(&m.from) } else { a }
    };
    let people: Vec<&String> = m.to.iter().chain(&m.cc).collect();
    let from_ok = r.from.is_empty()
        || r.from
            .iter()
            .any(|f| address_of(f) == from && !from.is_empty());
    let sender_ok = p.sender.hits(&[&m.from, &from]);
    let subject_ok = p.subject.hits(&[&m.subject]);
    // no body known: a body condition does not match
    let body_ok = p.body.is_empty() || m.body.as_deref().is_some_and(|b| p.body.hits(&[b]));
    let sent_to_ok = r.sent_to.is_empty()
        || r.sent_to.iter().any(|s| {
            let s = address_of(s);
            !s.is_empty() && people.iter().any(|p| address_of(p) == s)
        });
    let rcpt_ok = p
        .rcpt
        .hits(&people.iter().map(|p| p.as_str()).collect::<Vec<_>>());
    size_matches(r.size_over_kb, r.size_under_kb, m.size)
        && from_ok
        && sender_ok
        && subject_ok
        && body_ok
        && sent_to_ok
        && rcpt_ok
        && me_matches(r.me, m, me)
}

/// The enabled rules in their order on one mail. The first move or delete wins, marks
/// and categories add up, "stop processing" ends it after that rule.
pub fn plan(rules: &[Rule], m: &Facts, me: &[String]) -> Plan {
    RuleSet::new(rules).plan(m, me)
}

/// `ordered`: enabled and sorted already, see `RuleSet`.
fn plan_prepared(ordered: &[Prepared], m: &Facts, me: &[String]) -> Plan {
    let mut p = Plan::default();
    for pr in ordered {
        let r = &pr.rule;
        if !matches_prepared(pr, m, me) {
            continue;
        }
        p.matched.push(r.name.clone());
        let placed = p.delete || p.move_to.is_some();
        // no delete for a mail with a failed sender check, it stays to be seen
        if r.delete && !placed && !m.sender_failed {
            p.delete = true;
        } else if let Some(f) = r.move_to.as_ref().filter(|f| !f.is_empty())
            && !placed
        {
            p.move_to = Some(f.clone());
        }
        p.mark_read |= r.mark_read;
        p.flag |= r.flag;
        for c in &r.categories {
            if !c.trim().is_empty() && !p.categories.iter().any(|x| x.eq_ignore_ascii_case(c)) {
                p.categories.push(c.trim().to_owned());
            }
        }
        if p.focus.is_none() {
            p.focus = r.focus;
        }
        if r.stop {
            break;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, seq: u32) -> Rule {
        Rule {
            name: name.into(),
            enabled: true,
            sequence: seq,
            ..Rule::default()
        }
    }

    fn mail() -> Facts {
        Facts {
            from: "Shop News <News@Shop.com>".into(),
            from_address: "News@Shop.com".into(),
            to: vec!["Alex <alex@home.example>".into()],
            cc: vec!["team@work.example".into()],
            subject: "Your Weekly Deals".into(),
            body: Some("Click here to Unsubscribe".into()),
            sender_failed: false,
            size: 40 * 1024,
        }
    }

    const ME: [&str; 2] = ["alex@home.example", "alex@work.example"];

    fn me() -> Vec<String> {
        ME.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn each_condition() {
        let m = mail();
        let me = me();
        let hit = |r: Rule| matches(&r, &m, &me);
        assert!(hit(Rule {
            from: vec!["news@shop.com".into()],
            ..rule("a", 1)
        }));
        assert!(!hit(Rule {
            from: vec!["other@shop.com".into()],
            ..rule("a", 1)
        }));
        assert!(hit(Rule {
            sender_contains: vec!["shop.com".into()],
            ..rule("a", 1)
        }));
        assert!(hit(Rule {
            sender_contains: vec!["shop news".into()],
            ..rule("a", 1)
        }));
        assert!(hit(Rule {
            subject_contains: vec!["nope".into(), "weekly".into()],
            ..rule("a", 1)
        }));
        assert!(!hit(Rule {
            subject_contains: vec!["invoice".into()],
            ..rule("a", 1)
        }));
        assert!(hit(Rule {
            body_contains: vec!["UNSUBSCRIBE".into()],
            ..rule("a", 1)
        }));
        assert!(hit(Rule {
            sent_to: vec!["Team <team@work.example>".into()],
            ..rule("a", 1)
        }));
        assert!(!hit(Rule {
            sent_to: vec!["boss@work.example".into()],
            ..rule("a", 1)
        }));
        assert!(hit(Rule {
            recipient_contains: vec!["work.example".into()],
            ..rule("a", 1)
        }));
        // all filled in ones must match
        assert!(!hit(Rule {
            from: vec!["news@shop.com".into()],
            subject_contains: vec!["invoice".into()],
            ..rule("a", 1)
        }));
        // no condition: never
        assert!(!hit(Rule {
            mark_read: true,
            ..rule("a", 1)
        }));
    }

    #[test]
    fn no_body_known_no_body_match() {
        let m = Facts {
            body: None,
            ..mail()
        };
        let r = Rule {
            body_contains: vec!["click".into()],
            ..rule("a", 1)
        };
        assert!(!matches(&r, &m, &me()));
        assert!(needs_body(&r) && !needs_cc(&r));
    }

    #[test]
    fn im_in_with_more_own_addresses() {
        let me = me();
        let m = mail();
        let with = |w: SentMe, m: &Facts| {
            matches(
                &Rule {
                    me: w,
                    ..rule("a", 1)
                },
                m,
                &me,
            )
        };
        assert!(with(SentMe::To, &m));
        assert!(!with(SentMe::Cc, &m));
        assert!(with(SentMe::ToOrCc, &m));
        assert!(!with(SentMe::OnlyMe, &m), "team is in cc");
        // the second own address in cc
        let cc = Facts {
            to: vec!["boss@work.example".into()],
            cc: vec!["ALEX@work.example".into()],
            ..mail()
        };
        assert!(with(SentMe::Cc, &cc) && with(SentMe::ToOrCc, &cc) && !with(SentMe::To, &cc));
        let only = Facts {
            to: vec!["alex@work.example".into()],
            cc: vec![],
            ..mail()
        };
        assert!(with(SentMe::OnlyMe, &only));
        let two = Facts {
            to: vec!["alex@work.example".into(), "x@y.example".into()],
            cc: vec![],
            ..mail()
        };
        assert!(!with(SentMe::OnlyMe, &two));
        // bcc: I am nowhere
        let bcc = Facts {
            to: vec!["list@x.example".into()],
            cc: vec![],
            ..mail()
        };
        assert!(!with(SentMe::ToOrCc, &bcc));
    }

    #[test]
    fn order_and_stop() {
        let m = mail();
        let me = me();
        let news = Rule {
            sender_contains: vec!["shop.com".into()],
            move_to: Some("f.News".into()),
            categories: vec!["Shops".into()],
            focus: Some(false),
            stop: true,
            ..rule("News", 2)
        };
        let read = Rule {
            subject_contains: vec!["deals".into()],
            mark_read: true,
            categories: vec!["shops".into(), "Deals".into()],
            move_to: Some("f.Deals".into()),
            ..rule("Deals", 1)
        };
        let flag = Rule {
            from: vec!["news@shop.com".into()],
            flag: true,
            ..rule("Flag", 3)
        };
        let p = plan(&[news.clone(), read.clone(), flag.clone()], &m, &me);
        // Deals runs first: its move wins, News stops before Flag
        assert_eq!(p.matched, ["Deals", "News"]);
        assert_eq!(p.move_to.as_deref(), Some("f.Deals"));
        assert!(p.mark_read && !p.flag);
        assert_eq!(p.categories, ["shops", "Deals"]);
        assert_eq!(p.focus, Some(false));
        // without stop the flag comes too
        let news = Rule {
            stop: false,
            ..news
        };
        let p = plan(&[news.clone(), read, flag.clone()], &m, &me);
        assert!(p.flag);
        // off rules do not run
        let off = Rule {
            enabled: false,
            ..flag
        };
        let p = plan(&[off], &m, &me);
        assert!(!p.does_something() && p.matched.is_empty());
    }

    #[test]
    fn delete_wins_over_a_later_move() {
        let m = mail();
        let del = Rule {
            subject_contains: vec!["deals".into()],
            delete: true,
            ..rule("Del", 1)
        };
        let mv = Rule {
            subject_contains: vec!["deals".into()],
            move_to: Some("f.X".into()),
            ..rule("Mv", 2)
        };
        let p = plan(&[mv.clone(), del.clone()], &m, &me());
        assert!(p.delete && p.move_to.is_none());
        // faked sender: no delete, the move of the next rule is fine
        let faked = Facts {
            sender_failed: true,
            ..mail()
        };
        let p = plan(&[mv, del], &faked, &me());
        assert!(!p.delete && p.move_to.as_deref() == Some("f.X"));
    }

    #[test]
    fn size_over_and_under() {
        assert!(size_matches(None, None, 0));
        assert!(size_matches(Some(10), None, 10 * 1024 + 1));
        assert!(!size_matches(Some(10), None, 10 * 1024));
        assert!(size_matches(None, Some(10), 10 * 1024 - 1));
        assert!(!size_matches(None, Some(10), 10 * 1024));
        assert!(size_matches(Some(1), Some(100), 50 * 1024));
        assert!(!size_matches(Some(1), Some(100), 200 * 1024));
        // size not known: no size condition matches
        assert!(!size_matches(Some(1), None, 0) && !size_matches(None, Some(1), 0));
        assert!(size_matches(Some(u32::MAX), None, u64::MAX));
        let me = me();
        let big = Rule {
            size_over_kb: Some(30),
            ..rule("a", 1)
        };
        assert!(has_condition(&big));
        assert!(matches(&big, &mail(), &me));
        assert!(!matches(
            &Rule {
                size_over_kb: Some(50),
                ..big.clone()
            },
            &mail(),
            &me
        ));
        let small = Rule {
            size_under_kb: Some(50),
            subject_contains: vec!["weekly".into()],
            ..rule("b", 1)
        };
        assert!(matches(&small, &mail(), &me));
        assert!(!matches(&small, &Facts { size: 0, ..mail() }, &me));
    }

    #[test]
    fn regex_conditions() {
        let m = mail();
        let me = me();
        let rx = |f: fn(&mut Rule, Vec<String>), p: &str| {
            let mut r = Rule {
                regex: true,
                ..rule("a", 1)
            };
            f(&mut r, vec![p.to_owned()]);
            matches(&r, &m, &me)
        };
        // case-insensitive by default
        assert!(rx(|r, v| r.subject_contains = v, r"^your\s+weekly"));
        assert!(!rx(|r, v| r.subject_contains = v, r"^weekly"));
        assert!(rx(|r, v| r.sender_contains = v, r"@shop\.com$"));
        assert!(rx(|r, v| r.body_contains = v, r"un(subscribe|follow)"));
        assert!(rx(|r, v| r.recipient_contains = v, r"^team@"));
        assert!(!rx(|r, v| r.recipient_contains = v, r"^boss@"));
        // without the regex flag the same text is plain words
        let plain = Rule {
            subject_contains: vec![r"^your".into()],
            ..rule("a", 1)
        };
        assert!(!matches(&plain, &m, &me));
        // a rule set builds once and plans like plan()
        let set = RuleSet::new(&[Rule {
            regex: true,
            subject_contains: vec!["deals$".into()],
            flag: true,
            ..rule("a", 1)
        }]);
        assert!(!set.is_empty() && set.plan(&m, &me).flag);
    }

    #[test]
    fn bad_or_too_long_regex_never_matches() {
        let m = mail();
        let me = me();
        assert!(build_pattern("(unclosed").is_err());
        assert!(build_pattern("  ").is_err());
        assert!(build_pattern("a{1,3}b").is_ok());
        let long = "a".repeat(MAX_PATTERN + 1);
        assert!(build_pattern(&long).unwrap_err().contains("500"));
        assert!(build_pattern(&"a".repeat(MAX_PATTERN)).is_ok());
        // a pattern that blows up in size gets an error, not the memory
        assert!(build_pattern(r"\w{1000}\w{1000}\w{1000}").is_err());
        let bad = Rule {
            regex: true,
            subject_contains: vec!["(weekly".into()],
            ..rule("a", 1)
        };
        assert!(check_patterns(&bad).is_err());
        assert!(!matches(&bad, &m, &me));
        let too_long = Rule {
            subject_contains: vec![format!("weekly{}", "x?".repeat(MAX_PATTERN))],
            ..bad.clone()
        };
        assert!(check_patterns(&too_long).is_err());
        assert!(!matches(&too_long, &m, &me));
        // one bad and one good: the good one still works
        let mixed = Rule {
            subject_contains: vec!["(".into(), "weekly".into()],
            ..bad
        };
        assert!(matches(&mixed, &m, &me));
        // word rules are not checked as patterns
        let words = Rule {
            subject_contains: vec!["(weekly".into()],
            ..rule("a", 1)
        };
        assert!(check_patterns(&words).is_ok());
    }

    #[test]
    fn a_pattern_matching_empty_is_refused() {
        for p in [".*", "a*", "foo|", "(?i)", "^", "^$", "x?"] {
            let e = build_pattern(p).expect_err(p);
            assert!(e.contains("every mail"), "{p}: {e}");
        }
        assert!(build_pattern("foo").is_ok() && build_pattern("a+").is_ok());
        let all = Rule {
            regex: true,
            subject_contains: vec![".*".into()],
            delete: true,
            ..rule("a", 1)
        };
        assert!(check_patterns(&all).is_err());
        // a saved one never matches
        assert!(!matches(&all, &mail(), &me()));
        assert!(!plan(&[all], &mail(), &me()).delete);
    }

    #[test]
    fn a_failed_sender_check_stops_sender_rules() {
        let faked = Facts {
            sender_failed: true,
            ..mail()
        };
        let me = me();
        let by_sender = Rule {
            from: vec!["news@shop.com".into()],
            focus: Some(true),
            ..rule("a", 1)
        };
        let words = Rule {
            sender_contains: vec!["shop".into()],
            ..rule("b", 1)
        };
        let subject = Rule {
            subject_contains: vec!["deals".into()],
            ..rule("c", 1)
        };
        assert!(matches(&by_sender, &mail(), &me));
        assert!(!matches(&by_sender, &faked, &me));
        assert!(!matches(&words, &faked, &me));
        assert!(matches(&subject, &faked, &me));
        assert!(on_sender(&by_sender) && !on_sender(&subject));
    }
}
