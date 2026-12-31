// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The ribbon of the main window: Home (mail actions), View (panes, conversations,
//! focused inbox, density) and Help, laid out like the new outlook.

mod file;
mod meeting;
mod home;
mod view_tab;
mod fit;

use lang::{tk, tr};
use fit::{BigGroup, MoreInput, act, big_fit, line_labels, more_menu};

use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement, Styled, WeakEntity, div, prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::folders::BulkAction;
use mail::{ComposeKind, MoveTarget};

use settings::ReadingPane;

use crate::ribbon;
use crate::state::Shell;
use crate::theme::Palette;

/// the user guide on the website, opened from Help
const USER_GUIDE_URL: &str = "https://kopermail.com/guide";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainTab {
    #[default]
    Home,
    View,
    Help,
}

fn menu_act(
    this: &WeakEntity<Shell>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> PopupMenuItem {
    act(this, label, enabled, f)
}

/// one choice of a View menu: its name, on now, what it sets
pub(crate) type ViewOption = (&'static str, bool, fn(&mut settings::Settings));

impl Shell {
    fn main_tab(
        &self,
        tab: MainTab,
        label: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let writing = self.ribbon_compose && self.compose_active.is_some();
        ribbon::tab(
            ("main-tab", tab as usize),
            label,
            !writing && self.main_tab == tab,
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.main_tab = tab;
            this.ribbon_compose = false;
            cx.notify();
        }))
        .into_any_element()
    }

    /// The ribbon of the main window, like the new outlook: Home, View, Help.
    pub(super) fn toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let p = &p.area(::settings::ThemeArea::Ribbon);
        let mut tabs = ribbon::tabs(p)
            .child(self.folder_pane_toggle(cx))
            .child(self.file_menu(true, cx))
            .child(self.main_tab(MainTab::Home, tr!("Home"), p, cx))
            .child(self.main_tab(MainTab::View, tr!("View"), p, cx))
            .child(self.main_tab(MainTab::Help, tr!("Help"), p, cx));
        let next = self.next_meeting_chip(p, cx);
        // a mail being written: its tabs come after Help, like outlook, and its buttons
        // fill the same ribbon
        let writing = self
            .compose_active
            .and_then(|i| self.compose_tabs.get(i))
            .cloned();
        let mut compose_strip = None;
        if let Some(view) = writing {
            let show = self.ribbon_compose;
            let (buttons, strip) = view.update(cx, |v, cx| {
                let b = v.ribbon_tab_buttons(p, cx);
                let s = show.then(|| v.ribbon_strip(p, cx));
                (b, s)
            });
            tabs = tabs.children(buttons);
            compose_strip = strip;
        }
        let strip = match compose_strip {
            Some(s) => s.child(div().flex_1()).child(self.ribbon_size_toggle(cx)),
            None => match self.main_tab {
                MainTab::Home => self.home_strip(p, cx),
                MainTab::View => self.view_strip(p, cx),
                MainTab::Help => self.help_strip(p, cx),
            },
        };
        // the next meeting at the right of the tabs, like outlook
        let tabs = tabs.child(div().flex_1()).children(next);
        let root = v_flex().bg(p.surface).border_b_1().border_color(p.border);
        crate::theme::backdrop(root, ::settings::ThemeArea::Ribbon, p, cx)
            .child(tabs)
            .child(strip)
    }

    /// The hamburger left of the tabs: the folder pane away and back, like outlook.
    fn folder_pane_toggle(&self, cx: &mut Context<Self>) -> Button {
        let shown = self.folders_shown();
        Button::new("tb-hamburger")
            .icon(IconName::Menu)
            .small()
            .ghost()
            .tooltip(if shown {
                tr!("Hide the folder pane")
            } else {
                tr!("Show the folder pane")
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_folders(cx);
                cx.notify();
            }))
    }

    /// The chevron at the right end: big ribbon or one line, like in outlook.
    pub(super) fn ribbon_size_toggle(&self, cx: &mut Context<Self>) -> Button {
        let big = self.settings.appearance.ribbon_big;
        Button::new("tb-ribbon-size")
            .icon(if big {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .xsmall()
            .ghost()
            .tooltip(if big {
                tr!("Show the ribbon as one line")
            } else {
                tr!("Show the big ribbon")
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.update_settings(|s| s.appearance.ribbon_big = !s.appearance.ribbon_big, cx);
                cx.notify();
            }))
    }
}

/// what is next to the groups: the rail, the strip border, "..." and the size chevron,
/// plus some air
const LINE_CHROME: f32 = 200.;
/// the rail (68), the strip margins and border (26), "..." (32), the fold button (24)
/// and the gaps
const BIG_CHROME: f32 = 165.;

/// Every label of the mail ribbon, measured with the real font before it is fitted.
pub(super) fn ribbon_labels() -> Vec<&'static str> {
    RIBBON_LABELS.iter().map(|l| lang::text(l)).collect()
}

const RIBBON_LABELS: &[&str] = &[
    tk!("New mail"),
    tk!("Delete"),
    tk!("Archive"),
    tk!("Report"),
    tk!("Sweep"),
    tk!("Reply"),
    tk!("Reply all"),
    tk!("Forward"),
    tk!("Meeting"),
    tk!("Move to"),
    tk!("Unread"),
    tk!("Mark all as read"),
    tk!("Categorize"),
    tk!("Clear flag"),
    tk!("Unpin"),
    tk!("Quick steps"),
    tk!("Snooze"),
    tk!("Sync"),
    tk!("Move to Focused"),
    tk!("Save as .eml"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use super::fit::{big_fit_with, big_widths};

    #[test]
    fn a_wide_window_keeps_all_labels_a_narrow_one_drops_from_the_right() {
        assert_eq!(line_labels(5000.), 5);
        assert!(line_labels(900.) < 5);
        assert_eq!(line_labels(0.), 0);
        assert_eq!(big_widths(false).len(), BigGroup::ALL.len() + 1);
        // labels on the small buttons make the big ribbon wider
        let wide: f32 = big_widths(false).iter().sum();
        let small: f32 = big_widths(true).iter().sum();
        assert!(wide > small);
    }

    #[test]
    fn big_ribbon_keeps_names_while_all_fits() {
        let named = [80., 200., 150., 90., 300., 110., 80., 60.];
        let compact = [80., 150., 100., 90., 220., 110., 80., 60.];
        let sum = |w: &[f32]| w.iter().map(|x| x + 4.).sum::<f32>();
        // room for all with names: names, nothing hidden
        assert_eq!(big_fit_with(&named, &compact, sum(&named)), (false, 7));
        // room for all but the last with names: names, the last one in "..."
        assert_eq!(big_fit_with(&named, &compact, sum(&named[..7])), (false, 6));
        // not with names but without: no names, nothing hidden
        assert_eq!(big_fit_with(&named, &compact, sum(&compact)), (true, 7));
        // less: groups go from the right, New stays
        let (c, n) = big_fit_with(&named, &compact, sum(&compact[..5]));
        assert!(c && n == 4);
        assert_eq!(big_fit_with(&named, &compact, 10.).1, 0);
    }
}
