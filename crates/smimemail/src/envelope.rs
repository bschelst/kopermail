// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! CMS EnvelopedData: encrypt to RSA certificates (AES-256-CBC, key transport with
//! RSA PKCS#1 v1.5, what every Outlook reads) and decrypt with my key (also OAEP and
//! AES-128/192 or 3DES from older programs).

use aes::cipher::{BlockDecryptMut as _, KeyIvInit as _, block_padding::Pkcs7};
use anyhow::{Context, Result, bail};
use cms::builder::{ContentEncryptionAlgorithm, EnvelopedDataBuilder, KeyEncryptionInfo, KeyTransRecipientInfoBuilder};
use cms::cert::IssuerAndSerialNumber;
use cms::content_info::ContentInfo;
use cms::enveloped_data::{EnvelopedData, KeyTransRecipientInfo, RecipientIdentifier, RecipientInfo};
use const_oid::ObjectIdentifier;
use const_oid::db::rfc5911::ID_ENVELOPED_DATA;
use der::asn1::{Any, OctetString};
use der::{Decode as _, Encode as _};
use rand::rngs::OsRng;
use rsa::{Oaep, Pkcs1v15Encrypt, RsaPublicKey};
use spki::DecodePublicKey as _;
use zeroize::Zeroizing;

use crate::identity::Identity;
use crate::{ber, cert};

const AUTH_ENVELOPED: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.1.23");
const RSA_OAEP: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.7");
const SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const AES128_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.2");
const AES192_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.22");
const AES256_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.42");
const DES_EDE3_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.3.7");
const MAX_RECIPIENTS: usize = 500;

/// Encrypt `content` to every cert (DER) in `to`. Each must have an RSA key.
pub(crate) fn encrypt(content: &[u8], to: &[Vec<u8>]) -> Result<Vec<u8>> {
    if to.is_empty() || to.len() > MAX_RECIPIENTS {
        bail!("no or too many recipients to encrypt to");
    }
    let mut targets = Vec::with_capacity(to.len());
    for der in to {
        let c = cert::parse(der)?;
        let spki = c.tbs_certificate.subject_public_key_info.to_der()?;
        let key = RsaPublicKey::from_public_key_der(&spki)
            .context("a recipient certificate without an RSA key (only RSA works for now)")?;
        let rid = RecipientIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
            issuer: c.tbs_certificate.issuer.clone(),
            serial_number: c.tbs_certificate.serial_number.clone(),
        });
        targets.push((rid, key));
    }
    // every recipient builder wants its own rng borrow
    let mut rngs = vec![OsRng; targets.len()];
    let mut b = EnvelopedDataBuilder::new(None, content, ContentEncryptionAlgorithm::Aes256Cbc, None)
        .map_err(|e| anyhow::anyhow!("encrypting: {e}"))?;
    for ((rid, key), rng) in targets.into_iter().zip(rngs.iter_mut()) {
        let r = KeyTransRecipientInfoBuilder::new(rid, KeyEncryptionInfo::Rsa(key), rng)
            .map_err(|e| anyhow::anyhow!("encrypting: {e}"))?;
        b.add_recipient_info(r).map_err(|e| anyhow::anyhow!("encrypting: {e}"))?;
    }
    let ed = b.build_with_rng(&mut OsRng).map_err(|e| anyhow::anyhow!("encrypting: {e}"))?;
    let ci = ContentInfo {
        content_type: ID_ENVELOPED_DATA,
        content: Any::encode_from(&ed)?,
    };
    Ok(ci.to_der()?)
}

fn for_me(k: &KeyTransRecipientInfo, issuer: &[u8], serial: &[u8], ski: Option<&[u8]>) -> bool {
    match &k.rid {
        RecipientIdentifier::IssuerAndSerialNumber(is) => {
            is.issuer.to_der().is_ok_and(|i| i == issuer) && is.serial_number.as_bytes() == serial
        }
        RecipientIdentifier::SubjectKeyIdentifier(s) => ski.is_some_and(|m| m == s.0.as_bytes()),
    }
}

fn unwrap_key(k: &KeyTransRecipientInfo, me: &Identity) -> Result<Zeroizing<Vec<u8>>> {
    let key = me.rsa_key()?;
    let enc = k.enc_key.as_bytes();
    let out = match k.key_enc_alg.oid {
        cert::OID_RSA => key.decrypt(Pkcs1v15Encrypt, enc),
        RSA_OAEP => {
            let sha256 = k
                .key_enc_alg
                .parameters
                .as_ref()
                .and_then(|p| p.to_der().ok())
                .and_then(|d| rsa::pkcs1::RsaOaepParams::from_der(&d).ok().map(|p| p.hash.oid == SHA256))
                .unwrap_or(false);
            if sha256 {
                key.decrypt(Oaep::new::<sha2::Sha256>(), enc)
            } else {
                key.decrypt(Oaep::new::<sha1::Sha1>(), enc)
            }
        }
        _ => bail!("a key transport kind that is not supported"),
    };
    out.map(Zeroizing::new)
        .map_err(|_| anyhow::anyhow!("the mail could not be decrypted with your key"))
}

fn cbc_decrypt<C>(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>>
where
    C: aes::cipher::BlockDecryptMut + aes::cipher::BlockCipher + aes::cipher::KeyInit,
    cbc::Decryptor<C>: aes::cipher::KeyIvInit,
{
    let d = cbc::Decryptor::<C>::new_from_slices(key, iv).map_err(|_| anyhow::anyhow!("a bad key or iv"))?;
    d.decrypt_padded_vec_mut::<Pkcs7>(data)
        .map_err(|_| anyhow::anyhow!("the mail could not be decrypted (a wrong key or a broken mail)"))
}

/// Decrypt an EnvelopedData (DER or BER) with my key: the content inside.
pub(crate) fn decrypt(cms_bytes: &[u8], me: &Identity) -> Result<Vec<u8>> {
    let der = ber::to_der(cms_bytes)?;
    let ci = ContentInfo::from_der(&der).context("a broken encrypted mail")?;
    if ci.content_type == AUTH_ENVELOPED {
        bail!("this mail uses AES-GCM, that can not be read yet");
    }
    if ci.content_type != ID_ENVELOPED_DATA {
        bail!("that is no encrypted mail");
    }
    let ed: EnvelopedData = ci.content.decode_as().context("a broken encrypted mail")?;
    let mine = cert::parse(&me.cert)?;
    let (issuer, serial) = cert::issuer_serial(&mine)?;
    let ski = cert::ski(&mine);
    let k = ed
        .recip_infos
        .0
        .iter()
        .find_map(|r| match r {
            RecipientInfo::Ktri(k) if for_me(k, &issuer, &serial, ski.as_deref()) => Some(k),
            _ => None,
        })
        .context("this mail is not encrypted to your certificate")?;
    let cek = unwrap_key(k, me)?;
    let eci = &ed.encrypted_content;
    let data = eci
        .encrypted_content
        .as_ref()
        .context("the encrypted mail has no content")?
        .as_bytes();
    let iv = eci
        .content_enc_alg
        .parameters
        .as_ref()
        .and_then(|p| p.decode_as::<OctetString>().ok())
        .context("the encrypted mail has no iv")?;
    let iv = iv.as_bytes();
    match eci.content_enc_alg.oid {
        AES128_CBC => cbc_decrypt::<aes::Aes128>(&cek, iv, data),
        AES192_CBC => cbc_decrypt::<aes::Aes192>(&cek, iv, data),
        AES256_CBC => cbc_decrypt::<aes::Aes256>(&cek, iv, data),
        DES_EDE3_CBC => cbc_decrypt::<des::TdesEde3>(&cek, iv, data),
        _ => bail!("an encryption kind that is not supported"),
    }
}
