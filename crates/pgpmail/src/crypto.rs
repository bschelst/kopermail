// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Sign, encrypt, decrypt and check signatures with rpgp. Every function takes and gives
//! armored text, like it goes into a mail.

use anyhow::{Context, Result, bail};
use pgp::composed::{
    ArmorOptions, Deserializable, DetachedSignature, Message, MessageBuilder, SignedPublicKey,
    SignedSecretKey,
};
use pgp::crypto::hash::HashAlgorithm;
use pgp::crypto::sym::SymmetricKeyAlgorithm;
use pgp::types::{KeyDetails as _, Password, SigningKey};
use std::io::Read as _;

use crate::validity::{Use, Who, good_signer};

/// a mail part bigger than this is not decrypted (memory)
const MAX_MESSAGE: usize = 60 * 1024 * 1024;
/// what a decrypted (and unpacked) mail may grow to: a small compressed message can
/// unpack to gigabytes, it stops here iso eating the memory
const MAX_PLAIN: usize = 256 * 1024 * 1024;
/// this many signatures of one message are tried
const MAX_SIGNATURES: usize = 8;

/// The part of my key that signs: the newest signing subkey that is good now, else the
/// primary when that one may sign. Many people keep the primary for certifying only, a
/// signature of that one is refused by every reader, our own too.
fn signing_key(secret: &SignedSecretKey) -> Result<&dyn SigningKey> {
    let public = secret.to_public_key();
    let now = crate::validity::now_secs();
    let sub = public
        .public_subkeys
        .iter()
        .filter(|s| crate::validity::subkey_ok(&public, s, now, Use::Sign))
        .max_by_key(|s| s.key.created_at().as_secs())
        .and_then(|p| {
            let wanted = p.key.fingerprint();
            secret.secret_subkeys.iter().find(|s| s.key.fingerprint() == wanted)
        });
    if let Some(s) = sub {
        return Ok(&s.key);
    }
    if crate::validity::primary_may_sign(&public) && crate::validity::primary_ok(&public, now) {
        return Ok(&secret.primary_key);
    }
    bail!("your PGP key can not sign: it has no signing key that is valid now (expired, revoked, or for certifying only)")
}

/// A detached signature over `data` (the signed part of a multipart/signed).
pub fn sign_detached(data: &[u8], secret: &SignedSecretKey) -> Result<String> {
    let sig = DetachedSignature::sign_binary_data(
        rand::thread_rng(),
        &Box::new(signing_key(secret)?),
        &Password::empty(),
        HashAlgorithm::Sha256,
        data,
    )
    .context("signing failed")?;
    Ok(sig.to_armored_string(ArmorOptions::default())?)
}

/// The key of `keys` that made this signature, None when none of them did. A revoked
/// key, or one that was expired when it signed, or a subkey without the sign flag or of a
/// revoked primary counts not: the mail shows then as not verified iso a good signer
/// With the key also the time it was signed (seconds since 1970).
pub fn verify_detached<'k>(
    data: &[u8],
    signature: &str,
    keys: &'k [SignedPublicKey],
) -> Option<(&'k SignedPublicKey, u32)> {
    let (sig, _) = DetachedSignature::from_armor_single(std::io::Cursor::new(signature)).ok()?;
    keys.iter().find_map(|k| {
        good_signer(k, |who| {
            let ok = match who {
                Who::Primary(p) => sig.verify(p, data),
                Who::Sub(s) => sig.verify(s, data),
            };
            ok.ok().map(|()| &sig.signature)
        })
        .map(|at| (k, at))
    })
}

/// Encrypt `data` to every recipient (and signed by `signer` when given), armored.
pub fn encrypt(
    data: &[u8],
    recipients: &[SignedPublicKey],
    signer: Option<&SignedSecretKey>,
) -> Result<String> {
    if recipients.is_empty() {
        bail!("no keys to encrypt to");
    }
    let mut rng = rand::thread_rng();
    let mut builder = MessageBuilder::from_bytes("", data.to_vec())
        .seipd_v1(&mut rng, SymmetricKeyAlgorithm::AES256);
    let now = crate::validity::now_secs();
    for r in recipients {
        // the newest subkey that may encrypt now: bound, not revoked, encrypt flag, not
        // expired, of a primary that is still good. A key without one can not get the mail
        let sub = r
            .public_subkeys
            .iter()
            .filter(|s| s.key.algorithm().can_encrypt())
            .filter(|s| crate::validity::subkey_ok(r, s, now, Use::Encrypt))
            .max_by_key(|s| s.key.created_at().as_secs())
            .with_context(|| "a key of a recipient can not encrypt (revoked, expired or no encryption key)")?;
        builder
            .encrypt_to_key(&mut rng, sub)
            .context("encrypting to a key failed")?;
    }
    if let Some(s) = signer {
        builder.sign(signing_key(s)?, Password::empty(), HashAlgorithm::Sha256);
    }
    Ok(builder.to_armored_string(&mut rng, ArmorOptions::default())?)
}

/// What came out of an encrypted part.
pub struct Decrypted<'k> {
    pub data: Vec<u8>,
    /// the good key of `keys` that signed it
    pub signer: Option<&'k SignedPublicKey>,
    /// when that key signed it, seconds since 1970
    pub signed_at: Option<u32>,
    /// there was a signature in it, also when no known key made it (or it was revoked)
    pub signed: bool,
}

/// Decrypt with my secret key; the plain bytes, and which of `keys` signed it (if any).
pub fn decrypt<'k>(
    armored: &str,
    secret: &SignedSecretKey,
    keys: &'k [SignedPublicKey],
) -> Result<Decrypted<'k>> {
    if armored.len() > MAX_MESSAGE {
        bail!("the encrypted part is too big");
    }
    // without the error of the parser, that one has the whole message in it as numbers
    let (msg, _) = Message::from_string(armored).map_err(|_| anyhow::anyhow!("not a PGP message"))?;
    let mut plain = msg
        .decrypt(&Password::empty(), secret)
        .context("this mail is not encrypted to your key")?;
    if plain.is_compressed() {
        plain = plain
            .decompress()
            .context("the mail could not be unpacked")?;
    }
    // read through a limit, see MAX_PLAIN. One byte more then the limit says it was too big
    let mut data = Vec::new();
    (&mut plain)
        .take(MAX_PLAIN as u64 + 1)
        .read_to_end(&mut data)
        .context("the mail could not be read")?;
    if data.len() > MAX_PLAIN {
        bail!("the decrypted mail is too big");
    }
    // the same checks as a detached signature: revoked or expired keys count not. Every
    // signature in it is tried, the known signer is not always the first one
    let found = keys.iter().find_map(|k| {
        (0..MAX_SIGNATURES).find_map(|i| {
            good_signer(k, |who| match who {
                Who::Primary(p) => plain.verify_nested_explicit(i, p).ok(),
                Who::Sub(s) => plain.verify_nested_explicit(i, s).ok(),
            })
            .map(|at| (k, at))
        })
    });
    let (signer, signed_at) = (found.map(|f| f.0), found.map(|f| f.1));
    let signed = plain.is_signed();
    Ok(Decrypted { data, signer, signed_at, signed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys;

    #[test]
    fn encrypt_sign_decrypt_verify() {
        let (a_sec, a_pub, _) = keys::generate("Ann", "ann@example.com").unwrap();
        let (b_sec, b_pub, _) = keys::generate("Bob", "bob@example.com").unwrap();
        let (a_sec, a_pub) = (
            keys::secret_key(&a_sec).unwrap(),
            keys::public_key(&a_pub).unwrap(),
        );
        let (b_sec, b_pub) = (
            keys::secret_key(&b_sec).unwrap(),
            keys::public_key(&b_pub).unwrap(),
        );
        let text = b"Content-Type: text/plain\r\n\r\nsecret lunch\r\n";
        let armored = encrypt(text, std::slice::from_ref(&b_pub), Some(&a_sec)).unwrap();
        assert!(armored.contains("BEGIN PGP MESSAGE"));
        let keys = [a_pub.clone()];
        let d = decrypt(&armored, &b_sec, &keys).unwrap();
        assert_eq!(d.data, text);
        assert!(d.signer.is_some() && d.signed, "Ann's signature is found");
        // Ann can not read what was only for Bob
        assert!(decrypt(&armored, &a_sec, &keys).is_err());
        // a detached signature checks, and fails on changed data
        let sig = sign_detached(text, &a_sec).unwrap();
        assert!(verify_detached(text, &sig, &keys).is_some());
        assert!(verify_detached(b"changed", &sig, &keys).is_none());
    }
}
