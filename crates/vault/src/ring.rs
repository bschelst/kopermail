// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One entry in the keyring of the system. The names are the same as keyring 3 made them, so
//! the keys of an earlier version are found (and the other way around).

use keyring_core::api::CredentialStoreApi as _;
use keyring_core::{Entry, Result};

#[cfg(target_os = "macos")]
use apple_native_keyring_store::keychain::Store;
#[cfg(windows)]
use windows_native_keyring_store::Store;
#[cfg(all(unix, not(target_os = "macos")))]
use zbus_secret_service_keyring_store::Store;

/// A new store every time: on linux it holds a connection to the keyring service, and that one
/// is dead after the service did restart.
pub(crate) fn entry(service: &str, user: &str) -> Result<Entry> {
    Store::new()?.build(service, user, None)
}

/// Runs `f` on a thread of its own and waits for it. The keyring blocks with a runtime of its
/// own, and inside an other runtime that is a panic.
pub(crate) fn on_own_thread<T: Send>(f: impl FnOnce() -> T + Send) -> std::result::Result<T, String> {
    std::thread::scope(|s| {
        let run = std::thread::Builder::new().name("keyring".into()).spawn_scoped(s, f);
        run.map_err(|e| e.to_string())?.join().map_err(|_| "the keyring call did crash".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_own_thread_gives_its_answer_and_a_crash_in_it_is_an_error() {
        let here = std::thread::current().id();
        assert!(on_own_thread(|| std::thread::current().id()).unwrap() != here);
        assert!(on_own_thread(|| -> () { panic!("test") }).is_err());
    }

    // needs a keyring that is open: dbus-run-session with gnome-keyring-daemon --unlock
    #[test]
    #[ignore]
    fn a_secret_is_kept_changed_and_removed() {
        let user = format!("test-{}", std::process::id());
        let ring = || entry("kopermail-test", &user).unwrap();
        let gone = || matches!(ring().get_password(), Err(keyring_core::Error::NoEntry));
        assert!(gone());
        ring().set_password("one").unwrap();
        ring().set_password("two").unwrap();
        assert_eq!(ring().get_password().unwrap(), "two");
        ring().delete_credential().unwrap();
        assert!(gone());
    }
}
