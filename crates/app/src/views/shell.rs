// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

mod bars;
mod account;
mod page;
mod page_keys;

pub(crate) use bars::{is_problem, logo};
use account::{BigAvatar, account_menu};
pub(crate) use account::account_page;

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Context, Div, IntoElement, ParentElement, Render, Styled, Window, actions,
    div, prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::{ComposeKind, MoveTarget};
use outlook_core::SessionState;
use settings::{Pane, ReadingPane};

use crate::state::{Shell, View};
use crate::views::key_pane::KeyPane;
use crate::sync::SyncStatus;
use crate::theme::{self, Palette};

actions!(
    mail,
    [
        NewMail,
        Reply,
        ReplyAll,
        Forward,
        Delete,
        DeletePermanently,
        ToggleRead,
        MarkUnread,
        MoveToFolder,
        RowMenu,
        ToggleFlag,
        Archive,
        NextMessage,
        PrevMessage,
        PickNext,
        PickPrev,
        SyncNow,
        FindInMail,
        FocusSearch,
        QuickJump,
        CopyMailText,
        SelectAllMailText,
        PrintMail,
        Module1,
        Module2,
        Module3,
        Module4,
        Module5,
        Module6,
        Module7,
        ShowShortcuts,
        GroupAll,
        GroupNext,
        GroupPrev,
        Group1,
        Group2,
        Group3,
        Group4,
        Group5,
        CloseMailTab,
        NextMailTab,
        PrevMailTab
    ]
);

const CONTEXT: &str = "Mail";

impl Shell {
    /// Ctrl+number: the module at that place of the rail
    fn go_module_nr(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = super::rail::MODULES.get(i) {
            self.go_module(*v, window, cx);
        }
    }

    /// The row of the open mail. A older mail of a folded conversation has none, that is
    /// the row of its conversation (the arrows jumped to the first mail of the folder).
    pub(crate) fn open_row(&self) -> Option<usize> {
        crate::list_view::row_of_open(
            self.visible_messages(),
            &self.thread,
            self.selected_message.as_deref()?,
        )
    }

    /// There is a mail before (-1) or after (1) the open one in the list.
    pub(crate) fn can_step(&self, delta: isize) -> bool {
        let list = self.visible_messages();
        self.open_row()
            .and_then(|i| i.checked_add_signed(delta))
            .is_some_and(|j| j < list.len())
    }

    pub(crate) fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let list = self.visible_messages();
        if list.is_empty() {
            return;
        }
        let next = match self.open_row() {
            Some(i) => i.saturating_add_signed(delta).min(list.len() - 1),
            None => 0,
        };
        let id = list[next].id.clone();
        // the picked mails go, like with a click: Delete would take those and not the
        // mail that is open now
        self.selection.clear();
        self.open_message(id, cx);
        self.reveal_in_list(next);
        cx.notify();
    }

    /// PgDn, PgUp, Home and End with the focus on the list: the mail a page further
    /// (or the first, the last) opens, like up and down do one at a time.
    pub(crate) fn list_page_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(delta) = self.list_key_delta(key) else {
            return false;
        };
        self.step(delta, cx);
        true
    }

    /// How far a page key goes in the list, None: not a page key or no mails
    fn list_key_delta(&self, key: &str) -> Option<isize> {
        let len = self.visible_messages().len() as isize;
        match key {
            _ if len == 0 => None,
            "pagedown" => Some(self.list_page_rows()),
            "pageup" => Some(-self.list_page_rows()),
            "home" => Some(-len),
            "end" => Some(len),
            _ => None,
        }
    }

    /// The list can take Shift with a arrow or page key: it is on screen, and no text
    /// field, conversation or side panel has the keys
    fn can_pick_by_key(&self, window: &Window, cx: &gpui::App) -> bool {
        !self.thread_has_keys() && self.can_unpick_by_key(window, cx)
    }

    /// The same for Escape, that one also when the arrows are of the conversation: the
    /// check box of a row works then too
    fn can_unpick_by_key(&self, window: &Window, cx: &gpui::App) -> bool {
        self.view == crate::state::View::Mail
            && self.compose_active.is_none()
            && !(self.bell_panel || self.outbox_panel || self.local.panel)
            && self.meeting_panel.is_none()
            && self.invite_popup.cards.is_empty()
            && self.key_pane != crate::views::key_pane::KeyPane::Ai
            && (window.focused(cx).is_none() || self.focus.is_focused(window))
    }

    /// Shift with up or down: the mails from the open one to there are picked, the open
    /// one stays open. Back the other way makes it less again, like outlook
    pub(crate) fn pick_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let list = self.visible_messages();
        let shown = self.shown_rows();
        let ids: Vec<&str> = shown.iter().map(|i| list[*i].id.as_str()).collect();
        if ids.is_empty() {
            return;
        }
        // the open mail has no row (a search, a filter, its group is closed): nothing to
        // start from
        let row = self.open_row().and_then(|r| shown.iter().position(|i| *i == r));
        let from = match (row, &self.selected_message) {
            (Some(row), _) => row,
            (None, None) => 0,
            (None, Some(_)) => return,
        };
        let end = crate::list_view::pick_end_row(&ids, from, self.pick_end.as_deref(), &self.selection);
        let (to, rows) = crate::list_view::pick_rows(from, end, delta, ids.len());
        // one row is no selection, the actions take the open mail then
        let picked = match to == from {
            true => Default::default(),
            false => ids[rows].iter().map(|id| id.to_string()).collect(),
        };
        let (last, last_row) = (ids[to].to_owned(), shown[to]);
        self.selection = picked;
        self.pick_end = Some(last);
        (self.keys_on_list, self.keys_on_thread) = (true, false);
        self.reveal_in_list(last_row);
        cx.notify();
    }

    fn pick_by_key(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        if self.can_pick_by_key(window, cx) {
            self.pick_step(delta, cx);
        } else {
            cx.propagate();
        }
    }

    /// Shift with PgUp, PgDn, Home or End, the same as `pick_step`
    fn pick_page_key(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) -> bool {
        // after a click in the mail the page keys are of the mail
        let on_list = self.keys_on_list || !self.mail_in_view();
        if !on_list || !self.can_pick_by_key(window, cx) {
            return false;
        }
        let Some(delta) = self.list_key_delta(key) else {
            return false;
        };
        self.pick_step(delta, cx);
        true
    }

    /// How many rows the list shows now, one less so the last one stays in sight.
    /// Group heads (Today, Yesterday) count too, near enough for a page.
    fn list_page_rows(&self) -> isize {
        let st = &self.list_state;
        let bottom = st.viewport_bounds().bottom();
        let mut ix = st.logical_scroll_top().item_ix;
        let mut seen: isize = 0;
        while seen < 500 {
            match st.bounds_for_item(ix) {
                Some(b) if b.top() < bottom => {
                    seen += 1;
                    ix += 1;
                }
                _ => break,
            }
        }
        // nothing laid out yet: a usual page
        if seen == 0 { 8 } else { (seen - 1).max(1) }
    }

    fn reply_kind(&self, make: fn(String) -> ComposeKind) -> Option<ComposeKind> {
        if self.draft_selected() {
            return None;
        }
        self.selected_message.clone().map(make)
    }

    /// The open mail is a draft: you go on writing it and don't answer it.
    pub(crate) fn draft_selected(&self) -> bool {
        self.selected().is_some_and(|m| m.is_draft)
    }

    /// Folder pane visible in the mail view. A narrow window hides it by itself, else
    /// the reader kept only a strip of ~70 px at 800 px (header words broken in two).
    pub(crate) fn folders_shown(&self) -> bool {
        if narrow_window() {
            self.folders_open_narrow
        } else {
            self.settings.appearance.folder_pane
        }
    }

    /// The hamburger: in a narrow window it opens the pane only for now, the setting
    /// for the normal width stays as it is.
    pub(crate) fn toggle_folders(&mut self, cx: &mut Context<Self>) {
        if narrow_window() {
            self.folders_open_narrow = !self.folders_open_narrow;
        } else {
            self.update_settings(|s| s.appearance.folder_pane = !s.appearance.folder_pane, cx);
        }
    }

    /// The mail next to the list stays readable, a wide list from the settings gives way.
    fn reader_least(&self) -> gpui::Pixels {
        px(reader_least(self.split_w.get(), crate::theme::text_scale()))
    }

    fn mail_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        // a mail being written takes the place of list and reader, the folders stay
        let writing = self
            .compose_active
            .and_then(|i| self.compose_tabs.get(i))
            .cloned();
        let content = match writing {
            Some(view) => div().size_full().child(view).into_any_element(),
            None => {
                let list = self.message_pane(p, cx);
                let list = self.with_focus_edge(list, KeyPane::List, p, cx);
                match self.settings.mail.reading_pane {
                    ReadingPane::Right => h_resizable("list-reader-h")
                        .on_resize(self.on_split(Pane::ListRight, cx))
                        .child(
                            resizable_panel()
                                .size(self.pane_size(Pane::ListRight))
                                .size_range(pane_range(Pane::ListRight))
                                .child(list),
                        )
                        .child(resizable_panel().size_range(self.reader_least()..gpui::Pixels::MAX).child({
                            let reader = self.reader_pane(p, cx);
                            self.with_focus_edge(reader, KeyPane::Reader, p, cx)
                        }))
                        .into_any_element(),
                    ReadingPane::Bottom => v_resizable("list-reader")
                        .on_resize(self.on_split(Pane::ListBottom, cx))
                        .child(
                            resizable_panel()
                                .size(self.pane_size(Pane::ListBottom))
                                .size_range(pane_range(Pane::ListBottom))
                                .child(list),
                        )
                        .child(resizable_panel().child({
                            let reader = self.reader_pane(p, cx);
                            self.with_focus_edge(reader, KeyPane::Reader, p, cx)
                        }))
                        .into_any_element(),
                    ReadingPane::Off => div().size_full().child(list).into_any_element(),
                }
            }
        };
        // the tabs of the mails being written sit under the content only, right of the
        // folders, like outlook
        let right = v_flex()
            .size_full()
            .children(self.folder_tab_strip(p, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(super::reader_head::probe(self.split_w.clone(), cx))
                    .child(content),
            )
            .children(self.compose_tab_bar(p, cx));
        let panes = if self.folders_shown() {
            h_resizable("mail-panes")
                .on_resize(self.on_split(Pane::Folders, cx))
                .child(
                    resizable_panel()
                        .size(self.pane_size(Pane::Folders))
                        .size_range(pane_range(Pane::Folders))
                        .child(self.folder_pane_with_quota(p, cx)),
                )
                .child(resizable_panel().child(right))
                .into_any_element()
        } else {
            // folder pane hidden (View > Folder pane): the mail has the whole width
            right.into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.toolbar(p, cx))
            .child(div().flex_1().min_h_0().child(panes))
    }
}

/// height of the top bar, panels that open from it start right under it
pub(crate) const TOP_BAR_H: f32 = 46.;


/// the account page of a work account (microsoft 365)
const WORK_ACCOUNT_URL: &str = "https://myaccount.microsoft.com/";
/// the account page of a personal microsoft account (outlook.com, live, hotmail)
const PERSONAL_ACCOUNT_URL: &str = "https://account.microsoft.com/";

/// a mail needs this much to be read: under it the header and the bars broke in pieces
const READER_LEAST: f32 = 380.;
/// what a pane has at least in the split of the kit
const PANE_LEAST: f32 = 100.;

/// The least width of the mail when list and mail have `both`. A small window: what the
/// smallest list leaves, else the mail went out of the window. 0 is not measured yet.
fn reader_least(both: f32, text_scale: f32) -> f32 {
    let (_, list, _) = Pane::ListRight.range();
    (READER_LEAST * text_scale).min(both - list).max(PANE_LEAST)
}

/// the smallest and biggest size of a split pane, from the settings
fn pane_range(pane: Pane) -> std::ops::Range<gpui::Pixels> {
    let (_, lo, hi) = pane.range();
    px(lo)..px(hi)
}

impl Shell {
    /// what a split does when a drag ends: its first panel size goes to the settings
    fn on_split(
        &self,
        pane: Pane,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::Entity<gpui_kit::component::resizable::ResizableState>, &mut Window, &mut gpui::App)
    + 'static {
        let this = cx.entity().downgrade();
        move |state, _, cx| {
            let sizes = state.read(cx).sizes().clone();
            let _ = this.update(cx, |s, cx| s.split_resized(pane, &sizes, cx));
        }
    }
}

/// below this window width the folder pane steps aside for list and reader
const FOLDERS_HIDE_BELOW: f32 = 960.;

fn narrow_window() -> bool {
    let w = crate::ribbon::width();
    // zero before the first frame measured anything
    w > 0. && w < FOLDERS_HIDE_BELOW
}

#[cfg(test)]
mod account_page_tests {
    use super::*;

    #[test]
    fn the_mail_keeps_room_but_never_more_than_there_is() {
        assert_eq!(reader_least(1100., 1.), 380.);
        assert_eq!(reader_least(1100., 1.5), 570.);
        // the smallest list is 280
        assert_eq!(reader_least(500., 1.), 220.);
        assert_eq!(reader_least(0., 1.), PANE_LEAST);
    }

    #[test]
    fn view_account_goes_to_the_right_page() {
        use settings::AccountKind as K;
        assert_eq!(account_page(&K::Microsoft), Some("https://myaccount.microsoft.com/"));
        assert_eq!(account_page(&K::Personal), Some("https://account.microsoft.com/"));
        let imap = K::Imap {
            imap_host: "imap.example".into(),
            imap_port: 993,
            smtp_host: "smtp.example".into(),
            smtp_port: 465,
            username: "me".into(),
            auth: Default::default(),
        };
        assert_eq!(account_page(&imap), None);
    }
}
