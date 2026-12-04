// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! PGP for mail: keys, and PGP/MIME (RFC 3156) around a whole mail, so it reads in
//! Thunderbird, GnuPG/mutt, Proton and every other PGP mail program.

mod crypto;
mod keys;
mod validity;
/// also used by the S/MIME crate, the same mime rules
pub mod mime;

use anyhow::{Context, Result, bail};
use pgp::composed::SignedPublicKey;

pub use keys::{KeyInfo, generate, info, public_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protect {
    /// signed, readable by everyone
    Sign,
    /// encrypted to the recipients (and to me, for Sent), signed inside
    Encrypt,
}

fn parse_keys(armored: &[String]) -> Vec<SignedPublicKey> {
    armored
        .iter()
        .filter_map(|k| keys::public_key(k).ok())
        .collect()
}

fn info_of(k: &SignedPublicKey) -> Option<KeyInfo> {
    use pgp::composed::ArmorOptions;
    k.to_armored_string(ArmorOptions::default())
        .ok()
        .and_then(|a| keys::info(&a).ok())
}

/// Sign or encrypt a whole mail (headers and all). `recipients` are the armored public
/// keys of the people it goes to; for Encrypt every one of them must have a key.
pub fn protect(
    raw_mail: &[u8],
    how: Protect,
    my_secret: &str,
    recipients: &[String],
) -> Result<Vec<u8>> {
    let secret = keys::secret_key(my_secret)?;
    let parts = mime::split(raw_mail)?;
    let content = mime::entity(&parts);
    let b = mime::boundary();
    match how {
        Protect::Sign => {
            let sig = crypto::sign_detached(&content, &secret)?;
            let mut body =
                format!("This is an OpenPGP/MIME signed message (RFC 4880 and 3156)\r\n--{b}\r\n")
                    .into_bytes();
            body.extend_from_slice(&content);
            body.extend_from_slice(
                format!(
                    "\r\n--{b}\r\nContent-Type: application/pgp-signature; name=\"signature.asc\"\r\n\
                     Content-Description: OpenPGP digital signature\r\n\
                     Content-Disposition: attachment; filename=\"signature.asc\"\r\n\r\n{sig}\r\n--{b}--\r\n"
                )
                .as_bytes(),
            );
            let ct = format!(
                "multipart/signed; micalg=pgp-sha256; protocol=\"application/pgp-signature\"; boundary=\"{b}\""
            );
            Ok(mime::with_content(&parts, &ct, &body))
        }
        Protect::Encrypt => {
            let mut to = parse_keys(recipients);
            if to.len() != recipients.len() || to.is_empty() {
                bail!("not every recipient has a working PGP key");
            }
            // me too, so the copy in Sent can be read
            to.push(secret.to_public_key());
            let armored = crypto::encrypt(&content, &to, Some(&secret))?;
            let body = format!(
                "This is an OpenPGP/MIME encrypted message (RFC 4880 and 3156)\r\n\
                 --{b}\r\nContent-Type: application/pgp-encrypted\r\n\
                 Content-Description: PGP/MIME version identification\r\n\r\nVersion: 1\r\n\r\n\
                 --{b}\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\n\
                 Content-Description: OpenPGP encrypted message\r\n\
                 Content-Disposition: inline; filename=\"encrypted.asc\"\r\n\r\n{armored}\r\n--{b}--\r\n"
            );
            let ct = format!(
                "multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"{b}\""
            );
            Ok(mime::with_content(&parts, &ct, body.as_bytes()))
        }
    }
}

/// A PGP mail opened: the mail as it was before it was protected, and what was on it.
#[derive(Debug, Clone)]
pub struct Opened {
    pub mail: Vec<u8>,
    pub encrypted: bool,
    /// it carried a signature
    pub signed: bool,
    /// the signature checked with one of the known keys: whose
    pub signer: Option<KeyInfo>,
    /// when that signer signed it, seconds since 1970. An old signed mail can be sent
    /// again by someone else, its date gives that away
    pub signed_at: Option<i64>,
}

/// Is this a PGP/MIME mail (signed or encrypted)?
pub fn is_protected(raw_mail: &[u8]) -> bool {
    mime::split(raw_mail)
        .ok()
        .and_then(|p| mime::header(&p, "content-type"))
        .is_some_and(|ct| {
            let ct = ct.to_ascii_lowercase();
            ct.starts_with("multipart/encrypted") || ct.starts_with("multipart/signed")
        })
}

fn after_headers(part: &[u8]) -> &[u8] {
    part.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(part, |i| &part[i + 4..])
}

/// `mail` is a multipart/signed one
fn is_signed_layer(mail: &[u8]) -> bool {
    mime::split(mail)
        .ok()
        .and_then(|p| mime::header(&p, "content-type"))
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("multipart/signed"))
}

/// Open a PGP/MIME mail: decrypt (with my secret key) and check the signature (with the
/// known public keys). None for a mail that is no PGP/MIME.
pub fn open(raw_mail: &[u8], my_secret: Option<&str>, known: &[String]) -> Result<Option<Opened>> {
    let parts = mime::split(raw_mail)?;
    let Some(ct) = mime::header(&parts, "content-type") else {
        return Ok(None);
    };
    let lower = ct.to_ascii_lowercase();
    let keys = parse_keys(known);
    if lower.starts_with("multipart/encrypted") {
        let secret = keys::secret_key(
            my_secret.context("this mail is encrypted, make or import your PGP key first")?,
        )?;
        let b = mime::param(&ct, "boundary").context("no boundary")?;
        let pieces = mime::parts_of(&parts.body, &b)?;
        let armored = pieces
            .iter()
            .map(|p| after_headers(p))
            .find(|p| p.windows(27).any(|w| w == b"-----BEGIN PGP MESSAGE-----"))
            .context("no encrypted part")?;
        let text = String::from_utf8_lossy(armored);
        let d = crypto::decrypt(&text, &secret, &keys)?;
        let signer = d.signer.and_then(info_of);
        let signed_at = d.signed_at.filter(|_| signer.is_some()).map(i64::from);
        let mail = mime::with_entity(&parts, &d.data);
        // signed as a separate layer inside (some programs do that)
        match open(&mail, None, known) {
            Ok(Some(mut deeper)) if !deeper.encrypted => {
                deeper.encrypted = true;
                return Ok(Some(deeper));
            }
            // a signed layer that could not be read shows as a signature that could not be
            // checked, not as "not signed"
            Err(_) if is_signed_layer(&mail) => {
                return Ok(Some(Opened {
                    mail,
                    encrypted: true,
                    signed: true,
                    signer: None,
                    signed_at: None,
                }));
            }
            _ => {}
        }
        return Ok(Some(Opened {
            mail,
            encrypted: true,
            signed: d.signed || signer.is_some(),
            signer,
            signed_at,
        }));
    }
    if lower.starts_with("multipart/signed") {
        let b = mime::param(&ct, "boundary").context("no boundary")?;
        let pieces = mime::parts_of(&parts.body, &b)?;
        if pieces.len() < 2 {
            bail!("a signed mail without its signature");
        }
        let signed_part = &pieces[0];
        let sig = String::from_utf8_lossy(after_headers(&pieces[1])).into_owned();
        let found = crypto::verify_detached(signed_part, &sig, &keys);
        let signer = found.and_then(|(k, _)| info_of(k));
        let signed_at = found.filter(|_| signer.is_some()).map(|(_, at)| i64::from(at));
        return Ok(Some(Opened {
            mail: mime::with_entity(&parts, signed_part),
            encrypted: false,
            signed: true,
            signer,
            signed_at,
        }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &[u8] = b"From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Lunch\r\n\
MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nShall we go?\r\n";

    #[test]
    fn signed_mail_round_trip() {
        let (a_sec, a_pub, info) = generate("Ann", "ann@example.com").unwrap();
        let signed = protect(MAIL, Protect::Sign, &a_sec, &[]).unwrap();
        assert!(is_protected(&signed));
        let o = open(&signed, None, &[a_pub]).unwrap().unwrap();
        assert!(o.signed && !o.encrypted);
        assert_eq!(o.signer.unwrap().fingerprint, info.fingerprint);
        assert!(String::from_utf8_lossy(&o.mail).contains("Shall we go?"));
        // a changed text: signed, but the signature does not check
        let bad = String::from_utf8(signed)
            .unwrap()
            .replace("Shall we go?", "Shall we pay?");
        let o = open(
            bad.as_bytes(),
            None,
            &[generate("x", "x@example.com").unwrap().1],
        )
        .unwrap()
        .unwrap();
        assert!(o.signed && o.signer.is_none());
    }

    #[test]
    fn encrypted_mail_round_trip() {
        let (a_sec, a_pub, info) = generate("Ann", "ann@example.com").unwrap();
        let (b_sec, b_pub, _) = generate("Bob", "bob@example.com").unwrap();
        let enc = protect(MAIL, Protect::Encrypt, &a_sec, &[b_pub]).unwrap();
        let text = String::from_utf8_lossy(&enc).into_owned();
        assert!(text.contains("multipart/encrypted") && !text.contains("Shall we go?"));
        assert!(text.contains("Subject: Lunch"), "the envelope headers stay");
        let o = open(&enc, Some(&b_sec), std::slice::from_ref(&a_pub))
            .unwrap()
            .unwrap();
        assert!(o.encrypted && o.signed);
        assert_eq!(o.signer.unwrap().fingerprint, info.fingerprint);
        assert!(String::from_utf8_lossy(&o.mail).contains("Shall we go?"));
        // Ann reads her own Sent copy too
        assert!(open(&enc, Some(&a_sec), &[a_pub]).unwrap().is_some());
        // no key for a recipient: refused, not sent plain
        assert!(protect(MAIL, Protect::Encrypt, &a_sec, &["junk".into()]).is_err());
        assert!(open(MAIL, None, &[]).unwrap().is_none());
    }

    /// Files for a check with GnuPG (cargo test -- --ignored, PGP_INTEROP_DIR set).
    #[test]
    #[ignore]
    fn write_files_for_gnupg() {
        let Ok(dir) = std::env::var("PGP_INTEROP_DIR") else {
            return;
        };
        let dir = std::path::Path::new(&dir);
        let (a_sec, a_pub, _) = generate("Ann", "ann@example.com").unwrap();
        let (b_sec, b_pub, _) = generate("Bob", "bob@example.com").unwrap();
        let enc = protect(MAIL, Protect::Encrypt, &a_sec, &[b_pub]).unwrap();
        let parts = mime::split(&enc).unwrap();
        let ct = mime::header(&parts, "content-type").unwrap();
        let b = mime::param(&ct, "boundary").unwrap();
        let pieces = mime::parts_of(&parts.body, &b).unwrap();
        std::fs::write(dir.join("encrypted.asc"), after_headers(&pieces[1])).unwrap();
        let signed = protect(MAIL, Protect::Sign, &a_sec, &[]).unwrap();
        let parts = mime::split(&signed).unwrap();
        let ct = mime::header(&parts, "content-type").unwrap();
        let b = mime::param(&ct, "boundary").unwrap();
        let pieces = mime::parts_of(&parts.body, &b).unwrap();
        std::fs::write(dir.join("signed.txt"), &pieces[0]).unwrap();
        std::fs::write(dir.join("signed.sig"), after_headers(&pieces[1])).unwrap();
        std::fs::write(dir.join("ann_public.asc"), a_pub).unwrap();
        std::fs::write(dir.join("bob_secret.asc"), b_sec).unwrap();
    }
}
