// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Made up certificates: a small CA and mail certs under it, made on the fly. For the
//! tests and the demo mode of the app, never for real mail.

use std::str::FromStr as _;
use std::time::Duration;

use der::Encode as _;
use der::asn1::Ia5String;
use rsa::RsaPrivateKey;
use rsa::pkcs8::EncodePrivateKey as _;
use spki::EncodePublicKey as _;
use x509_cert::builder::{Builder as _, CertificateBuilder, Profile};
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::SubjectPublicKeyInfoOwned;
use x509_cert::time::{Time, Validity};

use anyhow::Result;

use crate::Identity;

pub struct Ca {
    pub key: RsaPrivateKey,
    pub name: Name,
    pub der: Vec<u8>,
}

fn key() -> Result<RsaPrivateKey> {
    Ok(RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048)?)
}

fn spki(k: &RsaPrivateKey) -> Result<SubjectPublicKeyInfoOwned> {
    let der = k.to_public_key().to_public_key_der().map_err(|e| anyhow::anyhow!("spki: {e}"))?;
    Ok(SubjectPublicKeyInfoOwned::try_from(der.as_bytes())?)
}

fn validity(from: u64, to: u64) -> Result<Validity> {
    Ok(Validity {
        not_before: Time::UtcTime(der::asn1::UtcTime::from_unix_duration(Duration::from_secs(from))?),
        not_after: Time::UtcTime(der::asn1::UtcTime::from_unix_duration(Duration::from_secs(to))?),
    })
}

pub fn ca() -> Result<Ca> {
    let key = key()?;
    let name = Name::from_str("CN=Demo Mail CA,O=Kopermail Demo")?;
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key.clone());
    let b = CertificateBuilder::new(
        Profile::Root,
        SerialNumber::from(1u32),
        validity(1_600_000_000, 2_400_000_000)?,
        name.clone(),
        spki(&key)?,
        &signer,
    )?;
    let cert = b.build::<rsa::pkcs1v15::Signature>()?;
    Ok(Ca { key, name, der: cert.to_der()? })
}

/// A mail cert for `email` under `ca`, valid between the two unix times.
pub fn person(ca: &Ca, cn: &str, email: &str, serial: u32, from: u64, to: u64) -> Result<Identity> {
    let key = key()?;
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(ca.key.clone());
    let mut b = CertificateBuilder::new(
        Profile::Leaf {
            issuer: ca.name.clone(),
            enable_key_agreement: false,
            enable_key_encipherment: true,
        },
        SerialNumber::from(serial),
        validity(from, to)?,
        Name::from_str(&format!("CN={cn}"))?,
        spki(&key)?,
        &signer,
    )?;
    b.add_extension(&SubjectAltName(vec![GeneralName::Rfc822Name(Ia5String::new(email)?)]))?;
    let cert = b.build::<rsa::pkcs1v15::Signature>()?;
    let pk = key.to_pkcs8_der().map_err(|e| anyhow::anyhow!("pkcs8: {e}"))?;
    Identity::new(pk.as_bytes(), cert.to_der()?, vec![ca.der.clone()])
}

/// The identity as a .p12 file with a password (tests only).
#[cfg(test)]
pub fn p12(id: &Identity, key_pkcs8: &[u8], password: &str) -> Vec<u8> {
    use p12_keystore::{Certificate, KeyStore, KeyStoreEntry, PrivateKeyChain};
    let mut chain = vec![Certificate::from_der(&id.cert).expect("cert")];
    for c in &id.chain {
        chain.push(Certificate::from_der(c).expect("cert"));
    }
    let mut ks = KeyStore::new();
    ks.add_entry("me", KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(key_pkcs8, [1u8, 2, 3, 4], chain)));
    ks.writer(password).write().expect("p12")
}
