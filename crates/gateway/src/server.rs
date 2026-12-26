// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Accept kopermail connections: TLS, the sign-in, then a browser and the relay.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow};
use session::remote::proto::{self, HANDSHAKE_TIMEOUT, Hello, Reply, SIGN_IN_BUSY};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::config::{Config, Paths};
use crate::downloads::Denial;
use crate::lockout::{Locked, Lockout};
use crate::logging::{pseudo, scrub};
use crate::sign_in_turn::SignInTurn;
use crate::status::{Claim, Health, Status};
use crate::traffic::Traffic;
use crate::users::Users;

/// password checks at the same time: argon2 costs cpu and 19 MiB each
const MAX_HANDSHAKES: usize = 4;
/// connections not signed in yet; more are dropped at once, not queued
const MAX_PENDING: usize = 32;
/// and this many of one address, else one of them keeps the whole gateway busy
const MAX_PENDING_PER_IP: usize = 8;
/// the last places are only for an address that signed in before, strangers can not keep
/// the own devices out
const KEPT_FOR_KNOWN: usize = 8;
/// refused connections give one line in the log per this time, not one each
const REFUSED_LOG_EVERY: Duration = Duration::from_secs(60);
/// a wrong password always waits this long before the answer
const FAIL_DELAY: Duration = Duration::from_secs(1);
/// a new connection for a profile that is still open waits this long for the old one
const TAKEOVER_WAIT: Duration = Duration::from_secs(10);
/// a sign-in window waits this long for an other one to go, then the client hears it is
/// busy. Small enough that takeover and a cold browser start still fit in its reply time:
/// 12 s turn + 10 s TAKEOVER_WAIT leaves about 23 s of the 45 s REPLY_TIMEOUT for the browser
const TURN_WAIT: Duration = Duration::from_secs(12);
/// a sign-in window kept open longer then this does not block the next one anymore.
/// Long enough for a slow mfa, the window closes itself after sign-in anyway
const TURN_STALE: Duration = Duration::from_secs(10 * 60);
/// how long the browser gets to turn its downloads off before kopermail hears Ok. Fits in
/// its reply time next to TURN_WAIT and TAKEOVER_WAIT, a slower one goes on in the relay
const DENIAL_WAIT: Duration = Duration::from_secs(5);
/// keepalive probes after this much quiet, then every interval (linux and android send
/// 9 probes before they drop the connection)
const KEEPALIVE_IDLE: Duration = Duration::from_secs(60);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// at shutdown, how long the browsers get to close (the cli waits a bit longer)
const SHUTDOWN_WAIT: Duration = Duration::from_secs(10);
/// how often users.toml is looked at while browsers are open (one stat)
const USERS_CHECK: Duration = Duration::from_secs(10);
/// traffic counts into the history: each second with a connection, slow without
const BUSY_TICK: Duration = Duration::from_secs(1);
const IDLE_TICK: Duration = Duration::from_secs(30);

/// Everything the server, the tray and the commands share.
pub struct Shared {
    pub paths: Paths,
    pub config: RwLock<Config>,
    pub users: RwLock<Users>,
    pub status: Arc<Status>,
    /// bytes per connection and the throughput history, never content
    pub traffic: Traffic,
    lockout: Mutex<Lockout>,
    /// users.toml as last loaded, a `user add` while running counts at once
    users_seen: Mutex<Option<std::time::SystemTime>>,
    /// the android app: it owns the WebViews, the server starts no browser then
    webview_host: Option<Arc<dyn WebViewHost>>,
    /// a connection came: the ticker wakes from its idle sleep, else the first up to 30 s
    /// of bytes land in one second of the graph (a spike that never was)
    tick_now: tokio::sync::Notify,
    /// the android app paused the traffic (by hand or on mobile data): the connections
    /// stay, but no command goes to a browser and no new session starts
    pub paused: std::sync::atomic::AtomicBool,
    /// one sign-in window at a time, kopermail and teams broke each others mfa
    pub sign_in_turn: Arc<SignInTurn>,
}

/// The android app, it keeps a WebView per session, each in its own process (a WebView
/// shares its cookies with the whole process). Called from a blocking thread.
pub trait WebViewHost: Send + Sync {
    /// Start or reuse the WebView of `user`/`label` and give the pid of its process.
    /// `window`: microsoft wants a sign-in, show it to the user. `name`: what kopermail
    /// calls it ("RackSpace on Bart-laptop"), only to show; empty when it sent none.
    fn open(&self, user: &str, label: &str, window: bool, start: &str, name: &str) -> Result<u32>;
    /// kopermail went away from this session, the WebView may go to rest.
    fn closed(&self, user: &str, label: &str);
    /// Wipe the sign-in of `user`/`label`. Ok only when it is really gone, also when
    /// there was none.
    fn forget(&self, user: &str, label: &str) -> Result<()>;
}

impl Shared {
    pub fn new(paths: Paths, config: Config, users: Users) -> Arc<Self> {
        Self::with_host(paths, config, users, None)
    }

    /// The android app gives its WebViews here.
    pub fn with_host(
        paths: Paths,
        config: Config,
        users: Users,
        webview_host: Option<Arc<dyn WebViewHost>>,
    ) -> Arc<Self> {
        let lockout = Lockout::load(paths.lockout(), SystemTime::now());
        let traffic = Traffic::load(Some(paths.traffic()));
        Arc::new(Self {
            traffic,
            paths,
            config: RwLock::new(config),
            users: RwLock::new(users),
            status: Arc::new(Status::default()),
            lockout: Mutex::new(lockout),
            users_seen: Mutex::new(None),
            webview_host,
            tick_now: tokio::sync::Notify::new(),
            paused: std::sync::atomic::AtomicBool::new(false),
            sign_in_turn: Arc::new(SignInTurn::default()),
        })
    }

    pub(crate) fn webview_host(&self) -> Option<Arc<dyn WebViewHost>> {
        self.webview_host.clone()
    }

    pub fn config(&self) -> Config {
        self.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Change the settings and save them; the next browser uses them.
    pub fn update_config(&self, change: impl FnOnce(&mut Config)) -> Result<()> {
        let mut next = self.config();
        change(&mut next);
        next.save(&self.paths.config())?;
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(())
    }

    /// The users, loaded again when users.toml changed (one stat). A removed user
    /// loses its open browsers then.
    fn current_users(&self) -> Users {
        let path = self.paths.users();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let mut seen = self.users_seen.lock().unwrap_or_else(|e| e.into_inner());
        if mtime != *seen {
            match Users::load(&path) {
                Ok(u) => {
                    let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
                    // a new password closes what is open with the old one: it is changed
                    // because somebody else knows it, mostly
                    let same = |name: &str| {
                        let now = u.list.iter().find(|x| x.name == name);
                        let before = users.list.iter().find(|x| x.name == name);
                        now.is_some_and(|n| before.is_none_or(|b| b.hash == n.hash))
                    };
                    self.status.keep_users(same);
                    *users = u;
                    *seen = mtime;
                }
                Err(e) => tracing::warn!("{e:#}, keeping the users loaded before"),
            }
        }
        self.users.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Is the password still the one of `checked`? No for a removed user.
    fn same_password(&self, user: &str, checked: &str) -> bool {
        self.current_users().hash_of(user) == Some(checked)
    }

    /// gateway.toml again, after the setup wizard wrote it while running.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn reload_config(&self) -> Result<()> {
        let fresh = Config::load(&self.paths.config())?;
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = fresh;
        Ok(())
    }

    fn lockout(&self) -> std::sync::MutexGuard<'_, Lockout> {
        self.lockout.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The connections of every address that did not sign in yet.
#[derive(Default)]
struct PerIp(Mutex<std::collections::HashMap<std::net::IpAddr, usize>>);

/// One of them, it gives its place back when dropped.
struct IpPlace {
    of: Arc<PerIp>,
    ip: std::net::IpAddr,
}

impl PerIp {
    fn enter(this: &Arc<Self>, ip: std::net::IpAddr) -> Option<IpPlace> {
        // v6 per /64 like the lockout, one machine has as many addresses there as it wants
        let ip = crate::lockout::net_of(ip);
        let mut map = this.0.lock().unwrap_or_else(|e| e.into_inner());
        let n = map.entry(ip).or_default();
        if *n >= MAX_PENDING_PER_IP {
            return None;
        }
        *n += 1;
        Some(IpPlace { of: this.clone(), ip })
    }
}

impl Drop for IpPlace {
    fn drop(&mut self) {
        let mut map = self.of.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// Counts what was refused and says it once in a while.
#[derive(Default)]
struct Refused {
    count: u32,
    said: Option<Instant>,
}

impl Refused {
    fn add(&mut self, peer: SocketAddr) {
        self.count = self.count.saturating_add(1);
        if self.said.is_none_or(|t| t.elapsed() >= REFUSED_LOG_EVERY) {
            tracing::warn!("{} connection(s) refused, too many without a sign-in, the last from {}", self.count, peer.ip());
            self.count = 0;
            self.said = Some(Instant::now());
        }
    }
}

/// Listen until `shutdown` turns true, then close every browser.
pub async fn serve(shared: Arc<Shared>, mut shutdown: watch::Receiver<bool>) -> Result<()> {
    let (listener, acceptor) = match listen(&shared).await {
        Ok(ok) => ok,
        Err(e) => {
            shared.status.set_health(Health::Error(format!("{e:#}")));
            return Err(e);
        }
    };
    let pending = Arc::new(Semaphore::new(MAX_PENDING));
    let per_ip = Arc::new(PerIp::default());
    let mut refused = Refused::default();
    let checks = Arc::new(Semaphore::new(MAX_HANDSHAKES));
    let mut users_tick = tokio::time::interval(USERS_CHECK);
    users_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let ticker = tokio::spawn(traffic_ticker(shared.clone()));
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (tcp, peer) = match accepted {
                    Ok(a) => a,
                    Err(e) => {
                        // out of fds and the like: wait a bit, do not spin
                        tracing::warn!("accept failed: {e}");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                };
                if pending.available_permits() <= KEPT_FOR_KNOWN
                    && !shared.lockout().knows_address(peer.ip(), SystemTime::now())
                {
                    refused.add(peer);
                    continue;
                }
                let Ok(permit) = pending.clone().try_acquire_owned() else {
                    refused.add(peer);
                    continue;
                };
                let Some(place) = PerIp::enter(&per_ip, peer.ip()) else {
                    refused.add(peer);
                    continue;
                };
                let shared = shared.clone();
                let acceptor = acceptor.clone();
                let checks = checks.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle(&shared, acceptor, tcp, peer, (permit, place), &checks).await {
                        tracing::info!("connection from {peer}: {e:#}");
                    }
                });
            }
            _ = users_tick.tick() => {
                if shared.status.count() > 0 {
                    shared.current_users();
                }
            }
            _ = async { let _ = shutdown.wait_for(|s| *s).await; } => break,
        }
    }
    drop(listener);
    ticker.abort();
    shared.status.close();
    let end = Instant::now() + SHUTDOWN_WAIT;
    while shared.status.count() > 0 && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    shared.traffic.tick(crate::traffic::unix_now());
    shared.traffic.save();
    Ok(())
}

/// Every second the counts into the history while somebody is connected. Idle only
/// each IDLE_TICK: on a phone a wake up per second for nothing costs battery, and the
/// history fills the gap with zeros itself. The daily totals go to disk once a minute
/// when they changed (a few hundred bytes).
async fn traffic_ticker(shared: Arc<Shared>) {
    let mut last_minute = 0;
    loop {
        let now = crate::traffic::unix_now();
        shared.traffic.tick(now);
        if now / 60 != last_minute {
            last_minute = now / 60;
            let s = shared.clone();
            // a file write is blocking, not on a worker of the runtime. save() itself
            // does nothing when no total changed
            let _ = tokio::task::spawn_blocking(move || s.traffic.save()).await;
        }
        if shared.status.count() > 0 {
            tokio::time::sleep(BUSY_TICK).await;
        } else {
            // idle: sleep long, but a new connection wakes it at once
            tokio::select! {
                _ = tokio::time::sleep(IDLE_TICK) => {}
                _ = shared.tick_now.notified() => {}
            }
        }
    }
}

/// The statistics after a sign-in with `stats` in the hello: Ok, then one long line.
async fn send_stats(shared: &Shared, user: &str, tls: &mut TlsStream<TcpStream>) -> Result<()> {
    use session::remote::stats::MAX_STATS_LINE;
    use tokio::io::AsyncWriteExt as _;
    proto::write_json(tls, &Reply::Ok).await?;
    // only the numbers of the one who asks, never those of the other users
    let stats = shared
        .traffic
        .snapshot_for(user, crate::traffic::unix_now())
        .bounded();
    let mut line = serde_json::to_vec(&stats)?;
    if line.len() > MAX_STATS_LINE {
        anyhow::bail!("the statistics got too long");
    }
    line.push(b'\n');
    tls.write_all(&line).await?;
    tls.flush().await?;
    let _ = tokio::time::timeout(Duration::from_secs(2), tls.shutdown()).await;
    Ok(())
}

fn bind_error(addr: SocketAddr, e: std::io::Error) -> anyhow::Error {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::AddrInUse => anyhow!(
            "{addr} is already in use: is kopermail-gateway already running? Else pick a other port for `listen` in gateway.toml"
        ),
        ErrorKind::AddrNotAvailable => anyhow!(
            "{addr} is not an address of this machine. Set `listen` in gateway.toml to one of its own ips (the host-only one of the vm)"
        ),
        _ => anyhow!(e).context(format!("cannot listen on {addr}")),
    }
}

async fn listen(shared: &Shared) -> Result<(TcpListener, TlsAcceptor)> {
    let tls = crate::tls::server_config(&shared.paths)
        .context("no certificate, run `kopermail-gateway init` first")?;
    let cfg = shared.config();
    let addr = cfg.listen_addr()?;
    // also here: the tray and the tests start the server without the cli
    cfg.check_bind(&shared.paths.config())?;
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| bind_error(addr, e))?;
    if addr.ip().is_unspecified() {
        tracing::warn!("listening on every network ({addr}), better use the host-only ip");
    }
    tracing::info!("listening on {addr}");
    shared.status.set_health(Health::Listening(addr));
    Ok((listener, TlsAcceptor::from(tls)))
}

async fn reply(tls: &mut TlsStream<TcpStream>, r: &Reply) {
    let _ = proto::write_json(tls, r).await;
}

async fn password_changed(tls: &mut TlsStream<TcpStream>, user: &str) -> Result<()> {
    reply(tls, &Reply::Denied).await;
    anyhow::bail!("the password of \"{user}\" changed during the sign-in")
}

/// TLS, the hello and the password check, all within the handshake time. Also gives the
/// hash that was checked, for `same_password` after the wait for a slot.
async fn sign_in(
    shared: &Shared,
    acceptor: &TlsAcceptor,
    tcp: TcpStream,
    peer: SocketAddr,
    checks: &Semaphore,
) -> Result<(TlsStream<TcpStream>, Hello, String)> {
    let mut tls = acceptor.accept(tcp).await.context("TLS handshake")?;
    let hello: Hello = match proto::read_json(&mut tls).await {
        Ok(h) => h,
        Err(e) => {
            let reason = "the hello does not parse".to_owned();
            reply(&mut tls, &Reply::BadRequest { reason }).await;
            return Err(e.context("bad hello"));
        }
    };
    if let Err(e) = hello.validate() {
        let reason = format!("{e:#}");
        reply(&mut tls, &Reply::BadRequest { reason }).await;
        return Err(e.context("hello refused"));
    }
    // the guard must be gone before any await, so first into a variable
    let locked_for = shared
        .lockout()
        .locked(peer.ip(), &hello.user, SystemTime::now());
    if let Some(left) = locked_for {
        let retry_secs = left.as_secs().max(1);
        reply(&mut tls, &Reply::Locked { retry_secs }).await;
        anyhow::bail!("locked out, {retry_secs}s left");
    }
    let users = shared.current_users();
    let checked = users.hash_of(&hello.user).unwrap_or_default().to_owned();
    let (user, pass) = (hello.user.clone(), hello.pass.clone());
    let ok = {
        // only the check itself holds a slot, not the wait below
        let _slot = checks.acquire().await?;
        tokio::task::spawn_blocking(move || users.verify(&user, &pass)).await?
    };
    if !ok {
        let locked = shared
            .lockout()
            .fail(peer.ip(), &hello.user, &hello.pass, SystemTime::now());
        tokio::time::sleep(FAIL_DELAY).await;
        reply(&mut tls, &Reply::Denied).await;
        match locked {
            Some(Locked::Pair(d)) => tracing::warn!(
                "{peer}: too many wrong passwords for \"{}\", locked for {} min",
                hello.user,
                d.as_secs().div_ceil(60)
            ),
            Some(Locked::Global(d)) => tracing::warn!(
                "many wrong passwords from several addresses, new sign-ins wait {} min (known ones go on)",
                d.as_secs().div_ceil(60)
            ),
            None => {}
        }
        anyhow::bail!("wrong user or password for \"{}\"", hello.user);
    }
    shared
        .lockout()
        .success(peer.ip(), &hello.user, SystemTime::now());
    Ok((tls, hello, checked))
}

/// A slot for this profile. The same account again (kopermail restarts its browser):
/// the old one goes first, two browsers on one profile do not work.
pub(crate) async fn claim_slot(
    shared: &Shared,
    user: &str,
    label: &str,
    peer: SocketAddr,
    max: usize,
) -> std::result::Result<(u64, watch::Receiver<bool>), String> {
    let mut waited = false;
    loop {
        match shared.status.claim(user, label, peer, max) {
            Claim::Added(id, stop) => return Ok((id, stop)),
            Claim::Full => {
                return Err(format!(
                    "the gateway already runs {max} browsers, its max_connections"
                ));
            }
            Claim::Closed => return Err("the gateway is shutting down".into()),
            Claim::Busy(_) if waited => {
                return Err(
                    "the old browser of this account is still open on the gateway, try again in a minute"
                        .into(),
                );
            }
            Claim::Busy(old) => {
                shared.status.disconnect(old);
                let end = Instant::now() + TAKEOVER_WAIT;
                while shared.status.is_open(old) && Instant::now() < end {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                waited = true;
            }
        }
    }
}

async fn handle(
    shared: &Shared,
    acceptor: TlsAcceptor,
    tcp: TcpStream,
    peer: SocketAddr,
    pending: (OwnedSemaphorePermit, IpPlace),
    checks: &Semaphore,
) -> Result<()> {
    let _ = tcp.set_nodelay(true);
    // a client that went away without closing (laptop asleep, wifi gone) kept its
    // session place busy, a new connect of the same account got no place and no
    // sign-in notification. Keepalive ends such a connection in about two minutes
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_INTERVAL);
    if let Err(error) = socket2::SockRef::from(&tcp).set_tcp_keepalive(&keepalive) {
        tracing::debug!("keepalive not set for {peer}: {error}");
    }
    let signed_in = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        sign_in(shared, &acceptor, tcp, peer, checks),
    )
    .await
    .context("handshake timed out")?;
    drop(pending);
    let (mut tls, hello, checked) = signed_in?;

    if hello.stats {
        // read only: no browser, no slot, nothing changes on the gateway
        send_stats(shared, &hello.user, &mut tls).await?;
        tracing::debug!("{} read the statistics", hello.user);
        return Ok(());
    }

    if hello.probe {
        // "Test connection" in kopermail: address, certificate and password are fine
        proto::write_json(&mut tls, &Reply::Ok).await?;
        tracing::info!("{} tested the connection", hello.user);
        return Ok(());
    }

    // windows and macos ignore case in paths: one profile per label whatever the case
    let label = hello.label.to_ascii_lowercase();
    if hello.forget {
        if !shared.same_password(&hello.user, &checked) {
            return password_changed(&mut tls, &hello.user).await;
        }
        let done = crate::forget::forget_sign_in(shared, &hello.user, &label, peer).await;
        let r = match &done {
            Ok(()) => Reply::Ok,
            Err(e) => Reply::Failed {
                reason: format!("{e:#}"),
            },
        };
        reply(&mut tls, &r).await;
        let who = pseudo(&label);
        return match done {
            Ok(()) => {
                tracing::info!("{} / {who}: sign-in forgotten", hello.user);
                Ok(())
            }
            Err(e) => Err(anyhow!(
                "{} / {who}: sign-in not forgotten: {}",
                hello.user,
                scrub(&format!("{e:#}"), &label)
            )),
        };
    }
    // a window is only asked for a sign-in: one at a time, the turn goes when it closes.
    // The same user+label may take it over, its old connection goes in claim_slot
    let owner = format!("{}\0{label}", hello.user);
    let _turn = if hello.headless {
        None
    } else {
        match shared.sign_in_turn.take(&owner, TURN_WAIT, TURN_STALE).await {
            Some(turn) => Some(turn),
            None => {
                tracing::info!(
                    "{}: an other sign-in window is still open, this one waits",
                    hello.user
                );
                let r = Reply::Failed {
                    reason: SIGN_IN_BUSY.to_owned(),
                };
                reply(&mut tls, &r).await;
                return Ok(());
            }
        }
    };
    let cfg = shared.config();
    let claimed = claim_slot(shared, &hello.user, &label, peer, cfg.max_connections).await;
    let (id, stop) = match claimed {
        Ok(slot) => slot,
        Err(reason) => {
            shared.status.set_error(format!("{}: {reason}", hello.user));
            let r = Reply::Failed {
                reason: reason.clone(),
            };
            reply(&mut tls, &r).await;
            anyhow::bail!(reason);
        }
    };
    // changed during the sign-in: this one was not in the list yet when the open ones were
    // closed. From here it is in the list
    if !shared.same_password(&hello.user, &checked) {
        shared.status.remove(id);
        return password_changed(&mut tls, &hello.user).await;
    }
    // only for the tray and the statistics, the logs keep the pseudonym
    shared
        .status
        .set_name(id, &hello.display_name().unwrap_or_default());
    let result = run_browser(shared, &cfg, tls, &hello, &label, stop, (id, peer)).await;
    shared.traffic.close(id);
    shared.status.remove(id);
    match result {
        Ok(()) => Ok(()),
        Err(e) => {
            // the tray on this machine gets it all, the log no account id or path
            let full = format!("{e:#}");
            shared
                .status
                .set_error(format!("{} / {label}: {full}", hello.user));
            Err(anyhow!(
                "{} / {}: {}",
                hello.user,
                pseudo(&label),
                scrub(&full, &label)
            ))
        }
    }
}

pub(crate) fn profile_dir(paths: &Paths, user: &str, label: &str) -> PathBuf {
    // both checked by Hello::validate: plain names, no path parts
    paths.profiles().join(user).join(label)
}

async fn run_browser(
    shared: &Shared,
    cfg: &Config,
    mut tls: TlsStream<TcpStream>,
    hello: &Hello,
    label: &str,
    stop: watch::Receiver<bool>,
    (id, peer): (u64, SocketAddr),
) -> Result<()> {
    if let Some(host) = shared.webview_host.clone() {
        return run_webview(shared, host, tls, hello, label, stop, (id, peer)).await;
    }
    let launched = async {
        let exe = cfg.browser_choice().resolve()?;
        let profile = profile_dir(&shared.paths, &hello.user, label);
        crate::files::private_dir(&profile)?;
        let mut extra = Vec::new();
        if cfg.start_minimized && !hello.headless {
            extra.push("--start-minimized");
        }
        if cfg.disable_extensions {
            extra.push("--disable-extensions");
        }
        let mut launched = match session::launch_session(&exe, &profile, hello.headless, &hello.start, &extra).await {
            Err(e) if e.is::<session::HandedOff>() => {
                // a left over browser on this profile took our start, end it and go once more
                let n = session::end_browsers_on(&profile).await.unwrap_or_else(|err| {
                    tracing::warn!("could not end the old browser of {}: {}", pseudo(label), scrub(&format!("{err:#}"), label));
                    0
                });
                tracing::warn!("{}: a other browser held the profile, ended {n} process(es), starting again", pseudo(label));
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                session::launch_session(&exe, &profile, hello.headless, &hello.start, &extra)
                    .await
                    .map_err(|e| {
                        // these reasons say already what to do, closing browsers is not it
                        let text = format!("{e:#}");
                        if text.contains("as administrator") || text.contains("can not be closed") {
                            return e;
                        }
                        e.context(format!(
                            "still a other browser on {}: close the browsers on the gateway, or reboot it",
                            profile.display()
                        ))
                    })
            }
            other => other,
        }?;
        // on a error the browser is dropped here, that kills it
        let mut denial = Denial::ask(launched.take_pipes()?);
        // a sign out or a newer connection may not wait on this one
        let mut stopped = stop.clone();
        let stopped = async {
            let _ = stopped.wait_for(|s| *s).await;
        };
        tokio::select! {
            done = denial.settled(DENIAL_WAIT) => {
                done?;
            }
            _ = stopped => anyhow::bail!("stopped while the browser started"),
        }
        anyhow::Ok((launched, denial))
    }
    .await;
    let (launched, denial) = match launched {
        Ok(l) => l,
        Err(e) => {
            let reason = format!("the browser did not start: {e:#}");
            reply(&mut tls, &Reply::Failed { reason }).await;
            return Err(e);
        }
    };
    proto::write_json(&mut tls, &Reply::Ok).await?;
    tracing::info!(
        "{} connected for {} ({})",
        hello.user,
        pseudo(label),
        if hello.headless { "hidden" } else { "window" }
    );
    let meter = shared
        .traffic
        .open(id, &hello.user, label, peer.ip(), SystemTime::now());
    shared
        .traffic
        .set_name(id, &hello.display_name().unwrap_or_default());
    shared.tick_now.notify_one();
    let ended = crate::relay::relay(tls, launched, denial, stop, &meter, &shared.paused).await?;
    tracing::info!("{} / {} closed: {ended:?}", hello.user, pseudo(label));
    Ok(())
}

/// The session in a WebView of the android app, over its devtools socket.
async fn run_webview(
    shared: &Shared,
    host: Arc<dyn WebViewHost>,
    mut tls: TlsStream<TcpStream>,
    hello: &Hello,
    label: &str,
    stop: watch::Receiver<bool>,
    (id, peer): (u64, SocketAddr),
) -> Result<()> {
    // a new session loads outlook in the WebView: that is traffic too
    if shared.paused.load(std::sync::atomic::Ordering::Relaxed) {
        let reason = crate::guard::PAUSED.to_owned();
        reply(&mut tls, &Reply::Failed { reason }).await;
        anyhow::bail!("no new session while the traffic is paused");
    }
    let devtools = match open_webview(host.clone(), hello, label).await {
        Ok(d) => d,
        Err(e) => {
            let reason = format!("the session did not start: {e:#}");
            reply(&mut tls, &Reply::Failed { reason }).await;
            return Err(e);
        }
    };
    // the app marked the place busy in open: a client that left before the Ok kept it
    // "in use" for ever, every later open of the account got no place and no notification
    if let Err(error) = proto::write_json(&mut tls, &Reply::Ok).await {
        let (user, l) = (hello.user.clone(), label.to_owned());
        let _ = tokio::task::spawn_blocking(move || host.closed(&user, &l)).await;
        return Err(error);
    }
    tracing::info!(
        "{} connected for {} ({}, webview)",
        hello.user,
        pseudo(label),
        if hello.headless { "hidden" } else { "window" }
    );
    let meter = shared
        .traffic
        .open(id, &hello.user, label, peer.ip(), SystemTime::now());
    shared
        .traffic
        .set_name(id, &hello.display_name().unwrap_or_default());
    shared.tick_now.notify_one();
    let ended = crate::relay::relay_webview(tls, devtools, stop, &meter, &shared.paused).await;
    let (h, user, l) = (host, hello.user.clone(), label.to_owned());
    let _ = tokio::task::spawn_blocking(move || h.closed(&user, &l)).await;
    tracing::info!(
        "{} / {} closed: {:?}",
        hello.user,
        pseudo(label),
        ended.as_ref().ok()
    );
    ended.map(|_| ())
}

/// how long a new WebView process gets to open its devtools socket
const WEBVIEW_START: Duration = Duration::from_secs(20);

#[cfg(any(target_os = "android", target_os = "linux"))]
async fn open_webview(
    host: Arc<dyn WebViewHost>,
    hello: &Hello,
    label: &str,
) -> Result<crate::devtools_ws::Devtools> {
    let (user, l, start, window) = (
        hello.user.clone(),
        label.to_owned(),
        hello.start.clone(),
        !hello.headless,
    );
    let name = hello.display_name().unwrap_or_default();
    // the app starts a process for it, that is java and may block a while
    let opener = host.clone();
    let pid = tokio::task::spawn_blocking(move || opener.open(&user, &l, window, &start, &name))
        .await
        .context("webview host stopped")??;
    let found = devtools_of(pid).await;
    if found.is_err() {
        // the app gave a place for it: give it back, else after a few of these all
        // places are "in use" till the app restarts. Only here, a refused open (all
        // in use, disconnected) has no place of its own to give back
        let (user, l) = (hello.user.clone(), label.to_owned());
        let _ = tokio::task::spawn_blocking(move || host.closed(&user, &l)).await;
    }
    found
}

/// The devtools socket of a new WebView process, retried till WEBVIEW_START.
#[cfg(any(target_os = "android", target_os = "linux"))]
async fn devtools_of(pid: u32) -> Result<crate::devtools_ws::Devtools> {
    let until = Instant::now() + WEBVIEW_START;
    loop {
        // the socket only comes once the WebView is made, retry till then
        match tokio::task::spawn_blocking(move || crate::devtools_ws::connect_webview(pid)).await? {
            Ok(d) => return Ok(d),
            Err(e) if Instant::now() < until => {
                tracing::debug!("webview devtools not there yet: {e}");
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            Err(e) => return Err(anyhow!("no devtools of the webview (pid {pid}): {e}")),
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
async fn open_webview(
    _host: Arc<dyn WebViewHost>,
    _hello: &Hello,
    _label: &str,
) -> Result<crate::devtools_ws::Devtools> {
    Err(anyhow!("a webview session only runs on android"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_per_user_and_label() {
        let paths = Paths {
            root: PathBuf::from("/data"),
        };
        let p = profile_dir(&paths, "bart", "primary");
        assert!(p.ends_with("profiles/bart/primary"));
    }

    #[test]
    fn bind_errors_say_what_to_do() {
        let addr: SocketAddr = "192.168.122.10:9443".parse().unwrap();
        let used = std::io::Error::from(std::io::ErrorKind::AddrInUse);
        assert!(
            bind_error(addr, used)
                .to_string()
                .contains("already running")
        );
        let foreign = std::io::Error::from(std::io::ErrorKind::AddrNotAvailable);
        assert!(
            bind_error(addr, foreign)
                .to_string()
                .contains("gateway.toml")
        );
    }

    const PW: &str = "correct horse battery";

    #[test]
    fn a_new_password_closes_what_is_open_with_the_old_one() {
        use crate::status::Claim;
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths { root: dir.path().to_path_buf() };
        let file = paths.users();
        let mut users = Users::default();
        users.set("bart", PW).unwrap();
        users.set("anna", PW).unwrap();
        users.save(&file).unwrap();
        let shared = Shared::new(paths, Config::default(), users.clone());
        shared.current_users();
        let open = |name: &str| match shared.status.claim(name, "primary", "10.0.0.1:5000".parse().unwrap(), 8) {
            Claim::Added(_, stop) => stop,
            other => panic!("not added: {other:?}"),
        };
        let (bart, anna) = (open("bart"), open("anna"));
        // a clock of the disk that is a bit coarse still sees two times
        std::thread::sleep(Duration::from_millis(20));
        users.set("bart", "an other long pass phrase").unwrap();
        users.save(&file).unwrap();
        shared.current_users();
        assert!(*bart.borrow(), "the old password is not good any more");
        assert!(!*anna.borrow(), "nothing changed for this one");
    }

    #[test]
    fn a_password_that_changed_during_the_sign_in_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths { root: dir.path().to_path_buf() };
        let file = paths.users();
        let mut users = Users::default();
        users.set("bart", PW).unwrap();
        users.save(&file).unwrap();
        let shared = Shared::new(paths, Config::default(), users.clone());
        let checked = shared.current_users().hash_of("bart").unwrap().to_owned();
        assert!(shared.same_password("bart", &checked));
        std::thread::sleep(Duration::from_millis(20));
        users.set("bart", "an other long pass phrase").unwrap();
        users.save(&file).unwrap();
        assert!(!shared.same_password("bart", &checked));
        std::thread::sleep(Duration::from_millis(20));
        users.remove("bart");
        users.save(&file).unwrap();
        assert!(!shared.same_password("bart", &checked));
        assert!(!shared.same_password("nobody", ""));
    }

    #[test]
    fn one_address_can_not_take_every_place() {
        let all = Arc::new(PerIp::default());
        let (a, b) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let mut places: Vec<_> = (0..MAX_PENDING_PER_IP).map(|_| PerIp::enter(&all, a).unwrap()).collect();
        assert!(PerIp::enter(&all, a).is_none());
        // the same address written as ipv6
        assert!(PerIp::enter(&all, "::ffff:10.0.0.1".parse().unwrap()).is_none());
        assert!(PerIp::enter(&all, b).is_some());
        places.pop();
        assert!(PerIp::enter(&all, a).is_some());
        drop(places);
        assert!(all.0.lock().unwrap().is_empty());
    }

    /// kopermail's client against this server over real TLS on localhost. No browser:
    /// the configured one does not exist, so a good sign-in ends in Failed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn handshake_end_to_end() {
        use session::Secret;
        use session::remote::{GatewayError, GatewayTarget, connect, probe};

        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        crate::tls::ensure_cert(&paths, &[]).unwrap();
        let fp = crate::tls::fingerprint(&paths).unwrap();
        let mut users = Users::default();
        users.set("bart", PW).unwrap();
        users.save(&paths.users()).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let cfg = Config {
            listen: format!("127.0.0.1:{port}"),
            browser: dir.path().join("no-browser").display().to_string(),
            tray: false,
            ..Config::default()
        };
        let shared = Shared::new(paths, cfg, users);
        let (stop_tx, stop_rx) = watch::channel(false);
        let server = tokio::spawn(serve(shared.clone(), stop_rx));
        for _ in 0..100 {
            if matches!(shared.status.snapshot().health, Health::Listening(_)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let target = |pass: &str, fp: &str| GatewayTarget {
            address: format!("127.0.0.1:{port}"),
            fingerprint: fp.to_owned(),
            user: "bart".into(),
            password: Secret::new(pass.to_owned()),
            client: String::new(),
            account: String::new(),
        };
        let start = session::START_URL;
        let err = |r: Result<_, GatewayError>| match r {
            Ok(_) => panic!("connected"),
            Err(e) => e,
        };

        // a other certificate: refused before the password is sent
        let e = err(connect(&target(PW, &"AB".repeat(32)), "primary", true, start).await);
        assert!(matches!(e, GatewayError::WrongCertificate(_)), "{e}");

        // only outlook and microsoft login pages
        let e = err(connect(&target(PW, &fp), "primary", true, "https://evil.example/").await);
        assert!(matches!(e, GatewayError::Refused(_)), "{e}");

        // right password, but no browser there: a clear reason comes back
        let e = err(connect(&target(PW, &fp), "primary", true, start).await);
        assert!(e.to_string().contains("browser did not start"), "{e}");
        // the reply goes out a moment before the server task gives the slot back
        for _ in 0..40 {
            let s = shared.status.snapshot();
            if s.conns.is_empty() && s.last_error.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(shared.status.count(), 0, "the slot is given back");
        assert!(shared.status.snapshot().last_error.is_some());

        // the test button: only the sign-in, no browser
        probe(&target(PW, &fp)).await.unwrap();
        assert_eq!(shared.status.count(), 0);

        // sign out: only the profile of this user and account goes, a big letter in the
        // label is the same account
        let profiles = dir.path().join("profiles");
        for p in ["bart/primary", "bart/work", "anna/primary"] {
            std::fs::create_dir_all(profiles.join(p)).unwrap();
        }
        session::remote::forget_on_gateway(&target(PW, &fp), "Primary")
            .await
            .unwrap();
        assert!(!profiles.join("bart/primary").exists());
        assert!(profiles.join("bart/work").exists());
        assert!(profiles.join("anna/primary").exists());
        assert!(
            session::remote::forget_on_gateway(&target(PW, &fp), "../anna/primary")
                .await
                .is_err()
        );

        // the statistics: read only, with the same sign-in
        let stats = session::remote::fetch_stats(&target(PW, &fp))
            .await
            .unwrap();
        assert!(stats.conns.is_empty());
        assert_eq!(stats.per_second.len(), session::remote::stats::SECONDS);
        assert_eq!(shared.status.count(), 0);
        let e = match session::remote::fetch_stats(&target("not the password", &fp)).await {
            Ok(_) => panic!("stats without the password"),
            Err(e) => e,
        };
        assert!(matches!(e, GatewayError::Denied), "{e}");
        let e = match session::remote::fetch_stats(&target(PW, &"AB".repeat(32))).await {
            Ok(_) => panic!("stats with a other certificate"),
            Err(e) => e,
        };
        assert!(matches!(e, GatewayError::WrongCertificate(_)), "{e}");

        // wrong passwords: denied, the 5th different one locks this user out
        // the wrong stats password above was the first one
        for i in 1..crate::lockout::MAX_FAILS {
            let wrong = format!("wrong password {i}");
            let e = err(connect(&target(&wrong, &fp), "primary", true, start).await);
            assert!(matches!(e, GatewayError::Denied), "{e}");
        }
        let e = err(connect(&target(PW, &fp), "primary", true, start).await);
        assert!(matches!(e, GatewayError::Locked(15)), "{e}");

        stop_tx.send(true).unwrap();
        server.await.unwrap().unwrap();
    }
}
