// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Check for updates: the newest release on GitHub against the version that runs.
//! Only a GET of the public release of the repository, no id or data of you goes
//! along. A copy from the windows installer downloads the new version then and puts
//! it in when Kopermail closes (self_update.rs); every other copy only tells and links the
//! page.

use lang::tr;
use std::time::{Duration, Instant};

use gpui::Context;

use crate::state::Shell;

/// once a day while the app runs, the first time a minute after the start
const EVERY: Duration = Duration::from_secs(24 * 3600);
/// a release answer is small, more is not a release
const MAX_BYTES: usize = 256 * 1024;
/// the installer package is some tens of MB, a slow line gets this long
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    NotChecked,
    Checking,
    UpToDate,
    Newer {
        version: String,
        url: String,
    },
    /// installer copy: the new version comes down now
    Downloading {
        version: String,
    },
    /// installer copy: downloaded, it goes in when Kopermail closes or with Restart now
    Ready {
        version: String,
    },
    Failed(String),
}

#[derive(Default)]
pub struct UpdateCheck {
    pub status: Status,
    last: Option<Instant>,
    /// the newer version the status bar told about, so it says it once per run
    told: Option<String>,
    /// a copy of the windows installer (None: not asked yet)
    installed: Option<bool>,
}

/// The api url of the latest release, from the repository url of Cargo.toml.
fn latest_url(repo: &str) -> Option<String> {
    let path = repo.strip_prefix("https://github.com/")?.trim_end_matches('/');
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |s: &str| {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (parts.next().is_none() && ok(owner) && ok(name))
        .then(|| format!("https://api.github.com/repos/{owner}/{name}/releases/latest"))
}

/// "v0.4.50" or "0.4.50" as numbers; a pre-release ("0.5.0-rc1") or junk gives None.
fn parse_version(tag: &str) -> Option<[u64; 3]> {
    let t = tag.trim().trim_start_matches('v');
    let mut out = [0u64; 3];
    let mut n = 0;
    for part in t.split('.') {
        if n == 3 {
            return None;
        }
        out[n] = part.parse().ok()?;
        n += 1;
    }
    (n >= 2).then_some(out)
}

/// The version and page of the release when it is newer than `current`. The page must
/// be a release page of the same repository, the browser opens only that.
fn newer_release(json: &serde_json::Value, current: &str, repo: &str) -> Option<(String, String)> {
    let tag = json.get("tag_name")?.as_str()?;
    let url = json.get("html_url")?.as_str()?;
    let page = format!("{}/releases/", repo.trim_end_matches('/'));
    if !url.starts_with(&page) || url.chars().any(char::is_whitespace) {
        return None;
    }
    let (new, now) = (parse_version(tag)?, parse_version(current)?);
    (new > now).then(|| (tag.trim_start_matches('v').to_owned(), url.to_owned()))
}

async fn fetch(url: String) -> Result<serde_json::Value, String> {
    let client = netproxy::apply(reqwest::Client::builder())
        .timeout(Duration::from_secs(20))
        .https_only(true)
        .user_agent(concat!("Kopermail/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(tr!("GitHub said {status}", status = resp.status()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(tr!("the answer is too big").into());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

impl Shell {
    /// From the minute tick: once a day, when the setting is on.
    pub(crate) fn update_tick(&mut self, cx: &mut Context<Self>) {
        let due = self.update.last.is_none_or(|t| t.elapsed() >= EVERY);
        if due && self.settings.general.check_updates && !self.demo {
            self.check_for_updates(false, cx);
        }
    }

    /// `by_hand`: the button on the About page, it always says the outcome.
    pub(crate) fn check_for_updates(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        if matches!(
            self.update.status,
            Status::Checking | Status::Downloading { .. } | Status::Ready { .. }
        ) {
            // busy, or the newest is already here: nothing to ask again
            if by_hand {
                self.tell_update(true);
                cx.notify();
            }
            return;
        }
        if self.demo {
            self.update.status = Status::Failed(tr!("Demo mode: no update check").into());
            cx.notify();
            return;
        }
        let repo = env!("CARGO_PKG_REPOSITORY");
        let Some(url) = latest_url(repo) else {
            self.update.status = Status::Failed(tr!("no GitHub repository to ask").into());
            cx.notify();
            return;
        };
        self.update.last = Some(Instant::now());
        self.update.status = Status::Checking;
        let job = self.rt.spawn(fetch(url));
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                s.update.status = match out {
                    Ok(json) => match newer_release(&json, env!("CARGO_PKG_VERSION"), repo) {
                        Some((version, url)) => Status::Newer { version, url },
                        None => Status::UpToDate,
                    },
                    Err(e) => {
                        tracing::info!("update check: {e}");
                        Status::Failed(e)
                    }
                };
                if matches!(s.update.status, Status::Newer { .. }) && s.installed_copy() {
                    s.download_update(by_hand, cx);
                } else {
                    s.tell_update(by_hand);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// a copy from the windows installer, that can update it self (asked once)
    fn installed_copy(&mut self) -> bool {
        *self
            .update
            .installed
            .get_or_insert_with(crate::self_update::installed)
    }

    /// Download what the check found. Goes wrong: the link to the page as before.
    fn download_update(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        let Status::Newer { version, url } = self.update.status.clone() else {
            return;
        };
        self.update.status = Status::Downloading {
            version: version.clone(),
        };
        let job = self.rt.spawn_blocking(crate::self_update::download_newest);
        // a stalled download (a proxy that hangs) may not keep the status on Downloading
        let job = self.rt.spawn(async move {
            match tokio::time::timeout(DOWNLOAD_LIMIT, job).await {
                Ok(done) => done.map_err(|e| e.to_string()).and_then(|r| r),
                Err(_) => Err(tr!("the download took too long").into()),
            }
        });
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                s.update.status = match out {
                    Ok(Some(ready)) => Status::Ready { version: ready },
                    // the feed of the installer does not have it (yet): only the link
                    Ok(None) => Status::Newer { version, url },
                    Err(e) => {
                        tracing::warn!("update download: {e}");
                        Status::Newer { version, url }
                    }
                };
                s.tell_update(by_hand);
                cx.notify();
            });
        })
        .detach();
    }

    /// Restart now: the updater waits for the close, then a normal quit (the mail in
    /// the undo send window goes out, like at every quit), then it opens again.
    pub(crate) fn restart_into_update(&mut self, cx: &mut Context<Self>) {
        match crate::self_update::update_after_quit() {
            Ok(()) => {
                // the updater waits up to a minute for the close; say what happens
                self.notice = Some(tr!("Kopermail closes now, updates and opens again").into());
                cx.notify();
                cx.quit();
            }
            Err(e) => {
                self.notice = Some(tr!(
                    "Could not update now: {e}. It goes in when you close Kopermail", e = e));
                cx.notify();
            }
        }
    }

    /// A newer version once in the status bar and on the desktop; by hand every outcome
    /// (then only the status bar, you look at the window already).
    fn tell_update(&mut self, by_hand: bool) {
        match &self.update.status {
            Status::Newer { version, .. } => {
                let first = self.update.told.as_deref() != Some(version.as_str());
                if by_hand || first {
                    let version = version.clone();
                    self.update.told = Some(version.clone());
                    self.notice =
                        Some(tr!("Kopermail {version} is out, see Help > About to get it", version = version));
                    if first && !by_hand {
                        self.update_note(&version, update_note_text(&version, false));
                    }
                }
            }
            Status::Ready { version } => {
                let first = self.update.told.as_deref() != Some(version.as_str());
                if by_hand || first {
                    let version = version.clone();
                    self.update.told = Some(version.clone());
                    self.notice = Some(tr!(
                        "Kopermail {version} is downloaded, it goes in when you close Kopermail", version = version));
                    if first && !by_hand {
                        self.update_note(&version, update_note_text(&version, true));
                    }
                }
            }
            Status::Downloading { version } if by_hand => {
                self.notice = Some(tr!("Kopermail {version} is downloading", version = version));
            }
            Status::UpToDate if by_hand => {
                self.notice = Some(tr!("Kopermail is up to date").into());
            }
            Status::Failed(e) if by_hand => {
                self.notice = Some(tr!("Could not check for updates: {e}", e = e));
            }
            _ => {}
        }
    }

    /// The new version on the desktop too, only when desktop notifications are on.
    /// The window can be minimised or in the tray for days, the status bar is not seen.
    fn update_note(&self, version: &str, (summary, body): (String, &'static str)) {
        if !self.settings.notifications.enabled {
            return;
        }
        let mut note = notify_rust::Notification::new();
        crate::note_icon::apply(&mut note);
        note.appname(::settings::DISPLAY_NAME).summary(&summary).body(body);
        // no notification daemon is no reason to bother the user, the status bar has it
        if let Err(e) = note.show() {
            tracing::debug!("update notification for {version}: {e}");
        }
    }
}

/// Title and text of the desktop notification. `ready`: the windows installer has it
/// downloaded already.
fn update_note_text(version: &str, ready: bool) -> (String, &'static str) {
    if ready {
        (
            tr!("Kopermail {version} is ready", version = version),
            tr!("It goes in when you close Kopermail."),
        )
    } else {
        (
            tr!("Kopermail {version} is available", version = version),
            tr!("See Help > About to download it."),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPO: &str = "https://github.com/bschelst/kopermail";

    #[test]
    fn the_desktop_note_says_what_to_do() {
        let (title, body) = update_note_text("0.4.90", false);
        assert_eq!(title, "Kopermail 0.4.90 is available");
        assert!(body.contains("Help > About"));
        let (title, body) = update_note_text("0.4.90", true);
        assert_eq!(title, "Kopermail 0.4.90 is ready");
        assert!(body.contains("close Kopermail"));
    }

    #[test]
    fn the_api_url_comes_from_the_repository() {
        assert_eq!(
            latest_url(REPO).as_deref(),
            Some("https://api.github.com/repos/bschelst/kopermail/releases/latest")
        );
        assert!(latest_url("https://gitlab.com/a/b").is_none());
        assert!(latest_url("https://github.com/a").is_none());
        assert!(latest_url("https://github.com/a/b/c").is_none());
        assert!(latest_url("https://github.com/a/b?x=1").is_none());
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(parse_version("v0.4.50"), Some([0, 4, 50]));
        assert_eq!(parse_version("1.2"), Some([1, 2, 0]));
        assert!(parse_version("0.5.0-rc1").is_none());
        assert!(parse_version("latest").is_none());
        assert!(parse_version("1.2.3.4").is_none());
        assert!(parse_version("").is_none());
        // 0.4.10 is newer than 0.4.9, as text it would not be
        assert!(parse_version("0.4.10") > parse_version("0.4.9"));
    }

    #[test]
    fn only_a_newer_release_of_this_repository_counts() {
        let rel = |tag: &str, url: &str| json!({ "tag_name": tag, "html_url": url });
        let page = format!("{REPO}/releases/tag/v0.4.50");
        assert_eq!(
            newer_release(&rel("v0.4.50", &page), "0.4.49", REPO),
            Some(("0.4.50".into(), page.clone()))
        );
        assert!(newer_release(&rel("v0.4.49", &page), "0.4.49", REPO).is_none());
        assert!(newer_release(&rel("v0.4.48", &page), "0.4.49", REPO).is_none());
        // a page somewhere else is never opened
        let evil = rel("v9.0.0", "https://evil.example/releases/tag/v9");
        assert!(newer_release(&evil, "0.4.49", REPO).is_none());
        let other = rel("v9.0.0", "https://github.com/someone/else/releases/tag/v9");
        assert!(newer_release(&other, "0.4.49", REPO).is_none());
        assert!(newer_release(&json!({}), "0.4.49", REPO).is_none());
    }
}
