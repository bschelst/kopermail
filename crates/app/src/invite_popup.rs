// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A popup for a new meeting invite that came in by mail, like the meeting reminder:
//! the subject, when, who invites, and Accept / Tentative / Decline / Open right on it.
//! Every invite pops up once, the ids seen are kept in memory (bounded).

use lang::tr;
use std::collections::{HashSet, VecDeque};

use chrono::{DateTime, Days, Local, NaiveDate, TimeZone};
use gpui::Context;
use mail::calendar::{Event, Response};
use outlook_core::MessageSummary;
use settings::TimeFormat;

use crate::bell::BellTarget;
use crate::state::Shell;

/// ids remembered, the oldest go first when there are more
const MAX_SEEN: usize = 500;
/// popups on screen at the same time
const MAX_CARDS: usize = 3;
/// invites looked up per sync, a flood of invites gives no flood of requests
const MAX_LOOKUPS: usize = 5;

/// A bounded set of ids: what is in it was shown already.
#[derive(Default)]
pub struct SeenIds {
    order: VecDeque<String>,
    set: HashSet<String>,
}

impl SeenIds {
    /// Remember the id. True when it was not seen before.
    pub fn insert(&mut self, id: &str) -> bool {
        if id.is_empty() || self.set.contains(id) {
            return false;
        }
        self.set.insert(id.to_owned());
        self.order.push_back(id.to_owned());
        while self.order.len() > MAX_SEEN {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        true
    }

    #[cfg(test)]
    pub fn contains(&self, id: &str) -> bool {
        self.set.contains(id)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.order.len()
    }
}

/// One popup on screen.
#[derive(Debug, Clone)]
pub struct InviteCard {
    pub key: u64,
    pub mail_id: String,
    /// the account the mail came in, its session answers
    pub account: String,
    pub event: Event,
}

#[derive(Default)]
pub struct InvitePopups {
    /// newest first
    pub cards: Vec<InviteCard>,
    seen: SeenIds,
    next: u64,
}

impl InvitePopups {
    /// Put a card on top. False when that meeting had a popup already.
    pub fn add(&mut self, mail_id: &str, account: &str, event: Event) -> bool {
        // the same meeting can come by two mails (an update, two accounts): once is enough
        if !self.seen.insert(&format!("ev:{}", event.id)) {
            return false;
        }
        self.next += 1;
        self.cards.insert(
            0,
            InviteCard {
                key: self.next,
                mail_id: mail_id.to_owned(),
                account: account.to_owned(),
                event,
            },
        );
        self.cards.truncate(MAX_CARDS);
        true
    }

    /// the key of the card added last
    pub fn newest(&self) -> Option<u64> {
        self.cards.first().map(|c| c.key)
    }

    pub fn take(&mut self, key: u64) -> Option<InviteCard> {
        let at = self.cards.iter().position(|c| c.key == key)?;
        Some(self.cards.remove(at))
    }
}

/// The mails of a sync worth looking up: invites not seen yet. They count as seen now,
/// so a next sync does not ask them again while the lookup runs.
pub fn new_invite_mails(new: &[MessageSummary], seen: &mut SeenIds) -> Vec<String> {
    new.iter()
        .filter(|m| m.invite)
        .filter(|m| seen.insert(&m.id))
        .take(MAX_LOOKUPS)
        .map(|m| m.id.clone())
        .collect()
}

/// Only an invite I still have to answer: not mine, not cancelled, not over.
pub fn wants_popup(e: &Event, now: i64) -> bool {
    // without id there is nothing to answer on
    !e.id.is_empty()
        && !e.is_organizer
        && !e.is_cancelled
        && matches!(e.response, Response::NotResponded | Response::None)
        && e.end > now
}

fn clock<Tz: TimeZone>(t: &DateTime<Tz>, fmt: TimeFormat) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match fmt {
        TimeFormat::H24 => t.format("%H:%M").to_string(),
        TimeFormat::H12 => t.format("%-I:%M %p").to_string(),
    }
}

fn day_label(d: NaiveDate, today: NaiveDate) -> String {
    if d == today {
        tr!("Today").into()
    } else if today.checked_add_days(Days::new(1)) == Some(d) {
        tr!("Tomorrow").into()
    } else {
        d.format_localized(lang::date("%a %-d %b"), lang::locale()).to_string()
    }
}

/// "Tomorrow 13:00 - 14:00", "Mon 7 Dec, all day", in the time format of the settings.
pub fn when_line<Tz: TimeZone>(
    start: &DateTime<Tz>,
    end: &DateTime<Tz>,
    all_day: bool,
    today: NaiveDate,
    fmt: TimeFormat,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let (d1, d2) = (start.date_naive(), end.date_naive());
    if all_day {
        // the end of an all day event is the next midnight
        let last = d2.pred_opt().filter(|l| *l > d1).unwrap_or(d1);
        return if last == d1 {
            tr!("{day}, all day", day = day_label(d1, today))
        } else {
            tr!("{first} - {last}, all day", first = day_label(d1, today), last = day_label(last, today))
        };
    }
    if d1 == d2 {
        format!(
            "{} {} - {}",
            day_label(d1, today),
            clock(start, fmt),
            clock(end, fmt)
        )
    } else {
        format!(
            "{} {} - {} {}",
            day_label(d1, today),
            clock(start, fmt),
            day_label(d2, today),
            clock(end, fmt)
        )
    }
}

/// The when line of an event in local time, empty for broken times.
pub fn when_local(e: &Event, fmt: TimeFormat) -> String {
    let at = |t: i64| DateTime::from_timestamp(t, 0).map(|t| t.with_timezone(&Local));
    match (at(e.start), at(e.end)) {
        (Some(s), Some(end)) => when_line(&s, &end, e.all_day, Local::now().date_naive(), fmt),
        _ => String::new(),
    }
}

impl Shell {
    /// New mail of an account came in: the invites in it get a popup, when that is on.
    /// Muted accounts are filtered out by the caller, like for the new mail cards.
    pub(crate) fn invite_popups_for(
        &mut self,
        new: &[MessageSummary],
        account: &str,
        cx: &mut Context<Self>,
    ) {
        if self.demo || !self.settings.notifications.invite_popups {
            return;
        }
        let ids = new_invite_mails(new, &mut self.invite_popup.seen);
        if ids.is_empty() {
            return;
        }
        let Some(h) = self.handle_for(account) else {
            return;
        };
        let job = self.rt.spawn(async move {
            let mut found = Vec::new();
            for id in ids {
                match mail::extras::mail_extras(&h, &id, false).await {
                    Ok(x) => {
                        if let Some(e) = x.event {
                            found.push((id, e));
                        }
                    }
                    Err(e) => tracing::debug!("invite popup lookup: {e:#}"),
                }
            }
            found
        });
        let account = account.to_owned();
        cx.spawn(async move |this, cx| {
            let Ok(found) = job.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                let now = chrono::Utc::now().timestamp();
                let mut added = false;
                for (mid, e) in found {
                    if wants_popup(&e, now) && s.invite_popup.add(&mid, &account, e) {
                        added = true;
                        if let Some(key) = s.invite_popup.newest() {
                            s.close_invite_popup_later(key, cx);
                        }
                    }
                }
                if added {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The popup goes by itself after the time in the settings; the invite stays in the
    /// mail and the bell, so nothing is lost.
    fn close_invite_popup_later(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(stay) = self.popup_stay() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(stay).await;
            let _ = this.update(cx, |s, cx| {
                if s.invite_popup.take(key).is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Accept, maybe or decline from the popup, through the account of the mail.
    fn invite_popup_answer(&mut self, key: u64, answer: Response, cx: &mut Context<Self>) {
        let Some(card) = self.invite_popup.take(key) else {
            return;
        };
        // the card on the open mail shows the answer too
        if let Some(e) = self
            .invites
            .get_mut(&card.mail_id)
            .and_then(|x| x.event.as_mut())
        {
            e.response = answer;
        }
        self.notice = Some(tr!("Sending your answer").into());
        // acct: goes trough the session of that account, also when it is the open one
        let cal = format!("acct:{}", card.account);
        self.cal_respond(card.event.id, &cal, answer, cx);
        cx.notify();
    }

    fn invite_popup_open(&mut self, key: u64, cx: &mut Context<Self>) {
        if let Some(card) = self.invite_popup.take(key) {
            self.bell_open(BellTarget::Mail(card.mail_id), cx);
        }
    }

    /// The invite popups at the bottom right, newest on top. Nothing while locked.
    pub(crate) fn invite_popup_layer(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{IntoElement as _, ParentElement as _, Styled as _, px};
        use gpui_kit::component::v_flex;
        if self.lock.locked || self.invite_popup.cards.is_empty() {
            return None;
        }
        let mut col = v_flex().absolute().bottom(px(40.)).right(px(16.)).gap_2();
        for card in &self.invite_popup.cards {
            col = col.child(self.invite_popup_card(card, p, cx));
        }
        Some(col.into_any_element())
    }

    fn invite_popup_card(
        &self,
        card: &InviteCard,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use gpui::{
            FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
            div,
        };
        use gpui_kit::assets::IconName;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Sizable as _, h_flex, v_flex};
        let key = card.key;
        let e = &card.event;
        // preview off (shared screen): no subject and no names
        let preview = self.settings.notifications.show_preview;
        let title = if preview && !e.subject.trim().is_empty() {
            e.subject.clone()
        } else {
            tr!("New meeting invite").to_owned()
        };
        let when = when_local(e, self.settings.regional.time_format);
        let mut info = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(title),
            )
            .child(div().text_sm().text_color(p.accent).truncate().child(when));
        if preview && !e.organizer.is_empty() {
            info = info.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .child(tr!("From {organizer}", organizer = e.organizer)),
            );
        }
        if self.others.iter().any(|o| o.id == card.account) {
            info = info.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .child(self.account_name(&card.account)),
            );
        }
        let mut buttons = h_flex().gap_1().pt_2().flex_wrap();
        for (i, (label, answer)) in [
            (tr!("Accept"), Response::Accepted),
            (tr!("Tentative"), Response::TentativelyAccepted),
            (tr!("Decline"), Response::Declined),
        ]
        .into_iter()
        .enumerate()
        {
            let mut b = Button::new(("invite-pop-answer", key as usize * 4 + i))
                .label(label)
                .xsmall();
            b = if answer == Response::Accepted {
                b.primary()
            } else {
                b.outline()
            };
            buttons = buttons.child(b.on_click(
                cx.listener(move |this, _, _, cx| this.invite_popup_answer(key, answer, cx)),
            ));
        }
        buttons = buttons.child(
            Button::new(("invite-pop-open", key as usize))
                .label(tr!("Open"))
                .xsmall()
                .outline()
                .on_click(cx.listener(move |this, _, _, cx| this.invite_popup_open(key, cx))),
        );
        h_flex()
            .id(("invite-pop", key as usize))
            .w(crate::theme::spx(380.))
            .gap_3()
            .p_3()
            .items_start()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .pt_0p5()
                    .text_color(p.accent)
                    .child(IconName::Calendar),
            )
            .child(info.child(buttons))
            .child(
                Button::new(("invite-pop-close", key as usize))
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invite_popup.take(key);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    fn day(y: i32, mo: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, mo, d).unwrap()
    }

    #[test]
    fn when_line_today_tomorrow_and_later() {
        let today = day(2026, 11, 30);
        let (s, e) = (at(2026, 11, 30, 13, 0), at(2026, 11, 30, 14, 0));
        assert_eq!(
            when_line(&s, &e, false, today, TimeFormat::H24),
            "Today 13:00 - 14:00"
        );
        assert_eq!(
            when_line(&s, &e, false, today, TimeFormat::H12),
            "Today 1:00 PM - 2:00 PM"
        );
        let (s, e) = (at(2026, 12, 1, 9, 30), at(2026, 12, 1, 10, 0));
        assert_eq!(
            when_line(&s, &e, false, today, TimeFormat::H24),
            "Tomorrow 09:30 - 10:00"
        );
        let (s, e) = (at(2026, 12, 7, 9, 0), at(2026, 12, 7, 9, 15));
        assert_eq!(
            when_line(&s, &e, false, today, TimeFormat::H24),
            "Mon 7 Dec 09:00 - 09:15"
        );
    }

    #[test]
    fn when_line_over_midnight_and_all_day() {
        let today = day(2026, 11, 30);
        let (s, e) = (at(2026, 12, 3, 22, 0), at(2026, 12, 4, 1, 0));
        assert_eq!(
            when_line(&s, &e, false, today, TimeFormat::H24),
            "Thu 3 Dec 22:00 - Fri 4 Dec 01:00"
        );
        let (s, e) = (at(2026, 12, 3, 0, 0), at(2026, 12, 4, 0, 0));
        assert_eq!(
            when_line(&s, &e, true, today, TimeFormat::H24),
            "Thu 3 Dec, all day"
        );
        let (s, e) = (at(2026, 12, 3, 0, 0), at(2026, 12, 6, 0, 0));
        assert_eq!(
            when_line(&s, &e, true, today, TimeFormat::H24),
            "Thu 3 Dec - Sat 5 Dec, all day"
        );
        // broken all day event with the end before the start: just the first day
        let (s, e) = (at(2026, 12, 3, 0, 0), at(2026, 12, 3, 0, 0));
        assert_eq!(
            when_line(&s, &e, true, today, TimeFormat::H24),
            "Thu 3 Dec, all day"
        );
    }

    #[test]
    fn seen_ids_once_and_bounded() {
        let mut seen = SeenIds::default();
        assert!(seen.insert("a"));
        assert!(!seen.insert("a"));
        assert!(!seen.insert(""), "an empty id never pops up");
        for i in 0..MAX_SEEN + 10 {
            seen.insert(&format!("m{i}"));
        }
        assert_eq!(seen.len(), MAX_SEEN);
        assert!(!seen.contains("a"), "the oldest went");
        assert!(seen.contains(&format!("m{}", MAX_SEEN + 9)));
    }

    fn mail(id: &str, invite: bool) -> MessageSummary {
        let raw = serde_json::json!({
            "id": id, "folder_id": "inbox", "subject": "Plan", "from": "Ann",
            "preview": "", "received": 0, "is_read": false, "flagged": false,
            "has_attachments": false, "invite": invite,
        });
        serde_json::from_value(raw).unwrap()
    }

    #[test]
    fn only_new_invites_are_looked_up() {
        let mut seen = SeenIds::default();
        let list = vec![mail("1", true), mail("2", false), mail("3", true)];
        assert_eq!(new_invite_mails(&list, &mut seen), vec!["1", "3"]);
        assert!(new_invite_mails(&list, &mut seen).is_empty());
        let many: Vec<_> = (0..20).map(|i| mail(&format!("x{i}"), true)).collect();
        assert_eq!(new_invite_mails(&many, &mut seen).len(), MAX_LOOKUPS);
    }

    fn invite(id: &str) -> Event {
        Event {
            id: id.into(),
            start: 2_000,
            end: 3_000,
            response: Response::NotResponded,
            ..Event::default()
        }
    }

    #[test]
    fn popup_only_for_open_invites() {
        let now = 1_000;
        assert!(wants_popup(&invite("a"), now));
        assert!(!wants_popup(&invite("a"), 5_000), "over already");
        let mine = Event {
            is_organizer: true,
            ..invite("a")
        };
        assert!(!wants_popup(&mine, now));
        let gone = Event {
            is_cancelled: true,
            ..invite("a")
        };
        assert!(!wants_popup(&gone, now));
        let done = Event {
            response: Response::Accepted,
            ..invite("a")
        };
        assert!(!wants_popup(&done, now));
    }

    #[test]
    fn same_meeting_pops_up_once_and_cards_are_bounded() {
        let mut pops = InvitePopups::default();
        assert!(pops.add("m1", "acc", invite("e1")));
        assert!(!pops.add("m2", "other", invite("e1")));
        for i in 2..10 {
            pops.add(&format!("m{i}"), "acc", invite(&format!("e{i}")));
        }
        assert_eq!(pops.cards.len(), MAX_CARDS);
        assert_eq!(pops.cards[0].event.id, "e9", "newest on top");
        let key = pops.cards[1].key;
        assert!(pops.take(key).is_some());
        assert!(pops.take(key).is_none());
        assert_eq!(pops.cards.len(), MAX_CARDS - 1);
    }
}
