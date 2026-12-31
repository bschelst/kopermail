// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Remind me if no reply" in the compose: a bell menu next to Send later. The time
//! goes with the draft (`remind_at`), after the send the shell keeps a reminder, see
//! crate::reply_remind.

use lang::{tk, tr};
use gpui::{Context, Div, Entity, ParentElement as _, Styled as _, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};

use super::ComposeView;
use crate::theme::Palette;

const DAY: i64 = 24 * 3600;
/// a reminder further away then this is a typo, not a plan
pub(crate) const MAX_REMIND_AHEAD: i64 = 366 * DAY;

pub(super) struct Remind {
    /// unix seconds, None is no reminder
    pub at: Option<i64>,
    pub input: Entity<InputState>,
    pub show_input: bool,
}

impl Remind {
    pub fn new(at: Option<i64>, input: Entity<InputState>) -> Self {
        Self {
            at,
            input,
            show_input: false,
        }
    }
}

/// The presets: (label, seconds from now).
pub(super) const PRESETS: [(&str, i64); 3] = [
    (tk!("Tomorrow"), DAY),
    (tk!("In 3 days"), 3 * DAY),
    (tk!("In a week"), 7 * DAY),
];

/// A picked time for the reminder: in the future, not more then a year ahead.
pub(crate) fn valid_remind(at: i64, now: i64) -> bool {
    at > now && at - now <= MAX_REMIND_AHEAD
}

/// The typed custom time, or why not.
pub(super) fn parse_remind(text: &str, now: i64) -> Result<i64, String> {
    let at = crate::mailbox_ui::parse_local(text).ok_or_else(|| {
        tr!(
            "Write the time like {eg}", eg = crate::mailbox_ui::tomorrow_example())
    })?;
    if !valid_remind(at, now) {
        return Err(tr!("The reminder must be later than now, and within a year").into());
    }
    Ok(at)
}

/// The time after a menu pick: "Pick a time..." (`custom`) keeps the old one until
/// Set is pressed, a cancel leaves it so.
pub(super) fn picked(current: Option<i64>, at: Option<i64>, custom: bool) -> Option<i64> {
    if custom { current } else { at }
}

impl ComposeView {
    /// The bell next to Send later.
    pub(super) fn remind_menu(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use gpui::IntoElement as _;
        let this = cx.entity().downgrade();
        let label = match self.remind.at {
            Some(t) => tr!("Remind {t}", t = crate::mailbox_ui::format_local(t)),
            None => tr!("Remind me").into(),
        };
        let icon = if self.remind.at.is_some() {
            IconName::Bell
        } else {
            IconName::BellOff
        };
        crate::ribbon::sized("remind-no-reply", icon, label, true)
            .dropdown_caret(true)
            .tooltip(tr!("Remind me if nobody replies to this mail"))
            .dropdown_menu(move |menu, _, _| {
                let set = |label: &'static str, secs: Option<i64>, custom: bool| {
                    let this = this.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |v, cx| {
                            let at = secs.map(|s| chrono::Utc::now().timestamp() + s);
                            v.remind.at = picked(v.remind.at, at, custom);
                            v.remind.show_input = custom;
                            cx.notify();
                        });
                    })
                };
                let menu = menu.label(tr!("Remind me if no reply"));
                let menu = PRESETS.iter().fold(menu, |m, (label, secs)| {
                    m.item(set(lang::text(label), Some(*secs), false))
                });
                menu.item(set(tr!("Pick a time..."), None, true))
                    .separator()
                    .item(set(tr!("No reminder"), None, false))
            })
            .into_any_element()
    }

    /// The field for a picked reminder time, only after "Pick a time...".
    pub(super) fn remind_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Remind me if no reply by")),
            )
            .child(
                div()
                    .w(crate::theme::spx(200.))
                    .child(Input::new(&self.remind.input).small()),
            )
            .child(
                Button::new("remind-set")
                    .label(tr!("Set"))
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, _, cx| {
                        let text = v.remind.input.read(cx).value().to_string();
                        match parse_remind(&text, chrono::Utc::now().timestamp()) {
                            Ok(t) => {
                                v.remind.at = Some(t);
                                v.remind.show_input = false;
                                v.error = None;
                            }
                            Err(why) => v.error = Some(why),
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("remind-cancel")
                    .label(tr!("Cancel"))
                    .small()
                    .on_click(cx.listener(|v, _, _, cx| {
                        // the old reminder stays as it was
                        v.remind.show_input = false;
                        v.error = None;
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_is_in_the_future_and_not_too_far() {
        let now = 1_800_000_000;
        assert!(valid_remind(now + 60, now));
        assert!(!valid_remind(now, now));
        assert!(!valid_remind(now - 60, now));
        assert!(!valid_remind(now + MAX_REMIND_AHEAD + 1, now));
        assert!(PRESETS.iter().all(|(_, s)| valid_remind(now + s, now)));
    }

    #[test]
    fn pick_a_time_keeps_the_old_one_until_set() {
        assert_eq!(picked(Some(5), None, true), Some(5));
        assert_eq!(picked(None, None, true), None);
        assert_eq!(picked(Some(5), Some(9), false), Some(9));
        assert_eq!(picked(Some(5), None, false), None);
    }

    #[test]
    fn a_typed_time_is_checked() {
        let now = chrono::Utc::now().timestamp();
        assert!(parse_remind("not a time", now).is_err());
        assert!(parse_remind("2001-01-01 08:00", now).is_err());
        let next = chrono::Local::now() + chrono::Duration::days(2);
        let text = next.format("%Y-%m-%d %H:%M").to_string();
        assert!(parse_remind(&text, now).is_ok());
    }
}
