// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small pop3 client (RFC 1939, STLS from RFC 2595). Every answer of the server is
//! treated as hostile: lines and mails have a size cap, lists a length cap, and every
//! read has a timeout. The password never goes over a plain connection.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};

/// one line of the server, longer is no pop3
pub const MAX_LINE: usize = 64 * 1024;
/// one mail, bigger ones stay on the server
pub const MAX_MAIL: u64 = 64 * 1024 * 1024;
/// most mails listed, more is no real mailbox
pub const MAX_LISTED: usize = 200_000;
/// a uidl is 1 to 70 printable characters (RFC 1939 7)
const MAX_UIDL: usize = 70;
pub const IO_WAIT: Duration = Duration::from_secs(60);

pub struct Client<S> {
    io: BufReader<S>,
}

/// What a server line is allowed to show in an error: short and printable.
fn shown(b: &[u8]) -> String {
    String::from_utf8_lossy(b)
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect()
}

/// A command argument we made or the user typed: no line breaks, no nul.
fn safe_arg(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && !s.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
}

pub fn valid_uidl(u: &str) -> bool {
    !u.is_empty() && u.len() <= MAX_UIDL && u.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

impl<S: AsyncRead + AsyncWrite + Unpin> Client<S> {
    /// A connection where the greeting was read already (after STLS there is none).
    pub fn new(stream: S) -> Self {
        Self {
            io: BufReader::new(stream),
        }
    }

    /// Read the greeting (+OK) of a fresh connection.
    pub async fn greet(stream: S) -> Result<Self> {
        let mut c = Self::new(stream);
        c.status().await.context("no pop3 greeting")?;
        Ok(c)
    }

    /// One line without the line end, cut off at MAX_LINE (then an error).
    async fn line(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let buf = tokio::time::timeout(IO_WAIT, self.io.fill_buf())
                .await
                .context("the pop3 server did not answer in time")??;
            if buf.is_empty() {
                bail!("the pop3 server closed the connection");
            }
            let (used, done) = match buf.iter().position(|b| *b == b'\n') {
                Some(i) => (i + 1, true),
                None => (buf.len(), false),
            };
            out.extend_from_slice(&buf[..used]);
            self.io.consume(used);
            if out.len() > MAX_LINE {
                bail!("the pop3 server sent a line that is too long");
            }
            if done {
                while matches!(out.last(), Some(b'\n' | b'\r')) {
                    out.pop();
                }
                return Ok(out);
            }
        }
    }

    /// +OK gives the rest of the line, -ERR (a Refused) or anything else is an error.
    async fn status(&mut self) -> Result<String> {
        let l = self.line().await?;
        if let Some(rest) = l.strip_prefix(b"+OK") {
            return Ok(shown(rest).trim().to_owned());
        }
        if let Some(rest) = l.strip_prefix(b"-ERR") {
            return Err(Refused(shown(rest).trim().to_owned()).into());
        }
        bail!("the pop3 server gave an odd answer: {}", shown(&l));
    }

    async fn send(&mut self, cmd: &str) -> Result<()> {
        if cmd.contains(['\r', '\n', '\0']) {
            bail!("bad pop3 command");
        }
        let io = self.io.get_mut();
        tokio::time::timeout(IO_WAIT, async {
            io.write_all(cmd.as_bytes()).await?;
            io.write_all(b"\r\n").await?;
            io.flush().await
        })
        .await
        .context("the pop3 server did not take the command in time")??;
        Ok(())
    }

    async fn command(&mut self, cmd: &str) -> Result<String> {
        self.send(cmd).await?;
        self.status().await
    }

    /// The lines of a multi-line answer up to the lone dot, dot-stuffing undone.
    /// More than `cap` bytes together is an error.
    async fn multi(&mut self, cap: u64) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let l = self.line().await?;
            if l == b"." {
                return Ok(out);
            }
            let l = l.strip_prefix(b".").unwrap_or(&l);
            if (out.len() + l.len() + 2) as u64 > cap {
                bail!("the pop3 answer is too big");
            }
            out.extend_from_slice(l);
            out.extend_from_slice(b"\r\n");
        }
    }

    /// STLS: after +OK the stream comes back for the tls handshake. A server that
    /// already sent more (a man in the middle could) is refused.
    pub async fn stls(mut self) -> Result<S> {
        self.command("STLS")
            .await
            .context("the server does not do STLS on this port, use 995")?;
        if !self.io.buffer().is_empty() {
            bail!("the pop3 server sent data before tls, stopped");
        }
        Ok(self.io.into_inner())
    }

    pub async fn login(&mut self, user: &str, password: &str) -> Result<()> {
        if !safe_arg(user) || !safe_arg(password) {
            bail!("the user name or password has characters pop3 can not send");
        }
        self.command(&format!("USER {user}"))
            .await
            .context("login refused: check the user name")?;
        self.command(&format!("PASS {password}"))
            .await
            .context("login refused: check the user name and the password")?;
        Ok(())
    }

    /// (number of mails, total size)
    pub async fn stat(&mut self) -> Result<(u32, u64)> {
        let r = self.command("STAT").await?;
        let mut p = r.split_whitespace();
        let n = p.next().and_then(|x| x.parse().ok());
        let size = p.next().and_then(|x| x.parse().ok());
        match (n, size) {
            (Some(n), Some(s)) => Ok((n, s)),
            _ => bail!("the pop3 server gave a bad STAT answer"),
        }
    }

    /// number -> unique id of every mail. Bad lines are skipped, a uidl seen twice
    /// counts once (the first), so one mail is never fetched twice.
    pub async fn uidl(&mut self) -> Result<Vec<(u32, String)>> {
        self.command("UIDL")
            .await
            .context("the pop3 server has no UIDL, it can not be used")?;
        let body = self.multi(MAX_LISTED as u64 * 80).await?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for line in body.split(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(line);
            let mut p = line.split_whitespace();
            let (Some(n), Some(u)) = (p.next().and_then(|x| x.parse::<u32>().ok()), p.next()) else {
                continue;
            };
            if n == 0 || !valid_uidl(u) || !seen.insert(u.to_owned()) {
                continue;
            }
            out.push((n, u.to_owned()));
            if out.len() >= MAX_LISTED {
                break;
            }
        }
        Ok(out)
    }

    /// number -> size in bytes
    pub async fn list(&mut self) -> Result<HashMap<u32, u64>> {
        self.command("LIST").await?;
        let body = self.multi(MAX_LISTED as u64 * 40).await?;
        let mut out = HashMap::new();
        for line in body.split(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(line);
            let mut p = line.split_whitespace();
            if let (Some(Ok(n)), Some(Ok(s))) = (p.next().map(str::parse::<u32>), p.next().map(str::parse::<u64>)) {
                out.insert(n, s);
            }
            if out.len() >= MAX_LISTED {
                break;
            }
        }
        Ok(out)
    }

    /// The whole mail, at most MAX_MAIL bytes.
    pub async fn retr(&mut self, n: u32) -> Result<Vec<u8>> {
        self.command(&format!("RETR {n}")).await?;
        self.multi(MAX_MAIL).await
    }

    /// Marked for removal, the server removes it at QUIT.
    pub async fn dele(&mut self, n: u32) -> Result<()> {
        self.command(&format!("DELE {n}")).await.map(|_| ())
    }

    /// The end of the session: only now the server removes what got DELE.
    pub async fn quit(&mut self) -> Result<()> {
        self.command("QUIT").await.map(|_| ())
    }
}

/// The server answered -ERR: a clean no, the connection is still in step, so the next
/// command can go. Any other error (a cut line, a time out) leaves it out of step.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the pop3 server said no: {}", self.0)
    }
}

impl std::error::Error for Refused {}
