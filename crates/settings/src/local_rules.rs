// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Rules that run in this app for imap, pop and gmail accounts, and the own Focused or
//! Other choice per sender. The server of such an account knows nothing of them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ExtraAccount;

pub const MAX_LOCAL_RULES: usize = 100;
pub const MAX_RULE_NAME: usize = 255;
/// values in one condition (addresses or words)
pub const MAX_RULE_WORDS: usize = 50;
pub const MAX_RULE_WORD: usize = 255;
pub const MAX_FOCUS_SENDERS: usize = 5000;
/// ignored conversations kept per account, the oldest go first
pub const MAX_IGNORED: usize = 500;
const MAX_ID: usize = 64;

/// Where I have to be in the recipients, like the "I'm in" of the server rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleMe {
    #[default]
    Any,
    To,
    Cc,
    ToOrCc,
    OnlyMe,
}

/// One rule. All filled in conditions must match, one value of a list is enough.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub from: Vec<String>,
    pub sender_contains: Vec<String>,
    pub subject_contains: Vec<String>,
    pub body_contains: Vec<String>,
    pub sent_to: Vec<String>,
    pub recipient_contains: Vec<String>,
    pub me: RuleMe,
    /// folder id of the account
    pub move_to: Option<String>,
    /// to Deleted Items / Trash
    pub delete: bool,
    pub mark_read: bool,
    pub flag: bool,
    pub categories: Vec<String>,
    /// Some(true) to Focused, Some(false) to Other
    pub focus: Option<bool>,
    pub stop: bool,
}

/// All of it, per account id.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalMail {
    /// the rules in the order they run
    pub rules: BTreeMap<String, Vec<LocalRule>>,
    /// lowercase sender address: true always Focused, false always Other
    pub focus_senders: BTreeMap<String, BTreeMap<String, bool>>,
    /// accounts with Focused and Other off: the inbox is one list
    pub focus_off: Vec<String>,
    /// unix seconds per account: the rules run on its own on mail received after this
    /// only, older mail goes through "Run rules now"
    pub rules_since: BTreeMap<String, i64>,
    /// conversation ids per account that are ignored: their mail goes to Deleted Items,
    /// also new mail. Oldest first. Works for every kind of account
    pub ignored: BTreeMap<String, Vec<String>>,
}

fn clean_text(s: &str, max: usize) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

fn clean_list(list: Vec<String>) -> Vec<String> {
    list.iter()
        .map(|w| clean_text(w, MAX_RULE_WORD))
        .filter(|w| !w.is_empty())
        .take(MAX_RULE_WORDS)
        .collect()
}

fn clean_id(id: &str) -> Option<String> {
    (!id.is_empty() && id.len() <= MAX_ID && id.chars().all(|c| c.is_ascii_graphic()))
        .then(|| id.to_owned())
}

/// a key of the maps: the account id, "primary" or one of ExtraAccount
fn good_account(id: &str) -> bool {
    id == "primary" || ExtraAccount::valid_id(id)
}

impl LocalRule {
    pub fn sanitized(self) -> Option<Self> {
        let id = clean_id(&self.id)?;
        Some(Self {
            id,
            name: clean_text(&self.name, MAX_RULE_NAME),
            from: clean_list(self.from),
            sender_contains: clean_list(self.sender_contains),
            subject_contains: clean_list(self.subject_contains),
            body_contains: clean_list(self.body_contains),
            sent_to: clean_list(self.sent_to),
            recipient_contains: clean_list(self.recipient_contains),
            categories: clean_list(self.categories),
            move_to: self
                .move_to
                .filter(|f| !f.is_empty() && f.len() <= 2048 && !f.chars().any(char::is_control)),
            ..self
        })
    }
}

impl LocalMail {
    pub fn rules_of(&self, account: &str) -> &[LocalRule] {
        self.rules.get(account).map_or(&[], Vec::as_slice)
    }

    /// The own choice for a sender of this account, None when there is none.
    pub fn sender_choice(&self, account: &str, address: &str) -> Option<bool> {
        let a = address.trim().to_ascii_lowercase();
        self.focus_senders.get(account)?.get(&a).copied()
    }

    pub fn focus_on(&self, account: &str) -> bool {
        !self.focus_off.iter().any(|a| a == account)
    }

    /// Everything of an account that is removed.
    pub fn forget(&mut self, account: &str) {
        self.rules.remove(account);
        self.focus_senders.remove(account);
        self.focus_off.retain(|a| a != account);
        self.rules_since.remove(account);
        self.ignored.remove(account);
    }

    pub fn ignored_of(&self, account: &str) -> &[String] {
        self.ignored.get(account).map_or(&[], Vec::as_slice)
    }

    pub fn sanitized(self) -> Self {
        let rules = self
            .rules
            .into_iter()
            .filter(|(k, _)| good_account(k))
            .map(|(k, list)| {
                let mut seen = std::collections::HashSet::new();
                let list = list
                    .into_iter()
                    .filter_map(LocalRule::sanitized)
                    .filter(|r| seen.insert(r.id.clone()))
                    .take(MAX_LOCAL_RULES)
                    .collect();
                (k, list)
            })
            .collect();
        let focus_senders = self
            .focus_senders
            .into_iter()
            .filter(|(k, _)| good_account(k))
            .map(|(k, m)| {
                let m = m
                    .into_iter()
                    .map(|(a, on)| (a.trim().to_ascii_lowercase(), on))
                    .filter(|(a, _)| {
                        a.contains('@') && a.len() <= 254 && !a.chars().any(char::is_control)
                    })
                    .take(MAX_FOCUS_SENDERS)
                    .collect();
                (k, m)
            })
            .collect();
        let mut focus_off: Vec<String> = self
            .focus_off
            .into_iter()
            .filter(|a| good_account(a))
            .collect();
        focus_off.sort();
        focus_off.dedup();
        let rules_since = self
            .rules_since
            .into_iter()
            .filter(|(k, t)| good_account(k) && *t > 0)
            .collect();
        let ignored = self
            .ignored
            .into_iter()
            .filter(|(k, _)| good_account(k))
            .map(|(k, list)| {
                let mut seen = std::collections::HashSet::new();
                let mut list: Vec<String> = list
                    .into_iter()
                    .map(|c| c.trim().to_owned())
                    .filter(|c| !c.is_empty() && c.len() <= 1024 && !c.chars().any(char::is_control))
                    .filter(|c| seen.insert(c.clone()))
                    .collect();
                // the newest stay
                let extra = list.len().saturating_sub(MAX_IGNORED);
                list.drain(..extra);
                (k, list)
            })
            .filter(|(_, list)| !list.is_empty())
            .collect();
        Self {
            rules,
            focus_senders,
            focus_off,
            rules_since,
            ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_parts_are_dropped() {
        let raw = r#"{
          "rules": {
            "a1": [
              {"id": "r1", "name": " News\u0007 ", "enabled": true, "from": [" a@b.c ", ""],
               "focus": false, "stop": true},
              {"id": "r1", "name": "double"},
              {"id": "", "name": "no id"}
            ],
            "../x": [{"id": "r9"}]
          },
          "focus_senders": {"a1": {"Deals@Shop.COM": false, "nope": true}},
          "focus_off": ["a1", "a1", "bad id!"],
          "rules_since": {"a1": 1700000000, "a2": -5, "../x": 1}
        }"#;
        let m: LocalMail = serde_json::from_str::<LocalMail>(raw).unwrap().sanitized();
        let r = m.rules_of("a1");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "News");
        assert_eq!(r[0].from, ["a@b.c"]);
        assert_eq!(r[0].focus, Some(false));
        assert!(m.rules_of("../x").is_empty());
        assert_eq!(m.sender_choice("a1", " deals@shop.com"), Some(false));
        assert_eq!(m.sender_choice("a1", "nope"), None);
        assert_eq!(m.focus_off, ["a1"]);
        assert!(!m.focus_on("a1") && m.focus_on("p1"));
        assert_eq!(m.rules_since.len(), 1);
        assert_eq!(m.rules_since.get("a1"), Some(&1_700_000_000));
    }

    #[test]
    fn forget_an_account() {
        let mut m = LocalMail::default();
        m.rules.insert(
            "a1".into(),
            vec![LocalRule {
                id: "r".into(),
                ..LocalRule::default()
            }],
        );
        m.focus_off.push("a1".into());
        m.rules_since.insert("a1".into(), 5);
        m.forget("a1");
        assert_eq!(m, LocalMail::default());
    }
}
