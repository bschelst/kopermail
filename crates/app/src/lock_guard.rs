// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The lock settings (pin, pattern, lock on start, auto lock) have a copy in the system
//! keyring. The settings file alone is not trusted for them: setting "pin_hash" to null
//! in the file took the lock away. At start the keyring copy wins over the file.
//!
//! Guards against editing the file, not against someone who can also read and write the
//! keyring of the user (that one can open the mail cache too). Without a keyring it works
//! like before, only the file.

use std::path::Path;

use settings::{Lock, Settings};

/// keyring name per settings file, so a test or second profile with other config dirs
/// never gets the lock of the real one
fn secret_name(settings_file: &Path) -> String {
    format!("lock-settings-{:016x}", fnv1a(settings_file.to_string_lossy().as_bytes()))
}

/// stable over rust versions (the std hasher is not), only for a name
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What the lock should be: the keyring copy when there is a valid one, else the file.
/// `true` in the second field when the file was changed outside the app.
fn choose(file: &Lock, kept: Option<&str>) -> (Lock, bool) {
    let Some(text) = kept else {
        return (file.clone(), false);
    };
    match serde_json::from_str::<Lock>(text) {
        Ok(k) if &k == file => (k, false),
        Ok(k) => (k, true),
        Err(e) => {
            // a broken copy does not unlock anything: keep the file, say it in the log
            tracing::warn!("lock copy in the keyring is not readable, the file is used: {e}");
            (file.clone(), false)
        }
    }
}

/// At start, before the lock screen is decided. Blocks on the keyring (d-bus), so call it
/// outside the tokio runtime. Returns true when the file was set back.
pub(crate) fn enforce(settings_file: &Path, settings: &mut Settings) -> bool {
    let name = secret_name(settings_file);
    let kept = vault::secret_get(&name);
    let (lock, changed) = choose(&settings.lock, kept.as_deref());
    if changed {
        tracing::warn!(
            "the lock settings in the settings file were changed outside the app, the kept ones are used"
        );
        settings.lock = lock;
        if let Err(e) = settings::save(settings_file, settings) {
            tracing::warn!("settings file not set back: {e}");
        }
        return true;
    }
    if kept.is_none() && settings.lock.has_pin() {
        // first start with this version: take the lock as it is now
        store(settings_file, &settings.lock);
    }
    false
}

/// After a change of the lock in the app. No pin: the copy goes, else it is written.
/// On a thread of its own, the keyring can block for a while.
pub(crate) fn store(settings_file: &Path, lock: &Lock) {
    let name = secret_name(settings_file);
    let value = if lock.has_pin() {
        match serde_json::to_string(lock) {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::warn!("lock copy not made: {e}");
                return;
            }
        }
    } else {
        None
    };
    std::thread::spawn(move || match value {
        Some(v) => {
            if let Err(e) = vault::secret_set(&name, &v) {
                tracing::warn!("lock copy not kept in the keyring, only the file has it: {e}");
            }
        }
        None => vault::secret_delete(&name),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_pin() -> Lock {
        Lock {
            pin_hash: Some("$argon2id$v=19$m=1,t=1,p=1$c2FsdA$aGFzaA".into()),
            lock_on_start: true,
            ..Lock::default()
        }
    }

    #[test]
    fn no_copy_keeps_the_file() {
        let file = Lock::default();
        assert_eq!(choose(&file, None), (file, false));
    }

    #[test]
    fn pin_removed_in_the_file_comes_back() {
        let kept = serde_json::to_string(&with_pin()).unwrap();
        let (lock, changed) = choose(&Lock::default(), Some(&kept));
        assert!(changed);
        assert_eq!(lock, with_pin());
    }

    #[test]
    fn lock_on_start_switched_off_in_the_file_comes_back() {
        let kept = serde_json::to_string(&with_pin()).unwrap();
        let file = Lock {
            lock_on_start: false,
            ..with_pin()
        };
        assert_eq!(choose(&file, Some(&kept)), (with_pin(), true));
    }

    #[test]
    fn same_as_the_copy_is_no_change() {
        let kept = serde_json::to_string(&with_pin()).unwrap();
        assert_eq!(choose(&with_pin(), Some(&kept)), (with_pin(), false));
    }

    #[test]
    fn broken_copy_keeps_the_file() {
        let (lock, changed) = choose(&with_pin(), Some("not json"));
        assert!(!changed);
        assert_eq!(lock, with_pin());
    }

    #[test]
    fn name_differs_per_settings_file() {
        let a = secret_name(Path::new("/home/a/.config/kopermail/settings.json"));
        let b = secret_name(Path::new("/tmp/x/kopermail/settings.json"));
        assert_ne!(a, b);
        assert_eq!(a, secret_name(Path::new("/home/a/.config/kopermail/settings.json")));
    }
}
