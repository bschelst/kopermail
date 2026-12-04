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

/// The mail without its Bcc header (the Bcc people get it, nobody sees them).
fn without_bcc(raw: &[u8]) -> Vec<u8> {
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(raw.len(), |i| i + 2);
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut out = String::new();
    let mut skipping = false;
    for line in head.split_inclusive("\r\n") {
        let cont = line.starts_with([' ', '\t']);
        if !cont {
            skipping = line.to_ascii_lowercase().starts_with("bcc:");
        }
        if !skipping {
            out.push_str(line);
        }
    }
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(&raw[end..]);
    bytes
}

/// A whole mime mail as it is (a PGP mail): the people from its headers, Bcc only in the
/// envelope. The sent bytes back, for Sent.
pub async fn send_raw(account: &Account, login: &Login, raw: &[u8]) -> Result<Vec<u8>> {
    let m = mail_parser::MessageParser::default()
        .parse(raw)
        .context("the mail can not be read")?;
    let addrs = |l: Option<mail_parser::AddressList<'_>>| -> Vec<lettre::Address> {
        l.map(|l| {
            l.mailboxes()
                .filter_map(|x| x.address()?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
    };
    let mut to = addrs(m.to());
    to.extend(addrs(m.cc()));
    to.extend(addrs(m.bcc()));
    if to.is_empty() {
        bail!("add at least one recipient");
    }
    let from: lettre::Address = account
        .address
        .parse()
        .context("the account address is not valid")?;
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
    transport(account, login)?
        .send(m.clone())
        .await
        .context("the mail server did not take the mail (smtp)")?;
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
}
