// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The panel of "N changes waiting": each waiting change on its own line, what it is,
//! the mail, the account, when it was made and why it failed, with Retry and Drop.

use lang::{tr, trn};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use store::PendingRow;

use crate::state::Shell;
use crate::theme::Palette;

/// rows shown, the rest is "and N more" (the list scrolls too)
pub(crate) const MAX_ROWS: usize = 8;
const PANEL_W: f32 = 440.;
const LIST_MAX_H: f32 = 360.;
/// the error on the row, all of it in the tooltip
const ERR_SHORT: usize = 60;

/// One waiting change as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowView {
    pub id: i64,
    pub account: String,
    pub title: String,
    pub detail: String,
    /// the whole last error, for the tooltip
    pub error: Option<String>,
}

/// What the change does, in words a person uses.
pub(crate) fn what_text(label: &str) -> &str {
    match label {
        "Mark read" => tr!("Mark as read"),
        "Mark unread" => tr!("Mark as unread"),
        "Archive" => tr!("Move to Archive"),
        "Categories" => tr!("Set categories"),
        "Flag" => tr!("Flag"),
        "Unflag" => tr!("Unflag"),
        "To Focused" => tr!("Move to Focused"),
        "To Other" => tr!("Move to Other"),
        "Move to Junk" => tr!("Move to Junk"),
        "Delete" => tr!("Delete"),
        "Move" => tr!("Move"),
        "Delete permanently" => tr!("Delete permanently"),
        other => other,
    }
}

/// The two lines of a row: "Mark as read · subject" and "account · 10:31 · tried 2
/// times: no answer". `when` is the time already in text.
pub(crate) fn row_text(
    label: &str,
    subject: Option<&str>,
    account: &str,
    when: &str,
    attempts: u32,
    error: Option<&str>,
) -> (String, String) {
    let subject = subject.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(tr!("a mail"));
    let title = format!("{} · {subject}", what_text(label));
    let failure = error.map(str::trim).filter(|e| !e.is_empty()).map(|e| {
        let first = e.lines().next().unwrap_or(e);
        let mut short: String = first.chars().take(ERR_SHORT).collect();
        if first.chars().count() > ERR_SHORT || e.lines().count() > 1 {
            short.push('…');
        }
        match attempts {
            0 => tr!("failed: {short}", short = short),
            n => trn!(n as usize, "failed {n} time: {short}", "failed {n} times: {short}", short = short),
        }
    });
    let detail = [Some(account.trim().to_owned()), Some(when.trim().to_owned()), failure]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    (title, detail)
}

/// The label in the status bar: a calm count, or what failed when the account is
/// online and the changes still wait.
pub(crate) fn bar_label(n: usize, failed: usize, online: bool) -> (String, bool) {
    if failed > 0 && online {
        return (trn!(failed, "{n} change failed, see why", "{n} changes failed, see why"), true);
    }
    (super::pending_bar::count_label(n), false)
}

fn when_text(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .filter(|_| unix > 0)
        .map(|t| t.with_timezone(&chrono::Local).format_localized(lang::date("%-d %b %H:%M"), lang::locale()).to_string())
        .unwrap_or_default()
}

impl Shell {
    /// The rows of the panel, the subject looked up in the store of each account.
    pub(crate) fn pending_views(&self) -> Vec<RowView> {
        self.pending_ops
            .iter()
            .map(|r: &PendingRow| {
                let label = r.op().map(|o| o.label()).unwrap_or(tr!("Unknown change"));
                let subject = self
                    .store_of(&r.account)
                    .and_then(|st| st.lock().ok().and_then(|s| s.message(&r.target).ok().flatten()))
                    .map(|m| m.subject);
                let (title, detail) = row_text(
                    label,
                    subject.as_deref(),
                    &self.account_name(&r.account),
                    &when_text(r.created),
                    r.attempts,
                    r.last_error.as_deref(),
                );
                RowView {
                    id: r.id,
                    account: r.account.clone(),
                    title,
                    detail,
                    error: r.last_error.clone(),
                }
            })
            .collect()
    }

    /// Drop one waiting change: the server never gets it, the mail shows as the
    /// server has it after the next sync.
    pub(crate) fn drop_pending_row(&mut self, account: &str, id: i64, cx: &mut Context<Self>) {
        if self.pending_replaying.iter().any(|a| a == account) {
            self.notice = Some(tr!("These changes are being sent right now, try again in a moment").into());
            return;
        }
        if let Some(st) = self.store_of(account)
            && let Ok(mut s) = st.lock()
        {
            let mails = crate::search_gone::waiting_removals(&s, account, Some(id));
            let thrown = s.pending_remove(id).unwrap_or(false);
            drop(s);
            if thrown {
                self.hits_back(account, &mails, cx);
            }
        }
        self.refresh_pending();
        if self.ready_handle(account).is_some() {
            self.resync_account(account, cx);
        }
        cx.notify();
    }
}

/// The panel content, built by the popover each time it draws.
pub(crate) fn panel(
    rows: &[RowView],
    shell: &WeakEntity<Shell>,
    p: &Palette,
) -> gpui::Div {
    let mut list = v_flex().id("pending-list").max_h(px(LIST_MAX_H)).overflow_y_scroll();
    for (i, r) in rows.iter().take(MAX_ROWS).enumerate() {
        let (retry, drop) = (shell.clone(), shell.clone());
        let (acc_r, acc_d, id) = (r.account.clone(), r.account.clone(), r.id);
        let err = r.error.clone();
        list = list.child(
            h_flex()
                .id(("pending-row", i))
                .gap_2()
                .py_1p5()
                .border_b_1()
                .border_color(p.border)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        // wraps on two lines iso cut off, a long subject or reason stays readable
                        .child(div().line_clamp(2).text_ellipsis().text_sm().child(SharedString::from(r.title.clone())))
                        .child(
                            div()
                                .id(("pending-detail", i))
                                .line_clamp(3)
                                .text_ellipsis()
                                .text_xs()
                                .text_color(if err.is_some() { p.warning_text() } else { p.muted })
                                .child(SharedString::from(r.detail.clone()))
                                .when_some(err, |d, e| {
                                    let e = SharedString::from(e);
                                    d.tooltip(move |window, cx| Tooltip::new(e.clone()).build(window, cx))
                                }),
                        ),
                )
                .child(
                    Button::new(("pending-retry", i))
                        .label(tr!("Retry"))
                        .xsmall()
                        .outline()
                        .tooltip(tr!("Send the waiting changes of this account now"))
                        .on_click(move |_, _, cx| {
                            let a = acc_r.clone();
                            let _ = retry.update(cx, |s, cx| {
                                s.replay_pending(&a, cx);
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(("pending-drop", i))
                        .label(tr!("Drop"))
                        .xsmall()
                        .outline()
                        .tooltip(tr!("Do not send this change, the mail stays as the server has it"))
                        .on_click(move |_, _, cx| {
                            let a = acc_d.clone();
                            let _ = drop.update(cx, |s, cx| s.drop_pending_row(&a, id, cx));
                        }),
                ),
        );
    }
    let more = rows.len().saturating_sub(MAX_ROWS);
    let (all, none) = (shell.clone(), shell.clone());
    v_flex()
        .w(crate::theme::spx(PANEL_W))
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(super::pending_bar::count_label(rows.len()))),
        )
        .child(div().text_xs().text_color(p.muted).child(
            tr!("Made while the account was not online. They go to the server when it is."),
        ))
        .child(list)
        .when(more > 0, |d| {
            d.child(div().text_xs().text_color(p.muted).child(format!("and {more} more")))
        })
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("pending-drop-all")
                        .label(tr!("Drop all…"))
                        .xsmall()
                        .outline()
                        .on_click(move |_, _, cx| {
                            let _ = none.update(cx, |s, cx| s.ask_discard_pending(cx));
                        }),
                )
                .child(
                    Button::new("pending-retry-all")
                        .label(tr!("Try all again now"))
                        .xsmall()
                        .primary()
                        .on_click(move |_, _, cx| {
                            let _ = all.update(cx, |s, cx| {
                                s.retry_pending(cx);
                                cx.notify();
                            });
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_names_the_change_the_mail_and_the_account() {
        let (t, d) = row_text("Mark read", Some("Planning for next sprint"), "Work", "3 Dec 10:31", 0, None);
        assert_eq!(t, "Mark as read · Planning for next sprint");
        assert_eq!(d, "Work · 3 Dec 10:31");
    }

    #[test]
    fn no_subject_is_a_mail_and_a_failure_says_why_short() {
        let long = "no answer within 30 s from the server, the connection was reset by the other side";
        let (t, d) = row_text("Archive", None, "Work", "", 2, Some(long));
        assert_eq!(t, "Move to Archive · a mail");
        assert!(d.starts_with("Work · failed 2 times: no answer within 30 s"), "{d}");
        assert!(d.ends_with('…'), "{d}");
        let (_, d) = row_text("Delete", Some(" "), "", "", 1, Some("refused"));
        assert_eq!(d, "failed 1 time: refused");
        let (_, d) = row_text("Flag", None, "", "", 0, Some("timed out"));
        assert_eq!(d, "failed: timed out");
    }

    #[test]
    fn the_bar_says_failed_only_when_online() {
        assert_eq!(bar_label(3, 1, true), ("1 change failed, see why".into(), true));
        assert_eq!(bar_label(3, 1, false), ("3 changes waiting".into(), false));
        assert_eq!(bar_label(1, 0, true), ("1 change waiting".into(), false));
        assert_eq!(bar_label(3, 2, true).0, "2 changes failed, see why");
    }
}
