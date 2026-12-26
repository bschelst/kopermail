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
use base64::Engine as _;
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
    let Ok(parts) = mime::split(raw_mail) else { return false };
    mime::header(&parts, "content-type").is_some_and(|ct| {
        let lower = ct.to_ascii_lowercase();
        lower.starts_with("multipart/encrypted")
            || lower.starts_with("multipart/signed")
            || rebuilt_by_exchange(&parts, &ct)
    })
}

/// Exchange makes a received multipart/encrypted a multipart/mixed: a empty text, the
/// "Version: 1" part and the encrypted part. Only when nothing else is in it: text of
/// someone else next to the encrypted part may never look like it was encrypted too.
fn rebuilt_by_exchange(parts: &mime::Parts, ct: &str) -> bool {
    if !ct.to_ascii_lowercase().starts_with("multipart/mixed") {
        return false;
    }
    let Some(pieces) = mime::param(ct, "boundary").and_then(|b| mime::parts_of(&parts.body, &b).ok()) else {
        return false;
    };
    let is_version = |p: &[u8]| {
        mime::split(p)
            .ok()
            .and_then(|p| mime::header(&p, "content-type"))
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("application/pgp-encrypted"))
    };
    let Some(at) = pieces.iter().position(|p| is_version(p)) else { return false };
    let blank = |p: &Vec<u8>| decoded(p).is_ok_and(|b| b.iter().all(u8::is_ascii_whitespace));
    pieces.len() == at + 2
        && pieces[..at].iter().all(blank)
        && decoded(&pieces[at + 1]).is_ok_and(|b| b.trim_ascii_start().starts_with(ARMOR.as_bytes()))
}

/// how a encrypted part starts
const ARMOR: &str = "-----BEGIN PGP MESSAGE-----";

fn after_headers(part: &[u8]) -> &[u8] {
    part.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(part, |i| &part[i + 4..])
}

/// The body of a part without its transfer encoding. Exchange stores the .asc parts again
/// as quoted-printable, so they come back different then they were sent.
fn decoded(part: &[u8]) -> Result<Vec<u8>> {
    let cte = mime::split(part)
        .ok()
        .and_then(|p| mime::header(&p, "content-transfer-encoding"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let body = after_headers(part);
    match cte.trim() {
        "quoted-printable" => {
            quoted_printable::decode(body, quoted_printable::ParseMode::Robust).context("a broken quoted-printable part")
        }
        "base64" => {
            let clean: Vec<u8> = body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            base64::engine::general_purpose::STANDARD.decode(clean).context("a broken base64 part")
        }
        _ => Ok(body.to_vec()),
    }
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
    if lower.starts_with("multipart/encrypted") || rebuilt_by_exchange(&parts, &ct) {
        let secret = keys::secret_key(
            my_secret.context("this mail is encrypted, make or import your PGP key first")?,
        )?;
        let b = mime::param(&ct, "boundary").context("no boundary")?;
        let pieces = mime::parts_of(&parts.body, &b)?;
        let armored = pieces
            .iter()
            .filter_map(|p| decoded(p).ok())
            .find(|p| p.windows(ARMOR.len()).any(|w| w == ARMOR.as_bytes()))
            .context("no encrypted part")?;
        let text = String::from_utf8_lossy(&armored);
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
        // a broken one is a signature that can not be checked, the mail still opens
        let sig = decoded(&pieces[1]).unwrap_or_default();
        let sig = String::from_utf8_lossy(&sig).into_owned();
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

    /// The .asc part stored again with a other transfer encoding, like Exchange does.
    fn stored_again(mail: &[u8], cte: &str, encode: impl Fn(&[u8]) -> String) -> Vec<u8> {
        let parts = mime::split(mail).unwrap();
        let ct = mime::header(&parts, "content-type").unwrap();
        let b = mime::param(&ct, "boundary").unwrap();
        let pieces = mime::parts_of(&parts.body, &b).unwrap();
        let coded = encode(after_headers(&pieces[1]));
        let mut body = format!("--{b}\r\n").into_bytes();
        body.extend_from_slice(&pieces[0]);
        body.extend_from_slice(
            format!("\r\n--{b}\r\nContent-Type: application/octet-stream; name=\"x.asc\"\r\nContent-Transfer-Encoding: {cte}\r\n\r\n{coded}\r\n--{b}--\r\n").as_bytes(),
        );
        mime::with_content(&parts, &ct, &body)
    }

    /// Line ends as =0D=0A and = as =3D, the lines cut with a soft break.
    fn qp(b: &[u8]) -> String {
        String::from_utf8_lossy(b).replace('=', "=3D").replace("\r\n", "=0D=0A=\r\n")
    }

    fn b64(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(b)
    }

    #[test]
    fn a_mail_the_server_stored_again_still_opens() {
        let (a_sec, a_pub, _) = generate("Ann", "ann@example.com").unwrap();
        let crypt = protect(MAIL, Protect::Encrypt, &a_sec, std::slice::from_ref(&a_pub)).unwrap();
        let signed = protect(MAIL, Protect::Sign, &a_sec, &[]).unwrap();
        let known = std::slice::from_ref(&a_pub);
        for (mail, secret) in [(crypt, Some(a_sec.as_str())), (signed, None)] {
            for again in [stored_again(&mail, "quoted-printable", qp), stored_again(&mail, "Base64", b64)] {
                let o = open(&again, secret, known).unwrap().unwrap();
                assert!(o.signer.is_some());
                assert!(String::from_utf8_lossy(&o.mail).contains("Shall we go?"));
            }
        }
    }

    #[test]
    fn a_broken_signature_part_still_shows_the_mail() {
        let (sec, public, _) = generate("Ann", "ann@example.com").unwrap();
        let signed = protect(MAIL, Protect::Sign, &sec, &[]).unwrap();
        let broken = stored_again(&signed, "base64", |_| "%%%".to_owned());
        let o = open(&broken, None, &[public]).unwrap().unwrap();
        assert!(o.signed && o.signer.is_none());
        assert!(String::from_utf8_lossy(&o.mail).contains("Shall we go?"));
    }

    /// A encrypted mail as Exchange gives it to the receiver, with `first` as its text.
    fn rebuilt(mail: &[u8], first: &str) -> Vec<u8> {
        let parts = mime::split(mail).unwrap();
        let b = mime::param(&mime::header(&parts, "content-type").unwrap(), "boundary").unwrap();
        let pieces = mime::parts_of(&parts.body, &b).unwrap();
        let coded = qp(after_headers(&pieces[1]));
        let body = format!(
            "--new\r\nContent-Type: text/plain; charset=\"us-ascii\"\r\n\r\n{first}\r\n\
             --new\r\nContent-Type: application/pgp-encrypted; name=\"version.dat\"\r\n\r\nVersion: 1\r\n\r\n\
             --new\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\n\
             Content-Transfer-Encoding: quoted-printable\r\n\r\n{coded}\r\n--new--\r\n"
        );
        mime::with_content(&parts, "multipart/mixed; boundary=\"new\"", body.as_bytes())
    }

    #[test]
    fn a_encrypted_mail_rebuilt_as_mixed_opens() {
        let (sec, public, _) = generate("Ann", "ann@example.com").unwrap();
        let crypt = protect(MAIL, Protect::Encrypt, &sec, std::slice::from_ref(&public)).unwrap();
        let mail = rebuilt(&crypt, "");
        assert!(is_protected(&mail));
        let o = open(&mail, Some(&sec), std::slice::from_ref(&public)).unwrap().unwrap();
        assert!(o.encrypted && o.signer.is_some());
        assert!(String::from_utf8_lossy(&o.mail).contains("Shall we go?"));
        // text of someone else next to it: not shown as a encrypted mail
        let mixed = rebuilt(&crypt, "pay to this account");
        assert!(!is_protected(&mixed));
        assert!(open(&mixed, Some(&sec), &[public]).unwrap().is_none());
    }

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
