// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The top of the other pages (people, to do, org, onedrive): the same tab line and
//! ribbon as the mail page, so every page looks the same.

use lang::tr;
use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, v_flex};

use super::MainTab;
use crate::ribbon::{self, PageGroup};
use crate::state::Shell;
use crate::theme::Palette;

/// builds the groups of one ribbon tab of a page
pub(crate) type PageTab = fn(&Shell, &Palette, &mut Context<Shell>) -> Vec<PageGroup>;

impl Shell {
    /// Tab line and ribbon of a page. `pane`: the page has a left pane the hamburger
    /// hides. Only the strip of the open tab gets build.
    pub(crate) fn page_top(
        &self,
        pane: bool,
        home: PageTab,
        view: PageTab,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let tabs = ribbon::tabs(p)
            .child(self.side_pane_toggle(pane, cx))
            .child(self.file_menu(false, cx))
            .child(self.page_tab(MainTab::Home, tr!("Home"), p, cx))
            .child(self.page_tab(MainTab::View, tr!("View"), p, cx))
            .child(self.page_tab(MainTab::Help, tr!("Help"), p, cx))
            .child(div().flex_1())
            .children(self.page_account_pick(cx).map(|b| div().flex().mr_2().child(b)))
            .children(self.next_meeting_chip(p, cx));
        let strip = match self.main_tab {
            MainTab::Home => ribbon::page_strip(home(self, p, cx), p),
            MainTab::View => {
                let mut groups = view(self, p, cx);
                groups.push((tr!("Layout"), self.layout_items(pane, cx), Vec::new()));
                ribbon::page_strip(groups, p)
            }
            // help has the size toggle already
            MainTab::Help => return self.page_column(tabs, self.help_strip(p, cx), p),
        };
        let strip = strip
            .child(div().flex_1())
            .child(self.ribbon_size_toggle(cx));
        self.page_column(tabs, strip, p)
    }

    fn page_column(&self, tabs: Div, strip: Div, p: &Palette) -> Div {
        v_flex()
            .flex_none()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(tabs)
            .child(strip)
    }

    fn page_tab(
        &self,
        tab: MainTab,
        label: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ribbon::tab(("page-tab", tab as usize), label, self.main_tab == tab, p)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.main_tab = tab;
                this.ribbon_compose = false;
                cx.notify();
            }))
            .into_any_element()
    }

    /// The hamburger, like on the mail page: the left pane of the page away and back.
    /// Same setting as the folder pane, so it stays the same over the pages.
    fn side_pane_toggle(&self, pane: bool, cx: &mut Context<Self>) -> Button {
        let shown = self.settings.appearance.folder_pane;
        Button::new("page-hamburger")
            .icon(IconName::Menu)
            .small()
            .ghost()
            .disabled(!pane)
            .tooltip(match (pane, shown) {
                (false, _) => tr!("This page has no side pane"),
                (true, true) => tr!("Hide the side pane"),
                (true, false) => tr!("Show the side pane"),
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.update_settings(|s| s.appearance.folder_pane = !s.appearance.folder_pane, cx);
                cx.notify();
            }))
    }

    /// The general part of View on every page: ribbon size, zoom, the side pane.
    fn layout_items(&self, pane: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut items = vec![self.ribbon_choice(cx), self.zoom_choice(cx)];
        if pane {
            let on = self.settings.appearance.folder_pane;
            items.push(self.view_choice(
                "page-side-pane",
                IconName::PanelLeft,
                tr!("Side pane"),
                !on,
                vec![
                    (tr!("Show"), on, |s| s.appearance.folder_pane = true),
                    (tr!("Hide"), !on, |s| s.appearance.folder_pane = false),
                ],
                cx,
            ));
        }
        items
    }

    /// Big ribbon or one line, in View.
    pub(super) fn ribbon_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let big = self.settings.appearance.ribbon_big;
        self.view_choice(
            "tb-ribbon",
            IconName::PanelTop,
            tr!("Ribbon"),
            !big,
            vec![
                (tr!("Big ribbon"), big, |s| s.appearance.ribbon_big = true),
                (tr!("One line of buttons"), !big, |s| {
                    s.appearance.ribbon_big = false
                }),
            ],
            cx,
        )
    }

    /// The text size of the whole window, in View.
    pub(super) fn zoom_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let fs = self.settings.appearance.font_size;
        self.view_choice(
            "tb-zoom",
            IconName::ZoomIn,
            tr!("Zoom"),
            (fs - 14.0).abs() > 0.1,
            vec![
                (tr!("Small (90%)"), (fs - 12.5).abs() < 0.1, |s| {
                    s.appearance.font_size = 12.5
                }),
                (tr!("Normal (100%)"), (fs - 14.0).abs() < 0.1, |s| {
                    s.appearance.font_size = 14.0
                }),
                (tr!("Large (115%)"), (fs - 16.0).abs() < 0.1, |s| {
                    s.appearance.font_size = 16.0
                }),
                (tr!("Larger (130%)"), (fs - 18.0).abs() < 0.1, |s| {
                    s.appearance.font_size = 18.0
                }),
            ],
            cx,
        )
    }
}
