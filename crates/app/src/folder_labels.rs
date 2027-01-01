// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Relabel...": a name of your own for a folder. Only here, it never goes to the
//! server. The label goes over the name where the folders are loaded, so every place
//! that shows a folder name (pane, favorites, move to, list header, rules, search
//! folders) shows it. The server name stays known for the tooltip and a real rename.

use lang::tr;
use std::collections::HashMap;

use gpui::Context;
use outlook_core::Folder;
use settings::FolderLabel;

use crate::state::Shell;

/// key of a folder over all accounts (imap ids like "INBOX" are the same everywhere)
pub(crate) fn key(account: &str, folder: &str) -> String {
    format!("{account}\u{1f}{folder}")
}

/// The folders of one account with their labels in place of the name. `real` gets the
/// server name of each labelled one (the old ones of this account go first).
pub(crate) fn labeled(
    folders: Vec<Folder>,
    account: &str,
    labels: &[FolderLabel],
    real: &mut HashMap<String, String>,
) -> Vec<Folder> {
    let prefix = key(account, "");
    real.retain(|k, _| !k.starts_with(&prefix));
    folders
        .into_iter()
        .map(|f| {
            let label = labels
                .iter()
                .find(|l| l.account == account && l.folder == f.id && !l.label.is_empty());
            match label {
                Some(l) => {
                    real.insert(key(account, &f.id), f.name.clone());
                    Folder {
                        name: l.label.clone(),
                        ..f
                    }
                }
                None => f,
            }
        })
        .collect()
}

impl Shell {
    /// The server name of a folder that has a label, None when it has none.
    pub(crate) fn real_folder_name(&self, account: &str, folder: &str) -> Option<&str> {
        self.folder_real
            .get(&key(account, folder))
            .map(String::as_str)
    }

    /// The tooltip of a folder row: the server name when it has a label, else the
    /// whole name when it is cut.
    pub(crate) fn folder_row_tip(
        &self,
        account: &str,
        f: &Folder,
        used: f32,
    ) -> Option<gpui::SharedString> {
        match self.real_folder_name(account, &f.id) {
            Some(real) => Some(format!("{}\n{}", f.name, tr!("On the server: {name}", name = real)).into()),
            None => self.folder_name_tip(&f.name, used),
        }
    }

    pub(crate) fn has_folder_label(&self, account: &str, folder: &str) -> bool {
        self.settings
            .general
            .folder_label(account, folder)
            .is_some()
    }

    /// "Relabel...": asks the name, with the one it has now in the field.
    pub(crate) fn ask_relabel_folder(
        &mut self,
        account: String,
        folder: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let now = self
            .settings
            .general
            .folder_label(&account, &folder)
            .map(str::to_owned)
            .or_else(|| {
                self.folders
                    .iter()
                    .find(|f| f.id == folder)
                    .map(|f| f.name.clone())
            })
            .unwrap_or_default();
        let real = self
            .real_folder_name(&account, &folder)
            .map(str::to_owned)
            .unwrap_or_else(|| now.clone());
        self.ask_text(
            tr!("Relabel folder"),
            tr!(
                "A name of your own, only shown here. On the server it stays \"{real}\".", real = real),
            tr!("Label"),
            tr!("Relabel"),
            move |s, label, cx| s.set_folder_label(account, folder, Some(label), cx),
            window,
            cx,
        );
        self.prefill_dialog(now, window, cx);
    }

    /// A label for a folder, None takes it away (the server name again).
    pub(crate) fn set_folder_label(
        &mut self,
        account: String,
        folder: String,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.update_settings(
            move |st| {
                st.general
                    .set_folder_label(&account, &folder, label.as_deref())
            },
            cx,
        );
        self.relabel_all();
        cx.notify();
    }

    /// The labels again on every loaded folder list (after a change of a label).
    pub(crate) fn relabel_all(&mut self) {
        self.reload_from_store();
        let labels = self.settings.general.folder_labels.clone();
        for o in &mut self.others {
            o.refresh_folders(&labels, &mut self.folder_real);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str) -> Folder {
        Folder {
            id: id.into(),
            name: name.into(),
            unread: 0,
            parent_id: None,
            total: 0,
        }
    }

    fn label(account: &str, folder: &str, label: &str) -> FolderLabel {
        FolderLabel {
            account: account.into(),
            folder: folder.into(),
            label: label.into(),
        }
    }

    #[test]
    fn label_goes_over_the_name_of_that_account_only() {
        let mut real = HashMap::new();
        let labels = vec![label("primary", "a", "Mine"), label("other", "b", "Theirs")];
        let out = labeled(
            vec![folder("a", "Inbox"), folder("b", "Sent")],
            "primary",
            &labels,
            &mut real,
        );
        assert_eq!(out[0].name, "Mine");
        assert_eq!(out[1].name, "Sent");
        assert_eq!(real.get(&key("primary", "a")).map(String::as_str), Some("Inbox"));
        assert!(!real.contains_key(&key("primary", "b")));
    }

    #[test]
    fn a_removed_label_forgets_the_real_name() {
        let mut real = HashMap::new();
        let labels = vec![label("primary", "a", "Mine")];
        labeled(vec![folder("a", "Inbox")], "primary", &labels, &mut real);
        let out = labeled(vec![folder("a", "Inbox")], "primary", &[], &mut real);
        assert_eq!(out[0].name, "Inbox");
        assert!(real.is_empty());
    }

    #[test]
    fn other_accounts_keep_their_real_names() {
        let mut real = HashMap::new();
        labeled(
            vec![folder("a", "Inbox")],
            "other",
            &[label("other", "a", "X")],
            &mut real,
        );
        labeled(vec![folder("a", "Inbox")], "primary", &[], &mut real);
        assert!(real.contains_key(&key("other", "a")));
    }
}
