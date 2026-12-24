// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! PGP settings: my own key per account and the public keys of others.
//!
//! A key belongs to an address (its user id), so every account has its own. The
//! secret parts are in the system keyring, the public keys are .asc files in the data
//! folder (pgp/<fingerprint>.asc). Keys of others are shared by all accounts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ExtraAccount;

/// the id of the first account, the same as the app uses
pub const PGP_PRIMARY: &str = "primary";
/// more own keys than this is a broken file
const MAX_OWN_KEYS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pgp {
    /// old files: one key for the whole app. The app moves it to `keys` once
    /// (see `migrated`), after that it is None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub my_key: Option<String>,
    /// old files: sign all new mail. Moved to `sign_accounts` with the key
    #[serde(skip_serializing_if = "is_false")]
    pub sign_by_default: bool,
    /// my own key per account: account id -> fingerprint
    pub keys: BTreeMap<String, String>,
    /// the fingerprint whose secret is still under the old keyring name (from before
    /// the keys per account). Never deleted by the move, only by "Remove"
    pub legacy_secret: Option<String>,
    /// the accounts whose new mail is signed
    pub sign_accounts: Vec<String>,
    /// public keys of others: address and fingerprint
    pub contacts: Vec<PgpContact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgpContact {
    pub address: String,
    pub fingerprint: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A fingerprint as kept: 40 (v4) or 64 (v6) hex digits.
pub fn valid_fingerprint(f: &str) -> bool {
    matches!(f.len(), 40 | 64) && f.chars().all(|c| c.is_ascii_hexdigit())
}

impl Pgp {
    /// The own key of exactly this account, no fallback.
    pub fn key_of(&self, account: &str) -> Option<&str> {
        self.keys
            .get(account)
            .map(String::as_str)
            .filter(|f| valid_fingerprint(f))
    }

    /// The key an account signs with, and the account it belongs to: its own, else
    /// (a shared mailbox) the one of the owner. Never the key of some other account.
    pub fn key_for<'a>(
        &'a self,
        account: &'a str,
        shared_owner: Option<&'a str>,
    ) -> Option<(&'a str, &'a str)> {
        if let Some(f) = self.key_of(account) {
            return Some((account, f));
        }
        let owner = shared_owner.filter(|o| *o != account)?;
        self.key_of(owner).map(|f| (owner, f))
    }

    /// New mail of this account is signed (when there is a key).
    pub fn signs(&self, account: &str) -> bool {
        self.sign_accounts.iter().any(|a| a == account)
    }

    pub fn set_signs(&mut self, account: &str, on: bool) {
        self.sign_accounts.retain(|a| a != account);
        if on && ExtraAccount::valid_id(account) {
            self.sign_accounts.push(account.to_owned());
        }
    }

    /// Keep a key for an account. False: a bad id or fingerprint, nothing changed.
    pub fn set_key(&mut self, account: &str, fingerprint: &str) -> bool {
        if !ExtraAccount::valid_id(account) || !valid_fingerprint(fingerprint) {
            return false;
        }
        self.keys.insert(account.to_owned(), fingerprint.to_owned());
        true
    }

    /// The key of an account goes. True: the secret under the old keyring name is
    /// no longer used by any account, so it can go too.
    pub fn remove_key(&mut self, account: &str) -> bool {
        self.keys.remove(account);
        match &self.legacy_secret {
            Some(l) if !self.keys.values().any(|f| f == l) => {
                self.legacy_secret = None;
                true
            }
            _ => false,
        }
    }

    /// The old single key moved to one account: the one whose address is in the key
    /// (`key_addresses`, from its user ids), else the first account. `accounts` is
    /// every account id with its address, the first account first.
    /// The secret stays where it is, `legacy_secret` says so.
    pub fn migrated(self, key_addresses: &[String], accounts: &[(String, String)]) -> Pgp {
        let Some(old) = self.my_key.clone() else {
            return self;
        };
        let rest = Pgp {
            my_key: None,
            sign_by_default: false,
            ..self.clone()
        };
        if !valid_fingerprint(&old) {
            return rest;
        }
        let wanted: Vec<String> = key_addresses
            .iter()
            .map(|a| a.trim().to_ascii_lowercase())
            .filter(|a| !a.is_empty())
            .collect();
        let target = accounts
            .iter()
            .filter(|(id, _)| ExtraAccount::valid_id(id))
            .find(|(_, addr)| {
                let a = addr.trim().to_ascii_lowercase();
                !a.is_empty() && wanted.contains(&a)
            })
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| PGP_PRIMARY.to_owned());
        let mut out = rest;
        // an account that already has an own key keeps it, the old one stays in
        // the keyring anyway
        if out.key_of(&target).is_none() {
            out.keys.insert(target.clone(), old.clone());
            out.legacy_secret = Some(old);
            if self.sign_by_default {
                out.set_signs(&target, true);
            }
        }
        out
    }

    /// Clamp what a hand edited file could break.
    pub fn sanitized(self) -> Pgp {
        let mut sign_accounts: Vec<String> = Vec::new();
        for a in self.sign_accounts {
            // full: looking on makes a long list very slow
            if sign_accounts.len() >= MAX_OWN_KEYS {
                break;
            }
            if ExtraAccount::valid_id(&a) && !sign_accounts.contains(&a) {
                sign_accounts.push(a);
            }
        }
        Pgp {
            my_key: self.my_key.filter(|f| valid_fingerprint(f)),
            sign_by_default: self.sign_by_default,
            keys: self
                .keys
                .into_iter()
                .filter(|(id, f)| ExtraAccount::valid_id(id) && valid_fingerprint(f))
                .take(MAX_OWN_KEYS)
                .collect(),
            legacy_secret: self.legacy_secret.filter(|f| valid_fingerprint(f)),
            sign_accounts,
            contacts: self
                .contacts
                .into_iter()
                .filter(|c| {
                    valid_fingerprint(&c.fingerprint)
                        && c.address.contains('@')
                        && c.address.len() <= 254
                })
                .take(2000)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "0123456789ABCDEF0123456789ABCDEF01234567";
    const FP2: &str = "89ABCDEF0123456789ABCDEF0123456789ABCDEF";

    fn accounts() -> Vec<(String, String)> {
        vec![
            ("primary".into(), "me@work.example".into()),
            ("acc2".into(), "Me@Home.example".into()),
            ("acc3".into(), String::new()),
        ]
    }

    fn old(sign: bool) -> Pgp {
        Pgp {
            my_key: Some(FP.into()),
            sign_by_default: sign,
            ..Pgp::default()
        }
    }

    #[test]
    fn old_key_goes_to_the_account_of_its_address() {
        let p = old(true).migrated(&["me@home.example".into()], &accounts());
        assert_eq!(p.my_key, None);
        assert!(!p.sign_by_default);
        assert_eq!(p.key_of("acc2"), Some(FP));
        assert_eq!(p.key_of("primary"), None);
        assert_eq!(p.legacy_secret.as_deref(), Some(FP));
        assert!(p.signs("acc2"));
        assert!(!p.signs("primary"));
    }

    #[test]
    fn old_key_without_a_match_goes_to_the_first_account() {
        let p = old(false).migrated(&["someone@else.example".into()], &accounts());
        assert_eq!(p.key_of("primary"), Some(FP));
        assert_eq!(p.legacy_secret.as_deref(), Some(FP));
        assert!(p.sign_accounts.is_empty());
        // no addresses at all (the public file was gone): also the first account
        let p = old(true).migrated(&[], &[]);
        assert_eq!(p.key_of("primary"), Some(FP));
        assert!(p.signs("primary"));
    }

    #[test]
    fn migration_runs_once_and_keeps_an_existing_key() {
        let once = old(false).migrated(&["me@work.example".into()], &accounts());
        let twice = once.clone().migrated(&["me@home.example".into()], &accounts());
        assert_eq!(once, twice);

        let mut p = old(false);
        p.keys.insert("primary".into(), FP2.into());
        let p = p.migrated(&["me@work.example".into()], &accounts());
        assert_eq!(p.key_of("primary"), Some(FP2));
        assert_eq!(p.my_key, None);
        assert_eq!(p.legacy_secret, None);
    }

    #[test]
    fn a_broken_old_key_is_dropped_not_moved() {
        let p = Pgp {
            my_key: Some("nothex".into()),
            ..Pgp::default()
        }
        .migrated(&[], &accounts());
        assert!(p.keys.is_empty());
        assert_eq!(p.my_key, None);
    }

    #[test]
    fn shared_mailbox_uses_the_owner_key_unless_it_has_one() {
        let mut p = Pgp::default();
        assert!(p.set_key("primary", FP));
        assert_eq!(p.key_for("shared1", Some("primary")), Some(("primary", FP)));
        assert!(p.set_key("shared1", FP2));
        assert_eq!(p.key_for("shared1", Some("primary")), Some(("shared1", FP2)));
    }

    #[test]
    fn an_account_without_key_never_gets_an_other_one() {
        let mut p = Pgp::default();
        assert!(p.set_key("primary", FP));
        assert_eq!(p.key_for("acc2", None), None);
        assert_eq!(p.key_for("acc2", Some("acc2")), None);
        assert_eq!(p.key_for("primary", None), Some(("primary", FP)));
    }

    #[test]
    fn bad_ids_and_fingerprints_are_refused() {
        let mut p = Pgp::default();
        assert!(!p.set_key("../x", FP));
        assert!(!p.set_key("acc2", "abc"));
        assert!(!p.set_key("", FP));
        assert!(p.keys.is_empty());
        p.set_signs("a b", true);
        assert!(p.sign_accounts.is_empty());
    }

    #[test]
    fn legacy_secret_goes_only_when_no_account_uses_it() {
        let mut p = old(false).migrated(&[], &accounts());
        assert!(p.set_key("acc2", FP));
        assert!(!p.remove_key("primary"));
        assert_eq!(p.legacy_secret.as_deref(), Some(FP));
        assert!(p.remove_key("acc2"));
        assert_eq!(p.legacy_secret, None);
    }

    #[test]
    fn sanitized_drops_bad_entries() {
        let mut p = Pgp::default();
        p.keys.insert("ok1".into(), FP.into());
        p.keys.insert("bad/id".into(), FP.into());
        p.keys.insert("ok2".into(), "short".into());
        p.sign_accounts = vec!["ok1".into(), "ok1".into(), "a b".into()];
        p.legacy_secret = Some("zz".into());
        let p = p.sanitized();
        assert_eq!(p.keys.len(), 1);
        assert_eq!(p.sign_accounts, vec!["ok1".to_string()]);
        assert_eq!(p.legacy_secret, None);
    }

    #[test]
    fn old_json_still_loads() {
        let p: Pgp = serde_json::from_str(&format!(
            r#"{{"my_key":"{FP}","sign_by_default":true,"contacts":[]}}"#
        ))
        .expect("old json");
        assert_eq!(p.my_key.as_deref(), Some(FP));
        assert!(p.sign_by_default);
        assert!(p.keys.is_empty());
    }
}
