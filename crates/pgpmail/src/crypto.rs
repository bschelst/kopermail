//! Sign, encrypt, decrypt and check signatures with rpgp. Every function takes and gives
//! armored text, like it goes into a mail.

use anyhow::{Context, Result, bail};
use pgp::composed::{
    ArmorOptions, Deserializable, DetachedSignature, Message, MessageBuilder, SignedPublicKey,
    SignedSecretKey,
};
use pgp::crypto::hash::HashAlgorithm;
use pgp::crypto::sym::SymmetricKeyAlgorithm;
use pgp::types::{KeyDetails as _, Password};

/// a mail part bigger than this is not decrypted (memory)
const MAX_MESSAGE: usize = 60 * 1024 * 1024;

/// A detached signature over `data` (the signed part of a multipart/signed).
pub fn sign_detached(data: &[u8], secret: &SignedSecretKey) -> Result<String> {
    let sig = DetachedSignature::sign_binary_data(
        rand::thread_rng(),
        &secret.primary_key,
        &Password::empty(),
        HashAlgorithm::Sha256,
        data,
    )
    .context("signing failed")?;
    Ok(sig.to_armored_string(ArmorOptions::default())?)
}

/// The key of `keys` that made this signature, None when none of them did. A revoked
/// key, or one that was expired when it signed, or a subkey without the sign flag counts
/// not: the mail shows then as not verified iso a good signer
pub fn verify_detached<'k>(
    data: &[u8],
    signature: &str,
    keys: &'k [SignedPublicKey],
) -> Option<&'k SignedPublicKey> {
    let (sig, _) = DetachedSignature::from_armor_single(std::io::Cursor::new(signature)).ok()?;
    let at = crate::validity::made_at(&sig.signature)?;
    keys.iter().find(|k| {
        (crate::validity::primary_ok(k, at) && sig.verify(*k, data).is_ok())
            || k.public_subkeys
                .iter()
                .any(|s| crate::validity::subkey_ok(k, s, at) && sig.verify(s, data).is_ok())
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
    for r in recipients {
        // the subkey that may encrypt; a key without one can not get the mail
        let sub = r
            .public_subkeys
            .iter()
            .find(|s| s.key.algorithm().can_encrypt())
            .with_context(|| "a key of a recipient can not encrypt")?;
        builder
            .encrypt_to_key(&mut rng, sub)
            .context("encrypting to a key failed")?;
    }
    if let Some(s) = signer {
        builder.sign(&s.primary_key, Password::empty(), HashAlgorithm::Sha256);
    }
    Ok(builder.to_armored_string(&mut rng, ArmorOptions::default())?)
}

/// Decrypt with my secret key; the plain bytes, and which of `keys` signed it (if any).
pub fn decrypt<'k>(
    armored: &str,
    secret: &SignedSecretKey,
    keys: &'k [SignedPublicKey],
) -> Result<(Vec<u8>, Option<&'k SignedPublicKey>)> {
    if armored.len() > MAX_MESSAGE {
        bail!("the encrypted part is too big");
    }
    let (msg, _) = Message::from_string(armored).context("not a PGP message")?;
    let mut plain = msg
        .decrypt(&Password::empty(), secret)
        .context("this mail is not encrypted to your key")?;
    if plain.is_compressed() {
        plain = plain
            .decompress()
            .context("the mail could not be unpacked")?;
    }
    let data = plain.as_data_vec().context("the mail could not be read")?;
    let signer = keys.iter().find(|k| {
        plain.verify(*k).is_ok() || k.public_subkeys.iter().any(|s| plain.verify(s).is_ok())
    });
    Ok((data, signer))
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
        let (plain, signer) = decrypt(&armored, &b_sec, &keys).unwrap();
        assert_eq!(plain, text);
        assert!(signer.is_some(), "Ann's signature is found");
        // Ann can not read what was only for Bob
        assert!(decrypt(&armored, &a_sec, &keys).is_err());
        // a detached signature checks, and fails on changed data
        let sig = sign_detached(text, &a_sec).unwrap();
        assert!(verify_detached(text, &sig, &keys).is_some());
        assert!(verify_detached(b"changed", &sig, &keys).is_none());
    }
}
