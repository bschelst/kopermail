//! Is a key still good to sign with: not revoked, not expired when the signature was
//! made, and for a subkey a real binding with the sign flag. Before any key or subkey
//! that matched the signature was taken, also a revoked one.

use pgp::composed::{SignedPublicKey, SignedPublicSubKey};
use pgp::packet::{Signature, SignatureType};
use pgp::types::KeyDetails as _;

/// seconds since 1970 of `sig`, None when it has no creation time (then it can not be
/// checked against an expiry and is refused)
pub(crate) fn made_at(sig: &Signature) -> Option<u32> {
    sig.created().map(|t| t.as_secs())
}

/// the newest of `sigs`, by their creation time
fn newest<'s>(sigs: impl Iterator<Item = &'s Signature>) -> Option<&'s Signature> {
    sigs.max_by_key(|s| made_at(s).unwrap_or(0))
}

/// expired at `at` when the self signature gives a lifetime that ended before it.
/// A lifetime of 0 means no expiry.
fn expired(created: u32, binding: Option<&Signature>, at: u32) -> bool {
    match binding.and_then(|b| b.key_expiration_time()).map(|d| d.as_secs()) {
        Some(life) if life > 0 => u64::from(created) + u64::from(life) < u64::from(at),
        _ => false,
    }
}

/// the primary key may sign at `at`: no valid revocation and not expired then
pub(crate) fn primary_ok(key: &SignedPublicKey, at: u32) -> bool {
    let p = &key.primary_key;
    let revoked = key.details.revocation_signatures.iter().any(|s| s.verify_key(p).is_ok());
    if revoked {
        return false;
    }
    // the expiry stands in the newest self signature, on a user id or direct on the key
    let own = key
        .details
        .users
        .iter()
        .flat_map(|u| u.signatures.iter())
        .chain(key.details.direct_signatures.iter())
        .filter(|s| {
            let ids = s.issuer_key_id();
            ids.is_empty() || ids.iter().any(|id| **id == p.legacy_key_id())
        });
    !expired(p.created_at().as_secs(), newest(own), at)
}

/// the subkey may sign at `at`: bound by its primary, not revoked, sign flag, not expired
pub(crate) fn subkey_ok(key: &SignedPublicKey, sub: &SignedPublicSubKey, at: u32) -> bool {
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
    binding.key_flags().sign() && !expired(sub.key.created_at().as_secs(), Some(binding), at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_lifetime_or_zero_never_expires() {
        assert!(!expired(100, None, u32::MAX));
    }
}
