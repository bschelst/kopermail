// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Parks the hidden outlook tab on a small static page of its own origin when the
//! session is quiet. The outlook web app holds over a gigabyte, the parked
//! page almost nothing, and the msal cache in the storage of that origin stays
//! reachable. The tab is woken (back to outlook on the same origin) before anything
//! needs the running app: a request, a reload for new tokens.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::json;
use tokio::sync::watch;
use url::Url;

use crate::cdp::Cdp;
use crate::filter::{behind_cloud_app_proxy, is_login_host, is_outlook_host};

/// quiet this long (no request, no wake) before the tab is parked
pub(crate) const PARK_DELAY: Duration = Duration::from_secs(90);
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
/// the park page must be there within this, else parking counts as failed
const PARK_WAIT: Duration = Duration::from_secs(15);
/// after a failed park the next try waits this long, times the failures in a row
const PARK_RETRY: Duration = Duration::from_secs(15 * 60);
/// more failures in a row than this and the session stops parking
const MAX_PARK_FAILS: u32 = 3;
/// awake this long without parking: the log says why, once
const STUCK_AWAKE: Duration = Duration::from_secs(10 * 60);
const LOAD_POLL: Duration = Duration::from_millis(250);

/// What the top page of the tab is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageKind {
    /// the outlook web app (any page of an outlook host but the park page)
    App,
    /// the park page of an outlook origin
    Parked,
    /// microsoft's sign-in pages
    Login,
    /// anything else (about:blank, a landing page)
    Other,
}

/// An outlook app host: outlook.office.com, outlook.live.com, outlook.cloud.microsoft,
/// also behind the cloud app proxy (outlook.office.com.mcas.ms). Not graph, not delve.
fn outlook_app_host(host: &str) -> bool {
    let real = behind_cloud_app_proxy(host).unwrap_or(host);
    real.starts_with("outlook.") && is_outlook_host(host)
}

pub(crate) fn page_kind(url: &str) -> PageKind {
    let Ok(u) = Url::parse(url) else {
        return PageKind::Other;
    };
    let Some(host) = u.host_str().map(str::to_ascii_lowercase) else {
        return PageKind::Other;
    };
    if is_login_host(&host) {
        return PageKind::Login;
    }
    if u.scheme() != "https" || !outlook_app_host(&host) {
        return PageKind::Other;
    }
    if PARK_PATHS.contains(&u.path()) {
        PageKind::Parked
    } else {
        PageKind::App
    }
}

/// "https://<host>" of an outlook page, None for anything else.
fn outlook_origin(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    (u.scheme() == "https" && u.port().is_none() && outlook_app_host(&host))
        .then(|| format!("https://{host}"))
}

/// The park page `path` on the same origin as the app page `url`.
pub(crate) fn park_url(url: &str, path: &str) -> Option<String> {
    (page_kind(url) == PageKind::App)
        .then(|| outlook_origin(url))
        .flatten()
        .map(|o| format!("{o}{path}"))
}

/// The app on the same origin as the parked page, so its cache is found again: the
/// start url when that is the same origin, else /mail/ of the origin.
pub(crate) fn wake_url(parked: &str, start: &str) -> Option<String> {
    let origin = outlook_origin(parked)?;
    if outlook_origin(start).as_deref() == Some(origin.as_str()) {
        return Some(start.to_owned());
    }
    Some(format!("{origin}/mail/"))
}

/// The pure part: when may the tab park, and does a request have to wake it first.
#[derive(Debug)]
pub(crate) struct ParkClock {
    parked: bool,
    /// requests that need the page right now
    holds: usize,
    last_use: Instant,
    fails: u32,
    retry_at: Option<Instant>,
    /// awake since this, and if that long stretch was told in the log already
    awake_since: Instant,
    told: bool,
    /// the last reload for new tokens, per browser: one static for all accounts let
    /// the renew of one account wait on the other
    renewed: Option<Instant>,
    /// when outlook last loaded fresh (start, wake or a reload): only while it loads
    /// it asks graph, so a graph token can come until a while after this
    loaded: Instant,
    /// the last load just for a graph token: behind the defender proxy it comes some
    /// times never, then not every 90 s a reload of the mail tab for nothing
    graph_renewed: Option<Instant>,
    /// the last reload of a page that hung: a own clock, a token reload just before
    /// may not stop it (then every waiting request hung its 90 s again)
    unstuck: Option<Instant>,
    /// a request in the parked tab hung once: this session can not fetch from the park
    /// page (a gateway browser did that), every request wakes the tab first from then
    parked_fetch_broken: bool,
    /// the last thaw of the page (see `thaw_if_due`)
    thawed: Option<Instant>,
    /// a proxy blocks every park page, parking is off for this session
    refused: bool,
    /// which of PARK_PATHS: the next one after a proxy refused one
    page: usize,
}

impl ParkClock {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            parked: false,
            holds: 0,
            last_use: now,
            fails: 0,
            retry_at: None,
            awake_since: now,
            told: false,
            renewed: None,
            loaded: now,
            graph_renewed: None,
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
        if self
            .renewed
            .is_some_and(|t| now.saturating_duration_since(t) < every)
        {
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
        } else if now.saturating_duration_since(self.last_use) < PARK_DELAY {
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
            && now.saturating_duration_since(self.last_use) >= PARK_DELAY
    }

    /// Checks `due` and takes the park in one step, so no request slips in between.
    pub(crate) fn start_park(&mut self, now: Instant, page: PageKind, signed_in: bool) -> bool {
        let go = self.due(now, page, signed_in);
        if go {
            self.parked = true;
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
        self.fails += 1;
        self.last_use = now;
        self.retry_at = Some(now + PARK_RETRY * self.fails);
    }

    /// A proxy refused the park page (defender for cloud apps turns it in a blocked
    /// download): it does the same every time. True when there is a next page to try,
    /// else no tries anymore this session.
    pub(crate) fn park_refused(&mut self, now: Instant) -> bool {
        self.parked = false;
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
        self.parked = false;
        self.last_use = now;
        self.awake_since = now;
        self.loaded = now;
        self.told = false;
    }
}

/// The park state of one browser, shared by the page watch and the requests.
#[derive(Clone)]
pub(crate) struct Parker {
    clock: Arc<Mutex<ParkClock>>,
    /// one navigation (park or wake) at a time
    nav: Arc<tokio::sync::Mutex<()>>,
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
            start_url: Arc::from(start_url),
        }
    }

    fn with_clock<T>(&self, f: impl FnOnce(&mut ParkClock) -> T) -> T {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut clock)
    }

    /// Keep the tab from parking while the returned guard lives.
    /// The page did not answer: load outlook again, never the park page (that fixes
    /// nothing), never during a park or wake, max once per `every`.
    pub(crate) async fn reload_hung(
        &self,
        cdp: &crate::cdp::Cdp,
        session: &str,
        url: &tokio::sync::watch::Receiver<String>,
        every: Duration,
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
        if page_kind(&url.borrow()) == PageKind::Parked
            || !self.with_clock(|c| c.unstick_due(Instant::now(), every))
        {
            return;
        }
        tracing::warn!("outlook page did not answer, it loads again");
        if let Err(e) = cdp
            .call("Page.reload", serde_json::json!({}), Some(session))
            .await
        {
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
        let host = host_only(&target);
        tracing::info!("waking the hidden outlook tab ({host})");
        let started = Instant::now();
        let outcome = async {
            navigate(cdp, session, &target).await?;
            wait_for(cdp, session, url_rx, WAKE_WAIT, |k| k != PageKind::Parked).await
        }
        .await;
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
        let host = host_only(&target);
        let outcome = async {
            navigate(cdp, session, &target).await?;
            wait_for(cdp, session, url_rx, PARK_WAIT, |k| k == PageKind::Parked).await
        }
        .await;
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
                // where is it now: still the app, or half way
                let still_app = page_kind(&url_rx.borrow()) == PageKind::App;
                if !still_app {
                    // not the app and not parked: wake it like a parked one
                    let back = wake_url(&target, &self.start_url)
                        .unwrap_or_else(|| self.start_url.to_string());
                    let _ = navigate(cdp, session, &back).await;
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

fn host_only(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "-".into())
}

async fn navigate(cdp: &Cdp, session: &str, url: &str) -> Result<()> {
    let out = cdp
        .call("Page.navigate", json!({ "url": url }), Some(session))
        .await?;
    // a download (a proxy that blocks the page) or a network error
    if out["isDownload"].as_bool() == Some(true) {
        bail!("{CAME_AS_DOWNLOAD}");
    }
    if let Some(err) = out["errorText"].as_str().filter(|e| !e.is_empty()) {
        bail!("navigation failed: {err}");
    }
    Ok(())
}

/// Wait till the top page is of the wanted kind and done loading.
async fn wait_for(
    cdp: &Cdp,
    session: &str,
    url_rx: &watch::Receiver<String>,
    limit: Duration,
    want: impl Fn(PageKind) -> bool,
) -> Result<()> {
    let start = Instant::now();
    loop {
        let kind = page_kind(&url_rx.borrow());
        if want(kind) && document_complete(cdp, session).await {
            return Ok(());
        }
        if start.elapsed() > limit {
            bail!("page not ready within {} s", limit.as_secs());
        }
        tokio::time::sleep(LOAD_POLL).await;
    }
}

async fn document_complete(cdp: &Cdp, session: &str) -> bool {
    cdp.call(
        "Runtime.evaluate",
        json!({ "expression": "document.readyState", "returnByValue": true }),
        Some(session),
    )
    .await
    .is_ok_and(|v| v["result"]["value"] == "complete")
}

/// The page is on screen now (the sign-in page on the phone). A evaluate works also
/// on a frozen page, so this answers there too. No answer counts as not on screen,
/// then the thaw goes like before
async fn page_on_screen(cdp: &Cdp, session: &str) -> bool {
    cdp.call(
        "Runtime.evaluate",
        json!({ "expression": "document.visibilityState", "returnByValue": true }),
        Some(session),
    )
    .await
    .is_ok_and(|v| v["result"]["value"] == "visible")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thaw_goes_at_most_once_per_stretch() {
        let t0 = Instant::now();
        let mut c = ParkClock::new(t0);
        // the first request thaws at once
        assert!(c.thaw_due(t0, THAW_EVERY));
        // the requests right after not, a burst does not freeze the page each time
        assert!(!c.thaw_due(t0 + Duration::from_secs(5), THAW_EVERY));
        assert!(c.thaw_due(t0 + THAW_EVERY, THAW_EVERY));
        // its own clock: a reload or a token renew does not count for it
        assert!(c.unstick_due(t0 + THAW_EVERY, Duration::from_secs(90)));
        assert!(c.thaw_due(t0 + THAW_EVERY * 2, THAW_EVERY));
    }

    #[test]
    fn a_hang_reload_has_its_own_clock() {
        let t0 = Instant::now();
        let mut c = ParkClock::new(t0);
        let every = Duration::from_secs(90);
        // a token reload just now does not stop the reload of a hanging page
        assert!(c.renew_due(t0, every));
        assert!(c.unstick_due(t0, every));
        assert!(!c.unstick_due(t0 + Duration::from_secs(10), every));
        // that reload gave new tokens, no second reload for them right after
        assert!(!c.renew_due(t0 + Duration::from_secs(10), every));
        assert!(c.unstick_due(t0 + Duration::from_secs(91), every));
    }

    fn quiet_clock() -> (ParkClock, Instant) {
        let start = Instant::now();
        (ParkClock::new(start), start + PARK_DELAY)
    }

    #[test]
    fn pages_are_told_apart() {
        assert_eq!(page_kind("https://outlook.office.com/mail/"), PageKind::App);
        assert_eq!(page_kind("https://outlook.live.com/mail/0/"), PageKind::App);
        assert_eq!(
            page_kind("https://outlook.office.com.mcas.ms/mail/inbox"),
            PageKind::App
        );
        assert_eq!(
            page_kind("https://outlook.cloud.microsoft/mail/"),
            PageKind::App
        );
        assert_eq!(
            page_kind("https://outlook.office.com/owa/favicon.ico"),
            PageKind::Parked
        );
        assert_eq!(
            page_kind("https://outlook.office.com.mcas.ms/owa/favicon.ico"),
            PageKind::Parked
        );
        assert_eq!(
            page_kind("https://login.microsoftonline.com/common/oauth2"),
            PageKind::Login
        );
        assert_eq!(page_kind("https://login.live.com/"), PageKind::Login);
        assert_eq!(page_kind("about:blank"), PageKind::Other);
        assert_eq!(page_kind("https://www.microsoft.com/en/"), PageKind::Other);
        // graph and delve are no app page, plain http neither
        assert_eq!(
            page_kind("https://graph.microsoft.com/v1.0/me"),
            PageKind::Other
        );
        assert_eq!(
            page_kind("http://outlook.office.com/mail/"),
            PageKind::Other
        );
        assert_eq!(
            page_kind("https://outlook.office.com.evil.example/"),
            PageKind::Other
        );
    }

    #[test]
    fn park_and_wake_stay_on_the_same_origin() {
        assert_eq!(
            park_url(
                "https://outlook.office.com/mail/inbox/id/AAx?x=1",
                PARK_PATHS[0]
            )
            .as_deref(),
            Some("https://outlook.office.com/owa/favicon.ico")
        );
        assert_eq!(
            park_url("https://outlook.office.com.mcas.ms/mail/", PARK_PATHS[1]).as_deref(),
            Some("https://outlook.office.com.mcas.ms/mail/olkerror.html")
        );
        assert_eq!(
            park_url("https://login.microsoftonline.com/x", PARK_PATHS[0]),
            None
        );
        assert_eq!(
            park_url("https://outlook.office.com/owa/favicon.ico", PARK_PATHS[0]),
            None
        );
        // the second page counts as parked too, not as the app
        assert_eq!(
            page_kind("https://outlook.office.com.mcas.ms/mail/olkerror.html"),
            PageKind::Parked
        );
        let work = crate::START_URL;
        let personal = crate::PERSONAL_START_URL;
        assert_eq!(
            wake_url("https://outlook.office.com/owa/favicon.ico", work).as_deref(),
            Some(work)
        );
        assert_eq!(
            wake_url("https://outlook.live.com/owa/favicon.ico", personal).as_deref(),
            Some(personal)
        );
        assert_eq!(
            wake_url("https://outlook.office.com.mcas.ms/owa/favicon.ico", work).as_deref(),
            Some("https://outlook.office.com.mcas.ms/mail/")
        );
        assert_eq!(
            wake_url("https://outlook.cloud.microsoft/owa/favicon.ico", work).as_deref(),
            Some("https://outlook.cloud.microsoft/mail/")
        );
        assert_eq!(wake_url("about:blank", work), None);
    }

    #[test]
    fn parks_only_after_the_quiet_period() {
        let start = Instant::now();
        let clock = ParkClock::new(start);
        assert!(!clock.due(start + Duration::from_secs(5), PageKind::App, true));
        assert!(clock.due(start + PARK_DELAY, PageKind::App, true));
    }

    #[test]
    fn requests_on_a_cached_token_do_not_keep_the_tab_awake() {
        let start = Instant::now();
        let mut clock = ParkClock::new(start);
        // a inbox check every minute, each on the token of the cache
        for m in 1..=3 {
            let _ = m;
            clock.hold_light();
            // not while it runs: the tab may not navigate under a request
            assert!(!clock.due(start + PARK_DELAY * 2, PageKind::App, true));
            clock.release_light();
        }
        assert!(clock.due(start + PARK_DELAY, PageKind::App, true));
        // a request that needed the app starts the quiet period again
        clock.hold(start + PARK_DELAY);
        clock.release(start + PARK_DELAY);
        assert!(!clock.due(
            start + PARK_DELAY + Duration::from_secs(5),
            PageKind::App,
            true
        ));
    }

    #[test]
    fn a_proxy_that_blocks_the_park_page_stops_the_tries_at_once() {
        let start = Instant::now();
        let mut clock = ParkClock::new(start);
        let later = start + PARK_DELAY;
        assert_eq!(clock.park_path(), PARK_PATHS[0]);
        assert!(clock.start_park(later, PageKind::App, true));
        // the icon refused: the error page of outlook is next, after the quiet period
        assert!(clock.park_refused(later));
        assert_eq!(clock.park_path(), PARK_PATHS[1]);
        assert!(!clock.due(later, PageKind::App, true));
        let next = later + PARK_DELAY;
        assert!(clock.start_park(next, PageKind::App, true));
        // that one refused too: no more pages
        assert!(!clock.park_refused(next));
        let later = next;
        // also hours later: no new try, and the reason says why
        let much_later = later + Duration::from_secs(24 * 3600);
        assert!(!clock.due(much_later, PageKind::App, true));
        let why = clock
            .why_awake(much_later, PageKind::App, true)
            .unwrap_or_default();
        assert!(why.contains("proxy"), "{why}");
        // and no "awake for over 10 min" warning for it, it was said once
        assert_eq!(clock.stuck_awake(much_later, PageKind::App, true), None);
    }

    #[test]
    fn never_parks_a_login_page_or_a_tab_still_signing_in() {
        let (clock, later) = quiet_clock();
        assert!(!clock.due(later, PageKind::Login, true));
        assert!(!clock.due(later, PageKind::Other, true));
        assert!(!clock.due(later, PageKind::App, false));
        assert!(!clock.due(later, PageKind::Parked, true));
    }

    #[test]
    fn never_parks_while_a_request_holds_the_tab() {
        let (mut clock, later) = quiet_clock();
        assert!(!clock.hold(later));
        assert!(!clock.due(later + PARK_DELAY, PageKind::App, true));
        clock.release(later + PARK_DELAY);
        // the release starts the quiet period again
        assert!(!clock.due(later + PARK_DELAY, PageKind::App, true));
        assert!(clock.due(later + PARK_DELAY * 2, PageKind::App, true));
        // more releases than holds do not go below zero
        clock.release(later);
        clock.hold(later);
        assert!(!clock.due(later + PARK_DELAY * 3, PageKind::App, true));
    }

    #[test]
    fn a_request_on_a_parked_tab_wakes_it() {
        let (mut clock, later) = quiet_clock();
        assert!(clock.start_park(later, PageKind::App, true));
        assert!(clock.is_parked());
        // no second park while parked
        assert!(!clock.start_park(later, PageKind::App, true));
        assert!(clock.hold(later), "a hold on a parked tab must wake it");
        clock.woke(later);
        assert!(!clock.is_parked());
        clock.release(later);
        assert!(!clock.due(later + Duration::from_secs(1), PageKind::App, true));
    }

    #[test]
    fn a_failed_park_waits_and_gives_up_after_a_few() {
        let (mut clock, mut now) = quiet_clock();
        for n in 1..=MAX_PARK_FAILS + 1 {
            assert!(clock.start_park(now, PageKind::App, true), "try {n}");
            clock.park_failed(now);
            assert!(!clock.is_parked());
            assert!(!clock.due(now + PARK_DELAY, PageKind::App, true));
            now += PARK_RETRY * n;
        }
        assert!(!clock.due(now + PARK_RETRY * 10, PageKind::App, true));
    }

    #[test]
    fn a_good_park_clears_the_failures() {
        let (mut clock, now) = quiet_clock();
        assert!(clock.start_park(now, PageKind::App, true));
        clock.park_failed(now);
        let later = now + PARK_RETRY;
        assert!(clock.start_park(later, PageKind::App, true));
        clock.park_done();
        clock.woke(later);
        assert!(clock.due(later + PARK_DELAY, PageKind::App, true));
    }

    #[test]
    fn renew_counts_per_clock() {
        let now = Instant::now();
        let every = Duration::from_secs(90);
        let (mut a, mut b) = (ParkClock::new(now), ParkClock::new(now));
        assert!(a.renew_due(now, every));
        assert!(!a.renew_due(now + Duration::from_secs(10), every));
        // an other account is not held up by the renew of the first
        assert!(b.renew_due(now + Duration::from_secs(10), every));
        assert!(a.renew_due(now + every, every));
    }

    #[test]
    fn a_wake_or_reload_counts_as_a_fresh_load() {
        let t0 = Instant::now();
        let win = Duration::from_secs(45);
        let mut c = ParkClock::new(t0);
        // the start is a load too
        assert!(c.loaded_within(t0 + Duration::from_secs(10), win));
        let later = t0 + Duration::from_secs(600);
        assert!(!c.loaded_within(later, win));
        c.woke(later);
        assert!(c.loaded_within(later + Duration::from_secs(30), win));
        let again = later + Duration::from_secs(600);
        assert!(!c.loaded_within(again, win));
        assert!(c.renew_due(again, Duration::from_secs(90)));
        assert!(c.loaded_within(again + Duration::from_secs(1), win));
        // a renew that is not due yet loads nothing, so the wait ends
        let soon = again + Duration::from_secs(60);
        assert!(!c.renew_due(soon, Duration::from_secs(90)));
        assert!(!c.loaded_within(soon, win));
        // a hung page that loads again is a load too
        assert!(c.unstick_due(soon, Duration::from_secs(90)));
        assert!(c.loaded_within(soon, win));
    }

    #[test]
    fn graph_reloads_only_now_and_then() {
        let t0 = Instant::now();
        let every = Duration::from_secs(600);
        let mut c = ParkClock::new(t0);
        assert!(c.graph_renew_due(t0, every));
        assert!(!c.graph_renew_due(t0 + Duration::from_secs(90), every));
        assert!(c.graph_renew_due(t0 + every, every));
    }

    #[test]
    fn a_long_awake_tab_says_why_once() {
        let now = Instant::now();
        let mut clock = ParkClock::new(now);
        let _ = clock.hold(now);
        assert_eq!(
            clock.stuck_awake(now + PARK_DELAY, PageKind::App, true),
            None
        );
        let late = now + STUCK_AWAKE;
        let why = clock.stuck_awake(late, PageKind::App, true);
        assert!(why.is_some_and(|w| w.contains("hold")));
        assert_eq!(
            clock.stuck_awake(late, PageKind::App, true),
            None,
            "only once"
        );
        // a wake starts a new stretch
        clock.release(late);
        clock.woke(late);
        let later = late + STUCK_AWAKE;
        let why = clock.stuck_awake(later, PageKind::App, false);
        assert!(why.is_some_and(|w| w.contains("token")));
        // a tab that may park has no reason to tell
        let mut quiet = ParkClock::new(now);
        assert_eq!(
            quiet.stuck_awake(now + STUCK_AWAKE, PageKind::App, true),
            None
        );
    }
}
