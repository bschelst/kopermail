// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Working hours" on the Regional page: from, to and the days. The calendar shades
//! the time outside it.

use lang::{tk, tr};
use chrono::NaiveTime;
use gpui::{Context, Div, ParentElement as _, Styled as _, div, prelude::*};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use settings::{DAY_MINUTES, Settings, TimeFormat};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

const STEP: u16 = 30;
const DAY_NAMES: [&str; 7] = [tk!("Mon"), tk!("Tue"), tk!("Wed"), tk!("Thu"), tk!("Fri"), tk!("Sat"), tk!("Sun")];

/// "09:30" or "9:30 AM"; the end of the day is 24:00.
pub(crate) fn minutes_label(min: u16, fmt: TimeFormat) -> String {
    if min >= DAY_MINUTES {
        return "24:00".into();
    }
    let t =
        NaiveTime::from_hms_opt(u32::from(min / 60), u32::from(min % 60), 0).unwrap_or_default();
    match fmt {
        TimeFormat::H24 => t.format("%H:%M").to_string(),
        TimeFormat::H12 => t.format("%-I:%M %p").to_string(),
    }
}

/// A new start, the end goes along when it is not after it anymore.
fn set_start(s: &mut Settings, start: u16) {
    let g = &mut s.general;
    g.work_start = start.min(DAY_MINUTES - STEP);
    if g.work_end <= g.work_start {
        g.work_end = g.work_start + STEP;
    }
}

/// A new end, the start goes back when needed.
fn set_end(s: &mut Settings, end: u16) {
    let g = &mut s.general;
    g.work_end = end.clamp(STEP, DAY_MINUTES);
    if g.work_start >= g.work_end {
        g.work_start = g.work_end - STEP;
    }
}

fn flip_day(s: &mut Settings, day: u8) {
    let days = &mut s.general.work_days;
    if days.contains(&day) {
        days.retain(|d| *d != day);
    } else {
        days.push(day);
    }
}

impl Shell {
    fn work_time_pick(
        &self,
        id: &'static str,
        value: u16,
        range: std::ops::RangeInclusive<u16>,
        set: fn(&mut Settings, u16),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let fmt = self.settings.regional.time_format;
        let this = cx.entity().downgrade();
        Button::new(id)
            .label(minutes_label(value, fmt))
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                range.clone().step_by(usize::from(STEP)).fold(
                    menu.max_h(gpui::px(320.)).scrollable(true),
                    |m, min| {
                        let t = this.clone();
                        m.item(PopupMenuItem::new(minutes_label(min, fmt)).on_click(
                            move |_, _, cx| {
                                let _ =
                                    t.update(cx, |s, cx| s.update_settings(|st| set(st, min), cx));
                            },
                        ))
                    },
                )
            })
    }

    pub(super) fn work_hours_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.settings.general;
        let hours = div()
            .flex()
            .gap_2()
            .items_center()
            .child(self.work_time_pick(
                "work-from",
                g.work_start,
                0..=DAY_MINUTES - STEP,
                set_start,
                cx,
            ))
            .child(div().text_sm().text_color(p.muted).child(tr!("to")))
            .child(self.work_time_pick("work-to", g.work_end, STEP..=DAY_MINUTES, set_end, cx));
        let mut days = div().flex().flex_wrap().gap_3();
        for (i, name) in (0u8..).zip(DAY_NAMES) {
            days = days.child(
                ui::checkbox(("work-day", usize::from(i)), lang::text(name), g.is_work_day(i), p).on_click(
                    cx.listener(move |this, _, _, cx| this.update_settings(|s| flip_day(s, i), cx)),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(ui::row(
                tr!("Working hours"),
                Some(tr!("The calendar shades the time outside them")),
                hours,
                p,
            ))
            .child(ui::row(tr!("Work days"), None, days, p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_end_keep_each_other_apart() {
        let mut s = Settings::default();
        set_start(&mut s, 18 * 60);
        assert_eq!((s.general.work_start, s.general.work_end), (1080, 1110));
        set_end(&mut s, 8 * 60);
        assert_eq!((s.general.work_start, s.general.work_end), (450, 480));
        set_start(&mut s, DAY_MINUTES);
        assert_eq!(s.general.work_end, DAY_MINUTES);
    }

    #[test]
    fn labels_and_days() {
        assert_eq!(minutes_label(570, TimeFormat::H24), "09:30");
        assert_eq!(minutes_label(810, TimeFormat::H12), "1:30 PM");
        assert_eq!(minutes_label(DAY_MINUTES, TimeFormat::H24), "24:00");
        let mut s = Settings::default();
        flip_day(&mut s, 0);
        flip_day(&mut s, 6);
        assert!(!s.general.is_work_day(0) && s.general.is_work_day(6));
    }
}
