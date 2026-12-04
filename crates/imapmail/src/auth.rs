// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How an account proves who it is: a password from the keyring, or a google sign-in
//! where only the refresh token is kept and a short access token is asked when needed.
//! The access token goes over XOAUTH2 to imap and smtp.

use std::sync::Arc;

use anyhow::Result;

use crate::oauth::TokenSource;

/// What the account has to log in with.
#[derive(Clone)]
pub enum Auth {
    Password(String),
    Google(Arc<TokenSource>),
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never a secret in a log line
        f.write_str(match self {
            Auth::Password(_) => "Auth::Password(***)",
            Auth::Google(_) => "Auth::Google(***)",
        })
    }
}

/// One login, ready to use: the password or a fresh access token.
#[derive(Clone)]
pub enum Login {
    Password(String),
    Bearer(String),
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Login::Password(_) => "Login::Password(***)",
            Login::Bearer(_) => "Login::Bearer(***)",
        })
    }
}

impl Auth {
    /// The login for the next connection. For google the token is refreshed when it
    /// runs out, under a lock so two connections do not both refresh.
    pub async fn login(&self) -> Result<Login> {
        Ok(match self {
            Auth::Password(p) => Login::Password(p.clone()),
            Auth::Google(t) => Login::Bearer(t.access_token().await?),
        })
    }

    /// After the server said no to a token: the next login asks a new one.
    pub async fn forget_token(&self) {
        if let Auth::Google(t) = self {
            t.forget().await;
        }
    }
}

/// The SASL XOAUTH2 initial response (before base64), as google documents it:
/// `user=<address>^Aauth=Bearer <token>^A^A`.
pub fn xoauth2(user: &str, token: &str) -> String {
    format!("user={user}\x01auth=Bearer {token}\x01\x01")
}

/// The XOAUTH2 answer for async-imap: the first challenge (empty) gets the string. When
/// the token is refused google sends a json error as a second challenge, that one gets
/// an empty answer so the server ends with NO and we see the error.
pub(crate) struct XOAuth2 {
    pub(crate) initial: String,
    pub(crate) sent: bool,
}

impl XOAuth2 {
    pub(crate) fn new(user: &str, token: &str) -> Self {
        Self {
            initial: xoauth2(user, token),
            sent: false,
        }
    }
}

impl async_imap::Authenticator for XOAuth2 {
    type Response = Vec<u8>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        if self.sent {
            return Vec::new();
        }
        self.sent = true;
        self.initial.clone().into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::Authenticator as _;

    #[test]
    fn xoauth2_string_is_like_the_spec() {
        assert_eq!(
            xoauth2("someuser@example.com", "ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg"),
            "user=someuser@example.com\x01auth=Bearer ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg\x01\x01"
        );
    }

    #[test]
    fn second_challenge_gets_an_empty_answer() {
        let mut a = XOAuth2::new("me@gmail.com", "tok");
        assert_eq!(a.process(b""), b"user=me@gmail.com\x01auth=Bearer tok\x01\x01".to_vec());
        assert!(a.process(br#"{"status":"400"}"#).is_empty());
    }

    #[test]
    fn no_secret_in_debug() {
        let s = format!("{:?} {:?}", Auth::Password("hunter2".into()), Login::Bearer("ya29.x".into()));
        assert!(!s.contains("hunter2") && !s.contains("ya29"));
    }
}
