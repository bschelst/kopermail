// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The copies from the windows installer update them self from the GitHub releases.
//! Velopack checks the package against the sha256 in the release feed, but that feed
//! is in the same release: who can change the release, can change both. So a update
//! goes in only with a signature of us over its file name, version and sha256
//! (scripts/sign-windows-updates.sh, the key is not in the repo). The sha256 is then
//! ours, and Velopack checks the package against it.

/// The public key the updates are signed with. The same key as the theme gallery
/// (themes/sign.sh): the text that is signed starts different, a signature for the
/// one is never good for the other.
pub const UPDATE_KEY: [u8; 32] = [
    0xa4, 0xd5, 0x2b, 0x5b, 0x53, 0xcc, 0x81, 0xa6, 0xe8, 0x1f, 0xde, 0x98, 0xfe, 0x57, 0x1f, 0x01,
    0xcc, 0x32, 0xe3, 0xc7, 0x59, 0x7f, 0xcb, 0xf4, 0x04, 0x7a, 0x44, 0xe6, 0xc3, 0xef, 0x15, 0xf6,
];

/// base64 of a ed25519 signature is 88, a bit room for a newline
pub const MAX_SIG: usize = 1024;

const MAX_PART: usize = 200;

/// The exact text that is signed. The script makes the same with printf.
pub fn message(file: &str, version: &str, sha256: &str) -> String {
    format!(
        "kopermail windows update\n{file}\n{version}\n{}\n",
        sha256.to_ascii_lowercase()
    )
}

/// name and version come from the feed (not trusted): only plain characters, so they
/// can not change the url or the signed text
fn plain(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= MAX_PART
        && !part.starts_with('.')
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Where the signature of a package is: next to it in the release of its version.
pub fn sig_url(repository: &str, version: &str, file: &str) -> Result<String, String> {
    if !plain(version) || !plain(file) {
        return Err("the update has a strange name, it is not used".into());
    }
    let repo = repository.trim_end_matches('/');
    Ok(format!("{repo}/releases/download/v{version}/{file}.sig"))
}

/// The update is from us: a good signature of [`UPDATE_KEY`].
pub fn check(file: &str, version: &str, sha256: &str, sig_text: &[u8]) -> Result<(), String> {
    check_with(&UPDATE_KEY, file, version, sha256, sig_text)
}

fn check_with(
    key: &[u8; 32],
    file: &str,
    version: &str,
    sha256: &str,
    sig_text: &[u8],
) -> Result<(), String> {
    use base64::Engine as _;
    use ed25519_dalek::{Signature, VerifyingKey};
    let bad = || format!("update {version} is not signed by Kopermail, it is not installed");
    // without a sha256 Velopack checks only sha1: not good enough to trust
    if !plain(file) || !plain(version) || !is_sha256(sha256) || sig_text.len() > MAX_SIG {
        return Err(bad());
    }
    let text = std::str::from_utf8(sig_text).map_err(|_| bad())?.trim();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| bad())?;
    let sig = Signature::try_from(raw.as_slice()).map_err(|_| bad())?;
    let key = VerifyingKey::from_bytes(key).map_err(|_| bad())?;
    key.verify_strict(message(file, version, sha256).as_bytes(), &sig)
        .map_err(|_| bad())
}

/// The update to download, only when it is signed by us: the full package, a delta
/// is checked per piece by Velopack and not the result of it.
#[cfg(windows)]
pub fn signed_update(
    repository: &str,
    info: &velopack::UpdateInfo,
) -> Result<velopack::UpdateInfo, String> {
    let target = &info.TargetFullRelease;
    let url = sig_url(repository, &target.Version, &target.FileName)?;
    let sig = velopack::download::download_url_as_string(&url, None).map_err(|e| {
        format!(
            "update {} has no signature, it is not installed: {e}",
            target.Version
        )
    })?;
    check(&target.FileName, &target.Version, &target.SHA256, sig.as_bytes())?;
    Ok(velopack::UpdateInfo {
        BaseRelease: None,
        DeltasToTarget: Vec::new(),
        ..info.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use ed25519_dalek::{Signer, SigningKey};

    const FILE: &str = "Kopermail.Gateway-0.4.160-gateway-win-x64-full.nupkg";
    const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    fn signed(key: &SigningKey, file: &str, version: &str, sha: &str) -> Vec<u8> {
        let sig = key.sign(message(file, version, sha).as_bytes());
        let mut text = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());
        text.push('\n');
        text.into_bytes()
    }

    #[test]
    fn a_good_signature_is_taken_and_a_changed_package_not() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let public = key.verifying_key().to_bytes();
        let sig = signed(&key, FILE, "0.4.160", SHA);
        assert!(check_with(&public, FILE, "0.4.160", SHA, &sig).is_ok());
        // upper case sha in the feed is the same sha
        assert!(check_with(&public, FILE, "0.4.160", &SHA.to_uppercase(), &sig).is_ok());
        let other = SHA.replace('9', "8");
        assert!(check_with(&public, FILE, "0.4.160", &other, &sig).is_err());
        assert!(check_with(&public, FILE, "0.4.161", SHA, &sig).is_err());
        assert!(check_with(&public, "Other-full.nupkg", "0.4.160", SHA, &sig).is_err());
    }

    #[test]
    fn a_other_key_or_no_sha256_is_refused() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let stranger = SigningKey::from_bytes(&[9; 32]);
        let public = key.verifying_key().to_bytes();
        let sig = signed(&stranger, FILE, "0.4.160", SHA);
        assert!(check_with(&public, FILE, "0.4.160", SHA, &sig).is_err());
        let empty = signed(&key, FILE, "0.4.160", "");
        assert!(check_with(&public, FILE, "0.4.160", "", &empty).is_err());
        assert!(check_with(&public, FILE, "0.4.160", SHA, b"not base64 !!").is_err());
        assert!(check_with(&public, FILE, "0.4.160", SHA, &[b'A'; MAX_SIG + 1]).is_err());
    }

    #[test]
    fn the_url_takes_only_plain_names() {
        let repo = "https://github.com/bschelst/kopermail";
        assert_eq!(
            sig_url(repo, "0.4.160", FILE).unwrap(),
            format!("{repo}/releases/download/v0.4.160/{FILE}.sig")
        );
        assert!(sig_url(repo, "0.4.160/../../x", FILE).is_err());
        assert!(sig_url(repo, "0.4.160", "a?b").is_err());
        assert!(sig_url(repo, "", FILE).is_err());
        assert!(sig_url(repo, "0.4.160", "..").is_err());
    }

    #[test]
    fn the_real_key_is_a_valid_key() {
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&UPDATE_KEY).is_ok());
    }
}
