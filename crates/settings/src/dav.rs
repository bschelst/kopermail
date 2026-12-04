// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Calendars and contacts from a CalDAV / CardDAV server (Nextcloud, Radicale, iCloud...),
//! alone or next to a mail account. The password is in the keyring, never here: under
//! its own name, or the one of the linked imap account when it uses the same login.

use serde::{Deserialize, Serialize};

pub const MAX_DAV_ACCOUNTS: usize = 20;
pub const MAX_DAV_COLLECTIONS: usize = 200;
/// minutes between two syncs, 0 is only by hand
pub const MAX_DAV_REFRESH: u32 = 24 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DavAccount {
    /// letters and digits, made by the app
    pub id: String,
    /// shown in the lists, mostly the server or the address
    pub name: String,
    /// what the user typed (may be empty: found from the address)
    pub server: String,
    pub email: String,
    pub username: String,
    /// the mail account this belongs to ("" alone)
    pub linked: String,
    /// the password of the linked account is used
    pub same_login: bool,
    pub collections: Vec<DavCollection>,
    /// minutes, 0 only by hand
    pub refresh_mins: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DavCollection {
    pub url: String,
    /// "cal" or "card"
    pub kind: String,
    pub name: String,
    /// "#rrggbb" from the server, or "" for one of the app
    pub color: String,
    /// synced and shown
    pub enabled: bool,
    pub can_write: bool,
    /// the server gave a sync-token: try sync-collection
    pub tokens: bool,
}

impl DavCollection {
    pub fn is_calendar(&self) -> bool {
        self.kind == "cal"
    }
}

fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

fn clean_url(s: &str) -> String {
    let ok = s.len() <= 2048 && !s.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok { s.to_owned() } else { String::new() }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// What a hand edited file could break: ids, sizes, kinds, colours.
pub fn clean_dav(list: Vec<DavAccount>) -> Vec<DavAccount> {
    let mut seen = std::collections::HashSet::new();
    list.into_iter()
        .filter(|a| valid_id(&a.id) && seen.insert(a.id.clone()))
        .take(MAX_DAV_ACCOUNTS)
        .map(|a| DavAccount {
            name: clean_text(&a.name, 200),
            server: clean_url(a.server.trim()),
            email: clean_text(&a.email, 254),
            username: clean_text(&a.username, 254),
            linked: if valid_id(&a.linked) || a.linked == "primary" { a.linked } else { String::new() },
            refresh_mins: a.refresh_mins.min(MAX_DAV_REFRESH),
            collections: a
                .collections
                .into_iter()
                .filter(|c| (c.kind == "cal" || c.kind == "card") && !clean_url(&c.url).is_empty())
                .take(MAX_DAV_COLLECTIONS)
                .map(|c| DavCollection {
                    name: clean_text(&c.name, 200),
                    color: if c.color.len() == 7
                        && c.color.starts_with('#')
                        && c.color[1..].chars().all(|x| x.is_ascii_hexdigit())
                    {
                        c.color
                    } else {
                        String::new()
                    },
                    ..c
                })
                .collect(),
            ..a
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_entries_are_cleaned() {
        let list = vec![
            DavAccount {
                id: "a1".into(),
                refresh_mins: 99_999,
                collections: vec![
                    DavCollection { url: "https://x/c/".into(), kind: "cal".into(), color: "red".into(), ..Default::default() },
                    DavCollection { url: "https://x/d/".into(), kind: "todo".into(), ..Default::default() },
                    DavCollection { url: "https://x/ e/".into(), kind: "card".into(), ..Default::default() },
                ],
                ..Default::default()
            },
            DavAccount { id: "a1".into(), ..Default::default() },
            DavAccount { id: "../x".into(), ..Default::default() },
        ];
        let out = clean_dav(list);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].refresh_mins, MAX_DAV_REFRESH);
        assert_eq!(out[0].collections.len(), 1);
        assert_eq!(out[0].collections[0].color, "");
    }
}
