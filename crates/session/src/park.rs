// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Parks the hidden outlook tab on a small static page of its own origin when the
//! session is quiet. The outlook web app holds over a gigabyte, the parked
//! page almost nothing, and the msal cache in the storage of that origin stays
//! reachable. The tab is woken (back to outlook on the same origin) before anything
//! needs the running app: a request, a reload for new tokens.

mod clock;
mod gate;
mod pages;

pub(crate) use clock::ParkClock;
pub(crate) use gate::InPage;
use gate::Gate;
pub(crate) use pages::{PageKind, page_kind, park_url, wake_url};
use pages::{navigate, no_sign_of_life, page_on_screen, reload, wait_for};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::json;
use tokio::sync::watch;
use url::Url;

use crate::browser::host_of;
use crate::cdp::Cdp;
use crate::filter::{behind_cloud_app_proxy, is_login_host, is_outlook_host};

/// quiet this long (no request, no wake) before the tab is parked
pub(crate) const PARK_DELAY: Duration = Duration::from_secs(90);
/// the same after a sleep that was hardly one. A mail check every 2 min woke the tab
/// each time after 20 s: outlook loaded the whole evening again, and a click had to wait
pub(crate) const PARK_DELAY_BUSY: Duration = Duration::from_secs(4 * 60);
/// a shorter sleep saves nothing
const SHORT_SLEEP: Duration = Duration::from_secs(60);
/// how often a page is unfrozen before a request, see `Parker::thaw_if_due`
const THAW_EVERY: Duration = Duration::from_secs(30);
/// the static page the tab parks on: the icon of owa, a plain image of 8 kB without
/// login. Not robots.txt, outlook sends that one to /mail/?realm=robots.txt (the
/// whole app again).
/// The second one when a proxy refuses the first: defender for cloud apps makes of
/// the icon a blocked download, but shows this static error page of outlook
const PARK_PATHS: [&str; 2] = ["/owa/favicon.ico", "/mail/olkerror.html"];
/// a wake that takes longer goes on anyway, the request then waits for its token
const WAKE_WAIT: Duration = Duration::from_secs(45);
/// a wake, a park or a reload holds new requests back this long while the running ones
/// finish. One that takes longer (a piece of a file on a slow line) is waited for with the
/// others going on
const FINISH_WAIT: Duration = Duration::from_secs(10);
/// and never longer than this for the long ones: who needs the new page gives up after
/// READY_WAIT (90 s), the load must fit in there too
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// a wake gives new tokens too, so no reload for them this short after it. A second request
/// with a 401 did that, and the ones that had waited for the wake lost their answer.
/// Shorter than GRAPH_AFTER_LOAD, a graph token that did not come may ask a reload then
const WAKE_RENEWS: Duration = Duration::from_secs(30);
/// after a reload for new tokens the page must be there within this, then requests go again
const RELOAD_WAIT: Duration = Duration::from_secs(20);
/// the park page must be there within this, else parking counts as failed
const PARK_WAIT: Duration = Duration::from_secs(15);
/// after a failed park the next try waits this long, times the failures in a row
const PARK_RETRY: Duration = Duration::from_secs(15 * 60);
/// more failures in a row than this and the session stops parking
const MAX_PARK_FAILS: u32 = 3;
/// awake this long without parking: the log says why, once
const STUCK_AWAKE: Duration = Duration::from_secs(10 * 60);
const LOAD_POLL: Duration = Duration::from_millis(250);

/// The park state of one browser, shared by the page watch and the requests.
#[derive(Clone)]
pub(crate) struct Parker {
    clock: Arc<Mutex<ParkClock>>,
    /// one navigation (park or wake) at a time
    nav: Arc<tokio::sync::Mutex<()>>,
    /// the requests in the page, before the tab wakes, parks or loads again they finish
    gate: Gate,
    start_url: Arc<str>,
}

/// Holds the tab awake while it lives. A light one only keeps it from navigating.
pub(crate) struct Hold {
    parker: Parker,
    light: bool,
}

impl Drop for Hold {
    fn drop(&mut self) {
        if self.light {
            self.parker.with_clock(ParkClock::release_light);
        } else {
            self.parker.with_clock(|c| c.release(Instant::now()));
        }
    }
}

impl Parker {
    pub(crate) fn new(start_url: &str) -> Self {
        Self {
            clock: Arc::new(Mutex::new(ParkClock::new(Instant::now()))),
            nav: Arc::new(tokio::sync::Mutex::new(())),
            gate: Gate::default(),
            start_url: Arc::from(start_url),
        }
    }

    fn with_clock<T>(&self, f: impl FnOnce(&mut ParkClock) -> T) -> T {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut clock)
    }

    /// Keep the tab from parking while the returned guard lives.
    /// The page did not answer: load outlook again, never the park page (that fixes
    /// nothing), never during a park or wake, max once per `every`. Not when it loaded
    /// again after the request was sent (`sent`), that was an older page.
    pub(crate) async fn reload_hung(
        &self,
        cdp: &crate::cdp::Cdp,
        session: &str,
        url: &tokio::sync::watch::Receiver<String>,
        every: Duration,
        sent: Instant,
    ) {
        if page_kind(&url.borrow()) == PageKind::Parked {
            // a reload of the park page fixes nothing: wake it, and wake it for every
            // request from now. Else the inbox check hung each time, for ever
            let first = self.with_clock(|c| !std::mem::replace(&mut c.parked_fetch_broken, true));
            if first {
                tracing::warn!(
                    "a request in the parked tab hung: the tab wakes for every request now"
                );
            }
            self.ensure_awake(cdp, session, url).await;
            return;
        }
        let _nav = self.nav.lock().await;
        let asked = Instant::now();
        if page_kind(&url.borrow()) == PageKind::Parked
            || !self.with_clock(|c| c.loaded <= sent && c.unstick_due(asked, every))
        {
            return;
        }
        tracing::warn!("outlook page did not answer, it loads again");
        // others can still run fine, then it waits for them. New ones wait for the new page
        let load = self.load_again(cdp, session, url, asked);
        let dead = no_sign_of_life(cdp, session);
        if let Err(e) = self.gate.leave(FINISH_WAIT, LONGEST_WAIT, true, dead, load).await {
            tracing::warn!("reload of the hanging page failed: {e:#}");
        }
    }

    /// Before a request: unfreeze the page, at most once per THAW_EVERY. A hidden page
    /// gets frozen by chromium after a while (the webview of the phone gateway did, with
    /// a hidden window): timers, messages and fetch answers stop there, only a evaluate
    /// still runs, so every request hung till its timeout and a reload helped for 3 min.
    /// Frozen and then active again lets it run, that was tested on the phone.
    pub(crate) async fn thaw_if_due(&self, cdp: &crate::cdp::Cdp, session: &str) {
        if !self.with_clock(|c| c.thaw_due(Instant::now(), THAW_EVERY)) {
            return;
        }
        // never on a page that is on screen: "frozen" makes chromium call WasHidden and
        // "active" does not show it again, so the sign-in page on the phone went white.
        // A page on screen is not frozen anyway
        if page_on_screen(cdp, session).await {
            return;
        }
        for state in ["frozen", "active"] {
            let set = cdp.call(
                "Page.setWebLifecycleState",
                serde_json::json!({ "state": state }),
                Some(session),
            );
            if let Err(e) = set.await {
                tracing::debug!("page lifecycle {state}: {e:#}");
                return;
            }
        }
    }

    /// Requests can not go from the park page in this session (one hung there).
    pub(crate) fn parked_fetch_broken(&self) -> bool {
        self.with_clock(|c| c.parked_fetch_broken)
    }

    /// A reload for new tokens may go now (one per RENEW_EVERY, for this browser).
    pub(crate) fn renew_due(&self, every: Duration) -> bool {
        self.with_clock(|c| c.renew_due(Instant::now(), every))
    }

    pub(crate) fn loaded_within(&self, within: Duration) -> bool {
        self.with_clock(|c| c.loaded_within(Instant::now(), within))
    }

    pub(crate) fn graph_renew_due(&self, every: Duration) -> bool {
        self.with_clock(|c| c.graph_renew_due(Instant::now(), every))
    }

    /// A request waited for a graph token for nothing.
    pub(crate) fn graph_missed(&self) {
        self.with_clock(|c| c.graph_missed = Some(Instant::now()));
    }

    pub(crate) fn graph_missed_within(&self, within: Duration) -> bool {
        self.with_clock(|c| c.graph_missed_within(Instant::now(), within))
    }

    /// Says in the log once when the tab stays awake long, and why.
    pub(crate) fn tell_if_stuck(&self, page: PageKind, signed_in: bool) {
        if let Some(why) = self.with_clock(|c| c.stuck_awake(Instant::now(), page, signed_in)) {
            tracing::warn!(
                "hidden outlook tab awake for over {} min and not parked: {why}",
                STUCK_AWAKE.as_secs() / 60
            );
        }
    }

    pub(crate) fn hold(&self) -> Hold {
        self.with_clock(|c| c.hold(Instant::now()));
        Hold {
            parker: self.clone(),
            light: false,
        }
    }

    /// For a request that can go on the token of the cache, parked or not.
    pub(crate) fn hold_light(&self) -> Hold {
        self.with_clock(ParkClock::hold_light);
        Hold {
            parker: self.clone(),
            light: true,
        }
    }

    /// Hold this while a request runs in the page. Waits when the tab goes to an other page now.
    pub(crate) async fn in_page(&self) -> InPage {
        self.gate.enter().await
    }

    /// Go to an other page with `nav`, when the requests in the page are done.
    async fn leave_page<T>(&self, cdp: &Cdp, session: &str, nav: impl Future<Output = T>) -> T {
        self.gate.leave(FINISH_WAIT, LONGEST_WAIT, false, no_sign_of_life(cdp, session), nav).await
    }

    /// The page goes soon, it waits for its requests.
    pub(crate) fn page_leaves(&self) -> bool {
        self.gate.leaving()
    }

    fn is_parked(&self) -> bool {
        self.with_clock(|c| c.is_parked())
    }

    /// Wake a parked tab and wait till outlook loaded. True when it woke it, the app
    /// then loads fresh and gets new tokens by itself.
    pub(crate) async fn ensure_awake(
        &self,
        cdp: &Cdp,
        session: &str,
        url_rx: &watch::Receiver<String>,
    ) -> bool {
        // the flag, or the page itself: a wake that failed before left it parked
        let parked = || self.is_parked() || page_kind(&url_rx.borrow()) == PageKind::Parked;
        if !parked() {
            return false;
        }
        // a park still going on finishes first, then this sees how it went
        let _nav = self.nav.lock().await;
        if !parked() {
            return false;
        }
        let current = url_rx.borrow().clone();
        let target =
            wake_url(&current, &self.start_url).unwrap_or_else(|| self.start_url.to_string());
        let host = host_of(&target);
        tracing::info!("waking the hidden outlook tab ({host})");
        let started = Instant::now();
        let outcome = async {
            navigate(cdp, session, &target).await?;
            wait_for(cdp, session, url_rx, WAKE_WAIT, |k| k != PageKind::Parked).await
        };
        // a delete that ran in the parked page lost its answer in the wake
        let outcome = self.leave_page(cdp, session, outcome).await;
        match outcome {
            Ok(()) => tracing::info!(
                "hidden outlook tab awake after {} ms",
                started.elapsed().as_millis()
            ),
            Err(e) => tracing::warn!("waking the hidden outlook tab: {e:#}"),
        }
        // also after a failure: the request goes on and waits for its token
        self.with_clock(|c| c.woke(Instant::now()));
        true
    }

    /// Load outlook again when its turn comes. Not when an other one did that since `asked`.
    async fn load_again(
        &self,
        cdp: &Cdp,
        session: &str,
        url_rx: &watch::Receiver<String>,
        asked: Instant,
    ) -> Result<()> {
        let done = self.with_clock(|c| {
            let done = c.loaded > asked;
            if !done {
                // the wait for the requests does not count as loading time
                c.loaded = Instant::now();
                c.renewed = Some(c.loaded);
            }
            done
        });
        if done {
            return Ok(());
        }
        reload(cdp, session, url_rx, RELOAD_WAIT).await
    }

    /// Load outlook again for new tokens, after the requests in the page.
    pub(crate) async fn reload_for_tokens(
        &self,
        cdp: &Cdp,
        session: &str,
        url_rx: &watch::Receiver<String>,
    ) -> Result<()> {
        let load = self.load_again(cdp, session, url_rx, Instant::now());
        self.leave_page(cdp, session, load).await
    }

    /// Park the tab when it is time. Runs in its own task, never two at once.
    pub(crate) async fn maybe_park(
        &self,
        cdp: &Cdp,
        session: &str,
        url_rx: &watch::Receiver<String>,
        signed_in: bool,
    ) {
        let Ok(_nav) = self.nav.try_lock() else {
            return;
        };
        let current = url_rx.borrow().clone();
        let kind = page_kind(&current);
        let path = self.with_clock(|c| c.park_path());
        let Some(target) = park_url(&current, path) else {
            return;
        };
        if !self.with_clock(|c| c.start_park(Instant::now(), kind, signed_in)) {
            return;
        }
        let host = host_of(&target);
        let outcome = async {
            let parked = async {
                navigate(cdp, session, &target).await?;
                wait_for(cdp, session, url_rx, PARK_WAIT, |k| k == PageKind::Parked).await
            }
            .await;
            // where is it now: still the app, or half way
            if parked.is_err() && page_kind(&url_rx.borrow()) != PageKind::App {
                // not the app and not parked: wake it like a parked one
                let back = wake_url(&target, &self.start_url)
                    .unwrap_or_else(|| self.start_url.to_string());
                let _ = navigate(cdp, session, &back).await;
            }
            parked
        };
        // nothing runs now, but a request can come while the park page loads
        let outcome = self.leave_page(cdp, session, outcome).await;
        match outcome {
            Ok(()) => {
                self.with_clock(ParkClock::park_done);
                tracing::info!("hidden outlook tab parked ({host})");
            }
            Err(e) => {
                let refused = format!("{e:#}").contains(CAME_AS_DOWNLOAD);
                if refused {
                    tracing::info!("the proxy of {host} blocks the park page {path}");
                } else {
                    tracing::warn!("parking the hidden outlook tab failed ({host}): {e:#}");
                }
                if refused {
                    // a company proxy, it will not change: the next page, or stop
                    // trying and say it once
                    if !self.with_clock(|c| c.park_refused(Instant::now())) {
                        tracing::info!(
                            "the proxy of {host} blocks every park page, the hidden outlook tab stays awake this session"
                        );
                    }
                } else {
                    self.with_clock(|c| c.park_failed(Instant::now()));
                }
            }
        }
    }
}

/// the error of a navigation that the browser turned in a download
const CAME_AS_DOWNLOAD: &str = "the page came as a download";

#[cfg(test)]
mod tests;
