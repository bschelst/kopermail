// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{HashMap, HashSet};

/// What agents may see, per account: the folders the user allowed one by one. Empty =
/// nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    /// account id -> its allowed folder ids
    pub allowed: HashMap<String, HashSet<String>>,
    pub allow_draft_proposals: bool,
}

impl Policy {
    pub fn new(
        allowed: impl IntoIterator<Item = (String, Vec<String>)>,
        allow_draft_proposals: bool,
    ) -> Self {
        Self {
            allowed: allowed
                .into_iter()
                .map(|(a, f)| (a, f.into_iter().collect()))
                .filter(|(_, f): &(String, HashSet<String>)| !f.is_empty())
                .collect(),
            allow_draft_proposals,
        }
    }

    /// May this folder of this account be read.
    pub fn can_read(&self, account: &str, folder_id: &str) -> bool {
        self.allowed
            .get(account)
            .is_some_and(|f| f.contains(folder_id))
    }

    /// Accounts with at least one folder allowed.
    pub fn has_account(&self, account: &str) -> bool {
        self.allowed.contains_key(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_allows_nothing() {
        let p = Policy::default();
        assert!(!p.can_read("a", "inbox"));
        assert!(!p.allow_draft_proposals);
        let p = Policy::new(
            [
                ("a".to_string(), vec!["inbox".to_string()]),
                ("b".into(), vec![]),
            ],
            true,
        );
        assert!(p.can_read("a", "inbox"));
        assert!(!p.can_read("b", "inbox"), "only its own account");
        assert!(!p.has_account("b"), "no folders, no account");
    }
}
