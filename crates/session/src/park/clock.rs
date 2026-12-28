// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! When a page may sleep, must wake up or needs new tokens. Only times, no browser.

use super::*;

/// The pure part: when may the tab park, and does a request have to wake it first.
#[derive(Debug)]
pub(crate) struct ParkClock {
    pub(super) parked: bool,
    /// requests that need the page right now
    pub(super) holds: usize,
    pub(super) last_use: Instant,
    /// asleep since this, and how long it must be quiet before the next sleep
    pub(super) parked_at: Option<Instant>,
    pub(super) delay: Duration,
    pub(super) fails: u32,
    pub(super) retry_at: Option<Instant>,
    /// awake since this, and if that long stretch was told in the log already
    pub(super) awake_since: Instant,
    pub(super) told: bool,
    /// the last reload for new tokens, per browser: one static for all accounts let
    /// the renew of one account wait on the other
    pub(super) renewed: Option<Instant>,
    /// the last wake, see WAKE_RENEWS
    pub(super) woke_at: Option<Instant>,
    /// when outlook last loaded fresh (start, wake or a reload): only while it loads
    /// it asks graph, so a graph token can come until a while after this
    pub(super) loaded: Instant,
    /// the last load just for a graph token: behind the defender proxy it comes some
    /// times never, then not every 90 s a reload of the mail tab for nothing
    pub(super) graph_renewed: Option<Instant>,
    /// the last time no graph token came at all
    pub(super) graph_missed: Option<Instant>,
    /// the last reload of a page that hung: a own clock, a token reload just before
    /// may not stop it (then every waiting request hung its 90 s again)
    pub(super) unstuck: Option<Instant>,
    /// a request in the parked tab hung once: this session can not fetch from the park
    /// page (a gateway browser did that), every request wakes the tab first from then
    pub(super) parked_fetch_broken: bool,
    /// the last thaw of the page (see `thaw_if_due`)
    pub(super) thawed: Option<Instant>,
    /// a proxy blocks every park page, parking is off for this session
    pub(super) refused: bool,
    /// which of PARK_PATHS: the next one after a proxy refused one
    pub(super) page: usize,
}

impl ParkClock {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            parked: false,
            holds: 0,
            last_use: now,
            parked_at: None,
            delay: PARK_DELAY,
            fails: 0,
            retry_at: None,
            awake_since: now,
            told: false,
            renewed: None,
            woke_at: None,
            loaded: now,
            graph_renewed: None,
            graph_missed: None,
            unstuck: None,
            parked_fetch_broken: false,
            thawed: None,
            refused: false,
            page: 0,
        }
    }

    /// The park page to try now.
    pub(crate) fn park_path(&self) -> &'static str {
        PARK_PATHS.get(self.page).copied().unwrap_or(PARK_PATHS[0])
    }

    /// True when a reload of a hanging page may go now, and counts it.
    pub(crate) fn unstick_due(&mut self, now: Instant, every: Duration) -> bool {
        if self
            .unstuck
            .is_some_and(|t| now.saturating_duration_since(t) < every)
        {
            return false;
        }
        self.unstuck = Some(now);
        // the reload gives new tokens too
        self.renewed = Some(now);
        self.loaded = now;
        true
    }

    /// Outlook loaded fresh less than `within` ago.
    pub(crate) fn loaded_within(&self, now: Instant, within: Duration) -> bool {
        now.saturating_duration_since(self.loaded) < within
    }

    /// True when outlook may load again for a graph token, and counts it.
    pub(crate) fn graph_renew_due(&mut self, now: Instant, every: Duration) -> bool {
        if self
            .graph_renewed
            .is_some_and(|t| now.saturating_duration_since(t) < every)
        {
            return false;
        }
        self.graph_renewed = Some(now);
        true
    }

    pub(crate) fn graph_missed_within(&self, now: Instant, within: Duration) -> bool {
        self.graph_missed.is_some_and(|t| now.saturating_duration_since(t) < within)
    }

    /// True when a thaw may go now, and counts it.
    pub(crate) fn thaw_due(&mut self, now: Instant, every: Duration) -> bool {
        if self.thawed.is_some_and(|t| now.saturating_duration_since(t) < every) {
            return false;
        }
        self.thawed = Some(now);
        true
    }

    /// True when a reload for new tokens may go now, and counts it.
    pub(crate) fn renew_due(&mut self, now: Instant, every: Duration) -> bool {
        let within = |t: Option<Instant>, d| t.is_some_and(|t| now.saturating_duration_since(t) < d);
        if within(self.renewed, every) || within(self.woke_at, WAKE_RENEWS) {
            return false;
        }
        self.renewed = Some(now);
        self.loaded = now;
        true
    }

    /// Why the tab does not park now, None when it may.
    pub(crate) fn why_awake(
        &self,
        now: Instant,
        page: PageKind,
        signed_in: bool,
    ) -> Option<String> {
        if self.parked {
            return None;
        }
        Some(if self.holds > 0 {
            format!("{} request(s) hold the tab", self.holds)
        } else if !signed_in {
            "no fresh outlook token".into()
        } else if page != PageKind::App {
            format!("the page is {page:?}, not the app")
        } else if self.refused {
            "a proxy blocks the park page, it is not tried any more".into()
        } else if self.fails > MAX_PARK_FAILS {
            format!(
                "parking failed {} times, it is not tried any more",
                self.fails
            )
        } else if self.retry_at.is_some_and(|t| now < t) {
            "waiting to try again after a failed park".into()
        } else if now.saturating_duration_since(self.last_use) < self.delay {
            "requests keep coming".into()
        } else {
            return None;
        })
    }

    /// Once per awake stretch longer then STUCK_AWAKE: the reason, for the log.
    pub(crate) fn stuck_awake(
        &mut self,
        now: Instant,
        page: PageKind,
        signed_in: bool,
    ) -> Option<String> {
        // a proxy that blocks parking was told once already when it happened, it is
        // no fault to warn about every awake stretch
        if self.told
            || self.refused
            || now.saturating_duration_since(self.awake_since) < STUCK_AWAKE
        {
            return None;
        }
        let why = self.why_awake(now, page, signed_in)?;
        self.told = true;
        Some(why)
    }

    pub(crate) fn is_parked(&self) -> bool {
        self.parked
    }

    /// A request needs the page. True when it has to wake the tab first.
    pub(crate) fn hold(&mut self, now: Instant) -> bool {
        self.holds += 1;
        self.last_use = now;
        self.parked
    }

    /// The request is done, the quiet period starts again.
    pub(crate) fn release(&mut self, now: Instant) {
        self.holds = self.holds.saturating_sub(1);
        self.last_use = now;
    }

    /// A request on a token of the cache: the tab may not navigate while it runs, but
    /// it does not need the outlook app, so the quiet period goes on. A inbox check
    /// every minute kept all tabs awake for ever before.
    pub(crate) fn hold_light(&mut self) {
        self.holds += 1;
    }

    pub(crate) fn release_light(&mut self) {
        self.holds = self.holds.saturating_sub(1);
    }

    /// Time to park: outlook works in the tab (signed in, its own token), nobody holds
    /// it and it was quiet long enough. Never on a login page or a page in between.
    pub(crate) fn due(&self, now: Instant, page: PageKind, signed_in: bool) -> bool {
        !self.parked
            && self.holds == 0
            && signed_in
            && page == PageKind::App
            && self.fails <= MAX_PARK_FAILS
            && self.retry_at.is_none_or(|t| now >= t)
            && now.saturating_duration_since(self.last_use) >= self.delay
    }

    /// Checks `due` and takes the park in one step, so no request slips in between.
    pub(crate) fn start_park(&mut self, now: Instant, page: PageKind, signed_in: bool) -> bool {
        let go = self.due(now, page, signed_in);
        if go {
            self.parked = true;
            self.parked_at = Some(now);
        }
        go
    }

    pub(crate) fn park_done(&mut self) {
        self.fails = 0;
        self.retry_at = None;
    }

    /// The park page did not come (a proxy that blocks it): the app stays, try much later.
    pub(crate) fn park_failed(&mut self, now: Instant) {
        self.parked = false;
        self.parked_at = None;
        self.fails += 1;
        self.last_use = now;
        self.retry_at = Some(now + PARK_RETRY * self.fails);
    }

    /// A proxy refused the park page (defender for cloud apps turns it in a blocked
    /// download): it does the same every time. True when there is a next page to try,
    /// else no tries anymore this session.
    pub(crate) fn park_refused(&mut self, now: Instant) -> bool {
        self.parked = false;
        self.parked_at = None;
        if self.page + 1 < PARK_PATHS.len() {
            self.page += 1;
            self.last_use = now;
            self.retry_at = None;
            return true;
        }
        self.fails = MAX_PARK_FAILS + 1;
        self.refused = true;
        self.last_use = now;
        self.retry_at = None;
        false
    }

    /// The tab is the app again, the quiet period starts now.
    pub(crate) fn woke(&mut self, now: Instant) {
        if let Some(t) = self.parked_at.take() {
            let short = now.saturating_duration_since(t) < SHORT_SLEEP;
            self.delay = if short { PARK_DELAY_BUSY } else { PARK_DELAY };
        }
        self.parked = false;
        self.last_use = now;
        self.awake_since = now;
        self.loaded = now;
        self.woke_at = Some(now);
        self.told = false;
    }
}
