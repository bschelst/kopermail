// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Google sign-in for gmail over imap and smtp. The user makes an own "Desktop app"
//! OAuth client in the Google Cloud console, we ship no client id. The flow is the one
//! for installed apps: the system browser, a redirect to a one-shot listener on
//! 127.0.0.1 with a random port, PKCE (S256) and a state check. Only the refresh token
//! is kept (in the keyring, by the app), access tokens live in memory.

use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use rand::RngCore as _;
use sha2::Digest as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

pub use crate::token::{TokenSource, Tokens, exchange};

pub const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
/// imap, pop and smtp of gmail need the whole mail scope
pub const SCOPE: &str = "https://mail.google.com/";
/// env names, they win over nothing in the settings
pub const ENV_CLIENT_ID: &str = "KOPERMAIL_GOOGLE_CLIENT_ID";
pub const ENV_CLIENT_SECRET: &str = "KOPERMAIL_GOOGLE_CLIENT_SECRET";

/// how long the browser has for the sign-in
const SIGN_IN_WAIT: Duration = Duration::from_secs(300);
/// one browser request to the listener: its head, in time, or it is dropped
const REQUEST_WAIT: Duration = Duration::from_secs(10);
const MAX_REQUEST: usize = 8 * 1024;
/// a request that is no answer for us (favicon, a scanner), more than this stops it
const MAX_STRAY: usize = 20;

/// The OAuth client of the user. The secret of a desktop client is no real secret for
/// google (it is optional), we still keep it in the keyring and send it when set.
#[derive(Clone, PartialEq, Eq)]
pub struct GoogleClient {
    pub id: String,
    pub secret: Option<String>,
}

impl std::fmt::Debug for GoogleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GoogleClient({}, secret: ***)", self.id)
    }
}

/// A client id as google makes them: `<digits>-<letters>.apps.googleusercontent.com`.
pub fn valid_client_id(id: &str) -> bool {
    id.len() <= 200
        && id.ends_with(".apps.googleusercontent.com")
        && id.len() > ".apps.googleusercontent.com".len()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
}

/// printable ascii, nothing that can break a form or a header
pub fn valid_secret(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_graphic())
}

impl GoogleClient {
    /// From what the settings say, or the env when the settings have none. None when
    /// there is no usable client id (then there is no google sign-in, only app passwords).
    pub fn find(settings_id: &str, keyring_secret: Option<String>) -> Option<Self> {
        let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_owned());
        let id = Some(settings_id.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| env(ENV_CLIENT_ID))?;
        if !valid_client_id(&id) {
            tracing::warn!("google client id looks wrong, no google sign-in");
            return None;
        }
        let secret = keyring_secret
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| env(ENV_CLIENT_SECRET))
            .filter(|s| valid_secret(s));
        Some(Self { id, secret })
    }
}

/// The PKCE pair (RFC 7636): 32 random bytes as verifier, its sha-256 as challenge.
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn new() -> Self {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        Self::from_verifier(B64.encode(bytes))
    }

    pub fn from_verifier(verifier: String) -> Self {
        let challenge = B64.encode(sha2::Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

/// a random state, the browser answer has to bring it back
pub fn new_state() -> String {
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    B64.encode(bytes)
}

/// The address the browser goes to.
pub fn auth_url(
    client: &GoogleClient,
    redirect: &str,
    pkce: &Pkce,
    state: &str,
    login_hint: Option<&str>,
) -> Result<String> {
    let mut params = vec![
        ("client_id", client.id.as_str()),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("code_challenge", pkce.challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", state),
    ];
    if let Some(h) = login_hint.filter(|h| h.contains('@') && h.len() <= 254) {
        params.push(("login_hint", h));
    }
    Ok(url::Url::parse_with_params(AUTH_URL, &params)
        .context("the sign-in address could not be made")?
        .into())
}

/// What one request on the listener was.
#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    /// the code, the state was ours
    Code(String),
    /// google (or the user) said no, the state was ours
    Refused(String),
    /// not for us: wrong path, wrong or no state. Answered and ignored.
    Stray(&'static str),
}

/// Read the request line of the browser: `GET /?code=..&state=.. HTTP/1.1`. Only the
/// root path with our state counts, everything else is a stray.
pub fn parse_callback(head: &str, state: &str) -> Callback {
    let line = head.lines().next().unwrap_or_default();
    let mut parts = line.split(' ');
    if parts.next() != Some("GET") {
        return Callback::Stray("not a GET");
    }
    let Some(target) = parts.next() else {
        return Callback::Stray("no path");
    };
    let Ok(u) = url::Url::parse(&format!("http://127.0.0.1{target}")) else {
        return Callback::Stray("bad path");
    };
    if u.path() != "/" {
        return Callback::Stray("wrong path");
    }
    let get = |k: &str| {
        u.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    // constant time does not matter much here, but it is cheap
    let same = get("state").is_some_and(|s| {
        s.len() == state.len()
            && s.bytes()
                .zip(state.bytes())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
    });
    if !same {
        return Callback::Stray("wrong state");
    }
    if let Some(e) = get("error") {
        let e: String = e.chars().filter(|c| c.is_ascii_graphic()).take(80).collect();
        return Callback::Refused(e);
    }
    match get("code") {
        Some(c) if !c.is_empty() && c.len() <= 2048 && c.chars().all(|c| c.is_ascii_graphic()) => {
            Callback::Code(c)
        }
        _ => Callback::Stray("no code"),
    }
}

/// A sign-in started: the browser goes to `url`, `finish` waits for its answer.
pub struct SignIn {
    pub url: String,
    listener: TcpListener,
    redirect: String,
    pkce: Pkce,
    state: String,
    client: GoogleClient,
}

impl SignIn {
    pub async fn start(client: GoogleClient, login_hint: Option<&str>) -> Result<Self> {
        // the ipv4 loopback literal, as google asks for installed apps
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("no local port for the sign-in")?;
        let port = listener.local_addr()?.port();
        let redirect = format!("http://127.0.0.1:{port}");
        let pkce = Pkce::new();
        let state = new_state();
        let url = auth_url(&client, &redirect, &pkce, &state, login_hint)?;
        Ok(Self {
            url,
            listener,
            redirect,
            pkce,
            state,
            client,
        })
    }

    /// Wait for the browser, then trade the code for tokens. The refresh token back.
    pub async fn finish(self, http: &reqwest::Client) -> Result<Tokens> {
        let code = tokio::time::timeout(SIGN_IN_WAIT, wait_code(&self.listener, &self.state))
            .await
            .context("the sign-in in the browser took too long")??;
        drop(self.listener);
        let t = exchange(http, &self.client, &code, &self.pkce.verifier, &self.redirect).await?;
        if t.refresh.is_none() {
            bail!(
                "google gave no refresh token: remove this app at myaccount.google.com \
                 (third party access) and sign in again"
            );
        }
        Ok(t)
    }
}

const PAGE_OK: &str = "<!doctype html><meta charset=utf-8><title>Signed in</title>\
<body style=\"font-family:sans-serif;padding:3em\"><h2>Signed in</h2>\
<p>You can close this tab and go back to the mail program.</p>";
const PAGE_NO: &str = "<!doctype html><meta charset=utf-8><title>Not signed in</title>\
<body style=\"font-family:sans-serif;padding:3em\"><h2>Not signed in</h2>\
<p>Go back to the mail program and try again.</p>";

async fn reply(stream: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let text = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(text.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// The head of one request, up to the empty line or the size cap.
async fn read_head(stream: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= MAX_REQUEST {
            break;
        }
    }
    buf.truncate(MAX_REQUEST);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

async fn wait_code(listener: &TcpListener, state: &str) -> Result<String> {
    let mut strays = 0;
    loop {
        let (mut stream, peer) = listener.accept().await.context("the sign-in listener broke")?;
        if !peer.ip().is_loopback() {
            continue;
        }
        let head = tokio::time::timeout(REQUEST_WAIT, read_head(&mut stream))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        match parse_callback(&head, state) {
            Callback::Code(c) => {
                reply(&mut stream, "200 OK", PAGE_OK).await;
                return Ok(c);
            }
            Callback::Refused(e) => {
                reply(&mut stream, "200 OK", PAGE_NO).await;
                bail!("google did not sign in: {e}");
            }
            Callback::Stray(why) => {
                tracing::debug!("sign-in listener: request ignored ({why})");
                reply(&mut stream, "404 Not Found", PAGE_NO).await;
                strays += 1;
                if strays > MAX_STRAY {
                    bail!("too many wrong requests on the sign-in listener");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> GoogleClient {
        GoogleClient {
            id: "123-abc.apps.googleusercontent.com".into(),
            secret: None,
        }
    }

    #[test]
    fn pkce_challenge_is_the_rfc_example() {
        // RFC 7636 appendix B
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let a = Pkce::new();
        assert_eq!(a.verifier.len(), 43);
        assert_ne!(a.verifier, Pkce::new().verifier);
    }

    #[test]
    fn states_are_random_and_url_safe() {
        let (a, b) = (new_state(), new_state());
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn the_auth_url_has_what_google_asks() {
        let p = Pkce::from_verifier("v".repeat(43));
        let u = auth_url(&client(), "http://127.0.0.1:5555", &p, "st", Some("me@gmail.com")).unwrap();
        let u = url::Url::parse(&u).unwrap();
        assert_eq!(u.host_str(), Some("accounts.google.com"));
        assert_eq!(u.path(), "/o/oauth2/v2/auth");
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5555");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], p.challenge);
        assert_eq!(q["scope"], SCOPE);
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["state"], "st");
        assert_eq!(q["login_hint"], "me@gmail.com");
    }

    #[test]
    fn callback_needs_our_state_and_the_root_path() {
        let ok = "GET /?state=abc&code=4/0Ab-x&scope=x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(parse_callback(ok, "abc"), Callback::Code("4/0Ab-x".into()));
        assert_eq!(
            parse_callback("GET /?state=abd&code=x HTTP/1.1\r\n", "abc"),
            Callback::Stray("wrong state")
        );
        assert_eq!(parse_callback("GET /?code=x HTTP/1.1\r\n", "abc"), Callback::Stray("wrong state"));
        assert_eq!(
            parse_callback("GET /favicon.ico?state=abc&code=x HTTP/1.1\r\n", "abc"),
            Callback::Stray("wrong path")
        );
        assert_eq!(parse_callback("POST /?state=abc&code=x HTTP/1.1", "abc"), Callback::Stray("not a GET"));
        assert_eq!(
            parse_callback("GET /?state=abc&error=access_denied HTTP/1.1", "abc"),
            Callback::Refused("access_denied".into())
        );
        assert_eq!(parse_callback("GET /?state=abc HTTP/1.1", "abc"), Callback::Stray("no code"));
        assert_eq!(parse_callback("", "abc"), Callback::Stray("not a GET"));
    }

    #[test]
    fn client_ids_are_checked() {
        assert!(valid_client_id("123-abc.apps.googleusercontent.com"));
        assert!(!valid_client_id(".apps.googleusercontent.com"));
        assert!(!valid_client_id("123 abc.apps.googleusercontent.com"));
        assert!(!valid_client_id("evil.example.com"));
        assert!(!valid_secret("with space"));
        assert!(format!("{:?}", GoogleClient { id: "x".into(), secret: Some("GOCSPX-s".into()) })
            .contains("***"));
    }

    /// the listener answers strays and only gives back the code with our state
    #[test]
    fn listener_ignores_wrong_requests() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = l.local_addr().unwrap();
            let waiter = tokio::spawn(async move { wait_code(&l, "good").await });
            for req in [
                "GET /favicon.ico HTTP/1.1\r\n\r\n",
                "GET /?state=bad&code=evil HTTP/1.1\r\n\r\n",
                "GET /?state=good&code=right HTTP/1.1\r\n\r\n",
            ] {
                let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
                s.write_all(req.as_bytes()).await.unwrap();
                let mut back = String::new();
                s.read_to_string(&mut back).await.unwrap();
                assert!(back.starts_with("HTTP/1.1"));
            }
            assert_eq!(waiter.await.unwrap().unwrap(), "right");
        });
    }
}
