// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mail tabs on the shell: open, show, close, and the slim strip above the reader.
//! The list of tabs itself is in mail_tabs.rs. Showing a tab goes trough open_message,
//! so the body comes from the cache like for a click in the list.

use lang::tr;
use gpui::{
    Context, Div, InteractiveElement as _, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};

use crate::mail_tabs::{MAX_TABS, Tab};
use crate::state::{Shell, View};
use crate::theme::Palette;

/// a tab is never wider than this, the subject gets a "..."
const TAB_MAX_W: f32 = 200.;
/// width of the fade at a side of the tab strip with more tabs behind it
const EDGE_FADE: f32 = 24.;

impl Shell {
    /// The mail as a tab, none for what can not be a tab: a .pst mail, the archive, the
    /// Outbox and Local drafts, or a mail that is not of the open account.
    fn tab_for(&self, id: &str) -> Option<Tab> {
        if id.starts_with(pstmail::FOLDER_PREFIX)
            || self.in_archive()
            || self.in_pst()
            || self.in_local_box()
        {
            return None;
        }
        let kept = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.message(id).ok().flatten());
        let subject = match kept {
            Some(m) => m.subject,
            // the demo has its mails in the list only
            None if self.demo => self
                .visible_messages()
                .iter()
                .find(|m| m.id == id)?
                .subject
                .clone(),
            None => return None,
        };
        Some(Tab::new(&self.active_id, id, &subject))
    }

    /// "Open in new tab" makes sense for this mail
    pub(crate) fn can_tab(&self, id: &str) -> bool {
        // a row of an other account opens that account first
        self.other_owner(id).is_some() || self.tab_for(id).is_some()
    }

    /// the strip shows: two tabs or more, and the mail view on a normal folder
    pub(crate) fn mail_tabs_on(&self) -> bool {
        self.mail_tabs.shown()
            && self.view == View::Mail
            && !self.in_archive()
            && !self.in_pst()
            && !self.in_local_box()
    }

    /// A normal open: the open tab shows this mail now (like a browser).
    pub(crate) fn tabs_follow(&mut self, id: &str) {
        if !self.mail_tabs.shown() {
            return;
        }
        if let Some(t) = self.tab_for(id) {
            self.mail_tabs.follow(t);
        }
    }

    /// Open the mail in a tab of its own. `keep` stays in the tab that was open, the
    /// open mail when there were no tabs yet.
    pub(crate) fn open_in_new_tab(
        &mut self,
        id: String,
        keep: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let before = self.active_id.clone();
        let id = self.bring_row(id, cx);
        // the tab that stays was of the account before
        let keep = keep.filter(|_| self.active_id == before);
        let Some(new) = self.tab_for(&id) else {
            self.notice = Some(tr!("This mail can not open in a tab").into());
            return;
        };
        let keep = keep.and_then(|k| self.tab_for(&k));
        self.mail_tabs.open_new(keep, new);
        self.selection.clear();
        self.open_message(id, cx);
        cx.notify();
    }

    /// the mail of the tab is still there (a sync can take it away meanwhile)
    fn tab_known(&self, t: &Tab) -> bool {
        self.demo
            || self
                .store
                .lock()
                .ok()
                .and_then(|s| s.message(&t.id).ok().flatten())
                .is_some()
    }

    /// The first tab from `tab` on that has its mail still, the tabs of gone mails
    /// close on the way. The bool says if a tab was closed so.
    fn live_tab(&mut self, tab: Option<Tab>) -> (Option<Tab>, bool) {
        let mut tab = tab;
        let mut dropped = false;
        for _ in 0..=MAX_TABS {
            let Some(t) = tab.take() else {
                return (None, dropped);
            };
            if t.account != self.active_id {
                self.mail_tabs.clear();
                return (None, dropped);
            }
            if self.tab_known(&t) {
                return (Some(t), dropped);
            }
            dropped = true;
            tab = self
                .mail_tabs
                .remove_mails(&t.account, std::slice::from_ref(&t.id));
        }
        (None, dropped)
    }

    /// empty reading pane, like the other paths do when the open mail goes
    fn clear_reader(&mut self, cx: &mut Context<Self>) {
        self.body = None;
        self.drop_rich();
        self.selected_message = None;
        cx.notify();
    }

    /// Show a tab, a mail that is gone meanwhile closes its tab. When no tab is left
    /// to show the reader goes empty, the closed mail does not stay on screen.
    fn show_tab(&mut self, tab: Option<Tab>, cx: &mut Context<Self>) {
        match self.live_tab(tab) {
            (Some(t), _) => {
                self.selection.clear();
                self.open_message(t.id, cx);
                cx.notify();
            }
            (None, true) => self.clear_reader(cx),
            (None, false) => {}
        }
    }

    pub(crate) fn activate_mail_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = self.mail_tabs.activate(i);
        self.show_tab(tab, cx);
    }

    pub(crate) fn close_mail_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = self.mail_tabs.close(i);
        self.show_tab(tab, cx);
        cx.notify();
    }

    pub(crate) fn step_mail_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let tab = self.mail_tabs.step(forward);
        self.show_tab(tab, cx);
    }

    /// Mails deleted or moved away: their tabs close. When no mail is open now, or the
    /// open mail is one of them (a rule run by hand keeps it selected), the tab next to
    /// it shows. No tab to show: the reader goes empty.
    pub(crate) fn tabs_forget(&mut self, account: &str, ids: &[String], cx: &mut Context<Self>) {
        let show = self.mail_tabs.remove_mails(account, ids);
        let open_gone = account == self.active_id
            && self
                .selected_message
                .as_ref()
                .is_some_and(|id| ids.contains(id));
        if self.selected_message.is_none() {
            self.show_tab(show, cx);
        } else if open_gone {
            match self.live_tab(show) {
                (Some(t), _) => {
                    self.selection.clear();
                    self.open_message(t.id, cx);
                    cx.notify();
                }
                (None, _) => self.clear_reader(cx),
            }
        }
    }

    /// The open mail is deleted or moved: with tabs its tab closes and the tab next to
    /// it is the mail to open. None without tabs, then the list says what comes next.
    pub(crate) fn tab_after_remove(&mut self, id: &str) -> Option<String> {
        if !self.mail_tabs.shown() {
            return None;
        }
        let account = self.active_id.clone();
        let next = self.mail_tabs.remove_mails(&account, &[id.to_owned()]);
        // a neighbour that is gone meanwhile is no mail to open
        self.live_tab(next).0.map(|t| t.id)
    }

    /// Ctrl+W and Ctrl+Tab work when the strip is there and no text field has the focus. Not
    /// behind a mail being written, nobody sees which tab goes then.
    pub(crate) fn mail_tab_keys_free(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.mail_tabs_on() && self.list_has_keys() && (window.focused(cx).is_none() || self.focus.is_focused(window))
    }

    /// The slim strip of tabs above the reader, only from two tabs on.
    pub(crate) fn mail_tab_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.mail_tabs_on() {
            return None;
        }
        // no mail open (an other folder): the tabs stay, but none is the open one
        let active = self
            .selected_message
            .is_some()
            .then(|| self.mail_tabs.active_index());
        let mut bar = h_flex()
            .id("mail-tabs")
            .flex_none()
            .w_full()
            .gap_1()
            .px_2()
            .py_1()
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .overflow_x_scroll()
            .track_scroll(&self.mail_tab_scroll);
        // a new or other active tab: scroll it in view, once, so a wheel scroll by
        // hand is not undone on the next frame
        let now = active.map(|a| (a, self.mail_tabs.tabs().len()));
        if now.is_some() && self.mail_tab_seen.get() != now {
            self.mail_tab_seen.set(now);
            if let Some((a, _)) = now {
                self.mail_tab_scroll.scroll_to_item(a);
            }
        }
        for (i, t) in self.mail_tabs.tabs().iter().enumerate() {
            let on = active == Some(i);
            let hover = p.selected;
            let subject = if t.subject.trim().is_empty() {
                tr!("(no subject)").to_owned()
            } else {
                t.subject.clone()
            };
            let tab = h_flex()
                .id(("mail-tab", i))
                .flex_none()
                .h(crate::theme::spx(26.))
                .max_w(crate::theme::spx(TAB_MAX_W))
                .pl_2()
                .pr_0p5()
                .gap_1()
                .items_center()
                .text_xs()
                .cursor_pointer()
                .rounded_md()
                .border_1()
                .border_color(if on { p.accent } else { p.border })
                .bg(if on { p.selected } else { p.raised })
                .text_color(if on { p.text } else { p.muted })
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .tooltip({
                    let full = SharedString::from(subject.clone());
                    move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx)
                    }
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(subject)),
                )
                .child(
                    Button::new(("mail-tab-close", i))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tab_stop(false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_mail_tab(i, cx);
                        })),
                )
                // middle click closes, like in a browser
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_mail_tab(i, cx);
                    }),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate_mail_tab(i, cx);
                    window.focus(&this.focus, cx);
                }));
            bar = bar.child(tab);
        }
        // a soft fade at a side with more tabs behind it
        let (x, max) = (
            f32::from(self.mail_tab_scroll.offset().x),
            f32::from(self.mail_tab_scroll.max_offset().x),
        );
        let fade = |right: bool| {
            let side = if right { p.bg } else { p.bg.opacity(0.) };
            let other = if right { p.bg.opacity(0.) } else { p.bg };
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(EDGE_FADE))
                .map(|d| if right { d.right_0() } else { d.left_0() })
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(other, 0.),
                    gpui::linear_color_stop(side, 1.),
                ))
        };
        // the scroll needs an id, the reader wants a plain div
        Some(
            div()
                .relative()
                .flex_none()
                .w_full()
                .child(bar)
                .when(x < -1., |d| d.child(fade(false)))
                .when(max > 1. && x > -max + 1., |d| d.child(fade(true))),
        )
    }
}
