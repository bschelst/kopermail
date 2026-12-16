// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The next meeting in the ribbon.

use super::*;

impl Shell {
    /// "Weekly call / Tomorrow 10:00 Microsoft Teams": a click opens it at the right.
    pub(in crate::views) fn next_meeting_chip(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let now = chrono::Utc::now().timestamp();
        let coming = crate::bell::coming_meetings(self.bell_upcoming(), now);
        let count = coming.len();
        // a meeting that went by makes the list shorter: stay on one that is there
        let at = self.meeting_offset.min(count.checked_sub(1)?);
        let e = coming[at].clone();
        let start = chrono::DateTime::from_timestamp(e.start, 0)?.with_timezone(&chrono::Local);
        let today = chrono::Local::now().date_naive();
        let day = match (start.date_naive() - today).num_days() {
            d if e.start <= now => {
                if d <= 0 {
                    "Now".to_owned()
                } else {
                    String::new()
                }
            }
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            _ => start.format("%A").to_string(),
        };
        let place = if e.online_meeting_url.is_some() {
            "Microsoft Teams meeting".to_owned()
        } else {
            e.location.clone()
        };
        let when = if day == "Now" {
            format!(
                "Now, until {}",
                chrono::DateTime::from_timestamp(e.end, 0)?
                    .with_timezone(&chrono::Local)
                    .format("%H:%M")
            )
        } else {
            format!("{day} {}", start.format("%H:%M"))
        };
        let hover = p.raised;
        let id = e.id.clone();
        Some(
            h_flex()
                .id("next-meeting")
                .gap_2()
                .px_2()
                .mr_2()
                .max_w(crate::theme::spx(320.))
                .cursor_pointer()
                .rounded_sm()
                .hover(move |s| s.bg(hover))
                .tooltip(move |window, cx| {
                    let tip = if at == 0 {
                        "Your next meeting".to_owned()
                    } else {
                        format!("Meeting {} of {count}", at + 1)
                    };
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    // the same chip again closes it, an other meeting switches
                    this.meeting_panel = match &this.meeting_panel {
                        Some(open) if *open == id => None,
                        _ => Some(id.clone()),
                    };
                    cx.notify();
                }))
                .child(div().text_color(p.accent).child(IconName::Calendar))
                .child(
                    v_flex()
                        .min_w_0()
                        .text_xs()
                        .child(
                            div()
                                .truncate()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(e.subject.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(p.muted)
                                .child(if place.is_empty() {
                                    when
                                } else {
                                    format!("{when} {place}")
                                }),
                        ),
                )
                .into_any_element(),
        )
        .map(|chip| {
            // small arrows to step through the meetings that come after it
            let step =
                |id: &'static str, icon: IconName, to: Option<usize>, cx: &mut Context<Self>| {
                    Button::new(id)
                        .icon(icon)
                        .xsmall()
                        .ghost()
                        .disabled(to.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(to) = to {
                                this.meeting_offset = to;
                                cx.notify();
                            }
                        }))
                };
            h_flex()
                .items_center()
                .child(step(
                    "meeting-prev",
                    IconName::ChevronLeft,
                    at.checked_sub(1),
                    cx,
                ))
                .child(chip)
                .child(step(
                    "meeting-next",
                    IconName::ChevronRight,
                    (at + 1 < count).then_some(at + 1),
                    cx,
                ))
                .into_any_element()
        })
    }
}
