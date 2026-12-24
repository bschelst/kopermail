// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Delete a browser profile (the sign-in of an account) on this computer. A browser that
//! was just told to stop has helpers that hold the files a moment longer. Windows does
//! not delete a file in use, so those get ended first and the delete tries again.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result};

const TRIES: u32 = 10;
const TRY_PAUSE: Duration = Duration::from_millis(700);
/// after a kill, windows needs a moment to close the files
const AFTER_KILL: Duration = Duration::from_millis(500);

/// The profile away. Nothing there is fine. The session on it must be stopped before.
pub async fn remove_profile(profile: &Path) -> Result<()> {
    remove_account_folder(profile, profile).await
}

/// The whole folder of an account away, with the browser profile that is in it.
pub async fn remove_account_folder(profile: &Path, folder: &Path) -> Result<()> {
    let mut tries = 1;
    loop {
        // every try again: a browser that was just starting gets its helpers later
        end_browsers(profile).await;
        let gone = folder.to_path_buf();
        match tokio::task::spawn_blocking(move || std::fs::remove_dir_all(gone)).await? {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) if tries >= TRIES => {
                return Err(e).context("its files are still in use, close Edge or Chrome and try again");
            }
            Err(_) => tokio::time::sleep(TRY_PAUSE).await,
        }
        tries += 1;
    }
}

async fn end_browsers(profile: &Path) {
    if !profile.exists() {
        return;
    }
    match crate::stale::end_browsers_on(profile).await {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!("ended {n} browser process(es) of a sign-in that goes");
            tokio::time::sleep(AFTER_KILL).await;
        }
        // the delete tells when it matters
        Err(e) => tracing::warn!("could not look for browsers on the profile: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_profile_goes_and_a_second_time_is_fine() {
        let dir = std::env::temp_dir().join(format!("forget-profile-{}", std::process::id()));
        let profile = dir.join("browser-profile");
        std::fs::create_dir_all(profile.join("Default")).unwrap();
        std::fs::write(dir.join("mail.db"), b"x").unwrap();
        remove_profile(&profile).await.unwrap();
        assert!(!profile.exists() && dir.join("mail.db").exists());
        remove_profile(&profile).await.unwrap();
        remove_account_folder(&profile, &dir).await.unwrap();
        assert!(!dir.exists());
    }

    /// A process on the profile is ended first, like a helper of edge that stayed.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_browser_that_stayed_is_ended() {
        let dir = std::env::temp_dir().join(format!("forget-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut left = std::process::Command::new("sh")
            .args(["-c", "sleep 60; :", &format!("--user-data-dir={}", dir.display())])
            .spawn()
            .unwrap();
        remove_profile(&dir).await.unwrap();
        assert!(!left.wait().unwrap().success());
        assert!(!dir.exists());
    }
}
