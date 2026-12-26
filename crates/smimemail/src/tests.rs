// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::OnceLock;

use super::*;
use crate::demo::{Ca, ca, p12, person};

const MAIL: &[u8] = b"From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Lunch\r\n\
MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nShall we go?\r\n";
/// 2026-01-01, inside the test validity
const NOW: i64 = 1_767_225_600;

struct World {
    ca: Ca,
    ann: Identity,
    bob: Identity,
}

/// rsa keys are slow to make: once for all tests
fn world() -> &'static World {
    static W: OnceLock<World> = OnceLock::new();
    W.get_or_init(|| {
        let ca = ca().unwrap();
        let ann = person(&ca, "Ann Example", "ann@example.com", 10, 1_700_000_000, 1_900_000_000).unwrap();
        let bob = person(&ca, "Bob Example", "Bob@Example.com", 11, 1_700_000_000, 1_900_000_000).unwrap();
        World { ca, ann, bob }
    })
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn sign_and_verify_round_trip() {
    let w = world();
    let signed = protect(MAIL, Protect::Sign, &w.ann, &[]).unwrap();
    let t = text(&signed);
    assert!(t.contains("multipart/signed") && t.contains("application/pkcs7-signature"));
    assert!(t.contains("micalg=sha-256") && t.contains("Subject: Lunch"));
    assert!(is_protected(&signed));
    let o = open(&signed, None, NOW).unwrap().unwrap();
    assert!(!o.encrypted);
    let s = o.signature.unwrap();
    assert!(s.valid, "{:?}", s.problem);
    let who = s.signer.unwrap();
    assert!(who.has_email("ann@example.com"));
    assert_eq!(who.subject, "Ann Example");
    // our test CA is in no trust store
    assert!(s.untrusted.is_some());
    assert!(text(&o.mail).contains("Shall we go?"));
}

#[test]
fn tampered_mail_fails_verify() {
    let w = world();
    let signed = text(&protect(MAIL, Protect::Sign, &w.ann, &[]).unwrap());
    let bad = signed.replace("Shall we go?", "Shall we pay?");
    let o = open(bad.as_bytes(), None, NOW).unwrap().unwrap();
    let s = o.signature.unwrap();
    assert!(!s.valid);
    assert!(s.problem.unwrap().contains("changed"));
}

#[test]
fn encrypt_and_decrypt_round_trip() {
    let w = world();
    let enc = protect(MAIL, Protect::SignEncrypt, &w.ann, std::slice::from_ref(&w.bob.cert)).unwrap();
    let t = text(&enc);
    assert!(t.contains("application/pkcs7-mime; smime-type=enveloped-data"));
    assert!(t.contains("Subject: Lunch"), "the envelope headers stay");
    assert!(!t.contains("Shall we go?"));
    let o = open(&enc, Some(&w.bob), NOW).unwrap().unwrap();
    assert!(o.encrypted);
    let s = o.signature.unwrap();
    assert!(s.valid);
    assert!(s.signer.unwrap().has_email("ann@example.com"));
    assert!(text(&o.mail).contains("Shall we go?"));
    // Ann reads her own Sent copy
    let mine = open(&enc, Some(&w.ann), NOW).unwrap().unwrap();
    assert!(text(&mine.mail).contains("Shall we go?"));
    // without a key: an error, not plain text
    assert!(open(&enc, None, NOW).is_err());
    // encrypt only, no signature inside
    let only = protect(MAIL, Protect::Encrypt, &w.ann, std::slice::from_ref(&w.bob.cert)).unwrap();
    let o = open(&only, Some(&w.bob), NOW).unwrap().unwrap();
    assert!(o.encrypted && o.signature.is_none());
    assert!(protect(MAIL, Protect::Encrypt, &w.ann, &[]).is_err());
}

#[test]
fn a_broken_signature_inside_the_encryption_is_told() {
    let w = world();
    let signed = text(&protect(MAIL, Protect::Sign, &w.ann, &[]).unwrap());
    // the signature part cut off after its first bytes
    let at = signed.rfind("application/pkcs7-signature").unwrap();
    let body = at + signed[at..].find("\r\n\r\n").unwrap() + 4;
    let end = body + signed[body..].find("\r\n--").unwrap();
    let broken = format!("{}{}", &signed[..body + 40], &signed[end..]);
    let enc = protect(broken.as_bytes(), Protect::Encrypt, &w.ann, std::slice::from_ref(&w.bob.cert)).unwrap();
    let o = open(&enc, Some(&w.bob), NOW).unwrap().unwrap();
    assert!(o.encrypted && text(&o.mail).contains("Shall we go?"));
    let s = o.signature.expect("a warning, not a mail that was never signed");
    assert!(!s.valid);
    assert!(s.problem.unwrap().contains("could not be read"));
}

#[test]
fn someone_else_can_not_decrypt() {
    let w = world();
    let enc = protect(MAIL, Protect::Encrypt, &w.ann, std::slice::from_ref(&w.ann.cert)).unwrap();
    assert!(open(&enc, Some(&w.bob), NOW).is_err());
}

#[test]
fn cert_is_learned_from_a_signed_mail() {
    let w = world();
    let signed = protect(MAIL, Protect::Sign, &w.bob, &[]).unwrap();
    let s = open(&signed, None, NOW).unwrap().unwrap().signature.unwrap();
    let der = s.signer_der.unwrap();
    // the cert out of the mail encrypts to Bob
    let info = cert_info(&der).unwrap();
    assert!(info.has_email("bob@example.com"));
    assert_eq!(recipient_state(Some(&info), NOW), RecipientState::Ready);
    let enc = protect(MAIL, Protect::Encrypt, &w.ann, &[der]).unwrap();
    assert!(open(&enc, Some(&w.bob), NOW).is_ok());
}

#[test]
fn p12_import_and_wrong_password() {
    let w = world();
    let file = p12(&w.ann, w.ann.key_der(), "s3cret");
    let id = import_p12(&file, "s3cret").unwrap();
    assert_eq!(id.cert, w.ann.cert);
    assert_eq!(id.chain, vec![w.ca.der.clone()]);
    assert!(matches!(import_p12(&file, "wrong"), Err(ImportError::WrongPassword)));
    assert!(matches!(import_p12(b"junk", "x"), Err(ImportError::Bad(_))));
    // kept as text and back
    let back = Identity::from_secret(&id.to_secret().unwrap()).unwrap();
    assert_eq!(back.cert, id.cert);
    assert_eq!(back.chain.len(), 1);
}

#[test]
fn recipient_states() {
    let w = world();
    let info = cert_info(&w.bob.cert).unwrap();
    assert!(info.can_encrypt && info.can_sign);
    assert_eq!(recipient_state(None, NOW), RecipientState::Missing);
    assert_eq!(recipient_state(Some(&info), NOW), RecipientState::Ready);
    assert_eq!(recipient_state(Some(&info), 2_000_000_000), RecipientState::Expired);
    let no = CertInfo { can_encrypt: false, ..info };
    assert_eq!(recipient_state(Some(&no), NOW), RecipientState::Unusable);
}

#[test]
fn chain_checks_against_given_roots() {
    let w = world();
    let anchor = webpki::anchor_from_trusted_cert(&rustls_pki_types::CertificateDer::from(w.ca.der.as_slice()))
        .unwrap()
        .to_owned();
    assert!(cert::check_chain_with(&w.ann.cert, &[], NOW, std::slice::from_ref(&anchor)).is_ok());
    let err = cert::check_chain_with(&w.ann.cert, &[], 2_000_000_000, &[anchor]).unwrap_err();
    assert!(err.contains("expired"));
    let other = ca().unwrap();
    let a2 = webpki::anchor_from_trusted_cert(&rustls_pki_types::CertificateDer::from(other.der.as_slice()))
        .unwrap()
        .to_owned();
    assert!(cert::check_chain_with(&w.ann.cert, &[], NOW, &[a2]).is_err());
}

#[test]
fn cert_files_pem_and_der() {
    let w = world();
    let pem = format!("{}{}", to_pem(&w.ann.cert).unwrap(), to_pem(&w.ca.der).unwrap());
    let certs = read_certs(pem.as_bytes()).unwrap();
    assert_eq!(certs, vec![w.ann.cert.clone(), w.ca.der.clone()]);
    assert_eq!(read_certs(&w.bob.cert).unwrap(), vec![w.bob.cert.clone()]);
    assert!(read_certs(b"hello").is_err());
    assert!(read_certs(&vec![0x30; MAX_CERT_FILE + 1]).is_err());
}

#[test]
fn plain_mail_is_not_smime() {
    assert!(!is_protected(MAIL));
    assert!(open(MAIL, None, NOW).unwrap().is_none());
}

/// Files for a check with the openssl tool (cargo test -- --ignored, SMIME_INTEROP_DIR set).
#[test]
#[ignore]
fn write_files_for_openssl() {
    let Ok(dir) = std::env::var("SMIME_INTEROP_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    let w = world();
    let signed = protect(MAIL, Protect::Sign, &w.ann, &[]).unwrap();
    std::fs::write(dir.join("signed.eml"), signed).unwrap();
    let enc = protect(MAIL, Protect::SignEncrypt, &w.ann, std::slice::from_ref(&w.bob.cert)).unwrap();
    std::fs::write(dir.join("encrypted.eml"), enc).unwrap();
    std::fs::write(dir.join("ca.pem"), to_pem(&w.ca.der).unwrap()).unwrap();
    std::fs::write(dir.join("bob.pem"), w.bob.to_secret().unwrap().as_bytes()).unwrap();
    std::fs::write(dir.join("ann_cert.pem"), to_pem(&w.ann.cert).unwrap()).unwrap();
    std::fs::write(dir.join("ann.pem"), w.ann.to_secret().unwrap().as_bytes()).unwrap();
}

/// Read files that the openssl tool made (SMIME_INTEROP_DIR with from_openssl_*.eml).
#[test]
#[ignore]
fn read_files_from_openssl() {
    let Ok(dir) = std::env::var("SMIME_INTEROP_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    let w = world_from(dir);
    for name in ["from_openssl_signed.eml", "from_openssl_opaque.eml"] {
        let raw = std::fs::read(dir.join(name)).unwrap();
        let o = open(&raw, None, NOW).unwrap().unwrap();
        assert!(o.signature.unwrap().valid, "{name}");
    }
    for name in ["from_openssl_encrypted.eml", "from_openssl_oaep.eml", "from_openssl_3des.eml"] {
        let raw = std::fs::read(dir.join(name)).unwrap();
        let o = open(&raw, Some(&w), NOW).unwrap().unwrap();
        assert!(o.encrypted, "{name}");
        assert!(text(&o.mail).contains("hello from openssl"), "{name}");
    }
}

fn world_from(dir: &std::path::Path) -> Identity {
    Identity::from_secret(&std::fs::read_to_string(dir.join("bob.pem")).unwrap()).unwrap()
}
