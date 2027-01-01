// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Folders open in tabs above the list, like "Open in new tab" of outlook. A tab knows
//! only the account and the folder. The strip is there from two tabs on, and a click on
//! a folder in the pane shows it in the open tab, like a browser does.

use lang::tr;
use gpui::{
    Context, Div, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};

use crate::accounts::ALL_INBOXES;
use crate::state::{Shell, View};
use crate::theme::Palette;

/// the oldest tab that is not open goes for a new one
const MAX_TABS: usize = 10;
const TAB_MAX_W: f32 = 220.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderTab {
    pub account: String,
    pub folder: String,
}

#[derive(Debug, Default)]
pub struct FolderTabs {
    tabs: Vec<FolderTab>,
    active: usize,
}

impl FolderTabs {
    fn shown(&self) -> bool {
        self.tabs.len() >= 2
    }

    /// `now` stays in its tab, `new` gets one of its own and is the open one.
    fn open(&mut self, now: Option<FolderTab>, new: FolderTab) {
        if self.tabs.is_empty() {
            self.tabs.extend(now.filter(|n| *n != new));
        }
        if let Some(i) = self.tabs.iter().position(|t| *t == new) {
            self.active = i;
        } else {
            let before = self.active;
            self.tabs.push(new);
            self.active = self.tabs.len() - 1;
            if self.tabs.len() > MAX_TABS {
                self.tabs.remove(usize::from(before == 0));
                self.active -= 1;
            }
        }
        self.tidy();
    }

    /// An other folder was opened in the pane: the open tab shows that one now, or its
    /// own tab when it has one.
    fn follow(&mut self, now: &FolderTab) {
        if !self.shown() || self.tabs.get(self.active) == Some(now) {
            return;
        }
        if let Some(i) = self.tabs.iter().position(|t| t == now) {
            self.active = i;
        } else if let Some(t) = self.tabs.get_mut(self.active) {
            *t = now.clone();
        }
    }

    /// Gives the tab to show when the open one was closed.
    fn close(&mut self, i: usize) -> Option<FolderTab> {
        if i >= self.tabs.len() {
            return None;
        }
        self.tabs.remove(i);
        let was_open = i == self.active;
        if i < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        let show = was_open.then(|| self.tabs.get(self.active).cloned()).flatten();
        self.tidy();
        show
    }

    /// Only the tabs `keep` says yes to (an account was removed).
    fn retain(&mut self, keep: impl Fn(&FolderTab) -> bool) {
        if self.tabs.iter().all(&keep) {
            return;
        }
        let open = self.tabs.get(self.active).cloned();
        self.tabs.retain(keep);
        self.active = open
            .and_then(|o| self.tabs.iter().position(|t| *t == o))
            .unwrap_or(0);
        self.tidy();
    }

    /// one tab alone is no tab
    fn tidy(&mut self) {
        if !self.shown() {
            self.tabs.clear();
            self.active = 0;
        }
    }
}

impl Shell {
    /// The open folder as a tab. None for the archive, a .pst, search folders and the
    /// lists of this computer, they open in there own way.
    fn folder_tab_now(&self) -> Option<FolderTab> {
        let id = self.selected_folder.clone()?;
        if self.in_archive() || self.in_pst() || self.in_local_box() || self.in_search_folder() {
            return None;
        }
        Some(FolderTab { account: self.tab_account(&id, &self.active_id), folder: id })
    }

    /// All inboxes is of no account, one tab for it whatever account is open
    fn tab_account(&self, folder: &str, account: &str) -> String {
        if folder == ALL_INBOXES { String::new() } else { account.to_owned() }
    }

    pub(crate) fn open_folder_tab(&mut self, account: &str, folder: String, cx: &mut Context<Self>) {
        let new = FolderTab { account: self.tab_account(&folder, account), folder };
        let now = self.folder_tab_now();
        if now.as_ref() == Some(&new) && !self.folder_tabs.shown() {
            self.notice = Some(tr!("This folder is open already. Open an other one in a new tab.").into());
            return;
        }
        self.folder_tabs.open(now, new.clone());
        self.show_folder_tab(new, cx);
    }

    fn show_folder_tab(&mut self, t: FolderTab, cx: &mut Context<Self>) {
        let account = if t.account.is_empty() { self.active_id.clone() } else { t.account };
        self.open_folder_of(&account, t.folder, cx);
    }

    fn folder_of_tab(&self, t: &FolderTab) -> Option<&outlook_core::Folder> {
        if t.account == self.active_id {
            return self.folders.iter().find(|f| f.id == t.folder);
        }
        let o = self.others.iter().find(|o| o.id == t.account)?;
        o.folders.iter().find(|f| f.id == t.folder)
    }

    /// Before the strip is drawn: the open tab is the open folder, the tabs of an
    /// account that is gone close.
    pub(crate) fn sync_folder_tabs(&mut self) {
        if !self.folder_tabs.shown() {
            return;
        }
        let mut ids: Vec<String> = self.others.iter().map(|o| o.id.clone()).collect();
        ids.extend([self.active_id.clone(), String::new()]);
        self.folder_tabs.retain(|t| ids.contains(&t.account));
        if let Some(now) = self.folder_tab_now() {
            self.folder_tabs.follow(&now);
        }
    }

    fn close_folder_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.folder_tabs.close(i) {
            self.show_folder_tab(t, cx);
        }
        cx.notify();
    }

    /// The strip above the list, only from two tabs on.
    pub(super) fn folder_tab_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.folder_tabs.shown() || self.view != View::Mail {
            return None;
        }
        let here = self.folder_tab_now();
        let tabs = &self.folder_tabs.tabs;
        // the same folder name of two accounts: say whose it is
        let more = tabs.iter().any(|t| t.account != tabs[0].account);
        let mut bar = h_flex()
            .id("folder-tabs")
            .w_full()
            .gap_1()
            .px_2()
            .py_1()
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .overflow_x_scroll();
        for (i, t) in tabs.iter().enumerate() {
            let on = here.as_ref() == Some(t);
            let found = self.folder_of_tab(t);
            let (name, icon) = match found {
                _ if t.folder == ALL_INBOXES => (self.combined_title(), IconName::Inbox),
                Some(f) => (f.name.clone(), self.folder_icon(&f.id, &f.name)),
                None => (tr!("Folder").to_owned(), IconName::Folder),
            };
            let unread = found.map_or(0, |f| f.unread);
            let whose = if t.account.is_empty() { String::new() } else { self.account_name_short(&t.account) };
            let label = if more && !whose.is_empty() { format!("{name} · {whose}") } else { name.clone() };
            let tip = SharedString::from(if whose.is_empty() { name } else { format!("{name}, {whose}") });
            let hover = p.selected;
            let show = t.clone();
            bar = bar.child(
                h_flex()
                    .id(("folder-tab", i))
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
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .child(div().flex_none().child(icon))
                    .child(div().min_w_0().truncate().child(SharedString::from(label)))
                    .when(unread > 0, |d| {
                        d.child(div().flex_none().text_color(p.accent).child(unread.to_string()))
                    })
                    .child(
                        Button::new(("folder-tab-close", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tab_stop(false)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.close_folder_tab(i, cx);
                            })),
                    )
                    // middle click closes, like in a browser
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            s.close_folder_tab(i, cx);
                        }),
                    )
                    .on_click(cx.listener(move |s, _, window, cx| {
                        s.show_folder_tab(show.clone(), cx);
                        window.focus(&s.focus, cx);
                    }))
                    .into_any_element(),
            );
        }
        Some(div().flex_none().w_full().child(bar))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(folder: &str) -> FolderTab {
        FolderTab { account: "a".into(), folder: folder.into() }
    }

    fn names(m: &FolderTabs) -> Vec<&str> {
        m.tabs.iter().map(|t| t.folder.as_str()).collect()
    }

    fn two() -> FolderTabs {
        let mut m = FolderTabs::default();
        m.open(Some(t("inbox")), t("sent"));
        m
    }

    #[test]
    fn the_open_folder_stays_and_the_new_one_is_open() {
        let m = two();
        assert_eq!((names(&m), m.active), (vec!["inbox", "sent"], 1));
    }

    #[test]
    fn a_click_in_the_pane_changes_the_open_tab() {
        let mut m = two();
        m.follow(&t("drafts"));
        assert_eq!(names(&m), ["inbox", "drafts"]);
        // a folder with a tab opens that tab
        m.follow(&t("inbox"));
        assert_eq!((names(&m), m.active), (vec!["inbox", "drafts"], 0));
    }

    #[test]
    fn closing_the_open_tab_shows_the_next_and_one_alone_is_no_tab() {
        let mut m = two();
        m.open(Some(t("sent")), t("junk"));
        assert_eq!(m.close(0), None);
        assert_eq!((names(&m), m.active), (vec!["sent", "junk"], 1));
        assert_eq!(m.close(1), Some(t("sent")));
        assert!(m.tabs.is_empty());
        assert_eq!(m.close(5), None);
    }

    #[test]
    fn never_more_than_the_most() {
        let mut m = two();
        for i in 0..30 {
            m.open(None, t(&format!("f{i}")));
            assert!(m.tabs.len() <= MAX_TABS);
            assert_eq!(m.tabs[m.active].folder, format!("f{i}"));
        }
    }

    #[test]
    fn tabs_of_a_removed_account_close() {
        let mut m = two();
        m.open(None, FolderTab { account: "b".into(), folder: "x".into() });
        m.retain(|t| t.account == "a");
        assert_eq!((names(&m), m.active), (vec!["inbox", "sent"], 0));
        m.retain(|t| t.account == "b");
        assert!(m.tabs.is_empty());
    }
}
