// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Saved search folders: a template with its one value, per account. A folder that
//! also lives on the exchange server keeps the server id, the rest runs on the cache.

use serde::{Deserialize, Serialize};

/// more than this many per account is no use in the pane
pub const MAX_SEARCH_FOLDERS: usize = 50;
pub const MAX_SEARCH_NAME: usize = 120;
/// addresses or words of one folder
pub const MAX_SEARCH_TERMS: usize = 10;
pub const MAX_SEARCH_WORD: usize = 64;
/// Large mail: from 1 KB up to 1 GB
pub const MAX_SEARCH_KB: u32 = 1024 * 1024;
/// Old mail: up to 30 years back
pub const MAX_SEARCH_DAYS: u32 = 30 * 366;

/// The templates of the New search folder dialog, like outlook has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchKind {
    Unread,
    Flagged,
    UnreadOrFlagged,
    Important,
    FromPeople,
    ToMe,
    Categorized,
    Large,
    Old,
    Attachments,
    Words,
}

impl SearchKind {
    pub const ALL: [SearchKind; 11] = [
        SearchKind::Unread,
        SearchKind::Flagged,
        SearchKind::UnreadOrFlagged,
        SearchKind::Important,
        SearchKind::FromPeople,
        SearchKind::ToMe,
        SearchKind::Categorized,
        SearchKind::Large,
        SearchKind::Old,
        SearchKind::Attachments,
        SearchKind::Words,
    ];

    /// the name in the settings file
    pub fn key(self) -> &'static str {
        match self {
            SearchKind::Unread => "unread",
            SearchKind::Flagged => "flagged",
            SearchKind::UnreadOrFlagged => "unread_or_flagged",
            SearchKind::Important => "important",
            SearchKind::FromPeople => "from_people",
            SearchKind::ToMe => "to_me",
            SearchKind::Categorized => "categorized",
            SearchKind::Large => "large",
            SearchKind::Old => "old",
            SearchKind::Attachments => "attachments",
            SearchKind::Words => "words",
        }
    }

    pub fn from_key(key: &str) -> Option<SearchKind> {
        SearchKind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// what the template needs typed in, None: nothing
    pub fn needs(self) -> Option<SearchInput> {
        match self {
            SearchKind::FromPeople => Some(SearchInput::Addresses),
            SearchKind::Words => Some(SearchInput::Words),
            SearchKind::Large => Some(SearchInput::Kilobytes),
            SearchKind::Old => Some(SearchInput::Days),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchInput {
    Addresses,
    Words,
    Kilobytes,
    Days,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchFolder {
    /// made by the app, letters and digits
    pub id: String,
    /// the account it searches
    pub account: String,
    pub name: String,
    /// a SearchKind key, an unknown one is dropped on load
    pub kind: String,
    /// addresses or words, one per entry
    pub terms: Vec<String>,
    /// KB for Large mail, days for Old mail, 0 for the rest
    pub number: u32,
    /// the folder on the server, None: it only runs on the cache
    pub server_id: Option<String>,
}

impl SearchFolder {
    pub fn search_kind(&self) -> Option<SearchKind> {
        SearchKind::from_key(&self.kind)
    }
}

/// A plain mail address: something@domain.tld, nothing that can break a query.
pub fn valid_search_address(a: &str) -> bool {
    a.len() <= 254
        && a.split_once('@')
            .is_some_and(|(u, d)| !u.is_empty() && d.contains('.') && !d.contains('@'))
        && a.chars()
            .all(|c| c.is_ascii_graphic() && !"<>\"'`(),;:\\[]".contains(c))
        && !a.starts_with('.')
        && !a.ends_with('.')
}

/// A word to search: not empty, short, no control characters.
pub fn valid_search_word(w: &str) -> bool {
    !w.is_empty() && w.chars().count() <= MAX_SEARCH_WORD && !w.chars().any(char::is_control)
}

/// A server folder id: the base64 characters exchange uses, nothing more.
pub fn valid_server_folder_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_=+/".contains(c))
}

fn valid_local_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// One definition as it may be kept, None when it is broken beyond repair.
pub fn clean_search_folder(f: SearchFolder) -> Option<SearchFolder> {
    let kind = f.search_kind()?;
    if !valid_local_id(&f.id) || !valid_local_id(&f.account) {
        return None;
    }
    let name: String = f
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SEARCH_NAME)
        .collect();
    let name = name.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let terms: Vec<String> = match kind.needs() {
        Some(SearchInput::Addresses) => f
            .terms
            .iter()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| valid_search_address(t))
            .take(MAX_SEARCH_TERMS)
            .collect(),
        Some(SearchInput::Words) => f
            .terms
            .iter()
            .map(|t| t.trim().to_owned())
            .filter(|t| valid_search_word(t))
            .take(MAX_SEARCH_TERMS)
            .collect(),
        _ => Vec::new(),
    };
    // the template has nothing left to search with
    if matches!(
        kind.needs(),
        Some(SearchInput::Addresses | SearchInput::Words)
    ) && terms.is_empty()
    {
        return None;
    }
    let number = match kind.needs() {
        Some(SearchInput::Kilobytes) => f.number.clamp(1, MAX_SEARCH_KB),
        Some(SearchInput::Days) => f.number.clamp(1, MAX_SEARCH_DAYS),
        _ => 0,
    };
    Some(SearchFolder {
        name,
        kind: kind.key().to_owned(),
        terms,
        number,
        server_id: f.server_id.filter(|s| valid_server_folder_id(s)),
        ..f
    })
}

/// The whole list: broken ones out, no double ids, at most MAX_SEARCH_FOLDERS per account.
pub fn clean_search_folders(list: Vec<SearchFolder>) -> Vec<SearchFolder> {
    let mut seen = std::collections::HashSet::new();
    let mut per_account: std::collections::HashMap<String, usize> = Default::default();
    list.into_iter()
        .filter_map(clean_search_folder)
        .filter(|f| seen.insert(f.id.clone()))
        .filter(|f| {
            let n = per_account.entry(f.account.clone()).or_default();
            *n += 1;
            *n <= MAX_SEARCH_FOLDERS
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(kind: &str) -> SearchFolder {
        SearchFolder {
            id: "sf1".into(),
            account: "primary".into(),
            name: "Unread mail".into(),
            kind: kind.into(),
            ..Default::default()
        }
    }

    #[test]
    fn unknown_kinds_and_bad_ids_are_dropped() {
        assert!(clean_search_folder(def("unread")).is_some());
        assert!(clean_search_folder(def("custom")).is_none());
        assert!(
            clean_search_folder(SearchFolder {
                id: "a/b".into(),
                ..def("unread")
            })
            .is_none()
        );
        assert!(
            clean_search_folder(SearchFolder {
                account: "".into(),
                ..def("unread")
            })
            .is_none()
        );
        assert!(
            clean_search_folder(SearchFolder {
                name: " \n ".into(),
                ..def("unread")
            })
            .is_none()
        );
    }

    #[test]
    fn values_are_cleaned_per_template() {
        let f = clean_search_folder(SearchFolder {
            terms: vec![
                " Ann@Example.com ".into(),
                "not an address".into(),
                "x'@y.z".into(),
            ],
            number: 7,
            ..def("from_people")
        })
        .unwrap();
        assert_eq!(f.terms, vec!["ann@example.com"]);
        assert_eq!(f.number, 0);
        // nobody left to search for
        assert!(
            clean_search_folder(SearchFolder {
                terms: vec!["nope".into()],
                ..def("from_people")
            })
            .is_none()
        );
        let big = clean_search_folder(SearchFolder {
            number: u32::MAX,
            ..def("large")
        })
        .unwrap();
        assert_eq!(big.number, MAX_SEARCH_KB);
        let old = clean_search_folder(SearchFolder {
            number: 0,
            ..def("old")
        })
        .unwrap();
        assert_eq!(old.number, 1);
        let long = "w".repeat(MAX_SEARCH_WORD + 1);
        let words = clean_search_folder(SearchFolder {
            terms: vec!["budget".into(), long, "".into()],
            ..def("words")
        })
        .unwrap();
        assert_eq!(words.terms, vec!["budget"]);
        let unread = clean_search_folder(SearchFolder {
            terms: vec!["x".into()],
            ..def("unread")
        })
        .unwrap();
        assert!(unread.terms.is_empty());
    }

    #[test]
    fn server_ids_are_checked_and_doubles_capped() {
        let f = clean_search_folder(SearchFolder {
            server_id: Some("AAMk/a=?x".into()),
            ..def("unread")
        })
        .unwrap();
        assert_eq!(f.server_id, None);
        let ok = clean_search_folder(SearchFolder {
            server_id: Some("AAMk-a_b+/=".into()),
            ..def("unread")
        })
        .unwrap();
        assert!(ok.server_id.is_some());
        let mut list = vec![def("unread"), def("flagged")];
        for i in 0..(MAX_SEARCH_FOLDERS + 5) {
            list.push(SearchFolder {
                id: format!("n{i}"),
                ..def("unread")
            });
        }
        let out = clean_search_folders(list);
        // the double id once, the rest capped
        assert_eq!(out.len(), MAX_SEARCH_FOLDERS);
        assert_eq!(out[0].kind, "unread");
    }
}
