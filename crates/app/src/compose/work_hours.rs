// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Send this email during most recipients' work hours", like outlook: the work hours
//! of the people come from the graph calendar (getSchedule), only for work accounts.
//! Outside the hours of most of them the bar offers the next good moment.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use serde_json::{Value, json};
use session::SessionHandle;

use super::ComposeView;
use super::hours_calc::{WorkHours, cache_for, label, parse_schedules, suggest};
use crate::theme::Palette;

/// wait for the typing of addresses to stop before asking
const DEBOUNCE: Duration = Duration::from_millis(1200);
/// graph takes at most this many per call
const MAX_ASK: usize = 20;

#[derive(Default)]
pub(crate) struct Hours {
    /// per address: when asked, the hours (None: graph gave none)
    known: HashMap<String, (i64, Option<WorkHours>)>,
    /// the moment the bar offers, None: no bar
    pub suggestion: Option<DateTime<Utc>>,
    /// Dismiss or Schedule send: no bar again for this mail
    pub dismissed: bool,
    _ask: Option<gpui::Task<()>>,
}

impl Hours {
    fn fresh(&self, addr: &str, now: i64) -> bool {
        self.known
            .get(addr)
            .is_some_and(|(at, _)| now - at < cache_for().num_seconds())
    }

    fn compute(&mut self, addrs: &[String]) {
        let list: Vec<WorkHours> = addrs
            .iter()
            .filter_map(|a| self.known.get(a).and_then(|(_, w)| w.clone()))
            .collect();
        self.suggestion = suggest(&list, Utc::now());
    }
}

/// getSchedule for these addresses, over graph with the token of the web app.
async fn fetch(h: SessionHandle, addrs: Vec<String>) -> anyhow::Result<Vec<(String, WorkHours)>> {
    let now = Utc::now();
    let fmt = |t: DateTime<Utc>| t.format("%Y-%m-%dT%H:%M:%S").to_string();
    let body = json!({
        "schedules": addrs,
        "startTime": {"dateTime": fmt(now), "timeZone": "UTC"},
        "endTime": {"dateTime": fmt(now + chrono::Duration::hours(1)), "timeZone": "UTC"},
        "availabilityViewInterval": 60,
    });
    let req = session::FetchRequest {
        method: session::Method::Post,
        path: format!("{}v1.0/me/calendar/getSchedule", session::GRAPH),
        body: Some(body),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    };
    let v = h.request(req).await?.unwrap_or(Value::Null);
    Ok(parse_schedules(&v))
}

impl ComposeView {
    /// The addresses to ask: the real ones on the three lines, lower case.
    fn hours_addrs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in self.recips.all() {
            if let Some(a) = mail::bare_address(e) {
                let a = a.to_ascii_lowercase();
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        }
        out.truncate(MAX_ASK);
        out
    }

    fn work_account(&self, cx: &gpui::App) -> bool {
        self.shell.upgrade().is_some_and(|s| {
            matches!(
                s.read(cx).kind_of(&self.account),
                settings::AccountKind::Microsoft
            )
        })
    }

    /// After a change of the people: the bar from what is known, unknown addresses are
    /// asked after a pause. Always a moment later: a reply fills in its people while the
    /// shell still makes this window, and reading the shell then was a crash
    pub(super) fn follow_hours(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = this.update(cx, |v, cx| {
                v.follow_hours_now(cx);
                cx.notify();
            });
        });
    }

    fn follow_hours_now(&mut self, cx: &mut Context<Self>) {
        if self.hours.dismissed {
            return;
        }
        let addrs = self.hours_addrs();
        if addrs.is_empty() {
            self.hours.suggestion = None;
            self.hours._ask = None;
            return;
        }
        if self.demo {
            // the demo has no server: made up, tomorrow at 8
            self.hours.suggestion = super::bar::tomorrow_morning()
                .and_then(|t| DateTime::<Utc>::from_timestamp(t, 0));
            return;
        }
        if !self.work_account(cx) {
            return;
        }
        self.hours.compute(&addrs);
        let now = Utc::now().timestamp();
        let missing: Vec<String> = addrs
            .iter()
            .filter(|a| !self.hours.fresh(a, now))
            .cloned()
            .collect();
        let Some(h) = self.handle.clone().filter(|_| !missing.is_empty()) else {
            return;
        };
        let rt = self.rt.clone();
        self.hours._ask = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let ask = missing.clone();
            let task = rt.spawn(async move { fetch(h, ask).await });
            let found = match task.await {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    tracing::debug!("work hours of the recipients: {e:#}");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update(cx, |v, cx| {
                let at = Utc::now().timestamp();
                for a in &missing {
                    let w = found.iter().find(|(id, _)| id == a).map(|(_, w)| w.clone());
                    v.hours.known.insert(a.clone(), (at, w));
                }
                if !v.hours.dismissed {
                    let addrs = v.hours_addrs();
                    v.hours.compute(&addrs);
                }
                cx.notify();
            });
        }));
    }

    /// The bar over the recipients, None when there is nothing to offer.
    pub(super) fn hours_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let at = self.hours.suggestion.filter(|_| !self.hours.dismissed)?;
        if self.send_at.is_some() {
            return None;
        }
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .text_color(p.accent)
                .underline()
                .cursor_pointer()
                .child(text)
        };
        Some(
            h_flex()
                .px_4()
                .pt_2()
                .gap_2()
                .items_center()
                .text_sm()
                .child(div().text_color(p.accent).child(IconName::CalendarClock))
                .child(format!(
                    "Send this email during most recipients' work hours: {}",
                    label(at)
                ))
                .child(div().w(px(4.)))
                .child(link("hours-schedule", "Schedule send").on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.send_at = Some(at.timestamp());
                        v.hours.dismissed = true;
                        cx.notify();
                    },
                )))
                .child(div().text_color(p.muted).child("|"))
                .child(link("hours-dismiss", "Dismiss").on_click(cx.listener(|v, _, _, cx| {
                    v.hours.dismissed = true;
                    cx.notify();
                }))),
        )
    }
}
