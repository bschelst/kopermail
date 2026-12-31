// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The local Outbox: a click on "Outbox (n)" in the status bar shows what waits,
//! with why, and lets you open it again, send it now or delete it. Before there was
//! only the count and no place to see the mails behind it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::outbox::Queued;
use crate::state::Shell;
use crate::theme::Palette;

/// ids of the list rows of the Outbox and Local drafts, the index follows
const OUTBOX_ROW: &str = "::outbox-row:";
const LOCAL_ROW: &str = "::local-row:";

const PANEL_W: f32 = 460.;
const PANEL_MAX_H: f32 = 420.;

/// What a waiting mail is: a refused one waits for you, the rest for the account.
pub(crate) fn status_text(q: &Queued) -> String {
    let later = q.draft.send_at.filter(|&at| at > chrono::Utc::now().timestamp());
    match (&q.refused, q.tries) {
        (Some(why), _) if crate::outbox::maybe_out(why) => format!("Waits for you: {why}"),
        (Some(why), _) => format!("Not sent: {}", crate::outbox::said(why)),
        // before the tries: this one tells why it does not just go again
        (None, _) if q.check => "May have gone out already, Sent is checked before it goes again".to_owned(),
        (None, _) if later.is_some() => format!(
            "Scheduled for {}",
            crate::mailbox_ui::format_local(later.unwrap_or_default())
        ),
        (None, 0) if q.merge => "Waits for its turn in the mail merge".to_owned(),
        (None, 0) => "Waits until the account is online".to_owned(),
        (None, 1) => "Tried once, tries again soon".to_owned(),
        (None, n) => format!("Tried {n} times, tries again soon"),
    }
}

/// The time a mail for later goes, when that is still to come.
pub(crate) fn scheduled_at(q: &Queued, now: i64) -> Option<i64> {
    q.draft.send_at.filter(|&at| at > now)
}

/// A mail back from the outbox with Cancel send: a draft again, without its time.
pub(crate) fn unscheduled(mut d: mail::Draft) -> mail::Draft {
    d.send_at = None;
    d
}

/// who it goes to, short: the first one and how many more
pub(crate) fn to_text(q: &Queued) -> String {
    recipients_text(&q.draft)
}

/// the same for any draft (the local drafts panel uses it too)
pub(crate) fn recipients_text(d: &mail::Draft) -> String {
    let all: Vec<&String> = d.to.iter().chain(&d.cc).chain(&d.bcc).collect();
    match all.split_first() {
        None => crate::list_view::NO_RECIPIENTS.to_owned(),
        Some((first, [])) => (*first).clone(),
        Some((first, rest)) => format!("{first} +{} more", rest.len()),
    }
}

/// the same mail as when the button was drawn, also when others went out since
fn find(list: &[Queued], account: &str, row: Option<i64>, subject: &str) -> Option<usize> {
    list.iter()
        .position(|q| q.account == account && q.row == row && q.draft.subject == subject)
}

impl Shell {
    fn outbox_take(&mut self, account: &str, row: Option<i64>, subject: &str) -> Option<Queued> {
        let q = self.outbox_take_keep_row(account, row, subject)?;
        self.forget_row(&q.account, q.row);
        Some(q)
    }

    /// Out of the list, the row in the cache stays (the caller removes it later).
    fn outbox_take_keep_row(&mut self, account: &str, row: Option<i64>, subject: &str) -> Option<Queued> {
        let i = find(&self.outbox, account, row, subject)?;
        Some(self.outbox.remove(i))
    }

    /// back into a compose to change it, it leaves the Outbox
    fn outbox_open(&mut self, account: String, row: Option<i64>, subject: String, cx: &mut Context<Self>) {
        if let Some(q) = self.outbox_take_keep_row(&account, row, &subject) {
            self.outbox_panel = false;
            let q = q.taken_back();
            if q.draft.maybe_sent.is_some() {
                self.notice = Some("This mail may have gone out already, Sent is checked first when you send it".into());
            }
            self.reopen_from_outbox(q.account, q.row, (q.kind, q.draft, q.dref), cx);
        }
        cx.notify();
    }

    /// Cancel send on a mail for later: out of the Outbox, back in a compose as a draft
    /// without its time, so it does not go by itself any more
    fn outbox_cancel_send(&mut self, account: String, row: Option<i64>, subject: String, cx: &mut Context<Self>) {
        if let Some(q) = self.outbox_take_keep_row(&account, row, &subject) {
            self.outbox_panel = false;
            let q = q.taken_back();
            self.notice = Some(if q.draft.maybe_sent.is_some() {
                "The mail is a draft again, but an earlier try may have gone out already".into()
            } else {
                "Send cancelled, the mail is a draft again".into()
            });
            self.reopen_from_outbox(q.account, q.row, (q.kind, unscheduled(q.draft), q.dref), cx);
        }
        cx.notify();
    }

    fn outbox_delete(&mut self, account: String, row: Option<i64>, subject: String, cx: &mut Context<Self>) {
        let shown = if subject.trim().is_empty() { "(no subject)".to_owned() } else { subject.clone() };
        // ask, not ask_choice: that one gave Cancel and Keep side by side
        self.ask(
            "Delete this mail?",
            format!("\"{shown}\" is deleted from the Local outbox and is not sent."),
            "Delete",
            true,
            move |s, cx| {
                if let Some(q) = s.outbox_take(&account, row, &subject) {
                    s.notice = Some("Mail deleted from the Local outbox".into());
                    s.erase_leaving(&account, q.draft.leaving, cx);
                    if s.outbox.is_empty() {
                        s.outbox_panel = false;
                    }
                    cx.notify();
                }
            },
            cx,
        );
    }

    fn outbox_send_now(&mut self, account: String, row: Option<i64>, subject: String, cx: &mut Context<Self>) {
        // Send now on a mail for later: its time is dropped, it goes like any other. One of a
        // mail merge does not wait for its turn
        if let Some(i) = find(&self.outbox, &account, row, &subject)
            && (self.outbox[i].draft.send_at.is_some() || self.outbox[i].merge)
        {
            let mut q = self.outbox.remove(i);
            q.draft.send_at = None;
            let merge = std::mem::take(&mut q.merge);
            if let Err(e) = self.save_row(&mut q) {
                tracing::warn!("outbox: row of a mail of {account} not updated: {e:#}");
                // still a merge mail on disk, so it could go a second time after a restart
                if merge {
                    q.merge = true;
                    self.outbox.insert(i, q);
                    self.notice = Some("The Local outbox can not be saved, the mail keeps waiting".into());
                    cx.notify();
                    return;
                }
            }
            self.outbox.insert(i, q);
        }
        if self.ready_handle(&account).is_none() {
            self.notice = Some(format!(
                "{} is not online yet, the mail goes as soon as it is",
                self.account_name(&account)
            ));
            cx.notify();
            return;
        }
        self.flush_outbox_for(&account, cx);
    }

    fn outbox_row(&self, i: usize, q: &Queued, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let subject = if q.draft.subject.trim().is_empty() {
            "(no subject)".to_owned()
        } else {
            q.draft.subject.clone()
        };
        let (acct, row, subj) = (q.account.clone(), q.row, q.draft.subject.clone());
        let (a2, s2) = (acct.clone(), subj.clone());
        let (a3, s3) = (acct.clone(), subj.clone());
        let (a4, s4) = (acct.clone(), subj.clone());
        let refused = q.refused.is_some();
        let later = scheduled_at(q, chrono::Utc::now().timestamp());
        let actions = h_flex()
            .gap_1()
            .child(
                Button::new(("ob-open", i))
                    .label("Open")
                    .small()
                    .tooltip("Open it again to change it, it leaves the Local outbox")
                    .on_click(cx.listener(move |s, _, _, cx| s.outbox_open(acct.clone(), row, subj.clone(), cx))),
            )
            .when_some(later.filter(|_| !refused), |d, at| {
                d.child(
                    Button::new(("ob-cancel", i))
                        .label("Cancel send")
                        .small()
                        .tooltip(format!(
                            "Scheduled for {}. Cancel: it goes back to a compose as a draft, without the time",
                            crate::mailbox_ui::format_local(at)
                        ))
                        .on_click(cx.listener(move |s, _, _, cx| s.outbox_cancel_send(a4.clone(), row, s4.clone(), cx))),
                )
            })
            .when(!refused, |d| {
                d.child(
                    Button::new(("ob-send", i))
                        .label("Send now")
                        .small()
                        .on_click(cx.listener(move |s, _, _, cx| s.outbox_send_now(a3.clone(), row, s3.clone(), cx))),
                )
            })
            .child(
                Button::new(("ob-del", i))
                    .icon(IconName::Trash)
                    .small()
                    .ghost()
                    .tooltip("Delete, it is not sent")
                    .on_click(cx.listener(move |s, _, _, cx| s.outbox_delete(a2.clone(), row, s2.clone(), cx))),
            );
        v_flex()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(subject))
                            .child(div().truncate().text_sm().text_color(p.muted).child(to_text(q)))
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(self.account_name(&q.account)),
                            ),
                    )
                    .child(actions),
            )
            // the reason may be long: it wraps, it is the thing you need to read
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(if refused { p.danger } else { p.muted })
                    // a clock in front of a mail for later, so it is not taken for a stuck one
                    .when(later.is_some() && !refused, |d| d.child(IconName::Clock))
                    .child(div().flex_1().min_w_0().child(status_text(q))),
            )
            .into_any_element()
    }

    /// The Outbox or Local drafts is the shown folder.
    pub(crate) fn in_local_box(&self) -> bool {
        matches!(
            self.selected_folder.as_deref(),
            Some(crate::accounts::OUTBOX | crate::accounts::LOCAL_DRAFTS)
        )
    }

    /// The rows of the Outbox or Local drafts for the mail list. Their ids point back in
    /// the lists here, a click opens the mail again in a mail window.
    pub(crate) fn local_box_rows(&self) -> Vec<outlook_core::MessageSummary> {
        let now = chrono::Utc::now().timestamp();
        let row = |id: String, d: &mail::Draft, preview: String, at: i64| {
            let to = recipients_text(d);
            outlook_core::MessageSummary {
                id,
                folder_id: self.selected_folder.clone().unwrap_or_default(),
                subject: d.subject.clone(),
                from: to.clone(),
                to,
                preview,
                received: at,
                is_read: true,
                is_draft: true,
                ..Default::default()
            }
        };
        match self.selected_folder.as_deref() {
            Some(crate::accounts::OUTBOX) => self
                .outbox
                .iter()
                .enumerate()
                .map(|(i, q)| row(format!("{OUTBOX_ROW}{i}"), &q.draft, status_text(q), now))
                .collect(),
            Some(crate::accounts::LOCAL_DRAFTS) => self
                .local
                .list
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let why = format!("Only on this computer, {}", self.account_name(&d.account));
                    row(format!("{LOCAL_ROW}{i}"), &d.draft, why, d.updated)
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// A click on a row of the Outbox or Local drafts: true when it was one.
    pub(crate) fn open_local_box_row(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if let Some(i) = id.strip_prefix(OUTBOX_ROW).and_then(|n| n.parse::<usize>().ok()) {
            if let Some(q) = self.outbox.get(i) {
                let (a, r, s) = (q.account.clone(), q.row, q.draft.subject.clone());
                self.outbox_open(a, r, s, cx);
                self.reload_from_store();
            }
            return true;
        }
        if let Some(i) = id.strip_prefix(LOCAL_ROW).and_then(|n| n.parse::<usize>().ok()) {
            if let Some(d) = self.local.list.get(i) {
                let (a, r) = (d.account.clone(), d.row);
                self.local_draft_open(a, r, cx);
            }
            return true;
        }
        false
    }

    /// the folder row: opens it in the list like any folder, the reading pane empty
    pub(crate) fn open_local_box(&mut self, which: &'static str, cx: &mut Context<Self>) {
        self.outbox_panel = false;
        self.local.panel = false;
        self.select_folder(which.to_owned());
        cx.notify();
    }

    /// "Local outbox  n" under On this computer, always there (also empty, with 0) so it can be found
    pub(crate) fn outbox_folder_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let refused = self.outbox_refused() > 0;
        let color = if refused {
            p.danger
        } else if self.outbox.is_empty() {
            p.muted
        } else {
            p.accent
        };
        let on = self.selected_folder.as_deref() == Some(crate::accounts::OUTBOX)
            && self.search_results.is_none();
        let this = cx.entity().downgrade();
        Some(
            count_row("outbox-folder", IconName::Send, "Local outbox", self.outbox.len(), color, on, p)
                .on_click(cx.listener(|s, _, _, cx| s.open_local_box(crate::accounts::OUTBOX, cx)))
                .context_menu(move |menu, _, _| {
                    let (a, b) = (this.clone(), this.clone());
                    menu.item(PopupMenuItem::new("Open").icon(IconName::FolderOpen).on_click(
                        move |_, _, cx| {
                            let _ = a.update(cx, |s, cx| s.open_local_box(crate::accounts::OUTBOX, cx));
                        },
                    ))
                    .item(PopupMenuItem::new("Send now").icon(IconName::Send).on_click(
                        move |_, _, cx| {
                            let _ = b.update(cx, |s, cx| s.outbox_send_all(cx));
                        },
                    ))
                })
                .into_any_element(),
        )
    }

    /// "Send now" on the Local outbox: every account with waiting mail that is online
    /// sends it, the others are named
    pub(crate) fn outbox_send_all(&mut self, cx: &mut Context<Self>) {
        let mut accounts: Vec<String> = self.outbox.iter().map(|q| q.account.clone()).collect();
        accounts.sort();
        accounts.dedup();
        if accounts.is_empty() {
            self.notice = Some("Nothing waits in the Local outbox".into());
            cx.notify();
            return;
        }
        let offline: Vec<String> = accounts
            .iter()
            .filter(|a| self.ready_handle(a).is_none())
            .map(|a| self.account_name(a))
            .collect();
        for a in &accounts {
            self.flush_outbox_for(a, cx);
        }
        self.notice = Some(if offline.is_empty() {
            "Sending the mail of the Local outbox".into()
        } else {
            format!("Sending what can go; not online yet: {}", offline.join(", "))
        });
        cx.notify();
    }

    /// "Save to Drafts now" on Local drafts: every account that is online takes its own
    pub(crate) fn local_drafts_upload_all(&mut self, cx: &mut Context<Self>) {
        let mut accounts: Vec<String> = self.local.list.iter().map(|d| d.account.clone()).collect();
        accounts.sort();
        accounts.dedup();
        if accounts.is_empty() {
            self.notice = Some("There are no local drafts".into());
            cx.notify();
            return;
        }
        let offline: Vec<String> = accounts
            .iter()
            .filter(|a| self.ready_handle(a).is_none())
            .map(|a| self.account_name(a))
            .collect();
        for a in &accounts {
            self.upload_local_drafts_for(a, cx);
        }
        let all_encrypted = self.local.list.iter().all(|d| d.draft.encrypts());
        self.notice = Some(if all_encrypted {
            "Mails with Encrypt on stay on this computer until you send them".into()
        } else if offline.is_empty() {
            "Saving the local drafts to Drafts on the server".into()
        } else {
            format!("Saving what can go; not online yet: {}", offline.join(", "))
        });
        cx.notify();
    }

    /// above the status bar on the right, under the count it opened from
    pub(crate) fn outbox_panel_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.outbox_panel {
            return None;
        }
        let mut rows: Vec<AnyElement> =
            self.outbox.iter().enumerate().map(|(i, q)| self.outbox_row(i, q, p, cx)).collect();
        if rows.is_empty() {
            rows.push(empty_row("Nothing waits to be sent.", p));
        }
        let close = Button::new("ob-close")
            .icon(IconName::Close)
            .small()
            .ghost()
            .on_click(cx.listener(|s, _, _, cx| {
                s.outbox_panel = false;
                cx.notify();
            }));
        Some(panel_frame(
            ("outbox-panel", "outbox-list"),
            format!("Local outbox ({})", self.outbox.len()),
            close,
            rows,
            "Kept on this computer. A waiting mail goes out by itself when its account is online.",
            p,
        ))
    }
}

/// A row in the folder pane for mail that only lives here: icon, name, count.
pub(crate) fn count_row(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    n: usize,
    count_color: gpui::Hsla,
    selected: bool,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let hover = p.raised;
    // the same inset and look as the favorite rows above it
    h_flex()
        .id(id)
        .pl(px(24.))
        .pr_4()
        .py_0p5()
        .gap_2()
        .items_center()
        .cursor_pointer()
        .map(|d| crate::views::folder_pick::row_look(d, selected, p))
        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
        .child(div().text_color(p.muted).child(icon))
        .child(div().flex_1().child(label))
        // also 0, so you see it is empty
        .child(div().text_sm().text_color(count_color).child(n.to_string()))
}

/// the one line of a panel with nothing in it
pub(crate) fn empty_row(text: &'static str, p: &Palette) -> AnyElement {
    div().px_3().py_3().text_sm().text_color(p.muted).child(text).into_any_element()
}

/// The panel over the status bar on the right: a head with close, the rows that
/// scroll, a line under them.
pub(crate) fn panel_frame(
    ids: (&'static str, &'static str),
    title: String,
    close: Button,
    rows: Vec<AnyElement>,
    footer: &'static str,
    p: &Palette,
) -> AnyElement {
    let head = h_flex()
        .items_center()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(p.border)
        .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
        .child(close);
    div()
        .absolute()
        .right(px(12.))
        .bottom(px(34.))
        .w(crate::theme::spx(PANEL_W))
        .child(
            v_flex()
                .id(ids.0)
                .occlude()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .shadow_lg()
                .child(head)
                .child(
                    // a scrollbar and a line above the footer: the half row at the bottom
                    // alone did not tell there was more
                    div()
                        .id(ids.1)
                        .max_h(px(PANEL_MAX_H))
                        .overflow_y_scrollbar()
                        .children(rows),
                )
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(p.border)
                        .text_xs()
                        .text_color(p.muted)
                        .child(footer),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(to: &[&str], tries: u32, refused: Option<&str>) -> Queued {
        Queued {
            account: "a".into(),
            kind: mail::ComposeKind::New,
            draft: mail::Draft {
                to: to.iter().map(|s| s.to_string()).collect(),
                subject: "Hi".into(),
                ..Default::default()
            },
            dref: None,
            row: Some(1),
            tries,
            check: false,
            refused: refused.map(str::to_owned),
            merge: false,
        }
    }

    #[test]
    fn status_and_recipients_say_what_waits() {
        assert_eq!(status_text(&q(&[], 0, None)), "Waits until the account is online");
        assert_eq!(status_text(&q(&[], 3, None)), "Tried 3 times, tries again soon");
        assert_eq!(status_text(&q(&[], 0, Some("mailbox full"))), "Not sent: mailbox full");
        // a mail for later says when it goes, not that it waits for the account
        let mut later = q(&[], 0, None);
        later.draft.send_at = Some(chrono::Utc::now().timestamp() + 3600);
        assert!(status_text(&later).starts_with("Scheduled for "));
        // its time passed (offline then): the normal text again
        later.draft.send_at = Some(chrono::Utc::now().timestamp() - 60);
        assert_eq!(status_text(&later), "Waits until the account is online");
        let mut unsure = q(&[], 1, None);
        unsure.check = true;
        assert!(status_text(&unsure).starts_with("May have gone out already"));
        assert_eq!(to_text(&q(&[], 0, None)), "(no recipients)");
        assert_eq!(to_text(&q(&["x@example.com"], 0, None)), "x@example.com");
        assert_eq!(to_text(&q(&["x@example.com", "y@example.com"], 0, None)), "x@example.com +1 more");
    }

    #[test]
    fn cancel_send_is_for_a_mail_still_to_go() {
        let now = 1_000_000;
        let mut m = q(&[], 0, None);
        assert_eq!(scheduled_at(&m, now), None);
        m.draft.send_at = Some(now + 60);
        assert_eq!(scheduled_at(&m, now), Some(now + 60));
        m.draft.send_at = Some(now - 1);
        assert_eq!(scheduled_at(&m, now), None);
        m.draft.send_at = Some(now + 60);
        let d = unscheduled(m.draft.clone());
        assert_eq!(d.send_at, None);
        assert_eq!(d.subject, "Hi");
    }

    #[test]
    fn the_same_mail_is_found_after_others_went() {
        let list = vec![q(&[], 0, None)];
        assert_eq!(find(&list, "a", Some(1), "Hi"), Some(0));
        assert_eq!(find(&list, "a", Some(2), "Hi"), None);
        assert_eq!(find(&list, "b", Some(1), "Hi"), None);
    }
}
