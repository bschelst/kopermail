// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Two small choices of General: folders you do not want to see (per account, by
//! folder id, so a rename keeps it) and the proxy for the network.

use serde::{Deserialize, Serialize};

/// A folder hidden from the folder pane and the Move to lists. It keeps syncing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HiddenFolder {
    pub account: String,
    pub folder: String,
}

/// most hidden folders over all accounts
pub const MAX_HIDDEN_FOLDERS: usize = 1000;

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
}

pub(crate) fn clean_hidden(list: Vec<HiddenFolder>) -> Vec<HiddenFolder> {
    let mut out: Vec<HiddenFolder> = Vec::new();
    for h in list {
        if id_ok(&h.account) && id_ok(&h.folder) && !out.contains(&h) {
            out.push(h);
        }
        if out.len() >= MAX_HIDDEN_FOLDERS {
            break;
        }
    }
    out
}

/// Which proxy the app uses for its own connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    /// the proxy of the system (HTTP_PROXY and friends), like before
    #[default]
    System,
    /// always direct
    Off,
    /// the address in `proxy_url`
    Manual,
}

/// The proxy address saved again in its clean form, empty when it is not valid.
pub(crate) fn clean_proxy_url(url: &str) -> String {
    netproxy::parse(url).map(|u| u.text()).unwrap_or_default()
}

impl crate::General {
    // only the tests use it, not in the app
    #[cfg(test)]
    pub fn is_folder_hidden(&self, account: &str, folder: &str) -> bool {
        self.hidden_folders
            .iter()
            .any(|h| h.account == account && h.folder == folder)
    }

    /// The hidden folder ids of one account.
    pub fn hidden_of(&self, account: &str) -> Vec<String> {
        self.hidden_folders
            .iter()
            .filter(|h| h.account == account)
            .map(|h| h.folder.clone())
            .collect()
    }

    /// Hide or show one folder.
    pub fn set_folder_hidden(&mut self, account: &str, folder: &str, hidden: bool) {
        self.hidden_folders
            .retain(|h| !(h.account == account && h.folder == folder));
        if hidden
            && id_ok(account)
            && id_ok(folder)
            && self.hidden_folders.len() < MAX_HIDDEN_FOLDERS
        {
            self.hidden_folders.push(HiddenFolder {
                account: account.to_owned(),
                folder: folder.to_owned(),
            });
        }
    }

    /// The proxy as the network code wants it. Manual without a good address is the
    /// system one, sanitized() already makes it so.
    pub fn proxy(&self) -> netproxy::Proxy {
        match self.proxy_mode {
            ProxyMode::System => netproxy::Proxy::System,
            ProxyMode::Off => netproxy::Proxy::Off,
            ProxyMode::Manual => netproxy::parse(&self.proxy_url)
                .map(netproxy::Proxy::Manual)
                .unwrap_or(netproxy::Proxy::System),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{General, Settings};

    #[test]
    fn hide_and_show_per_account() {
        let mut g = General::default();
        g.set_folder_hidden("primary", "f1", true);
        g.set_folder_hidden("primary", "f1", true);
        g.set_folder_hidden("b", "f1", true);
        assert!(g.is_folder_hidden("primary", "f1"));
        assert!(!g.is_folder_hidden("primary", "f2"));
        assert_eq!(g.hidden_folders.len(), 2);
        assert_eq!(g.hidden_of("b"), vec!["f1".to_string()]);
        g.set_folder_hidden("primary", "f1", false);
        assert!(!g.is_folder_hidden("primary", "f1"));
        g.set_folder_hidden("", "x", true);
        g.set_folder_hidden("a", "x\n", true);
        assert_eq!(g.hidden_folders.len(), 1);
    }

    #[test]
    fn hidden_list_is_cleaned_and_bounded() {
        let mut list: Vec<HiddenFolder> = (0..MAX_HIDDEN_FOLDERS + 50)
            .map(|i| HiddenFolder {
                account: "a".into(),
                folder: format!("f{i}"),
            })
            .collect();
        list.insert(0, HiddenFolder::default());
        // a double of f0 right after it
        let dup = list[1].clone();
        list.insert(2, dup);
        let clean = clean_hidden(list);
        assert_eq!(clean.len(), MAX_HIDDEN_FOLDERS);
        assert_eq!(clean[0].folder, "f0");
        assert_eq!(clean[1].folder, "f1");
    }

    #[test]
    fn proxy_is_sanitized() {
        let mut s = Settings::default();
        assert_eq!(s.general.proxy(), netproxy::Proxy::System);
        s.general.proxy_mode = ProxyMode::Manual;
        s.general.proxy_url = "user:pw@bad".into();
        let s = s.sanitized();
        // a manual one without a good address falls back to the system proxy
        assert_eq!(s.general.proxy_mode, ProxyMode::System);
        assert!(s.general.proxy_url.is_empty());

        let mut s = Settings::default();
        s.general.proxy_mode = ProxyMode::Manual;
        s.general.proxy_url = " SOCKS5://Host:1080/ ".into();
        let s = s.sanitized();
        assert_eq!(s.general.proxy_mode, ProxyMode::Manual);
        assert_eq!(s.general.proxy_url, "socks5://host:1080");
        assert!(matches!(s.general.proxy(), netproxy::Proxy::Manual(_)));
    }

    #[test]
    fn old_file_has_no_hidden_and_system_proxy() {
        let s: Settings = serde_json::from_str("{\"general\":{}}").unwrap();
        assert!(s.general.hidden_folders.is_empty());
        assert_eq!(s.general.proxy_mode, ProxyMode::System);
        let json = serde_json::to_string(&ProxyMode::Off).unwrap();
        assert_eq!(json, "\"off\"");
    }
}
