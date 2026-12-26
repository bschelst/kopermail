// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! kopermail-gateway in the android app. The java class `org.kopermail.gateway.Native`
//! calls these functions, the app gives a host object that keeps the WebViews (one
//! process per session) and answers `open`, `closed` and `forget`.
//!
//! Every function gives a String back: empty or the answer when it went well,
//! "error: ..." when not. A panic never crosses into java, it becomes a error too.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gateway::config::{Config, Paths};
use gateway::server::{Shared, WebViewHost};
use gateway::status::Health;
use gateway::users::Users;
use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::jstring;
use jni::JavaVM;
use tokio::sync::watch;

/// the app has this many session processes (:s1 .. :s5), the same as the most gateways
/// kopermail can use
pub const MAX_SESSIONS: usize = 5;
/// how long the sessions get to close when the app stops the gateway
const STOP_WAIT: Duration = Duration::from_secs(10);
/// a listener is there in a moment, longer means that something is wrong
const START_WAIT: Duration = Duration::from_secs(10);
/// what still runs after the server stopped gets this long, then it is cut off
const RUNTIME_WAIT: Duration = Duration::from_secs(1);

struct Running {
    rt: tokio::runtime::Runtime,
    shutdown: watch::Sender<bool>,
    shared: Arc<Shared>,
    /// the serve task, finished when the gateway ended by itself
    server: tokio::task::JoinHandle<()>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
static LOGGING: std::sync::Once = std::sync::Once::new();

/// The host object of the app, called from a blocking thread of the runtime.
struct JavaHost {
    vm: JavaVM,
    host: GlobalRef,
}

impl JavaHost {
    /// Attach this thread for one call; dropping the guard frees the local refs again.
    fn call(&self, run: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<i32>) -> Result<i32> {
        let mut env = self.vm.attach_current_thread().context("no java thread")?;
        match run(&mut env) {
            Ok(v) => Ok(v),
            Err(e) => {
                // a java exception must be cleared, else the next call fails too
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_describe();
                    let _ = env.exception_clear();
                }
                Err(anyhow!("the app said no: {e}"))
            }
        }
    }
}

impl WebViewHost for JavaHost {
    fn open(&self, user: &str, label: &str, window: bool, start: &str, name: &str) -> Result<u32> {
        let pid = self.call(|env| {
            let (u, l, s) = (env.new_string(user)?, env.new_string(label)?, env.new_string(start)?);
            // only to show on the phone, the slots stay on user/label
            let n = env.new_string(name)?;
            env.call_method(
                self.host.as_obj(),
                "open",
                "(Ljava/lang/String;Ljava/lang/String;ZLjava/lang/String;Ljava/lang/String;)I",
                &[
                    JValue::Object(&u),
                    JValue::Object(&l),
                    JValue::Bool(u8::from(window)),
                    JValue::Object(&s),
                    JValue::Object(&n),
                ],
            )?
            .i()
        })?;
        pid_or_why(pid)
    }

    fn closed(&self, user: &str, label: &str) {
        let done = self.call(|env| {
            let (u, l) = (env.new_string(user)?, env.new_string(label)?);
            env.call_method(
                self.host.as_obj(),
                "closed",
                "(Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&u), JValue::Object(&l)],
            )?;
            Ok(0)
        });
        if let Err(e) = done {
            tracing::warn!("the app did not get the close of a session: {e:#}");
        }
    }

    fn forget(&self, user: &str, label: &str) -> Result<()> {
        let answer = self.call(|env| {
            let (u, l) = (env.new_string(user)?, env.new_string(label)?);
            env.call_method(
                self.host.as_obj(),
                "forget",
                "(Ljava/lang/String;Ljava/lang/String;)I",
                &[JValue::Object(&u), JValue::Object(&l)],
            )?
            .i()
        })?;
        wiped_or_why(answer)
    }
}

/// What SessionHost.open answers when the user disconnected the account on the phone.
const BLOCKED: i32 = -2;

/// The answer of the app: a pid, or why there is no session (kopermail shows the text).
fn pid_or_why(pid: i32) -> Result<u32> {
    if pid == BLOCKED {
        bail!("this account was disconnected on the phone, tap Allow again in the gateway app");
    }
    // other below 1: no free session process, or the WebView did not come
    u32::try_from(pid)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| anyhow!("all {MAX_SESSIONS} sessions of the app are in use"))
}

/// 0 of SessionHost.forget: the sign-in is gone. All else means not (yet).
fn wiped_or_why(answer: i32) -> Result<()> {
    if answer != 0 {
        bail!("the phone did not wipe the sign-in, try again in a minute");
    }
    Ok(())
}

fn running() -> std::sync::MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

fn paths(dir: &str) -> Result<Paths> {
    if dir.is_empty() {
        bail!("no data folder");
    }
    Paths::new(Some(PathBuf::from(dir)))
}

fn start(dir: &str, listen: &str, host: Arc<dyn WebViewHost>) -> Result<String> {
    let mut slot = running();
    // the server can have ended by itself: then this start is a real one
    if slot.as_ref().is_some_and(|r| r.server.is_finished())
        && let Some(old) = slot.take()
    {
        old.rt.shutdown_background();
    }
    if slot.is_some() {
        return Ok(String::new());
    }
    let paths = paths(dir)?;
    LOGGING.call_once(|| {
        // the log files in the app folder, the same as on a desktop
        if let Err(e) = gateway::logging::init(&paths.logs(), false) {
            eprintln!("gateway log not started: {e:#}");
        }
    });
    if listen.is_empty() || listen.len() > 64 {
        bail!("not an address to listen on");
    }
    let mut cfg = Config::load(&paths.config())?;
    // a phone serves kopermail on a pc: always on the network, never a tray
    cfg.listen = listen.to_owned();
    cfg.allow_remote = Some(true);
    cfg.tray = false;
    cfg.max_connections = cfg.max_connections.clamp(1, MAX_SESSIONS);
    cfg.validate()?;
    cfg.check_bind(&paths.config())?;
    // not saved: the app keeps the address itself and gives it each start, and the
    // overrides above (remote on, no tray) belong to this run only, not on the disk
    let users = Users::load(&paths.users())?;
    if users.list.is_empty() {
        bail!("add a user first, kopermail signs in with it");
    }
    gateway::tls::ensure_cert(&paths, &[])?;

    let shared = Shared::with_host(paths, cfg, users, Some(host));
    // two workers are plenty: copying bytes and a few handshakes
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("gateway")
        .enable_all()
        .build()?;
    let (shutdown, shutdown_rx) = watch::channel(false);
    let server = shared.clone();
    let server = rt.spawn(async move {
        if let Err(e) = gateway::server::serve(server, shutdown_rx).await {
            tracing::error!("gateway stopped: {e:#}");
        }
    });
    // only running when it listens. Before, a port that was taken gave "running" too, and
    // a second start did nothing
    if let Err(e) = rt.block_on(listening(&shared.status)) {
        rt.shutdown_background();
        return Err(e);
    }
    *slot = Some(Running { rt, shutdown, shared, server });
    Ok(String::new())
}

/// Wait till the server listens, or the reason why it does not.
async fn listening(status: &gateway::status::Status) -> Result<()> {
    let mut changes = status.subscribe();
    let wait = async {
        loop {
            changes.borrow_and_update();
            match status.snapshot().health {
                Health::Listening(_) => return Ok(()),
                Health::Error(e) => bail!("{e}"),
                Health::Starting => changes.changed().await?,
            }
        }
    };
    tokio::time::timeout(START_WAIT, wait)
        .await
        .map_err(|_| anyhow!("the gateway did not start in time"))?
}

fn stop() -> Result<String> {
    let Some(r) = running().take() else {
        return Ok(String::new());
    };
    let _ = r.shutdown.send(true);
    // serve closes every session itself and saves the traffic after that, so wait for it.
    // The runtime goes only then: shutting it down first cut that off half way
    let done = r.rt.block_on(async { tokio::time::timeout(STOP_WAIT, r.server).await });
    if done.is_err() {
        tracing::warn!("the gateway did not stop in {} s, cut off", STOP_WAIT.as_secs());
    }
    r.rt.shutdown_timeout(RUNTIME_WAIT);
    Ok(String::new())
}

fn stats() -> Result<String> {
    let slot = running();
    let Some(r) = slot.as_ref() else {
        return Ok(serde_json::json!({ "running": false }).to_string());
    };
    let snap = r.shared.status.snapshot();
    let health = match &snap.health {
        Health::Starting => "starting".to_owned(),
        Health::Listening(a) => format!("listening on {a}"),
        Health::Error(e) => format!("error: {e}"),
    };
    let traffic = r.shared.traffic.snapshot(gateway::traffic::unix_now());
    Ok(serde_json::json!({
        "running": true,
        "paused": r.shared.paused.load(std::sync::atomic::Ordering::Relaxed),
        "health": health,
        "last_error": snap.last_error,
        "traffic": traffic,
    })
    .to_string())
}

/// Pause or resume the traffic: the connections of kopermail stay, its commands get a
/// error answer meanwhile. Nothing to do when the gateway does not run, the app gives
/// the pause again after each start.
fn pause(on: bool) -> Result<String> {
    if let Some(r) = running().as_ref() {
        let was = r.shared.paused.swap(on, std::sync::atomic::Ordering::Relaxed);
        if was != on {
            tracing::info!("traffic {}", if on { "paused" } else { "resumed" });
        }
    }
    Ok(String::new())
}

/// The account as the statistics name it: "acct-" and 8 hex digits, nothing else.
fn is_pseudo(account: &str) -> bool {
    account
        .strip_prefix("acct-")
        .is_some_and(|h| h.len() == 8 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// One session for its detail screen: the open connections of it and its bytes per
/// second. The names come from the screen, so they are checked like any input.
fn session(user: &str, account: &str) -> Result<String> {
    if user.is_empty() || user.len() > 256 || !is_pseudo(account) {
        bail!("not a session");
    }
    let slot = running();
    let Some(r) = slot.as_ref() else {
        return Ok(serde_json::json!({ "running": false }).to_string());
    };
    let (conns, per_second) = r.shared.traffic.session(user, account);
    Ok(serde_json::json!({
        "running": true,
        "now": gateway::traffic::unix_now(),
        "conns": conns,
        "per_second": per_second,
    })
    .to_string())
}

fn fingerprint(dir: &str) -> Result<String> {
    let paths = paths(dir)?;
    gateway::tls::ensure_cert(&paths, &[])?;
    gateway::tls::fingerprint(&paths)
}

fn users(dir: &str) -> Result<String> {
    let list = Users::load(&paths(dir)?.users())?;
    let names: Vec<&str> = list.list.iter().map(|u| u.name.as_str()).collect();
    Ok(serde_json::to_string(&names)?)
}

/// Add a user or give it a new password. A running gateway sees it at the next sign-in.
fn set_user(dir: &str, name: &str, pass: &str) -> Result<String> {
    let path = paths(dir)?.users();
    let mut list = Users::load(&path)?;
    list.set(name, pass)?;
    list.save(&path)?;
    Ok(String::new())
}

fn remove_user(dir: &str, name: &str) -> Result<String> {
    let path = paths(dir)?.users();
    let mut list = Users::load(&path)?;
    if !list.remove(name) {
        bail!("there is no user {name}");
    }
    list.save(&path)?;
    Ok(String::new())
}

// ---- the jni side: strings in and out, never a panic over the border ----

fn text(env: &mut JNIEnv, s: &JString) -> Result<String> {
    if s.is_null() {
        return Ok(String::new());
    }
    Ok(env.get_string(s).context("not a valid string")?.into())
}

/// Run `work`, give its answer or "error: ..." to java.
fn answer(env: &mut JNIEnv, work: impl FnOnce(&mut JNIEnv) -> Result<String>) -> jstring {
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(env)));
    let text = match out {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => format!("error: {e:#}"),
        Err(_) => "error: the gateway crashed on this call".to_owned(),
    };
    env.new_string(text).map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_start<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    dir: JString<'l>,
    listen: JString<'l>,
    host: JObject<'l>,
) -> jstring {
    answer(&mut env, |env| {
        if host.is_null() {
            bail!("no host for the sessions");
        }
        let (dir, listen) = (text(env, &dir)?, text(env, &listen)?);
        let host = Arc::new(JavaHost { vm: env.get_java_vm()?, host: env.new_global_ref(&host)? });
        start(&dir, &listen, host)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_stop<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    answer(&mut env, |_| stop())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_stats<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    answer(&mut env, |_| stats())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_pause<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    on: jni::sys::jboolean,
) -> jstring {
    answer(&mut env, |_| pause(on != 0))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_session<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: JString<'l>,
    account: JString<'l>,
) -> jstring {
    answer(&mut env, |env| session(&text(env, &user)?, &text(env, &account)?))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_fingerprint<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    dir: JString<'l>,
) -> jstring {
    answer(&mut env, |env| fingerprint(&text(env, &dir)?))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_users<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    dir: JString<'l>,
) -> jstring {
    answer(&mut env, |env| users(&text(env, &dir)?))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_setUser<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    dir: JString<'l>,
    name: JString<'l>,
    pass: JString<'l>,
) -> jstring {
    answer(&mut env, |env| {
        set_user(&text(env, &dir)?, &text(env, &name)?, &text(env, &pass)?)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kopermail_gateway_Native_removeUser<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    dir: JString<'l>,
    name: JString<'l>,
) -> jstring {
    answer(&mut env, |env| remove_user(&text(env, &dir)?, &text(env, &name)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_and_certificate_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str().unwrap();
        assert_eq!(users(d).unwrap(), "[]");
        set_user(d, "phone", "a long enough pass phrase 1").unwrap();
        assert_eq!(users(d).unwrap(), r#"["phone"]"#);
        assert!(set_user(d, "bad name!", "a long enough pass phrase 1").is_err());
        let fp = fingerprint(d).unwrap();
        // the same certificate the second time
        assert_eq!(fingerprint(d).unwrap(), fp);
        remove_user(d, "phone").unwrap();
        assert!(remove_user(d, "phone").is_err());
        assert!(paths("").is_err());
    }

    #[test]
    fn the_answer_of_the_app_becomes_a_pid_or_a_reason() {
        assert_eq!(pid_or_why(1234).unwrap(), 1234);
        assert!(pid_or_why(BLOCKED).unwrap_err().to_string().contains("disconnected on the phone"));
        assert!(pid_or_why(-1).unwrap_err().to_string().contains("in use"));
        assert!(pid_or_why(0).is_err());
    }

    #[test]
    fn only_a_zero_means_the_sign_in_is_gone() {
        assert!(wiped_or_why(0).is_ok());
        assert!(wiped_or_why(1).is_err());
        assert!(wiped_or_why(-1).is_err());
    }

    struct NoApp;

    impl WebViewHost for NoApp {
        fn open(&self, _: &str, _: &str, _: bool, _: &str, _: &str) -> Result<u32> {
            bail!("no app here")
        }
        fn closed(&self, _: &str, _: &str) {}
        fn forget(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_port_that_is_taken_is_an_error_and_a_later_start_works() {
        let _alone = ONE_GATEWAY.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str().unwrap();
        set_user(d, "phone", "a long enough pass phrase 1").unwrap();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let listen = taken.local_addr().unwrap().to_string();
        assert!(start(d, &listen, Arc::new(NoApp)).is_err());
        assert!(running().is_none(), "a failed start may not count as running");
        drop(taken);
        start(d, &listen, Arc::new(NoApp)).unwrap();
        assert!(stats().unwrap().contains("listening on"));
        stop().unwrap();
        assert!(running().is_none());
        // the port is free again right after the stop
        assert!(std::net::TcpListener::bind(&listen).is_ok());
    }

    /// for the tests that look at the one gateway of the process
    static ONE_GATEWAY: Mutex<()> = Mutex::new(());

    #[test]
    fn stats_when_not_running() {
        let _alone = ONE_GATEWAY.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(stats().unwrap(), r#"{"running":false}"#);
        // a pause without a gateway is no error, the app gives it again after the start
        assert_eq!(pause(true).unwrap(), "");
    }

    #[test]
    fn a_session_is_asked_with_its_pseudonym_only() {
        let _alone = ONE_GATEWAY.lock().unwrap_or_else(|e| e.into_inner());
        assert!(is_pseudo("acct-0ef61614"));
        for bad in ["", "acct-", "acct-0ef6161", "acct-0ef616145", "acct-0EF61614", "work", "acct-0ef6161g"] {
            assert!(!is_pseudo(bad), "{bad}");
            assert!(session("anna", bad).is_err(), "{bad}");
        }
        assert!(session("", "acct-0ef61614").is_err());
        assert_eq!(session("anna", "acct-0ef61614").unwrap(), r#"{"running":false}"#);
    }
}
