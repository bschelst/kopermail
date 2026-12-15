// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The session flow: start the browser, attach to its page, listen to the network,
//! and relaunch with a window when Microsoft asks to sign in.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::Instrument as _;

use anyhow::{Context, Result, anyhow, bail};
use outlook_core::{ObservedEndpoint, SessionState};
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tokio::sync::watch;
use url::Url;

use crate::cdp::{Cdp, CdpEvent};
use crate::filter::{
    bearer_from_headers, behind_cloud_app_proxy, is_login_host, is_outlook_host, redact_path,
};
use crate::launch::{find_browser, launch};
use crate::page::{FetchRequest, FetchResponse, LokiHost, fetch_in_page};
use crate::park::{Parker, page_kind};
use crate::tokens::{Secret, TokenCache, scope_of};

const POLL: Duration = Duration::from_secs(2);
/// a user gets 10 minutes to finish sign-in (mfa included)
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(600);
/// outlook passes the login page on almost every start (its token cache key is a
/// session cookie), with a saved sign-in it comes back by itself. Only a hidden browser
/// that stays on the login page this long really needs a window.
const HIDDEN_LOGIN_GRACE: Duration = Duration::from_secs(25);
/// outlook open in the hidden browser without any outlook token this long: something on
/// the page waits for a person (a question of microsoft, an error), so a window shows it
const OUTLOOK_QUIET_GRACE: Duration = Duration::from_secs(90);
/// polls in a row that outlook works in the sign-in window before it goes hidden
const READY_POLLS: u32 = 2;
/// tries (one per poll) to find the cache key cookie, about a minute
const KEY_TRIES: u32 = 30;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub browser: Option<PathBuf>,
    /// own profile so we never touch the user's normal browser profile
    pub profile_dir: PathBuf,
    pub headless: bool,
    /// the account to click on microsoft's "pick an account" page
    pub account_hint: Option<String>,
    /// the name of the account, for the bar in the sign-in window (no secret)
    pub account_name: Option<String>,
    /// where the session starts: None is outlook for work (microsoft 365),
    /// Some for a personal outlook.com account (outlook.live.com)
    pub start_url: Option<String>,
    /// a window from the start only to sign in (a new account): once outlook works it
    /// goes hidden, and closing it means "go on without a window", not a crash
    pub sign_in_window: bool,
    /// which account this is in the log ("primary", "a17..."), never an address
    pub label: String,
    /// the browser runs on a other machine through kopermail-gateway; `browser` and
    /// `profile_dir` are not used then, the gateway has its own
    pub gateway: Option<crate::remote::GatewayTarget>,
}

/// The session browser: started here, or on the gateway. Dropping it stops it.
enum Browser {
    // boxed: a Launched is far bigger than the remote handle
    Local(Box<crate::launch::Launched>),
    Remote(crate::remote::RemoteBrowser),
}

impl Browser {
    async fn start(
        cfg: &SessionConfig,
        exe: Option<&std::path::Path>,
        headless: bool,
        start_url: &str,
    ) -> Result<(Self, Cdp, UnboundedReceiver<CdpEvent>)> {
        if let Some(target) = &cfg.gateway {
            let (cdp, events, remote) =
                crate::remote::connect_with_retry(target, &cfg.label, headless, start_url).await?;
            return Ok((Self::Remote(remote), cdp, events));
        }
        let exe = exe.context("no browser")?;
        let mut launched = launch(exe, &cfg.profile_dir, headless, start_url).await?;
        let (cdp, events) = launched.connect()?;
        Ok((Self::Local(Box::new(launched)), cdp, events))
    }

    /// True when a local browser had to be killed.
    async fn wait_exit(self, limit: Duration) -> bool {
        match self {
            Self::Local(l) => (*l).wait_exit(limit).await,
            Self::Remote(r) => {
                r.wait_exit(limit).await;
                false
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum SessionEvent {
    State(SessionState),
    Endpoint(ObservedEndpoint),
}

const COMMAND_QUEUE: usize = 32;
/// error bodies are cut here, they are only for the message
const ERROR_SNIPPET: usize = 200;

pub struct Command {
    req: FetchRequest,
    reply: oneshot::Sender<Result<FetchResponse>>,
    /// set by the session when its page is outlook.live.com (a personal account)
    personal: Arc<std::sync::atomic::AtomicBool>,
}

/// Sends api requests to the running session. Cheap to clone.
/// how often a throttled request (429, 503) is asked again
const THROTTLE_RETRIES: u32 = 3;
/// the longest one request may take, waiting for a token included: a session that is
/// still at its sign-in does not take requests, and the screen may not wait for ever
const REQUEST_TIMEOUT: Duration = Duration::from_secs(150);
/// no request of the session back in this long while others wait for a slot: the
/// session hangs. Longer then a request may take (REQUEST_TIMEOUT) plus a pause
const SLOT_WAIT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub struct SessionHandle {
    tx: mpsc::Sender<Command>,
    /// a shared mailbox: its address, the outlook paths of "me" go to it instead
    mailbox: Option<Arc<str>>,
    /// one for the whole session, its shared mailboxes too
    throttle: Throttle,
    /// the queue its requests wait in: bulk work has its own, smaller one
    lane: Lane,
    /// the page is outlook.live.com: a personal account, its changes go through the
    /// routes of that web app (owa service.svc), the rest api refuses them there
    personal: Arc<std::sync::atomic::AtomicBool>,
}

/// The two queues of a session. Bulk work (a delete of a thousand mails) gets its own
/// few slots, so sending, reading and sync still go out while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lane {
    #[default]
    Fast,
    Bulk,
}

/// requests of one session out at the same time in the fast lane (reading, sync,
/// sending), the rest wait their turn
const FAST_SLOTS: usize = 3;
/// and in the bulk lane: a bulk action on a thousand mails is a slow queue of its own,
/// not a thousand requests at once and not in the way of the rest
const BULK_SLOTS: usize = 2;
/// the longest a throttled session pauses at once
const MAX_PAUSE: Duration = Duration::from_secs(60);

/// The queue of a session: a few requests out at once, and when microsoft says "too
/// many" (429/503) the whole session pauses, not only the request that heard it.
#[derive(Clone)]
struct Throttle {
    fast: Arc<tokio::sync::Semaphore>,
    bulk: Arc<tokio::sync::Semaphore>,
    until: Arc<std::sync::Mutex<Option<tokio::time::Instant>>>,
    /// when a request last came back, the queue moves as long as this changes
    last_done: Arc<std::sync::Mutex<tokio::time::Instant>>,
}

impl Throttle {
    fn new() -> Self {
        Self {
            fast: Arc::new(tokio::sync::Semaphore::new(FAST_SLOTS)),
            bulk: Arc::new(tokio::sync::Semaphore::new(BULK_SLOTS)),
            until: Arc::new(std::sync::Mutex::new(None)),
            last_done: Arc::new(std::sync::Mutex::new(tokio::time::Instant::now())),
        }
    }

    fn done(&self) {
        *self.last_done.lock().unwrap_or_else(|e| e.into_inner()) = tokio::time::Instant::now();
    }

    /// A slot of the lane. A long queue may wait long, but no request back in
    /// SLOT_WAIT means the ones in the slots hang: then it fails in stead of waiting
    /// for ever without a word in the log.
    async fn slot<'a>(
        &self,
        queue: &'a tokio::sync::Semaphore,
    ) -> Result<tokio::sync::SemaphorePermit<'a>> {
        loop {
            match tokio::time::timeout(SLOT_WAIT, queue.acquire()).await {
                Ok(slot) => return slot.map_err(|_| anyhow!("the session is not running")),
                Err(_) => {
                    let idle = self
                        .last_done
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .elapsed();
                    if idle >= SLOT_WAIT {
                        tracing::warn!(
                            "no request came back in {} s, the session does not answer",
                            idle.as_secs()
                        );
                        bail!("the session does not answer, use Sign in to start it again");
                    }
                }
            }
        }
    }

    /// Wait while the session is paused.
    async fn wait(&self) {
        loop {
            let until = *self.until.lock().unwrap_or_else(|e| e.into_inner());
            match until {
                Some(t) if t > tokio::time::Instant::now() => tokio::time::sleep_until(t).await,
                _ => return,
            }
        }
    }

    /// Pause every request of the session for `wait`, a longer pause already set stays.
    fn pause(&self, wait: Duration) {
        let t = tokio::time::Instant::now() + wait.min(MAX_PAUSE);
        let mut until = self.until.lock().unwrap_or_else(|e| e.into_inner());
        if until.is_none_or(|u| u < t) {
            *until = Some(t);
        }
    }
}

/// "/api/beta/me", the root of every outlook path of the own mailbox
const ME: &str = "/api/beta/me";

/// An address that can stand in a path as it is: letters, digits and . _ % + - , one @.
fn valid_mailbox(address: &str) -> bool {
    let Some((user, domain)) = address.split_once('@') else {
        return false;
    };
    let ok = |s: &str, extra: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    address.len() <= 254 && ok(user, "._%+-") && ok(domain, ".-") && domain.contains('.')
}

/// The path of a shared mailbox: "/api/beta/me/x" becomes "/api/beta/users/<a>/x".
/// Paths that are no outlook path of "me" (graph, other users) stay as they are.
fn mailbox_path(path: &str, mailbox: &str) -> String {
    match path.strip_prefix(ME) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '?']) => {
            format!("/api/beta/users/{mailbox}{rest}")
        }
        _ => path.to_owned(),
    }
}

pub struct CommandReceiver(mpsc::Receiver<Command>);

impl CommandReceiver {
    /// The next request for a session that is no browser (an imap account): the
    /// request and where its answer goes. None when every handle is gone.
    pub async fn next(&mut self) -> Option<(FetchRequest, Responder)> {
        self.0
            .recv()
            .await
            .map(|Command { req, reply, .. }| (req, Responder(reply)))
    }
}

/// Where the answer to one request goes.
pub struct Responder(oneshot::Sender<Result<FetchResponse>>);

impl Responder {
    pub fn send(self, answer: Result<FetchResponse>) {
        // the asker can be gone already, then nobody waits for it
        let _ = self.0.send(answer);
    }
}

pub fn handle() -> (SessionHandle, CommandReceiver) {
    let (tx, rx) = mpsc::channel(COMMAND_QUEUE);
    (
        SessionHandle {
            tx,
            mailbox: None,
            throttle: Throttle::new(),
            lane: Lane::Fast,
            personal: Arc::default(),
        },
        CommandReceiver(rx),
    )
}

impl SessionHandle {
    /// The same session for a shared mailbox (full access needed on the server). None
    /// for an address that is not plainly one.
    pub fn for_mailbox(&self, address: &str) -> Option<SessionHandle> {
        let address = address.trim().to_ascii_lowercase();
        valid_mailbox(&address).then(|| SessionHandle {
            tx: self.tx.clone(),
            mailbox: Some(Arc::from(address.as_str())),
            throttle: self.throttle.clone(),
            lane: self.lane,
            personal: self.personal.clone(),
        })
    }

    /// The same session, its requests in the bulk lane: for work on many mails at once.
    pub fn bulk(&self) -> SessionHandle {
        SessionHandle {
            lane: Lane::Bulk,
            ..self.clone()
        }
    }

    /// The session runs outlook.live.com (a personal microsoft account). Known after
    /// its first request, false before that.
    pub fn is_personal(&self) -> bool {
        self.personal.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The shared mailbox this handle is for, None: the own one.
    pub fn mailbox(&self) -> Option<&str> {
        self.mailbox.as_deref()
    }

    pub async fn fetch(&self, req: FetchRequest) -> Result<FetchResponse> {
        // 429 (too many requests) and 503 (busy): microsoft wants us to wait, so wait
        // and ask again a few times before it counts as a failure
        // in the queue of the session first
        // a pause for 429 holds both lanes: microsoft counts the whole mailbox
        let queue = match self.lane {
            Lane::Fast => &self.throttle.fast,
            Lane::Bulk => &self.throttle.bulk,
        };
        // never wait for ever: a session that stopped taking requests hung the sync of
        // its account without one line in the log (gateway account, 0.3.227)
        let _slot = self.throttle.slot(queue).await?;
        let mut wait = Duration::from_secs(2);
        for attempt in 0..=THROTTLE_RETRIES {
            self.throttle.wait().await;
            let resp = self.fetch_once(req.clone()).await?;
            if !matches!(resp.status, 429 | 503) || attempt == THROTTLE_RETRIES {
                return Ok(resp);
            }
            tracing::info!(
                "http {} (throttled), the session waits {} s",
                resp.status,
                wait.as_secs()
            );
            self.throttle.pause(wait);
            wait *= 2;
        }
        // the loop returns on its last attempt, this is only for when that changes
        anyhow::bail!("throttled, no answer after {} tries", THROTTLE_RETRIES + 1)
    }

    async fn fetch_once(&self, mut req: FetchRequest) -> Result<FetchResponse> {
        if let Some(mb) = &self.mailbox {
            req.path = mailbox_path(&req.path, mb);
        }
        let (reply, rx) = oneshot::channel();
        let cmd = Command {
            req,
            reply,
            personal: self.personal.clone(),
        };
        // the hand over counts in the same time: a full queue waited here for ever
        let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
        match tokio::time::timeout_at(deadline, self.tx.send(cmd)).await {
            Ok(sent) => sent.map_err(|_| anyhow!("the session is not running"))?,
            Err(_) => {
                tracing::warn!(
                    "the session took no request in {} s",
                    REQUEST_TIMEOUT.as_secs()
                );
                bail!("the session does not answer, use Sign in to start it again");
            }
        }
        match tokio::time::timeout_at(deadline, rx).await {
            Ok(answer) => {
                // also an error answer: the session is alive and takes requests
                self.throttle.done();
                answer.map_err(|_| anyhow!("the session stopped before it answered"))?
            }
            Err(_) => bail!(
                "no answer within {} seconds, the account may need a sign-in",
                REQUEST_TIMEOUT.as_secs()
            ),
        }
    }

    /// GET that must answer 2xx with json.
    pub async fn get_json(&self, path: &str) -> Result<Value> {
        self.request(FetchRequest::get(path))
            .await?
            .context("empty answer where json was expected")
    }

    /// Any request that must answer 2xx. None for an empty body (204 on patch, send, delete).
    pub async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        let path = req.path.clone();
        let method = req.method;
        let resp = self.fetch(req).await?;
        if !resp.is_success() {
            // no query and redacted ids in the message, the body is an error object
            let shown = redact_path(path.split('?').next().unwrap_or(&path));
            let snippet: String = resp.body.chars().take(ERROR_SNIPPET).collect();
            bail!("{shown} gave http {}: {snippet}", resp.status);
        }
        if resp.body.trim().is_empty() {
            return Ok(None);
        }
        match resp.json() {
            Ok(v) => Ok(Some(v)),
            // a change that worked but answered with something we can not read (cut at
            // the size limit, a whole mail after a patch) still worked
            Err(_) if method != crate::page::Method::Get => {
                tracing::debug!(
                    "{} answered with no usable json",
                    redact_path(path.split('?').next().unwrap_or(&path))
                );
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

/// Runs until the events receiver is dropped or the browser dies.
pub async fn run(
    cfg: SessionConfig,
    tokens: TokenCache,
    events: UnboundedSender<SessionEvent>,
    commands: CommandReceiver,
) -> Result<()> {
    let _ = events.send(SessionEvent::State(SessionState::Starting));
    let mut commands = commands.0;
    // every line of this session says which account it is, the tasks it starts too
    let span = tracing::info_span!("session", acct = %cfg.label);
    let result = run_inner(&cfg, &tokens, &events, &mut commands)
        .instrument(span)
        .await;
    if let Err(e) = &result {
        let _ = events.send(SessionEvent::State(SessionState::Failed(format!("{e:#}"))));
    }
    result
}

enum Watch {
    /// hidden, but microsoft wants a sign-in: a window is needed
    NeedsWindow,
    /// the sign-in in the window is done, outlook is open
    SignedIn,
    /// the app stopped the session
    Closed,
    /// the browser went away by itself
    Died,
}

/// a browser that dies this often in a row is not restarted again
const MAX_RESTARTS: u32 = 3;
/// a hidden restart that needs a sign-in again this soon after one means the cookies
/// did not stay (no "stay signed in"): then the window stays, minimized
const RESIGN_WINDOW: Duration = Duration::from_secs(180);

async fn run_inner(
    cfg: &SessionConfig,
    tokens: &TokenCache,
    events: &UnboundedSender<SessionEvent>,
    commands: &mut mpsc::Receiver<Command>,
) -> Result<()> {
    // with a gateway the browser and its profile are on that machine
    let exe = if cfg.gateway.is_some() {
        tracing::info!("session browser runs on the gateway");
        None
    } else {
        let exe = find_browser(cfg.browser.as_deref())
            .context("no Edge, Chrome, Chromium or Brave found, set one in settings.json")?;
        std::fs::create_dir_all(&cfg.profile_dir).context("cannot create browser profile dir")?;
        Some(exe)
    };

    let mut headless = cfg.headless;
    // the window only came for a sign-in, after it the browser goes hidden again
    let mut window_for_sign_in = !cfg.headless && cfg.sign_in_window;
    let mut signed_in_at: Option<Instant> = None;
    let mut keep_window = false;
    let mut restarts = 0u32;
    // the user closed the sign-in window once already
    let mut window_closed = false;
    loop {
        let start_url = cfg.start_url.as_deref().unwrap_or(crate::START_URL);
        // dropping `launched` kills the browser. A visible one opens the start page as
        // a app window itself, the navigate below loads it again with devtools on
        let (launched, cdp, cdp_events, session, main_target) =
            start_attached(cfg, exe.as_deref(), headless, start_url).await?;
        let (url_tx, mut url_rx) = watch::channel(String::new());
        let loki = LokiHost::default();
        let pump = spawn_here(pump_events(
            cdp.clone(),
            cdp_events,
            main_target,
            tokens.clone(),
            events.clone(),
            url_tx,
            loki.clone(),
        ));
        // before the first page load, else the first requests still say headless
        if headless {
            plain_user_agent(&cdp, &session).await;
        }
        cdp.call("Page.navigate", json!({ "url": start_url }), Some(&session))
            .await
            .context("cannot open outlook")?;
        // a window is only there for a sign-in: say for which account
        if !headless
            && let Some(text) = crate::sign_in_mark::bar_text(
                cfg.account_name.as_deref(),
                cfg.account_hint.as_deref(),
            )
        {
            crate::sign_in_mark::mark_window(&cdp, &session, &text).await;
        }

        let page = PageCtx {
            cdp: cdp.clone(),
            session: session.clone(),
            account_hint: cfg.account_hint.clone(),
            // a new browser starts awake, its quiet time counts from here
            parker: Parker::new(start_url),
            loki,
        };
        let watch_sign_in = window_for_sign_in && !keep_window;
        let outcome = watch_page(
            &mut url_rx,
            headless,
            watch_sign_in,
            tokens,
            events,
            commands,
            &page,
        )
        .await;
        match outcome? {
            Watch::NeedsWindow => {
                // the user closed the window before, no new one pops up by itself
                if window_closed {
                    pump.abort();
                    bail!("Microsoft wants a sign-in, use Sign in when you are ready");
                }
                // a fresh sign-in did not survive the hidden restart: keep the window
                // this time, minimized, instead of asking again and again
                keep_window = signed_in_at.is_some_and(|t| t.elapsed() < RESIGN_WINDOW);
                headless = false;
                window_for_sign_in = cfg.headless;
            }
            Watch::SignedIn => {
                tracing::info!("signed in, going on without a window");
                window_closed = false;
                signed_in_at = Some(Instant::now());
                headless = true;
                window_for_sign_in = false;
                restarts = 0;
            }
            Watch::Closed => {
                pump.abort();
                keep_msal_cache_key(&cdp, &session).await;
                let _ = cdp.call("Browser.close", json!({}), None).await;
                // let it quit by itself, a kill leaves a crashed profile behind
                launched.wait_exit(Duration::from_secs(3)).await;
                return Ok(());
            }
            Watch::Died => {
                // the user closed the sign-in window: go on hidden.
                // The sign-in may be there already (the cache key was kept), only when
                // microsoft asks again it stops instead of popping up a second time.
                if !headless && window_for_sign_in {
                    if window_closed {
                        pump.abort();
                        bail!("Microsoft wants a sign-in, use Sign in when you are ready");
                    }
                    window_closed = true;
                    tracing::info!("sign-in window closed, trying on without a window");
                    headless = true;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    pump.abort();
                    drop(launched);
                    continue;
                }
                restarts += 1;
                if restarts > MAX_RESTARTS {
                    pump.abort();
                    bail!("the browser stopped {MAX_RESTARTS} times, use Sign in to start again");
                }
                tracing::warn!("session browser stopped, starting it again");
                headless = cfg.headless || window_for_sign_in || headless;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
        if keep_window && !headless {
            tracing::info!("keeping the sign-in window, it is minimized after the sign-in");
        }
        pump.abort();
        keep_msal_cache_key(&cdp, &session).await;
        let _ = cdp.call("Browser.close", json!({}), None).await;
        // wait till it is really gone: a new one on the same profile while the old one
        // still runs hands over to it and quits, that looked like a closed window
        let killed = launched.wait_exit(Duration::from_secs(8)).await;
        // a killed edge leaves its helpers on the profile for a while, the next start
        // (the sign-in window) then went away twice before one held. Only after a kill:
        // a browser that quit by itself is gone, and the tui may use the same profile
        if killed && exe.is_some() && !crate::launch::yields_profiles() {
            end_leftovers(&cfg.profile_dir).await;
        }
    }
}

/// End what is still running on our profile after our browser quit.
async fn end_leftovers(profile: &std::path::Path) {
    match crate::stale::end_browsers_on(profile).await {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!("ended {n} browser helper(s) left on the profile");
            // the os needs a moment to let go of the profile lock
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(e) => tracing::warn!("could not end the browser helpers on the profile: {e:#}"),
    }
}

/// The browser never saves a file: the app gets attachments itself over fetch. A
/// company proxy (defender for cloud apps) blocked a robots.txt every 15 s and the
/// browser put each "Blocked_....txt" notice in Downloads, over a thousand a day.
/// A android WebView (kopermail-gateway on a phone) has no browser contexts, there the
/// page itself gets it.
pub(crate) async fn deny_downloads(cdp: &Cdp, session: &str) {
    let deny = json!({ "behavior": "deny" });
    if cdp
        .call("Browser.setDownloadBehavior", deny.clone(), None)
        .await
        .is_ok()
    {
        return;
    }
    if let Err(e) = cdp
        .call("Page.setDownloadBehavior", deny, Some(session))
        .await
    {
        tracing::warn!("downloads of the browser not turned off: {e:#}");
    }
}

/// Headless edge says "HeadlessEdg" in its user agent. Sign-in policies can treat that
/// as an unknown browser, so the hidden one uses the user agent of the same edge
/// with a window.
async fn plain_user_agent(cdp: &Cdp, session: &str) {
    let ua = match cdp.call("Browser.getVersion", json!({}), None).await {
        Ok(v) => v["userAgent"].as_str().unwrap_or_default().to_owned(),
        Err(e) => {
            tracing::debug!("no browser version: {e:#}");
            return;
        }
    };
    if !ua.contains("Headless") {
        return;
    }
    let plain = ua
        .replace("HeadlessChrome", "Chrome")
        .replace("Headless", "");
    if let Err(e) = cdp
        .call(
            "Network.setUserAgentOverride",
            json!({ "userAgent": plain }),
            Some(session),
        )
        .await
    {
        tracing::debug!("user agent not set: {e:#}");
    }
}

/// how often a browser that went away before its first page is started again
const START_RETRIES: u32 = 2;

/// A browser whose devtools pipe closed before the first answer. On a slow windows
/// edge hands over to a old edge on the profile later as launch looks (300ms), then
/// the first call finds the pipe closed: "connection closed during Target.getTargets"
fn closed_at_start(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("browser connection closed")
}

type Started = (Browser, Cdp, UnboundedReceiver<CdpEvent>, String, String);

/// Start the browser and attach to its page. When the browser is gone at once, the
/// old browsers on our profile are ended and it starts again, a few times.
async fn start_attached(
    cfg: &SessionConfig,
    exe: Option<&std::path::Path>,
    headless: bool,
    start_url: &str,
) -> Result<Started> {
    let mut tries = 0u32;
    loop {
        let (launched, cdp, cdp_events) = Browser::start(cfg, exe, headless, start_url).await?;
        let e = match attach_page(&cdp).await {
            Ok((session, target)) => return Ok((launched, cdp, cdp_events, session, target)),
            Err(e) => e,
        };
        let local = cfg.gateway.is_none();
        if !local || tries >= START_RETRIES || !closed_at_start(&e) || crate::launch::yields_profiles() {
            return Err(e);
        }
        tries += 1;
        // ours is gone anyway, drop it before the old ones are ended
        drop(cdp);
        drop(launched);
        let n = crate::stale::end_browsers_on(&cfg.profile_dir)
            .await
            .unwrap_or_else(|err| {
                tracing::warn!("could not end the old browser on the profile: {err:#}");
                0
            });
        tracing::warn!("browser went away at the start ({e:#}), ended {n} old one(s), try {tries}");
        tokio::time::sleep(Duration::from_secs(2 * u64::from(tries))).await;
    }
}

/// The first answer of a fresh browser can take long: on a managed windows pc the
/// security scan held edge 15-30 s before it even started (the normal 30 s ran out)
const FIRST_ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

async fn attach_page(cdp: &Cdp) -> Result<(String, String)> {
    let targets = cdp
        .call_with_timeout("Target.getTargets", json!({}), None, FIRST_ANSWER_TIMEOUT)
        .await?;
    let target_id = targets["targetInfos"]
        .as_array()
        // "app" too: the sign-in window is started as an app window
        .and_then(|all| {
            all.iter()
                .find(|t| t["type"] == "page" || t["type"] == "app")
        })
        .and_then(|t| t["targetId"].as_str())
        .context("the browser has no page")?
        .to_owned();
    let attached = cdp
        .call(
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
            None,
        )
        .await?;
    let session = attached["sessionId"]
        .as_str()
        .context("attach gave no session")?
        .to_owned();
    cdp.call("Page.enable", json!({}), Some(&session)).await?;
    deny_downloads(cdp, &session).await;
    enable_network(cdp, &session).await?;
    // popups and new tabs are their own targets, discovery tells us about them
    cdp.call(
        "Target.setDiscoverTargets",
        json!({ "discover": true }),
        None,
    )
    .await?;
    Ok((session, target_id))
}

/// Popup or new tab: attach and listen there too.
async fn attach_extra(cdp: &Cdp, target_id: &str) -> Result<()> {
    let attached = cdp
        .call(
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
            None,
        )
        .await?;
    let session = attached["sessionId"]
        .as_str()
        .context("attach gave no session")?;
    enable_network(cdp, session).await
}

fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "-".into())
}

/// Also auto attach to workers and frames, mail api calls can come from a worker.
async fn enable_network(cdp: &Cdp, session: &str) -> Result<()> {
    cdp.call("Network.enable", json!({}), Some(session)).await?;
    cdp.call(
        "Target.setAutoAttach",
        json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true }),
        Some(session),
    )
    .await?;
    Ok(())
}

/// How often the counted other requests are written to the log.
const OTHERS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// more hosts than this in one period is not useful to list
const OTHERS_MAX_HOSTS: usize = 50;

#[derive(Default)]
struct OtherRequests {
    hosts: std::collections::BTreeMap<String, u32>,
    since: Option<std::time::Instant>,
}

impl OtherRequests {
    fn count(&mut self, host: impl Into<String>) {
        let since = *self.since.get_or_insert_with(std::time::Instant::now);
        if self.hosts.len() < OTHERS_MAX_HOSTS {
            *self.hosts.entry(host.into()).or_insert(0) += 1;
        }
        if since.elapsed() >= OTHERS_EVERY {
            self.flush();
        }
    }

    /// One line: "host x12, other x3", then start counting again.
    fn flush(&mut self) {
        if self.hosts.is_empty() {
            return;
        }
        let list: Vec<String> = self
            .hosts
            .iter()
            .map(|(h, n)| format!("{h} x{n}"))
            .collect();
        tracing::debug!(
            "other requests in the last {} s: {}",
            OTHERS_EVERY.as_secs(),
            list.join(", ")
        );
        self.hosts.clear();
        self.since = None;
    }
}

async fn pump_events(
    cdp: Cdp,
    mut rx: UnboundedReceiver<CdpEvent>,
    main_target: String,
    tokens: TokenCache,
    events: UnboundedSender<SessionEvent>,
    url_tx: watch::Sender<String>,
    loki: LokiHost,
) {
    // the page loads its scripts and styles in bursts: counted per host and logged as
    // one line every few seconds, not a line per request
    let mut others = OtherRequests::default();
    // hosts that got a bearer token we do not use, logged once each
    let mut token_hosts: std::collections::HashSet<String> = std::collections::HashSet::new();
    // per outlook host the kind of Authorization it gets, logged once each
    let mut schemes: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Ready was sent in this session already
    let mut announced = false;
    while let Some(ev) = rx.recv().await {
        tracing::trace!(session = ?ev.session_id, "cdp event {}", ev.method);
        match ev.method.as_str() {
            "Network.requestWillBeSent" => {
                note_unused_token_host(&ev.params["request"], &mut token_hosts);
                note_auth_scheme(&ev.params["request"], &mut schemes);
                note_loki_host(&ev.params["request"], &loki);
                if let Some((ep, scope, token)) = observe_request(&ev.params["request"]) {
                    // put is only true for a host the cache did not know. The cache lives
                    // longer than this session (a restart of the account keeps it), so
                    // the first token of this session counts too, else it stayed on
                    // Starting for ever
                    if let Some(token) = token
                        && (tokens.put(&ep.host, &scope, Secret::new(token)) || !announced)
                    {
                        announced = true;
                        tracing::info!("token captured for {}", ep.host);
                        let hosts = tokens.hosts();
                        let _ = events.send(SessionEvent::State(SessionState::Ready { hosts }));
                    }
                    if events.send(SessionEvent::Endpoint(ep)).is_err() {
                        break;
                    }
                } else if let Some(url) = ev.params["request"]["url"].as_str() {
                    // host only, a path can hold mail data
                    others.count(host_of(url));
                }
            }
            "Page.frameNavigated" => {
                let frame = &ev.params["frame"];
                // top frame only, iframes have a parentId
                if frame.get("parentId").is_none()
                    && let Some(url) = frame["url"].as_str()
                {
                    tracing::info!("page is on {}", host_of(url));
                    url_tx.send_replace(url.to_owned());
                }
            }
            "Target.targetCreated" => {
                let info = &ev.params["targetInfo"];
                let kind = info["type"].as_str().unwrap_or("?");
                tracing::debug!("new {kind} target");
                // shared and service workers are no children of the page: its auto attach
                // never reaches them, and outlook can do its mail calls from one
                if matches!(kind, "page" | "shared_worker" | "service_worker")
                    && let Some(id) = info["targetId"].as_str()
                    && id != main_target
                {
                    let (cdp, id) = (cdp.clone(), id.to_owned());
                    spawn_here(async move {
                        if let Err(e) = attach_extra(&cdp, &id).await {
                            tracing::debug!("extra page: {e:#}");
                        }
                    });
                }
            }
            "Target.attachedToTarget" => {
                let kind = ev.params["targetInfo"]["type"].as_str().unwrap_or("?");
                tracing::debug!("attached to {kind} target");
                if let Some(session) = ev.params["sessionId"].as_str() {
                    let (cdp, session) = (cdp.clone(), session.to_owned());
                    spawn_here(async move {
                        // some targets have no network domain, that is fine
                        if let Err(e) = enable_network(&cdp, &session).await {
                            tracing::debug!("child target: {e:#}");
                        }
                    });
                }
            }
            _ => {}
        }
    }
}

/// Which kind of Authorization an outlook host gets (Bearer, MSAuth1.0 or none), once
/// per host and kind: says why a session gets no token. Never the token itself.
fn note_auth_scheme(req: &Value, seen: &mut std::collections::HashSet<String>) {
    const MAX_NOTED: usize = 40;
    let Some(host) = req["url"]
        .as_str()
        .and_then(|u| Url::parse(u).ok())
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    else {
        return;
    };
    if !is_outlook_host(&host) || seen.len() >= MAX_NOTED {
        return;
    }
    let scheme = crate::filter::auth_scheme(&req["headers"]).unwrap_or_else(|| "none".into());
    if seen.insert(format!("{host} {scheme}")) {
        tracing::info!("outlook request to {host}: authorization {scheme}");
    }
}

/// A request with a bearer token to a host we do not take tokens from: the host goes to
/// the log once (never the token), so a mail api that moved shows up there.
fn note_unused_token_host(req: &Value, seen: &mut std::collections::HashSet<String>) {
    const MAX_NOTED: usize = 40;
    let Some(url) = req["url"].as_str().and_then(|u| Url::parse(u).ok()) else {
        return;
    };
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return;
    };
    if is_outlook_host(&host) || seen.len() >= MAX_NOTED || seen.contains(&host) {
        return;
    }
    if bearer_from_headers(&req["headers"]).is_some() {
        tracing::info!("bearer token seen for {host}, not one we use");
        seen.insert(host);
    }
}

/// The regional loki host the page asks presence at, kept for our own presence
/// requests. Only a host that passes the strict check is kept, the host is logged.
fn note_loki_host(req: &Value, loki: &LokiHost) {
    let Some(url) = req["url"].as_str().and_then(|u| Url::parse(u).ok()) else {
        return;
    };
    if url.scheme() != "https" {
        return;
    }
    if let Some(host) = url.host_str().map(str::to_ascii_lowercase)
        && loki.learn(&host)
    {
        tracing::info!("loki host for presence: {host}");
    }
}

/// Endpoint without secrets, its api scope, plus the bearer token when the request carries one.
fn observe_request(req: &Value) -> Option<(ObservedEndpoint, String, Option<String>)> {
    let url = Url::parse(req["url"].as_str()?).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if url.scheme() != "https" || !is_outlook_host(&host) {
        return None;
    }
    let token = bearer_from_headers(&req["headers"]);
    let method = req["method"].as_str().unwrap_or("GET").to_owned();
    let scope = scope_of(url.path());
    let path = redact_path(url.path());
    Some((ObservedEndpoint { method, host, path }, scope, token))
}

fn on_login_page(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(is_login_host))
        .unwrap_or(false)
}

struct PageCtx {
    cdp: Cdp,
    session: String,
    account_hint: Option<String>,
    /// parks the hidden tab when quiet, wakes it for requests
    parker: Parker,
    /// the regional loki host the page used, for presence
    loki: LokiHost,
}

async fn watch_page(
    url_rx: &mut watch::Receiver<String>,
    headless: bool,
    // the window is only there for a sign-in: report when it is done
    sign_in_window: bool,
    tokens: &TokenCache,
    events: &UnboundedSender<SessionEvent>,
    commands: &mut mpsc::Receiver<Command>,
    page: &PageCtx,
) -> Result<Watch> {
    let mut login_since: Option<Instant> = None;
    let mut hidden_login_since: Option<Instant> = None;
    // outlook is open but gives no token (a page of microsoft that is no sign-in page:
    // a question, an error): after a while that needs a window too
    let mut outlook_quiet_since: Option<Instant> = None;
    let mut outlook_ever_token = false;
    let mut last_step = "";
    // the cache key cookie gets its expiry once per browser, as soon as outlook works
    let mut key_kept = false;
    let mut key_tries = 0u32;
    let mut ready_polls = 0u32;
    let mut commands_open = true;
    // the address went on the sign-in page once, never again (the user may change it)
    let mut hinted = false;
    let beat = Beat::new();
    let _dog = beat.watch();
    loop {
        beat.tick();
        tokio::select! {
            changed = url_rx.changed() => {
                // the pump ended, so the browser is gone
                if changed.is_err() {
                    return Ok(if events.is_closed() { Watch::Closed } else { Watch::Died });
                }
            }
            cmd = commands.recv(), if commands_open => match cmd {
                Some(cmd) => spawn_fetch(page, tokens.clone(), url_rx.clone(), cmd),
                None => commands_open = false,
            },
            _ = tokio::time::sleep(POLL) => {}
        }
        if events.is_closed() {
            return Ok(Watch::Closed);
        }
        let on_login = on_login_page(&url_rx.borrow_and_update());
        // the cache key cookie comes only once outlook itself loaded (outlook.com: after
        // the side services had tokens already), so ask again until it is really there.
        // Hidden too, else an account that never had a window keeps losing its sign-in
        if !on_login && !key_kept && key_tries < KEY_TRIES && outlook_has_token(tokens) {
            key_tries += 1;
            key_kept = keep_msal_cache_key(&page.cdp, &page.session).await;
        }
        if headless {
            if !on_login {
                hidden_login_since = None;
                outlook_ever_token |= outlook_has_token(tokens);
                // also on other pages: a signed out outlook.com goes to the start page
                // of www.microsoft.com, no login page and no outlook, and before this
                // the account stayed on "Starting" for ever
                if outlook_ever_token {
                    outlook_quiet_since = None;
                    maybe_park(page, url_rx, outlook_has_token(tokens));
                    continue;
                }
                let quiet = *outlook_quiet_since.get_or_insert_with(Instant::now);
                if quiet.elapsed() > OUTLOOK_QUIET_GRACE {
                    tracing::info!(
                        "no outlook token in {} s (page on {}), a window is needed",
                        OUTLOOK_QUIET_GRACE.as_secs(),
                        host_of(&url_rx.borrow())
                    );
                    return Ok(Watch::NeedsWindow);
                }
                continue;
            }
            let since = *hidden_login_since.get_or_insert_with(Instant::now);
            // the pages that only want a click for the account that is signed in already
            let step = login_step(page, page.account_hint.as_deref()).await;
            if step != last_step {
                tracing::info!("hidden browser on the sign-in page: {step}");
                last_step = step;
            }
            if since.elapsed() > HIDDEN_LOGIN_GRACE {
                tracing::info!("hidden sign-in did not finish ({step}), a window is needed");
                return Ok(Watch::NeedsWindow);
            }
            continue;
        }
        if !on_login {
            // the window is only for a sign-in: as soon as outlook works in it (a few
            // polls in a row) it goes hidden again. Also when
            // microsoft signed in by itself and no login page was seen in the window.
            // a token of outlook itself, not of a side service (loki.delve came first
            // and the window went away before outlook.live.com had its token)
            let outlook_ready = outlook_has_token(tokens);
            if sign_in_window && outlook_ready {
                ready_polls += 1;
                if ready_polls >= READY_POLLS {
                    return Ok(Watch::SignedIn);
                }
                continue;
            }
            ready_polls = 0;
            // back on outlook after a sign-in, and outlook got its tokens
            if login_since.is_some() && !tokens.hosts().is_empty() {
                // the window stays: get it out of the way
                minimize(page).await;
            }
            login_since = None;
            continue;
        }
        if !hinted {
            hinted = true;
            let url = url_rx.borrow().clone();
            if let Some(to) =
                crate::sign_in_mark::with_login_hint(&url, page.account_hint.as_deref())
            {
                tracing::info!("sign-in page gets the known address as hint");
                let _ = page
                    .cdp
                    .call("Page.navigate", json!({ "url": to }), Some(&page.session))
                    .await;
            }
        }
        let since = *login_since.get_or_insert_with(|| {
            tokens.clear();
            let _ = events.send(SessionEvent::State(SessionState::NeedsSignIn));
            Instant::now()
        });
        if since.elapsed() > SIGN_IN_TIMEOUT {
            bail!(
                "sign-in not finished within {} minutes",
                SIGN_IN_TIMEOUT.as_secs() / 60
            );
        }
    }
}

/// Outlook keeps the key of its token cache in a session cookie, that one dies with
/// the browser and then the next start has to sign in again. Before the browser stops
/// (and once outlook is ready) the cookie gets an expiry, so it stays in the profile next
/// to the cache it opens. Best effort, a failure only costs one more sign-in.
/// A token of outlook itself, not of a side service like loki.delve.
fn outlook_has_token(tokens: &TokenCache) -> bool {
    tokens
        .hosts()
        .iter()
        .any(|h| h.starts_with("outlook.") && is_outlook_host(h))
}

/// True when a key cookie was found and got its expiry.
async fn keep_msal_cache_key(cdp: &Cdp, session: &str) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let outcome = async {
        // a android WebView has no Storage cookies (no browser contexts), its page
        // has the same cookie jar over Network
        let (cookies, webview) = match cdp.call("Storage.getCookies", json!({}), None).await {
            Ok(c) => (c, false),
            Err(_) => (
                cdp.call("Network.getAllCookies", json!({}), Some(session))
                    .await?,
                true,
            ),
        };
        let Some(params) = crate::msal_key::persisted_key_cookies(&cookies, now) else {
            return anyhow::Ok(false);
        };
        if webview {
            cdp.call("Network.setCookies", params, Some(session))
                .await?;
        } else {
            cdp.call("Storage.setCookies", params, None).await?;
        }
        anyhow::Ok(true)
    }
    .await;
    match outcome {
        Ok(true) => {
            tracing::info!("outlook cache key kept for the next start");
            true
        }
        Ok(false) => false,
        Err(e) => {
            tracing::warn!("outlook cache key not kept: {e:#}");
            false
        }
    }
}

/// What the microsoft sign-in page wants, and the click for the two pages that need no
/// input: "Stay signed in?" gets Yes, "Pick an account" gets the one account that is
/// signed in already. Nothing is ever typed. The selectors are the ones of the
/// login.microsoftonline.com pages, when microsoft changes them this only says
/// "unknown" and the window comes like before.
const LOGIN_STEP_JS: &str = r#"((hint) => {
  const q = (s) => document.querySelector(s);
  if (q('input[type=password]')) return 'password';
  if (q('input[name=otc]') || q('#idTxtBx_SAOTCC_OTC')) return 'code';
  if (q('#idDiv_SAOTCAS_Title') || q('#idRichContext_DisplaySign')) return 'approve in app';
  if (q('#KmsiCheckboxField') && q('#idSIButton9')) { q('#idSIButton9').click(); return 'stay signed in (yes clicked)'; }
  const tiles = [...document.querySelectorAll('#tilesHolder [data-test-id]')]
    .filter(t => (t.getAttribute('data-test-id') || '').includes('@'));
  const mine = hint ? tiles.filter(t => (t.getAttribute('data-test-id') || '').toLowerCase() === hint) : [];
  if (mine.length === 1) { mine[0].click(); return 'pick an account (clicked)'; }
  if (tiles.length === 1) { tiles[0].click(); return 'pick an account (clicked)'; }
  if (tiles.length > 1) return 'pick an account (more than one)';
  if (q('input[type=email]')) return 'user name';
  return 'unknown';
})"#;

async fn login_step(page: &PageCtx, hint: Option<&str>) -> &'static str {
    // the hint goes in as a json literal, it can not break out of the script
    let hint = json!(hint.map(str::to_ascii_lowercase)).to_string();
    let expression = format!("{LOGIN_STEP_JS}({hint})");
    let out = page
        .cdp
        .call(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
            Some(&page.session),
        )
        .await;
    let text = out
        .ok()
        .and_then(|v| v["result"]["value"].as_str().map(str::to_owned))
        .unwrap_or_default();
    // only fixed words leave the page, nothing it wrote itself
    match text.as_str() {
        "password" => "password",
        "code" => "code",
        "approve in app" => "approve in app",
        "stay signed in (yes clicked)" => "stay signed in (yes clicked)",
        "pick an account (clicked)" => "pick an account (clicked)",
        "pick an account (more than one)" => "pick an account (more than one)",
        "user name" => "user name",
        _ => "unknown",
    }
}

/// Minimize the browser window, used when it has to stay for the session.
async fn minimize(page: &PageCtx) {
    let window = page
        .cdp
        .call("Browser.getWindowForTarget", json!({}), Some(&page.session))
        .await;
    if let Ok(w) = window
        && let Some(id) = w["windowId"].as_i64()
    {
        let _ = page
            .cdp
            .call(
                "Browser.setWindowBounds",
                json!({ "windowId": id, "bounds": { "windowState": "minimized" } }),
                None,
            )
            .await;
    }
}

/// the page watch went this long without a round: it hangs, the log says so once
const WATCH_STALL: Duration = Duration::from_secs(60);

/// When the page watch last went round. It also takes the requests and parks the
/// tab, so when it hangs the account gets no mail and the browser stays big.
struct Beat {
    born: Instant,
    secs: Arc<std::sync::atomic::AtomicU64>,
}

impl Beat {
    fn new() -> Self {
        Self {
            born: Instant::now(),
            secs: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    fn tick(&self) {
        let now = self.born.elapsed().as_secs();
        self.secs.store(now, std::sync::atomic::Ordering::Relaxed);
    }

    /// A task that looks at the beat, stopped when the guard drops.
    fn watch(&self) -> AbortOnDrop {
        let (born, secs) = (self.born, self.secs.clone());
        AbortOnDrop(spawn_here(async move {
            let mut told = false;
            loop {
                tokio::time::sleep(WATCH_STALL / 2).await;
                let last = secs.load(std::sync::atomic::Ordering::Relaxed);
                let quiet = born.elapsed().as_secs().saturating_sub(last);
                if quiet < WATCH_STALL.as_secs() {
                    told = false;
                } else if !told {
                    told = true;
                    tracing::warn!("the session watch hangs, no round in {quiet} s");
                }
            }
        }))
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Park the hidden tab when it was quiet long enough, on its own task so the watch
/// goes on. Only the app page itself, signed in with a token of outlook.
fn maybe_park(page: &PageCtx, url_rx: &watch::Receiver<String>, signed_in: bool) {
    let kind = page_kind(&url_rx.borrow());
    // a tab that never parks held 550 MB on the gateway without a word in the log
    page.parker.tell_if_stuck(kind, signed_in);
    if kind != crate::park::PageKind::App {
        return;
    }
    let (cdp, session, parker, url_rx) = (
        page.cdp.clone(),
        page.session.clone(),
        page.parker.clone(),
        url_rx.clone(),
    );
    spawn_here(async move {
        parker.maybe_park(&cdp, &session, &url_rx, signed_in).await;
    });
}

/// Each request runs on its own task, a slow one does not hold up the session.
/// A request that comes while the session is still starting waits this long for outlook
/// to be open and to have the token it needs.
const READY_WAIT: Duration = Duration::from_secs(90);
/// a graph request waits this long for a graph token of the page, then fails
const GRAPH_WAIT: Duration = Duration::from_secs(10);
/// outlook asks graph only while it loads, behind the defender proxy ~25 s after the
/// load (seen in the log). So the wait goes on till this long after the last load
const GRAPH_AFTER_LOAD: Duration = Duration::from_secs(45);
/// not more loads of outlook just for a graph token than this: it can stay away
const GRAPH_RENEW_EVERY: Duration = Duration::from_secs(600);

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Load the web app again: it renews its tokens (silently, with its refresh token) and
/// they are caught like always. When that sign-in is over too (sign-in frequency of the
/// tenant), the page goes to the login and the sign-in watch takes over.
/// At most once in a while: many requests fail together after the token ends.
async fn renew_tokens(cdp: &Cdp, session: &str, parker: &Parker, url_rx: &watch::Receiver<String>) {
    // a parked tab gets its new tokens from the wake, it loads outlook anyway
    if parker.ensure_awake(cdp, session, url_rx).await {
        return;
    }
    if !parker.renew_due(RENEW_EVERY) {
        return;
    }
    tracing::info!("tokens are over: outlook in the session loads again for new ones");
    if let Err(e) = cdp.call("Page.reload", json!({}), Some(session)).await {
        tracing::warn!("reload for new tokens failed: {e:#}");
    }
}

/// not more reloads than this for new tokens
const RENEW_EVERY: Duration = Duration::from_secs(90);

/// The page did not answer at all: even its own abort in the fetch did not come.
/// Only the devtools timeout of Runtime.evaluate, not a server text with "timed out".
fn is_hang(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|c| c.to_string() == "Runtime.evaluate timed out")
}

fn spawn_fetch(page: &PageCtx, tokens: TokenCache, url_rx: watch::Receiver<String>, cmd: Command) {
    let (cdp, session, parker) = (page.cdp.clone(), page.session.clone(), page.parker.clone());
    let loki_host = page.loki.clone();
    spawn_here(async move {
        // the tab may not navigate while this runs. With a fresh token of the cache
        // it goes in the parked tab too, only without one outlook must wake (below)
        let _light = parker.hold_light();
        let mut woke: Option<crate::park::Hold> = None;
        let result = async {
            // a piece of an upload goes to a whole url and without the token: any
            // api token of the page is fine to pass the wait below
            // the owa routes of outlook.live.com take the same ticket as its api
            let scope = if cmd.req.chunk.is_some() || crate::page::owa_action(&cmd.req.path).is_some() {
                "api".to_owned()
            } else {
                scope_of(&cmd.req.path)
            };
            let page_host = || {
                Url::parse(&url_rx.borrow())
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                    .filter(|h| is_outlook_host(h))
            };
            let graph = crate::page::graph_path(&cmd.req.path).is_some();
            // a broken presence query still only gets a loki token, fetch_in_page refuses it
            let loki = cmd.req.path.starts_with(crate::page::LOKI);
            let ready = || {
                let host = page_host()?;
                // graph: a token of the graph host, the request goes from the page there.
                // loki the same: only a token harvested from a loki host, never another
                let (bearer, loki_target) = if graph {
                    (tokens.get_any_fresh(&crate::page::graph_host(&host), unix_now())?, None)
                } else if loki {
                    let target = loki_host.for_page(&host)?;
                    let bearer = crate::page::loki_token_hosts(&target)
                        .iter()
                        .find_map(|h| tokens.get_any_fresh(h, unix_now()))?;
                    (bearer, Some(target))
                } else {
                    (tokens.get_fresh(&host, &scope, unix_now())?, None)
                };
                Some((host, bearer, loki_target))
            };
            // a 401: the token is over. Once more with a new one, the page gets it
            for attempt in 0..2 {
                // no fresh token, or it was refused (401): the outlook app must run for
                // a new one. That keeps it awake for the quiet period after
                // Behind the defender proxy the parked page (olkerror.html) can not
                // fetch: every request there hung till Runtime.evaluate timed out, and
                // drafts, archive and people search all failed. There it wakes always
                // the same when a request in this parked tab hung before (a gateway browser)
                let parked_behind_proxy = || {
                    page_kind(&url_rx.borrow()) == crate::park::PageKind::Parked
                        && (parker.parked_fetch_broken()
                            || page_host().is_some_and(|h| behind_cloud_app_proxy(&h).is_some()))
                };
                if woke.is_none() && (attempt > 0 || ready().is_none() || parked_behind_proxy()) {
                    woke = Some(parker.hold());
                    parker.ensure_awake(&cdp, &session, &url_rx).await;
                }
                // at start the page is still loading: wait for it instead of failing.
                // Only stale tokens there: the page loads again and makes new ones
                let start = Instant::now();
                let (host, bearer, loki_target) = loop {
                    if let Some(found) = ready() {
                        break found;
                    }
                    // presence waits for nothing: the page did not ask loki yet
                    if loki && page_host().is_some() {
                        bail!("presence not available yet");
                    }
                    // graph: the token only comes when the page itself calls graph, and that
                    // is only while outlook loads. The one of the start is over after an
                    // hour, then outlook must load again for a new one (wake or reload)
                    if graph && page_host().is_some() {
                        if !parker.loaded_within(GRAPH_AFTER_LOAD)
                            && parker.graph_renew_due(GRAPH_RENEW_EVERY)
                        {
                            renew_tokens(&cdp, &session, &parker, &url_rx).await;
                        }
                        // not 90 seconds: behind the defender proxy it comes sometimes never
                        if start.elapsed() > GRAPH_WAIT && !parker.loaded_within(GRAPH_AFTER_LOAD) {
                            bail!("no graph token in this session, outlook did not finish loading the parts that use graph");
                        }
                    }
                    if !graph
                        && !loki
                        && page_host().is_some_and(|h| tokens.get_or_sibling(&h, &scope).is_some())
                    {
                        renew_tokens(&cdp, &session, &parker, &url_rx).await;
                    }
                    if start.elapsed() > READY_WAIT {
                        bail!(
                            "outlook did not finish loading in the session, no token for /{scope}"
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(400)).await;
                };
                cmd.personal.store(
                    crate::filter::is_personal_host(&host),
                    std::sync::atomic::Ordering::Relaxed,
                );
                parker.thaw_if_due(&cdp, &session).await;
                let resp = match fetch_in_page(
                    &cdp,
                    &session,
                    &cmd.req,
                    bearer.expose(),
                    &host,
                    loki_target.as_deref(),
                )
                .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        if is_hang(&e) {
                            parker.reload_hung(&cdp, &session, &url_rx, RENEW_EVERY).await;
                        }
                        return Err(e);
                    }
                };
                // presence on the host without region is refused: ask the config there
                // which region this tenant has, keep it, and once more to that host
                if let Some(target) = &loki_target
                    && attempt == 0
                    && resp.status == 403
                    && resp.body.contains(crate::page::LOKI_NEEDS_REGION)
                    && !crate::page::is_regional_loki(target)
                {
                    let conf = FetchRequest::get(crate::page::LOKI_CONFIG);
                    let got = fetch_in_page(&cdp, &session, &conf, bearer.expose(), &host, Some(target)).await;
                    match got.map(|c| crate::page::regional_loki_in(&c.body, &host)) {
                        Ok(Some(regional)) if loki_host.learn(&regional) => {
                            tracing::info!("loki host for presence, from the config: {regional}");
                            continue;
                        }
                        Ok(Some(_)) => continue,
                        Ok(None) => tracing::info!("loki config named no regional host"),
                        Err(e) => tracing::info!("loki config: {e:#}"),
                    }
                }
                // a loki token that is over: away with it, no reload of the page for it
                if let Some(target) = &loki_target {
                    if resp.status == 401 {
                        for h in crate::page::loki_token_hosts(target) {
                            tokens.forget(&h, &bearer);
                        }
                    }
                    return Ok(resp);
                }
                if resp.status != 401 || attempt == 1 || cmd.req.chunk.is_some() {
                    return Ok(resp);
                }
                tracing::info!("http 401 on /{scope}: the token is over, a new one is asked");
                tokens.forget(&host, &bearer);
                renew_tokens(&cdp, &session, &parker, &url_rx).await;
            }
            bail!("no working token for /{scope}")
        }
        .await;
        let _ = cmd.reply.send(result);
    });
}

/// tokio::spawn in the span of the session, so its lines say which account they are.
fn spawn_here<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(future.in_current_span())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_closed_pipe_at_the_start_is_tried_again() {
        let closed = anyhow!("browser connection closed during Target.getTargets");
        assert!(closed_at_start(&closed));
        assert!(closed_at_start(&closed.context("cannot open outlook")));
        assert!(!closed_at_start(&anyhow!("the browser has no page")));
    }

    #[test]
    fn only_a_hang_reloads_the_page() {
        let hang = anyhow::anyhow!("Runtime.evaluate timed out").context("mail text");
        assert!(super::is_hang(&hang));
        assert!(!super::is_hang(&anyhow::anyhow!(
            "devtools: Inspected target navigated or closed"
        )));
        assert!(!super::is_hang(&anyhow::anyhow!("http 500")));
    }

    #[test]
    fn a_shared_mailbox_takes_the_me_paths() {
        let mb = "shared@contoso.com";
        assert_eq!(
            mailbox_path("/api/beta/me/mailfolders?$top=5", mb),
            "/api/beta/users/shared@contoso.com/mailfolders?$top=5"
        );
        assert_eq!(
            mailbox_path("/api/beta/me", mb),
            "/api/beta/users/shared@contoso.com"
        );
        // not "me": stays
        assert_eq!(mailbox_path("/api/beta/messages", mb), "/api/beta/messages");
        assert_eq!(mailbox_path("/api/beta/meetings", mb), "/api/beta/meetings");
        let g = "https://graph.microsoft.com/v1.0/me/drive/recent";
        assert_eq!(mailbox_path(g, mb), g);
        assert!(valid_mailbox("info.desk+x@contoso.co.uk"));
        assert!(!valid_mailbox("a/b@contoso.com"));
        assert!(!valid_mailbox("x@y@contoso.com"));
        assert!(!valid_mailbox("nodomain@local"));
        let (h, _rx) = handle();
        assert!(h.mailbox().is_none());
        assert_eq!(
            h.for_mailbox(" Shared@Contoso.com ").unwrap().mailbox(),
            Some("shared@contoso.com")
        );
        assert!(h.for_mailbox("not an address").is_none());
    }
    use super::*;

    #[test]
    fn other_requests_are_counted_per_host() {
        let mut o = OtherRequests::default();
        for _ in 0..3 {
            o.count("cdn.example.com");
        }
        o.count("other.example.com");
        assert_eq!(o.hosts.get("cdn.example.com"), Some(&3));
        assert_eq!(o.hosts.len(), 2);
        o.flush();
        assert!(o.hosts.is_empty() && o.since.is_none());
        for i in 0..(OTHERS_MAX_HOSTS + 10) {
            o.count(format!("h{i}.example.com"));
        }
        assert_eq!(o.hosts.len(), OTHERS_MAX_HOSTS);
    }

    #[test]
    fn observes_outlook_requests_only() {
        let req = json!({
            "url": "https://outlook.cloud.microsoft/owa/service.svc?action=FindItem",
            "method": "POST",
            "headers": { "Authorization": "Bearer tok" },
            "someNewField": { "kind": "notInAnyEnum" }
        });
        let (ep, scope, token) = observe_request(&req).unwrap();
        assert_eq!(scope, "owa");
        assert_eq!(ep.host, "outlook.cloud.microsoft");
        assert_eq!(ep.path, "/owa/service.svc");
        assert_eq!(ep.method, "POST");
        assert_eq!(token.as_deref(), Some("tok"));

        assert!(observe_request(&json!({"url": "https://example.com/x"})).is_none());
        assert!(observe_request(&json!({"url": "http://outlook.office.com/x"})).is_none());
        assert!(observe_request(&json!({"nourl": 1})).is_none());
    }

    #[test]
    fn login_detection() {
        assert!(on_login_page(
            "https://login.microsoftonline.com/common/oauth2"
        ));
        assert!(!on_login_page("https://outlook.cloud.microsoft/mail/"));
        assert!(!on_login_page("about:blank"));
    }

    /// By hand only: starts the real browser as the visible sign-in window on a scratch
    /// profile, attaches over devtools and waits till the login page is loaded. No
    /// sign-in. KOPERMAIL_CHECK_PROFILE is the profile dir, KOPERMAIL_CHECK_HOLD the
    /// seconds the window stays (for a screenshot).
    #[tokio::test]
    #[ignore = "starts the real browser, needs a display and the network"]
    async fn app_window_attaches_and_loads() {
        let Ok(profile) = std::env::var("KOPERMAIL_CHECK_PROFILE") else {
            return;
        };
        let exe = find_browser(None).expect("no browser found");
        let start = "https://login.microsoftonline.com/";
        let mut launched = launch(&exe, std::path::Path::new(&profile), false, start)
            .await
            .unwrap();
        let (cdp, _events) = launched.connect().unwrap();
        let (session, _) = attach_page(&cdp).await.unwrap();
        cdp.call("Page.navigate", json!({ "url": start }), Some(&session))
            .await
            .unwrap();
        let mut state = String::new();
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let v = cdp
                .call(
                    "Runtime.evaluate",
                    json!({
                        "expression": "document.readyState + ' ' + location.href",
                        "returnByValue": true
                    }),
                    Some(&session),
                )
                .await;
            state = v
                .ok()
                .and_then(|v| v["result"]["value"].as_str().map(str::to_owned))
                .unwrap_or_default();
            if state.starts_with("complete https://login.") {
                break;
            }
        }
        println!("page: {state}");
        let hold = std::env::var("KOPERMAIL_CHECK_HOLD")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        tokio::time::sleep(Duration::from_secs(hold)).await;
        let _ = cdp.call("Browser.close", json!({}), None).await;
        launched.wait_exit(Duration::from_secs(3)).await;
        assert!(state.starts_with("complete https://login."), "{state}");
    }
}
