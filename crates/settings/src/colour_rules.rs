// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Colour rules for the message list, like the conditional formatting of outlook:
//! a mail that fits gets its sender and subject in a own colour. Only the look, the
//! mail itself is not touched, so it works the same for every kind of account.

use lang::tr;
use serde::{Deserialize, Serialize};

pub const MAX_COLOUR_RULES: usize = 50;
pub const MAX_COLOUR_RULE_NAME: usize = 80;
/// values in one condition (addresses or words)
pub const MAX_COLOUR_RULE_WORDS: usize = 30;
pub const MAX_COLOUR_RULE_WORD: usize = 200;
const MAX_ID: usize = 64;

/// A fixed set, so a rule can not make the text unreadable with a bad colour. The app
/// picks the light or dark shade of each for the background of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleColour {
    #[default]
    Red,
    Orange,
    Gold,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
}

impl RuleColour {
    pub const ALL: [RuleColour; 8] = [
        Self::Red,
        Self::Orange,
        Self::Gold,
        Self::Green,
        Self::Teal,
        Self::Blue,
        Self::Purple,
        Self::Pink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Red => tr!("Red"),
            Self::Orange => tr!("Orange"),
            Self::Gold => tr!("Gold"),
            Self::Green => tr!("Green"),
            Self::Teal => tr!("Teal"),
            Self::Blue => tr!("Blue"),
            Self::Purple => tr!("Purple"),
            Self::Pink => tr!("Pink"),
        }
    }

    /// (on a light list, on a dark list) as 0xRRGGBB, both readable on their side
    pub fn rgb(self) -> (u32, u32) {
        match self {
            Self::Red => (0xc4_2b_1c, 0xff_8a_80),
            Self::Orange => (0xb3_4a_00, 0xff_b2_66),
            Self::Gold => (0x8a_62_00, 0xf2_cc_60),
            Self::Green => (0x0e_70_0e, 0x7c_dc_7c),
            Self::Teal => (0x02_70_74, 0x5c_d6_d6),
            Self::Blue => (0x0f_5f_b0, 0x86_b8_ff),
            Self::Purple => (0x6b_3f_a8, 0xc3_a6_ff),
            Self::Pink => (0xa8_2a_8c, 0xff_99_e0),
        }
    }
}

/// One rule. All filled in conditions must fit, one value of a list is enough.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ColourRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// None: every account, also in All inboxes
    pub account: Option<String>,
    pub colour: RuleColour,
    /// sender addresses, the whole address
    pub from: Vec<String>,
    /// words in the sender name or address
    pub sender_contains: Vec<String>,
    pub subject_contains: Vec<String>,
    /// words in the To names or addresses
    pub recipient_contains: Vec<String>,
    pub unread_only: bool,
    pub important_only: bool,
}

impl ColourRule {
    /// a rule without a condition would colour every mail, that is never meant
    pub fn has_condition(&self) -> bool {
        !self.from.is_empty()
            || !self.sender_contains.is_empty()
            || !self.subject_contains.is_empty()
            || !self.recipient_contains.is_empty()
            || self.important_only
    }

    /// only the text conditions, the unread and important ones the app checks itself
    pub fn has_text_condition(&self) -> bool {
        !self.from.is_empty()
            || !self.sender_contains.is_empty()
            || !self.subject_contains.is_empty()
            || !self.recipient_contains.is_empty()
    }
}

fn clean_line(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !crate::hidden_char(*c))
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn clean_words(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in list {
        let w = clean_line(&w, MAX_COLOUR_RULE_WORD);
        if !w.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&w)) {
            out.push(w);
        }
        if out.len() >= MAX_COLOUR_RULE_WORDS {
            break;
        }
    }
    out
}

/// "a, b; c" or one per line into a list, for the form fields
pub fn colour_rule_words(text: &str) -> Vec<String> {
    clean_words(
        text.split([',', ';', '\n'])
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    )
}

/// Everything trimmed and within its limits, rules without a condition left out.
pub fn clean_colour_rules(list: Vec<ColourRule>) -> Vec<ColourRule> {
    let mut out: Vec<ColourRule> = Vec::new();
    for r in list.into_iter().take(MAX_COLOUR_RULES) {
        let r = ColourRule {
            id: r
                .id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .take(MAX_ID)
                .collect(),
            name: clean_line(&r.name, MAX_COLOUR_RULE_NAME),
            account: r
                .account
                .map(|a| clean_line(&a, MAX_ID))
                .filter(|a| !a.is_empty()),
            from: clean_words(r.from)
                .into_iter()
                .filter(|a| a.contains('@'))
                .map(|a| a.to_ascii_lowercase())
                .collect(),
            sender_contains: clean_words(r.sender_contains),
            subject_contains: clean_words(r.subject_contains),
            recipient_contains: clean_words(r.recipient_contains),
            ..r
        };
        if r.id.is_empty() || !r.has_condition() || out.iter().any(|o| o.id == r.id) {
            continue;
        }
        out.push(r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str) -> ColourRule {
        ColourRule {
            id: id.into(),
            name: "Boss".into(),
            enabled: true,
            subject_contains: vec!["urgent".into()],
            ..Default::default()
        }
    }

    #[test]
    fn rules_without_condition_or_id_are_left_out() {
        let empty = ColourRule {
            subject_contains: vec![],
            ..rule("b")
        };
        let got = clean_colour_rules(vec![rule("a"), empty, rule(""), rule("a")]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "a");
    }

    #[test]
    fn words_are_trimmed_and_from_must_be_an_address() {
        let r = ColourRule {
            from: vec![" Ana@X.example ".into(), "no address".into()],
            subject_contains: vec!["  a\u{202e}b ".into(), "".into(), "A\u{202e}B".into()],
            ..rule("a")
        };
        let got = clean_colour_rules(vec![r]);
        assert_eq!(got[0].from, ["ana@x.example"]);
        assert_eq!(got[0].subject_contains, ["ab"]);
    }

    #[test]
    fn form_text_splits_on_commas_and_lines() {
        assert_eq!(
            colour_rule_words("a, b;c\n\n d "),
            ["a", "b", "c", "d"]
        );
    }

    #[test]
    fn colour_is_saved_by_name() {
        let r = ColourRule {
            colour: RuleColour::Teal,
            ..rule("a")
        };
        let json = serde_json::to_string(&r).unwrap_or_default();
        assert!(json.contains("\"colour\":\"teal\""));
    }
}
