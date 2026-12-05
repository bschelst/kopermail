// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The teams dots in the reading pane: on the photo of the sender and before the names
//! of To and Cc, like outlook. Per address only the object id (one request, kept long)
//! and then the presence (kept short). The hover card has its own, fuller lookup.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::Context;
use mail::presence::Presence;

use crate::state::Shell;

/// the object id of a person does not change
const ID_TTL: Duration = Duration::from_secs(60 * 60);
/// presence changes quick: older then this is asked again
const PRESENCE_TTL: Duration = Duration::from_secs(2 * 60);
/// a dot stays shown this long while the new status comes, no blinking every 2 min
const SHOW_TTL: Duration = Duration::from_secs(10 * 60);
/// a lookup that failed (no graph token yet): asked again after this
const FAILED_TTL: Duration = Duration::from_secs(60);
/// most addresses kept, the cache is emptied when it is full
const CAP: usize = 500;
/// most names of one To or Cc line asked, a mail to a department asks not hundreds
pub(crate) const MAX_PER_LINE: usize = 6;
/// most lookups running at the same time, over all mails
const MAX_IN_FLIGHT: usize = 6;

#[derive(Default)]
pub(crate) struct DotCache {
    /// object id by lowercase address, None: no such person in the directory
    ids: HashMap<String, (Option<String>, Instant)>,
    /// the last good status and when it came
    presence: HashMap<String, (Presence, Instant)>,
    /// the last failed try, a good status stays shown after it
    failed: HashMap<String, Instant>,
    asking: HashSet<String>,
    /// raised on a account switch: answers of a lookup from before are dropped
    generation: u64,
}

impl DotCache {
    /// An other account: nothing of the old tenant stays, running lookups are dropped.
    pub(crate) fn reset(&mut self) {
        let next = self.generation.wrapping_add(1);
        *self = Self { generation: next, ..Self::default() };
    }

    fn presence_of(&self, key: &str, now: Instant) -> Option<&Presence> {
        let (p, at) = self.presence.get(key)?;
        (now.saturating_duration_since(*at) < SHOW_TTL).then_some(p)
    }

    /// The address must be asked now: no fresh answer, not asked already, room left.
    fn due(&self, key: &str, now: Instant) -> bool {
        if key.is_empty() || self.asking.contains(key) || self.asking.len() >= MAX_IN_FLIGHT {
            return false;
        }
        if self.failed.get(key).is_some_and(|t| now.saturating_duration_since(*t) < FAILED_TTL) {
            return false;
        }
        // not in the directory (a outside address): no teams status, not asked again soon
        if self.id_of(key, now) == Some(None) {
            return false;
        }
        self.presence
            .get(key)
            .is_none_or(|(_, at)| now.saturating_duration_since(*at) >= PRESENCE_TTL)
    }

    /// A object id that is still known, Some(None) for "no such person".
    fn id_of(&self, key: &str, now: Instant) -> Option<Option<String>> {
        let (id, at) = self.ids.get(key)?;
        (now.saturating_duration_since(*at) < ID_TTL).then(|| id.clone())
    }

    fn store(&mut self, key: String, id: Option<Option<String>>, p: Option<Presence>, now: Instant) {
        self.asking.remove(&key);
        if self.presence.len() >= CAP || self.failed.len() >= CAP {
            self.presence.clear();
            self.failed.clear();
        }
        if self.ids.len() >= CAP {
            self.ids.clear();
        }
        if let Some(id) = id {
            self.ids.insert(key.clone(), (id, now));
        }
        match p {
            Some(p) => {
                self.failed.remove(&key);
                self.presence.insert(key, (p, now));
            }
            // a failed refresh keeps the good status that was there
            None => {
                self.failed.insert(key, now);
            }
        }
    }
}

/// A photo with the teams dot in its corner, like outlook. No colour: the photo as is.
pub(crate) fn with_dot(avatar: gpui::AnyElement, rgb: Option<u32>, ring: gpui::Hsla) -> gpui::AnyElement {
    use gpui::{IntoElement as _, ParentElement as _, Styled as _, div, px};
    match rgb {
        Some(rgb) => div()
            .relative()
            .child(avatar)
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .size(px(13.))
                    .rounded_full()
                    .border_2()
                    .border_color(ring)
                    .bg(gpui::rgb(rgb)),
            )
            .into_any_element(),
        None => avatar,
    }
}

impl Shell {
    /// The colour of the dot of an address, None: no dot (unknown, off, not a work account).
    pub(crate) fn dot_rgb(&self, addr: &str) -> Option<u32> {
        if !self.presence_on() {
            return None;
        }
        let key = mail::bare_address(addr)?.to_ascii_lowercase();
        // the hover card may know it already
        let p = self
            .presence_of(&key)
            .or_else(|| self.dots.presence_of(&key, Instant::now()))?;
        crate::hover_parts::presence_rgb(&p.availability)
    }

    /// Ask the presence of these addresses in the background, the ones that are due.
    /// Safe to call on every draw: fresh and asked ones are skipped.
    pub(crate) fn want_dots(&mut self, addrs: &[String], cx: &mut Context<Self>) {
        if !self.presence_on() {
            return;
        }
        let Some(h) = self.handle.clone() else {
            return;
        };
        let now = Instant::now();
        let generation = self.dots.generation;
        for addr in addrs {
            let Some(key) = mail::bare_address(addr).map(str::to_ascii_lowercase) else {
                continue;
            };
            // the hover card asked it short ago: no second request
            if self.presence_of(&key).is_some() || !self.dots.due(&key, now) {
                continue;
            }
            self.dots.asking.insert(key.clone());
            let known = self.dots.id_of(&key, now);
            let (h, who) = (h.clone(), key.clone());
            let task = self.rt.spawn(async move { lookup(&h, &who, known).await });
            cx.spawn(async move |this, cx| {
                let (id, presence) = task.await.unwrap_or_else(|e| {
                    tracing::debug!("presence dot lookup crashed: {e}");
                    (None, None)
                });
                let _ = this.update(cx, |s, cx| {
                    // an other account meanwhile: this answer is of the old tenant
                    if s.dots.generation != generation {
                        return;
                    }
                    s.dots.store(key, id, presence, Instant::now());
                    // also without a status: a place came free, the ones waiting are
                    // asked on the next draw
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// The object id (when not known) and the presence. The id comes back only when it
/// was asked and the answer counts (a failed request is not kept).
async fn lookup(
    h: &session::SessionHandle,
    who: &str,
    known: Option<Option<String>>,
) -> (Option<Option<String>>, Option<Presence>) {
    let (id, fresh) = match known {
        Some(id) => (id, None),
        None => match mail::org::object_id(h, who).await {
            Ok(id) => (id.clone(), Some(id)),
            Err(e) => {
                tracing::debug!("presence dot: no object id: {e:#}");
                return (None, None);
            }
        },
    };
    let Some(id) = id else {
        // a outside address: no teams status
        return (fresh, None);
    };
    match mail::presence::presence(h, who, &id).await {
        Ok(p) => (fresh, Some(p)),
        Err(e) => {
            tracing::debug!("presence dot: {e:#}");
            (fresh, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail::presence::Availability;

    fn busy() -> Presence {
        Presence {
            availability: Availability::Busy,
            activity: String::new(),
            out_of_office: false,
            last_active: None,
        }
    }

    #[test]
    fn asks_once_and_keeps_the_dot_while_it_refreshes() {
        let mut c = DotCache::default();
        let t0 = Instant::now();
        assert!(c.due("ann@example.com", t0));
        c.asking.insert("ann@example.com".into());
        assert!(!c.due("ann@example.com", t0));
        c.store("ann@example.com".into(), Some(Some("id".into())), Some(busy()), t0);
        assert!(!c.due("ann@example.com", t0 + Duration::from_secs(30)));
        // old: asked again, but the dot stays shown meanwhile and the id is known
        let later = t0 + PRESENCE_TTL + Duration::from_secs(1);
        assert!(c.due("ann@example.com", later));
        assert!(c.presence_of("ann@example.com", later).is_some());
        assert_eq!(c.id_of("ann@example.com", later), Some(Some("id".into())));
    }

    #[test]
    fn a_failed_refresh_keeps_the_good_dot() {
        let mut c = DotCache::default();
        let t0 = Instant::now();
        c.store("ann@example.com".into(), Some(Some("id".into())), Some(busy()), t0);
        let later = t0 + PRESENCE_TTL + Duration::from_secs(1);
        c.store("ann@example.com".into(), None, None, later);
        assert!(c.presence_of("ann@example.com", later).is_some());
        // and the failure waits a minute before the next try
        assert!(!c.due("ann@example.com", later + Duration::from_secs(10)));
        assert!(c.due("ann@example.com", later + FAILED_TTL + Duration::from_secs(1)));
    }

    #[test]
    fn not_more_then_a_few_at_once() {
        let mut c = DotCache::default();
        let t0 = Instant::now();
        for i in 0..MAX_IN_FLIGHT {
            c.asking.insert(format!("p{i}@example.com"));
        }
        assert!(!c.due("new@example.com", t0));
    }

    #[test]
    fn a_outside_address_is_not_asked_every_minute() {
        let mut c = DotCache::default();
        let t0 = Instant::now();
        c.store("ext@other.com".into(), Some(None), None, t0);
        assert!(!c.due("ext@other.com", t0 + FAILED_TTL + Duration::from_secs(1)));
        assert!(c.due("ext@other.com", t0 + ID_TTL + Duration::from_secs(1)));
    }

    #[test]
    fn an_other_account_starts_clean() {
        let mut c = DotCache::default();
        let t0 = Instant::now();
        c.store("ann@example.com".into(), Some(Some("id".into())), Some(busy()), t0);
        let g = c.generation;
        c.reset();
        assert_ne!(c.generation, g);
        assert!(c.presence_of("ann@example.com", t0).is_none());
        assert_eq!(c.id_of("ann@example.com", t0), None);
    }
}
