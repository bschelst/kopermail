// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Rules that run in this app for imap and pop accounts: does a rule match a mail, and
//! what do the matching rules do together. Pure, the app does the actions.

use crate::mailbox::{Rule, SentMe};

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
        && r.me == SentMe::Any)
}

fn lower(s: &str) -> String {
    s.trim().to_lowercase()
}

/// the bare address of "Name <addr>", lowercase, empty when there is none
fn address_of(s: &str) -> String {
    crate::bare_address(s).map(lower).unwrap_or_default()
}

fn any_word_in(words: &[String], texts: &[&str]) -> bool {
    let texts: Vec<String> = texts.iter().map(|t| t.to_lowercase()).collect();
    words
        .iter()
        .map(|w| lower(w))
        .filter(|w| !w.is_empty())
        .any(|w| texts.iter().any(|t| t.contains(&w)))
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
    let sender_ok =
        r.sender_contains.is_empty() || any_word_in(&r.sender_contains, &[&m.from, &from]);
    let subject_ok =
        r.subject_contains.is_empty() || any_word_in(&r.subject_contains, &[&m.subject]);
    let body_ok = r.body_contains.is_empty()
        || m.body
            .as_deref()
            .is_some_and(|b| any_word_in(&r.body_contains, &[b]));
    let sent_to_ok = r.sent_to.is_empty()
        || r.sent_to.iter().any(|s| {
            let s = address_of(s);
            !s.is_empty() && people.iter().any(|p| address_of(p) == s)
        });
    let rcpt_ok = r.recipient_contains.is_empty()
        || any_word_in(
            &r.recipient_contains,
            &people.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        );
    from_ok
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
    let mut ordered: Vec<&Rule> = rules.iter().filter(|r| r.enabled).collect();
    ordered.sort_by_key(|r| r.sequence);
    let mut p = Plan::default();
    for r in ordered {
        if !matches(r, m, me) {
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
