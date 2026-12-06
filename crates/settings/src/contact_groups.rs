// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Contact groups: one name for a few people. Typed in To, Cc or Bcc the group puts
//! all its members there. Kept in Kopermail, so they work for every account. Edited as
//! text, one group per line: `Team: ana@example.com, Bob <bob@example.com>`.

use serde::{Deserialize, Serialize};

pub const MAX_CONTACT_GROUPS: usize = 200;
pub const MAX_GROUP_MEMBERS: usize = 500;
pub const MAX_CONTACT_GROUP_NAME: usize = 64;
const MAX_MEMBER: usize = 320;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactGroup {
    pub name: String,
    /// "address" or "Name <address>"
    pub members: Vec<String>,
}

/// A member is fine when it is one address, bare or as `Name <address>`, and no line
/// breaks or controls. Nothing may come after the `>`.
pub(crate) fn good_member(m: &str) -> bool {
    let addr = match (m.find('<'), m.rfind('>')) {
        (Some(a), Some(b)) if a < b && m[b + 1..].trim().is_empty() => &m[a + 1..b],
        (None, None) => m,
        _ => return false,
    };
    let addr = addr.trim();
    let Some((local, domain)) = addr.split_once('@') else {
        return false;
    };
    m.len() <= MAX_MEMBER
        && !m.chars().any(char::is_control)
        && !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !addr.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ',' | ';'))
}

/// The members of a line, split at `,` and `;` but not inside "quotes" or <brackets>,
/// so `"Doe, John" <j@x.com>` stays one person.
fn split_members(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut angle) = (false, false);
    for c in text.chars() {
        match c {
            '"' if !angle => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            ',' | ';' if !quoted && !angle => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.into_iter().map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()).collect()
}

impl ContactGroup {
    /// None when nothing usable is left: no name or no member.
    pub fn sanitized(self) -> Option<Self> {
        let name: String = self
            .name
            .trim()
            .chars()
            .filter(|c| !c.is_control() && *c != ':')
            .take(MAX_CONTACT_GROUP_NAME)
            .collect();
        let mut seen = std::collections::HashSet::new();
        let members: Vec<String> = self
            .members
            .into_iter()
            .map(|m| m.trim().to_owned())
            .filter(|m| good_member(m))
            .filter(|m| seen.insert(m.to_ascii_lowercase()))
            .take(MAX_GROUP_MEMBERS)
            .collect();
        let name = name.trim().to_owned();
        (!name.is_empty() && !members.is_empty()).then_some(Self { name, members })
    }
}

/// The groups of a list, cleaned: no empty ones, no name two times (the first wins).
pub fn clean_groups(groups: Vec<ContactGroup>) -> Vec<ContactGroup> {
    let mut seen = std::collections::HashSet::new();
    groups
        .into_iter()
        .filter_map(ContactGroup::sanitized)
        .filter(|g| seen.insert(g.name.to_lowercase()))
        .take(MAX_CONTACT_GROUPS)
        .collect()
}

/// The text of the edit box: one line per group, `Name: member, member`. Lines without
/// a `:` or without a good member are left out, the count of those is given back too.
pub fn parse_groups(text: &str) -> (Vec<ContactGroup>, usize) {
    let mut bad = 0;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((name, rest)) = line.split_once(':') else {
            bad += 1;
            continue;
        };
        let members = split_members(rest);
        match (ContactGroup { name: name.to_owned(), members }).sanitized() {
            Some(g) => out.push(g),
            None => bad += 1,
        }
    }
    let n = out.len();
    let out = clean_groups(out);
    (out.clone(), bad + n - out.len())
}

/// The groups as text for the edit box.
pub fn groups_text(groups: &[ContactGroup]) -> String {
    groups
        .iter()
        .map(|g| format!("{}: {}", g.name, g.members.join(", ")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_group() {
        let (g, bad) = parse_groups("Team: ana@x.com, Bob <bob@y.org>; ana@x.com\n\nno colon here\nEmpty: nobody");
        assert_eq!(bad, 2);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].name, "Team");
        assert_eq!(g[0].members, ["ana@x.com", "Bob <bob@y.org>"]);
        assert_eq!(groups_text(&g), "Team: ana@x.com, Bob <bob@y.org>");
    }

    #[test]
    fn the_same_name_two_times_keeps_the_first() {
        let (g, bad) = parse_groups("Team: a@x.com\nteam: b@x.com");
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].members, ["a@x.com"]);
        assert_eq!(bad, 1);
    }

    #[test]
    fn bad_members_go() {
        let g = ContactGroup {
            name: " Fam\u{7}ily ".into(),
            members: vec!["@x.com".into(), "a b@x.com".into(), "ok@x.com".into(), "x@".into()],
        }
        .sanitized()
        .unwrap();
        assert_eq!(g.name, "Family");
        assert_eq!(g.members, ["ok@x.com"]);
    }

    #[test]
    fn a_comma_in_quotes_stays_in_the_name() {
        let (g, bad) = parse_groups("Team: \"Doe, John\" <j@x.com>; ana@x.com");
        assert_eq!(bad, 0);
        assert_eq!(g[0].members, ["\"Doe, John\" <j@x.com>", "ana@x.com"]);
    }

    #[test]
    fn half_or_double_addresses_go() {
        for m in ["<a@x.com", "Bob <b@x.com> c@y.com", "a@@b.com", "a@", "Bob b@x.com>"] {
            assert!(!good_member(m), "{m}");
        }
        assert!(good_member("Bob <b@x.com>"));
    }
}
