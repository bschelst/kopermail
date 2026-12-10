// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which colour a mail gets in the list, from the colour rules of Settings > Mail.
//! The conditions run on the same engine as the local inbox rules, so "contains"
//! and the faked-sender check work the same way.

use mail::local_rules::{Facts, matches};
use mail::mailbox::Rule;
use outlook_core::MessageSummary;
use settings::{ColourRule, RuleColour};

/// The enabled rules, made ready once per list draw.
pub(crate) struct ColourRules(Vec<(ColourRule, Rule)>);

impl ColourRules {
    pub(crate) fn new(list: &[ColourRule]) -> Self {
        Self(
            list.iter()
                .filter(|r| r.enabled && r.has_condition())
                .map(|r| (r.clone(), as_rule(r)))
                .collect(),
        )
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The colour of the first rule that fits, for a mail of account `owner`.
    pub(crate) fn colour_of(&self, m: &MessageSummary, owner: &str) -> Option<RuleColour> {
        if self.0.is_empty() {
            return None;
        }
        let facts: Facts = crate::local_rules::facts_of(m, None);
        self.0
            .iter()
            .find(|(r, rule)| fits(r, rule, m, &facts, owner))
            .map(|(r, _)| r.colour)
    }
}

fn fits(r: &ColourRule, rule: &Rule, m: &MessageSummary, facts: &Facts, owner: &str) -> bool {
    if r.account.as_deref().is_some_and(|a| a != owner) {
        return false;
    }
    if r.unread_only && m.is_read {
        return false;
    }
    if r.important_only && !m.high_importance {
        return false;
    }
    // only unread / important: no text to check
    !r.has_text_condition() || matches(rule, facts, &[])
}

fn as_rule(r: &ColourRule) -> Rule {
    Rule {
        name: r.name.clone(),
        enabled: true,
        from: r.from.clone(),
        sender_contains: r.sender_contains.clone(),
        subject_contains: r.subject_contains.clone(),
        recipient_contains: r.recipient_contains.clone(),
        ..Default::default()
    }
}

/// The shade for the list: light text on a dark list, dark text on a light one.
pub(crate) fn hsla_of(c: RuleColour, dark_list: bool) -> gpui::Hsla {
    let (light, dark) = c.rgb();
    gpui::rgb(if dark_list { dark } else { light }).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(from: &str, subject: &str) -> MessageSummary {
        MessageSummary {
            id: "1".into(),
            from: from.into(),
            from_address: from.into(),
            subject: subject.into(),
            ..Default::default()
        }
    }

    fn rule(colour: RuleColour) -> ColourRule {
        ColourRule {
            id: "r".into(),
            name: "r".into(),
            enabled: true,
            colour,
            ..Default::default()
        }
    }

    #[test]
    fn first_fitting_rule_gives_the_colour() {
        let list = [
            ColourRule {
                subject_contains: vec!["invoice".into()],
                ..rule(RuleColour::Green)
            },
            ColourRule {
                from: vec!["boss@x.example".into()],
                ..rule(RuleColour::Red)
            },
        ];
        let set = ColourRules::new(&list);
        let m = mail("boss@x.example", "Your Invoice");
        assert_eq!(set.colour_of(&m, "a"), Some(RuleColour::Green));
        let m = mail("boss@x.example", "lunch");
        assert_eq!(set.colour_of(&m, "a"), Some(RuleColour::Red));
        assert_eq!(set.colour_of(&mail("x@y.example", "lunch"), "a"), None);
    }

    #[test]
    fn account_unread_and_off_are_kept() {
        let on_b = ColourRule {
            account: Some("b".into()),
            subject_contains: vec!["x".into()],
            ..rule(RuleColour::Blue)
        };
        let set = ColourRules::new(&[on_b]);
        assert_eq!(set.colour_of(&mail("a@b.c", "x"), "a"), None);
        assert_eq!(set.colour_of(&mail("a@b.c", "x"), "b"), Some(RuleColour::Blue));

        let unread = ColourRule {
            unread_only: true,
            subject_contains: vec!["x".into()],
            ..rule(RuleColour::Blue)
        };
        let mut read = mail("a@b.c", "x");
        read.is_read = true;
        assert_eq!(ColourRules::new(&[unread]).colour_of(&read, "a"), None);

        let off = ColourRule {
            enabled: false,
            subject_contains: vec!["x".into()],
            ..rule(RuleColour::Blue)
        };
        assert!(ColourRules::new(&[off]).is_empty());
    }

    #[test]
    fn a_faked_sender_gets_no_sender_colour() {
        let r = ColourRule {
            from: vec!["boss@x.example".into()],
            ..rule(RuleColour::Red)
        };
        let mut m = mail("boss@x.example", "pay this");
        m.sender_auth = outlook_core::sender_auth::FAILED;
        assert_eq!(ColourRules::new(&[r]).colour_of(&m, "a"), None);
    }
}
