// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Change the rules and the Focused choices in the settings.

use lang::tr;
use super::*;

impl Shell {
    /// Change the kept rules of the open account, then the page shows them again.
    pub(crate) fn change_local_rules(
        &mut self,
        change: impl FnOnce(&mut Vec<LocalRule>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let account = self.active_id.clone();
        self.update_settings(
            move |st| change(st.local_mail.rules.entry(account).or_default()),
            cx,
        );
        self.reload_rules(cx);
    }

    /// The rule of the editor into the settings: a new one at the end.
    pub(crate) fn save_local_rule(&mut self, rule: Rule, cx: &mut Context<Self>) {
        if let Err(why) = check_local(&rule) {
            self.notice = Some(why);
            return;
        }
        let mut kept = from_rule(&rule);
        if kept.id.is_empty() {
            kept.id = format!("r{:x}", chrono::Utc::now().timestamp_micros());
        }
        let full =
            self.settings.local_mail.rules_of(&self.active_id).len() >= settings::MAX_LOCAL_RULES;
        if full && rule.id.is_empty() {
            self.notice = Some(tr!("That is the most rules one account can have").into());
            return;
        }
        self.change_local_rules(
            move |list| match list.iter_mut().find(|r| r.id == kept.id) {
                Some(r) => *r = kept,
                None => list.push(kept),
            },
            cx,
        );
        if let Some(f) = self.forms.rules.as_mut() {
            f.edit = None;
        }
        self.notice = Some(tr!("Rule saved, it runs on new mail in the Inbox").into());
    }

    /// One place up in the order the rules run.
    pub(crate) fn move_local_rule_up(&mut self, id: String, cx: &mut Context<Self>) {
        self.change_local_rules(
            move |list| {
                if let Some(i) = list.iter().position(|r| r.id == id)
                    && i > 0
                {
                    list.swap(i, i - 1);
                }
            },
            cx,
        );
    }

    /// Settings > Mail: Focused and Other on or off per imap or pop account.
    pub(crate) fn local_focus_rows(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Stateful<gpui::Div>> {
        if !self.settings.mail.focused_inbox {
            return Vec::new();
        }
        let ids: Vec<(String, String)> = self
            .settings
            .accounts
            .iter()
            .filter(|a| self.is_local_account(&a.id))
            .map(|a| (a.id.clone(), a.address.clone()))
            .collect();
        ids.into_iter()
            .enumerate()
            .map(|(i, (id, address))| {
                let on = self.settings.local_mail.focus_on(&id);
                let label = tr!("Focused Inbox for {address}", address = address);
                crate::ui::toggle_row(
                    ("local-focus", i),
                    &label,
                    // the why once, under the first one
                    (i == 0).then_some(tr!("Decided on this computer: lists, newsletters and no-reply senders go to Other, people you know stay in Focused")),
                    on,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.update_settings(
                        move |st| {
                            let off = &mut st.local_mail.focus_off;
                            if on {
                                off.push(id);
                            } else {
                                off.retain(|a| *a != id);
                            }
                        },
                        cx,
                    );
                    this.reload_from_store();
                }))
            })
            .collect()
    }
}
