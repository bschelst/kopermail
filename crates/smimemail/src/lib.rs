// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! S/MIME for mail (RFC 8551): sign (multipart/signed, application/pkcs7-signature,
//! SHA-256) and encrypt (application/pkcs7-mime enveloped-data, AES-256-CBC, RSA key
//! transport), open both, read .p12 files. Pure Rust, no OpenSSL.
//!
//! The mime part works like pgpmail: the content of a mail (its Content-* headers and
//! body) is lifted out, protected, and put back; From, To, Subject stay.

mod ber;
mod cert;
mod envelope;
mod identity;
mod sign;
pub mod demo;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use pgpmail::mime;

pub use cert::{CertInfo, MAX_CERT_FILE, check_chain, fingerprint, info as cert_info, read_certs, to_pem};
pub use identity::{Identity, ImportError, MAX_P12_FILE, import_p12};

/// a mail bigger than this is not opened here
const MAX_MAIL: usize = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protect {
    Sign,
    Encrypt,
    /// signed inside, then encrypted (what Outlook does)
    SignEncrypt,
}

/// Can a mail be encrypted to someone, by what we know of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientState {
    /// a valid certificate we can encrypt to
    Ready,
    /// a certificate, but it ran out
    Expired,
    /// a certificate that can not encrypt (not RSA, not for mail)
    Unusable,
    /// no certificate known
    Missing,
}

pub fn recipient_state(cert: Option<&CertInfo>, now: i64) -> RecipientState {
    match cert {
        None => RecipientState::Missing,
        Some(c) if !c.can_encrypt => RecipientState::Unusable,
        Some(c) if !c.valid_at(now) => RecipientState::Expired,
        Some(_) => RecipientState::Ready,
    }
}

fn b64_lines(data: &[u8]) -> String {
    let text = base64::engine::general_purpose::STANDARD.encode(data);
    let mut out = String::with_capacity(text.len() + text.len() / 38);
    for (i, ch) in text.chars().enumerate() {
        if i > 0 && i % 76 == 0 {
            out.push_str("\r\n");
        }
        out.push(ch);
    }
    out.push_str("\r\n");
    out
}

/// Sign and/or encrypt a whole mail. `recipients`: their certificates (DER), every
/// one of them is needed for encrypt. I always get a copy too (for Sent).
pub fn protect(raw_mail: &[u8], how: Protect, me: &Identity, recipients: &[Vec<u8>]) -> Result<Vec<u8>> {
    let parts = mime::split(raw_mail)?;
    let content = mime::entity(&parts);
    let signed = match how {
        Protect::Sign | Protect::SignEncrypt => {
            let sig = sign::sign_detached(&content, me)?;
            let b = mime::boundary();
            let mut body = format!("This is a cryptographically signed message in MIME format.\r\n\r\n--{b}\r\n").into_bytes();
            body.extend_from_slice(&content);
            body.extend_from_slice(
                format!(
                    "\r\n--{b}\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
                     Content-Transfer-Encoding: base64\r\n\
                     Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\
                     Content-Description: S/MIME Cryptographic Signature\r\n\r\n{}\r\n--{b}--\r\n",
                    b64_lines(&sig)
                )
                .as_bytes(),
            );
            let ct = format!("multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"{b}\"");
            Some((ct, body))
        }
        Protect::Encrypt => None,
    };
    if how == Protect::Sign {
        let (ct, body) = signed.context("signing failed")?;
        return Ok(mime::with_content(&parts, &ct, &body));
    }
    if recipients.is_empty() {
        bail!("no recipients to encrypt to");
    }
    let inner = match signed {
        Some((ct, body)) => {
            let mut e = format!("Content-Type: {ct}\r\n\r\n").into_bytes();
            e.extend_from_slice(&body);
            e
        }
        None => content,
    };
    let mut to: Vec<Vec<u8>> = Vec::with_capacity(recipients.len() + 1);
    for c in recipients.iter().chain(std::iter::once(&me.cert)) {
        if !to.contains(c) {
            to.push(c.clone());
        }
    }
    let enc = envelope::encrypt(&inner, &to)?;
    // the other content headers ride along in the content type value (with_content only
    // writes that one)
    let ct = "application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\r\n\
              Content-Transfer-Encoding: base64\r\n\
              Content-Disposition: attachment; filename=\"smime.p7m\"\r\n\
              Content-Description: S/MIME Encrypted Message";
    Ok(mime::with_content(&parts, ct, b64_lines(&enc).as_bytes()))
}

/// The signature on a mail, checked.
#[derive(Debug, Clone)]
pub struct Signature {
    /// the signature fits: the mail is as the signer sent it
    pub valid: bool,
    pub signer: Option<CertInfo>,
    /// the signer cert (DER), to keep for sending them encrypted mail
    pub signer_der: Option<Vec<u8>>,
    /// None: chained to a trusted root. Some: why not
    pub untrusted: Option<String>,
    /// why the signature is not valid
    pub problem: Option<String>,
}

/// An S/MIME mail opened: the mail as it was before, and what was on it.
#[derive(Debug, Clone)]
pub struct Opened {
    pub mail: Vec<u8>,
    pub encrypted: bool,
    pub signature: Option<Signature>,
}

fn kind_of(ct: &str) -> Option<&'static str> {
    let lower = ct.to_ascii_lowercase();
    if lower.starts_with("multipart/signed") {
        let proto = mime::param(&lower, "protocol").unwrap_or_default();
        return proto.contains("pkcs7-signature").then_some("signed");
    }
    if lower.starts_with("application/pkcs7-mime") || lower.starts_with("application/x-pkcs7-mime") {
        return Some("p7m");
    }
    if lower.starts_with("application/octet-stream")
        && mime::param(&lower, "name").is_some_and(|n| n.ends_with(".p7m"))
    {
        return Some("p7m");
    }
    None
}

/// Is this an S/MIME mail (signed or encrypted)?
pub fn is_protected(raw_mail: &[u8]) -> bool {
    mime::split(raw_mail)
        .ok()
        .and_then(|p| mime::header(&p, "content-type"))
        .is_some_and(|ct| kind_of(&ct).is_some())
}

/// The body of a part, without its transfer encoding.
fn decoded(parts: &mime::Parts) -> Result<Vec<u8>> {
    let cte = mime::header(parts, "content-transfer-encoding")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let looks_b64 = parts
        .body
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b"+/=\r\n \t".contains(b));
    if cte.contains("base64") || (cte.is_empty() && looks_b64) {
        let clean: Vec<u8> = parts.body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
        return base64::engine::general_purpose::STANDARD
            .decode(&clean)
            .context("a broken base64 part");
    }
    Ok(parts.body.clone())
}

fn checked(c: sign::Checked, now: i64) -> Signature {
    let signer = c.signer.as_deref().and_then(|d| cert::info(d).ok());
    let untrusted = match (&c.signer, c.valid) {
        // the hash of SHA-1 can be forged, so such a signature proves not who sent it
        (Some(_), true) if c.weak => Some("signed with SHA-1, an old hash that can be forged".into()),
        (Some(d), true) => cert::check_chain(d, &c.others, now).err(),
        _ => Some("not checked".into()),
    };
    Signature {
        valid: c.valid,
        signer,
        signer_der: c.signer,
        untrusted,
        problem: c.problem,
    }
}

/// A signature that is there but can not be read (cut off, changed on the way).
fn unreadable(why: &anyhow::Error) -> Signature {
    Signature {
        valid: false,
        signer: None,
        signer_der: None,
        untrusted: Some("not checked".into()),
        problem: Some(format!("the signature could not be read: {why:#}")),
    }
}

/// Open an S/MIME mail: decrypt with my identity, check the signature. `now` in unix
/// seconds (for the certificate dates). None for a mail that is no S/MIME.
pub fn open(raw_mail: &[u8], me: Option<&Identity>, now: i64) -> Result<Option<Opened>> {
    open_at(raw_mail, me, now, 0)
}

fn open_at(raw_mail: &[u8], me: Option<&Identity>, now: i64, depth: usize) -> Result<Option<Opened>> {
    if raw_mail.len() > MAX_MAIL {
        bail!("the mail is too big to open here");
    }
    if depth > MAX_DEPTH {
        return Ok(None);
    }
    let parts = mime::split(raw_mail)?;
    let Some(ct) = mime::header(&parts, "content-type") else {
        return Ok(None);
    };
    match kind_of(&ct) {
        Some("signed") => {
            let b = mime::param(&ct, "boundary").context("no boundary")?;
            let pieces = mime::parts_of(&parts.body, &b)?;
            if pieces.len() < 2 {
                bail!("a signed mail without its signature");
            }
            let sig_part = mime::split(&pieces[1])?;
            let sig = decoded(&sig_part)?;
            let c = sign::verify(&sig, Some(&pieces[0]))?;
            Ok(Some(Opened {
                mail: mime::with_entity(&parts, &pieces[0]),
                encrypted: false,
                signature: Some(checked(c, now)),
            }))
        }
        Some(_) => {
            let data = decoded(&parts)?;
            if is_signed_data(&data) {
                let c = sign::verify(&data, None)?;
                let inner = c.content.clone().unwrap_or_default();
                return Ok(Some(Opened {
                    mail: mime::with_entity(&parts, &inner),
                    encrypted: false,
                    signature: Some(checked(c, now)),
                }));
            }
            let me = me.context("this mail is encrypted, import your S/MIME certificate (.p12) first")?;
            let inner = envelope::decrypt(&data, me)?;
            let mail = mime::with_entity(&parts, &inner);
            // signed inside the encryption (the normal case)
            let signature = match open_at(&mail, Some(me), now, depth + 1) {
                Ok(Some(deeper)) => return Ok(Some(Opened { encrypted: true, ..deeper })),
                // there is a signature but it is broken: that is a warning, not a mail that
                // was never signed
                Err(e) if is_protected(&mail) => Some(unreadable(&e)),
                _ => None,
            };
            Ok(Some(Opened { mail, encrypted: true, signature }))
        }
        None => Ok(None),
    }
}

fn is_signed_data(data: &[u8]) -> bool {
    use der::Decode as _;
    ber::to_der(data)
        .ok()
        .and_then(|d| cms::content_info::ContentInfo::from_der(&d).ok())
        .is_some_and(|ci| ci.content_type == const_oid::db::rfc5911::ID_SIGNED_DATA)
}
