// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the settings keep per account, away when that account is removed. The first
//! account always has the same id, so a next one there may not get the old choices (or
//! the folders an agent may read).

use crate::Settings;

/// the id of the first account
const FIRST: &str = "primary";

impl Settings {
    /// Everything about account `id`. Own keys and certificates stay known, only the
    /// choice to sign or encrypt with them goes.
    pub fn forget_account(&mut self, id: &str) {
        self.accounts.retain(|a| a.id != id);
        self.local_mail.forget(id);
        self.account_groups = self.account_groups.without_account(id);
        self.search_folders.retain(|f| f.account != id);
        self.mcp.allowed.retain(|a| a.account != id);
        self.storage.offline_accounts.retain(|a| a != id);
        self.storage.offline_folders.retain(|f| f.account != id);
        self.pgp.sign_accounts.retain(|a| a != id);
        self.smime.sign_accounts.retain(|a| a != id);
        self.smime.encrypt_accounts.retain(|a| a != id);

        let g = &mut self.general;
        g.gateways = crate::with_account_on(&g.gateways, id, None);
        g.account_order.retain(|a| a != id);
        g.account_labels.retain(|l| l.account != id);
        g.account_colors.retain(|c| c.account != id);
        g.muted.retain(|m| m.account != id);
        g.teams_accounts.retain(|t| t.account != id);
        g.folder_labels.retain(|f| f.account != id);
        g.hidden_folders.retain(|f| f.account != id);
        g.folder_looks.retain(|f| f.account != id);
        g.folder_order.retain(|f| f.account != id);

        let m = &mut self.mail;
        m.signature_defaults.retain(|d| d.account != id);
        m.template_defaults.retain(|d| d.account != id);
        m.colour_rules.retain(|r| r.account.as_deref() != Some(id));
        m.send_from.remove(id);
        m.auto_copies.remove(id);

        for d in self.dav.iter_mut().filter(|d| d.linked == id) {
            d.linked.clear();
            d.same_login = false;
        }

        if id == FIRST {
            self.general.account = None;
            // from before there were more accounts, those are of the first one
            self.mcp.allowed_folders.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(id: &str) -> Settings {
        let mut s = Settings::default();
        s.general.account = Some("me@example.com".into());
        s.general.account_order = vec![id.into(), "b2".into()];
        s.general.account_labels =
            vec![crate::AccountLabel { account: id.into(), label: "Work".into() }];
        s.general.set_folder_hidden(id, "f1", true);
        s.mcp.allowed = vec![
            crate::McpAllow { account: id.into(), folders: vec!["f1".into()] },
            crate::McpAllow { account: "b2".into(), folders: vec!["f2".into()] },
        ];
        s.storage.offline_accounts = vec![id.into()];
        s.pgp.sign_accounts = vec![id.into()];
        s.mail.send_from.insert(id.into(), vec!["x@example.com".into()]);
        s
    }

    #[test]
    fn nothing_of_the_first_account_is_left_for_the_next_one() {
        let mut s = filled(FIRST);
        s.forget_account(FIRST);
        assert_eq!(s.general.account, None);
        assert_eq!(s.general.account_order, ["b2"]);
        assert!(s.general.account_labels.is_empty());
        assert!(s.general.hidden_of(FIRST).is_empty());
        assert!(s.mcp.folders_of(FIRST).is_empty());
        assert_eq!(s.mcp.folders_of("b2"), ["f2"], "an other account keeps its folders");
        assert!(s.storage.offline_accounts.is_empty() && s.pgp.sign_accounts.is_empty());
        assert!(s.mail.send_from.is_empty());
    }

    #[test]
    fn an_added_account_leaves_the_first_one_alone() {
        let mut s = filled("a1");
        s.forget_account("a1");
        assert_eq!(s.general.account.as_deref(), Some("me@example.com"));
        assert_eq!(s.general.account_order, ["b2"]);
    }
}
