// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The passwords in a backup, locked with a passphrase: argon2id makes the key from it,
//! aes-256-gcm locks the json of the secrets. Both from vetted crates, nothing own.

use lang::tr;
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// 64 MiB, 3 passes: slow enough for guessing, fine once at export and restore
const M_KIB: u32 = 64 * 1024;
const T_COST: u32 = 3;
const P_COST: u32 = 1;
/// tied to the file kind, a sealed part of something else does not open here
const AAD: &[u8] = b"kopermail-backup-secrets-v1";
pub(crate) const MIN_PASSPHRASE: usize = 8;
/// the locked secrets of a backup are small, bigger is no backup of ours
const MAX_SEALED: usize = 4 * 1024 * 1024;
/// the most a backup file may ask from argon2: 256 MiB, 6 passes, 1 lane. What we
/// write (64 MiB, 3, 1) is under it, a crafted file can not make the restore hang
const MAX_M_KIB: u32 = 256 * 1024;
const MAX_T: u32 = 6;
const MAX_P: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Sealed {
    pub kdf: String,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: String,
    pub nonce: String,
    pub data: String,
}

fn key(pass: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<Zeroizing<[u8; 32]>, String> {
    let params = Params::new(m, t, p, Some(32)).map_err(|e| tr!("bad key settings: {e}", e = e))?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, out.as_mut())
        .map_err(|e| tr!("no key: {e}", e = e))?;
    Ok(out)
}

pub(crate) fn seal(plain: &[u8], pass: &str) -> Result<Sealed, String> {
    if pass.chars().count() < MIN_PASSPHRASE {
        return Err(tr!("the passphrase needs at least {min} characters", min = MIN_PASSPHRASE));
    }
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    rand::rng().fill_bytes(&mut salt);
    rand::rng().fill_bytes(&mut nonce);
    let k = key(pass, &salt, M_KIB, T_COST, P_COST)?;
    let cipher = Aes256Gcm::new_from_slice(k.as_ref()).map_err(|_| tr!("bad key length").to_string())?;
    let data = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: AAD,
            },
        )
        .map_err(|_| tr!("the passwords could not be locked").to_string())?;
    Ok(Sealed {
        kdf: "argon2id".into(),
        m_kib: M_KIB,
        t: T_COST,
        p: P_COST,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
        data: B64.encode(data),
    })
}

/// Err for a wrong passphrase, a changed file or settings out of range (a file that
/// asks for more then MAX_M_KIB, MAX_T or MAX_P is refused before argon2 runs).
pub(crate) fn open(s: &Sealed, pass: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let sane = s.kdf == "argon2id"
        && (8 * 1024..=MAX_M_KIB).contains(&s.m_kib)
        && (1..=MAX_T).contains(&s.t)
        && (1..=MAX_P).contains(&s.p)
        && s.data.len() <= MAX_SEALED;
    if !sane {
        return Err(tr!("the locked passwords in this backup are not of a kind we read").into());
    }
    let salt = B64
        .decode(&s.salt)
        .map_err(|_| tr!("broken backup").to_string())?;
    let nonce = B64
        .decode(&s.nonce)
        .map_err(|_| tr!("broken backup").to_string())?;
    let data = B64
        .decode(&s.data)
        .map_err(|_| tr!("broken backup").to_string())?;
    if !(8..=64).contains(&salt.len()) || nonce.len() != 12 {
        return Err(tr!("broken backup").into());
    }
    let k = key(pass, &salt, s.m_kib, s.t, s.p)?;
    let cipher = Aes256Gcm::new_from_slice(k.as_ref()).map_err(|_| tr!("bad key length").to_string())?;
    cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &data,
                aad: AAD,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| tr!("wrong passphrase, or the backup was changed").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_open() {
        let s = seal(b"{\"a\":1}", "correct horse").unwrap();
        assert_eq!(open(&s, "correct horse").unwrap().as_slice(), b"{\"a\":1}");
        assert!(open(&s, "wrong horse!").is_err());
        assert!(seal(b"x", "short").is_err());
        let mut bad = s.clone();
        bad.m_kib = u32::MAX;
        assert!(open(&bad, "correct horse").is_err());
        let mut changed = s;
        changed.data = B64.encode(b"0123456789abcdef0123");
        assert!(open(&changed, "correct horse").is_err());
    }

    /// a file asking more then the caps is refused at once, the time shows argon2 did
    /// not run (1 GiB and 10 passes would take seconds)
    #[test]
    fn too_heavy_kdf_is_refused_before_argon2() {
        let ours = Sealed {
            kdf: "argon2id".into(),
            m_kib: M_KIB,
            t: T_COST,
            p: P_COST,
            salt: B64.encode([1u8; 16]),
            nonce: B64.encode([2u8; 12]),
            data: B64.encode([3u8; 32]),
        };
        const { assert!(M_KIB <= MAX_M_KIB && T_COST <= MAX_T && P_COST <= MAX_P) };
        let heavy = [
            Sealed {
                m_kib: MAX_M_KIB + 1,
                ..ours.clone()
            },
            Sealed {
                m_kib: 1024 * 1024,
                t: 10,
                ..ours.clone()
            },
            Sealed {
                t: MAX_T + 1,
                ..ours.clone()
            },
            Sealed {
                p: MAX_P + 1,
                ..ours.clone()
            },
        ];
        for s in heavy {
            let start = std::time::Instant::now();
            let e = open(&s, "correct horse").unwrap_err();
            assert!(e.contains("not of a kind we read"), "{e}");
            assert!(start.elapsed() < std::time::Duration::from_millis(50));
        }
    }
}
