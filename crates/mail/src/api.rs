// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the mail code needs from the session. The real session in the app, a fake in tests.

use anyhow::{Result, bail};
use serde_json::Value;
use session::{FetchRequest, SessionHandle};

pub trait MailApi {
    fn get_json(&self, path: &str) -> impl Future<Output = Result<Value>> + Send;

    /// Any request. None when the answer has no body (204).
    fn request(&self, req: FetchRequest) -> impl Future<Output = Result<Option<Value>>> + Send {
        let _ = req;
        async { bail!("this api can only read") }
    }

    /// A personal outlook.com account: its changes go through owa, not the rest api.
    fn personal(&self) -> bool {
        false
    }

    /// Status and body as they came, also when it is no 2xx (owa error answers).
    fn fetch_status(&self, req: FetchRequest) -> impl Future<Output = Result<(u16, String)>> + Send {
        let _ = req;
        async { bail!("this api has no raw requests") }
    }

    /// The answer as text, for things that are no json (a mail as MIME).
    fn raw(&self, req: FetchRequest) -> impl Future<Output = Result<String>> + Send {
        let _ = req;
        async { bail!("this api has no raw requests") }
    }
}

impl MailApi for SessionHandle {
    fn get_json(&self, path: &str) -> impl Future<Output = Result<Value>> + Send {
        SessionHandle::get_json(self, path)
    }

    fn request(&self, req: FetchRequest) -> impl Future<Output = Result<Option<Value>>> + Send {
        SessionHandle::request(self, req)
    }

    fn personal(&self) -> bool {
        self.is_personal()
    }

    #[allow(clippy::manual_async_fn)]
    fn fetch_status(&self, req: FetchRequest) -> impl Future<Output = Result<(u16, String)>> + Send {
        async move {
            let r = self.fetch(req).await?;
            Ok((r.status, r.body))
        }
    }

    // same shape as the trait, an async fn would hide the Send bound
    #[allow(clippy::manual_async_fn)]
    fn raw(&self, req: FetchRequest) -> impl Future<Output = Result<String>> + Send {
        async move {
            let r = self.fetch(req).await?;
            if !r.is_success() {
                bail!("http {}", r.status);
            }
            Ok(r.body)
        }
    }
}

/// The http status out of a failed request. The session puts it in the message as
/// "... gave http 404: ...", raw() as "http 404".
pub(crate) fn http_status(e: &anyhow::Error) -> Option<u16> {
    let msg = format!("{e:#}");
    let mut rest = msg.as_str();
    while let Some(i) = rest.find("http ") {
        let tail = &rest[i + 5..];
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if digits.len() == 3 {
            return digits.parse().ok();
        }
        rest = tail;
    }
    None
}

/// The page went away while the request ran in it. The server can have done the work, only
/// the answer is lost.
pub(crate) fn answer_lost(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("navigated or closed")
}

#[cfg(test)]
mod tests {
    #[test]
    fn status_from_error_text() {
        let e = anyhow::anyhow!("/api/beta/me/manager gave http 404: {{}}");
        assert_eq!(super::http_status(&e), Some(404));
        assert_eq!(super::http_status(&anyhow::anyhow!("http 403")), Some(403));
        assert_eq!(super::http_status(&anyhow::anyhow!("timeout")), None);
        // our status comes first, a 404 in the body of a other error does not count
        let e = anyhow::anyhow!("/api/x gave http 500: {{\"message\":\"upstream http 404\"}}");
        assert_eq!(super::http_status(&e), Some(500));
        // raw() under a context: "listing: http 404"
        let e = anyhow::anyhow!("http 404").context("listing");
        assert_eq!(super::http_status(&e), Some(404));
        assert_eq!(
            super::http_status(&anyhow::anyhow!("http 1x then http 500")),
            Some(500)
        );
    }
}
