// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Drawing the calendar: the ribbon, the small month on the left, the time grid or the
//! month, and the panel on the right with an event or the new-event form.

mod bar;
mod side;
mod grid;
mod month;
mod panels;

use lang::tr;
use chrono::{Datelike as _, Duration as Days, Local, NaiveDate, Timelike as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::date_picker::DatePicker;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::select::Select;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use mail::calendar::{Event, Response, ShowAs};

use super::{CalMode, all_day_on, fit, local_midnight};
use crate::state::Shell;
use crate::theme::Palette;

/// height of one hour in the grid
/// height of one hour at the normal text size
const HOUR_H: f32 = 48.;

/// Height of one hour, higher with bigger text.
pub fn hour_h() -> f32 {
    HOUR_H * crate::theme::text_scale()
}
const TIME_COL: f32 = 56.;

pub(super) fn time_label(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

fn title(mode: CalMode, first: NaiveDate, last: NaiveDate) -> String {
    match mode {
        CalMode::Day => first.format_localized(lang::date("%A %-d %B %Y"), lang::locale()).to_string(),
        CalMode::Month => {
            // the month of the middle of the six weeks
            let mid = first + Days::days(15);
            mid.format_localized(lang::date("%B %Y"), lang::locale()).to_string()
        }
        _ => {
            let week = first.iso_week().week();
            if first.month() == last.month() {
                tr!(
                    "{first}–{last} {month} (week {week})",
                    first = first.day(),
                    last = last.day(),
                    month = first.format_localized(lang::date("%B %Y"), lang::locale()),
                    week = week
                )
            } else {
                tr!(
                    "{first} – {last} (week {week})",
                    first = first.format_localized(lang::date("%-d %b"), lang::locale()),
                    last = last.format_localized(lang::date("%-d %b %Y"), lang::locale()),
                    week = week
                )
            }
        }
    }
}

impl Shell {
    pub fn calendar_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (first, last) = self.cal.days();
        let main = match self.cal.mode {
            CalMode::Month => self.cal_month(first, p, cx),
            _ => self.cal_grid(first, last, p, cx),
        };
        let side = if self.cal.form.is_some() {
            // scrolls when the window is low, Save stays reachable
            Some(
                div()
                    .id("cal-form-scroll")
                    .flex_none()
                    .h_full()
                    .overflow_y_scroll()
                    .child(self.cal_form_panel(p, cx))
                    .into_any_element(),
            )
        } else {
            // a band on its left edge drags the event panel wider
            self.cal.open_event().map(|e| {
                div()
                    .relative()
                    .flex_none()
                    .h_full()
                    .child(self.cal_event_panel(e, p, cx))
                    .child(self.pane_grip(settings::Pane::CalEvent, true, p, cx))
                    .into_any_element()
            })
        };
        v_flex()
            .size_full()
            .min_h_0()
            // the same tab line and big ribbon as the other pages
            .child(self.page_top(false, Self::cal_home_tab, Self::cal_view_tab, p, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    // the form needs the room, the left pane comes back after it
                    .when(self.cal.form.is_none(), |d| {
                        d.child(
                            div()
                                .relative()
                                .flex_none()
                                .h_full()
                                .child(self.cal_side(p, cx))
                                .child(self.pane_grip(settings::Pane::CalSide, false, p, cx)),
                        )
                    })
                    .child(
                        // the AI panel as set (right, under the calendar or floating),
                        // the same as next to a mail
                        div().flex_1().min_w_0().h_full().child(self.with_ai(
                            h_flex()
                                .size_full()
                                .items_start()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .child(self.cal_nav(first, last, p, cx))
                                        .child(main),
                                )
                                .children(side),
                            p,
                            cx,
                        )),
                    ),
            )
    }

    /// The colour of a calendar: the first one has the app colour, the others their own.
    fn calendar_color(&self, id: &str, p: &Palette) -> gpui::Hsla {
        if crate::caldav::is_dav(id) {
            return self.dav_color(id);
        }
        // another account: its own colour, the same every time
        if let Some(acct) = super::foreign_account(id) {
            // the colour given to the account, if it has one
            if let Some(own) = self.account_own_color(acct) {
                return own;
            }
            let i = self.others.iter().position(|o| o.id == acct).unwrap_or(0);
            let hues = [0.08, 0.45, 0.7, 0.95, 0.25];
            return gpui::hsla(hues[i % hues.len()], 0.6, 0.5, 1.0);
        }
        let i = self
            .cal
            .calendars
            .iter()
            .position(|c| c.id == id)
            .unwrap_or(0);
        if i == 0 {
            // the main calendar of the open account: its own colour, else the app's
            return self.account_own_color(&self.active_id).unwrap_or(p.accent);
        }
        let hues = [0.58, 0.36, 0.78, 0.12, 0.92, 0.5];
        gpui::hsla(hues[(i - 1) % hues.len()], 0.55, 0.5, 1.)
    }

    pub(super) fn cal_colors(&self, e: &Event, p: &Palette) -> (gpui::Hsla, gpui::Hsla) {
        let base = self.calendar_color(&e.calendar_id, p);
        let mut bg = base;
        bg.a = match (e.response, e.show_as) {
            (Response::Declined, _) => 0.08,
            (_, ShowAs::Tentative) | (Response::NotResponded, _) => 0.15,
            (_, ShowAs::Free) => 0.12,
            _ => 0.28,
        };
        (bg, base)
    }
}

/// One fact of an event: an icon in front, the content next to it.
impl Shell {
    /// The mail account a calendar is of: the other account in a combined calendar,
    /// else the open one. Its meetings join with the Teams account of that one.
    pub(super) fn account_of_calendar(&self, calendar_id: &str) -> String {
        super::foreign_account(calendar_id).unwrap_or(&self.active_id).to_owned()
    }

    /// "David Lloyd" for an event of an other account, "BT · Calendar" for one of the
    /// open account (with the name of its calendar).
    fn event_owner_line(&self, e: &Event) -> String {
        if let Some(acct) = super::foreign_account(&e.calendar_id) {
            return self.account_name(acct);
        }
        if let Some((a, c)) = self.dav_coll(&e.calendar_id) {
            return format!("{} · {}", crate::caldav::shown_name(a), crate::caldav::shown_coll(a, c));
        }
        let mine = self.account_name(&self.active_id);
        match self.cal.calendars.iter().find(|c| c.id == e.calendar_id) {
            Some(c) if !c.name.is_empty() => format!("{mine} · {}", c.name),
            _ => mine,
        }
    }
}

/// The square of a calendar row: filled with its colour and a check when on.
pub(crate) fn check_box(on: bool, color: gpui::Hsla) -> Div {
    div()
        .size(px(16.))
        .flex_none()
        .border_1()
        .border_color(color)
        .when(on, |d| d.bg(color).text_color(gpui::white()))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .when(on, |d| d.child(IconName::Check))
}

fn info_row(icon: IconName, content: impl IntoElement, p: &Palette) -> gpui::Div {
    h_flex()
        .gap_3()
        .items_start()
        .child(div().pt_0p5().text_color(p.muted).child(icon))
        .child(div().flex_1().min_w_0().child(content))
}

/// The site of a link, for a short label: https://webinar.openai.com/x -> webinar.openai.com
fn site_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect()
}

/// Text of the event panel the user can select and copy. Plain text goes in as
/// markdown with every mark escaped, so a "*" or "_" in a subject stays as it is.
fn sel_text(
    id: impl Into<gpui::ElementId>,
    text: &str,
) -> gpui_kit::component::text::TextView {
    gpui_kit::component::text::TextView::markdown(id, md_escape(text))
        .selectable(true)
        .scrollable(false)
}

fn md_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}


#[cfg(test)]
mod sel_tests {
    #[test]
    fn marks_in_event_text_stay_plain() {
        assert_eq!(super::md_escape("a*b_c [x]"), "a\\*b\\_c \\[x\\]");
        assert_eq!(super::md_escape("Café 19:00"), "Café 19\\:00");
        assert_eq!(super::md_escape(""), "");
    }
}
