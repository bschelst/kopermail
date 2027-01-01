// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Account groups in the app: which accounts the folder pane shows, the switcher,
//! the edits from settings and the pane. The rules themselves are in
//! settings::AccountGroups (pure, with tests).

use lang::tr;
use gpui::Context;
use settings::{AccountGroups, PaneItem};

use crate::state::Shell;

impl Shell {
    fn groups(&self) -> &AccountGroups {
        &self.settings.account_groups
    }

    /// The accounts the pane can show, in the order of the pane: the open one always,
    /// the others when loaded and not hidden.
    pub(crate) fn pane_accounts(&self) -> Vec<String> {
        let mut ordered: Vec<String> = self
            .ordered_accounts()
            .into_iter()
            .filter(|id| {
                *id == self.active_id
                    || (!self.hidden_account(id) && self.others.iter().any(|o| &o.id == id))
            })
            .collect();
        // a account just added may not be in the order yet
        if !ordered.contains(&self.active_id) {
            ordered.insert(0, self.active_id.clone());
        }
        ordered
    }

    /// The headings and accounts of the folder pane.
    pub(crate) fn pane_layout(&self) -> Vec<PaneItem> {
        self.groups().layout(&self.pane_accounts(), &self.active_id)
    }

    /// The picked group has no account the pane can show (all hidden or not loaded).
    pub(crate) fn chosen_group_empty(&self) -> bool {
        settings::chosen_is_empty(self.groups(), &self.pane_accounts())
    }

    /// The unread mail in the inbox of an account, the open one too.
    pub(crate) fn account_unread(&self, id: &str) -> u32 {
        if id == self.active_id {
            return self
                .inbox_id
                .as_ref()
                .and_then(|i| self.folders.iter().find(|f| &f.id == i))
                .map_or(0, |f| f.unread);
        }
        self.others
            .iter()
            .find(|o| o.id == id)
            .map_or(0, |o| o.unread_count)
    }

    /// The accounts under a heading with their unread, for its numbers.
    pub(crate) fn group_members(&self, group: Option<&str>) -> Vec<(String, u32)> {
        let g = self.groups();
        self.pane_accounts()
            .into_iter()
            .filter(|a| match group {
                Some(id) => g.group_of(a).is_some_and(|grp| grp.id == id),
                None => g.group_of(a).is_none(),
            })
            .map(|a| {
                let name = self.account_name_short(&a);
                let n = self.account_unread(&a);
                (name, n)
            })
            .collect()
    }

    /// The name of an account like the pane shows it.
    pub(crate) fn account_name_short(&self, id: &str) -> String {
        if let Some(own) = self.custom_label(id) {
            return own;
        }
        if id == self.active_id {
            return self.mailbox_title();
        }
        self.others
            .iter()
            .find(|o| o.id == id)
            .map_or_else(|| self.account_name(id), |o| o.label())
    }

    /// Is this account in the group the pane shows (or all)? The open account always
    /// is, the pane shows it too (also after a restart with a group picked).
    pub(crate) fn in_group_scope(&self, id: &str) -> bool {
        id == self.active_id || self.groups().in_scope(id)
    }

    /// May new mail of this account give a notification? Quiet or in a quiet group: no.
    pub(crate) fn mail_may_notify(&self, id: &str) -> bool {
        !self
            .settings
            .general
            .is_muted(id, chrono::Utc::now().timestamp())
            && self.groups().notifies(id)
    }

    /// The name the switcher shows now.
    pub(crate) fn chosen_group_name(&self) -> String {
        self.groups()
            .chosen_group()
            .map_or_else(|| lang::tr!("All accounts").to_owned(), |g| g.name.clone())
    }

    /// Show only this group (None: all accounts). The open account goes to the first
    /// of the group when it is not in it, All inboxes and a search follow.
    pub(crate) fn choose_group(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.account_groups = s.account_groups.choose(group.as_deref()), cx);
        if !self.groups().in_scope(&self.active_id) {
            let first = self.groups().scoped(&self.pane_accounts()).into_iter().next();
            if let Some(id) = first {
                self.switch_account(&id, cx);
            }
        }
        self.reload_from_store();
        let text = self.search.read(cx).value().trim().to_owned();
        if !text.is_empty() {
            self.server_search = false;
            self.gone_hits.clear();
            self.search_in_background(text, None, cx);
        }
        cx.notify();
    }

    /// "All inboxes" for one group, or all groups (None). Opens it right away.
    pub(crate) fn combine_group(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.account_groups = s.account_groups.combine(group.as_deref()), cx);
        self.select_folder(crate::accounts::ALL_INBOXES.to_owned());
        cx.notify();
    }

    /// Is the inbox of this account in "All inboxes" now?
    pub(crate) fn in_combined(&self, id: &str) -> bool {
        // the open account counts for the switcher (like in_group_scope), not for the
        // group "All inboxes" is set to
        self.in_group_scope(id)
            && self
                .groups()
                .combined_group()
                .is_none_or(|g| g.accounts.iter().any(|a| a == id))
    }

    /// Are the meetings of this account in the combined calendar? The switcher and the
    /// group the calendar is set to both count, like for All inboxes.
    pub(crate) fn in_calendar_group(&self, id: &str) -> bool {
        self.in_group_scope(id)
            && self
                .groups()
                .calendar_group()
                .is_none_or(|g| g.accounts.iter().any(|a| a == id))
    }

    /// The combined calendar for one group, or all groups (None). Loads it again.
    pub(crate) fn set_calendar_group(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        self.update_settings(
            move |s| {
                s.account_groups = s.account_groups.with_calendar(group.as_deref());
                // picking a group means the combined calendar, also when it was off
                s.general.combined_calendar = true;
            },
            cx,
        );
        // the open account is always in the calendar: when it is not in the group, take
        // an account of the group with a calendar, else its events stay on screen
        if let Some(next) = self.calendar_group_account() {
            self.switch_account(&next, cx);
            self.open_calendar(cx);
            cx.notify();
            return;
        }
        self.load_calendar(true, cx);
        cx.notify();
    }

    /// An other account of the picked group to open, when the open one is not in it.
    fn calendar_group_account(&self) -> Option<String> {
        let g = self.groups().calendar_group()?;
        if g.accounts.contains(&self.active_id) {
            return None;
        }
        self.others
            .iter()
            .filter(|o| !o.kind.is_mail_server())
            .find(|o| g.accounts.contains(&o.id))
            .map(|o| o.id.clone())
    }

    /// "All inboxes" or "All inboxes · Work" when it is set to one group
    pub(crate) fn combined_title(&self) -> String {
        match self.groups().combined_group() {
            Some(g) => lang::tr!("All inboxes · {group}", group = g.name),
            None => lang::tr!("All inboxes").into(),
        }
    }

    /// The next or previous pick, round.
    pub(crate) fn step_group(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.groups().is_empty() {
            return;
        }
        let next = self.groups().next_choice(forward);
        self.choose_group(next, cx);
    }

    /// The n-th group (0 based), when there is one.
    pub(crate) fn choose_group_nr(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.groups().groups.get(n).map(|g| g.id.clone()) {
            self.choose_group(Some(id), cx);
        }
    }

    /// An account that opens outside the picked group: the pane shows all again, else
    /// the open account would be nowhere.
    pub(crate) fn keep_group_scope(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.groups().in_scope(id) {
            self.update_settings(|s| s.account_groups = s.account_groups.choose(None), cx);
        }
    }

    pub(crate) fn toggle_group_fold(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        self.update_settings(
            move |s| s.account_groups = s.account_groups.toggled_fold(group.as_deref()),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn toggle_group_notify(&mut self, id: String, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.account_groups = s.account_groups.toggled_notify(&id), cx);
        cx.notify();
    }

    pub(crate) fn move_group(&mut self, id: String, up: bool, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.account_groups = s.account_groups.moved(&id, up), cx);
        cx.notify();
    }

    /// Put an account in a group, or in none.
    pub(crate) fn set_account_group(
        &mut self,
        account: String,
        group: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.update_settings(
            move |s| {
                s.account_groups = s.account_groups.with_member(&account, group.as_deref())
            },
            cx,
        );
        // the open account just left the group the pane shows
        let active = self.active_id.clone();
        self.keep_group_scope(&active, cx);
        cx.notify();
    }

    /// "New group": asks its name.
    pub(crate) fn ask_new_group(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.ask_text(
            tr!("New group"),
            tr!("A name for the group, like Work or Home."),
            tr!("Name"),
            tr!("Make"),
            |s, name, cx| {
                s.update_settings(
                    move |st| st.account_groups = st.account_groups.with_new_group(&name).0,
                    cx,
                );
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(crate) fn ask_rename_group(
        &mut self,
        id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_text(
            tr!("Rename group"),
            tr!("A new name for the group."),
            tr!("Name"),
            tr!("Rename"),
            move |s, name, cx| {
                s.update_settings(
                    move |st| st.account_groups = st.account_groups.renamed(&id, &name),
                    cx,
                );
                cx.notify();
            },
            window,
            cx,
        );
    }

    /// Delete a group after a question; its accounts stay, in no group.
    pub(crate) fn ask_delete_group(&mut self, id: String, cx: &mut Context<Self>) {
        let name = self
            .groups()
            .find(&id)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        self.ask(
            tr!("Delete group {name}?", name = name),
            tr!("Its accounts stay, they are in no group then.").to_owned(),
            tr!("Delete"),
            true,
            move |s, cx| {
                s.update_settings(
                    move |st| st.account_groups = st.account_groups.without_group(&id),
                    cx,
                );
                cx.notify();
            },
            cx,
        );
    }
}
