// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The list of calendars on the left.

use lang::tr;
use super::*;

impl Shell {
    /// The small month on the left, with week numbers like outlook.
    pub(super) fn cal_side(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let anchor = self.cal.anchor();
        let today = Local::now().date_naive();
        let (sel_a, sel_b) = self.cal.days();
        let first = anchor.with_day(1).unwrap_or(anchor);
        let start = super::super::monday(first);
        // the first letter of each day in the language of the app, the week starts on monday
        let letters = (0..7).map(|d| {
            let name = (start + Days::days(d)).format_localized("%a", lang::locale()).to_string();
            name.chars().take(1).flat_map(char::to_uppercase).collect::<String>()
        });
        let mut grid = v_flex().gap_0p5().child(h_flex().children(
            std::iter::once(String::new()).chain(letters).map(|d| {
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
                            .child(first.format_localized(lang::date("%B %Y"), lang::locale()).to_string()),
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
                tr!("My calendars"),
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
                        super::super::MAX_CALENDARS_SHOWN
                    } else {
                        super::super::CALENDARS_FOLDED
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
                                        PopupMenuItem::new(tr!("The main calendar stays"))
                                            .disabled(true),
                                    );
                                }
                                menu.item(
                                    PopupMenuItem::new(tr!("Remove calendar"))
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
            .when(self.cal.calendars.len() > super::super::CALENDARS_FOLDED, |d| {
                let all = self.cal.all_calendars;
                let n = self.cal.calendars.len();
                d.child(
                    Button::new("cal-show-all")
                        .label(if all {
                            tr!("Show less").to_string()
                        } else {
                            tr!("Show all ({n})", n = n)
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
                    .and_then(super::super::holidays::country_name)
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
                                    .child(tr!("Holidays: {name}", name = name)),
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
    pub(in crate::calendar) fn cal_group_pick(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let groups = &self.settings.account_groups;
        if groups.is_empty() {
            return None;
        }
        let picks: Vec<(Option<String>, String)> = std::iter::once((None, tr!("All groups").to_owned()))
            .chain(groups.groups.iter().map(|g| (Some(g.id.clone()), g.name.clone())))
            .collect();
        let now = groups.calendar_group().map(|g| g.id.clone());
        let label = match groups.calendar_group() {
            Some(g) => tr!("Groups: {name}", name = g.name),
            None => tr!("Groups: All").to_owned(),
        };
        let this = cx.entity().downgrade();
        Some(
            Button::new("cal-group")
                .icon(IconName::Users)
                .label(label)
                .small()
                .ghost()
                .tooltip(tr!("Which account group the combined calendar shows"))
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
            tr!("Accounts"),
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
                            tr!("Show its meetings")
                        } else {
                            tr!("Hide its meetings")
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
}
