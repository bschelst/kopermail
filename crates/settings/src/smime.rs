// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! S/MIME settings: my own certificate per account and the certificates of others.
//!
//! Like PGP: the private key (with its cert) is in the system keyring under a name per
//! account, here only the fingerprint. Certificates of others are .pem files in the
//! data folder (smime/<fingerprint>.pem), this list says which address uses which.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ExtraAccount;

const MAX_OWN: usize = 64;
/// more than this and the oldest learned ones go
pub const MAX_SMIME_CONTACTS: usize = 5000;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Smime {
    /// my own certificate per account: account id -> sha-256 fingerprint
    pub keys: BTreeMap<String, String>,
    /// the accounts whose new mail is signed
    pub sign_accounts: Vec<String>,
    /// the accounts whose new mail is encrypted (when every recipient has a cert)
    pub encrypt_accounts: Vec<String>,
    /// certificates of others: per address the one to encrypt to
    pub contacts: Vec<SmimeContact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmimeContact {
    pub address: String,
    pub fingerprint: String,
    /// unix seconds, the end of the validity
    pub not_after: i64,
    /// taken from a signed mail (false: imported by hand)
    #[serde(default)]
    pub learned: bool,
}

/// A certificate fingerprint as kept: sha-256, 64 hex digits.
pub fn valid_cert_fingerprint(f: &str) -> bool {
    f.len() == 64 && f.chars().all(|c| c.is_ascii_hexdigit())
}

fn clean_address(a: &str) -> Option<String> {
    let a = a.trim().to_ascii_lowercase();
    (a.contains('@') && a.len() <= 254 && !a.chars().any(|c| c.is_whitespace() || c.is_control()))
        .then_some(a)
}

impl Smime {
    pub fn key_of(&self, account: &str) -> Option<&str> {
        self.keys
            .get(account)
            .map(String::as_str)
            .filter(|f| valid_cert_fingerprint(f))
    }

    pub fn set_key(&mut self, account: &str, fingerprint: &str) -> bool {
        if !ExtraAccount::valid_id(account) || !valid_cert_fingerprint(fingerprint) {
            return false;
        }
        self.keys.insert(account.to_owned(), fingerprint.to_owned());
        true
    }

    pub fn remove_key(&mut self, account: &str) {
        self.keys.remove(account);
        self.sign_accounts.retain(|a| a != account);
        self.encrypt_accounts.retain(|a| a != account);
    }

    pub fn signs(&self, account: &str) -> bool {
        self.sign_accounts.iter().any(|a| a == account)
    }

    pub fn encrypts(&self, account: &str) -> bool {
        self.encrypt_accounts.iter().any(|a| a == account)
    }

    pub fn set_signs(&mut self, account: &str, on: bool) {
        self.sign_accounts.retain(|a| a != account);
        if on && ExtraAccount::valid_id(account) {
            self.sign_accounts.push(account.to_owned());
        }
    }

    pub fn set_encrypts(&mut self, account: &str, on: bool) {
        self.encrypt_accounts.retain(|a| a != account);
        if on && ExtraAccount::valid_id(account) {
            self.encrypt_accounts.push(account.to_owned());
        }
    }

    /// The cert kept for an address.
    pub fn contact(&self, address: &str) -> Option<&SmimeContact> {
        let a = clean_address(address)?;
        self.contacts.iter().find(|c| c.address == a)
    }

    /// Keep a cert for an address. A hand import always wins; a learned one only when
    /// it is valid now and runs longer than the one we had (or that one ran out). Over a
    /// hand import only when that one ran out: the user picked it himself.
    /// True: the list changed.
    pub fn remember(&mut self, address: &str, fingerprint: &str, not_after: i64, learned: bool, now: i64) -> bool {
        let Some(a) = clean_address(address) else {
            return false;
        };
        if !valid_cert_fingerprint(fingerprint) {
            return false;
        }
        let fresh = SmimeContact {
            address: a.clone(),
            fingerprint: fingerprint.to_owned(),
            not_after,
            learned,
        };
        match self.contacts.iter().position(|c| c.address == a) {
            None => {
                if learned && not_after < now {
                    return false;
                }
                self.contacts.push(fresh);
                if self.contacts.len() > MAX_SMIME_CONTACTS {
                    // the learned one that runs out first goes
                    if let Some(i) = self
                        .contacts
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.learned)
                        .min_by_key(|(_, c)| c.not_after)
                        .map(|(i, _)| i)
                    {
                        self.contacts.remove(i);
                    }
                }
                true
            }
            Some(i) => {
                let old = &self.contacts[i];
                if old.fingerprint == fresh.fingerprint {
                    return false;
                }
                // a hand import that still runs is never replaced by a learned one
                let wins = !learned
                    || (not_after >= now
                        && (old.not_after < now || (old.learned && not_after > old.not_after)));
                if wins {
                    self.contacts[i] = fresh;
                }
                wins
            }
        }
    }

    pub fn forget(&mut self, address: &str) {
        let a = address.trim().to_ascii_lowercase();
        self.contacts.retain(|c| c.address != a);
    }

    /// Clamp what a hand edited file could break.
    pub fn sanitized(self) -> Smime {
        let ids = |v: Vec<String>| {
            let mut out: Vec<String> = Vec::new();
            for a in v {
                // full: looking on makes a long list very slow
                if out.len() >= MAX_OWN {
                    break;
                }
                if ExtraAccount::valid_id(&a) && !out.contains(&a) {
                    out.push(a);
                }
            }
            out
        };
        let mut contacts: Vec<SmimeContact> = Vec::new();
        for c in self.contacts {
            if contacts.len() >= MAX_SMIME_CONTACTS {
                break;
            }
            if let Some(a) = clean_address(&c.address)
                && valid_cert_fingerprint(&c.fingerprint)
                && !contacts.iter().any(|x| x.address == a)
            {
                contacts.push(SmimeContact { address: a, ..c });
            }
        }
        Smime {
            keys: self
                .keys
                .into_iter()
                .filter(|(id, f)| ExtraAccount::valid_id(id) && valid_cert_fingerprint(f))
                .take(MAX_OWN)
                .collect(),
            sign_accounts: ids(self.sign_accounts),
            encrypt_accounts: ids(self.encrypt_accounts),
            contacts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
    const B: &str = "89ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF01234567";
    const C: &str = "FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210";
    const NOW: i64 = 1_000;

    #[test]
    fn newest_valid_learned_cert_wins() {
        let mut s = Smime::default();
        assert!(s.remember("Bob@X.org", A, 2_000, true, NOW));
        assert_eq!(s.contact("bob@x.org").unwrap().fingerprint, A);
        // runs shorter: stays
        assert!(!s.remember("bob@x.org", B, 1_500, true, NOW));
        // runs longer: wins
        assert!(s.remember("bob@x.org", B, 3_000, true, NOW));
        assert_eq!(s.contact("bob@x.org").unwrap().fingerprint, B);
        // an expired one never wins over a valid one
        assert!(!s.remember("bob@x.org", C, 500, true, NOW));
        // the hand import always wins
        assert!(s.remember("bob@x.org", C, 500, false, NOW));
        assert_eq!(s.contacts.len(), 1);
    }

    #[test]
    fn an_expired_cert_is_replaced_by_any_valid_one() {
        let mut s = Smime::default();
        s.remember("bob@x.org", A, 900, false, NOW);
        assert!(s.remember("bob@x.org", B, 1_100, true, NOW));
        assert!(!s.remember("new@x.org", C, 900, true, NOW), "no expired learned ones");
    }

    #[test]
    fn a_learned_cert_never_replaces_a_running_hand_import() {
        let mut s = Smime::default();
        s.remember("bob@x.org", A, 2_000, false, NOW);
        // a mail with a cert that runs longer does not swap the one the user picked
        assert!(!s.remember("bob@x.org", B, 9_000, true, NOW));
        assert_eq!(s.contact("bob@x.org").unwrap().fingerprint, A);
    }

    #[test]
    fn bad_input_is_refused() {
        let mut s = Smime::default();
        assert!(!s.remember("no-at", A, 2_000, true, NOW));
        assert!(!s.remember("a@x.org", "abc", 2_000, true, NOW));
        assert!(!s.set_key("../x", A));
        assert!(s.set_key("primary", A));
        s.set_signs("primary", true);
        s.set_encrypts("primary", true);
        s.remove_key("primary");
        assert!(!s.signs("primary") && !s.encrypts("primary") && s.key_of("primary").is_none());
    }

    #[test]
    fn sanitized_drops_doubles_and_junk() {
        let s = Smime {
            keys: [("ok".to_string(), A.to_string()), ("b/d".to_string(), A.to_string())].into(),
            sign_accounts: vec!["ok".into(), "ok".into()],
            encrypt_accounts: vec!["a b".into()],
            contacts: vec![
                SmimeContact { address: "X@y.org".into(), fingerprint: A.into(), not_after: 1, learned: true },
                SmimeContact { address: "x@y.org".into(), fingerprint: B.into(), not_after: 1, learned: true },
                SmimeContact { address: "bad".into(), fingerprint: B.into(), not_after: 1, learned: true },
            ],
        }
        .sanitized();
        assert_eq!(s.keys.len(), 1);
        assert_eq!(s.sign_accounts, vec!["ok".to_string()]);
        assert!(s.encrypt_accounts.is_empty());
        assert_eq!(s.contacts.len(), 1);
        assert_eq!(s.contacts[0].address, "x@y.org");
    }
}
