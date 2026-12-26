// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! OpenPGP keys: make one, read one (armored), the facts the app shows. Keys are made
//! as ed25519 (signing) with a curve25519 subkey (encryption), the kind Thunderbird and
//! GnuPG make too, so every PGP mail program can use them.

use anyhow::{Context, Result, bail};
use pgp::composed::{
    ArmorOptions, Deserializable, EncryptionCaps, KeyType, SecretKeyParamsBuilder, SignedPublicKey,
    SignedSecretKey, SubkeyParamsBuilder,
};
use pgp::crypto::ecc_curve::ECCCurve;
use pgp::types::KeyDetails as _;

/// an armored key bigger than this is no key
const MAX_KEY_TEXT: usize = 512 * 1024;

/// What the app shows about a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    /// upper case hex, no spaces
    pub fingerprint: String,
    /// "Name <address>" of each user id
    pub user_ids: Vec<String>,
    /// the addresses in the user ids, lower case
    pub addresses: Vec<String>,
}

fn address_of(uid: &str) -> Option<String> {
    let a = match (uid.rfind('<'), uid.rfind('>')) {
        (Some(s), Some(e)) if s < e => &uid[s + 1..e],
        _ => uid,
    };
    let a = a.trim().to_ascii_lowercase();
    a.contains('@').then_some(a)
}

fn info_of(key: &SignedPublicKey) -> KeyInfo {
    let user_ids: Vec<String> = key
        .details
        .users
        .iter()
        // taken back by the owner: not an address of this key anymore
        .filter(|u| !u.signatures.iter().any(|s| s.typ() == Some(pgp::packet::SignatureType::CertRevocation)))
        .map(|u| String::from_utf8_lossy(u.id.id()).into_owned())
        .collect();
    let addresses = user_ids.iter().filter_map(|u| address_of(u)).collect();
    KeyInfo {
        fingerprint: hex(key.fingerprint().as_bytes()),
        user_ids,
        addresses,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// A new key pair for "Name <address>": the secret key and the public key, armored.
pub fn generate(name: &str, address: &str) -> Result<(String, String, KeyInfo)> {
    if !address.contains('@') || address.chars().any(char::is_control) {
        bail!("the address looks wrong");
    }
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '<' && *c != '>')
        .collect();
    let uid = if name.trim().is_empty() {
        format!("<{address}>")
    } else {
        format!("{} <{address}>", name.trim())
    };
    let mut params = SecretKeyParamsBuilder::default();
    params
        .key_type(KeyType::Ed25519Legacy)
        .can_certify(true)
        .can_sign(true)
        .primary_user_id(uid)
        .subkey(
            SubkeyParamsBuilder::default()
                .key_type(KeyType::ECDH(ECCCurve::Curve25519Legacy))
                .can_encrypt(EncryptionCaps::All)
                .build()
                .context("subkey settings")?,
        );
    let secret = params
        .build()
        .context("key settings")?
        .generate(rand::thread_rng())
        .context("the key could not be made")?;
    let public = secret.to_public_key();
    let info = info_of(&public);
    Ok((
        secret.to_armored_string(ArmorOptions::default())?,
        public.to_armored_string(ArmorOptions::default())?,
        info,
    ))
}

pub(crate) fn public_key(armored: &str) -> Result<SignedPublicKey> {
    if armored.len() > MAX_KEY_TEXT {
        bail!("that is no key, it is too big");
    }
    let (key, _) = SignedPublicKey::from_string(armored).context("not a public PGP key")?;
    key.verify_bindings()
        .context("the key is broken (its signatures do not check)")?;
    Ok(key)
}

pub(crate) fn secret_key(armored: &str) -> Result<SignedSecretKey> {
    if armored.len() > MAX_KEY_TEXT {
        bail!("that is no key, it is too big");
    }
    let (key, _) = SignedSecretKey::from_string(armored).context("not a secret PGP key")?;
    // kopermail keeps the key in the system keyring and asks no password: a protected key
    // would import fine and fail later at every sign or decrypt with a vague error
    let protected = key.primary_key.secret_params().is_encrypted()
        || key.secret_subkeys.iter().any(|s| s.key.secret_params().is_encrypted());
    if protected {
        bail!(
            "this key has a password. Kopermail keeps your key in the system keyring and \
             can not ask for it, export the key once without password (gpg --export-secret-keys \
             after gpg --passwd with an empty one)"
        );
    }
    Ok(key)
}

/// The facts of an armored public key, also to check it before it is kept.
pub fn info(armored_public: &str) -> Result<KeyInfo> {
    Ok(info_of(&public_key(armored_public)?))
}

/// The public part of a secret key, armored, to give to others.
pub fn public_of(armored_secret: &str) -> Result<(String, KeyInfo)> {
    let public = secret_key(armored_secret)?.to_public_key();
    let info = info_of(&public);
    Ok((public.to_armored_string(ArmorOptions::default())?, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_key_reads_back() {
        let (secret, public, info) = generate("Ann Example", "Ann@Example.com").unwrap();
        assert_eq!(info.addresses, ["ann@example.com"]);
        assert_eq!(info.fingerprint.len(), 40);
        assert_eq!(super::info(&public).unwrap(), info);
        assert_eq!(public_of(&secret).unwrap().1, info);
        assert!(super::info("nonsense").is_err());
        assert!(generate("x", "no address").is_err());
    }

    #[test]
    fn a_key_with_a_password_is_refused_at_import() {
        let (secret, _, _) = generate("Ann", "ann@example.com").unwrap();
        let mut key = secret_key(&secret).unwrap();
        key.primary_key
            .set_password(rand::thread_rng(), &pgp::types::Password::from("geheim"))
            .unwrap();
        let armored = key.to_armored_string(ArmorOptions::default()).unwrap();
        let e = public_of(&armored).unwrap_err().to_string();
        assert!(e.contains("password"), "{e}");
    }
}
