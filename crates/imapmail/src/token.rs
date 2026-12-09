// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tokens of the google sign-in: trade the code, refresh the access token when it ran
//! out, and keep a rotated refresh token. The answers of google are checked before use.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::Value;

use crate::oauth::{GoogleClient, TOKEN_URL};

const HTTP_WAIT: Duration = Duration::from_secs(30);
/// a token is asked again this long before it runs out
const MARGIN: Duration = Duration::from_secs(120);
const MAX_TOKEN: usize = 4096;
const MAX_ANSWER: usize = 64 * 1024;

/// What the token endpoint gave.
#[derive(Clone, PartialEq, Eq)]
pub struct Tokens {
    pub access: String,
    pub expires_in: u64,
    /// only after the first sign-in, or when google rotates it
    pub refresh: Option<String>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tokens(*** expires in {}s)", self.expires_in)
    }
}

/// Why a token call did not work.
#[derive(Debug, PartialEq, Eq)]
pub enum TokenError {
    /// the refresh token is no good anymore (revoked, expired): sign in again
    InvalidGrant,
    /// any other answer, with the error code of google when there was one
    Other(String),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TokenError::InvalidGrant => {
                f.write_str("the google sign-in is no longer valid, sign in with Google again")
            }
            TokenError::Other(e) => write!(f, "google refused the token request: {e}"),
        }
    }
}

impl std::error::Error for TokenError {}

fn sane_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= MAX_TOKEN && t.chars().all(|c| c.is_ascii_graphic())
}

/// The json of the token endpoint, checked: a token of printable ascii, a sane lifetime.
pub fn parse_token(status: u16, body: &str) -> Result<Tokens, TokenError> {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let code: String = v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .chars()
            .filter(|c| c.is_ascii_graphic())
            .take(60)
            .collect();
        return Err(if code == "invalid_grant" {
            TokenError::InvalidGrant
        } else {
            TokenError::Other(format!("{code} (http {status})"))
        });
    }
    let access = v
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| sane_token(t))
        .ok_or_else(|| TokenError::Other("no access token in the answer".into()))?;
    if let Some(tt) = v.get("token_type").and_then(Value::as_str)
        && !tt.eq_ignore_ascii_case("bearer")
    {
        return Err(TokenError::Other("not a bearer token".into()));
    }
    let expires_in = v
        .get("expires_in")
        .and_then(Value::as_u64)
        .unwrap_or(3600)
        .clamp(60, 24 * 3600);
    let refresh = v
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|t| sane_token(t))
        .map(str::to_owned);
    Ok(Tokens {
        access: access.to_owned(),
        expires_in,
        refresh,
    })
}

async fn post(http: &reqwest::Client, form: &[(&str, &str)]) -> Result<Tokens> {
    let body: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let resp = http
        .post(TOKEN_URL)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(body)
        .timeout(HTTP_WAIT)
        .send()
        .await
        .context("google could not be reached")?;
    let status = resp.status().as_u16();
    let bytes = resp.bytes().await.context("no answer from google")?;
    if bytes.len() > MAX_ANSWER {
        bail!("the answer of google is too big");
    }
    Ok(parse_token(status, &String::from_utf8_lossy(&bytes))?)
}

/// The code of the browser for the first tokens (with the PKCE verifier).
pub async fn exchange(
    http: &reqwest::Client,
    client: &GoogleClient,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<Tokens> {
    let mut form = vec![
        ("client_id", client.id.as_str()),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect),
    ];
    if let Some(s) = &client.secret {
        form.push(("client_secret", s.as_str()));
    }
    post(http, &form).await
}

/// A new access token from the refresh token.
pub async fn refresh(http: &reqwest::Client, client: &GoogleClient, refresh: &str) -> Result<Tokens> {
    let mut form = vec![
        ("client_id", client.id.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
    ];
    if let Some(s) = &client.secret {
        form.push(("client_secret", s.as_str()));
    }
    post(http, &form).await
}

struct State {
    refresh: String,
    access: Option<(String, Instant)>,
}

/// called with a new refresh token when google rotated it, the app keeps it
pub type OnRotate = Box<dyn Fn(&str) + Send + Sync>;

/// The access tokens of one account. One lock: a second connection waits for the
/// refresh of the first in stead of doing its own.
pub struct TokenSource {
    client: GoogleClient,
    http: reqwest::Client,
    state: tokio::sync::Mutex<State>,
    on_rotate: Option<OnRotate>,
}

impl TokenSource {
    pub fn new(client: GoogleClient, refresh: String, on_rotate: Option<OnRotate>) -> Self {
        Self {
            client,
            // with the proxy of the user, the plain client when that can not be made
            http: netproxy::client().unwrap_or_else(|_| reqwest::Client::new()),
            state: tokio::sync::Mutex::new(State {
                refresh,
                access: None,
            }),
            on_rotate,
        }
    }

    pub async fn access_token(&self) -> Result<String> {
        let mut st = self.state.lock().await;
        if let Some((t, until)) = &st.access
            && Instant::now() + MARGIN < *until
        {
            return Ok(t.clone());
        }
        let t = refresh(&self.http, &self.client, &st.refresh).await?;
        if let Some(r) = t.refresh.as_deref()
            && r != st.refresh
        {
            st.refresh = r.to_owned();
            if let Some(f) = &self.on_rotate {
                f(r);
            }
        }
        let until = Instant::now() + Duration::from_secs(t.expires_in);
        st.access = Some((t.access.clone(), until));
        Ok(t.access)
    }

    /// the server said no to the token: ask a new one next time
    pub async fn forget(&self) {
        self.state.lock().await.access = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_good_answer_is_read() {
        let t = parse_token(
            200,
            r#"{"access_token":"ya29.a0Af","expires_in":3599,"scope":"https://mail.google.com/","token_type":"Bearer","refresh_token":"1//0g-x"}"#,
        )
        .unwrap();
        assert_eq!(t.access, "ya29.a0Af");
        assert_eq!(t.expires_in, 3599);
        assert_eq!(t.refresh.as_deref(), Some("1//0g-x"));
        // a refresh answer has no new refresh token
        let r = parse_token(200, r#"{"access_token":"ya29.b","expires_in":3599,"token_type":"Bearer"}"#).unwrap();
        assert!(r.refresh.is_none());
        assert!(!format!("{r:?}").contains("ya29"));
    }

    #[test]
    fn bad_answers_are_refused() {
        assert_eq!(
            parse_token(400, r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#),
            Err(TokenError::InvalidGrant)
        );
        assert!(matches!(parse_token(401, r#"{"error":"invalid_client"}"#), Err(TokenError::Other(e)) if e.contains("invalid_client")));
        assert!(parse_token(200, "not json").is_err());
        assert!(parse_token(200, r#"{"access_token":"has space","expires_in":3600}"#).is_err());
        assert!(parse_token(200, r#"{"access_token":"x","token_type":"mac"}"#).is_err());
        assert!(parse_token(500, "<html>").is_err());
        let long = format!(r#"{{"access_token":"{}"}}"#, "a".repeat(MAX_TOKEN + 1));
        assert!(parse_token(200, &long).is_err());
        // a silly lifetime is held in bounds
        let t = parse_token(200, r#"{"access_token":"x","expires_in":99999999}"#).unwrap();
        assert_eq!(t.expires_in, 24 * 3600);
    }
}
