// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The panel of one event and the form of a new one.

use lang::{tr, trc};
use super::*;

impl Shell {
    pub(crate) fn cal_event_panel(
        &self,
        e: &Event,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        // the day on one line, the hours under it: in one line it broke at a random place
        let (when, hours) = if e.all_day {
            let (first, last) = super::super::days::all_day_dates(e);
            let hours = if last > first {
                tr!("All day, until {day}", day = last.format_localized(lang::date("%a %-d %b"), lang::locale()))
            } else {
                tr!("All day").to_owned()
            };
            (first.format_localized(lang::date("%A %-d %B %Y"), lang::locale()).to_string(), hours)
        } else {
            let local = |ts: i64| chrono::DateTime::from_timestamp(ts, 0).map(|t| t.with_timezone(&Local));
            let day = local(e.start)
                .map(|t| t.format_localized(lang::date("%A %-d %B %Y"), lang::locale()).to_string())
                .unwrap_or_default();
            // over midnight: the end day too, else 23:00 – 01:00 reads like a mistake
            let other_day = match (local(e.start), local(e.end)) {
                (Some(a), Some(b)) => a.date_naive() != b.date_naive(),
                _ => false,
            };
            let end = match local(e.end) {
                Some(b) if other_day => format!("{} {}", b.format_localized(lang::date("%a %-d %b"), lang::locale()), time_label(e.end)),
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
        let del_label = super::super::RemoveKind::of(e).label();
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
                    .child(super::super::super::views::avatar::avatar(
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
        let text = v_flex()
            .id("cal-event-panel")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .p_5()
            .gap_3()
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
                            .tooltip(tr!("Close (Esc)"))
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
                        d.child(div().text_xs().text_color(p.muted).child(tr!("Recurring")))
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
                        .child(tr!("The organizer cancelled this meeting")),
                    p,
                ))
            })
            .when(can_answer, |d| {
                let state = match e.response {
                    Response::Accepted => tr!("Accepted"),
                    Response::TentativelyAccepted => tr!("Tentative"),
                    Response::Declined => tr!("Declined"),
                    _ => tr!("Not answered"),
                };
                let series = if e.in_series() {
                    tr!(" · part of a series")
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
                                .child(tr!("Your answer: {state}{series}", state = state, series = series)),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(answer(tr!("Accept"), Response::Accepted, cx))
                                .child(answer(tr!("Tentative"), Response::TentativelyAccepted, cx))
                                .child(answer(tr!("Decline"), Response::Declined, cx)),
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
                            tr!("You organize this").to_owned()
                        } else {
                            tr!("{organizer} invited you", organizer = e.organizer)
                        },
                    )),
                    p,
                ))
            })
            .when_some(self.event_text(e), |d, text| {
                // the text of the invite: selectable, its links clickable
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .pt_2()
                        .border_t_1()
                        .border_color(p.border)
                        .child(super::super::event_text::event_text_view(text)),
                )
            })
            .when(!attendees.is_empty(), |d| {
                d.child(div().text_xs().text_color(p.muted).child(tr!("People")))
                    .child(v_flex().gap_1().children(attendees))
            })
            // a long text can scroll above the assistant card
            .when(!wide, |d| d.child(div().flex_none().h(gpui::px(self.float_event_room(!can_answer)))));
        v_flex()
            .when(wide, |d| d.w_full())
            .when(!wide, |d| d.w(self.pane_size(settings::Pane::CalEvent)))
            .flex_none()
            .h_full()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.border)
            .child(text)
            // not in the scroll: under a long text the buttons were out of view
            // an invite has Remove up with the answers, the rest here
            .when(!can_answer, |d| {
                d.child(
                    h_flex()
                        .flex_none()
                        .px_5()
                        .pb_5()
                        .justify_end()
                        .gap_2()
                        .when(can_edit, |d| {
                            d.child(
                                Button::new("cal-edit")
                                    .icon(IconName::Pencil)
                                    .label(tr!("Edit"))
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

    pub(super) fn cal_form_panel(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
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
                    tr!("Edit event")
                } else {
                    tr!("New event")
                },
            ))
            .children(self.cal_teams_toggle(p, cx))
            .child(Input::new(&f.subject).small())
            .child(
                h_flex()
                    .gap_2()
                    .child(v_flex().flex_1().child(label(tr!("Day"))).child(DatePicker::new(&f.day).small()))
                    .child(v_flex().flex_1().child(label(tr!("Last day"))).child(DatePicker::new(&f.last).small())),
            )
            .when(!f.all_day, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .child(label(trc!("time|From")))
                                .child(Select::new(&f.from).small()),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .child(label(trc!("time|To")))
                                .child(Select::new(&f.to).small()),
                        ),
                )
            })
            .child(
                h_flex().gap_4().child(
                    gpui_kit::component::checkbox::Checkbox::new("ev-all-day")
                        .label(tr!("All day"))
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
            .child(label(tr!("People")))
            .child(self.cal_people_field(p, cx))
            .children(self.sched_view(p, cx))
            .child(label(trc!("place|Location")))
            .child(Input::new(&f.place).small())
            .child(self.cal_description(&f.description, f.desc_state.note(), &f.desc_scroll, p, cx))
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
                            .label(tr!("Cancel"))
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
                            .label(if f.busy { tr!("Saving...") } else { tr!("Save") })
                            .small()
                            .primary()
                            .disabled(f.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.save_event(cx))),
                    ),
            )
    }
}
