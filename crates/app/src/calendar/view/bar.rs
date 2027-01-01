// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The buttons and chips above the calendar.

use lang::{tr, trc};
use super::*;

impl Shell {
    /// Filter, like outlook: declined and canceled away, only meetings or only own
    /// appointments, one category.
    /// A second time zone next to the hours, like outlook has it.
    pub(in crate::calendar) fn cal_zone_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let current = self.settings.general.second_time_zone.clone();
        let this = cx.entity().downgrade();
        Button::new("cal-zone")
            .icon(IconName::Globe)
            .label(tr!("Time zone"))
            .small()
            .when(current.is_some(), |b| b.outline())
            .when(current.is_none(), |b| b.ghost())
            .tooltip(tr!("A second time zone next to the hours"))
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
                let mut m = menu.item(pick(tr!("Only my time zone"), None)).separator();
                for (name, label) in super::super::zones::ZONES {
                    m = m.item(pick(lang::text(label), Some(name)));
                }
                m
            })
    }

    /// The public holidays of a day as chips (Settings: the chosen country).
    pub(super) fn holiday_chips(&self, day: NaiveDate, p: &Palette) -> Vec<Div> {
        let Some(country) = self.settings.general.holiday_country.as_deref() else {
            return Vec::new();
        };
        if self.cal.holidays_hidden {
            return Vec::new();
        }
        super::super::holidays::on_day(country, day)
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
    pub(super) fn cal_add_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let this = cx.entity().downgrade();
        let current = self.settings.general.holiday_country.clone();
        Button::new("cal-add")
            .icon(IconName::Plus)
            .label(tr!("Add calendar"))
            .small()
            .ghost()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let mut m = menu
                    .item(
                        PopupMenuItem::new(tr!("New calendar"))
                            .icon(IconName::CalendarPlus)
                            .on_click(move |_, window, cx| {
                                let _ = t.update(cx, |s, cx| s.ask_new_calendar(window, cx));
                            }),
                    )
                    .separator()
                    .label(tr!("Holidays"));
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
                m = m.item(pick(tr!("No holidays"), None));
                for (code, name) in super::super::holidays::COUNTRIES {
                    m = m.item(pick(lang::text(name), Some(code)));
                }
                m.separator().item(
                    PopupMenuItem::new(tr!("Shared calendar (on the web)"))
                        .icon(IconName::ExternalLink)
                        .on_click(|_, _, cx| {
                            cx.open_url("https://outlook.office.com/calendar/addcalendar")
                        }),
                )
            })
    }

    pub(in crate::calendar) fn cal_filter_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use super::super::{CalFilter, Only};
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
            .label(tr!("Filter"))
            .small()
            .when(f.is_on(), |b| b.outline())
            .when(!f.is_on(), |b| b.ghost())
            .tooltip(tr!("Show only some of the events"))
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
                        tr!("All events").into(),
                        f.only == Only::All,
                        Box::new(|f| f.only = Only::All),
                    ))
                    .item(set(
                        tr!("Only meetings (with others)").into(),
                        f.only == Only::Meetings,
                        Box::new(|f| f.only = Only::Meetings),
                    ))
                    .item(set(
                        tr!("Only my appointments").into(),
                        f.only == Only::Appointments,
                        Box::new(|f| f.only = Only::Appointments),
                    ))
                    .separator()
                    .item(set(
                        tr!("Hide declined").into(),
                        f.hide_declined,
                        Box::new(|f| f.hide_declined = !f.hide_declined),
                    ))
                    .item(set(
                        tr!("Hide canceled").into(),
                        f.hide_canceled,
                        Box::new(|f| f.hide_canceled = !f.hide_canceled),
                    ));
                if !cats.is_empty() {
                    m = m.separator().label(tr!("Category"));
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
                    tr!("Clear the filter").into(),
                    false,
                    Box::new(|f| *f = CalFilter::default()),
                ))
            })
    }

    /// "New event" with a drop down for the other things to make, like outlook.
    pub(in crate::calendar) fn cal_new_button(&self, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        // the big ribbon: a tile like New mail, the arrow as a narrow part of it
        let big = crate::ribbon::is_big();
        let main = if big {
            crate::ribbon::large("cal-new", IconName::CalendarPlus, tr!("New event"))
        } else {
            Button::new("cal-new")
                .icon(IconName::Plus)
                .label(tr!("New event"))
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
                    .tooltip(tr!("Plan a meeting or an appointment"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_event(None, window, cx))),
            )
            .child(
                more.primary()
                    .tooltip(tr!("Other things to make"))
                    .dropdown_menu(move |menu, _, _| {
                        // only calendar things here, a new mail is on the Mail page
                        let (a, t) = (this.clone(), this.clone());
                        menu.item(
                            PopupMenuItem::new(tr!("Event"))
                                .icon(IconName::Calendar)
                                .on_click(move |_, window, cx| {
                                    let _ = a.update(cx, |s, cx| s.new_event(None, window, cx));
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr!("Teams meeting"))
                                .icon(IconName::Video)
                                .on_click(move |_, window, cx| {
                                    let _ = t.update(cx, |s, cx| s.new_teams_meeting(window, cx));
                                }),
                        )
                    }),
            )
    }

    pub(super) fn cal_nav(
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
                    .label(tr!("Today"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.cal_today(cx))),
            )
            .child(
                Button::new("cal-prev")
                    .icon(IconName::ChevronLeft)
                    .small()
                    .ghost()
                    .tooltip(tr!("Back"))
                    .on_click(cx.listener(|this, _, _, cx| this.cal_step(false, cx))),
            )
            .child(
                Button::new("cal-next")
                    .icon(IconName::ChevronRight)
                    .small()
                    .ghost()
                    .tooltip(trc!("calendar|Forward"))
                    .on_click(cx.listener(|this, _, _, cx| this.cal_step(true, cx))),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title(self.cal.mode, first, last)),
            )
            .when(self.cal.loading, |d| {
                d.child(crate::ui::busy(tr!("Loading..."), p))
            })
            .children(
                self.cal
                    .error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            )
    }
}
