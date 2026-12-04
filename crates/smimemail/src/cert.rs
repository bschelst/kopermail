// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Certificates: read them (DER or PEM), what is in them, and the check against the
//! trusted roots of the system (plus the Mozilla list when the system has none).

use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use const_oid::ObjectIdentifier;
use der::{Decode as _, Encode as _, Tagged as _};
use sha2::{Digest as _, Sha256};
use x509_cert::Certificate;
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::ext::pkix::{ExtendedKeyUsage, KeyUsage, SubjectAltName};
use x509_cert::name::Name;

/// a certificate file bigger than this is no certificate (a chain of a few is ok)
pub const MAX_CERT_FILE: usize = 256 * 1024;
const MAX_CERTS_IN_FILE: usize = 16;

const OID_CN: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.3");
const OID_EMAIL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.1");
const OID_SAN: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.29.17");
const OID_KU: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.29.15");
const OID_EKU: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.29.37");
const OID_EKU_EMAIL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.4");
const OID_EKU_ANY: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.29.37.0");
pub(crate) const OID_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
/// emailProtection, the bytes inside the oid (for webpki)
const EKU_EMAIL_BYTES: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04];

/// What a certificate says, for the settings page and the reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    /// the common name, else the whole subject
    pub subject: String,
    pub issuer: String,
    /// lower case, from the subject and the alt names
    pub emails: Vec<String>,
    /// unix seconds
    pub not_before: i64,
    pub not_after: i64,
    /// sha-256 of the DER, 64 hex digits upper case
    pub fingerprint: String,
    /// an RSA key that may encrypt keys (what we can send to)
    pub can_encrypt: bool,
    pub can_sign: bool,
}

impl CertInfo {
    pub fn valid_at(&self, now: i64) -> bool {
        self.not_before <= now && now <= self.not_after
    }

    pub fn has_email(&self, address: &str) -> bool {
        let a = address.trim().to_ascii_lowercase();
        self.emails.contains(&a)
    }
}

/// The certificates in a file: DER, or PEM with one or more CERTIFICATE blocks.
pub fn read_certs(bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    if bytes.len() > MAX_CERT_FILE {
        bail!("the file is too big for a certificate");
    }
    if bytes.first() == Some(&0x30) {
        let der = crate::ber::to_der(bytes).context("no certificate in the file")?;
        Certificate::from_der(&der).context("no certificate in the file")?;
        return Ok(vec![der]);
    }
    let text = std::str::from_utf8(bytes).context("the file is no certificate (not DER, not PEM)")?;
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN CERTIFICATE-----") {
        let after = &rest[start..];
        let Some(end) = after.find("-----END CERTIFICATE-----") else {
            bail!("a PEM certificate without its end line");
        };
        let block = &after[..end + "-----END CERTIFICATE-----".len()];
        let (_, der) = der::pem::decode_vec(block.as_bytes()).map_err(|_| anyhow::anyhow!("a broken PEM certificate"))?;
        Certificate::from_der(&der).context("a broken certificate in the file")?;
        out.push(der);
        if out.len() >= MAX_CERTS_IN_FILE {
            break;
        }
        rest = &after[end..];
        rest = rest.get("-----END CERTIFICATE-----".len()..).unwrap_or("");
    }
    if out.is_empty() {
        bail!("no certificate found in the file");
    }
    Ok(out)
}

pub fn to_pem(der: &[u8]) -> Result<String> {
    der::pem::encode_string("CERTIFICATE", der::pem::LineEnding::LF, der)
        .map_err(|e| anyhow::anyhow!("pem: {e}"))
}

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

fn text_of(v: &der::asn1::Any) -> Option<String> {
    use der::Tag;
    match v.tag() {
        Tag::Utf8String | Tag::PrintableString | Tag::Ia5String | Tag::TeletexString | Tag::VisibleString => {
            Some(String::from_utf8_lossy(v.value()).into_owned())
        }
        Tag::BmpString => {
            let units: Vec<u16> = v
                .value()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            Some(String::from_utf16_lossy(&units))
        }
        _ => None,
    }
}

fn attr(name: &Name, oid: ObjectIdentifier) -> Vec<String> {
    name.0
        .iter()
        .flat_map(|rdn| rdn.0.iter())
        .filter(|atv| atv.oid == oid)
        .filter_map(|atv| text_of(&atv.value))
        .collect()
}

fn short_name(name: &Name) -> String {
    attr(name, OID_CN)
        .into_iter()
        .next()
        .unwrap_or_else(|| name.to_string())
        .chars()
        .take(200)
        .collect()
}

fn ext(cert: &Certificate, oid: ObjectIdentifier) -> Option<&[u8]> {
    cert.tbs_certificate
        .extensions
        .as_ref()?
        .iter()
        .find(|e| e.extn_id == oid)
        .map(|e| e.extn_value.as_bytes())
}

fn clean_email(e: &str) -> Option<String> {
    let e = e.trim().to_ascii_lowercase();
    (e.contains('@') && e.len() <= 254 && !e.chars().any(|c| c.is_whitespace() || c.is_control()))
        .then_some(e)
}

pub fn parse(der: &[u8]) -> Result<Certificate> {
    Certificate::from_der(der).context("a broken certificate")
}

pub fn info(der: &[u8]) -> Result<CertInfo> {
    let cert = parse(der)?;
    let tbs = &cert.tbs_certificate;
    let mut emails: Vec<String> = attr(&tbs.subject, OID_EMAIL)
        .iter()
        .filter_map(|e| clean_email(e))
        .collect();
    if let Some(raw) = ext(&cert, OID_SAN)
        && let Ok(san) = SubjectAltName::from_der(raw)
    {
        for g in san.0 {
            if let GeneralName::Rfc822Name(m) = g
                && let Some(e) = clean_email(m.as_str())
                && !emails.contains(&e)
            {
                emails.push(e);
            }
        }
    }
    let ku = ext(&cert, OID_KU).and_then(|r| KeyUsage::from_der(r).ok());
    let eku = ext(&cert, OID_EKU).and_then(|r| ExtendedKeyUsage::from_der(r).ok());
    let mail_eku = eku
        .as_ref()
        .is_none_or(|e| e.0.iter().any(|o| *o == OID_EKU_EMAIL || *o == OID_EKU_ANY));
    let rsa = tbs.subject_public_key_info.algorithm.oid == OID_RSA;
    let secs = |t: x509_cert::time::Time| i64::try_from(t.to_unix_duration().as_secs()).unwrap_or(i64::MAX);
    Ok(CertInfo {
        subject: short_name(&tbs.subject),
        issuer: short_name(&tbs.issuer),
        emails,
        not_before: secs(tbs.validity.not_before),
        not_after: secs(tbs.validity.not_after),
        fingerprint: fingerprint(der),
        can_encrypt: rsa && mail_eku && ku.as_ref().is_none_or(|k| k.key_encipherment()),
        can_sign: mail_eku && ku.as_ref().is_none_or(|k| k.digital_signature() || k.non_repudiation()),
    })
}

/// The issuer and serial of a cert, as DER, to find it back in a cms structure.
pub(crate) fn issuer_serial(cert: &Certificate) -> Result<(Vec<u8>, Vec<u8>)> {
    Ok((
        cert.tbs_certificate.issuer.to_der()?,
        cert.tbs_certificate.serial_number.as_bytes().to_vec(),
    ))
}

/// The subject key identifier of a cert, when it has one.
pub(crate) fn ski(cert: &Certificate) -> Option<Vec<u8>> {
    let raw = ext(cert, ObjectIdentifier::new_unwrap("2.5.29.14"))?;
    x509_cert::ext::pkix::SubjectKeyIdentifier::from_der(raw)
        .ok()
        .map(|s| s.0.as_bytes().to_vec())
}

fn roots() -> &'static [rustls_pki_types::TrustAnchor<'static>] {
    static ROOTS: OnceLock<Vec<rustls_pki_types::TrustAnchor<'static>>> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let system = rustls_native_certs::load_native_certs();
        let mut out: Vec<rustls_pki_types::TrustAnchor<'static>> = system
            .certs
            .iter()
            .filter_map(|c| webpki::anchor_from_trusted_cert(c).ok().map(|a| a.to_owned()))
            .collect();
        if out.is_empty() {
            out = webpki_root_certs::TLS_SERVER_ROOT_CERTS
                .iter()
                .filter_map(|c| webpki::anchor_from_trusted_cert(c).ok().map(|a| a.to_owned()))
                .collect();
        }
        out
    })
}

/// Is the signer cert chained to a trusted root, for mail. Err says why not.
pub fn check_chain(leaf: &[u8], others: &[Vec<u8>], now: i64) -> Result<(), String> {
    check_chain_with(leaf, others, now, roots())
}

pub(crate) fn check_chain_with(
    leaf: &[u8],
    others: &[Vec<u8>],
    now: i64,
    anchors: &[rustls_pki_types::TrustAnchor<'_>],
) -> Result<(), String> {
    use rustls_pki_types::{CertificateDer, UnixTime};
    if anchors.is_empty() {
        return Err("no trusted roots on this system".into());
    }
    let leaf = CertificateDer::from(leaf);
    let ee = webpki::EndEntityCert::try_from(&leaf).map_err(|e| format!("{e:?}"))?;
    let inter: Vec<CertificateDer<'_>> = others.iter().map(|c| CertificateDer::from(c.as_slice())).collect();
    let time = UnixTime::since_unix_epoch(std::time::Duration::from_secs(u64::try_from(now).unwrap_or(0)));
    let algs = webpki::ALL_VERIFICATION_ALGS;
    ee.verify_for_usage(
        algs,
        anchors,
        &inter,
        time,
        webpki::KeyUsage::required_if_present(EKU_EMAIL_BYTES),
        None,
        None,
    )
    .map(|_| ())
    .map_err(|e| match e {
        webpki::Error::UnknownIssuer => "not from a trusted authority".to_owned(),
        webpki::Error::CertExpired { .. } => "the certificate is expired".to_owned(),
        webpki::Error::CertNotValidYet { .. } => "the certificate is not valid yet".to_owned(),
        other => format!("{other:?}"),
    })
}
