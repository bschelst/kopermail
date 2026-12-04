// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Compose toolbars: text format buttons, the options menus (importance, sensitivity,
//! categories, send later, signatures, templates) and the send later field.

use chrono::{Datelike as _, Duration as Days, Local, NaiveTime, TimeZone as _, Weekday};
use gpui::{Context, Div, IntoElement as _, ParentElement, Styled, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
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

pub(crate) fn next_monday_morning() -> Option<i64> {
    let today = Local::now().date_naive();
    let ahead = (7 - today.weekday().num_days_from_monday()) % 7;
    let days = if ahead == 0 { 7 } else { ahead };
    let monday = today + Days::days(i64::from(days));
    debug_assert_eq!(monday.weekday(), Weekday::Mon);
    at_local(monday, 8)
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
                    Sensitivity::Normal => "Sensitivity",
                    Sensitivity::Personal => "Personal",
                    Sensitivity::Private => "Private",
                    Sensitivity::Confidential => "Confidential",
                },
                true,
            )
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                [
                    (Sensitivity::Normal, "Normal"),
                    (Sensitivity::Personal, "Personal"),
                    (Sensitivity::Private, "Private"),
                    (Sensitivity::Confidential, "Confidential"),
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
                "Categorize".to_string()
            } else {
                format!("Categories ({})", chosen.len())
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
                            PopupMenuItem::new("No categories yet, they load after a sync")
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
            let label = match self.send_at {
                Some(t) => format!("Send at {}", crate::mailbox_ui::format_local(t)),
                None => "Send later".into(),
            };
            crate::ribbon::sized("send-later", IconName::Clock, label, true)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let set = |label: &'static str, at: Option<i64>, custom: bool| {
                        let this = this.clone();
                        PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let _ = this.update(cx, |v, cx| {
                                v.send_at = at;
                                v.show_schedule_input = custom;
                                cx.notify();
                            });
                        })
                    };
                    let hour = chrono::Utc::now().timestamp() + 3600;
                    menu.item(set("In 1 hour", Some(hour), false))
                        .item(set("Tomorrow 08:00", tomorrow_morning(), false))
                        .item(set("Monday 08:00", next_monday_morning(), false))
                        .item(set("Pick a time...", None, true))
                        .separator()
                        .item(set("Send now", None, false))
                })
        };

        let signature_menu = {
            let this = this.clone();
            let sigs = self.signatures.clone();
            Button::new("signature")
                .icon(IconName::Pencil)
                .label("Signature")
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
                        PopupMenuItem::new("Save the text as a signature").on_click(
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
            let kind = super::tpl_part::kind_of(&self.kind);
            let templates: Vec<_> = self
                .templates
                .iter()
                .filter(|t| t.kind == kind)
                .cloned()
                .collect();
            Button::new("templates")
                .icon(IconName::File)
                .label("Templates")
                .small()
                .ghost()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let menu = menu.scrollable(true).max_h(gpui::px(SNIPPET_MENU_MAX_H));
                    let none = {
                        let this = this.clone();
                        PopupMenuItem::new("No template").on_click(move |_, window, cx| {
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
                        PopupMenuItem::new("Save this mail as a template").on_click(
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
            .child(div().text_sm().text_color(p.muted).child("Send at"))
            .child(
                div()
                    .w(gpui::px(200.))
                    .child(Input::new(&self.schedule).small()),
            )
            .child(
                Button::new("schedule-set")
                    .label("Set")
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, _, cx| {
                        let text = v.schedule.read(cx).value().to_string();
                        match crate::mailbox_ui::parse_local(&text) {
                            Some(t) => {
                                v.send_at = Some(t);
                                v.show_schedule_input = false;
                                v.error = None;
                            }
                            None => v.error = Some("Write the time like 2026-12-01 08:00".into()),
                        }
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
        assert!(next_monday_morning().unwrap() > now);
        assert_eq!(name_from("\n  Bart\nCEO", "x"), "Bart");
        assert_eq!(name_from("", "x"), "x");
    }
}
