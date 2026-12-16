// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Drawing the calendar: the ribbon, the small month on the left, the time grid or the
//! month, and the panel on the right with an event or the new-event form.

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
        CalMode::Day => first.format("%A %-d %B %Y").to_string(),
        CalMode::Month => {
            // the month of the middle of the six weeks
            let mid = first + Days::days(15);
            mid.format("%B %Y").to_string()
        }
        _ => {
            let week = first.iso_week().week();
            if first.month() == last.month() {
                format!(
                    "{}–{} {} (week {week})",
                    first.day(),
                    last.day(),
                    first.format("%B %Y")
                )
            } else {
                format!(
                    "{} – {} (week {week})",
                    first.format("%-d %b"),
                    last.format("%-d %b %Y")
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

    /// Filter, like outlook: declined and canceled away, only meetings or only own
    /// appointments, one category.
    /// A second time zone next to the hours, like outlook has it.
    pub(super) fn cal_zone_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let current = self.settings.general.second_time_zone.clone();
        let this = cx.entity().downgrade();
        Button::new("cal-zone")
            .icon(IconName::Globe)
            .label("Time zone")
            .small()
            .when(current.is_some(), |b| b.outline())
            .when(current.is_none(), |b| b.ghost())
            .tooltip("A second time zone next to the hours")
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                // 18 zones, more than fits under the ribbon on a small window
                let menu = crate::ui::long_menu(menu);
                let pick = |label: &str, zone: Option<&'static str>| {
                    let t = this.clone();
                    PopupMenuItem::new(label.to_owned())
                        .checked(current.as_deref() == zone)
                        .on_click(move |_, _, cx| {
                            let _ = t.update(cx, |s, cx| {
                                s.update_settings(
                                    |st| st.general.second_time_zone = zone.map(str::to_owned),
                                    cx,
                                );
                                cx.notify();
                            });
                        })
                };
                let mut m = menu.item(pick("Only my time zone", None)).separator();
                for (name, label) in super::zones::ZONES {
                    m = m.item(pick(label, Some(name)));
                }
                m
            })
    }

    /// The public holidays of a day as chips (Settings: the chosen country).
    fn holiday_chips(&self, day: NaiveDate, p: &Palette) -> Vec<Div> {
        let Some(country) = self.settings.general.holiday_country.as_deref() else {
            return Vec::new();
        };
        if self.cal.holidays_hidden {
            return Vec::new();
        }
        super::holidays::on_day(country, day)
            .into_iter()
            .map(|name| {
                div()
                    .px_1()
                    .rounded_sm()
                    .text_xs()
                    .truncate()
                    .bg(p.raised)
                    .text_color(p.muted)
                    .child(name)
            })
            .collect()
    }

    /// Add calendar, like outlook: a new one of your own, the holidays of a country,
    /// or a shared calendar (on the web).
    fn cal_add_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let this = cx.entity().downgrade();
        let current = self.settings.general.holiday_country.clone();
        Button::new("cal-add")
            .icon(IconName::Plus)
            .label("Add calendar")
            .small()
            .ghost()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let mut m = menu
                    .item(
                        PopupMenuItem::new("New calendar")
                            .icon(IconName::CalendarPlus)
                            .on_click(move |_, window, cx| {
                                let _ = t.update(cx, |s, cx| s.ask_new_calendar(window, cx));
                            }),
                    )
                    .separator()
                    .label("Holidays");
                let pick = |label: &str, code: Option<&'static str>| {
                    let t = this.clone();
                    PopupMenuItem::new(label.to_owned())
                        .checked(current.as_deref() == code)
                        .on_click(move |_, _, cx| {
                            let _ = t.update(cx, |s, cx| {
                                s.update_settings(
                                    |st| st.general.holiday_country = code.map(str::to_owned),
                                    cx,
                                );
                                cx.notify();
                            });
                        })
                };
                m = m.item(pick("No holidays", None));
                for (code, name) in super::holidays::COUNTRIES {
                    m = m.item(pick(name, Some(code)));
                }
                m.separator().item(
                    PopupMenuItem::new("Shared calendar (on the web)")
                        .icon(IconName::ExternalLink)
                        .on_click(|_, _, cx| {
                            cx.open_url("https://outlook.office.com/calendar/addcalendar")
                        }),
                )
            })
    }

    pub(super) fn cal_filter_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use super::{CalFilter, Only};
        let f = self.cal.filter.clone();
        let mut cats: Vec<String> = self
            .cal
            .all
            .iter()
            .flat_map(|e| e.categories.iter().cloned())
            .collect();
        cats.sort();
        cats.dedup();
        cats.truncate(30);
        let this = cx.entity().downgrade();
        Button::new("cal-filter")
            .icon(IconName::List)
            .label("Filter")
            .small()
            .when(f.is_on(), |b| b.outline())
            .when(!f.is_on(), |b| b.ghost())
            .tooltip("Show only some of the events")
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                // one line per category, it scrolls when there are many
                let menu = crate::ui::long_menu(menu);
                let set = |label: String, on: bool, change: Box<dyn Fn(&mut CalFilter)>| {
                    let t = this.clone();
                    PopupMenuItem::new(label)
                        .checked(on)
                        .on_click(move |_, _, cx| {
                            let _ = t.update(cx, |s, cx| {
                                change(&mut s.cal.filter);
                                s.cal.apply_filter();
                                cx.notify();
                            });
                        })
                };
                let mut m = menu
                    .item(set(
                        "All events".into(),
                        f.only == Only::All,
                        Box::new(|f| f.only = Only::All),
                    ))
                    .item(set(
                        "Only meetings (with others)".into(),
                        f.only == Only::Meetings,
                        Box::new(|f| f.only = Only::Meetings),
                    ))
                    .item(set(
                        "Only my appointments".into(),
                        f.only == Only::Appointments,
                        Box::new(|f| f.only = Only::Appointments),
                    ))
                    .separator()
                    .item(set(
                        "Hide declined".into(),
                        f.hide_declined,
                        Box::new(|f| f.hide_declined = !f.hide_declined),
                    ))
                    .item(set(
                        "Hide canceled".into(),
                        f.hide_canceled,
                        Box::new(|f| f.hide_canceled = !f.hide_canceled),
                    ));
                if !cats.is_empty() {
                    m = m.separator().label("Category");
                    for c in &cats {
                        let on = f.category.as_deref() == Some(c.as_str());
                        let c2 = c.clone();
                        m = m.item(set(
                            c.clone(),
                            on,
                            Box::new(move |f| {
                                f.category = if f.category.as_deref() == Some(c2.as_str()) {
                                    None
                                } else {
                                    Some(c2.clone())
                                }
                            }),
                        ));
                    }
                }
                m.separator().item(set(
                    "Clear the filter".into(),
                    false,
                    Box::new(|f| *f = CalFilter::default()),
                ))
            })
    }

    /// "New event" with a drop down for the other things to make, like outlook.
    pub(super) fn cal_new_button(&self, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        // the big ribbon: a tile like New mail, the arrow as a narrow part of it
        let big = crate::ribbon::is_big();
        let main = if big {
            crate::ribbon::large("cal-new", IconName::CalendarPlus, "New event")
        } else {
            Button::new("cal-new")
                .icon(IconName::Plus)
                .label("New event")
                .small()
        };
        let more = Button::new("cal-new-more").icon(IconName::ChevronDown);
        let more = if big {
            more.ghost().h(crate::theme::spx(64.)).w(crate::theme::spx(20.))
        } else {
            more.small()
        };
        h_flex()
            .when(big, |d| d.gap_px())
            .child(
                main.primary()
                    .tooltip("Plan a meeting or an appointment")
                    .on_click(cx.listener(|this, _, window, cx| this.new_event(None, window, cx))),
            )
            .child(
                more.primary()
                    .tooltip("Other things to make")
                    .dropdown_menu(move |menu, _, _| {
                        // only calendar things here, a new mail is on the Mail page
                        let (a, t) = (this.clone(), this.clone());
                        menu.item(
                            PopupMenuItem::new("Event")
                                .icon(IconName::Calendar)
                                .on_click(move |_, window, cx| {
                                    let _ = a.update(cx, |s, cx| s.new_event(None, window, cx));
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Teams meeting")
                                .icon(IconName::Video)
                                .on_click(move |_, window, cx| {
                                    let _ = t.update(cx, |s, cx| s.new_teams_meeting(window, cx));
                                }),
                        )
                    }),
            )
    }

    fn cal_nav(
        &self,
        first: NaiveDate,
        last: NaiveDate,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        h_flex()
            .gap_2()
            .px_4()
            .py_2()
            .items_center()
            .border_b_1()
            .border_color(p.border)
            .child(
                Button::new("cal-today")
                    .icon(IconName::Calendar)
                    .label("Today")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.cal_today(cx))),
            )
            .child(
                Button::new("cal-prev")
                    .icon(IconName::ChevronLeft)
                    .small()
                    .ghost()
                    .tooltip("Back")
                    .on_click(cx.listener(|this, _, _, cx| this.cal_step(false, cx))),
            )
            .child(
                Button::new("cal-next")
                    .icon(IconName::ChevronRight)
                    .small()
                    .ghost()
                    .tooltip("Forward")
                    .on_click(cx.listener(|this, _, _, cx| this.cal_step(true, cx))),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title(self.cal.mode, first, last)),
            )
            .when(self.cal.loading, |d| {
                d.child(crate::ui::busy("Loading...", p))
            })
            .children(
                self.cal
                    .error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            )
    }

    /// The small month on the left, with week numbers like outlook.
    fn cal_side(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let anchor = self.cal.anchor();
        let today = Local::now().date_naive();
        let (sel_a, sel_b) = self.cal.days();
        let first = anchor.with_day(1).unwrap_or(anchor);
        let start = super::monday(first);
        let mut grid = v_flex().gap_0p5().child(h_flex().children(
            ["", "M", "T", "W", "T", "F", "S", "S"].map(|d| {
                div()
                    .w(crate::theme::spx(26.))
                    .text_xs()
                    .text_color(p.muted)
                    .text_center()
                    .child(d)
            }),
        ));
        for w in 0..6 {
            let week_start = start + Days::days(w * 7);
            let mut row = h_flex().child(
                div()
                    .w(crate::theme::spx(26.))
                    .text_xs()
                    .text_color(p.muted)
                    .text_center()
                    .child(week_start.iso_week().week().to_string()),
            );
            for d in 0..7 {
                let day = week_start + Days::days(d);
                let in_month = day.month() == first.month();
                let selected = day >= sel_a && day <= sel_b;
                let is_today = day == today;
                let raised = p.raised;
                row = row.child(
                    div()
                        .id(SharedString::from(format!("mini-{day}")))
                        .w(crate::theme::spx(26.))
                        .h(crate::theme::spx(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .rounded_full()
                        .cursor_pointer()
                        .text_color(if in_month { p.text } else { p.muted })
                        .when(selected && !is_today, |d| d.bg(p.selected))
                        .when(is_today, |d| d.bg(p.accent).text_color(p.on_accent))
                        .hover(move |s| s.bg(raised))
                        .on_click(cx.listener(move |this, _, _, cx| this.cal_goto(day, cx)))
                        .child(day.day().to_string()),
                );
            }
            grid = grid.child(row);
        }
        v_flex()
            .id("cal-side")
            // the small month is 8 cells wide, with bigger text it needs more then the pane
            .w(self.pane_size(settings::Pane::CalSide).max(crate::theme::spx(240.)))
            .flex_none()
            .h_full()
            // a long list of calendars scrolls, the grid stays where it is
            .overflow_y_scroll()
            .p_4()
            .gap_3()
            .bg(p.surface)
            .border_r_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(first.format("%B %Y").to_string()),
                    )
                    .child(
                        h_flex()
                            .child(
                                Button::new("mini-prev")
                                    .icon(IconName::ChevronUp)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cal_goto(first - Days::days(1), cx)
                                    })),
                            )
                            .child(
                                Button::new("mini-next")
                                    .icon(IconName::ChevronDown)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cal_goto(first + Days::days(32), cx)
                                    })),
                            ),
                    ),
            )
            .child(grid)
            .child(div().h(px(1.)).bg(p.border))
            // its own width at the left like the other rows; stretched over the pane the
            // label sat in the middle between the plus and the caret
            .child(h_flex().child(self.cal_add_button(cx)))
            .child(self.cal_fold_head(
                "fold-calendars",
                "My calendars",
                self.cal.calendars_folded,
                |s| s.cal.calendars_folded = !s.cal.calendars_folded,
                p,
                cx,
            ))
            .children(
                self.cal
                    .calendars
                    .iter()
                    .filter(|_| !self.cal.calendars_folded)
                    .enumerate()
                    .take(if self.cal.all_calendars {
                        super::MAX_CALENDARS_SHOWN
                    } else {
                        super::CALENDARS_FOLDED
                    })
                    .map(|(i, c)| {
                        let id = c.id.clone();
                        let on = !self.cal.hidden.contains(&c.id);
                        let gone = c.clone();
                        let this = cx.entity().downgrade();
                        let color = self.calendar_color(&c.id, p);
                        h_flex()
                            .id(("my-cal", i))
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_calendar(id.clone(), cx)
                            }))
                            // an own calendar can go, not the main one
                            .context_menu(move |menu, _, _| {
                                let (t, c) = (this.clone(), gone.clone());
                                if c.is_default || !c.can_edit {
                                    return menu.item(
                                        PopupMenuItem::new("The main calendar stays")
                                            .disabled(true),
                                    );
                                }
                                menu.item(
                                    PopupMenuItem::new("Remove calendar")
                                        .icon(IconName::Trash)
                                        .on_click(move |_, _, cx| {
                                            let c = c.clone();
                                            let _ =
                                                t.update(cx, |s, cx| s.ask_remove_calendar(c, cx));
                                        }),
                                )
                            })
                            .child(check_box(on, color))
                            .child(div().text_sm().truncate().child(c.name.clone()))
                    }),
            )
            .when(self.cal.calendars.len() > super::CALENDARS_FOLDED, |d| {
                let all = self.cal.all_calendars;
                let n = self.cal.calendars.len();
                d.child(
                    Button::new("cal-show-all")
                        .label(if all {
                            "Show less".to_string()
                        } else {
                            format!("Show all ({n})")
                        })
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cal.all_calendars = !this.cal.all_calendars;
                            cx.notify();
                        })),
                )
            })
            // the holidays shown, a line like a calendar of its own
            .children(
                self.settings
                    .general
                    .holiday_country
                    .as_deref()
                    .and_then(super::holidays::country_name)
                    .filter(|_| !self.cal.calendars_folded)
                    .map(|name| {
                        // a check box like the calendars above, off hides the chips
                        let on = !self.cal.holidays_hidden;
                        h_flex()
                            .id("my-cal-holidays")
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cal.holidays_hidden = !this.cal.holidays_hidden;
                                cx.notify();
                            }))
                            .child(check_box(on, p.muted))
                            .child(
                                div()
                                    .text_sm()
                                    .truncate()
                                    .child(format!("Holidays: {name}")),
                            )
                    }),
            )
            .children(self.dav_side(p, cx))
            .children(self.account_legend(p, cx))
    }

    /// Whose calendar this is, with a list to take an other account (it becomes the open
    /// account, like a click on it in the folder pane, and the calendar stays).
    /// "Groups: All" or "Groups: Work" next to All accounts, only with account groups:
    /// the combined calendar of all groups or of one, like All inboxes
    pub(super) fn cal_group_pick(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let groups = &self.settings.account_groups;
        if groups.is_empty() {
            return None;
        }
        let picks: Vec<(Option<String>, String)> = std::iter::once((None, "All groups".to_owned()))
            .chain(groups.groups.iter().map(|g| (Some(g.id.clone()), g.name.clone())))
            .collect();
        let now = groups.calendar_group().map(|g| g.id.clone());
        let label = match groups.calendar_group() {
            Some(g) => format!("Groups: {}", g.name),
            None => "Groups: All".to_owned(),
        };
        let this = cx.entity().downgrade();
        Some(
            Button::new("cal-group")
                .icon(IconName::Users)
                .label(label)
                .small()
                .ghost()
                .tooltip("Which account group the combined calendar shows")
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    picks.iter().fold(menu, |menu, (id, name)| {
                        let (t, pick) = (this.clone(), id.clone());
                        menu.item(PopupMenuItem::new(name.clone()).checked(*id == now).on_click(
                            move |_, _, cx| {
                                let pick = pick.clone();
                                let _ = t.update(cx, |s, cx| s.set_calendar_group(pick, cx));
                            },
                        ))
                    })
                })
                .into_any_element(),
        )
    }

    /// A heading in the left pane that folds what is under it, with its chevron.
    fn cal_fold_head(
        &self,
        id: &'static str,
        title: &'static str,
        folded: bool,
        toggle: fn(&mut Shell),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let hover = p.raised;
        h_flex()
            .id(id)
            .gap_1()
            .items_center()
            .px_1()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
                cx.notify();
            }))
            .child(div().text_color(p.muted).child(if folded {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            }))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
    }

    /// With more accounts in one calendar: which colour is which account, by its label.
    fn account_legend(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.settings.general.combined_calendar || self.others.is_empty() {
            return None;
        }
        let main = self
            .cal
            .calendars
            .first()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        // (key in hidden_accounts, name, colour); "" is the open account
        let mut rows: Vec<(String, String, gpui::Hsla)> = vec![(
            String::new(),
            self.account_name(&self.active_id),
            self.calendar_color(&main, p),
        )];
        for id in self.ordered_accounts() {
            if id == self.active_id {
                continue;
            }
            if self.others.iter().any(|o| o.id == id) && self.in_calendar_group(&id) {
                let color = self.calendar_color(&format!("acct:{id}"), p);
                rows.push((id.clone(), self.account_name(&id), color));
            }
        }
        let folded = self.cal.accounts_folded;
        let mut legend = v_flex().gap_1p5().pt_4().child(self.cal_fold_head(
            "fold-accounts",
            "Accounts",
            folded,
            |s| s.cal.accounts_folded = !s.cal.accounts_folded,
            p,
            cx,
        ));
        if folded {
            return Some(legend);
        }
        // a click hides that account's meetings, again shows them
        let hover = p.raised;
        for (i, (key, name, color)) in rows.into_iter().enumerate() {
            let off = self.cal.hidden_accounts.contains(&key);
            legend = legend.child(
                h_flex()
                    .id(("cal-legend", i))
                    .gap_2()
                    .items_center()
                    .px_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .tooltip(move |window, cx| {
                        let tip = if off {
                            "Show its meetings"
                        } else {
                            "Hide its meetings"
                        };
                        gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.cal.hidden_accounts.remove(&key) {
                            this.cal.hidden_accounts.insert(key.clone());
                        }
                        this.cal.apply_filter();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(12.))
                            .rounded_sm()
                            .border_2()
                            .border_color(color)
                            .when(!off, |d| d.bg(color)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .when(off, |d| d.text_color(p.muted))
                            .child(name),
                    ),
            );
        }
        Some(legend)
    }

    /// Day, work week and week: the all day row and the hours.
    /// The calendars side by side for one day, like the split view of outlook: own
    /// calendars that are shown, then the other accounts that have meetings.
    fn cal_split(&self, day: NaiveDate, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut cols: Vec<(String, String)> = self
            .cal
            .calendars
            .iter()
            .filter(|c| !self.cal.hidden.contains(&c.id))
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        for e in &self.cal.all {
            if let Some(acct) = super::foreign_account(&e.calendar_id)
                && !cols.iter().any(|(id, _)| *id == e.calendar_id)
            {
                let name = self
                    .others
                    .iter()
                    .find(|o| o.id == acct)
                    .map(|o| o.label())
                    .unwrap_or_else(|| "Other account".into());
                cols.push((e.calendar_id.clone(), name));
            }
        }
        cols.truncate(8);
        if cols.is_empty() {
            // only the hours and nothing else looked broken, say why it is empty
            let text = if self.cal.calendars.is_empty() {
                "No calendars yet. Sign in, or wait until they are loaded."
            } else {
                "All calendars are switched off. Switch one on under My calendars."
            };
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .p_8()
                .text_color(p.muted)
                .child(div().text_lg().child("Split view"))
                .child(div().text_sm().child(text));
        }
        let start = local_midnight(day);
        let is_today = day == Local::now().date_naive();
        let col_px = self.cal_col_px(cols.len());
        let mut head = h_flex().child(self.cal_zone_head(p));
        let mut all_day = h_flex().child(div().w(px(self.cal_gutter())).flex_none());
        let mut columns = h_flex().items_start().child(self.cal_hours(day, p));
        for (id, name) in &cols {
            let color = self.calendar_color(id, p);
            head = head.child(
                v_flex()
                    .flex_1()
                    .min_w(px(fit::MIN_DAY_COL))
                    .px_2()
                    .py_1()
                    .border_l_1()
                    .border_color(p.border)
                    .border_t_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(div().size(px(10.)).rounded_sm().bg(color))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(SharedString::from(name.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .child(day.format("%A %-d %B").to_string()),
                    ),
            );
            let mut cell = v_flex()
                .flex_1()
                .min_w(px(fit::MIN_DAY_COL))
                .gap_0p5()
                .p_0p5()
                .min_h(px(24.))
                .border_l_1()
                .border_color(p.border);
            for i in all_day_on(&self.cal.events, start) {
                if self.cal.events[i].calendar_id == *id {
                    cell = cell.child(self.cal_chip(i, &self.cal.events[i], p, cx));
                }
            }
            all_day = all_day.child(cell);
            columns = columns.child(self.cal_day_column(
                day,
                start,
                is_today,
                Some(id),
                col_px,
                p,
                cx,
            ));
        }
        self.cal_frame(head, all_day, columns, cols.len(), p, cx)
    }

    fn cal_grid(
        &self,
        first: NaiveDate,
        last: NaiveDate,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.cal.split {
            return self.cal_split(first, p, cx);
        }
        let days: Vec<NaiveDate> = first.iter_days().take_while(|d| *d <= last).collect();
        let today = Local::now().date_naive();
        let col_w = fit::col_width(self.cal.grid_width.get(), self.cal_gutter(), days.len());
        let col_px = self.cal_col_px(days.len());
        let mut head = h_flex().child(self.cal_zone_head(p));
        let mut all_day = h_flex().child(div().w(px(self.cal_gutter())).flex_none());
        let mut columns = h_flex().items_start().child(self.cal_hours(first, p));
        for day in &days {
            let day = *day;
            let start = local_midnight(day);
            let is_today = day == today;
            head = head.child(
                v_flex()
                    .flex_1()
                    .min_w(px(fit::MIN_DAY_COL))
                    .px_2()
                    .py_1()
                    .border_l_1()
                    .border_color(p.border)
                    .when(is_today, |d| d.border_t_2().border_color(p.accent))
                    .child(
                        div()
                            .text_xl()
                            .text_color(if is_today { p.accent } else { p.text })
                            .font_weight(if is_today {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(day.day().to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(if is_today { p.accent } else { p.muted })
                            .child(fit::day_name(day, col_w)),
                    ),
            );
            let mut cell = v_flex()
                .flex_1()
                .min_w(px(fit::MIN_DAY_COL))
                .gap_0p5()
                .p_0p5()
                .min_h(px(24.))
                .border_l_1()
                .border_color(p.border);
            for i in all_day_on(&self.cal.events, start) {
                cell = cell.child(self.cal_chip(i, &self.cal.events[i], p, cx));
            }
            cell = cell.children(self.holiday_chips(day, p));
            all_day = all_day.child(cell);
            let column = self.cal_day_column(day, start, is_today, None, col_px, p, cx);
            columns = columns.child(column);
        }
        self.cal_frame(head, all_day, columns, days.len(), p, cx)
    }

    /// Head, all day row and the hours under each other. Too many columns for the
    /// width: it all scrolls sideways together, the columns keep their minimum.
    fn cal_frame(
        &self,
        head: Div,
        all_day: Div,
        columns: Div,
        n: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let need = self.cal_gutter() + n as f32 * fit::MIN_DAY_COL;
        v_flex().flex_1().min_h_0().size_full().child(
            div()
                .id("cal-hscroll")
                .relative()
                .size_full()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(self.cal_measure(cx))
                .child(
                    v_flex()
                        .h_full()
                        .w_full()
                        .min_w(px(need))
                        .child(head.border_b_1().border_color(p.border))
                        .child(all_day.border_b_1().border_color(p.border))
                        .child(
                            div()
                                .id("cal-scroll")
                                .flex_1()
                                .min_h_0()
                                .child(columns)
                                // a real scrollbar, there was none to see or drag
                                .overflow_y_scrollbar()
                                .track_scroll(&self.cal.scroll),
                        ),
                ),
        )
    }

    fn cal_zone(&self) -> Option<(chrono_tz::Tz, String)> {
        let name = self.settings.general.second_time_zone.as_deref()?;
        super::zones::parse(Some(name)).map(|tz| (tz, super::zones::short_name(name)))
    }

    /// width of the hours on the left: one column, two with a second time zone
    pub(super) fn cal_gutter(&self) -> f32 {
        if self.cal_zone().is_some() {
            TIME_COL * 2. * crate::theme::text_scale()
        } else {
            TIME_COL * crate::theme::text_scale()
        }
    }

    /// Above the hours: empty, or the names of both zones.
    fn cal_zone_head(&self, p: &Palette) -> Div {
        let Some((_, name)) = self.cal_zone() else {
            return div().w(crate::theme::spx(TIME_COL)).flex_none();
        };
        let label = |t: String| {
            div()
                .w(crate::theme::spx(TIME_COL))
                .pr_2()
                .text_xs()
                .text_color(p.muted)
                .text_right()
                .truncate()
                .child(t)
        };
        h_flex()
            .flex_none()
            .items_end()
            .pb_1()
            .child(label(name))
            .child(label("Here".into()))
    }

    /// The hours on the left; with a second time zone its times stand before ours.
    fn cal_hours(&self, day: NaiveDate, p: &Palette) -> Div {
        let zone = self.cal_zone();
        let cell = |t: String| {
            div()
                .w(crate::theme::spx(TIME_COL))
                .h(px(hour_h()))
                .pr_2()
                .text_xs()
                .text_color(p.muted)
                .text_right()
                .child(t)
        };
        let mut col = v_flex().flex_none();
        for h in 0..24 {
            let mut row = h_flex();
            if let Some((tz, _)) = zone {
                row = row.child(cell(super::zones::hour_in(tz, day, h)));
            }
            col = col.child(row.child(cell(format!("{h:02}:00"))));
        }
        col
    }

    #[allow(clippy::too_many_arguments)]
    fn cal_day_column(
        &self,
        day: NaiveDate,
        start: i64,
        is_today: bool,
        only: Option<&str>,
        width: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let mut col = div()
            .id(SharedString::from(format!(
                "col-{day}-{}",
                only.unwrap_or_default()
            )))
            .relative()
            .flex_1()
            .min_w(px(fit::MIN_DAY_COL))
            .h(px(hour_h() * 24.))
            .border_l_1()
            .border_color(p.border)
            // outside working hours a bit darker, under the rest
            .children(self.cal_off_hours(day, p))
            // the half hours: click selects, double click is a new event there
            .children(self.cal_slots(day, p, cx));
        for h in 0..24 {
            col = col.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(h as f32 * hour_h()))
                    .h(px(1.))
                    .bg(p.border),
            );
        }
        col = self.cal_day_events(col, day, start, only, width, p, cx);
        if is_today {
            let now = Local::now();
            let min = (now.hour() * 60 + now.minute()) as f32;
            col = col.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(min / 60. * hour_h()))
                    .h(px(2.))
                    .bg(p.accent),
            );
        }
        // last, so it lies over the events while one is dragged
        col.children(self.cal_drag_layer(day, only, p, cx))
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

    /// An event in the time grid, `w` and `h` its size in px.
    pub(super) fn cal_block(
        &self,
        i: usize,
        e: &Event,
        (w, h): (f32, f32),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bg, bar) = self.cal_colors(e, p);
        let id = e.id.clone();
        let open = self.cal.open.as_deref() == Some(e.id.as_str());
        // outlook puts "Canceled:" in the subject itself already
        let title = e.subject.clone();
        // not answered yet: open like outlook, only a line around it
        let invite = e.response == Response::NotResponded && !e.is_organizer;
        let menu_ev = e.clone();
        let drag_ev = e.clone();
        let this = cx.entity().downgrade();
        // one line cut with ... unless the block is tall and wide, never a letter per line
        let lines = ((h - 4.) / 16.).floor().clamp(1., 6.) as usize;
        let multi = e.end - e.start > 3600 && w >= 90. && lines >= 2;
        let narrow = w < 40.;
        // the icon only when there is still room for some text next to it
        let icon = e.is_recurring && w >= 72.;
        let tip = SharedString::from(format!(
            "{}\n{} - {}",
            e.subject,
            time_label(e.start),
            time_label(e.end)
        ));
        v_flex()
            .id(("cal-ev", i))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    // no stop here: the slot under it gets the press too and tells
                    // where the event was grabbed
                    this.cal_drag_start(&drag_ev, cx);
                }),
            )
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .when(narrow, |d| d.px_0p5())
            .when(!narrow, |d| d.px_1p5())
            // a quarter hour is low: no padding and a tight line, else the text is cut
            .when(h < 20., |d| d.py_0().line_height(px(12.)))
            .when(h >= 20., |d| d.py_0p5())
            .when(invite, |d| d.bg(p.surface).border_1().border_color(bar))
            .when(!invite, |d| d.bg(bg))
            .when(narrow, |d| d.border_l_2())
            .when(!narrow, |d| d.border_l_4())
            .border_color(bar)
            .when(open, |d| d.border_1().border_color(p.text))
            .cursor_pointer()
            .text_xs()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.cal.form = None;
                this.cal.open = Some(id.clone());
                cx.notify();
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(multi, |d| d.line_clamp(lines).text_ellipsis())
                            .when(!multi, |d| d.truncate())
                            .when(e.response == Response::Declined || e.is_cancelled, |d| {
                                d.line_through()
                            })
                            .child(title),
                    )
                    .when(icon, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(p.muted)
                                .child(IconName::RefreshCw),
                        )
                    }),
            )
            .when(!e.location.is_empty() && multi && h >= 40., |d| {
                d.child(
                    div()
                        .text_color(p.muted)
                        .truncate()
                        .child(e.location.clone()),
                )
            })
            .context_menu(move |menu, window, cx| {
                super::menu::event_menu(menu, &menu_ev, &this, window, cx)
            })
    }

    /// An all day event, or one in the month view.
    fn cal_chip(
        &self,
        i: usize,
        e: &Event,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bg, bar) = self.cal_colors(e, p);
        let id = e.id.clone();
        let menu_ev = e.clone();
        let this = cx.entity().downgrade();
        let label = if e.all_day {
            e.subject.clone()
        } else {
            format!("{} {}", time_label(e.start), e.subject)
        };
        div()
            .id(("cal-chip", i))
            .px_1p5()
            .bg(bg)
            .border_l_2()
            .border_color(bar)
            .rounded_sm()
            .text_xs()
            .truncate()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.cal.form = None;
                this.cal.open = Some(id.clone());
                cx.notify();
            }))
            .child(label)
            // the same menu as in the time grid: answer, edit, cancel...
            .context_menu(move |menu, window, cx| {
                super::menu::event_menu(menu, &menu_ev, &this, window, cx)
            })
    }

    fn cal_month(&self, first: NaiveDate, p: &Palette, cx: &mut Context<Self>) -> Div {
        let today = Local::now().date_naive();
        let month = (first + Days::days(15)).month();
        let mut weeks = v_flex().flex_1().min_h_0().child(
            h_flex().children(
                [
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                    "Sunday",
                ]
                .map(|d| {
                    // 5 px: in line with the day numbers under it (padding plus border)
                    div()
                        .flex_1()
                        .px(px(5.))
                        .py_1()
                        .text_xs()
                        .text_color(p.muted)
                        .child(d)
                }),
            ),
        );
        for w in 0..6 {
            let mut row = h_flex()
                .flex_1()
                .items_start()
                .border_t_1()
                .border_color(p.border);
            for d in 0..7 {
                let day = first + Days::days(w * 7 + d);
                let start = local_midnight(day);
                let end = start + 24 * 3600;
                let mut cell = v_flex()
                    .id(SharedString::from(format!("month-{day}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_1()
                    .gap_0p5()
                    .border_l_1()
                    .border_color(p.border)
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        if ev.click_count() >= 2 {
                            this.new_event(Some(day), window, cx);
                        }
                    }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if day == today {
                                p.accent
                            } else if day.month() == month {
                                p.text
                            } else {
                                p.muted
                            })
                            .when(day == today, |d| d.font_weight(FontWeight::BOLD))
                            .child(day.day().to_string()),
                    );
                cell = cell.children(self.holiday_chips(day, p));
                let mut shown = 0;
                let mut more = 0;
                for (i, e) in self.cal.events.iter().enumerate() {
                    if e.start < end && e.end > start {
                        if shown < 3 {
                            cell = cell.child(self.cal_chip(i, e, p, cx));
                            shown += 1;
                        } else {
                            more += 1;
                        }
                    }
                }
                if more > 0 {
                    // a click shows that day, like outlook, it was plain text before
                    let accent = p.accent;
                    cell = cell.child(
                        div()
                            .id(SharedString::from(format!("month-more-{day}")))
                            .px_2()
                            .rounded_sm()
                            .text_xs()
                            .text_color(p.muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(accent).underline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.cal.anchor = Some(day);
                                this.cal_mode(CalMode::Day, cx);
                            }))
                            .child(format!("+{more} more")),
                    );
                }
                row = row.child(cell);
            }
            weeks = weeks.child(row);
        }
        weeks
    }

    pub(crate) fn cal_event_panel(
        &self,
        e: &Event,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        // the day on one line, the hours under it: in one line it broke at a random place
        let (when, hours) = if e.all_day {
            let day = chrono::DateTime::from_timestamp(e.start, 0)
                .map(|t| t.format("%A %-d %B %Y").to_string())
                .unwrap_or_default();
            (day, "All day".to_owned())
        } else {
            let local = |ts: i64| chrono::DateTime::from_timestamp(ts, 0).map(|t| t.with_timezone(&Local));
            let day = local(e.start)
                .map(|t| t.format("%A %-d %B %Y").to_string())
                .unwrap_or_default();
            // over midnight: the end day too, else 23:00 – 01:00 reads like a mistake
            let other_day = match (local(e.start), local(e.end)) {
                (Some(a), Some(b)) => a.date_naive() != b.date_naive(),
                _ => false,
            };
            let end = match local(e.end) {
                Some(b) if other_day => format!("{} {}", b.format("%a %-d %b"), time_label(e.end)),
                _ => time_label(e.end),
            };
            (day, format!("{} – {end}", time_label(e.start)))
        };
        // the given answer is selected like a segment, not filled in the accent: Join is
        // the one accent button of the panel. Only the chosen one has a check, so the
        // three fit on one line in the narrow panel
        let answer = |label: &'static str, r: Response, cx: &mut Context<Self>| {
            let ev = e.clone();
            let on = e.response == r;
            Button::new(SharedString::from(format!("answer-{label}")))
                .when(on, |b| b.icon(IconName::Check))
                .label(label)
                .small()
                .outline()
                .selected(on)
                .on_click(cx.listener(move |this, _, _, cx| this.cal_answer(&ev, r, cx)))
        };
        // a meeting of another account goes trough that account its session
        let can_answer = e.can_answer();
        let del_ev = e.clone();
        let del_label = super::RemoveKind::of(e).label();
        let organizer = e.is_organizer;
        // your own meeting: change it here, like the menu offers
        let can_edit = organizer && !e.is_cancelled && !can_answer;
        let edit_ev = e.clone();
        let remove_button = |cx: &mut Context<Self>| {
            let del_ev = del_ev.clone();
            Button::new("cal-delete")
                .icon(IconName::Trash)
                .label(del_label)
                .small()
                .danger().outline()
                .on_click(cx.listener(move |this, _, _, cx| this.cal_delete(&del_ev, cx)))
        };
        let attendees = e
            .attendees
            .iter()
            .take(30)
            .enumerate()
            .map(|(i, a)| {
                let state = match a.response {
                    Response::Accepted => "accepted",
                    Response::TentativelyAccepted => "maybe",
                    Response::Declined => "declined",
                    _ => "",
                };
                let name = if a.name.is_empty() {
                    &a.address
                } else {
                    &a.name
                };
                h_flex()
                    .gap_2()
                    .child(super::super::views::avatar::avatar(
                        name,
                        self.photos.get(&a.address),
                        20.,
                        self.scale,
                    ))
                    .child(
                        div()
                            .text_sm()
                            .min_w_0()
                            .child(sel_text(("cal-ev-person", i), name)),
                    )
                    .child(div().text_xs().text_color(p.muted).child(state))
            })
            .collect::<Vec<_>>();
        // in the overlay of the next meeting it fills that panel, else 340 at the side
        let wide = self.meeting_panel.as_deref() == Some(e.id.as_str());
        v_flex()
            .id("cal-event-panel")
            .when(wide, |d| d.w_full())
            .when(!wide, |d| d.w(self.pane_size(settings::Pane::CalEvent)))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .p_5()
            .gap_3()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .justify_between()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(sel_text("cal-ev-subject", &e.subject)),
                    )
                    .child(
                        Button::new("cal-close")
                            .icon(IconName::X)
                            .small()
                            .ghost()
                            .tooltip("Close (Esc)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cal.open = None;
                                // also the next meeting opened from above the ribbon
                                this.meeting_panel = None;
                                cx.notify();
                            })),
                    ),
            )
            .children(
                e.online_meeting_url
                    .as_deref()
                    .map(|url| self.cal_teams_block(url, &e.calendar_id, p, cx)),
            )
            // the facts in rows with an icon in front, like outlook
            .child(info_row(
                IconName::Clock,
                v_flex()
                    .child(div().text_sm().child(sel_text("cal-ev-when", &when)))
                    .child(div().text_sm().child(sel_text("cal-ev-hours", &hours)))
                    .when(e.is_recurring, |d| {
                        d.child(div().text_xs().text_color(p.muted).child("Recurring"))
                    }),
                p,
            ))
            .when(!e.location.is_empty(), |d| {
                let loc = e.location.clone();
                let loc_account = self.account_of_calendar(&e.calendar_id);
                let link = mail::format::safe_link(loc.trim());
                d.child(info_row(
                    IconName::MapPin,
                    match link {
                        // a link as location: its site, a click opens it
                        Some(url) => {
                            let site = site_of(&url);
                            div().child(
                                Button::new("cal-location")
                                    .label(site)
                                    .link()
                                    .small()
                                    .tooltip(url.clone())
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_link_of(&url, &loc_account, cx)
                                        }),
                                    ),
                            )
                        }
                        None => div().text_sm().child(sel_text("cal-ev-loc", &loc)),
                    },
                    p,
                ))
            })
            .when(e.is_cancelled, |d| {
                d.child(info_row(
                    IconName::TriangleAlert,
                    div()
                        .text_sm()
                        .text_color(p.danger)
                        .child("The organizer cancelled this meeting"),
                    p,
                ))
            })
            .when(can_answer, |d| {
                let state = match e.response {
                    Response::Accepted => "Accepted",
                    Response::TentativelyAccepted => "Tentative",
                    Response::Declined => "Declined",
                    _ => "Not answered",
                };
                let series = if e.in_series() {
                    " · part of a series"
                } else {
                    ""
                };
                d.child(info_row(
                    IconName::CircleCheck,
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("Your answer: {state}{series}")),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(answer("Accept", Response::Accepted, cx))
                                .child(answer("Tentative", Response::TentativelyAccepted, cx))
                                .child(answer("Decline", Response::Declined, cx)),
                        )
                        // Remove with the answers, alone in the corner it was easy to miss
                        .child(h_flex().child(remove_button(cx))),
                    p,
                ))
            })
            // whose calendar: with more accounts in one view the event says which one
            .child(info_row(
                IconName::Calendar,
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(sel_text("cal-ev-owner", &self.event_owner_line(e))),
                p,
            ))
            .when(!e.organizer.is_empty(), |d| {
                d.child(info_row(
                    IconName::User,
                    div().text_sm().child(sel_text(
                        "cal-ev-org",
                        &if e.is_organizer && !can_answer {
                            "You organize this".to_owned()
                        } else {
                            format!("{} invited you", e.organizer)
                        },
                    )),
                    p,
                ))
            })
            .when(!e.preview.is_empty(), |d| {
                // the text of the invite: selectable, its links clickable
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .pt_2()
                        .border_t_1()
                        .border_color(p.border)
                        // not a scroll area of its own: inside the scrolling panel a drag
                        // scrolled in stead of selecting
                        .child(
                            crate::ai::answer_view(
                                "cal-event-text",
                                &super::clean_preview(&e.preview),
                            )
                            .scrollable(false),
                        ),
                )
            })
            .when(!attendees.is_empty(), |d| {
                d.child(div().text_xs().text_color(p.muted).child("People"))
                    .child(v_flex().gap_1().children(attendees))
            })
            .child(div().flex_1())
            // an invite has Remove up with the answers, the rest here
            .when(!can_answer, |d| {
                d.child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .when(can_edit, |d| {
                            d.child(
                                Button::new("cal-edit")
                                    .icon(IconName::Pencil)
                                    .label("Edit")
                                    .small()
                                    .outline()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.edit_event(&edit_ev, window, cx)
                                    })),
                            )
                        })
                        .child(remove_button(cx)),
                )
            })
            .into_any_element()
    }

    fn cal_form_panel(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(f) = self.cal.form.as_ref() else {
            return div();
        };
        let label = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        v_flex()
            .w(px(360.))
            .flex_none()
            .min_h(gpui::relative(1.))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                this.cal_form_key(ev, window, cx)
            }))
            .p_5()
            .gap_2()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.border)
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                if f.editing.is_some() {
                    "Edit event"
                } else {
                    "New event"
                },
            ))
            .children(self.cal_teams_toggle(p, cx))
            .child(Input::new(&f.subject).small())
            .child(label("Day"))
            .child(DatePicker::new(&f.day).small())
            .when(!f.all_day, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .child(label("From"))
                                .child(Select::new(&f.from).small()),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .child(label("To"))
                                .child(Select::new(&f.to).small()),
                        ),
                )
            })
            .child(
                h_flex().gap_4().child(
                    gpui_kit::component::checkbox::Checkbox::new("ev-all-day")
                        .label("All day")
                        .checked(f.all_day)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            if let Some(f) = this.cal.form.as_mut() {
                                f.all_day = *on;
                            }
                            cx.notify();
                        })),
                ),
            )
            .children(self.dav_target_pick(p, cx))
            .children(self.cal_repeat_row(p, cx))
            .child(label("People"))
            .child(self.cal_people_field(p, cx))
            .children(self.sched_view(p, cx))
            .child(label("Location"))
            .child(Input::new(&f.place).small())
            .child(self.cal_description(&f.description, p, cx))
            .children(
                f.error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("ev-cancel")
                            .label("Cancel")
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cal.form = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ev-save")
                            .icon(IconName::Send)
                            .label(if f.busy { "Saving..." } else { "Save" })
                            .small()
                            .primary()
                            .disabled(f.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.save_event(cx))),
                    ),
            )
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
            return format!("{} · {}", a.name, c.name);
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
