// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The http side: PROPFIND, REPORT, GET, PUT and DELETE on reqwest.
//!
//! The password is only sent to a host that asked for it with a 401 (basic), over https
//! (or to this pc). Redirects are followed by hand and only on the same site, so a
//! server can not send our login to some other place. Answers are capped in size.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use reqwest::Method;
use url::Url;
use zeroize::Zeroizing;

use crate::link::{check, same_site};
use crate::xml::{Multistatus, parse_multistatus};
use crate::{DavError, MAX_BODY, Result};

const MAX_REDIRECTS: usize = 5;
/// the biggest body we send (a PROPFIND/REPORT or a event or contact)
pub const MAX_SEND: usize = 16 * 1024 * 1024;

/// The body to send, once in memory: a clone of Bytes is only a refcount.
fn send_body(b: String) -> Result<bytes::Bytes> {
    if b.len() > MAX_SEND {
        return Err(DavError::SendTooBig);
    }
    Ok(bytes::Bytes::from(b))
}

/// User name and password of a dav server. The password is wiped when it goes and
/// never shows in a Debug print.
#[derive(Clone)]
pub struct Login {
    pub user: String,
    password: Zeroizing<String>,
}

impl Login {
    pub fn new(user: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            user: user.into(),
            password: Zeroizing::new(password.into()),
        }
    }
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").field("user", &self.user).field("password", &"***").finish()
    }
}

/// What a write needs from the server copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cond {
    /// a new object: If-None-Match: *, never over an existing one
    New,
    /// a change: If-Match with the etag we have
    Match(String),
}

#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub status: u16,
    pub url: Option<Url>,
    pub etag: Option<String>,
    pub location: Option<String>,
    pub body: String,
}

pub struct DavClient {
    http: reqwest::Client,
    login: Login,
    /// hosts that asked for the login, they get it right away from now on
    authed: Mutex<HashSet<String>>,
}

fn net(e: reqwest::Error) -> DavError {
    // without the url: it can hold a path the user does not want in a notice
    DavError::Net(e.without_url().to_string())
}

fn method(name: &str) -> Result<Method> {
    Method::from_bytes(name.as_bytes()).map_err(|_| DavError::Invalid("bad method".into()))
}

fn host_key(u: &Url) -> String {
    format!("{}://{}:{}", u.scheme(), u.host_str().unwrap_or_default(), u.port_or_known_default().unwrap_or(0))
}

impl DavClient {
    pub fn new(login: Login) -> Result<Self> {
        let http = netproxy::apply(reqwest::Client::builder())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .user_agent(concat!("Kopermail/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(net)?;
        Ok(Self {
            http,
            login,
            authed: Mutex::new(HashSet::new()),
        })
    }

    fn knows(&self, u: &Url) -> bool {
        self.authed.lock().map(|s| s.contains(&host_key(u))).unwrap_or(false)
    }

    fn remember(&self, u: &Url) {
        if let Ok(mut s) = self.authed.lock() {
            s.insert(host_key(u));
        }
    }

    async fn send_once(
        &self,
        verb: &str,
        url: &Url,
        headers: &[(&'static str, String)],
        body: Option<&(bytes::Bytes, &'static str)>,
        auth: bool,
    ) -> Result<(reqwest::Response, bool)> {
        let mut rq = self.http.request(method(verb)?, url.clone());
        for (k, v) in headers {
            rq = rq.header(*k, v);
        }
        if let Some((b, ct)) = body {
            rq = rq.header("Content-Type", *ct).body(b.clone());
        }
        if auth {
            rq = rq.basic_auth(&self.login.user, Some(self.login.password.as_str()));
        }
        let resp = rq.send().await.map_err(net)?;
        Ok((resp, auth))
    }

    /// One request, with the login when the host asks for it.
    async fn send(
        &self,
        verb: &str,
        url: &Url,
        headers: &[(&'static str, String)],
        body: Option<(bytes::Bytes, &'static str)>,
    ) -> Result<Answer> {
        check(url)?;
        let (mut resp, mut authed) = self.send_once(verb, url, headers, body.as_ref(), self.knows(url)).await?;
        if resp.status().as_u16() == 401 && !authed {
            let challenge = resp
                .headers()
                .get_all("www-authenticate")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .map(str::to_ascii_lowercase)
                .collect::<Vec<_>>();
            let basic = challenge.is_empty() || challenge.iter().any(|c| c.starts_with("basic"));
            if !basic {
                return Err(DavError::Invalid(
                    "the server only takes a login kind this app does not know yet (digest)".into(),
                ));
            }
            (resp, authed) = self.send_once(verb, url, headers, body.as_ref(), true).await?;
        }
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(DavError::Auth);
        }
        if authed {
            self.remember(url);
        }
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let etag = header("etag");
        let location = header("location");
        let body = read_capped(resp).await?;
        Ok(Answer {
            status,
            url: Some(url.clone()),
            etag,
            location,
            body,
        })
    }

    /// A read (PROPFIND, REPORT, GET) that follows redirects on the same site, keeping
    /// the method. The answer has the url it came from in the end.
    pub async fn read(
        &self,
        verb: &str,
        url: &Url,
        depth: Option<&str>,
        body: Option<String>,
    ) -> Result<Answer> {
        let body = body.map(send_body).transpose()?;
        let mut at = url.clone();
        let headers: Vec<(&'static str, String)> = depth.map(|d| ("Depth", d.to_owned())).into_iter().collect();
        for _ in 0..=MAX_REDIRECTS {
            let ans = self
                .send(verb, &at, &headers, body.clone().map(|b| (b, "application/xml; charset=utf-8")))
                .await?;
            if !matches!(ans.status, 301 | 302 | 303 | 307 | 308) {
                return Ok(ans);
            }
            let Some(loc) = ans.location.as_deref() else {
                return Err(DavError::Invalid("a redirect without a place".into()));
            };
            let next = at.join(loc).map_err(|e| DavError::Invalid(format!("bad redirect: {e}")))?;
            check(&next)?;
            if !same_site(&at, &next) {
                return Err(DavError::Invalid(format!(
                    "the server sends to an other site ({}), not followed",
                    next.host_str().unwrap_or_default()
                )));
            }
            at = next;
        }
        Err(DavError::Invalid("too many redirects".into()))
    }

    /// PROPFIND, the multistatus and the url it was found at.
    pub async fn propfind(&self, url: &Url, depth: &str, body: String) -> Result<(Url, Multistatus)> {
        let ans = self.read("PROPFIND", url, Some(depth), Some(body)).await?;
        multistatus_of(ans).map(|(u, m)| (u.unwrap_or_else(|| url.clone()), m))
    }

    pub async fn report(&self, url: &Url, depth: &str, body: String) -> Result<Multistatus> {
        let ans = self.read("REPORT", url, Some(depth), Some(body)).await?;
        multistatus_of(ans).map(|(_, m)| m)
    }

    pub async fn get(&self, url: &Url) -> Result<Answer> {
        let ans = self.read("GET", url, None, None).await?;
        match ans.status {
            200 => Ok(ans),
            s => Err(status_error(s)),
        }
    }

    /// PUT an event or contact. A 412 is a conflict: someone changed (or made) it in
    /// the mean time. Gives the new etag when the server says it.
    pub async fn put(&self, url: &Url, content_type: &'static str, body: String, cond: &Cond) -> Result<Option<String>> {
        let header = match cond {
            Cond::New => ("If-None-Match", "*".to_owned()),
            Cond::Match(etag) => ("If-Match", etag.clone()),
        };
        let body = send_body(body)?;
        let ans = self.send("PUT", url, &[header], Some((body, content_type))).await?;
        match ans.status {
            200 | 201 | 204 => Ok(ans.etag.filter(|e| !e.starts_with("W/"))),
            412 => Err(DavError::Conflict),
            s => Err(status_error(s)),
        }
    }

    /// DELETE with If-Match when we know the etag. Gone already is fine.
    pub async fn delete(&self, url: &Url, etag: Option<&str>) -> Result<()> {
        let headers: Vec<(&'static str, String)> = etag.map(|e| ("If-Match", e.to_owned())).into_iter().collect();
        let ans = self.send("DELETE", url, &headers, None).await?;
        match ans.status {
            200 | 202 | 204 | 404 | 410 => Ok(()),
            412 => Err(DavError::Conflict),
            s => Err(status_error(s)),
        }
    }
}

fn status_error(s: u16) -> DavError {
    match s {
        401 => DavError::Auth,
        404 | 410 => DavError::NotFound,
        412 => DavError::Conflict,
        s => DavError::Status(s),
    }
}

fn multistatus_of(ans: Answer) -> Result<(Option<Url>, Multistatus)> {
    if ans.status != 207 {
        return Err(status_error(ans.status));
    }
    Ok((ans.url, parse_multistatus(&ans.body)?))
}

/// The body, but not more than MAX_BODY: a server (or a man in the middle on a local
/// http one) can not fill the memory.
async fn read_capped(mut resp: reqwest::Response) -> Result<String> {
    if resp.content_length().is_some_and(|n| n > MAX_BODY as u64) {
        return Err(DavError::TooBig);
    }
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(net)? {
        if buf.len() + chunk.len() > MAX_BODY {
            return Err(DavError::TooBig);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_never_prints() {
        let l = Login::new("me", "geheim");
        let s = format!("{l:?}");
        assert!(s.contains("me") && !s.contains("geheim"));
    }

    #[test]
    fn too_big_body_is_not_sent() {
        assert!(send_body("x".repeat(10)).is_ok());
        assert!(matches!(send_body("x".repeat(MAX_SEND + 1)), Err(DavError::SendTooBig)));
    }

    #[test]
    fn statuses_map() {
        assert!(matches!(status_error(412), DavError::Conflict));
        assert!(matches!(status_error(404), DavError::NotFound));
        assert!(matches!(status_error(500), DavError::Status(500)));
    }
}
