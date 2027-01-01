// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Rusty Teams account a Kopermail account joins its meetings with. Rusty Teams
//! keeps one running window per `--account`, a join without the right one does not
//! reach it.

use serde::{Deserialize, Serialize};

/// Rusty Teams takes no longer name.
pub const MAX_TEAMS_ACCOUNT: usize = 32;

/// Which Rusty Teams account a mail account uses for its meetings.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamsAccount {
    /// the id of the mail account ("primary" for the first one)
    pub account: String,
    /// the --account of Rusty Teams
    pub name: String,
}

/// The rule of Rusty Teams: 1 to 32 of a-z, 0-9, - and _. It goes on a command line,
/// so a bit stricter: it starts with a letter or digit, never with a dash that looks
/// like a flag.
pub fn valid_teams_account(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name.len() <= MAX_TEAMS_ACCOUNT
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// What was typed, checked: Ok(None) for empty (no account given), Ok(Some) for a
/// good name, Err with the line for the form.
pub fn parse_teams_account(typed: &str) -> Result<Option<String>, &'static str> {
    let name = typed.trim();
    if name.is_empty() {
        return Ok(None);
    }
    if valid_teams_account(name) {
        Ok(Some(name.to_owned()))
    } else {
        Err(lang::tr!("The Teams account is 1 to 32 of a-z, 0-9, - and _, starting with a letter or digit (like rxt)"))
    }
}

/// The Rusty Teams account of a mail account, only when it is a valid one (the
/// settings file can be edited by hand).
pub fn teams_account_of<'a>(list: &'a [TeamsAccount], account: &str) -> Option<&'a str> {
    list.iter()
        .find(|t| t.account == account)
        .map(|t| t.name.as_str())
        .filter(|n| valid_teams_account(n))
}

/// The list with the account set to `name`, or taken out for None.
pub fn with_teams_account(
    list: &[TeamsAccount],
    account: &str,
    name: Option<String>,
) -> Vec<TeamsAccount> {
    let mut out: Vec<TeamsAccount> =
        list.iter().filter(|t| t.account != account).cloned().collect();
    if let Some(name) = name {
        out.push(TeamsAccount {
            account: account.to_owned(),
            name,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_rule_of_rusty_teams() {
        for good in ["rxt", "work-2", "a_b", &"x".repeat(32)] {
            assert!(valid_teams_account(good), "{good}");
        }
        for bad in ["", "RXT", "a b", "a/b", "--join", "é", &"x".repeat(33)] {
            assert!(!valid_teams_account(bad), "{bad}");
        }
        // no dash in front, it would look like a flag of its own
        assert!(!valid_teams_account("-x"));
        assert!(!valid_teams_account("_x"));
        assert!(valid_teams_account("x-"));
    }

    #[test]
    fn typed_text_is_trimmed_and_empty_is_none() {
        assert_eq!(parse_teams_account("  "), Ok(None));
        assert_eq!(parse_teams_account(" rxt "), Ok(Some("rxt".into())));
        assert!(parse_teams_account("Rxt").is_err());
    }

    #[test]
    fn set_replace_and_clear() {
        let l = with_teams_account(&[], "primary", Some("rxt".into()));
        let l = with_teams_account(&l, "a1", Some("home".into()));
        let l = with_teams_account(&l, "primary", Some("work".into()));
        assert_eq!(teams_account_of(&l, "primary"), Some("work"));
        assert_eq!(teams_account_of(&l, "a1"), Some("home"));
        let l = with_teams_account(&l, "a1", None);
        assert_eq!(teams_account_of(&l, "a1"), None);
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn a_bad_name_from_the_file_is_not_used() {
        let l = vec![TeamsAccount {
            account: "primary".into(),
            name: "x; rm".into(),
        }];
        assert_eq!(teams_account_of(&l, "primary"), None);
    }
}
