// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A gateway from the windows installer updates it self: once a day while it serves it
//! asks the GitHub releases for a newer version and downloads it, only when it is
//! signed by us (outlook_core::update_sig, Velopack checks then its sha256). It goes
//! in at the next start, with the same arguments; a running gateway
//! is never stopped for it. Every other copy (zip, linux, mac) does nothing here.
//! Off with `updates = false` in the config.

/// the first look a while after the start, so a start at login stays quiet
#[cfg(windows)]
const FIRST: std::time::Duration = std::time::Duration::from_secs(10 * 60);
#[cfg(windows)]
const EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Start the daily look in a thread of its own (the calls block). Nothing when this
/// copy is not from the installer.
#[cfg(windows)]
pub fn start() {
    use velopack::{UpdateCheck, UpdateManager, sources::GithubSource};

    let manager = || {
        let source = GithubSource::new(env!("CARGO_PKG_REPOSITORY"), None, false);
        UpdateManager::new(source, None, None).ok()
    };
    if !manager().is_some_and(|m| !m.get_is_portable()) {
        return;
    }
    tracing::info!(
        "updates: once a day from the GitHub releases, they go in at the next start (off: updates = false in the config)"
    );
    let spawned = std::thread::Builder::new()
        .name("updates".into())
        .spawn(move || {
            std::thread::sleep(FIRST);
            loop {
                let outcome = manager()
                    .ok_or_else(|| "not installed any more".to_owned())
                    .and_then(
                        |um| match um.check_for_updates().map_err(|e| e.to_string())? {
                            UpdateCheck::UpdateAvailable(found) => {
                                // only signed by us, the feed alone can be changed
                                let info = outlook_core::update_sig::signed_update(
                                    env!("CARGO_PKG_REPOSITORY"),
                                    &found,
                                )?;
                                um.download_updates(&info, None)
                                    .map_err(|e| e.to_string())?;
                                Ok(Some(info.TargetFullRelease.Version.clone()))
                            }
                            UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => Ok(None),
                        },
                    );
                match outcome {
                    Ok(Some(v)) => {
                        tracing::info!("version {v} is downloaded, it goes in at the next start")
                    }
                    Ok(None) => tracing::debug!("no newer version"),
                    Err(e) => tracing::warn!("update check: {e}"),
                }
                std::thread::sleep(EVERY);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("no update thread: {e}");
    }
}

/// A downloaded update goes in now, before this serve starts: only when the port is
/// free, so no other gateway runs from this folder. Update.exe waits till this process
/// is gone and starts it again with the same arguments. Nothing waiting: back at once.
#[cfg(windows)]
pub fn apply_pending(listen: std::net::SocketAddr) {
    use velopack::{UpdateManager, sources::GithubSource};

    let source = GithubSource::new(env!("CARGO_PKG_REPOSITORY"), None, false);
    let Ok(um) = UpdateManager::new(source, None, None) else {
        return;
    };
    let Some(ready) = um.get_update_pending_restart() else {
        return;
    };
    // the port taken = a other gateway serves, that one gets it at its own restart
    if std::net::TcpListener::bind(listen).is_err() {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match um.wait_exit_then_apply_updates(&ready, true, true, args) {
        Ok(()) => {
            tracing::info!(
                "version {} goes in, the gateway starts again",
                ready.Version
            );
            std::process::exit(0);
        }
        Err(e) => tracing::warn!("update did not go in: {e}"),
    }
}

#[cfg(not(windows))]
pub fn start() {}

#[cfg(not(windows))]
pub fn apply_pending(_listen: std::net::SocketAddr) {}
