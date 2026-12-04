// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! CMS SignedData: sign detached (RSA, SHA-256) and check a signature, detached or with
//! the content inside (opaque, what Outlook puts inside an encrypted mail).

use anyhow::{Context, Result, bail};
use cms::builder::{SignedDataBuilder, SignerInfoBuilder, create_signing_time_attribute};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::ContentInfo;
use cms::signed_data::{EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo};
use const_oid::ObjectIdentifier;
use const_oid::db::rfc5911::{ID_CONTENT_TYPE, ID_DATA, ID_MESSAGE_DIGEST, ID_SIGNED_DATA};
use der::asn1::{Any, SetOfVec};
use der::{Decode as _, Encode as _};
use sha2::Digest as _;
use spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;
use x509_cert::attr::Attribute;

use crate::identity::Identity;
use crate::{ber, cert};

const SHA1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.14.3.2.26");
const SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.3");
const RSA_SHA1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.5");
const RSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const RSA_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.12");
const RSA_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.13");
const ECDSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const ECDSA_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3");
const EC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
const SMIME_CAPS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.15");
const AES256_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.42");
const AES128_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.2");

/// What a signature check found.
#[derive(Debug, Clone)]
pub struct Checked {
    /// the signature fits the content and the signer cert
    pub valid: bool,
    /// the cert of the signer (DER), when it was in the mail
    pub signer: Option<Vec<u8>>,
    /// all other certs that came along (for the chain)
    pub others: Vec<Vec<u8>>,
    /// the content, for an opaque signed message
    pub content: Option<Vec<u8>>,
    /// why it is not valid
    pub problem: Option<String>,
    /// made with SHA-1: the math fits, but such a signature can be forged
    pub weak: bool,
}

/// SMIMECapabilities: tells the other side we read AES (Outlook picks from this).
fn caps_attribute() -> Result<Attribute> {
    let caps = vec![
        AlgorithmIdentifierOwned { oid: AES256_CBC, parameters: None },
        AlgorithmIdentifierOwned { oid: AES128_CBC, parameters: None },
    ];
    let value = Any::from_der(&caps.to_der()?)?;
    let mut values = SetOfVec::new();
    values.insert(value)?;
    Ok(Attribute { oid: SMIME_CAPS, values })
}

/// A detached signature over `content` (exact bytes), as a DER ContentInfo.
pub(crate) fn sign_detached(content: &[u8], me: &Identity) -> Result<Vec<u8>> {
    let key = me.rsa_key()?;
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key);
    let mine = cert::parse(&me.cert)?;
    let digest = sha2::Sha256::digest(content).to_vec();
    let eci = EncapsulatedContentInfo { econtent_type: ID_DATA, econtent: None };
    let sid = SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
        issuer: mine.tbs_certificate.issuer.clone(),
        serial_number: mine.tbs_certificate.serial_number.clone(),
    });
    let alg = AlgorithmIdentifierOwned { oid: SHA256, parameters: None };
    let mut info = SignerInfoBuilder::new(&signer, sid, alg.clone(), &eci, Some(&digest))
        .map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    info.add_signed_attribute(create_signing_time_attribute().map_err(|e| anyhow::anyhow!("signing: {e}"))?)
        .map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    info.add_signed_attribute(caps_attribute()?)
        .map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    let mut b = SignedDataBuilder::new(&eci);
    b.add_digest_algorithm(alg).map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    b.add_certificate(CertificateChoices::Certificate(mine))
        .map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    for c in &me.chain {
        let c = cert::parse(c)?;
        // the root itself is no use to the reader
        if c.tbs_certificate.issuer != c.tbs_certificate.subject {
            b.add_certificate(CertificateChoices::Certificate(c))
                .map_err(|e| anyhow::anyhow!("signing: {e}"))?;
        }
    }
    b.add_signer_info::<_, rsa::pkcs1v15::Signature>(info)
        .map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    let ci = b.build().map_err(|e| anyhow::anyhow!("signing: {e}"))?;
    Ok(ci.to_der()?)
}

fn digest(alg: &ObjectIdentifier, data: &[u8]) -> Option<Vec<u8>> {
    Some(match *alg {
        SHA1 => sha1::Sha1::digest(data).to_vec(),
        SHA256 => sha2::Sha256::digest(data).to_vec(),
        SHA384 => sha2::Sha384::digest(data).to_vec(),
        SHA512 => sha2::Sha512::digest(data).to_vec(),
        _ => return None,
    })
}

fn find_signer<'a>(certs: &'a [Certificate], sid: &SignerIdentifier) -> Option<&'a Certificate> {
    certs.iter().find(|c| match sid {
        SignerIdentifier::IssuerAndSerialNumber(is) => {
            c.tbs_certificate.issuer == is.issuer && c.tbs_certificate.serial_number == is.serial_number
        }
        SignerIdentifier::SubjectKeyIdentifier(k) => cert::ski(c).is_some_and(|s| s == k.0.as_bytes()),
    })
}

fn ring_alg(si: &SignerInfo, signer: &Certificate) -> Result<&'static dyn ring::signature::VerificationAlgorithm> {
    use ring::signature as rs;
    let sig = si.signature_algorithm.oid;
    let dig = si.digest_alg.oid;
    let spki = &signer.tbs_certificate.subject_public_key_info;
    if spki.algorithm.oid == cert::OID_RSA {
        let pick = if sig == cert::OID_RSA { dig } else { sig };
        return Ok(match pick {
            SHA1 | RSA_SHA1 => &rs::RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY,
            SHA256 | RSA_SHA256 => &rs::RSA_PKCS1_2048_8192_SHA256,
            SHA384 | RSA_SHA384 => &rs::RSA_PKCS1_2048_8192_SHA384,
            SHA512 | RSA_SHA512 => &rs::RSA_PKCS1_2048_8192_SHA512,
            _ => bail!("an RSA signature kind that is not supported"),
        });
    }
    if spki.algorithm.oid == EC_KEY {
        let curve = spki
            .algorithm
            .parameters
            .as_ref()
            .and_then(|p| p.decode_as::<ObjectIdentifier>().ok());
        return Ok(match (curve, sig) {
            (Some(P256), ECDSA_SHA256) => &rs::ECDSA_P256_SHA256_ASN1,
            (Some(P256), ECDSA_SHA384) => &rs::ECDSA_P256_SHA384_ASN1,
            (Some(P384), ECDSA_SHA256) => &rs::ECDSA_P384_SHA256_ASN1,
            (Some(P384), ECDSA_SHA384) => &rs::ECDSA_P384_SHA384_ASN1,
            _ => bail!("an EC signature kind that is not supported"),
        });
    }
    bail!("a key kind that is not supported")
}

fn attr_value(attrs: &[Attribute], oid: ObjectIdentifier) -> Option<&Any> {
    attrs.iter().find(|a| a.oid == oid).and_then(|a| a.values.iter().next())
}

/// One signer: Ok(()) when its signature fits.
fn check_one(si: &SignerInfo, signer: &Certificate, content: &[u8], econtent_type: ObjectIdentifier) -> Result<()> {
    let msg = match &si.signed_attrs {
        Some(attrs) => {
            let list: Vec<Attribute> = attrs.iter().cloned().collect();
            let want = digest(&si.digest_alg.oid, content).context("a digest kind that is not supported")?;
            let got = attr_value(&list, ID_MESSAGE_DIGEST).context("the signature has no message digest")?;
            if got.value() != want.as_slice() {
                bail!("the mail was changed after it was signed");
            }
            if let Some(ct) = attr_value(&list, ID_CONTENT_TYPE)
                && ct.decode_as::<ObjectIdentifier>().ok() != Some(econtent_type)
            {
                bail!("the signed content type does not match");
            }
            attrs.to_der()?
        }
        None => content.to_vec(),
    };
    let alg = ring_alg(si, signer)?;
    let key = signer.tbs_certificate.subject_public_key_info.subject_public_key.raw_bytes();
    ring::signature::UnparsedPublicKey::new(alg, key)
        .verify(&msg, si.signature.as_bytes())
        .map_err(|_| anyhow::anyhow!("the mail was changed after it was signed (or a wrong certificate)"))
}

/// Check a SignedData (DER or BER). `detached`: the signed bytes for a detached
/// signature, None for an opaque one with the content inside.
pub(crate) fn verify(cms_bytes: &[u8], detached: Option<&[u8]>) -> Result<Checked> {
    let der = ber::to_der(cms_bytes)?;
    let ci = ContentInfo::from_der(&der).context("a broken signature")?;
    if ci.content_type != ID_SIGNED_DATA {
        bail!("that is no signature");
    }
    let sd: SignedData = ci.content.decode_as().context("a broken signature")?;
    let inside = sd.encap_content_info.econtent.as_ref().map(|a| a.value().to_vec());
    let content = match (detached, &inside) {
        (Some(d), _) => d.to_vec(),
        (None, Some(i)) => i.clone(),
        (None, None) => bail!("a signature without the signed content"),
    };
    let certs: Vec<Certificate> = sd
        .certificates
        .as_ref()
        .map(|s| {
            s.0.iter()
                .filter_map(|c| match c {
                    CertificateChoices::Certificate(c) => Some(c.clone()),
                    CertificateChoices::Other(_) => None,
                })
                .take(32)
                .collect()
        })
        .unwrap_or_default();
    let mut problem = None;
    let mut signer_der = None;
    for si in sd.signer_infos.0.iter().take(8) {
        let Some(signer) = find_signer(&certs, &si.sid) else {
            problem.get_or_insert_with(|| "the certificate of the signer is not in the mail".to_owned());
            continue;
        };
        let der = signer.to_der()?;
        match check_one(si, signer, &content, sd.encap_content_info.econtent_type) {
            Ok(()) => {
                let others = certs.iter().filter_map(|c| c.to_der().ok()).filter(|c| *c != der).collect();
                let weak = [si.digest_alg.oid, si.signature_algorithm.oid]
                    .iter()
                    .any(|o| *o == SHA1 || *o == RSA_SHA1);
                return Ok(Checked {
                    valid: true,
                    signer: Some(der),
                    others,
                    content: detached.is_none().then_some(content),
                    problem: None,
                    weak,
                });
            }
            Err(e) => {
                signer_der.get_or_insert(der);
                problem.get_or_insert(format!("{e:#}"));
            }
        }
    }
    Ok(Checked {
        valid: false,
        signer: signer_der,
        others: Vec::new(),
        content: detached.is_none().then_some(content),
        problem: Some(problem.unwrap_or_else(|| "no signer in the signature".into())),
        weak: false,
    })
}
