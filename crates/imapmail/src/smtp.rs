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
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_rustls::rustls::pki_types::ServerName;

use crate::auth::Login;
use crate::conn::Account;

const SEND_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

fn credentials(account: &Account, login: &Login) -> (Credentials, bool) {
    let (secret, oauth) = match login {
        Login::Password(p) => (p.clone(), false),
        Login::Bearer(t) => (t.clone(), true),
    };
    (Credentials::new(account.username.clone(), secret), oauth)
}

fn transport(account: &Account, login: &Login) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let (creds, oauth) = credentials(account, login);
    let b = if account.smtp_port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&account.smtp_host)?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&account.smtp_host)?
    }
    .port(account.smtp_port)
    .credentials(creds)
    .timeout(Some(SEND_WAIT));
    // a google token only goes as XOAUTH2, never as a plain password
    Ok(if oauth {
        b.authentication(vec![Mechanism::Xoauth2]).build()
    } else {
        b.build()
    })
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

/// Send over the socks5 proxy. Same rules as the direct way: 465 is tls from the
/// start, else STARTTLS is required. The certificate is checked for the real smtp
/// host, never for the proxy.
async fn send_over_proxy(
    account: &Account,
    login: &Login,
    envelope: &Envelope,
    bytes: &[u8],
) -> Result<()> {
    let host = account.smtp_host.clone();
    let hello = ClientId::default();
    let tcp = netproxy::connect_tcp(&host, account.smtp_port)
        .await
        .context("no connection to the smtp server over the proxy")?;
    let mut conn = if account.smtp_port == 465 {
        let name = ServerName::try_from(host.clone()).context("bad server name")?;
        let tls = crate::conn::tls()?
            .connect(name, tcp)
            .await
            .context("tls to the smtp server failed")?;
        AsyncSmtpConnection::connect_with_transport(Box::new(ProxiedTls(tls)), &hello).await?
    } else {
        let mut c = AsyncSmtpConnection::connect_with_transport(Box::new(tcp), &hello).await?;
        c.starttls(TlsParameters::new(host)?, &hello).await?;
        c
    };
    let (creds, oauth) = credentials(account, login);
    // a google token only goes as XOAUTH2, like in transport()
    let mechanisms: &[Mechanism] = if oauth {
        &[Mechanism::Xoauth2]
    } else {
        DEFAULT_MECHANISMS
    };
    conn.auth(mechanisms, &creds).await?;
    conn.send(envelope, bytes).await?;
    let _ = conn.quit().await;
    Ok(())
}

/// over the proxy with the same time limit as the direct transport
async fn send_over_proxy_timed(
    account: &Account,
    login: &Login,
    envelope: &Envelope,
    bytes: &[u8],
) -> Result<()> {
    tokio::time::timeout(SEND_WAIT, send_over_proxy(account, login, envelope, bytes))
        .await
        .context("the smtp server over the proxy is too slow")?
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
    if over_proxy() {
        send_over_proxy_timed(account, login, &envelope, &bytes)
            .await
            .context("the mail server did not take the mail (smtp)")?;
    } else {
        transport(account, login)?
            .send_raw(&envelope, &bytes)
            .await
            .context("the mail server did not take the mail (smtp)")?;
    }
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
    let why = || format!("the mail server did not take the mail from {from} (smtp)");
    if over_proxy() {
        send_over_proxy_timed(account, login, m.envelope(), &m.formatted())
            .await
            .with_context(why)?;
    } else {
        transport(account, login)?
            .send(m.clone())
            .await
            .with_context(why)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
