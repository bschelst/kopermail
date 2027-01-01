// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pages that belong to one Microsoft account (Org Explorer, OneDrive): which accounts
//! can, the session of each, and the button to pick one in the page header.

use lang::tr;
use gpui::Context;
use session::SessionHandle;

use crate::state::Shell;

/// A page that belongs to one microsoft account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    /// the company directory: work or school only, outlook.com has none
    Org,
    /// onedrive: work or school, and the personal one of outlook.com
    Drive,
    /// microsoft to do: both kinds have it
    Todo,
    /// the contacts of the mailbox: both kinds too
    People,
}

impl Page {
    pub(crate) fn allows(self, kind: &settings::AccountKind) -> bool {
        use settings::AccountKind as K;
        match self {
            Page::Org => matches!(kind, K::Microsoft),
            Page::Drive | Page::Todo | Page::People => {
                matches!(kind, K::Microsoft | K::Personal)
            }
        }
    }

    /// what the page says when no account fits
    pub(crate) fn needs(self) -> &'static str {
        match self {
            Page::Org => tr!("Org Explorer needs a work or school (Microsoft 365) account"),
            Page::Drive => tr!("OneDrive needs a Microsoft 365 or Outlook.com account"),
            Page::Todo => tr!("To Do needs a Microsoft 365 or Outlook.com account"),
            Page::People => tr!("Contacts need a Microsoft 365 or Outlook.com account"),
        }
    }
}

/// how long after the sign-in the pages load in the background: the first mail sync
/// goes first, and microsoft throttles many requests at once
const PREFETCH_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

impl Shell {
    /// May more be fetched for this account then what is opened.
    pub(crate) fn fetches_ahead(&self, id: &str) -> bool {
        self.settings.fetches_ahead(&self.kind_of(id))
    }

    /// The kind of an account: the first one is microsoft 365.
    pub(crate) fn kind_of(&self, id: &str) -> settings::AccountKind {
        self.settings
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.kind.clone())
            .unwrap_or_default()
    }

    /// The accounts a page can show, the open one first: (id, label).
    pub(crate) fn accounts_for(&self, page: Page) -> Vec<(String, String)> {
        let mut out = Vec::new();
        // an unused first account is no microsoft account: with only imap Org, OneDrive
        // and To Do showed in the left bar for it, without a session behind them
        if page.allows(&self.kind_of(&self.active_id)) && !self.hidden_account(&self.active_id) {
            let label = self
                .account
                .as_ref()
                .map(|a| a.1.clone())
                .unwrap_or_else(|| self.mailbox_title());
            out.push((self.active_id.clone(), label));
        }
        out.extend(
            self.others
                .iter()
                .filter(|o| page.allows(&o.kind) && !self.hidden_account(&o.id))
                .map(|o| (o.id.clone(), o.label())),
        );
        out
    }

    /// Org Explorer and OneDrive load in the background after the sign-in, so they are
    /// there at once when opened. Only for a work or school account (an outlook.com
    /// onedrive loads when it is opened), and only when the page has nothing yet (the org
    /// chart comes from its cache when that is young).
    pub(crate) fn prefetch_pages(&mut self, cx: &mut Context<Self>) {
        if self.demo || !Page::Org.allows(&self.kind_of(&self.active_id)) {
            return;
        }
        let acct = self.active_id.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREFETCH_AFTER).await;
            let _ = this.update(cx, |s, cx| {
                // switched to another account in the mean time: that one does its own
                if s.active_id != acct {
                    return;
                }
                let org_empty = s.org.view.is_none() && !s.org.loading && !s.org.unavailable;
                let mine = |page, chosen: Option<&str>| {
                    s.shown_account(page, chosen).as_deref() == Some(acct.as_str())
                };
                let org_mine = mine(Page::Org, s.org.account.as_deref());
                let drive_mine = mine(Page::Drive, s.drive.account.as_deref());
                // these wait till the page is opened when only that may be fetched
                let ahead = s.fetches_ahead(&acct);
                if ahead && org_empty && org_mine {
                    tracing::debug!("org chart: loading in the background");
                    s.load_org(None, false, cx);
                }
                if ahead && !s.drive.loaded && !s.drive.loading && drive_mine {
                    tracing::debug!("onedrive: loading in the background");
                    s.load_drive(cx);
                }
                s.probe_archive(cx);
            });
        })
        .detach();
    }

    /// The session of an account, open or in the background.
    pub(crate) fn handle_for(&self, id: &str) -> Option<SessionHandle> {
        if id == self.active_id {
            return self.handle.clone();
        }
        self.others.iter().find(|o| o.id == id)?.handle.clone()
    }

    /// The account a page shows: the chosen one while it is still there, else the open
    /// one, else the first that fits (an outlook.com mailbox open, the org of the work
    /// account). None: no account fits the page.
    pub(crate) fn shown_account(&self, page: Page, chosen: Option<&str>) -> Option<String> {
        let list = self.accounts_for(page);
        chosen
            .filter(|c| list.iter().any(|(id, _)| id == c))
            .map(str::to_owned)
            .or_else(|| list.into_iter().next().map(|(id, _)| id))
    }

    /// The account button in the tab line of the open page (org, onedrive, to do,
    /// people). In the tab line it stays on every tab, in the Home ribbon it was gone
    /// as soon as View or Help was open. None: not such a page, or only one account.
    pub(crate) fn page_account_pick(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use crate::state::View;
        // not in the calendar: that one follows the open account, the profile picture
        // at the top already switches it
        let (page, key, chosen, pick): (Page, &'static str, Option<&str>, Pick) = match self.view {
            View::Org => (Page::Org, "org-account", self.org.account.as_deref(), pick_org),
            View::Drive => (Page::Drive, "drive-account", self.drive.account.as_deref(), pick_drive),
            View::Todo => (Page::Todo, "todo-account", self.todo.account.as_deref(), pick_todo),
            View::People => {
                (Page::People, "people-account", self.people.account.as_deref(), pick_people)
            }
            _ => return None,
        };
        let current = self.shown_account(page, chosen).unwrap_or_default();
        let ids: Vec<String> = self.accounts_for(page).into_iter().map(|(i, _)| i).collect();
        let p = crate::theme::palette(cx);
        self.account_menu(key, &ids, &current, std::rc::Rc::new(pick), &p, cx)
    }
}

type Pick = fn(&mut Shell, String, &mut Context<Shell>);

fn pick_org(s: &mut Shell, id: String, cx: &mut Context<Shell>) {
    // an other organisation: start at yourself there
    s.org.account = Some(id);
    s.org.history.clear();
    s.load_org(None, false, cx);
}

fn pick_drive(s: &mut Shell, id: String, cx: &mut Context<Shell>) {
    s.drive.account = Some(id);
    s.load_drive(cx);
}

fn pick_todo(s: &mut Shell, id: String, cx: &mut Context<Shell>) {
    s.todo.account = Some(id);
    s.load_todo(cx);
}

fn pick_people(s: &mut Shell, id: String, cx: &mut Context<Shell>) {
    s.people_switch(id, cx);
}

#[cfg(test)]
mod tests {
    use super::Page;
    use settings::AccountKind as K;

    #[test]
    fn pages_only_take_the_accounts_that_have_them() {
        let imap = K::Imap {
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 587,
            username: "me".into(),
            auth: Default::default(),
        };
        // outlook.com has no company directory, but it has a onedrive
        assert!(Page::Org.allows(&K::Microsoft));
        assert!(!Page::Org.allows(&K::Personal));
        assert!(!Page::Org.allows(&imap));
        assert!(Page::Drive.allows(&K::Microsoft));
        assert!(Page::Drive.allows(&K::Personal));
        assert!(!Page::Drive.allows(&imap));
        assert!(Page::Todo.allows(&K::Personal));
        assert!(!Page::Todo.allows(&imap));
        assert!(Page::People.allows(&K::Personal));
        assert!(!Page::People.allows(&imap));
    }
}
