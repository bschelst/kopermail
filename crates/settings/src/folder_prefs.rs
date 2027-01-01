// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Per folder choices of the user: "Available offline" and a name of your own (a
//! label, only here, never on the server). Plus the few lists that go with templates
//! and translate.

use serde::{Deserialize, Serialize};

/// A folder of one account that is kept whole on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OfflineFolder {
    pub account: String,
    pub folder: String,
}

/// A name of your own for a folder, shown in stead of the server name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderLabel {
    pub account: String,
    pub folder: String,
    pub label: String,
}

/// most offline folders over all accounts
pub const MAX_OFFLINE_FOLDERS: usize = 200;
/// most labels over all accounts
pub const MAX_FOLDER_LABELS: usize = 2000;
/// the longest label
pub const MAX_FOLDER_LABEL: usize = 60;
/// attachments of an offline folder up to this size are kept, the default
pub const DEFAULT_OFFLINE_ATTACH_MB: u32 = 10;
pub const MAX_OFFLINE_ATTACH_MB: u32 = 100;
/// a folder with more mails than this on the server asks first
pub const BIG_OFFLINE_FOLDER: u32 = 5000;
/// most languages ticked for Translate
pub const MAX_TRANSLATE_LANGS: usize = 5;
/// the quote list of %KM_Cookie, at most
pub const MAX_COOKIE_BYTES: usize = 64 * 1024;

/// A label: one line, no control signs, not too long. Empty: none.
pub fn clean_folder_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_FOLDER_LABEL)
        .collect()
}

/// ids as they come from the server can be long, never absurd
fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
}

pub(crate) fn clean_offline(list: Vec<OfflineFolder>) -> Vec<OfflineFolder> {
    let mut out: Vec<OfflineFolder> = Vec::new();
    for f in list {
        if id_ok(&f.account) && id_ok(&f.folder) && !out.contains(&f) {
            out.push(f);
        }
        if out.len() >= MAX_OFFLINE_FOLDERS {
            break;
        }
    }
    out
}

/// whole offline accounts, more than this is no real setup
pub const MAX_OFFLINE_ACCOUNTS: usize = 100;

pub(crate) fn clean_offline_accounts(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in list {
        if id_ok(&a) && !out.contains(&a) {
            out.push(a);
        }
        if out.len() >= MAX_OFFLINE_ACCOUNTS {
            break;
        }
    }
    out
}

pub(crate) fn clean_labels(list: Vec<FolderLabel>) -> Vec<FolderLabel> {
    let mut out: Vec<FolderLabel> = Vec::new();
    for l in list {
        let label = clean_folder_label(&l.label);
        let dup = out
            .iter()
            .any(|o| o.account == l.account && o.folder == l.folder);
        if id_ok(&l.account) && id_ok(&l.folder) && !label.is_empty() && !dup {
            out.push(FolderLabel { label, ..l });
        }
        if out.len() >= MAX_FOLDER_LABELS {
            break;
        }
    }
    out
}

/// Language codes for Translate: short, known shape, once each, five at most.
pub(crate) fn clean_langs(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in list {
        let l = l.trim().to_ascii_lowercase();
        let short = (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase());
        let ok = short || crate::valid_lang_code(&l);
        if ok && !out.contains(&l) {
            out.push(l);
        }
        if out.len() >= MAX_TRANSLATE_LANGS {
            break;
        }
    }
    out
}

/// The quote list, cut at a sane size on a char boundary.
pub(crate) fn clean_cookies(s: String) -> String {
    if s.len() <= MAX_COOKIE_BYTES {
        return s;
    }
    let mut end = MAX_COOKIE_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

impl crate::Storage {
    /// Is this folder of this account kept whole? Also when the whole account is.
    pub fn is_offline(&self, account: &str, folder: &str) -> bool {
        self.account_offline(account) || self.folder_offline(account, folder)
    }

    /// Only the folder itself, turned on one by one.
    pub fn folder_offline(&self, account: &str, folder: &str) -> bool {
        self.offline_folders
            .iter()
            .any(|f| f.account == account && f.folder == folder)
    }

    /// The whole account is available offline.
    pub fn account_offline(&self, account: &str) -> bool {
        self.offline_accounts.iter().any(|a| a == account)
    }

    /// On or off for a whole account. The folders set one by one stay as they are.
    pub fn set_account_offline(&mut self, account: &str, on: bool) {
        self.offline_accounts.retain(|a| a != account);
        if on && self.offline_accounts.len() < MAX_OFFLINE_ACCOUNTS {
            self.offline_accounts.push(account.to_owned());
        }
    }

    /// The offline folders of one account.
    pub fn offline_of(&self, account: &str) -> Vec<String> {
        self.offline_folders
            .iter()
            .filter(|f| f.account == account)
            .map(|f| f.folder.clone())
            .collect()
    }

    /// On or off for one folder.
    pub fn set_offline(&mut self, account: &str, folder: &str, on: bool) {
        self.offline_folders
            .retain(|f| !(f.account == account && f.folder == folder));
        if on && self.offline_folders.len() < MAX_OFFLINE_FOLDERS {
            self.offline_folders.push(OfflineFolder {
                account: account.to_owned(),
                folder: folder.to_owned(),
            });
        }
    }

    /// The biggest attachment kept for offline reading, in bytes.
    pub fn offline_attach_cap(&self) -> u64 {
        u64::from(self.offline_attachment_mb.min(MAX_OFFLINE_ATTACH_MB)) * 1024 * 1024
    }
}

impl crate::General {
    /// The label of a folder, None when it has none.
    pub fn folder_label(&self, account: &str, folder: &str) -> Option<&str> {
        self.folder_labels
            .iter()
            .find(|l| l.account == account && l.folder == folder)
            .map(|l| l.label.as_str())
            .filter(|l| !l.is_empty())
    }

    /// Set a label, None or an empty one takes it away.
    pub fn set_folder_label(&mut self, account: &str, folder: &str, label: Option<&str>) {
        self.folder_labels
            .retain(|l| !(l.account == account && l.folder == folder));
        let label = label.map(clean_folder_label).filter(|l| !l.is_empty());
        if let Some(label) = label
            && self.folder_labels.len() < MAX_FOLDER_LABELS
        {
            self.folder_labels.push(FolderLabel {
                account: account.to_owned(),
                folder: folder.to_owned(),
                label,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{General, Settings, Storage};

    #[test]
    fn offline_toggle_is_per_account_and_folder() {
        let mut s = Storage::default();
        s.set_offline("primary", "inbox", true);
        s.set_offline("primary", "inbox", true);
        s.set_offline("b", "inbox", true);
        assert!(s.is_offline("primary", "inbox"));
        assert!(!s.is_offline("primary", "sent"));
        assert_eq!(s.offline_folders.len(), 2);
        assert_eq!(s.offline_of("b"), vec!["inbox".to_string()]);
        s.set_offline("primary", "inbox", false);
        assert!(!s.is_offline("primary", "inbox"));
        assert!(s.is_offline("b", "inbox"));
    }

    #[test]
    fn attachment_cap_defaults_to_ten_mb_and_is_capped() {
        let mut s = Storage::default();
        assert_eq!(s.offline_attach_cap(), 10 * 1024 * 1024);
        s.offline_attachment_mb = 5000;
        assert_eq!(s.offline_attach_cap(), 100 * 1024 * 1024);
    }

    #[test]
    fn old_settings_file_gets_the_defaults() {
        let s: Settings = serde_json::from_str(r#"{"storage":{"auto_cleanup":false}}"#).unwrap();
        assert!(s.storage.offline_folders.is_empty());
        assert_eq!(s.storage.offline_attachment_mb, DEFAULT_OFFLINE_ATTACH_MB);
        assert!(s.general.folder_labels.is_empty());
        assert!(s.agents.translate_into.is_empty());
        assert!(s.mail.cookies.is_empty());
    }

    #[test]
    fn labels_set_reset_and_clean() {
        let mut g = General::default();
        g.set_folder_label("primary", "f1", Some("  My\nstuff  "));
        assert_eq!(g.folder_label("primary", "f1"), Some("Mystuff"));
        assert_eq!(g.folder_label("other", "f1"), None);
        g.set_folder_label("primary", "f1", Some("Work"));
        assert_eq!(g.folder_labels.len(), 1);
        assert_eq!(g.folder_label("primary", "f1"), Some("Work"));
        g.set_folder_label("primary", "f1", Some("   "));
        assert_eq!(g.folder_label("primary", "f1"), None);
        g.set_folder_label("primary", "f1", Some(&"x".repeat(200)));
        assert_eq!(
            g.folder_label("primary", "f1").map(|l| l.chars().count()),
            Some(MAX_FOLDER_LABEL)
        );
        g.set_folder_label("primary", "f1", None);
        assert!(g.folder_labels.is_empty());
    }

    #[test]
    fn sanitize_drops_bad_rows() {
        let mut s = Settings::default();
        s.general.folder_labels = vec![
            FolderLabel {
                account: "primary".into(),
                folder: "a".into(),
                label: "One".into(),
            },
            FolderLabel {
                account: "primary".into(),
                folder: "a".into(),
                label: "Double".into(),
            },
            FolderLabel {
                account: String::new(),
                folder: "b".into(),
                label: "No account".into(),
            },
        ];
        s.storage.offline_folders = vec![
            OfflineFolder {
                account: "primary".into(),
                folder: "a".into(),
            },
            OfflineFolder {
                account: "primary".into(),
                folder: "a".into(),
            },
        ];
        s.agents.translate_into = vec![
            "EN".into(),
            "nl".into(),
            "en".into(),
            "x y".into(),
            "nl-BE".into(),
            "nl-".into(),
            "vls".into(),
            "de".into(),
            "it".into(),
        ];
        let s = s.sanitized();
        assert_eq!(s.general.folder_labels.len(), 1);
        assert_eq!(s.general.folder_labels[0].label, "One");
        assert_eq!(s.storage.offline_folders.len(), 1);
        assert_eq!(s.agents.translate_into, vec!["en", "nl", "nl-be", "vls", "de"]);
    }

    #[test]
    fn cookies_are_cut_on_a_char_boundary() {
        let s = "é".repeat(MAX_COOKIE_BYTES);
        let c = clean_cookies(s);
        assert!(c.len() <= MAX_COOKIE_BYTES);
        assert!(c.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_whole_account_offline_keeps_the_own_folders() {
        let mut s = crate::Storage::default();
        s.set_offline("a1", "inbox", true);
        assert!(!s.account_offline("a1"));
        s.set_account_offline("a1", true);
        s.set_account_offline("a1", true);
        assert_eq!(s.offline_accounts, vec!["a1".to_owned()]);
        // every folder, also one that is not there yet
        assert!(s.is_offline("a1", "later-folder"));
        assert!(!s.is_offline("a2", "inbox"));
        assert!(!s.folder_offline("a1", "later-folder"));
        s.set_account_offline("a1", false);
        assert!(s.is_offline("a1", "inbox"));
        assert!(!s.is_offline("a1", "later-folder"));
    }

    #[test]
    fn offline_accounts_are_cleaned() {
        let list = vec!["a1".into(), "a1".into(), String::new(), "a2".into()];
        assert_eq!(clean_offline_accounts(list), vec!["a1".to_owned(), "a2".to_owned()]);
        let many: Vec<String> = (0..500).map(|i| format!("a{i}")).collect();
        assert_eq!(clean_offline_accounts(many).len(), MAX_OFFLINE_ACCOUNTS);
    }
}
