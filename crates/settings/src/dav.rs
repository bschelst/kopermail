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
    /// "On this computer": no server, the calendar and address book live only in the
    /// local encrypted copy. For people with only imap or pop accounts.
    pub local: bool,
}

/// The url scheme of a local collection, it never goes on the network.
pub const LOCAL_SCHEME: &str = "local:";

impl DavAccount {
    /// A new local account with one calendar and one address book.
    pub fn new_local(id: &str) -> Self {
        let coll = |kind: &str, name: &str| DavCollection {
            url: format!("{LOCAL_SCHEME}{id}/{kind}/"),
            kind: kind.to_owned(),
            name: name.to_owned(),
            color: String::new(),
            enabled: true,
            can_write: true,
            tokens: false,
        };
        DavAccount {
            id: id.to_owned(),
            name: "On this computer".to_owned(),
            local: true,
            collections: vec![coll("cal", "Calendar"), coll("card", "Contacts")],
            ..Default::default()
        }
    }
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
                // a local account keeps only local collections and the other way round,
                // a hand edit can not make the app send a local copy to a server
                .filter(|c| c.url.starts_with(LOCAL_SCHEME) == a.local)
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

    #[test]
    fn a_local_account_keeps_only_local_collections() {
        let mut local = DavAccount::new_local("loc1");
        assert!(local.collections.iter().all(|c| c.url.starts_with(LOCAL_SCHEME) && c.can_write));
        // a server url in a local account and a local url in a server account both go
        local.collections.push(DavCollection { url: "https://x/c/".into(), kind: "cal".into(), ..Default::default() });
        let server = DavAccount {
            id: "srv1".into(),
            collections: vec![DavCollection { url: "local:srv1/cal/".into(), kind: "cal".into(), ..Default::default() }],
            ..Default::default()
        };
        let out = clean_dav(vec![local, server]);
        assert_eq!(out[0].collections.len(), 2);
        assert!(out[0].local);
        assert!(out[1].collections.is_empty());
    }

    #[test]
    fn an_old_settings_file_has_no_local_accounts() {
        let a: DavAccount = serde_json::from_str(r#"{"id":"a1","server":"https://x"}"#).unwrap();
        assert!(!a.local);
    }
}
