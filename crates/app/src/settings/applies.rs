// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which settings make sense with the accounts there are. Kopermail also runs with
//! only imap, pop or gmail accounts: then the Microsoft, Teams and browser rows are
//! left out, they would do nothing.

use settings::AccountKind;

use crate::state::Shell;

impl Shell {
    /// The kinds of every account in use. The first account only counts when it was
    /// ever used, an unused one is hidden everywhere else too.
    fn kinds_in_use(&self) -> Vec<AccountKind> {
        let mut out: Vec<AccountKind> = self
            .settings
            .accounts
            .iter()
            .map(|a| a.kind.clone())
            .collect();
        if !self.primary_unused() {
            out.push(self.kind_of(crate::accounts::PRIMARY));
        }
        out
    }

    /// A work or school account (Microsoft 365): Teams, mail tips, the org.
    pub(crate) fn has_m365(&self) -> bool {
        // the demo has made up accounts, it shows every row
        self.demo || self.kinds_in_use().iter().any(|k| matches!(k, AccountKind::Microsoft))
    }

    /// Any account that signs in with the browser: Microsoft 365 or Outlook.com.
    pub(crate) fn has_browser_account(&self) -> bool {
        self.demo
            || self
                .kinds_in_use()
                .iter()
                .any(|k| matches!(k, AccountKind::Microsoft | AccountKind::Personal))
    }

    /// An imap account (gmail too): push with IDLE.
    pub(crate) fn has_imap(&self) -> bool {
        self.demo || self.kinds_in_use().iter().any(|k| matches!(k, AccountKind::Imap { .. }))
    }

    /// A page of the settings menu that makes sense now. A gateway only runs Outlook web
    /// sessions, with only imap and pop accounts its page was empty.
    pub(crate) fn section_applies(&self, s: super::Section) -> bool {
        match s {
            super::Section::Gateway => self.has_browser_account(),
            // microsoft to do: there is no list without a microsoft account
            super::Section::Todo => self.has_browser_account(),
            _ => true,
        }
    }

    /// More then one account to combine: an unused first one does not count.
    pub(crate) fn has_accounts_to_combine(&self) -> bool {
        self.demo || self.kinds_in_use().len() > 1
    }
}
