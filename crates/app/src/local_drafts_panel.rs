// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The panel of the local drafts: "Local drafts  n" in the folder pane opens it, with
//! each draft that only lives on this computer. Open puts it back in a compose (the
//! row stays until a save to the server or Discard), Delete asks first.

use lang::tr;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::local_drafts::LocalDraft;
use crate::outbox_panel::{count_row, empty_row, panel_frame, recipients_text};
use crate::state::Shell;
use crate::theme::Palette;

/// "Saved on this computer 14:05", or with the day when it is not today
pub(crate) fn saved_text(updated: i64, now: chrono::DateTime<chrono::Local>) -> String {
    let Some(at) = chrono::DateTime::from_timestamp(updated, 0) else {
        return tr!("Saved on this computer").to_owned();
    };
    let at = at.with_timezone(&chrono::Local);
    if at.date_naive() == now.date_naive() {
        tr!("Saved on this computer {at}", at = at.format("%H:%M"))
    } else {
        tr!("Saved on this computer {at}", at = at.format_localized(lang::date("%-d %b %H:%M"), lang::locale()))
    }
}

/// what Delete loses: all of it, or only what was changed offline
pub(crate) fn delete_text(shown: &str, on_server: bool) -> String {
    if on_server {
        tr!("\"{shown}\" is deleted from this computer. What you changed offline is lost, the older copy in Drafts stays.", shown = shown)
    } else {
        tr!("\"{shown}\" is deleted from this computer. It was never saved to Drafts, so it is gone for good.", shown = shown)
    }
}

fn subject_of(d: &LocalDraft) -> String {
    let s = d.draft.subject.trim();
    if s.is_empty() { tr!("(no subject)").to_owned() } else { s.to_owned() }
}

impl Shell {
    fn local_draft_row(&self, i: usize, d: &LocalDraft, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (a1, a2, row) = (d.account.clone(), d.account.clone(), d.row);
        let subj = d.draft.subject.clone();
        let open = self.local_draft_is_open(&d.account, d.row, cx);
        let actions = h_flex()
            .gap_1()
            .flex_none()
            .child(
                Button::new(("ld-open", i))
                    .label(tr!("Open"))
                    .small()
                    .tooltip(tr!("Go on with it, it stays here until it is saved to Drafts"))
                    .on_click(cx.listener(move |s, _, _, cx| s.local_draft_open(a1.clone(), row, cx))),
            )
            .child(
                Button::new(("ld-del", i))
                    .icon(IconName::Trash)
                    .small()
                    .ghost()
                    .tooltip(tr!("Delete it from this computer"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.local_draft_delete(a2.clone(), row, subj.clone(), cx)
                    })),
            );
        let when = if open {
            tr!("Open in a compose now").to_owned()
        } else {
            saved_text(d.updated, chrono::Local::now())
        };
        h_flex()
            .gap_2()
            .items_start()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(subject_of(d)))
                    .child(div().truncate().text_sm().text_color(p.muted).child(recipients_text(&d.draft)))
                    .child(div().truncate().text_xs().text_color(p.muted).child(self.account_name(&d.account)))
                    .child(div().truncate().text_xs().text_color(p.muted).child(when)),
            )
            .child(actions)
            .into_any_element()
    }

    /// "Local drafts  n" under the Outbox row, always there so it can be found
    pub(crate) fn local_drafts_folder_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.local.list.len();
        let color = if n == 0 { p.muted } else { p.accent };
        let on = self.selected_folder.as_deref() == Some(crate::accounts::LOCAL_DRAFTS)
            && self.search_results.is_none();
        Some(
            count_row("local-drafts-folder", IconName::Pencil, lang::tr!("Local drafts"), n, color, on, p)
                .on_click(cx.listener(|s, _, _, cx| {
                    s.open_local_box(crate::accounts::LOCAL_DRAFTS, cx)
                }))
                .context_menu({
                    let this = cx.entity().downgrade();
                    move |menu, _, _| {
                        let (a, b) = (this.clone(), this.clone());
                        menu.item(PopupMenuItem::new(lang::tr!("Open")).icon(IconName::FolderOpen).on_click(
                            move |_, _, cx| {
                                let _ = a.update(cx, |s, cx| {
                                    s.open_local_box(crate::accounts::LOCAL_DRAFTS, cx)
                                });
                            },
                        ))
                        .item(
                            PopupMenuItem::new(lang::tr!("Save to Drafts now"))
                                .icon(IconName::Upload)
                                .on_click(move |_, _, cx| {
                                    let _ = b.update(cx, |s, cx| s.local_drafts_upload_all(cx));
                                }),
                        )
                    }
                })
                .into_any_element(),
        )
    }

    pub(crate) fn local_drafts_panel_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.local.panel {
            return None;
        }
        // newest first, the one just written is on top
        let mut order: Vec<&LocalDraft> = self.local.list.iter().collect();
        order.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.row.cmp(&a.row)));
        let mut rows: Vec<AnyElement> =
            order.iter().enumerate().map(|(i, d)| self.local_draft_row(i, d, p, cx)).collect();
        if rows.is_empty() {
            rows.push(empty_row(tr!("No local drafts. A draft lands here when the server can't take it."), p));
        }
        let close = Button::new("ld-close").icon(IconName::Close).small().ghost().on_click(cx.listener(
            |s, _, _, cx| {
                s.local.panel = false;
                cx.notify();
            },
        ));
        Some(panel_frame(
            ("local-drafts-panel", "local-drafts-list"),
            tr!("Local drafts ({n})", n = self.local.list.len()),
            close,
            rows,
            tr!("Encrypted on this computer. They go to Drafts by themselves when the account is online."),
            p,
        ))
    }
    /// Back into a compose, the row stays until a server save or Discard.
    pub(crate) fn local_draft_open(&mut self, account: String, row: i64, cx: &mut Context<Self>) {
        if self.local_draft_is_open(&account, row, cx) {
            self.notice = Some(tr!("This draft is open already").into());
            cx.notify();
            return;
        }
        if self.local_uploading(&account) {
            // else the compose and the upload both make a server draft
            self.notice = Some(tr!("This draft is being saved to Drafts now, open it there in a moment").into());
            cx.notify();
            return;
        }
        let Some(d) = self.local.list.iter().find(|d| d.account == account && d.row == row).cloned()
        else {
            return;
        };
        self.local.panel = false;
        self.local.opening = Some(row);
        self.open_compose_from(d.account, d.kind, Some((d.draft, d.dref)), cx);
        self.local.opening = None;
        cx.notify();
    }

    pub(crate) fn local_draft_delete(&mut self, account: String, row: i64, subject: String, cx: &mut Context<Self>) {
        if self.local_uploading(&account) {
            self.notice = Some(tr!("This draft is being saved to Drafts now, delete it there in a moment").into());
            cx.notify();
            return;
        }
        let shown = if subject.trim().is_empty() { tr!("(no subject)").to_owned() } else { subject };
        let on_server = self.local.list.iter().any(|d| d.account == account && d.row == row && d.dref.is_some());
        // ask, not ask_choice: that one gave Cancel and Keep side by side
        self.ask(
            tr!("Delete this draft?"),
            delete_text(&shown, on_server),
            tr!("Delete"),
            true,
            move |s, cx| {
                if s.local_draft_is_open(&account, row, cx) {
                    s.notice = Some(tr!("This draft is open, close or discard it there").into());
                } else {
                    let old = s.local.list.iter().find(|d| d.account == account && d.row == row);
                    let old = old.map(|d| d.draft.leaving.clone()).unwrap_or_default();
                    s.drop_local_draft(&account, row, cx);
                    s.notice = Some(tr!("Local draft deleted").into());
                    s.erase_leaving(&account, old, cx);
                }
                cx.notify();
            },
            cx,
        );
    }
}


/// --demo-open=local-drafts(-1, -12): made-up drafts kept "offline", panel open.
/// The 12 have long subjects and many people, to see the scroll and the cut off.
impl Shell {
    pub(crate) fn demo_local_drafts(&mut self, n: usize, cx: &mut Context<Self>) {
        const SUBJECTS: [&str; 4] = [
            "Plan for the stand",
            "Re: Quarterly numbers and the budget for next year, with the remarks of the whole team and the open questions from last meeting",
            "",
            "Fwd: Invoice 2026-114",
        ];
        let account = self.active_id.clone();
        let now = chrono::Utc::now().timestamp();
        for i in 0..n {
            let to = if n > 3 && i % 2 == 1 {
                vec!["Ann <ann@example.com>".into(), "bob@example.com".into(), "carl@example.com".into()]
            } else {
                vec!["Ann <ann@example.com>".into()]
            };
            self.local.list.push(crate::local_drafts::LocalDraft {
                account: account.clone(),
                row: i as i64 + 1,
                kind: mail::ComposeKind::New,
                draft: mail::Draft {
                    to,
                    subject: SUBJECTS[i % SUBJECTS.len()].into(),
                    body: "Hi Ann, the first lines of the plan.".into(),
                    ..mail::Draft::default()
                },
                dref: None,
                // one a few days old, the rest from today
                updated: now - if i == 2 { 3 * 86_400 } else { i as i64 * 600 },
                tried: false,
            });
        }
        self.local.panel = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    #[test]
    fn the_time_says_the_day_when_not_today() {
        let now = chrono::Local.with_ymd_and_hms(2026, 3, 10, 15, 0, 0).unwrap();
        let today = chrono::Local.with_ymd_and_hms(2026, 3, 10, 9, 5, 0).unwrap();
        let before = chrono::Local.with_ymd_and_hms(2026, 3, 2, 18, 30, 0).unwrap();
        assert_eq!(saved_text(today.timestamp(), now), "Saved on this computer 09:05");
        assert_eq!(saved_text(before.timestamp(), now), "Saved on this computer 2 Mar 18:30");
    }

    #[test]
    fn delete_says_what_is_lost() {
        assert!(delete_text("Plan", false).contains("gone for good"));
        assert!(delete_text("Plan", true).contains("older copy in Drafts stays"));
    }
}
