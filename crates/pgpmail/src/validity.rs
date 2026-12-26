// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Is a key still good: not revoked, not expired at the given time, and for a subkey a
//! real binding with the right flag. A subkey is never better then its primary: a
//! revoked or expired primary makes all its subkeys useless too, like GnuPG does.

use pgp::composed::{SignedPublicKey, SignedPublicSubKey};
use pgp::packet::{Signature, SignatureType, SubpacketData};
use pgp::types::{KeyDetails as _, Tag};

/// a signature made more then this far in the future is refused (clock skew allowed)
const MAX_FUTURE_SECS: u64 = 24 * 60 * 60;

/// what a subkey must be allowed to do
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    Sign,
    Encrypt,
}

/// seconds since 1970 of `sig`, None when it has no creation time (then it can not be
/// checked against an expiry and is refused)
pub(crate) fn made_at(sig: &Signature) -> Option<u32> {
    sig.created().map(|t| t.as_secs())
}

/// now in the u32 seconds of pgp
pub(crate) fn now_secs() -> u32 {
    pgp::types::Timestamp::now().as_secs()
}

/// the newest of `sigs`, by their creation time
fn newest<'s>(sigs: impl Iterator<Item = &'s Signature>) -> Option<&'s Signature> {
    sigs.max_by_key(|s| made_at(s).unwrap_or(0))
}

/// expired at `at` when the self signature gives a lifetime that ended at or before it.
/// A lifetime of 0, or none, means no expiry.
fn expired(created: u32, binding: Option<&Signature>, at: u32) -> bool {
    match binding.and_then(|b| b.key_expiration_time()).map(|d| d.as_secs()) {
        Some(life) if life > 0 => u64::from(created) + u64::from(life) <= u64::from(at),
        _ => false,
    }
}

/// a self certification of a user id (not its revocation)
fn is_cert(s: &Signature) -> bool {
    matches!(
        s.typ(),
        Some(
            SignatureType::CertGeneric
                | SignatureType::CertPersona
                | SignatureType::CertCasual
                | SignatureType::CertPositive
        )
    )
}

/// the signature has a key flags subpacket at all. Without one (old keys) the algorithm
/// says what the key may do, like GnuPG
fn has_flags(s: &Signature) -> bool {
    s.config()
        .is_some_and(|c| c.hashed_subpackets().any(|p| matches!(p.data, SubpacketData::KeyFlags(_))))
}

/// the self signature that holds the expiry and flags of the primary: the newest
/// certification of the primary user id, iso the newest of any user id (a later refresh
/// of a second id without expiry would else make the key "never expire"). Direct key
/// signatures count too. Revocations of a user id never count: they carry no expiry and
/// would make an expired key look endless. A revoked user id is skipped as a whole.
fn primary_self_sig(key: &SignedPublicKey) -> Option<&Signature> {
    newest(primary_self_sigs(key).into_iter())
}

/// all self signatures that can carry the expiry and flags of the primary, see
/// primary_self_sig
fn primary_self_sigs(key: &SignedPublicKey) -> Vec<&Signature> {
    let p = &key.primary_key;
    // only signatures this key really made (checked, not by the issuer they claim): a
    // changed key file could else bring a forged newest one without expiry, or a forged
    // revocation of the user id that hides the real expiry
    let all: Vec<Vec<&Signature>> = key
        .details
        .users
        .iter()
        .map(|u| {
            u.signatures
                .iter()
                .filter(|s| s.verify_certification(p, Tag::UserId, &u.id).is_ok())
                .collect::<Vec<_>>()
        })
        .collect();
    let revoked = |sigs: &Vec<&Signature>| sigs.iter().any(|s| s.typ() == Some(SignatureType::CertRevocation));
    // a revoked user id counts not, as long as an other one lives. When all are revoked
    // their certifications still give the expiry: else such a key would never end
    let live: Vec<Vec<&Signature>> = all.iter().filter(|s| !revoked(s)).cloned().collect();
    let users = if live.is_empty() { all } else { live };
    let primary_cert = |sigs: &Vec<&Signature>| sigs.iter().any(|s| is_cert(s) && s.is_primary());
    let has_primary = users.iter().any(primary_cert);
    let picked = users
        .iter()
        .filter(|sigs| !has_primary || primary_cert(sigs))
        .flat_map(|sigs| sigs.iter().copied())
        .filter(|s| is_cert(s));
    let direct = key
        .details
        .direct_signatures
        .iter()
        .filter(|s| s.typ() == Some(SignatureType::Key) && s.verify_key(p).is_ok());
    picked.chain(direct).collect()
}

/// the primary key is good at `at`: no valid revocation, made before `at` and not
/// expired then
pub(crate) fn primary_ok(key: &SignedPublicKey, at: u32) -> bool {
    let p = &key.primary_key;
    let revoked = key
        .details
        .revocation_signatures
        .iter()
        .any(|s| s.verify_key(p).is_ok());
    let created = p.created_at().as_secs();
    !revoked && created <= at && !expired(created, primary_self_sig(key), at)
}

/// the primary itself may sign: its self signature says so, or it has no flags and the
/// algorithm can sign. A certify only primary (with signing subkeys) signs no mail.
pub(crate) fn primary_may_sign(key: &SignedPublicKey) -> bool {
    // the flags of the newest self signature that has them: a later one without flags
    // (only a new expiry, say) does not make a certify only key a signing one
    let sigs = primary_self_sigs(key);
    match newest(sigs.into_iter().filter(|s| has_flags(s))) {
        Some(s) => s.key_flags().sign(),
        None => key.primary_key.algorithm().can_sign(),
    }
}

/// the subkey may be used for `want` at `at`: its primary is good, it is bound by that
/// primary, not revoked, has the flag, was made before `at` and is not expired
pub(crate) fn subkey_ok(key: &SignedPublicKey, sub: &SignedPublicSubKey, at: u32, want: Use) -> bool {
    if !primary_ok(key, at) {
        return false;
    }
    let p = &key.primary_key;
    let valid = |typ: SignatureType| {
        sub.signatures
            .iter()
            .filter(move |s| s.typ() == Some(typ))
            .filter(|s| s.verify_subkey_binding(p, &sub.key).is_ok())
    };
    if valid(SignatureType::SubkeyRevocation).next().is_some() {
        return false;
    }
    let Some(binding) = newest(valid(SignatureType::SubkeyBinding)) else {
        return false;
    };
    let alg = sub.key.algorithm();
    let allowed = if has_flags(binding) {
        let flags = binding.key_flags();
        match want {
            Use::Sign => flags.sign(),
            Use::Encrypt => flags.encrypt_comms() || flags.encrypt_storage(),
        }
    } else {
        match want {
            Use::Sign => alg.can_sign(),
            Use::Encrypt => alg.can_encrypt(),
        }
    };
    let created = sub.key.created_at().as_secs();
    allowed && created <= at && !expired(created, Some(binding), at)
}

/// the primary or one subkey of a key, to check a signature against
#[derive(Clone, Copy)]
pub(crate) enum Who<'k> {
    Primary(&'k SignedPublicKey),
    Sub(&'k SignedPublicSubKey),
}

/// `key` made the signature: `check` says for the primary or one of its subkeys whether
/// that one made it and gives the signature. It only counts when the key that made it
/// was good when it signed, and the time is not in the future. Gives the time it was
/// signed (seconds since 1970), so the mail can show it: an old signed mail sent again
/// later still checks, the date gives that away.
pub(crate) fn good_signer<'s>(
    key: &SignedPublicKey,
    check: impl Fn(Who<'_>) -> Option<&'s Signature>,
) -> Option<u32> {
    let fits = |sig: &Signature| {
        made_at(sig).filter(|at| u64::from(*at) <= u64::from(now_secs()) + MAX_FUTURE_SECS)
    };
    if let Some(at) = check(Who::Primary(key)).and_then(fits) {
        return (primary_may_sign(key) && primary_ok(key, at)).then_some(at);
    }
    key.public_subkeys.iter().find_map(|s| {
        check(Who::Sub(s))
            .and_then(fits)
            .filter(|at| subkey_ok(key, s, *at, Use::Sign))
    })
}

#[cfg(test)]
mod tests;
