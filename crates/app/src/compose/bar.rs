// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Compose toolbars: text format buttons, the options menus (importance, sensitivity,
//! categories, send later, signatures, templates) and the send later field.

use lang::tr;
use chrono::{Duration as Days, Local, NaiveTime, TimeZone as _};
use gpui::{Context, Div, IntoElement as _, ParentElement, Styled, WeakEntity, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};
use mail::Sensitivity;

use super::ComposeView;

/// templates and signatures can be 50 each, the menu scrolls in stead of running of the screen
const SNIPPET_MENU_MAX_H: f32 = 320.;
use crate::theme::Palette;

/// On shows a check mark, off is an empty square, so the state is visible.
pub(super) fn toggle_button(id: &'static str, label: &'static str, on: bool) -> Button {
    Button::new(id)
        .icon(if on {
            IconName::SquareCheck
        } else {
            IconName::Square
        })
        .label(label)
        .small()
        .ghost()
}

fn at_local(date: chrono::NaiveDate, hour: u32) -> Option<i64> {
    let t = date.and_time(NaiveTime::from_hms_opt(hour, 0, 0)?);
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.timestamp())
}

/// Send later presets like outlook: tomorrow morning, next monday morning.
pub(crate) fn tomorrow_morning() -> Option<i64> {
    at_local(Local::now().date_naive() + Days::days(1), 8)
}

/// Tomorrow after lunch, for a mail that should not be the first thing in the morning.
pub(crate) fn tomorrow_afternoon() -> Option<i64> {
    at_local(Local::now().date_naive() + Days::days(1), 13)
}

/// A typed send time must be in the future, else it goes out right away.
pub(super) fn valid_send_at(at: i64, now: i64) -> bool {
    at > now
}

/// A send time short enough for next to the clock on the big Send: the hour today,
/// else the day of the week, further away the date.
pub(super) fn short_send_time(at: i64, now: i64) -> String {
    let (Some(at), Some(now)) = (
        Local.timestamp_opt(at, 0).single(),
        Local.timestamp_opt(now, 0).single(),
    ) else {
        return String::new();
    };
    let days = (at.date_naive() - now.date_naive()).num_days();
    match days {
        0 => at.format("%H:%M").to_string(),
        1..=6 => at.format_localized(lang::date("%a"), lang::locale()).to_string(),
        _ => at.format_localized(lang::date("%-d %b"), lang::locale()).to_string(),
    }
}

/// The send later menu, the same on the ribbon and on the arrow of Send.
pub(super) fn send_later_menu(
    menu: PopupMenu,
    this: &WeakEntity<ComposeView>,
    scheduled: bool,
) -> PopupMenu {
    let set = |label: &'static str, at: Option<i64>, custom: bool| {
        let this = this.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = this.update(cx, |v, cx| {
                v.send_at = super::remind_part::picked(v.send_at, at, custom);
                v.show_schedule_input = custom;
                cx.notify();
            });
        })
    };
    let hour = chrono::Utc::now().timestamp() + 3600;
    let menu = menu
        .label(tr!("Send later"))
        .item(set(tr!("In 1 hour"), Some(hour), false))
        .item(set(tr!("Tomorrow morning (08:00)"), tomorrow_morning(), false))
        .item(set(
            tr!("Tomorrow afternoon (13:00)"),
            tomorrow_afternoon(),
            false,
        ))
        .item(set(tr!("Pick a time..."), None, true));
    // send now only makes sense when a time is set
    if scheduled {
        menu.separator().item(set(tr!("Send now"), None, false))
    } else {
        menu
    }
}

/// First line of a body as the name of a new signature or template.
pub(super) fn name_from(text: &str, fallback: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback);
    first.chars().take(40).collect()
}

/// The dropdowns of the compose ribbon, placed by the ribbon tabs.
pub(super) struct Menus {
    pub sensitivity: gpui::AnyElement,
    pub categories: gpui::AnyElement,
    pub later: gpui::AnyElement,
    pub remind: gpui::AnyElement,
    pub signature: gpui::AnyElement,
    pub template: gpui::AnyElement,
}

impl ComposeView {
    pub(super) fn menus(&self, cx: &mut Context<Self>) -> Menus {
        let this = cx.entity().downgrade();
        let sensitivity = self.sensitivity;

        let sensitivity_menu = {
            let this = this.clone();
            // big in the big ribbon, like Sensitivity in outlook
            crate::ribbon::sized(
                "sensitivity",
                IconName::ShieldAlert,
                match sensitivity {
                    Sensitivity::Normal => tr!("Sensitivity"),
                    Sensitivity::Personal => tr!("Personal"),
                    Sensitivity::Private => tr!("Private"),
                    Sensitivity::Confidential => tr!("Confidential"),
                },
                true,
            )
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                [
                    (Sensitivity::Normal, tr!("Normal")),
                    (Sensitivity::Personal, tr!("Personal")),
                    (Sensitivity::Private, tr!("Private")),
                    (Sensitivity::Confidential, tr!("Confidential")),
                ]
                .into_iter()
                .fold(menu, |menu, (value, label)| {
                    let this = this.clone();
                    menu.item(
                        PopupMenuItem::new(label)
                            .checked(value == sensitivity)
                            .on_click(move |_, _, cx| {
                                let _ = this.update(cx, |v, cx| {
                                    v.sensitivity = value;
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
        };

        let categories_menu = {
            let this = this.clone();
            let all = self.all_categories.clone();
            let chosen = self.categories.clone();
            let label = if chosen.is_empty() {
                tr!("Categorize").to_string()
            } else {
                tr!("Categories ({n})", n = chosen.len())
            };
            Button::new("categories")
                .icon(IconName::Tag)
                .label(label)
                .small()
                .ghost()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    if all.is_empty() {
                        return menu.item(
                            PopupMenuItem::new(tr!("No categories yet, they load after a sync"))
                                .disabled(true),
                        );
                    }
                    all.iter().fold(crate::ui::long_menu(menu), |menu, c| {
                        let this = this.clone();
                        let name = c.name.clone();
                        let on = chosen.contains(&name);
                        menu.item(PopupMenuItem::new(name.clone()).checked(on).on_click(
                            move |_, _, cx| {
                                let _ = this.update(cx, |v, cx| {
                                    if !v.categories.iter().any(|x| x == &name) {
                                        v.categories.push(name.clone());
                                    } else {
                                        v.categories.retain(|x| x != &name);
                                    }
                                    cx.notify();
                                });
                            },
                        ))
                    })
                })
        };

        let later_menu = {
            let this = this.clone();
            let scheduled = self.send_at.is_some();
            let label = match self.send_at {
                Some(t) => tr!("Send at {t}", t = crate::mailbox_ui::format_local(t)),
                None => tr!("Send later").into(),
            };
            crate::ribbon::sized("send-later", IconName::Clock, label, true)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| send_later_menu(menu, &this, scheduled))
        };

        let signature_menu = {
            let this = this.clone();
            let sigs = self.signatures.clone();
            Button::new("signature")
                .icon(IconName::Pencil)
                .label(tr!("Signature"))
                .small()
                .ghost()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let menu = menu.scrollable(true).max_h(gpui::px(SNIPPET_MENU_MAX_H));
                    let menu = sigs.iter().fold(menu, |menu, s| {
                        let this = this.clone();
                        let text = s.text.clone();
                        menu.item(
                            PopupMenuItem::new(s.name.clone()).on_click(move |_, _, cx| {
                                let text = text.clone();
                                let _ = this.update(cx, |v, cx| v.insert_signature(&text, cx));
                            }),
                        )
                    });
                    let this = this.clone();
                    menu.separator().item(
                        PopupMenuItem::new(tr!("Save the text as a signature")).on_click(
                            move |_, _, cx| {
                                let _ = this.update(cx, |v, cx| {
                                    v.save_signature(cx);
                                    cx.notify();
                                });
                            },
                        ),
                    )
                })
        };

        let template_menu = {
            let this = this.clone();
            // only the ones for this kind of mail, a reply template in a new mail is odd
            let kind = super::tpl_part::kind_of(self.started_as());
            let templates: Vec<_> = self
                .templates
                .iter()
                .filter(|t| t.kind == kind)
                .cloned()
                .collect();
            Button::new("templates")
                .icon(IconName::File)
                .label(tr!("Templates"))
                .small()
                .ghost()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let menu = menu.scrollable(true).max_h(gpui::px(SNIPPET_MENU_MAX_H));
                    let none = {
                        let this = this.clone();
                        PopupMenuItem::new(tr!("No template")).on_click(move |_, window, cx| {
                            let _ = this.update(cx, |v, cx| v.use_template(None, window, cx));
                        })
                    };
                    let menu = menu.item(none).separator();
                    let menu = templates.iter().fold(menu, |menu, t| {
                        let this = this.clone();
                        let t = t.clone();
                        menu.item(PopupMenuItem::new(t.name.clone()).on_click(
                            move |_, window, cx| {
                                let t = t.clone();
                                let _ =
                                    this.update(cx, |v, cx| v.use_template(Some(t), window, cx));
                            },
                        ))
                    });
                    let this = this.clone();
                    menu.separator().item(
                        PopupMenuItem::new(tr!("Save this mail as a template")).on_click(
                            move |_, _, cx| {
                                let _ = this.update(cx, |v, cx| {
                                    v.save_template(cx);
                                    cx.notify();
                                });
                            },
                        ),
                    )
                })
        };

        Menus {
            sensitivity: sensitivity_menu.into_any_element(),
            categories: categories_menu.into_any_element(),
            later: later_menu.into_any_element(),
            remind: self.remind_menu(cx),
            signature: signature_menu.into_any_element(),
            template: template_menu.into_any_element(),
        }
    }

    /// The field for a picked send time, only shown after "Pick a time...".
    pub(super) fn schedule_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if !self.show_schedule_input {
            return h_flex();
        }
        h_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.muted).child(tr!("Send at")))
            .child(
                div()
                    .w(crate::theme::spx(200.))
                    .child(Input::new(&self.schedule).small()),
            )
            .child(
                Button::new("schedule-set")
                    .label(tr!("Set"))
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, _, cx| {
                        let text = v.schedule.read(cx).value().to_string();
                        let now = chrono::Utc::now().timestamp();
                        match crate::mailbox_ui::parse_local(&text) {
                            Some(t) if valid_send_at(t, now) => {
                                v.send_at = Some(t);
                                v.show_schedule_input = false;
                                v.error = None;
                            }
                            Some(_) => v.error = Some(tr!("Pick a time later than now").into()),
                            None => {
                                let eg = crate::mailbox_ui::tomorrow_example();
                                v.error = Some(tr!("Write the time like {eg}", eg = eg));
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("schedule-cancel")
                    .label(tr!("Cancel"))
                    .small()
                    .on_click(cx.listener(|v, _, _, cx| {
                        // the old send time stays as it was
                        v.show_schedule_input = false;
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
    fn presets_are_in_the_future() {
        let now = chrono::Utc::now().timestamp();
        assert!(tomorrow_morning().unwrap() > now);
        assert!(valid_send_at(now + 60, now));
        // from noon, so a minute later is the same day
        let noon = at_local(Local::now().date_naive(), 12).unwrap();
        assert_eq!(short_send_time(noon + 60, noon), "12:01");
        assert_eq!(short_send_time(noon + 3 * 24 * 3600, noon).len(), 3);
        assert!(!valid_send_at(now, now));
        assert!(!valid_send_at(now - 3600, now));
        let (morning, afternoon) = (tomorrow_morning().unwrap(), tomorrow_afternoon().unwrap());
        assert!(afternoon > now);
        // the same day, five hours later (one hour more or less on a clock change)
        assert!((4 * 3600..=6 * 3600).contains(&(afternoon - morning)));
        assert_eq!(name_from("\n  Bart\nCEO", "x"), "Bart");
        assert_eq!(name_from("", "x"), "x");
    }
}
