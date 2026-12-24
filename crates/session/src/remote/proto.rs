// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The handshake between kopermail and kopermail-gateway. After TLS the client sends one
//! json line (Hello), the gateway answers one json line (Reply). With Reply::Ok the
//! connection turns into the raw devtools pipe of the browser on the gateway: json
//! messages that end in a NUL byte, the same as --remote-debugging-pipe.

use std::fmt;
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

/// bumped when the handshake changes, a gateway refuses a version it does not know
pub const VERSION: u32 = 1;
/// one handshake line at most, a hello with a long password still fits easy
pub const MAX_LINE: usize = 4096;
/// the whole handshake, a slow client keeps no slot open longer than this
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// the reply can take longer: the gateway may first wait for the old browser of the
/// account to close, then start a new one (a cold Edge start is slow)
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(45);
/// The Failed reason when an other app has its sign-in window open on the gateway.
/// Kopermail knows this text and tries again, an older client shows it as it is
pub const SIGN_IN_BUSY: &str =
    "an other sign-in window is open on the gateway, this one comes after it";
pub const MAX_LABEL: usize = 64;
pub const MAX_USER: usize = 32;
pub const MIN_PASSWORD: usize = 12;
pub const MAX_PASSWORD: usize = 1024;
const MAX_START_URL: usize = 2048;
/// computer and account name in the hello, in chars
pub const MAX_NAME: usize = 64;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    pub v: u32,
    pub user: String,
    pub pass: String,
    /// which account, the gateway keeps a browser profile per user and label
    pub label: String,
    pub headless: bool,
    /// the page the browser opens with
    pub start: String,
    /// only check the sign-in, start no browser ("Test connection" in kopermail)
    #[serde(default)]
    pub probe: bool,
    /// only sign in and get the connection statistics, start no browser. Left out
    /// when false, so a older gateway still takes the normal hello
    #[serde(default, skip_serializing_if = "is_false")]
    pub stats: bool,
    /// sign out: stop the session of this label and wipe its sign-in on the gateway, no
    /// browser starts. Ok comes when it is done. Left out when false, like stats
    #[serde(default, skip_serializing_if = "is_false")]
    pub forget: bool,
    /// the name of the kopermail computer, only to show on the gateway. Left out when
    /// empty, a older gateway refuses fields it does not know
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client: String,
    /// the name of the account as kopermail shows it ("RackSpace"), only to show
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

// never the password in a log line
impl fmt::Debug for Hello {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hello")
            .field("v", &self.v)
            .field("user", &self.user)
            .field("label", &self.label)
            .field("headless", &self.headless)
            .field("probe", &self.probe)
            .field("stats", &self.stats)
            .field("forget", &self.forget)
            // client and account names not, a log line stays without names
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Reply {
    /// the browser runs, from here on the devtools pipe
    Ok,
    /// wrong user or password, the same answer for both
    Denied,
    /// too many failed tries from this address
    Locked { retry_secs: u64 },
    /// a hello that does not parse or does not pass the checks
    BadRequest { reason: String },
    /// signed in, but the browser did not start
    Failed { reason: String },
}

impl Hello {
    /// Everything the gateway checks before it even looks at the password.
    pub fn validate(&self) -> Result<()> {
        if self.v != VERSION {
            bail!("unsupported version {}", self.v);
        }
        if !valid_user(&self.user) {
            bail!("bad user name");
        }
        if self.pass.is_empty() || self.pass.len() > MAX_PASSWORD {
            bail!("bad password length");
        }
        if !valid_label(&self.label) {
            bail!("bad label");
        }
        if !valid_start(&self.start) {
            bail!("start page must be an https outlook or microsoft login page");
        }
        if !valid_name(&self.client) || !valid_name(&self.account) {
            bail!("bad computer or account name");
        }
        // probe and stats answer Ok too, that may never look like a sign out
        if self.forget && (self.probe || self.stats) {
            bail!("one request at a time");
        }
        Ok(())
    }

    /// "RackSpace on Bart-laptop" for the gateway screens, None when kopermail sent no names.
    pub fn display_name(&self) -> Option<String> {
        match (self.account.is_empty(), self.client.is_empty()) {
            (true, true) => None,
            (false, true) => Some(self.account.clone()),
            (true, false) => Some(self.client.clone()),
            (false, false) => Some(format!("{} on {}", self.account, self.client)),
        }
    }
}

/// A name only to show: not too long and no control chars, empty is fine.
pub fn valid_name(name: &str) -> bool {
    name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control)
}

/// Make a name fit for the hello: control chars out, trimmed, at most MAX_NAME chars.
pub fn clean_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(MAX_NAME).collect::<String>().trim_end().to_owned()
}

/// Names windows refuses as a file or folder, whatever the extension.
fn reserved_on_windows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Lower case letters, digits, dot, dash and underscore. Also a folder name on the gateway,
/// so no dot at the start or end (windows drops a trailing one) and no reserved name.
pub fn valid_user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_USER
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !reserved_on_windows(name)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// The account id of kopermail ("primary", "a17..."), a folder name on the gateway too.
pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_LABEL
        && !reserved_on_windows(label)
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Only an outlook or microsoft login page over https. The gateway is not a browser for
/// any web site, only for the mail session.
pub fn valid_start(start: &str) -> bool {
    if start.len() > MAX_START_URL || start.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let Ok(url) = url::Url::parse(start) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()
            .is_some_and(|h| crate::is_outlook_host(h) || crate::is_login_host(h))
}

/// Read one line (up to '\n') of at most `max` bytes. Byte by byte on purpose: nothing
/// after the newline is read, so the devtools data that follows stays in the stream.
pub async fn read_line<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> Result<Vec<u8>> {
    let mut line = Vec::with_capacity(256);
    loop {
        let b = r.read_u8().await?;
        if b == b'\n' {
            return Ok(line);
        }
        if line.len() == max {
            bail!("handshake line too long");
        }
        line.push(b);
    }
}

pub async fn read_json<T, R>(r: &mut R) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
    R: AsyncRead + Unpin,
{
    let line = read_line(r, MAX_LINE).await?;
    Ok(serde_json::from_slice(&line)?)
}

pub async fn write_json<T: Serialize, W: AsyncWrite + Unpin>(w: &mut W, value: &T) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    if line.len() > MAX_LINE {
        bail!("handshake line too long");
    }
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> Hello {
        Hello {
            v: VERSION,
            user: "bart".into(),
            pass: "correct horse battery".into(),
            label: "primary".into(),
            headless: true,
            start: crate::START_URL.into(),
            probe: false,
            stats: false,
            forget: false,
            client: String::new(),
            account: String::new(),
        }
    }

    #[test]
    fn names_are_checked() {
        let mut h = hello();
        h.client = "Bart-laptop".into();
        h.account = "RackSpace".into();
        h.validate().unwrap();
        h.client = "é".repeat(MAX_NAME);
        h.validate().unwrap();
        h.client = "a".repeat(MAX_NAME + 1);
        assert!(h.validate().is_err());
        h.client = "pc".into();
        h.account = "Rack\nSpace".into();
        assert!(h.validate().is_err());
    }

    #[test]
    fn display_name_variants() {
        let mut h = hello();
        assert_eq!(h.display_name(), None);
        h.account = "RackSpace".into();
        assert_eq!(h.display_name().as_deref(), Some("RackSpace"));
        h.client = "Bart-laptop".into();
        assert_eq!(h.display_name().as_deref(), Some("RackSpace on Bart-laptop"));
        h.account.clear();
        assert_eq!(h.display_name().as_deref(), Some("Bart-laptop"));
    }

    #[test]
    fn empty_names_are_not_sent() {
        // a older gateway has deny_unknown_fields, so without names it must look the same
        let plain = serde_json::to_string(&hello()).unwrap();
        assert!(!plain.contains("client") && !plain.contains("account"), "{plain}");
        let mut h = hello();
        h.client = "pc".into();
        h.account = "Work".into();
        let text = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Hello>(&text).unwrap(), h);
    }

    #[test]
    fn clean_name_cuts_and_strips() {
        assert_eq!(clean_name("  Rack\u{7}Space \n"), "RackSpace");
        assert_eq!(clean_name(&"x".repeat(100)).chars().count(), MAX_NAME);
        assert!(valid_name(&clean_name(&"é\t".repeat(200))));
    }

    #[test]
    fn a_good_hello_passes() {
        hello().validate().unwrap();
        let mut h = hello();
        h.start = crate::PERSONAL_START_URL.into();
        h.validate().unwrap();
    }

    #[test]
    fn bad_hellos_are_refused() {
        type Change = Box<dyn Fn(&mut Hello)>;
        let cases: Vec<Change> = vec![
            Box::new(|h| h.v = 2),
            Box::new(|h| (h.forget, h.probe) = (true, true)),
            Box::new(|h| (h.forget, h.stats) = (true, true)),
            Box::new(|h| h.user = "Bart".into()),
            Box::new(|h| h.user = "../x".into()),
            Box::new(|h| h.user = String::new()),
            Box::new(|h| h.user = "a".repeat(MAX_USER + 1)),
            Box::new(|h| h.pass = String::new()),
            Box::new(|h| h.pass = "x".repeat(MAX_PASSWORD + 1)),
            Box::new(|h| h.label = "a/b".into()),
            Box::new(|h| h.label = "..".into()),
            Box::new(|h| h.label = "CON".into()),
            Box::new(|h| h.label = "com1".into()),
            Box::new(|h| h.user = "bart.".into()),
            Box::new(|h| h.user = "nul".into()),
            Box::new(|h| h.start = "http://outlook.office.com/mail/".into()),
            Box::new(|h| h.start = "https://evil.example/".into()),
            Box::new(|h| h.start = "https://user:pw@outlook.office.com/".into()),
            Box::new(|h| h.start = "file:///etc/passwd".into()),
            Box::new(|h| h.start = "https://outlook.office.com/ x".into()),
        ];
        for (i, change) in cases.iter().enumerate() {
            let mut h = hello();
            change(&mut h);
            assert!(h.validate().is_err(), "case {i} passed");
        }
    }

    #[test]
    fn debug_never_shows_the_password() {
        let text = format!("{:?}", hello());
        assert!(!text.contains("horse"));
        assert!(text.contains("bart"));
    }

    #[test]
    fn stats_is_only_sent_when_asked() {
        let plain = serde_json::to_string(&hello()).unwrap();
        assert!(!plain.contains("stats"), "{plain}");
        let mut h = hello();
        h.stats = true;
        let text = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Hello>(&text).unwrap(), h);
    }

    #[test]
    fn forget_is_only_sent_when_asked() {
        // a older gateway refuses a hello with a field it does not know
        let plain = serde_json::to_string(&hello()).unwrap();
        assert!(!plain.contains("forget"), "{plain}");
        // and a older kopermail does not send it
        assert!(!serde_json::from_str::<Hello>(&plain).unwrap().forget);
        let mut h = hello();
        h.forget = true;
        h.validate().unwrap();
        let text = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Hello>(&text).unwrap(), h);
    }

    #[test]
    fn unknown_fields_are_refused() {
        let line = br#"{"v":1,"user":"a","pass":"b","label":"c","headless":true,"start":"x","admin":true}"#;
        assert!(serde_json::from_slice::<Hello>(line).is_err());
    }

    #[test]
    fn reply_round_trip() {
        for r in [
            Reply::Ok,
            Reply::Denied,
            Reply::Locked { retry_secs: 60 },
            Reply::BadRequest { reason: "x".into() },
            Reply::Failed { reason: "y".into() },
        ] {
            let text = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<Reply>(&text).unwrap(), r);
        }
    }

    #[tokio::test]
    async fn read_line_stops_at_the_newline() {
        let data: &[u8] = b"{\"status\":\"ok\"}\nREST";
        let mut r = data;
        let line = read_line(&mut r, MAX_LINE).await.unwrap();
        assert_eq!(line, b"{\"status\":\"ok\"}");
        assert_eq!(r, b"REST");
    }

    #[tokio::test]
    async fn read_line_refuses_long_lines_and_eof() {
        let long = vec![b'a'; MAX_LINE + 10];
        let mut r = long.as_slice();
        assert!(read_line(&mut r, MAX_LINE).await.is_err());
        let mut r: &[u8] = b"no newline";
        assert!(read_line(&mut r, MAX_LINE).await.is_err());
    }
}
