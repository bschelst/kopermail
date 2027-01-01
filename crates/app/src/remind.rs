// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! When a meeting reminder shows, and how many times it comes back when nobody
//! answers it. Only plain logic here, the bell does the showing.

use lang::{tr, trn};
use std::collections::HashMap;

use mail::calendar::{Event, Response};

/// the first reminder may still come this long after the start (lead time 0, a tick
/// that is a bit late)
const FIRST_GRACE: i64 = 90;
/// repeats and snoozes stop this long after the start
pub const LATE_MAX: i64 = 10 * 60;
/// a snooze waits this long, or till the start when that is sooner
pub const SNOOZE_SECS: i64 = 5 * 60;
/// most meetings we keep a state for
pub const MAX_TRACKED: usize = 300;
/// states of meetings that started longer ago then this go away
const FORGET_AFTER: i64 = 24 * 3600;

/// The reminder settings in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub before: i64,
    pub repeat: u32,
    pub every: i64,
}

impl Rules {
    pub fn from_settings(n: &settings::Notifications) -> Self {
        let n = n.clone().sanitized();
        Self {
            before: i64::from(n.remind_before_mins) * 60,
            repeat: n.remind_repeat,
            // at least a minute, else a broken value pops it every tick
            every: i64::from(n.remind_every_mins.max(1)) * 60,
        }
    }
}

/// What happened with the reminder of one meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    /// the start it was for, a moved meeting starts over
    pub start: i64,
    /// times shown since the first one or the last snooze
    pub shown: u32,
    pub last_shown: i64,
    /// closed, snoozed or joined: no repeats anymore
    pub acked: bool,
    /// a snooze brings it back once at this time
    pub snooze_until: Option<i64>,
}

/// the state, but only when it is for this start
fn current(st: Option<&State>, start: i64) -> Option<&State> {
    st.filter(|s| s.start == start)
}

/// Must the reminder of a meeting at `start` show now?
pub fn is_due(st: Option<&State>, start: i64, now: i64, r: Rules) -> bool {
    if now >= start + LATE_MAX {
        return false;
    }
    match current(st, start) {
        None => now >= start - r.before && now < start + FIRST_GRACE,
        Some(s) if s.acked => s.snooze_until.is_some_and(|t| now >= t),
        Some(s) => s.shown <= r.repeat && now - s.last_shown >= r.every,
    }
}

/// The state after showing it now. A snooze that fired starts the count again.
pub fn shown(st: Option<&State>, start: i64, now: i64) -> State {
    match current(st, start) {
        Some(s) if !s.acked => State {
            shown: s.shown.saturating_add(1),
            last_shown: now,
            ..*s
        },
        _ => State {
            start,
            shown: 1,
            last_shown: now,
            acked: false,
            snooze_until: None,
        },
    }
}

/// Closed or joined: no more repeats.
pub fn acknowledged(st: Option<&State>, start: i64, now: i64) -> State {
    let base = current(st, start).copied().unwrap_or(State {
        start,
        last_shown: now,
        ..State::default()
    });
    State {
        acked: true,
        snooze_until: None,
        ..base
    }
}

/// Snoozed: no repeats, but once more in a few minutes (at the start when that is sooner).
pub fn snoozed(st: Option<&State>, start: i64, now: i64) -> State {
    let at = if start - now > 60 {
        (now + SNOOZE_SECS).min(start)
    } else {
        now + SNOOZE_SECS
    };
    State {
        snooze_until: Some(at),
        ..acknowledged(st, start, now)
    }
}

/// The meetings whose reminder is due now: not cancelled, not declined, not all day.
pub fn due<'a>(
    events: &'a [Event],
    states: &HashMap<String, State>,
    now: i64,
    r: Rules,
) -> Vec<&'a Event> {
    events
        .iter()
        .filter(|e| !e.all_day && !e.is_cancelled)
        .filter(|e| e.response != Response::Declined)
        .filter(|e| is_due(states.get(&e.id), e.start, now, r))
        .collect()
}

/// Old meetings out, and never more then MAX_TRACKED (the latest starts stay).
pub fn pruned(states: HashMap<String, State>, now: i64) -> HashMap<String, State> {
    let mut list: Vec<(String, State)> = states
        .into_iter()
        .filter(|(_, s)| s.start > now - FORGET_AFTER)
        .collect();
    if list.len() > MAX_TRACKED {
        list.sort_by_key(|(_, s)| std::cmp::Reverse(s.start));
        list.truncate(MAX_TRACKED);
    }
    list.into_iter().collect()
}

/// "Starts in 5 minutes", "Starts now", "Started 3 minutes ago".
pub fn when_text(start: i64, now: i64) -> String {
    let diff = start - now;
    if diff >= 60 {
        let m = diff / 60;
        trn!(m as usize, "Starts in {n} minute", "Starts in {n} minutes")
    } else if diff > -60 {
        tr!("Starts now").into()
    } else {
        let m = -diff / 60;
        trn!(m as usize, "Started {n} minute ago", "Started {n} minutes ago")
    }
}

/// The account a meeting is of: the bell marks other accounts with "acct:".
pub fn account_of<'a>(e: &'a Event, active: &'a str) -> &'a str {
    e.calendar_id.strip_prefix("acct:").unwrap_or(active)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn rules(before_min: i64, repeat: u32, every_min: i64) -> Rules {
        Rules {
            before: before_min * 60,
            repeat,
            every: every_min * 60,
        }
    }

    #[test]
    fn first_reminder_in_the_lead_time() {
        let r = rules(5, 0, 1);
        let start = NOW + 5 * 60;
        assert!(is_due(None, start, NOW, r));
        assert!(!is_due(None, start, NOW - 60, r), "too early");
        assert!(
            is_due(None, start, start + 30, r),
            "a late tick still counts"
        );
        assert!(!is_due(None, start, start + 5 * 60, r), "long started");
        // lead time 0: at the start
        let r0 = rules(0, 0, 1);
        assert!(!is_due(None, NOW + 60, NOW, r0));
        assert!(is_due(None, NOW, NOW, r0));
    }

    #[test]
    fn no_repeat_by_default() {
        let r = rules(15, 0, 2);
        let start = NOW + 10 * 60;
        let st = shown(None, start, NOW);
        assert!(!is_due(Some(&st), start, NOW + 5 * 60, r));
    }

    #[test]
    fn repeats_count_and_interval() {
        let r = rules(15, 2, 2);
        let start = NOW + 15 * 60;
        let st = shown(None, start, NOW);
        assert_eq!(st.shown, 1);
        assert!(!is_due(Some(&st), start, NOW + 60, r), "interval not over");
        assert!(is_due(Some(&st), start, NOW + 120, r));
        let st = shown(Some(&st), start, NOW + 120);
        assert!(is_due(Some(&st), start, NOW + 240, r));
        let st = shown(Some(&st), start, NOW + 240);
        assert_eq!(st.shown, 3);
        assert!(
            !is_due(Some(&st), start, NOW + 600, r),
            "1 + 2 repeats done"
        );
    }

    #[test]
    fn acknowledged_stops_repeats() {
        let r = rules(15, 5, 1);
        let start = NOW + 15 * 60;
        let st = shown(None, start, NOW);
        let st = acknowledged(Some(&st), start, NOW + 10);
        assert!(st.acked);
        assert!(!is_due(Some(&st), start, NOW + 5 * 60, r));
        // acknowledged before it showed (quiet): never shows
        let quiet = acknowledged(None, start, NOW);
        assert!(!is_due(Some(&quiet), start, NOW, r));
    }

    #[test]
    fn snooze_comes_back_once_then_repeats_again() {
        let r = rules(15, 1, 1);
        let start = NOW + 15 * 60;
        let st = snoozed(Some(&shown(None, start, NOW)), start, NOW);
        assert_eq!(st.snooze_until, Some(NOW + SNOOZE_SECS));
        assert!(!is_due(Some(&st), start, NOW + 60, r));
        let at = NOW + SNOOZE_SECS;
        assert!(is_due(Some(&st), start, at, r));
        let st = shown(Some(&st), start, at);
        assert_eq!((st.shown, st.acked), (1, false));
        assert!(is_due(Some(&st), start, at + 60, r), "its repeats again");
        // close to the start the snooze waits till the start
        let near = NOW + 3 * 60;
        assert_eq!(snoozed(None, near, NOW).snooze_until, Some(near));
        // already started: five minutes from now
        assert_eq!(
            snoozed(None, NOW, NOW).snooze_until,
            Some(NOW + SNOOZE_SECS)
        );
    }

    #[test]
    fn a_moved_meeting_starts_over() {
        let r = rules(15, 0, 1);
        let st = acknowledged(None, NOW + 600, NOW);
        assert!(is_due(Some(&st), NOW + 300, NOW, r));
    }

    #[test]
    fn nothing_long_after_the_start() {
        let r = rules(15, 5, 1);
        let st = snoozed(None, NOW, NOW - 100);
        assert!(!is_due(Some(&st), NOW, NOW + LATE_MAX, r));
    }

    #[test]
    fn due_skips_declined_cancelled_all_day() {
        let r = rules(15, 0, 1);
        let ev = |id: &str| Event {
            id: id.into(),
            start: NOW + 600,
            ..Event::default()
        };
        let list = vec![
            ev("a"),
            Event {
                is_cancelled: true,
                ..ev("b")
            },
            Event {
                all_day: true,
                ..ev("c")
            },
            Event {
                response: Response::Declined,
                ..ev("d")
            },
        ];
        let mut states = HashMap::new();
        let got: Vec<_> = due(&list, &states, NOW, r).iter().map(|e| &e.id).collect();
        assert_eq!(got, vec!["a"]);
        states.insert("a".to_owned(), shown(None, NOW + 600, NOW));
        assert!(due(&list, &states, NOW, r).is_empty());
    }

    #[test]
    fn pruning_keeps_it_small() {
        let mut m = HashMap::new();
        m.insert(
            "old".to_owned(),
            State {
                start: NOW - 2 * FORGET_AFTER,
                ..State::default()
            },
        );
        for i in 0..(MAX_TRACKED as i64 + 20) {
            m.insert(
                format!("e{i}"),
                State {
                    start: NOW + i,
                    ..State::default()
                },
            );
        }
        let m = pruned(m, NOW);
        assert_eq!(m.len(), MAX_TRACKED);
        assert!(!m.contains_key("old") && !m.contains_key("e0"));
        assert!(m.contains_key(&format!("e{}", MAX_TRACKED + 19)));
    }

    #[test]
    fn texts_and_accounts() {
        assert_eq!(when_text(NOW + 300, NOW), "Starts in 5 minutes");
        assert_eq!(when_text(NOW + 61, NOW), "Starts in 1 minute");
        assert_eq!(when_text(NOW + 10, NOW), "Starts now");
        assert_eq!(when_text(NOW - 180, NOW), "Started 3 minutes ago");
        let e = Event {
            calendar_id: "acct:b@x".into(),
            ..Event::default()
        };
        assert_eq!(account_of(&e, "a@x"), "b@x");
        assert_eq!(account_of(&Event::default(), "a@x"), "a@x");
    }

    #[test]
    fn rules_from_settings() {
        let n = settings::Notifications {
            remind_before_mins: 10,
            remind_repeat: 3,
            remind_every_mins: 5,
            ..Default::default()
        };
        assert_eq!(Rules::from_settings(&n), rules(10, 3, 5));
    }
}
