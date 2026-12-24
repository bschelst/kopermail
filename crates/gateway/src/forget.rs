// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Sign out" in kopermail: the sign-in of one account goes away on this gateway too.
//! Only for the user that signed in, the name in the path is never from somewhere else.

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use session::remote::proto;

use crate::config::Paths;
use crate::logging::{pseudo, scrub};
use crate::server::{Shared, claim_slot, profile_dir};

/// a browser that just quit can hold its files a moment longer (windows)
const TRIES: u32 = 6;
const TRY_PAUSE: Duration = Duration::from_millis(400);

/// Stop the session of `user`/`label` and forget its sign-in. Ok only when it is gone.
pub(crate) async fn forget_sign_in(
    shared: &Shared,
    user: &str,
    label: &str,
    peer: SocketAddr,
) -> Result<()> {
    // the place of the profile: the open session goes first and no new one can start
    // meanwhile. It runs no browser, so max_connections does not count here
    let (id, _stop) = claim_slot(shared, user, label, peer, usize::MAX)
        .await
        .map_err(|reason| anyhow!(reason))?;
    let done = forget_claimed(shared, user, label).await;
    shared.status.remove(id);
    done
}

async fn forget_claimed(shared: &Shared, user: &str, label: &str) -> Result<()> {
    let Some(host) = shared.webview_host() else {
        return remove_profile(&shared.paths, user, label).await;
    };
    let (user, label) = (user.to_owned(), label.to_owned());
    tokio::task::spawn_blocking(move || host.forget(&user, &label))
        .await
        .context("webview host stopped")?
}

/// Remove the browser profile of one account, after every browser on it is ended.
async fn remove_profile(paths: &Paths, user: &str, label: &str) -> Result<()> {
    // the hello was checked already, but this one deletes: look again
    if !proto::valid_user(user) || !proto::valid_label(label) {
        bail!("not an account of this gateway");
    }
    let dir = profile_dir(paths, user, label);
    if !real_folder(&paths.profiles().join(user))? || !real_folder(&dir)? {
        return Ok(());
    }
    match session::end_browsers_on(&dir).await {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!("{}: ended {n} process(es) left on the profile", pseudo(label));
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // windows does not remove files that are in use, so there the remove tells it
        Err(e) if cfg!(windows) => tracing::warn!(
            "could not look for browsers on {}: {}",
            pseudo(label),
            scrub(&format!("{e:#}"), label)
        ),
        Err(e) => return Err(e.context("could not end the browser of this account")),
    }
    let mut tries = 1;
    loop {
        let gone = dir.clone();
        match tokio::task::spawn_blocking(move || std::fs::remove_dir_all(gone)).await? {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) if tries >= TRIES => {
                return Err(e).context("the browser profile on the gateway could not be removed");
            }
            Err(_) => tokio::time::sleep(TRY_PAUSE).await,
        }
        tries += 1;
    }
}

/// False when nothing is there. A link is refused, it can point to a other user.
fn real_folder(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_dir() => Ok(true),
        Ok(_) => bail!("the profile on the gateway is not a normal folder, not removed"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).context("cannot read the profile on the gateway"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::server::WebViewHost;
    use crate::users::Users;
    use std::sync::Arc;

    fn profile(paths: &Paths, user: &str, label: &str) -> std::path::PathBuf {
        let dir = profile_dir(paths, user, label);
        std::fs::create_dir_all(dir.join("Default")).unwrap();
        std::fs::write(dir.join("Default/Cookies"), b"x").unwrap();
        dir
    }

    #[tokio::test]
    async fn only_the_own_profile_goes() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths { root: root.path().to_path_buf() };
        let own = profile(&paths, "bart", "primary");
        let second = profile(&paths, "bart", "primary2");
        let other = profile(&paths, "anna", "primary");
        remove_profile(&paths, "bart", "primary").await.unwrap();
        assert!(!own.exists());
        assert!(second.exists() && other.exists());
        // nothing there anymore is fine too
        remove_profile(&paths, "bart", "primary").await.unwrap();
    }

    #[tokio::test]
    async fn a_label_never_leaves_the_folder_of_the_user() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths { root: root.path().to_path_buf() };
        let own = profile(&paths, "bart", "primary");
        let other = profile(&paths, "anna", "primary");
        for bad in ["", ".", "..", "../anna", "../anna/primary", "..\\anna", "/", "a/b", "C:"] {
            assert!(remove_profile(&paths, "bart", bad).await.is_err(), "{bad}");
        }
        for bad in ["", "..", "../profiles/anna", "Bart"] {
            assert!(remove_profile(&paths, bad, "primary").await.is_err(), "{bad}");
        }
        assert!(own.exists() && other.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_a_other_user_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths { root: root.path().to_path_buf() };
        let other = profile(&paths, "anna", "primary");
        std::os::unix::fs::symlink(paths.profiles().join("anna"), paths.profiles().join("bart")).unwrap();
        assert!(remove_profile(&paths, "bart", "primary").await.is_err());
        assert!(other.exists());
    }

    struct Phone {
        wipes: bool,
    }

    impl WebViewHost for Phone {
        fn open(&self, _: &str, _: &str, _: bool, _: &str, _: &str) -> Result<u32> {
            bail!("not in this test")
        }
        fn closed(&self, _: &str, _: &str) {}
        fn forget(&self, user: &str, label: &str) -> Result<()> {
            assert_eq!((user, label), ("bart", "primary"));
            if self.wipes { Ok(()) } else { bail!("not wiped") }
        }
    }

    #[tokio::test]
    async fn a_phone_that_did_not_wipe_is_a_error() {
        let peer: SocketAddr = "127.0.0.1:1".parse().unwrap();
        for wipes in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let paths = Paths { root: root.path().to_path_buf() };
            let host: Arc<dyn WebViewHost> = Arc::new(Phone { wipes });
            let shared = Shared::with_host(paths, Config::default(), Users::default(), Some(host));
            let done = forget_sign_in(&shared, "bart", "primary", peer).await;
            assert_eq!(done.is_ok(), wipes);
            assert_eq!(shared.status.count(), 0, "the slot is given back");
        }
    }
}
