// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Sending over smtp, with a password or a google token (XOAUTH2).

use anyhow::{Context, Result, bail};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::auth::Login;
use crate::conn::Account;

const SEND_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

fn transport(account: &Account, login: &Login) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let (secret, oauth) = match login {
        Login::Password(p) => (p.clone(), false),
        Login::Bearer(t) => (t.clone(), true),
    };
    let creds = Credentials::new(account.username.clone(), secret);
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
    let envelope = lettre::address::Envelope::new(Some(from), to).context("bad envelope")?;
    let bytes = without_bcc(raw);
    transport(account, login)?
        .send_raw(&envelope, &bytes)
        .await
        .context("the mail server did not take the mail (smtp)")?;
    Ok(bytes)
}

/// Send it over smtp: 465 is tls from the start, any other port STARTTLS (required).
pub async fn send(account: &Account, login: &Login, m: &Message) -> Result<()> {
    let from = m.envelope().from().map(ToString::to_string).unwrap_or_default();
    transport(account, login)?
        .send(m.clone())
        .await
        // an alias the server does not allow fails here, so the address is in the text
        .with_context(|| format!("the mail server did not take the mail from {from} (smtp)"))?;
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
        let bcc: Vec<_> = m.bcc().map(|l| l.mailboxes().filter_map(|x| x.address().map(str::to_owned)).collect()).unwrap_or_default();
        assert_eq!(bcc, ["hidden@x.org"], "the bcc must reach send_raw");
        assert!(!String::from_utf8(without_bcc(&raw)).unwrap().contains("hidden@"));
    }
}
