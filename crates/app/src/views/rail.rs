// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The app rail on the left like outlook web: mail, calendar and the other microsoft 365
//! apps. The ones without an api here open in the browser.

use lang::tr;
use gpui::{
    Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, deferred, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;

use crate::state::{Shell, View};
use crate::theme::Palette;

enum Goal {
    View(View),
}

impl Shell {
    pub(super) fn rail(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let p = &p.area(::settings::ThemeArea::Rail);
        let items: [(&'static str, IconName, &'static str, Goal); 7] = [
            ("rail-mail", IconName::Inbox, tr!("Mail"), Goal::View(View::Mail)),
            (
                "rail-cal",
                IconName::Calendar,
                tr!("Calendar"),
                Goal::View(View::Calendar),
            ),
            (
                "rail-people",
                IconName::Users,
                tr!("People"),
                Goal::View(View::People),
            ),
            (
                "rail-todo",
                IconName::SquareCheck,
                tr!("To Do"),
                Goal::View(View::Todo),
            ),
            ("rail-org", IconName::Network, tr!("Org"), Goal::View(View::Org)),
            (
                "rail-onedrive",
                IconName::CloudUpload,
                tr!("OneDrive"),
                Goal::View(View::Drive),
            ),
            (
                "rail-stats",
                IconName::ChartColumn,
                tr!("Statistics"),
                Goal::View(View::Stats),
            ),
        ];
        let mut rail = v_flex()
            .w(crate::theme::spx(68.))
            .flex_none()
            .h_full()
            .pt_2()
            .gap_1()
            .bg(p.surface)
            .border_r_1()
            .border_color(p.border);
        rail = crate::theme::backdrop(rail, ::settings::ThemeArea::Rail, p, cx);
        // org and onedrive only with an account that has them (none with only imap)
        let has = |page| !self.accounts_for(page).is_empty();
        let (org_ok, drive_ok, todo_ok) = (
            has(crate::account_pick::Page::Org),
            has(crate::account_pick::Page::Drive),
            has(crate::account_pick::Page::Todo),
        );
        for (i, (id, icon, label, goal)) in items.into_iter().enumerate() {
            match goal {
                Goal::View(View::Org) if !org_ok => continue,
                Goal::View(View::Drive) if !drive_ok => continue,
                Goal::View(View::Todo) if !todo_ok => continue,
                Goal::View(View::Stats) if !self.settings.general.statistics => continue,
                _ => {}
            }
            let on = matches!(
                (&goal, self.view),
                (Goal::View(View::Mail), View::Mail)
                    | (Goal::View(View::Calendar), View::Calendar)
                    | (Goal::View(View::People), View::People)
                    | (Goal::View(View::Org), View::Org)
                    | (Goal::View(View::Drive), View::Drive)
                    | (Goal::View(View::Todo), View::Todo)
                    | (Goal::View(View::Stats), View::Stats)
            );
            let raised = p.raised;
            let (tip_bg, tip_border, tip_text) = (p.surface, p.border, p.text);
            // the key it has now, it can be changed in the settings
            let tip = match module_key(&goal).and_then(|n| MODULE_KEY_IDS.get(n - 1)) {
                Some(id) => crate::keymap::with_hint(label, &self.settings.shortcuts, id),
                None => label.to_owned(),
            };
            rail = rail.child(
                v_flex()
                    .id(id)
                    .relative()
                    .items_center()
                    .gap_0p5()
                    .py_1p5()
                    .text_color(if on { p.accent } else { p.muted })
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    // own label right of the rail, centred on the item and after a
                    // delay: the gpui tooltip came at the mouse, over the first lines
                    // of the pane next to it
                    .when(self.rail_tip == Some(i), |d| {
                        d.child(rail_label(tip.clone(), tip_bg, tip_border, tip_text))
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.rail_hovered_changed(i, *hovered, cx);
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.rail_tip_off = Some(i);
                        this.rail_tip = None;
                        let Goal::View(v) = &goal;
                        this.go_module(*v, window, cx);
                        cx.notify();
                    }))
                    // a straight bar at the edge for the open app, like outlook
                    .when(on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(3.))
                                .bg(p.accent),
                        )
                    })
                    .child(div().text_lg().child(icon))
                    .child(
                        div()
                            .text_xs()
                            // "Statistieken" does not fit in the small rail in the normal size
                            .when(label.chars().count() > LABEL_FITS, |d| d.text_size(crate::theme::spx(LONG_LABEL_SIZE)))
                            .child(label),
                    ),
            );
        }
        rail
    }
}

/// letters of a name under an icon that fit in the rail, a longer one gets smaller
const LABEL_FITS: usize = 10;
const LONG_LABEL_SIZE: f32 = 10.;

/// how long the mouse rests on a rail item before its label shows
const RAIL_TIP_DELAY: std::time::Duration = std::time::Duration::from_millis(450);

/// The small label of a rail item: absolute right of the item, vertical in the middle,
/// painted deferred so the pane next to the rail does not cover it.
fn rail_label(text: String, bg: Hsla, border: Hsla, color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .left_full()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(
            deferred(
                div()
                    .ml_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_color(color)
                    .text_xs()
                    .whitespace_nowrap()
                    .child(SharedString::from(text)),
            )
            .with_priority(2),
        )
}

impl Shell {
    /// Mouse on/off a rail item. The label comes only when the mouse stays a moment,
    /// and not again after a click before the mouse left the item.
    fn rail_hovered_changed(&mut self, i: usize, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.rail_hovered == Some(i) {
                self.rail_hovered = None;
            }
            if self.rail_tip_off == Some(i) {
                self.rail_tip_off = None;
            }
            if self.rail_tip == Some(i) {
                self.rail_tip = None;
                cx.notify();
            }
            return;
        }
        self.rail_hovered = Some(i);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RAIL_TIP_DELAY).await;
            let _ = this.update(cx, |s, cx| {
                if s.rail_hovered == Some(i) && s.rail_tip_off != Some(i) && s.rail_tip != Some(i) {
                    s.rail_tip = Some(i);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// The rail order, Ctrl+1 is the first one, like outlook (Mail, Calendar, People...).
pub(crate) const MODULES: [View; 7] = [
    View::Mail,
    View::Calendar,
    View::People,
    View::Todo,
    View::Org,
    View::Drive,
    View::Stats,
];

/// the command ids of the modules, in the order of MODULES
const MODULE_KEY_IDS: [&str; 7] = [
    "go.mail",
    "go.calendar",
    "go.people",
    "go.todo",
    "go.org",
    "go.onedrive",
    "go.stats",
];

/// the number of the Ctrl shortcut of a rail item
fn module_key(goal: &Goal) -> Option<usize> {
    let Goal::View(v) = goal;
    MODULES.iter().position(|m| m == v).map(|i| i + 1)
}

impl Shell {
    /// Open a module of the rail, by click or by Ctrl+number. One that this account
    /// has not (org, onedrive, to do without microsoft 365) does nothing.
    pub(crate) fn go_module(&mut self, v: View, window: &mut gpui::Window, cx: &mut Context<Self>) {
        crate::perf::label(&format!("page {v:?}"));
        let has = |page| !self.accounts_for(page).is_empty();
        match v {
            View::Calendar => self.open_calendar(cx),
            View::People => self.open_people(window, cx),
            View::Org if has(crate::account_pick::Page::Org) => self.open_org(cx),
            View::Drive if has(crate::account_pick::Page::Drive) => self.open_drive(window, cx),
            View::Todo if has(crate::account_pick::Page::Todo) => self.open_todo(window, cx),
            View::Org | View::Drive | View::Todo => {}
            View::Stats if self.settings.general.statistics => self.open_stats(cx),
            View::Stats => {}
            v => {
                self.view = v;
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortcuts_follow_the_rail_order() {
        assert_eq!(module_key(&Goal::View(View::Mail)), Some(1));
        assert_eq!(module_key(&Goal::View(View::Calendar)), Some(2));
        assert_eq!(module_key(&Goal::View(View::Drive)), Some(6));
        assert_eq!(module_key(&Goal::View(View::Stats)), Some(7));
    }
}
