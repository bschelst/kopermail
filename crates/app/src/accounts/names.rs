// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The order and the names of the accounts.

use lang::tr;
use super::*;

impl Shell {
    /// Every account id in the order of the settings (up and down): the ones in the
    /// order list first, then the rest as they were added (the first account first).
    /// An unused first account is left out once there are others (only imap or pop,
    /// no microsoft): it showed up as an empty Microsoft 365 account in pickers, the
    /// accounts popup and the mcp list.
    pub(crate) fn ordered_accounts(&self) -> Vec<String> {
        let skip_primary = !self.settings.accounts.is_empty() && self.hidden_account(PRIMARY);
        let all: Vec<String> = std::iter::once(PRIMARY.to_owned())
            .filter(|_| !skip_primary)
            .chain(self.settings.accounts.iter().map(|a| a.id.clone()))
            .collect();
        let mut out: Vec<String> = Vec::new();
        for id in &self.settings.general.account_order {
            if all.contains(id) && !out.contains(id) {
                out.push(id.clone());
            }
        }
        for id in all {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// The name the user gave an account, None: it has none.
    pub(crate) fn custom_label(&self, id: &str) -> Option<String> {
        self.settings
            .general
            .account_labels
            .iter()
            .find(|l| l.account == id)
            .map(|l| l.label.clone())
            .filter(|l| !l.is_empty())
    }

    /// "Rename...": asks a name of your own for the account.
    pub(crate) fn ask_rename_account(
        &mut self,
        id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_text(
            tr!("Rename account"),
            tr!("A name of your own for this account, shown instead of its address."),
            tr!("Name"),
            tr!("Rename"),
            move |s, label, cx| s.set_account_label(id, Some(label), cx),
            window,
            cx,
        );
    }

    /// A name of your own for an account, or None for the address again.
    pub(crate) fn set_account_label(
        &mut self,
        id: String,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let label = label
            .map(|l| settings::clean_account_label(&l))
            .filter(|l| !l.is_empty());
        self.update_settings(
            move |st| {
                let list = &mut st.general.account_labels;
                list.retain(|l| l.account != id);
                if let Some(label) = label {
                    list.push(settings::AccountLabel { account: id, label });
                }
            },
            cx,
        );
        cx.notify();
    }

    /// "Quiet until 21:00" while an account is quiet, None when it is not.
    pub(crate) fn mute_note(&self, id: &str) -> Option<String> {
        let now = chrono::Utc::now().timestamp();
        if !self.settings.general.is_muted(id, now) {
            return None;
        }
        let until = self
            .settings
            .general
            .muted
            .iter()
            .find(|m| m.account == id)
            .map_or(0, |m| m.until);
        if until == 0 {
            return Some(tr!("Quiet for good").into());
        }
        let at = chrono::DateTime::from_timestamp(until, 0)?.with_timezone(&chrono::Local);
        let day = if at.date_naive() == chrono::Local::now().date_naive() {
            String::new()
        } else {
            format!("{} ", at.format_localized(lang::date("%a %-d %b"), lang::locale()))
        };
        Some(tr!("Quiet until {when}", when = format!("{day}{}", at.format("%H:%M"))))
    }

    /// The name of an account for a choice: its address, else its name, else its id.
    pub(crate) fn account_name(&self, id: &str) -> String {
        if let Some(l) = self.custom_label(id) {
            return l;
        }
        if let (true, Some((name, addr))) = (id == self.active_id, &self.account) {
            return if addr.is_empty() {
                name.clone()
            } else {
                addr.clone()
            };
        }
        if let Some(o) = self.others.iter().find(|o| o.id == id) {
            return o.label();
        }
        self.settings
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| {
                // both come with the first sign-in, before it the id was shown
                [&a.address, &a.name]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .map_or_else(|| tr!("New account").to_owned(), Clone::clone)
            })
            .or_else(|| self.primary_fallback(id))
            .unwrap_or_else(|| id.to_owned())
    }

    /// the first account has no row in settings, so never show its id "primary" to the user
    fn primary_fallback(&self, id: &str) -> Option<String> {
        (id == PRIMARY).then(|| {
            self.settings
                .general
                .account
                .clone()
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| tr!("your account").into())
        })
    }

    /// One place up or down in the account order (folder pane, settings).
    pub(crate) fn move_account(&mut self, id: &str, up: bool, cx: &mut Context<Self>) {
        let mut order = self.ordered_accounts();
        let Some(i) = order.iter().position(|a| a == id) else {
            return;
        };
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        let Some(j) = j.filter(|j| *j < order.len()) else {
            return;
        };
        order.swap(i, j);
        self.update_settings(move |s| s.general.account_order = order, cx);
        cx.notify();
    }
}
