// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! kopermail-gateway: up to five other machines that run the session browser of some
//! accounts, for a mail server that only lets a browser on a certain system in. The
//! password of each one is in the keyring (gateway_secret(id)), never in settings.json.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// the most gateways you can have
pub const MAX_GATEWAYS: usize = 5;
/// the longest name of a gateway, in characters
pub const MAX_GATEWAY_NAME: usize = 40;
const MAX_ID: usize = 16;
const MAX_ADDRESS: usize = 260;
const MAX_FINGERPRINT: usize = 200;
const MAX_USER: usize = 64;
const MAX_ACCOUNT_ID: usize = 128;

/// the id the one gateway of a older settings file gets
pub const LEGACY_GATEWAY_ID: &str = "gw1";
/// keyring name of the password of the one gateway before there were more. It moves
/// to gateway_secret(LEGACY_GATEWAY_ID) the first time that one is read.
pub const GATEWAY_SECRET: &str = "gateway-password";

/// Keyring name of the password of this gateway.
pub fn gateway_secret(id: &str) -> String {
    format!("{GATEWAY_SECRET}-{id}")
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Gateway {
    /// "gw1".."gw5", fixed for its life; the keyring name hangs on it
    pub id: String,
    /// a name of your own, like "Work VM"
    pub name: String,
    /// host:port, empty: not filled in yet
    pub address: String,
    /// sha-256 of the gateway certificate, as `kopermail-gateway fingerprint` shows it
    pub fingerprint: String,
    pub user: String,
    /// ids of the accounts whose browser runs on this gateway ("primary", ...). An
    /// account is in one gateway at most.
    pub accounts: Vec<String>,
}

impl Gateway {
    /// On for this account: an address, a fingerprint and a user, and the account picked.
    pub fn applies_to(&self, account: &str) -> bool {
        self.is_set_up() && self.accounts.iter().any(|a| a == account)
    }

    /// address, fingerprint and user filled in
    pub fn is_set_up(&self) -> bool {
        !self.address.trim().is_empty()
            && !self.fingerprint.trim().is_empty()
            && !self.user.trim().is_empty()
    }

    /// The name to show: its own, else the address, else just "Gateway".
    pub fn shown_name(&self) -> String {
        if !self.name.trim().is_empty() {
            self.name.trim().to_owned()
        } else if !self.address.trim().is_empty() {
            self.address.trim().to_owned()
        } else {
            "Gateway".to_owned()
        }
    }
}

/// a-z, 0-9 and dash, not to long: it goes in a keyring name
pub fn valid_gateway_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Trimmed, no control characters, at most MAX_GATEWAY_NAME characters.
pub fn clean_gateway_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_GATEWAY_NAME)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The first free "gwN". With at most MAX_GATEWAYS taken one of 1..=len+1 is always free.
pub fn next_gateway_id(list: &[Gateway]) -> String {
    (1..=list.len() + 1)
        .map(|n| format!("gw{n}"))
        .find(|id| !list.iter().any(|g| g.id == *id))
        .unwrap_or_else(|| format!("gw{}", list.len() + 1))
}

/// A new empty gateway for the list, None when it has MAX_GATEWAYS already.
pub fn new_gateway(list: &[Gateway]) -> Option<Gateway> {
    (list.len() < MAX_GATEWAYS).then(|| Gateway {
        id: next_gateway_id(list),
        name: format!("Gateway {}", list.len() + 1),
        ..Gateway::default()
    })
}

/// Two addresses are the same gateway: case, spaces around, a dot at the end of the
/// host, leading zeros of the port and the way a ipv6 is written do not count.
pub fn same_address(a: &str, b: &str) -> bool {
    match (address_key(a), address_key(b)) {
        (Some(a), Some(b)) => a == b,
        // one that does not parse: only the same text is the same
        _ => {
            let (a, b) = (a.trim(), b.trim());
            !a.is_empty() && a.eq_ignore_ascii_case(b)
        }
    }
}

/// (host, port) of host:port or [ipv6]:port to compare on, None when it is no such.
fn address_key(text: &str) -> Option<(String, u16)> {
    let text = text.trim();
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let (h, p) = rest.split_once("]:")?;
            (h.parse::<std::net::Ipv6Addr>().ok()?.to_string(), p)
        }
        None => {
            let (h, p) = text.rsplit_once(':')?;
            (h.trim_end_matches('.').to_ascii_lowercase(), p)
        }
    };
    if host.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((host, port.parse().ok()?))
}

/// Another gateway than `own_id` has this address already. Empty is never taken.
pub fn address_taken(list: &[Gateway], own_id: &str, address: &str) -> bool {
    list.iter()
        .any(|g| g.id != own_id && same_address(&g.address, address))
}

/// The gateway this account runs its browser on, None: here.
pub fn gateway_for<'a>(list: &'a [Gateway], account: &str) -> Option<&'a Gateway> {
    list.iter().find(|g| g.applies_to(account))
}

/// The list with `account` moved to gateway `to` (None: on no gateway). An unknown id
/// takes it out of all of them.
pub fn with_account_on(list: &[Gateway], account: &str, to: Option<&str>) -> Vec<Gateway> {
    list.iter()
        .map(|g| {
            let mut accounts: Vec<String> =
                g.accounts.iter().filter(|a| *a != account).cloned().collect();
            if to == Some(g.id.as_str()) {
                accounts.push(account.to_owned());
            }
            Gateway {
                accounts,
                ..g.clone()
            }
        })
        .collect()
}

/// The gateways as they are kept: the one of a older file moved in, valid and unique
/// ids, at most MAX_GATEWAYS, fields capped, every account in one gateway at most, and
/// a default that exists (the first one when not).
pub fn clean_gateways(
    legacy: Gateway,
    list: Vec<Gateway>,
    default: Option<String>,
) -> (Vec<Gateway>, Option<String>) {
    let list = if list.is_empty() && !legacy.address.trim().is_empty() {
        vec![Gateway {
            id: LEGACY_GATEWAY_ID.to_owned(),
            name: "Gateway".to_owned(),
            ..legacy
        }]
    } else {
        list
    };
    let mut ids = HashSet::new();
    let mut placed = HashSet::new();
    let cap = |s: &str, n: usize| s.trim().chars().take(n).collect::<String>();
    let out: Vec<Gateway> = list
        .into_iter()
        .filter(|g| valid_gateway_id(&g.id) && ids.insert(g.id.clone()))
        .take(MAX_GATEWAYS)
        .map(|g| Gateway {
            name: clean_gateway_name(&g.name),
            // a hand edited file: a address that is no host:port makes it not set up
            address: Some(cap(&g.address, MAX_ADDRESS))
                .filter(|a| address_key(a).is_some())
                .unwrap_or_default(),
            fingerprint: cap(&g.fingerprint, MAX_FINGERPRINT),
            user: cap(&g.user, MAX_USER),
            accounts: g
                .accounts
                .iter()
                .filter(|a| !a.is_empty() && a.len() <= MAX_ACCOUNT_ID)
                .filter(|a| placed.insert((*a).clone()))
                .cloned()
                .collect(),
            id: g.id,
        })
        .collect();
    let default = default
        .filter(|d| out.iter().any(|g| g.id == *d))
        .or_else(|| out.first().map(|g| g.id.clone()));
    (out, default)
}

impl crate::General {
    /// The gateway this account runs its browser on, None: here.
    pub fn gateway_of(&self, account: &str) -> Option<&Gateway> {
        gateway_for(&self.gateways, account)
    }

    /// The default gateway, the one "run new accounts through the gateway" uses.
    pub fn default_gateway(&self) -> Option<&Gateway> {
        let id = self.default_gateway.as_deref()?;
        self.gateways.iter().find(|g| g.id == id)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_gateway_address_however_it_is_written() {
        assert!(super::same_address("Host.lan:9443", " host.lan.:09443"));
        assert!(super::same_address("[::1]:9443", "[0:0:0:0:0:0:0:1]:9443"));
        assert!(!super::same_address("host:9443", "host:9444"));
        assert!(!super::same_address("", ""));
    }

    #[test]
    fn a_hand_edited_address_that_is_no_host_port_is_dropped_on_load() {
        let bad = super::Gateway {
            id: "gw1".into(),
            address: "not an address".into(),
            ..Default::default()
        };
        let (list, _) = super::clean_gateways(super::Gateway::default(), vec![bad], None);
        assert_eq!(list[0].address, "");
    }

    use super::*;

    fn gw(id: &str, address: &str) -> Gateway {
        Gateway {
            id: id.into(),
            name: format!("name {id}"),
            address: address.into(),
            fingerprint: "AB".into(),
            user: "bart".into(),
            accounts: Vec::new(),
        }
    }

    #[test]
    fn a_old_single_gateway_moves_into_the_list() {
        let legacy = Gateway {
            address: "10.0.0.2:9443".into(),
            fingerprint: "AB".into(),
            user: "bart".into(),
            accounts: vec!["primary".into()],
            ..Gateway::default()
        };
        let (list, default) = clean_gateways(legacy, Vec::new(), None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, LEGACY_GATEWAY_ID);
        assert_eq!(list[0].address, "10.0.0.2:9443");
        assert!(list[0].applies_to("primary"));
        assert_eq!(default.as_deref(), Some(LEGACY_GATEWAY_ID));
    }

    #[test]
    fn a_empty_old_gateway_gives_no_list() {
        let (list, default) = clean_gateways(Gateway::default(), Vec::new(), None);
        assert!(list.is_empty());
        assert!(default.is_none());
    }

    #[test]
    fn the_list_wins_over_a_old_gateway() {
        let legacy = gw("", "old:1");
        let (list, _) = clean_gateways(legacy, vec![gw("gw3", "new:1")], None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "gw3");
    }

    #[test]
    fn a_old_settings_file_loads_and_saves_as_list() {
        let json = r#"{"general":{"gateway":{"address":"10.0.0.2:9443",
            "fingerprint":"AB","user":"bart","accounts":["primary"]}}}"#;
        let s: crate::Settings = serde_json::from_str(json).unwrap();
        let s = s.sanitized();
        assert_eq!(s.general.gateways.len(), 1);
        assert_eq!(s.general.gateway_of("primary").map(|g| g.id.as_str()), Some("gw1"));
        assert_eq!(s.general.default_gateway().map(|g| g.id.as_str()), Some("gw1"));
        let out = serde_json::to_value(&s).unwrap();
        assert!(out["general"].get("gateway").is_none(), "the old field is not written again");
        assert_eq!(out["general"]["gateways"][0]["id"], "gw1");
    }

    #[test]
    fn at_most_five_gateways() {
        let mut list = Vec::new();
        while let Some(g) = new_gateway(&list) {
            list.push(g);
        }
        assert_eq!(list.len(), MAX_GATEWAYS);
        let ids: HashSet<_> = list.iter().map(|g| g.id.clone()).collect();
        assert_eq!(ids.len(), MAX_GATEWAYS, "every id once");
        let mut more = list.clone();
        more.push(gw("gw9", "x:1"));
        let (clean, _) = clean_gateways(Gateway::default(), more, None);
        assert_eq!(clean.len(), MAX_GATEWAYS);
    }

    #[test]
    fn a_free_id_is_reused() {
        let list = vec![gw("gw1", ""), gw("gw3", "")];
        assert_eq!(next_gateway_id(&list), "gw2");
    }

    #[test]
    fn addresses_are_unique() {
        let list = vec![gw("gw1", "10.0.0.2:9443"), gw("gw2", "vm.local:9443")];
        assert!(address_taken(&list, "gw2", " 10.0.0.2:9443 "));
        assert!(address_taken(&list, "gw1", "VM.LOCAL:9443"));
        assert!(!address_taken(&list, "gw1", "10.0.0.2:9443"), "its own address");
        assert!(!address_taken(&list, "gw1", "10.0.0.3:9443"));
        assert!(!address_taken(&[gw("gw1", "")], "gw2", ""), "empty is never taken");
    }

    #[test]
    fn a_account_is_on_one_gateway_at_most() {
        let mut a = gw("gw1", "a:1");
        a.accounts = vec!["primary".into()];
        let mut b = gw("gw2", "b:1");
        b.accounts = vec!["primary".into(), "a1".into()];
        let (list, _) = clean_gateways(Gateway::default(), vec![a, b], None);
        assert_eq!(list[0].accounts, vec!["primary".to_owned()]);
        assert_eq!(list[1].accounts, vec!["a1".to_owned()]);

        let moved = with_account_on(&list, "primary", Some("gw2"));
        assert_eq!(gateway_for(&moved, "primary").map(|g| g.id.as_str()), Some("gw2"));
        let none = with_account_on(&moved, "primary", None);
        assert!(gateway_for(&none, "primary").is_none());
        assert!(gateway_for(&none, "a1").is_some(), "the others stay");
    }

    #[test]
    fn bad_ids_and_a_unknown_default_are_cleaned() {
        let list = vec![gw("GW 1", "a:1"), gw("gw2", "b:1"), gw("gw2", "c:1")];
        let (clean, default) = clean_gateways(Gateway::default(), list, Some("gw7".into()));
        assert_eq!(clean.len(), 1);
        assert_eq!(clean[0].address, "b:1");
        assert_eq!(default.as_deref(), Some("gw2"));
    }

    #[test]
    fn names_are_capped() {
        assert_eq!(clean_gateway_name("  Work VM \n"), "Work VM");
        assert_eq!(clean_gateway_name(&"x".repeat(100)).chars().count(), MAX_GATEWAY_NAME);
        assert_eq!(clean_gateway_name("a\u{7}b"), "ab");
    }
}
