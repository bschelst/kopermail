// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The key that encrypts the local mail cache. It lives in the system keyring
//! (Secret Service / KWallet on Linux, Keychain, Credential Manager). Only when no keyring
//! is there it falls back to a key file with 0600, and the caller can tell the user that.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::Path;

use rand::RngCore;

const SERVICE: &str = "kopermail";
/// keyring service of the earlier name, its key moves over once
const OLD_SERVICE: &str = "rust-outlook";
const ACCOUNT: &str = "mail-cache-key";
const KEY_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("key file: {0}")]
    Io(#[from] std::io::Error),
    #[error("the stored cache key is damaged")]
    BadKey,
    #[error("the system keyring holds the cache key but can not be used now ({0}), unlock it and start again")]
    KeyringLocked(String),
}

/// next to the key file: says the key lives in the keyring. No secret in it.
fn keyring_marker(key_file: &Path) -> std::path::PathBuf {
    key_file.with_extension("in-keyring")
}

/// 32 random bytes as 64 lowercase hex chars. Debug never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct CacheKey(String);

impl CacheKey {
    pub fn generate() -> Self {
        let mut bytes = [0u8; KEY_BYTES];
        rand::rng().fill_bytes(&mut bytes);
        Self(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    pub fn parse(text: &str) -> Result<Self, VaultError> {
        let text = text.trim();
        let ok = text.len() == KEY_BYTES * 2
            && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if ok {
            Ok(Self(text.to_owned()))
        } else {
            Err(VaultError::BadKey)
        }
    }

    pub fn hex(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CacheKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CacheKey(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Keyring,
    /// no keyring available, less safe: anybody who can read the file can read the cache
    KeyFile,
}

impl KeySource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keyring => "system keyring",
            Self::KeyFile => "key file (no keyring found, less safe)",
        }
    }
}

/// Get the key, or make one the first time. `key_file` is only used without a keyring.
/// Call this outside a tokio runtime, the keyring backend blocks.
pub fn cache_key(key_file: &Path) -> Result<(CacheKey, KeySource), VaultError> {
    // once per run: the keyring is a d-bus round trip (or a prompt), and every account
    // opens its cache with the same key. It is in memory for the whole run anyway.
    static KNOWN: std::sync::Mutex<Option<(std::path::PathBuf, CacheKey, KeySource)>> =
        std::sync::Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((file, key, source)) = known.as_ref()
        && file == key_file
    {
        return Ok((key.clone(), *source));
    }
    let marker = keyring_marker(key_file);
    // the cache was made with the key file and the keyring never had the key: stay on
    // the file. A keyring that works later has no entry, a new key from it does not
    // open that cache and the app does not start anymore
    if key_file.exists() && !marker.exists() {
        let found = (from_file(key_file)?, KeySource::KeyFile);
        *known = Some((key_file.to_path_buf(), found.0.clone(), found.1));
        return Ok(found);
    }
    let found = match from_keyring() {
        Ok(key) => {
            if !marker.exists() {
                // only a hint for later runs, a failed write changes nothing now
                if let Err(e) = std::fs::write(&marker, b"") {
                    tracing::debug!("keyring marker not written: {e}");
                }
            }
            (key, KeySource::Keyring)
        }
        // the key is in the keyring but that is locked or refused: a new key file would
        // make a second key that does not open the cache. Stop iso of that
        Err(e) if marker.exists() && !key_file.exists() => {
            return Err(VaultError::KeyringLocked(e));
        }
        Err(e) => {
            tracing::warn!("system keyring not usable, using the key file: {e}");
            (from_file(key_file)?, KeySource::KeyFile)
        }
    };
    *known = Some((key_file.to_path_buf(), found.0.clone(), found.1));
    Ok(found)
}

/// The key under the earlier app name, if there is a valid one.
fn take_old_key() -> Option<CacheKey> {
    let entry = ring::entry(OLD_SERVICE, ACCOUNT).ok()?;
    let text = entry.get_password().ok()?;
    match CacheKey::parse(&text) {
        Ok(k) => Some(k),
        Err(e) => {
            tracing::warn!("old keyring key is not valid, ignored: {e}");
            None
        }
    }
}

fn forget_old_key() {
    if let Ok(entry) = ring::entry(OLD_SERVICE, ACCOUNT) {
        match entry.delete_credential() {
            Ok(()) => tracing::info!("cache key moved to the new keyring name"),
            Err(e) => tracing::warn!("old keyring key not removed: {e}"),
        }
    }
}

fn from_keyring() -> Result<CacheKey, String> {
    let entry = ring::entry(SERVICE, ACCOUNT).map_err(|e| e.to_string())?;
    match entry.get_password() {
        Ok(text) => CacheKey::parse(&text).map_err(|e| e.to_string()),
        Err(keyring_core::Error::NoEntry) => {
            // after the rename the key is still under the old name, without it the
            // cache can not be opened anymore
            let old = take_old_key();
            let key = old.clone().unwrap_or_else(CacheKey::generate);
            entry.set_password(key.hex()).map_err(|e| e.to_string())?;
            // read it back, a keyring that silently drops writes would lose the cache
            let back = entry.get_password().map_err(|e| e.to_string())?;
            if back != key.hex() {
                return Err("keyring did not keep the key".into());
            }
            // only now the old one may go, the new copy is read back ok
            if old.is_some() {
                forget_old_key();
            }
            Ok(key)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// A secret file others can read gets 0600 again. On windows the user profile acl
/// protects it, there is nothing to do.
fn tighten(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Ok(meta) = fs::metadata(path)
            && meta.permissions().mode() & 0o077 != 0
        {
            tracing::warn!("{} was readable by others, set to 0600", path.display());
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn from_file(path: &Path) -> Result<CacheKey, VaultError> {
    tighten(path);
    if let Ok(text) = fs::read_to_string(path) {
        return CacheKey::parse(&text);
    }
    let key = CacheKey::generate();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // first whole in a file next to it, then under its name: a crash half way left a key
    // file nobody could read
    let tmp = path.with_extension(format!("new{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let placed = write_new(&tmp, &key).and_then(|()| place(&tmp, path));
    let _ = fs::remove_file(&tmp);
    match placed {
        Ok(()) => Ok(key),
        // an other start of the app was first, its key is the one
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => CacheKey::parse(&fs::read_to_string(path)?),
        Err(e) => Err(e.into()),
    }
}

fn write_new(path: &Path, key: &CacheKey) -> std::io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(key.hex().as_bytes())?;
    f.sync_all()
}

/// Give the finished file its name, never over a key that is there already.
fn place(tmp: &Path, path: &Path) -> std::io::Result<()> {
    match fs::hard_link(tmp, path) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e),
        // a disk without hard links
        Err(_) if !path.exists() => fs::rename(tmp, path)?,
        Err(e) => return Err(e),
        Ok(()) => {}
    }
    // the name has to be on the disk too before the cache is written with this key
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let _ = fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// keyring service for the other secrets of the app (api keys of AI assistants)
const SECRET_SERVICE: &str = "kopermail-secret";

/// Keep a secret in the system keyring. Never in a file: without a keyring this fails
/// and the caller tells the user.
pub fn secret_set(name: &str, value: &str) -> Result<(), String> {
    // a new google token is kept from async code, the keyring did panic there
    ring::on_own_thread(|| {
        let entry = ring::entry(SECRET_SERVICE, name).map_err(|e| e.to_string())?;
        entry.set_password(value).map_err(|e| e.to_string())
    })?
}

pub fn secret_get(name: &str) -> Option<String> {
    ring::entry(SECRET_SERVICE, name)
        .ok()?
        .get_password()
        .ok()
}

/// True only when the keyring says it has nothing under this name, not when it is locked
pub fn secret_absent(name: &str) -> bool {
    let got = ring::entry(SECRET_SERVICE, name).and_then(|e| e.get_password());
    matches!(got, Err(keyring_core::Error::NoEntry))
}

pub fn secret_delete(name: &str) {
    secret_remove(name);
}

/// Like `secret_delete`. False: it can still be there, the keyring did not take it
pub fn secret_remove(name: &str) -> bool {
    let gone = ring::entry(SECRET_SERVICE, name).and_then(|e| e.delete_credential());
    match gone {
        Ok(()) | Err(keyring_core::Error::NoEntry) => true,
        Err(e) => {
            tracing::warn!("a secret could not be removed from the keyring: {e}");
            false
        }
    }
}

pub mod pin;
mod ring;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_format() {
        let k = CacheKey::generate();
        assert_eq!(k.hex().len(), 64);
        assert_eq!(CacheKey::parse(k.hex()).unwrap(), k);
        assert!(CacheKey::parse("nothex").is_err());
        assert!(CacheKey::parse(&"A".repeat(64)).is_err());
        assert_eq!(format!("{k:?}"), "CacheKey(***)");
    }

    #[test]
    fn key_file_is_made_once_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("cache.key");
        let a = from_file(&path).unwrap();
        assert_eq!(from_file(&path).unwrap(), a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::write(&path, "damaged").unwrap();
        assert!(from_file(&path).is_err());
    }
}
