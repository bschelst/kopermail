// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Updates that install them self, only for a copy from the windows installer: the
//! new package comes from the GitHub releases (signed by us, outlook_core::update_sig,
//! and Velopack checks its sha256), and goes
//! in when Kopermail closes, or with Restart now. Not at a start: there is no one
//! instance lock, a second start would update under a running copy. Every other copy
//! (linux, mac, the zip) is "not installed" here and keeps the link to the release page.
//!
//! The calls block (file and network): run them off the ui thread.

/// the updater is started (once per run, a double click or the quit after Restart now
/// may not start a second one)
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn first_start() -> bool {
    !STARTED.swap(true, std::sync::atomic::Ordering::SeqCst)
}

#[cfg(windows)]
mod imp {
    use lang::tr;
    use velopack::{UpdateCheck, UpdateManager, sources::GithubSource};

    fn manager() -> Option<UpdateManager> {
        // only real releases, no pre-releases; not installed gives a error here
        let source = GithubSource::new(env!("CARGO_PKG_REPOSITORY"), None, false);
        UpdateManager::new(source, None, None).ok()
    }

    pub fn installed() -> bool {
        manager().is_some_and(|m| !m.get_is_portable())
    }

    /// Download the newest release when there is one. The version that is ready, or
    /// None when this is the newest.
    pub fn download_newest() -> Result<Option<String>, String> {
        let um = manager().ok_or(tr!("this copy is not installed with the installer"))?;
        match um.check_for_updates().map_err(|e| e.to_string())? {
            UpdateCheck::UpdateAvailable(found) => {
                // only a update signed by us, the feed alone can be changed
                let info = outlook_core::update_sig::signed_update(
                    env!("CARGO_PKG_REPOSITORY"),
                    &found,
                )?;
                um.download_updates(&info, None).map_err(|e| e.to_string())?;
                Ok(Some(info.TargetFullRelease.Version.clone()))
            }
            UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => Ok(None),
        }
    }

    /// Start the updater: it waits until this app is closed, puts the downloaded
    /// version in and starts it again. The app must quit after this, the normal way,
    /// so the quit hooks run (apply_updates_and_restart does exit(0) and skips them).
    pub fn update_after_quit() -> Result<(), String> {
        let um = manager().ok_or(tr!("this copy is not installed with the installer"))?;
        let ready = um
            .get_update_pending_restart()
            .ok_or(tr!("no update is downloaded yet"))?;
        if !super::first_start() {
            return Ok(());
        }
        um.wait_exit_then_apply_updates(&ready, false, true, Vec::<String>::new())
            .map_err(|e| e.to_string())
    }

    /// At the close: a downloaded update goes in after this process ended, without a
    /// window and without starting again. Nothing waiting: nothing happens.
    pub fn update_at_close() {
        let Some(um) = manager() else { return };
        let Some(ready) = um.get_update_pending_restart() else { return };
        if !super::first_start() {
            return;
        }
        if let Err(e) = um.wait_exit_then_apply_updates(&ready, true, false, Vec::<String>::new()) {
            tracing::warn!("update at close: {e}");
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use lang::tr;

    pub fn installed() -> bool {
        false
    }

    pub fn download_newest() -> Result<Option<String>, String> {
        Err(tr!("updates install them self only on windows").into())
    }

    pub fn update_after_quit() -> Result<(), String> {
        let _ = super::first_start;
        Err(tr!("updates install them self only on windows").into())
    }

    pub fn update_at_close() {}
}

pub(crate) use imp::{download_newest, installed, update_after_quit, update_at_close};
