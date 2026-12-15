// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The link between the window app and the terminal version: when the app runs, the
//! tui uses the sessions of the app in stead of starting a second one. A second
//! browser on the same profile or a second connection to the gateway for the same
//! account does not work, one session per account is the rule.
//!
//! A unix socket in a folder only the user can open, and the other side must be the
//! same user (peer credentials). On windows a named pipe only the user can open
//! (link_win.rs). One question per connection: a line of json in, a line of json out.

use std::collections::HashMap;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use session::{FetchRequest, SessionHandle};

use crate::api::MailApi;

/// a answer bigger then this is refused: a mail with big attachments still fits
const MAX_LINE: u64 = 96 * 1024 * 1024;
/// a question to the app: a mail to send with 35 MB attachments (as base64) still fits
const MAX_ASK: u64 = 64 * 1024 * 1024;
/// questions answered at the same time, more wait for their turn
const MAX_AT_ONCE: usize = 8;
/// the question must be in within this time, a connection that says nothing is closed
const ASK_LIMIT: Duration = Duration::from_secs(30);
/// longer then the session itself waits on the server, so its own error comes first
const ANSWER_LIMIT: Duration = Duration::from_secs(180);
/// the app is there or not: a local socket answers at once
const CONNECT_LIMIT: Duration = Duration::from_secs(2);
const MAX_ACCOUNT_ID: usize = 128;

/// The session of a account as the app has it on the moment.
#[derive(Clone)]
pub struct Linked {
    pub handle: SessionHandle,
    /// signed in and ready for requests
    pub ready: bool,
    /// the state in words, for the status line of the tui
    pub state: String,
}

/// Account id to its session, kept up to date by the app.
pub type Registry = Arc<RwLock<HashMap<String, Linked>>>;

#[derive(Serialize, Deserialize)]
enum Ask {
    State { account: String },
    GetJson { account: String, path: String },
    Request { account: String, req: FetchRequest },
    FetchStatus { account: String, req: FetchRequest },
    Raw { account: String, req: FetchRequest },
}

impl Ask {
    fn account(&self) -> &str {
        match self {
            Ask::State { account }
            | Ask::GetJson { account, .. }
            | Ask::Request { account, .. }
            | Ask::FetchStatus { account, .. }
            | Ask::Raw { account, .. } => account,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum Answer {
    State {
        ready: bool,
        personal: bool,
        state: String,
    },
    Json(Value),
    MaybeJson(Option<Value>),
    Status(u16, String),
    Text(String),
    /// the app has no session for this account
    NoAccount,
    Err(String),
}

/// The folder of the socket: the runtime dir of the user (only the user, gone at
/// logout), else a folder of our own in the temp dir.
#[cfg(unix)]
fn socket_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
    {
        Some(d) => d.join("kopermail"),
        None => std::env::temp_dir().join(format!("kopermail-{}", user_name())),
    }
}

#[cfg(unix)]
fn user_name() -> String {
    std::env::var("USER")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect()
}

#[cfg(unix)]
pub fn socket_path() -> PathBuf {
    socket_dir().join("link.sock")
}

/// The folder made (or checked) so only we can open it: ours and mode 0700. A folder
/// of someone else with that name is never used.
#[cfg(unix)]
fn own_dir() -> Result<(PathBuf, u32)> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    let dir = socket_dir();
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&dir)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e).context("cannot make the folder of the link");
    }
    let meta = std::fs::symlink_metadata(&dir).context("the folder of the link is gone")?;
    if !meta.is_dir() {
        bail!("{} is no folder", dir.display());
    }
    // ours? compared with who we run as, nothing is written in it before this check
    // SAFETY: geteuid only reads the user id of this process, it can not fail
    let me = unsafe { libc::geteuid() };
    if meta.uid() != me || meta.mode() & 0o077 != 0 {
        bail!("{} is not only ours, the link is not used", dir.display());
    }
    Ok((dir, me))
}

// ---- the side of the app ----

/// Serves the sessions in `registry` until the task is stopped. When a other copy of
/// the app serves already, this one does not (the tui then uses the other).
#[cfg(unix)]
pub async fn serve(registry: Registry) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let (_, me) = own_dir()?;
    let path = socket_path();
    if tokio::net::UnixStream::connect(&path).await.is_ok() {
        tracing::info!("link: an other copy of the app serves already");
        return Ok(());
    }
    // a socket of a app that ended
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path).context("cannot open the link socket")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    tracing::info!("link: the terminal version can use the sessions of this app");
    let at_once = Arc::new(tokio::sync::Semaphore::new(MAX_AT_ONCE));
    loop {
        // wait for a free place first, so endless connections can not pile up work
        let Ok(permit) = at_once.clone().acquire_owned().await else {
            return Ok(());
        };
        let (stream, _) = match listener.accept().await {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!("link: accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        // the folder is ours already, the peer is checked anyway
        match stream.peer_cred() {
            Ok(c) if c.uid() == me => {}
            _ => {
                tracing::warn!("link: a connection of a other user is refused");
                continue;
            }
        }
        let registry = registry.clone();
        tokio::spawn(async move {
            // a bit longer as the tui waits, so its own timeout comes first
            let limit = ANSWER_LIMIT + Duration::from_secs(10);
            match tokio::time::timeout(limit, answer_one(stream, &registry)).await {
                Ok(Err(e)) => tracing::debug!("link: {e:#}"),
                Err(_) => tracing::debug!("link: no answer in time, closed"),
                Ok(Ok(())) => {}
            }
            drop(permit);
        });
    }
}

/// Serves the sessions in `registry` until the task is stopped, see the unix one.
#[cfg(windows)]
pub async fn serve(registry: Registry) -> Result<()> {
    use crate::link_win;
    let sid = link_win::my_sid().context("cannot read who we run as")?;
    serve_pipe(link_win::pipe_name(&sid), sid, registry).await
}

#[cfg(windows)]
async fn serve_pipe(name: String, sid: String, registry: Registry) -> Result<()> {
    use crate::link_win;
    use tokio::io::AsyncReadExt as _;
    let mut place = match link_win::create(&name, &sid, true) {
        Ok(p) => p,
        Err(e) => {
            // the name is taken. By us: fine, the tui uses that one. By a other user:
            // the tui sees that too and does not use it
            let other = tokio::time::timeout(CONNECT_LIMIT, link_win::connect(&name, &sid)).await;
            if matches!(other, Ok(Ok(_))) {
                tracing::info!("link: an other copy of the app serves already");
                return Ok(());
            }
            return Err(e).context("cannot open the link pipe");
        }
    };
    tracing::info!("link: the terminal version can use the sessions of this app");
    let at_once = Arc::new(tokio::sync::Semaphore::new(MAX_AT_ONCE));
    loop {
        let Ok(permit) = at_once.clone().acquire_owned().await else {
            return Ok(());
        };
        // windows itself checked the user (the rule on the pipe)
        let next = match place.connect().await {
            Ok(()) => link_win::create(&name, &sid, false),
            Err(e) => Err(e),
        };
        let mut stream = match next {
            Ok(next) => std::mem::replace(&mut place, next),
            Err(e) => {
                // this place is used again, so the name never goes away
                tracing::debug!("link: no new place on the pipe: {e}");
                let _ = place.disconnect();
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let registry = registry.clone();
        tokio::spawn(async move {
            let limit = ANSWER_LIMIT + Duration::from_secs(10);
            match tokio::time::timeout(limit, answer_one(&mut stream, &registry)).await {
                Ok(Err(e)) => tracing::debug!("link: {e:#}"),
                Err(_) => tracing::debug!("link: no answer in time, closed"),
                // a pipe that closes can lose what is not read yet, so wait until the
                // other side has it and closes
                Ok(Ok(())) => {
                    let _ = tokio::time::timeout(ASK_LIMIT, stream.read(&mut [0u8; 1])).await;
                }
            }
            drop(permit);
        });
    }
}

#[cfg(not(any(unix, windows)))]
pub async fn serve(_registry: Registry) -> Result<()> {
    Ok(())
}

async fn answer_one(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite,
    registry: &Registry,
) -> Result<()> {
    use tokio::io::AsyncWriteExt as _;
    let (read, mut write) = tokio::io::split(stream);
    let line = tokio::time::timeout(ASK_LIMIT, read_line(read, MAX_ASK))
        .await
        .context("the question did not come in time")??;
    let answer = match serde_json::from_str::<Ask>(&line) {
        Ok(ask) => handle(ask, registry).await,
        Err(e) => Answer::Err(format!("not understood: {e}")),
    };
    let mut out = serde_json::to_vec(&answer)?;
    out.push(b'\n');
    write.write_all(&out).await?;
    write.shutdown().await?;
    Ok(())
}

async fn handle(ask: Ask, registry: &Registry) -> Answer {
    let account = ask.account();
    if account.is_empty() || account.len() > MAX_ACCOUNT_ID {
        return Answer::Err("bad account id".into());
    }
    let linked = registry
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(account)
        .cloned();
    let Some(l) = linked else {
        return Answer::NoAccount;
    };
    let h = &l.handle;
    let done = |r: Result<Answer>| r.unwrap_or_else(|e| Answer::Err(format!("{e:#}")));
    match ask {
        Ask::State { .. } => Answer::State {
            ready: l.ready,
            personal: h.is_personal(),
            state: l.state,
        },
        _ if !l.ready => Answer::Err(format!("the app is not signed in yet: {}", l.state)),
        Ask::GetJson { path, .. } => done(h.get_json(&path).await.map(Answer::Json)),
        Ask::Request { req, .. } => done(h.request(req).await.map(Answer::MaybeJson)),
        Ask::FetchStatus { req, .. } => done(
            MailApi::fetch_status(h, req)
                .await
                .map(|(s, b)| Answer::Status(s, b)),
        ),
        Ask::Raw { req, .. } => done(MailApi::raw(h, req).await.map(Answer::Text)),
    }
}

async fn read_line(read: impl tokio::io::AsyncRead + Unpin, max: u64) -> Result<String> {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _};
    let mut line = String::new();
    let n = tokio::io::BufReader::new(read.take(max))
        .read_line(&mut line)
        .await?;
    if n == 0 {
        bail!("the other side closed");
    }
    if !line.ends_with('\n') {
        bail!("the line is too long or cut off");
    }
    Ok(line)
}

// ---- the side of the tui ----

/// The session of a account in the running app.
#[derive(Clone)]
pub struct LinkApi {
    account: String,
    personal: bool,
}

/// What the app says about a account.
pub struct AppState {
    pub ready: bool,
    pub state: String,
}

impl LinkApi {
    /// The app and its session of this account; None when the app does not run or
    /// has no such account (then the tui starts its own).
    pub async fn find(account: &str) -> Option<(LinkApi, AppState)> {
        let api = LinkApi {
            account: account.to_owned(),
            personal: false,
        };
        let state = api.state().await.ok()??;
        let api = LinkApi {
            personal: state.1,
            ..api
        };
        Some((api, state.0))
    }

    /// How the session of the app is on the moment, None: the app dropped the account.
    pub async fn state(&self) -> Result<Option<(AppState, bool)>> {
        match self
            .ask(Ask::State {
                account: self.account.clone(),
            })
            .await?
        {
            Answer::State {
                ready,
                personal,
                state,
            } => Ok(Some((AppState { ready, state }, personal))),
            Answer::NoAccount => Ok(None),
            other => Err(unexpected(other)),
        }
    }

    #[cfg(unix)]
    async fn ask(&self, ask: Ask) -> Result<Answer> {
        let (_, _) = own_dir()?;
        let stream = tokio::time::timeout(
            CONNECT_LIMIT,
            tokio::net::UnixStream::connect(socket_path()),
        )
        .await
        .context("the app does not answer")?
        .context("the app does not run")?;
        ask_on(stream, &ask).await
    }

    #[cfg(windows)]
    async fn ask(&self, ask: Ask) -> Result<Answer> {
        use crate::link_win;
        let sid = link_win::my_sid().context("cannot read who we run as")?;
        let name = link_win::pipe_name(&sid);
        let stream = tokio::time::timeout(CONNECT_LIMIT, link_win::connect(&name, &sid))
            .await
            .context("the app does not answer")?
            .context("the app does not run")?;
        ask_on(stream, &ask).await
    }

    #[cfg(not(any(unix, windows)))]
    async fn ask(&self, _ask: Ask) -> Result<Answer> {
        bail!("there is no link to the app on this system")
    }
}

/// One question on a open connection, and its answer.
async fn ask_on(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite,
    ask: &Ask,
) -> Result<Answer> {
    use tokio::io::AsyncWriteExt as _;
    let (read, mut write) = tokio::io::split(stream);
    let mut line = serde_json::to_vec(ask)?;
    line.push(b'\n');
    write.write_all(&line).await?;
    write.flush().await?;
    let answer = tokio::time::timeout(ANSWER_LIMIT, read_line(read, MAX_LINE))
        .await
        .context("the app did not answer in time")??;
    serde_json::from_str(&answer).context("the answer of the app is not understood")
}

fn unexpected(a: Answer) -> anyhow::Error {
    match a {
        Answer::Err(e) => anyhow::anyhow!(e),
        Answer::NoAccount => anyhow::anyhow!("the app has this account not open any more"),
        _ => anyhow::anyhow!("the app gave a other answer then asked"),
    }
}

impl MailApi for LinkApi {
    fn get_json(&self, path: &str) -> impl Future<Output = Result<Value>> + Send {
        let ask = Ask::GetJson {
            account: self.account.clone(),
            path: path.to_owned(),
        };
        async move {
            match self.ask(ask).await? {
                Answer::Json(v) => Ok(v),
                other => Err(unexpected(other)),
            }
        }
    }

    fn request(&self, req: FetchRequest) -> impl Future<Output = Result<Option<Value>>> + Send {
        let ask = Ask::Request {
            account: self.account.clone(),
            req,
        };
        async move {
            match self.ask(ask).await? {
                Answer::MaybeJson(v) => Ok(v),
                other => Err(unexpected(other)),
            }
        }
    }

    fn personal(&self) -> bool {
        self.personal
    }

    fn fetch_status(
        &self,
        req: FetchRequest,
    ) -> impl Future<Output = Result<(u16, String)>> + Send {
        let ask = Ask::FetchStatus {
            account: self.account.clone(),
            req,
        };
        async move {
            match self.ask(ask).await? {
                Answer::Status(s, b) => Ok((s, b)),
                other => Err(unexpected(other)),
            }
        }
    }

    fn raw(&self, req: FetchRequest) -> impl Future<Output = Result<String>> + Send {
        let ask = Ask::Raw {
            account: self.account.clone(),
            req,
        };
        async move {
            match self.ask(ask).await? {
                Answer::Text(t) => Ok(t),
                other => Err(unexpected(other)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_goes_over_as_one_line_and_back() {
        let ask = Ask::Request {
            account: "primary".into(),
            req: FetchRequest::get("/api/v2.0/me/mailfolders"),
        };
        let line = serde_json::to_string(&ask).unwrap();
        assert!(!line.contains('\n'));
        let back: Ask = serde_json::from_str(&line).unwrap();
        assert_eq!(back.account(), "primary");
    }

    #[tokio::test]
    async fn a_unknown_account_gets_no_session() {
        let reg: Registry = Arc::default();
        let a = handle(
            Ask::State {
                account: "nobody".into(),
            },
            &reg,
        )
        .await;
        assert!(matches!(a, Answer::NoAccount));
        let a = handle(
            Ask::State {
                account: String::new(),
            },
            &reg,
        )
        .await;
        assert!(matches!(a, Answer::Err(_)));
    }

    #[tokio::test]
    async fn a_question_gets_its_answer_over_a_connection() {
        let (app, tui) = tokio::io::duplex(64);
        let reg: Registry = Arc::default();
        let ask = Ask::State {
            account: "nobody".into(),
        };
        let (done, answer) = tokio::join!(answer_one(app, &reg), ask_on(tui, &ask));
        done.unwrap();
        assert!(matches!(answer.unwrap(), Answer::NoAccount));
    }

    /// more questions then places, so the wait for a free one is in it too
    #[cfg(windows)]
    #[tokio::test]
    async fn questions_go_over_the_pipe() {
        use crate::link_win;
        let sid = link_win::my_sid().unwrap();
        let name = format!(r"\\.\pipe\kopermail-test-serve-{}", std::process::id());
        let app = tokio::spawn(serve_pipe(name.clone(), sid.clone(), Registry::default()));
        tokio::time::sleep(Duration::from_millis(200)).await;
        let asks = (0..MAX_AT_ONCE * 3).map(|_| async {
            let stream = link_win::connect(&name, &sid).await.unwrap();
            let ask = Ask::State {
                account: "nobody".into(),
            };
            ask_on(stream, &ask).await.unwrap()
        });
        for a in futures_util::future::join_all(asks).await {
            assert!(matches!(a, Answer::NoAccount));
        }
        app.abort();
    }

    #[tokio::test]
    async fn a_question_over_the_limit_is_refused() {
        let long = format!("{}\n", "x".repeat(100));
        assert!(read_line(long.as_bytes(), 50).await.is_err());
        assert_eq!(read_line(long.as_bytes(), 200).await.unwrap().len(), 101);
        const { assert!(MAX_ASK < MAX_LINE) };
    }
}
