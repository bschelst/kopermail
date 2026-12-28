// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The session flow: start the browser, attach to its page, listen to the network,
//! and relaunch with a window when Microsoft asks to sign in.

mod login_step;
mod events;
mod start;
mod fetching;
mod live_watch;
mod our_requests;
mod throttle;
mod page_watch;

use login_step::{keep_msal_cache_key, login_step, maybe_park, minimize, needs_person, on_login_page, outlook_has_token, renew_tokens};
use events::pump_events;
use start::{attach_extra, enable_network, end_leftovers, plain_user_agent, start_attached};
pub(crate) use start::deny_downloads;
use fetching::{spawn_fetch, spawn_here};
pub use fetching::is_hang;
use throttle::*;
use page_watch::watch_page;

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
use outlook_core::clock::unix_now;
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
/// start of the error when nobody finished the sign-in in time, the app looks for it
const SIGN_IN_TIMED_OUT: &str = "sign-in not finished within";

/// The session stopped because the sign-in window waited too long for the user. Only
/// a new sign-in helps then, a request or check can not go anywhere.
pub fn sign_in_timed_out(error: &str) -> bool {
    error.starts_with(SIGN_IN_TIMED_OUT)
}
/// outlook passes the login page on almost every start (its token cache key is a
/// session cookie), with a saved sign-in it comes back by itself. Only a hidden browser
/// that stays on the login page this long really needs a window.
const HIDDEN_LOGIN_GRACE: Duration = Duration::from_secs(25);
/// a page that wants a person (a password, a code, a passkey) does not go on by itself,
/// so waiting the whole grace for it only looked like nothing happens
const PERSON_GRACE: Duration = Duration::from_secs(8);
/// a sign-in window without a sign-in page and without outlook for this long shows a
/// other page of microsoft (a question, an error): it waits for the user too
const WINDOW_QUIET: Duration = Duration::from_secs(15);
/// outlook in a window the user keeps open can pass the sign-in page for a moment by
/// itself, only a longer visit was a real sign-in
const REAL_SIGN_IN: Duration = Duration::from_secs(5);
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
    /// the sign-in window stays open, hidden the sign-in did not hold. `minimized` is false
    /// when the window did not want to go down
    WindowStays { minimized: bool },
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

/// The queues of a session. Bulk work (a delete of a thousand mails) gets its own
/// few slots, so sending, reading and sync still go out while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lane {
    #[default]
    Fast,
    Bulk,
    /// what the user clicked and waits for: never behind sync, photos or the org chart
    Click,
    /// everything for microsoft graph, chosen by its path. It waits long for a token
    /// sometimes, three of those together held the fast lane for 47 seconds
    Graph,
}

impl Lane {
    /// The lane a request really goes in.
    fn of(self, path: &str) -> Self {
        if crate::page::graph_path(path).is_some() {
            Self::Graph
        } else {
            self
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

pub struct CommandReceiver {
    rx: mpsc::Receiver<Command>,
    /// the same one as in the handle, the session sets it before it says Ready
    personal: Arc<std::sync::atomic::AtomicBool>,
}

impl CommandReceiver {
    /// The next request for a session that is no browser (an imap account): the
    /// request and where its answer goes. None when every handle is gone.
    pub async fn next(&mut self) -> Option<(FetchRequest, Responder)> {
        loop {
            let Command { req, reply, .. } = self.rx.recv().await?;
            // the asker stopped waiting (time out): it was told that it failed, so it may
            // not run after all. A send went out twice like that
            if reply.is_closed() {
                tracing::info!("a request nobody waits for anymore is skipped");
                continue;
            }
            return Some((req, Responder(reply)));
        }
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
    let personal: Arc<std::sync::atomic::AtomicBool> = Arc::default();
    (
        SessionHandle {
            tx,
            mailbox: None,
            throttle: Throttle::new(),
            lane: Lane::Fast,
            personal: personal.clone(),
        },
        CommandReceiver { rx, personal },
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

    /// The same session, for what the user clicked and looks at a spinner for.
    pub fn click(&self) -> SessionHandle {
        SessionHandle {
            lane: Lane::Click,
            ..self.clone()
        }
    }

    /// The session runs outlook.live.com (a personal microsoft account). Known when
    /// it says Ready, false before that.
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
        // a pause for 429 holds all lanes: microsoft counts the whole mailbox
        let lane = self.lane.of(&req.path);
        let queue = self.throttle.queue(lane);
        let asked = tokio::time::Instant::now();
        // never wait for ever: a session that stopped taking requests hung the sync of
        // its account without one line in the log (gateway account, 0.3.227)
        let _click = (lane == Lane::Click).then(|| self.throttle.clicked());
        // a send, a move or a delete never waits for a click, the user asked for those too
        let background = lane != Lane::Click && req.method == crate::page::Method::Get;
        let _slot = if background {
            self.throttle.slot_after_clicks(queue).await?
        } else {
            self.throttle.slot(queue).await?
        };
        let _mailbox = match lane {
            Lane::Graph => None,
            _ => Some(self.throttle.slot(&self.throttle.mailbox).await?),
        };
        // bulk work always waits, that is how it is meant
        if lane != Lane::Bulk && asked.elapsed() > SLOT_SLOW {
            tracing::info!("a request waited {} ms in the {lane:?} queue", asked.elapsed().as_millis());
        }
        let mut wait = Duration::from_secs(2);
        for attempt in 0..=THROTTLE_RETRIES {
            self.throttle.wait().await;
            self.throttle.asked.count(&req);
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
    mut commands: CommandReceiver,
) -> Result<()> {
    let _ = events.send(SessionEvent::State(SessionState::Starting));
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
/// how long the browser may take to quit by itself before it is killed
const QUIT_WAIT: Duration = Duration::from_secs(8);
/// same, right after a sign-in: its cookies are maybe not on the disk yet, a kill loses
/// them. A slow windows pc needs more than the 8 s
const QUIT_WAIT_SIGNED_IN: Duration = Duration::from_secs(20);
/// the app itself stops, it can not wait that long
const QUIT_WAIT_STOP: Duration = Duration::from_secs(3);
/// a browser that hangs gives no answer, then it goes on without
const QUIT_ANSWER: Duration = Duration::from_secs(5);
/// same for keeping the sign-in, that are two calls
const KEEP_ANSWER: Duration = Duration::from_secs(10);

/// Keep the sign-in and ask the browser to quit. It may hang, so both have a limit.
/// False when it says no: the WebView of a android gateway stays with its app, waiting
/// for the end of it is of no use.
async fn ask_to_quit(cdp: &Cdp, session: &str) -> bool {
    if tokio::time::timeout(KEEP_ANSWER, keep_msal_cache_key(cdp, session))
        .await
        .is_err()
    {
        tracing::warn!("outlook cache key not kept: the browser gives no answer");
    }
    if let Err(e) = cdp
        .call_with_timeout("Browser.close", json!({}), None, QUIT_ANSWER)
        .await
    {
        // normal when it is gone already, or quits before the answer
        tracing::debug!("browser did not answer the quit: {e:#}");
        return !refused(&e);
    }
    true
}

/// The browser gave a answer, but an error.
fn refused(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.to_string().starts_with("devtools: "))
}

async fn run_inner(
    cfg: &SessionConfig,
    tokens: &TokenCache,
    events: &UnboundedSender<SessionEvent>,
    commands: &mut CommandReceiver,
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
    // a first sign-in has no known address yet, then it comes from the token after it.
    // Without it the hidden browser did not know which tile to click and the window came
    // a second time
    let mut hint = cfg.account_hint.clone();
    // the window only came for a sign-in, after it the browser goes hidden again
    let mut window_for_sign_in = !cfg.headless && cfg.sign_in_window;
    let mut signed_in_at: Option<Instant> = None;
    let mut keep_window = false;
    let mut restarts = 0u32;
    // the user closed the sign-in window once already
    let mut window_closed = false;
    if window_for_sign_in {
        let _ = events.send(SessionEvent::State(SessionState::OpeningSignIn));
    }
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
            commands.personal.clone(),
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
                hint.as_deref(),
            )
        {
            crate::sign_in_mark::mark_window(&cdp, &session, &text).await;
        }

        let page = PageCtx {
            cdp: cdp.clone(),
            session: session.clone(),
            account_hint: hint.clone(),
            own_window: !cfg.headless && !cfg.sign_in_window,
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
            &mut commands.rx,
            &page,
        )
        .await;
        let outcome = outcome?;
        let quit_wait = match outcome {
            Watch::SignedIn => QUIT_WAIT_SIGNED_IN,
            _ => QUIT_WAIT,
        };
        match outcome {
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
                window_for_sign_in = sign_in_only_window(cfg);
                // before the hidden one is closed, that takes some seconds too
                let _ = events.send(SessionEvent::State(SessionState::OpeningSignIn));
            }
            Watch::SignedIn => {
                tracing::info!("signed in, going on without a window");
                window_closed = false;
                hint = hint.or_else(|| tokens.signed_in_address());
                tracing::info!("account known for the next sign-in page: {}", hint.is_some());
                signed_in_at = Some(Instant::now());
                headless = true;
                window_for_sign_in = false;
                restarts = 0;
            }
            Watch::Closed => {
                pump.abort();
                ask_to_quit(&cdp, &session).await;
                // let it quit by itself, a kill leaves a crashed profile behind
                launched.wait_exit(QUIT_WAIT_STOP).await;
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
                    if !outlook_has_token(tokens) {
                        let _ = events.send(SessionEvent::State(SessionState::Starting));
                    }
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
        let quit_wait = if ask_to_quit(&cdp, &session).await { quit_wait } else { Duration::ZERO };
        // wait till it is really gone: a new one on the same profile while the old one
        // still runs hands over to it and quits, that looked like a closed window
        let killed = launched.wait_exit(quit_wait).await;
        if killed {
            tracing::info!("browser did not quit in {} s, killed", quit_wait.as_secs());
        }
        // a killed edge leaves its helpers on the profile for a while, the next start
        // (the sign-in window) then went away twice before one held. Only after a kill:
        // a browser that quit by itself is gone, and the tui may use the same profile
        if killed && exe.is_some() && !crate::launch::yields_profiles() {
            end_leftovers(&cfg.profile_dir).await;
        }
    }
}

/// Is a window that comes for a sign-in only there for that sign-in. Also when the
/// session itself started with a window from the Sign in button (headless off for
/// this run, sign_in_window on): before only cfg.headless counted, so closing the
/// kept window was seen as a crash and it came back visible, over and over
fn sign_in_only_window(cfg: &SessionConfig) -> bool {
    cfg.headless || cfg.sign_in_window
}

/// how often a browser that went away before its first page is started again
const START_RETRIES: u32 = 2;

type Started = (Browser, Cdp, UnboundedReceiver<CdpEvent>, String, String);

/// The first answer of a fresh browser can take long: on a managed windows pc the
/// security scan held edge 15-30 s before it even started (the normal 30 s ran out)
const FIRST_ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "-".into())
}

/// How often the counted other requests are written to the log.
const OTHERS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// more hosts than this in one period is not useful to list
const OTHERS_MAX_HOSTS: usize = 50;

struct PageCtx {
    cdp: Cdp,
    session: String,
    account_hint: Option<String>,
    /// the user wants the browser in view always (a setting), not only to sign in
    own_window: bool,
    /// parks the hidden tab when quiet, wakes it for requests
    parker: Parker,
    /// the regional loki host the page used, for presence
    loki: LokiHost,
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
  // one account can have more then one element with its address (the tile, its menu):
  // count the addresses, and click the first one of it, that is the tile
  const tiles = new Map();
  for (const t of document.querySelectorAll('#tilesHolder [data-test-id]')) {
    const at = (t.getAttribute('data-test-id') || '').toLowerCase().match(/[^\s@]+@([a-z0-9-]+\.)+[a-z]{2,}/);
    if (at && ![...tiles.values()].some(o => o.contains(t)) && !tiles.has(at[0])) tiles.set(at[0], t);
  }
  const mine = (hint && tiles.get(hint)) || (tiles.size === 1 && [...tiles.values()][0]);
  if (mine) { mine.click(); return 'pick an account (clicked)'; }
  if (tiles.size > 1) return 'pick an account (more than one)';
  if (q('input[type=email]')) return 'user name';
  return 'unknown';
})"#;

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

/// Each request runs on its own task, a slow one does not hold up the session.
/// A request that comes while the session is still starting waits this long for outlook
/// to be open and to have the token it needs.
const READY_WAIT: Duration = Duration::from_secs(90);
/// a graph request waits this long for a graph token of the page, then fails
const GRAPH_WAIT: Duration = Duration::from_secs(10);
/// outlook asks graph only while it loads, behind the defender proxy ~25 s after the
/// load (seen in the log). So the wait goes on till this long after the last load
pub(crate) const GRAPH_AFTER_LOAD: Duration = Duration::from_secs(45);
/// not more loads of outlook just for a graph token than this: it can stay away
const GRAPH_RENEW_EVERY: Duration = Duration::from_secs(600);
/// some accounts never get one. After one wait for nothing the next requests say no at
/// once for this long, else they wait in line 10 s each and the page hangs for minutes
const GRAPH_MISSED_FOR: Duration = Duration::from_secs(300);

/// not more reloads than this for new tokens
const RENEW_EVERY: Duration = Duration::from_secs(90);

#[cfg(test)]
mod tests;
