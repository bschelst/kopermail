// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Keys made here with rpgp, then revoked, expired or bound without a flag by hand, to
//! see that the checks of validity.rs and the verify and encrypt of crypto.rs follow.

use pgp::composed::{
    ArmorOptions, DetachedSignature, EncryptionCaps, KeyType, SecretKeyParamsBuilder,
    SignedPublicKey, SignedSecretKey, SubkeyParamsBuilder,
};
use pgp::crypto::ecc_curve::ECCCurve;
use pgp::crypto::hash::HashAlgorithm;
use pgp::packet::{KeyFlags, SignatureConfig, SignatureType, Subpacket, SubpacketData};
use pgp::types::{Duration, Password, Timestamp};

use super::*;
use crate::crypto::{decrypt, encrypt, sign_detached, verify_detached};

const DATA: &[u8] = b"Content-Type: text/plain\r\n\r\nlunch at noon\r\n";

/// a key with a signing primary, an ed25519 signing subkey and an encryption subkey
fn make() -> (SignedSecretKey, SignedPublicKey) {
    make_with(true)
}

/// the same, `primary_signs` false: a certify only primary
fn make_with(primary_signs: bool) -> (SignedSecretKey, SignedPublicKey) {
    make_full(primary_signs, now_secs())
}

/// the same, made at `created` (seconds since 1970)
fn make_full(primary_signs: bool, created: u32) -> (SignedSecretKey, SignedPublicKey) {
    let sec = SecretKeyParamsBuilder::default()
        .created_at(Timestamp::from_secs(created))
        .key_type(KeyType::Ed25519Legacy)
        .can_certify(true)
        .can_sign(primary_signs)
        .primary_user_id("Ann <ann@example.com>".into())
        .subkey(
            SubkeyParamsBuilder::default()
                .key_type(KeyType::Ed25519Legacy)
                .can_sign(true)
                .build()
                .unwrap(),
        )
        .subkey(
            SubkeyParamsBuilder::default()
                .key_type(KeyType::ECDH(ECCCurve::Curve25519Legacy))
                .can_encrypt(EncryptionCaps::All)
                .build()
                .unwrap(),
        )
        .build()
        .unwrap()
        .generate(rand::thread_rng())
        .unwrap();
    let public = sec.to_public_key();
    (sec, public)
}

fn sub(at: u32, more: Vec<SubpacketData>) -> Vec<Subpacket> {
    let mut v = vec![Subpacket::regular(SubpacketData::SignatureCreationTime(Timestamp::from_secs(at))).unwrap()];
    v.extend(more.into_iter().map(|d| Subpacket::regular(d).unwrap()));
    v
}

/// a key revocation of the primary, by itself
fn revoke_primary(sec: &SignedSecretKey, public: &mut SignedPublicKey) {
    let typ = SignatureType::KeyRevocation;
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &sec.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(now_secs(), vec![]);
    let rev = c.sign_key(&sec.primary_key, &Password::empty(), &public.primary_key).unwrap();
    public.details.revocation_signatures.push(rev);
}

/// a direct key signature with this lifetime, the newest self signature (the builder
/// signs its user id with the time of now, also for a key made earlier)
fn set_life(sec: &SignedSecretKey, public: &mut SignedPublicKey, life: u32) {
    let typ = SignatureType::Key;
    let made = now_secs() + 1;
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &sec.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(made, vec![SubpacketData::KeyExpirationTime(Duration::from_secs(life))]);
    let sig = c.sign_key(&sec.primary_key, &Password::empty(), &public.primary_key).unwrap();
    public.details.direct_signatures.push(sig);
}

/// a binding or revocation of subkey `i`, made `later` seconds after now
fn bind(sec: &SignedSecretKey, public: &mut SignedPublicKey, i: usize, typ: SignatureType, later: u32, more: Vec<SubpacketData>) {
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &sec.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(now_secs() + later, more);
    let sig = c
        .sign_subkey_binding(&sec.primary_key, &public.primary_key, &Password::empty(), &public.public_subkeys[i].key)
        .unwrap();
    public.public_subkeys[i].signatures.push(sig);
}

/// `DATA` signed by the signing subkey, armored
fn signed_by_subkey(sec: &SignedSecretKey) -> String {
    signed_by(&sec.secret_subkeys[0].key)
}

/// `DATA` signed by exactly this key, also one that may not
fn signed_by(key: &dyn pgp::types::SigningKey) -> String {
    DetachedSignature::sign_binary_data(
        rand::thread_rng(),
        &Box::new(key),
        &Password::empty(),
        HashAlgorithm::Sha256,
        DATA,
    )
    .unwrap()
    .to_armored_string(ArmorOptions::default())
    .unwrap()
}

#[test]
fn no_lifetime_or_zero_never_expires() {
    assert!(!expired(100, None, u32::MAX));
}

#[test]
fn a_new_key_and_its_subkeys_are_good() {
    let (sec, public) = make();
    let now = now_secs();
    assert!(primary_ok(&public, now));
    assert!(subkey_ok(&public, &public.public_subkeys[0], now, Use::Sign));
    assert!(!subkey_ok(&public, &public.public_subkeys[0], now, Use::Encrypt));
    assert!(subkey_ok(&public, &public.public_subkeys[1], now, Use::Encrypt));
    let keys = [public.clone()];
    assert!(verify_detached(DATA, &sign_detached(DATA, &sec).unwrap(), &keys).is_some());
    assert!(verify_detached(DATA, &signed_by_subkey(&sec), &keys).is_some());
}

#[test]
fn a_revoked_primary_counts_not_also_through_its_subkey() {
    let (sec, mut public) = make();
    let by_primary = signed_by(&sec.primary_key);
    let by_subkey = signed_by_subkey(&sec);
    revoke_primary(&sec, &mut public);
    let now = now_secs();
    assert!(!primary_ok(&public, now));
    assert!(!subkey_ok(&public, &public.public_subkeys[0], now, Use::Sign));
    let keys = [public];
    assert!(verify_detached(DATA, &by_primary, &keys).is_none());
    assert!(verify_detached(DATA, &by_subkey, &keys).is_none(), "the subkey of a revoked key");
}

#[test]
fn an_expired_primary_counts_not_after_its_end() {
    let (sec, mut public) = make();
    set_life(&sec, &mut public, 1_000);
    let created = public.primary_key.created_at().as_secs();
    assert!(primary_ok(&public, created + 500));
    assert!(primary_ok(&public, created + 999));
    assert!(!primary_ok(&public, created + 1_000), "at the end second it is over");
    assert!(!primary_ok(&public, created + 5_000));
    // its subkeys end with it
    assert!(!subkey_ok(&public, &public.public_subkeys[0], created + 5_000, Use::Sign));
}

#[test]
fn a_zero_lifetime_never_ends() {
    let (sec, mut public) = make();
    set_life(&sec, &mut public, 0);
    assert!(primary_ok(&public, u32::MAX));
}

#[test]
fn the_newest_binding_decides_the_sign_flag() {
    let (sec, mut public) = make();
    let no_sign = KeyFlags::default();
    // a newer binding without the sign flag: the subkey may sign no more
    bind(&sec, &mut public, 0, SignatureType::SubkeyBinding, 10, vec![SubpacketData::KeyFlags(no_sign)]);
    let now = now_secs() + 20;
    assert!(!subkey_ok(&public, &public.public_subkeys[0], now, Use::Sign));
    // and a newer one again with it: allowed again
    let mut sign = KeyFlags::default();
    sign.set_sign(true);
    bind(&sec, &mut public, 0, SignatureType::SubkeyBinding, 15, vec![SubpacketData::KeyFlags(sign)]);
    assert!(subkey_ok(&public, &public.public_subkeys[0], now, Use::Sign));
}

#[test]
fn a_revoked_or_expired_subkey_counts_not() {
    let (sec, mut public) = make();
    let mut sign = KeyFlags::default();
    sign.set_sign(true);
    bind(&sec, &mut public, 0, SignatureType::SubkeyBinding, 10, vec![
        SubpacketData::KeyFlags(sign),
        SubpacketData::KeyExpirationTime(Duration::from_secs(1)),
    ]);
    let sub_created = public.public_subkeys[0].key.created_at().as_secs();
    assert!(!subkey_ok(&public, &public.public_subkeys[0], sub_created + 100, Use::Sign));

    let (sec, mut public) = make();
    let by_subkey = signed_by_subkey(&sec);
    bind(&sec, &mut public, 0, SignatureType::SubkeyRevocation, 0, vec![]);
    assert!(!subkey_ok(&public, &public.public_subkeys[0], now_secs(), Use::Sign));
    assert!(verify_detached(DATA, &by_subkey, &[public]).is_none());
}

#[test]
fn an_encrypted_mail_signed_by_a_revoked_key_has_no_good_signer() {
    let (a_sec, mut a_pub) = make();
    let (b_sec, b_pub) = make();
    let armored = encrypt(DATA, std::slice::from_ref(&b_pub), Some(&a_sec)).unwrap();
    let d = decrypt(&armored, &b_sec, std::slice::from_ref(&a_pub)).unwrap();
    assert_eq!(d.data, DATA);
    assert!(d.signer.is_some(), "a good key signs");
    revoke_primary(&a_sec, &mut a_pub);
    let keys = [a_pub];
    let d = decrypt(&armored, &b_sec, &keys).unwrap();
    assert!(d.signer.is_none(), "revoked: no good signer");
    assert!(d.signed, "but it shows as signed, could not be checked");
}

#[test]
fn encrypt_takes_no_revoked_encryption_subkey() {
    let (b_sec, mut b_pub) = make();
    bind(&b_sec, &mut b_pub, 1, SignatureType::SubkeyRevocation, 0, vec![]);
    assert!(encrypt(DATA, &[b_pub], None).is_err());

    let (b_sec, mut b_pub) = make();
    revoke_primary(&b_sec, &mut b_pub);
    assert!(encrypt(DATA, &[b_pub], None).is_err(), "a revoked recipient key");
}

#[test]
fn a_revoked_user_id_does_not_hide_the_expiry() {
    let (sec, mut public) = make();
    set_life(&sec, &mut public, 1_000);
    // a revocation of the user id, newer then every self signature and without expiry
    let typ = SignatureType::CertRevocation;
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &sec.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(now_secs() + 5, vec![]);
    let id = public.details.users[0].id.clone();
    let rev = c
        .sign_certification(&sec.primary_key, &public.primary_key, &Password::empty(), pgp::types::Tag::UserId, &id)
        .unwrap();
    public.details.users[0].signatures.push(rev);
    let created = public.primary_key.created_at().as_secs();
    assert!(!primary_ok(&public, created + 5_000), "still expired");
}

#[test]
fn a_binding_without_flags_falls_back_to_the_algorithm() {
    let (sec, mut public) = make();
    // newer bindings without a key flags subpacket, like old keys have
    bind(&sec, &mut public, 0, SignatureType::SubkeyBinding, 10, vec![]);
    bind(&sec, &mut public, 1, SignatureType::SubkeyBinding, 10, vec![]);
    let now = now_secs() + 20;
    assert!(subkey_ok(&public, &public.public_subkeys[0], now, Use::Sign), "ed25519 can sign");
    assert!(!subkey_ok(&public, &public.public_subkeys[0], now, Use::Encrypt));
    assert!(subkey_ok(&public, &public.public_subkeys[1], now, Use::Encrypt), "ecdh can encrypt");
}

#[test]
fn a_certify_only_primary_signs_no_mail_but_its_subkey_does() {
    let (sec, public) = make_with(false);
    let keys = [public];
    assert!(verify_detached(DATA, &signed_by(&sec.primary_key), &keys).is_none());
    assert!(verify_detached(DATA, &signed_by_subkey(&sec), &keys).is_some());
    // what we send is signed with the key that may, so the other side can check it
    assert!(verify_detached(DATA, &sign_detached(DATA, &sec).unwrap(), &keys).is_some());
    let sent = encrypt(DATA, &keys, Some(&sec)).unwrap();
    let got = decrypt(&sent, &sec, &keys).unwrap();
    assert!(got.signed && got.signer.is_some());
}

#[test]
fn a_good_signature_gives_its_time() {
    let (sec, public) = make();
    let before = now_secs();
    let (_, at) = verify_detached(DATA, &sign_detached(DATA, &sec).unwrap(), &[public]).unwrap();
    assert!(at >= before - 2 && at <= now_secs() + 2, "{at}");
}

/// `DATA` signed by the primary with this creation time in the signature
fn signed_at_time(sec: &SignedSecretKey, at: u32) -> String {
    let hashed = vec![Subpacket::regular(SubpacketData::SignatureCreationTime(Timestamp::from_secs(at))).unwrap()];
    DetachedSignature::sign_binary_data_with_subpackets(
        rand::thread_rng(),
        &sec.primary_key,
        &Password::empty(),
        HashAlgorithm::Sha256,
        DATA,
        pgp::composed::SubpacketConfig::UserDefined { hashed, unhashed: Vec::new() },
    )
    .unwrap()
    .to_armored_string(ArmorOptions::default())
    .unwrap()
}

#[test]
fn a_signature_from_the_future_or_before_the_key_counts_not() {
    let (sec, public) = make();
    let keys = [public.clone()];
    let now = now_secs();
    assert!(verify_detached(DATA, &signed_at_time(&sec, now + 3 * 86_400), &keys).is_none(), "3 days ahead");
    assert!(verify_detached(DATA, &signed_at_time(&sec, now + 3_600), &keys).is_some(), "a clock an hour off is fine");
    let created = public.primary_key.created_at().as_secs();
    assert!(verify_detached(DATA, &signed_at_time(&sec, created - 1_000), &keys).is_none(), "before the key existed");
}

#[test]
fn a_signature_made_before_the_expiry_still_checks_after_it() {
    // a key made 1000 s ago that lived 100 s: it is over now
    let created = now_secs() - 1_000;
    let (sec, mut public) = make_full(true, created);
    set_life(&sec, &mut public, 100);
    assert!(!primary_ok(&public, now_secs()), "expired today");
    let keys = [public];
    // signed while it lived: still good. Signed after its end: not
    assert!(verify_detached(DATA, &signed_at_time(&sec, created + 10), &keys).is_some());
    assert!(verify_detached(DATA, &signed_at_time(&sec, created + 500), &keys).is_none());
}

#[test]
fn a_forged_self_signature_does_not_change_the_expiry() {
    let (sec, mut public) = make();
    set_life(&sec, &mut public, 1_000);
    // a newer "self signature" without expiry, made by an other key but claiming none:
    // it must not count, else the key would never end
    let (other, _) = make();
    let typ = SignatureType::Key;
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &other.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(now_secs() + 5, vec![]);
    let forged = c.sign_key(&other.primary_key, &Password::empty(), &public.primary_key).unwrap();
    public.details.direct_signatures.push(forged);
    let created = public.primary_key.created_at().as_secs();
    assert!(!primary_ok(&public, created + 5_000), "still expired");
}

#[test]
fn a_key_with_its_only_user_id_revoked_still_ends() {
    let (sec, mut public) = make();
    let id = public.details.users[0].id.clone();
    // the expiry on the user id itself (a newer certification), then that id revoked
    let typ = SignatureType::CertPositive;
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &sec.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(now_secs() + 2, vec![SubpacketData::KeyExpirationTime(Duration::from_secs(1_000))]);
    let cert = c
        .sign_certification(&sec.primary_key, &public.primary_key, &Password::empty(), pgp::types::Tag::UserId, &id)
        .unwrap();
    public.details.users[0].signatures.push(cert);
    let typ = SignatureType::CertRevocation;
    let mut c = SignatureConfig::from_key(rand::thread_rng(), &sec.primary_key, typ).unwrap();
    c.hashed_subpackets = sub(now_secs() + 5, vec![]);
    let rev = c
        .sign_certification(&sec.primary_key, &public.primary_key, &Password::empty(), pgp::types::Tag::UserId, &id)
        .unwrap();
    public.details.users[0].signatures.push(rev);
    let created = public.primary_key.created_at().as_secs();
    assert!(primary_ok(&public, created + 500));
    assert!(!primary_ok(&public, created + 5_000), "its end still counts");
}
