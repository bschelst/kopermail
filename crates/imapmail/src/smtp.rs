// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Sending over smtp, with a password or a google token (XOAUTH2). With a socks5
//! proxy set it goes over that proxy, like imap and pop3.

use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};

use anyhow::{Context, Result, bail};
use lettre::address::Envelope;
use lettre::transport::smtp::authentication::{Credentials, DEFAULT_MECHANISMS, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, AsyncTokioStream, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::Message;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_rustls::rustls::pki_types::ServerName;

use crate::auth::Login;
use crate::conn::Account;

/// connection, tls and login together
const CONNECT_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
/// the mail itself, also a big file over a slow line
const SEND_WAIT: std::time::Duration = std::time::Duration::from_secs(600);
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

fn credentials(account: &Account, login: &Login) -> (Credentials, bool) {
    let (secret, oauth) = match login {
        Login::Password(p) => (p.clone(), false),
        Login::Bearer(t) => (t.clone(), true),
    };
    (Credentials::new(account.username.clone(), secret), oauth)
}

/// How a send ended when it did not work. The difference counts: only the first may be
/// tried again by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// nothing went out (no connection, no login, the server is busy): later again
    NotSent(String),
    /// the server said no for good
    Refused(String),
    /// the server had the mail, or a part of it, and then no answer came. Nobody knows if
    /// it went, and Sent has no copy to look at (we make that one ourself, after)
    Unknown(String),
}

/// What the user reads after `SendError::Unknown`.
pub const MAYBE_SENT: &str = "the mail server did not confirm this mail, it may have gone out already. \
     Ask the receiver or look in the webmail before you send it again";

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::NotSent(why) | SendError::Refused(why) => f.write_str(why),
            SendError::Unknown(_) => f.write_str(MAYBE_SENT),
        }
    }
}

impl std::error::Error for SendError {}

/// The whole chain of an error in one text, for the log and the user.
fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut next = e.source();
    while let Some(s) = next {
        let text = s.to_string();
        if !out.contains(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        next = s.source();
    }
    out
}

/// An error after the login, while the mail itself went over the line.
fn sending_error(e: &lettre::transport::smtp::Error, what: &str) -> SendError {
    let why = format!("{what}: {}", chain(e));
    if e.is_permanent() || e.is_client() {
        SendError::Refused(why)
    } else if e.is_transient() {
        // a 4xx is an answer: the server did not take it
        SendError::NotSent(why)
    } else {
        SendError::Unknown(why)
    }
}

/// The tls of port 465, made by us over the proxy connection. For lettre it is a
/// plain stream then.
#[derive(Debug)]
struct ProxiedTls(tokio_rustls::client::TlsStream<tokio::net::TcpStream>);

impl AsyncRead for ProxiedTls {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProxiedTls {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

impl AsyncTokioStream for ProxiedTls {
    fn peer_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        self.0.get_ref().0.peer_addr()
    }
}

/// True when smtp must go over the socks5 proxy of the user.
fn over_proxy() -> bool {
    netproxy::mail_route(&netproxy::current()).is_some()
}

/// A connection that is logged in, over the socks5 proxy of the user or direct. 465 is tls
/// from the start, else STARTTLS is required. The certificate is checked for the real
/// smtp host, never for the proxy.
async fn open(account: &Account, login: &Login) -> Result<AsyncSmtpConnection> {
    let host = account.smtp_host.clone();
    let hello = ClientId::default();
    let tls_from_start = account.smtp_port == 465;
    let mut conn = if over_proxy() {
        let tcp = netproxy::connect_tcp(&host, account.smtp_port)
            .await
            .context("no connection to the smtp server over the proxy")?;
        if tls_from_start {
            let name = ServerName::try_from(host.clone()).context("bad server name")?;
            let tls = crate::conn::tls()?
                .connect(name, tcp)
                .await
                .context("tls to the smtp server failed")?;
            AsyncSmtpConnection::connect_with_transport(Box::new(ProxiedTls(tls)), &hello).await?
        } else {
            AsyncSmtpConnection::connect_with_transport(Box::new(tcp), &hello).await?
        }
    } else {
        let tls = if tls_from_start { Some(TlsParameters::new(host.clone())?) } else { None };
        let server = (host.as_str(), account.smtp_port);
        AsyncSmtpConnection::connect_tokio1(server, Some(CONNECT_WAIT), &hello, tls, None)
            .await
            .context("no connection to the smtp server")?
    };
    if !tls_from_start {
        conn.starttls(TlsParameters::new(host)?, &hello).await?;
    }
    let (creds, oauth) = credentials(account, login);
    // a google token only goes as XOAUTH2, never as a plain password
    let mechanisms: &[Mechanism] = if oauth {
        &[Mechanism::Xoauth2]
    } else {
        DEFAULT_MECHANISMS
    };
    conn.auth(mechanisms, &creds).await?;
    Ok(conn)
}

/// Two steps on purpose: till the login nothing can have gone out, after that a broken
/// line means that nobody knows.
async fn deliver(
    account: &Account,
    login: &Login,
    envelope: &Envelope,
    bytes: &[u8],
    what: &str,
) -> Result<(), SendError> {
    let conn = tokio::time::timeout(CONNECT_WAIT, open(account, login)).await;
    let mut conn = match conn {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return Err(SendError::NotSent(format!("{what}: {e:#}"))),
        Err(_) => return Err(SendError::NotSent(format!("{what}: the smtp server is too slow"))),
    };
    push(&mut conn, envelope, bytes, what).await
}

/// The mail itself over a connection that is logged in.
async fn push(
    conn: &mut AsyncSmtpConnection,
    envelope: &Envelope,
    bytes: &[u8],
    what: &str,
) -> Result<(), SendError> {
    match tokio::time::timeout(SEND_WAIT, conn.send(envelope, bytes)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            let e = sending_error(&e, what);
            if let SendError::Unknown(why) = &e {
                tracing::warn!("smtp: not known if the mail went: {why}");
            }
            return Err(e);
        }
        Err(_) => {
            tracing::warn!("smtp: no answer in {} s, not known if the mail went", SEND_WAIT.as_secs());
            return Err(SendError::Unknown(format!("{what}: no answer in time")));
        }
    }
    // it went, a slow goodbye changes nothing on that
    let _ = tokio::time::timeout(QUIT_WAIT, conn.quit()).await;
    Ok(())
}

/// The mail without its Bcc header (the Bcc people get it, nobody sees them). Also for a
/// mail with bare LF line ends, else its Bcc list would go to everybody.
fn without_bcc(raw: &[u8]) -> Vec<u8> {
    let crlf = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 2);
    let lf = raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 1);
    // the first empty line ends the headers, whatever its line end
    let end = match (crlf, lf) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b).unwrap_or(raw.len()),
    };
    // on the bytes: a header with 8 bit text stays as it is (no U+FFFD in its place)
    let mut out = Vec::with_capacity(raw.len());
    let mut skipping = false;
    for line in raw[..end].split_inclusive(|b| *b == b'\n') {
        let cont = matches!(line.first(), Some(b' ' | b'\t'));
        if !cont {
            // "Bcc:" and also "Bcc :", which a mail reader still takes as Bcc
            skipping = line
                .iter()
                .position(|b| *b == b':')
                .is_some_and(|i| line[..i].trim_ascii().eq_ignore_ascii_case(b"bcc"));
        }
        if !skipping {
            out.extend_from_slice(line);
        }
    }
    out.extend_from_slice(&raw[end..]);
    out
}

/// A whole mime mail as it is (a PGP mail): the people from its headers, Bcc only in the
/// envelope. The sent bytes back, for Sent.
pub async fn send_raw(account: &Account, login: &Login, raw: &[u8]) -> Result<Vec<u8>> {
    let m = mail_parser::MessageParser::default()
        .parse(raw)
        .context("the mail can not be read")?;
    // an address that can not be used stops the send: else the mail went silently to
    // fewer people then the user picked
    let addrs = |l: Option<mail_parser::AddressList<'_>>| -> Result<Vec<lettre::Address>> {
        let Some(l) = l else { return Ok(Vec::new()) };
        l.mailboxes()
            .filter_map(|x| x.address())
            .map(|a| {
                a.parse::<lettre::Address>()
                    .with_context(|| format!("the address {a} can not be used, check it"))
            })
            .collect()
    };
    let mut to = addrs(m.to())?;
    to.extend(addrs(m.cc())?);
    to.extend(addrs(m.bcc())?);
    if to.is_empty() {
        bail!("add at least one recipient");
    }
    // the From of the mail itself, an alias can be picked there; else the account
    let own = m
        .from()
        .and_then(|l| l.first())
        .and_then(|a| a.address())
        .map(str::to_owned)
        .unwrap_or_else(|| account.address.clone());
    let from: lettre::Address = own.parse().context("the From address is not valid")?;
    let envelope = Envelope::new(Some(from), to).context("bad envelope")?;
    let bytes = without_bcc(raw);
    deliver(account, login, &envelope, &bytes, "the mail server did not take the mail (smtp)").await?;
    Ok(bytes)
}

/// Send it over smtp: 465 is tls from the start, any other port STARTTLS (required).
pub async fn send(account: &Account, login: &Login, m: &Message) -> Result<()> {
    let from = m
        .envelope()
        .from()
        .map(ToString::to_string)
        .unwrap_or_default();
    // an alias the server does not allow fails here, so the address is in the text
    let what = format!("the mail server did not take the mail from {from} (smtp)");
    deliver(account, login, m.envelope(), &m.formatted(), &what).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    /// A small smtp server on one end of a pipe. `last` is its answer after the mail
    /// itself, None closes the line there.
    async fn fake_smtp(stream: tokio::net::TcpStream, rcpt: &'static str, last: Option<&'static str>) -> bool {
        let (r, mut w) = stream.into_split();
        let mut lines = BufReader::new(r).lines();
        w.write_all(b"220 hi\r\n").await.unwrap();
        let mut got_mail = false;
        while let Ok(Some(l)) = lines.next_line().await {
            let cmd = l.to_ascii_uppercase();
            let answer = if cmd.starts_with("EHLO") {
                "250 fake\r\n"
            } else if cmd.starts_with("RCPT") {
                rcpt
            } else if cmd.starts_with("DATA") {
                w.write_all(b"354 go\r\n").await.unwrap();
                while let Ok(Some(l)) = lines.next_line().await {
                    if l == "." {
                        got_mail = true;
                        break;
                    }
                }
                match last {
                    Some(a) => a,
                    None => return got_mail,
                }
            } else {
                "250 ok\r\n"
            };
            if w.write_all(answer.as_bytes()).await.is_err() {
                break;
            }
        }
        got_mail
    }

    async fn push_to(rcpt: &'static str, last: Option<&'static str>) -> (Result<(), SendError>, bool) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            fake_smtp(s, rcpt, last).await
        });
        let tcp = tokio::net::TcpStream::connect(at).await.unwrap();
        let mut conn = AsyncSmtpConnection::connect_with_transport(Box::new(tcp), &ClientId::default())
            .await
            .unwrap();
        let envelope = Envelope::new(
            Some("a@example.com".parse().unwrap()),
            vec!["b@example.com".parse().unwrap()],
        )
        .unwrap();
        let got = push(&mut conn, &envelope, b"Subject: x\r\n\r\nhello\r\n", "not taken").await;
        drop(conn);
        (got, server.await.unwrap())
    }

    const OK: &str = "250 ok\r\n";

    #[tokio::test]
    async fn a_lost_answer_after_the_mail_is_not_a_plain_failure() {
        let (got, server_has_it) = push_to(OK, None).await;
        assert!(server_has_it);
        let e = got.unwrap_err();
        assert!(matches!(e, SendError::Unknown(_)), "{e:?}");
        assert_eq!(e.to_string(), MAYBE_SENT);
    }

    #[tokio::test]
    async fn an_answer_of_the_server_is_clear() {
        assert!(push_to(OK, Some(OK)).await.0.is_ok());
        let (no, _) = push_to("550 no such user\r\n", Some(OK)).await;
        assert!(matches!(no, Err(SendError::Refused(_))), "{no:?}");
        let (busy, _) = push_to(OK, Some("451 try later\r\n")).await;
        assert!(matches!(busy, Err(SendError::NotSent(_))), "{busy:?}");
    }

    #[test]
    fn bcc_is_taken_out_of_the_headers() {
        let raw = b"From: a@x.org\r\nBcc: secret@x.org,\r\n other@x.org\r\nTo: b@x.org\r\n\r\nBcc: in the body stays\r\n";
        let out = String::from_utf8(without_bcc(raw)).unwrap();
        assert!(!out.contains("secret@") && !out.contains("other@"));
        assert!(out.contains("To: b@x.org") && out.contains("Bcc: in the body stays"));
    }

    #[test]
    fn bcc_is_taken_out_with_bare_lf_too() {
        let raw = b"From: a@x.org\nBCC: secret@x.org\nBcc : also@x.org\nTo: b@x.org\n\nhello\n";
        let out = String::from_utf8(without_bcc(raw)).unwrap();
        assert!(!out.contains("secret@") && !out.contains("also@"), "{out}");
        assert!(out.contains("To: b@x.org\n\nhello"));
    }

    #[test]
    fn a_pgp_or_smime_source_keeps_its_bcc_for_the_envelope() {
        let fields = serde_json::json!({
            "Subject": "hi",
            "ToRecipients": [{"EmailAddress": {"Address": "to@x.org"}}],
            "BccRecipients": [{"EmailAddress": {"Address": "hidden@x.org"}}],
            "Body": {"ContentType": "Text", "Content": "hello"}
        });
        let raw = crate::draft::mime_from_fields("Me", "me@x.org", &fields, Vec::new()).unwrap();
        let m = mail_parser::MessageParser::default().parse(&raw).unwrap();
        let bcc: Vec<_> = m
            .bcc()
            .map(|l| {
                l.mailboxes()
                    .filter_map(|x| x.address().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(bcc, ["hidden@x.org"], "the bcc must reach send_raw");
        assert!(
            !String::from_utf8(without_bcc(&raw))
                .unwrap()
                .contains("hidden@")
        );
    }
}
