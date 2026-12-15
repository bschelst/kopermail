// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Install" next to the black and white emoji style: Noto Emoji (SIL Open Font
//! License) from the google fonts repository, pinned on one commit and checked on
//! its sha256, into the own font folder of the user. No root, no package manager.
//! Linux and macos: windows has Segoe UI Symbol for that style already.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::Context;
use sha2::{Digest, Sha256};

use crate::state::Shell;

/// pinned on a commit, so the hash below stays true
const URL: &str = "https://raw.githubusercontent.com/google/fonts/b979dba422e445492b0eb9951ac52ee0b4d648c3/ofl/notoemoji/NotoEmoji%5Bwght%5D.ttf";
const SHA256: &str = "de6c18832938afc99caf132b39d6a30a19bac7f2e812e28db2535b4608d27551";
/// the file is about 2 MB, a bigger answer is not it
const MAX_BYTES: usize = 6 * 1024 * 1024;
const FILE: &str = "NotoEmoji-Variable.ttf";

const IDLE: u8 = 0;
const BUSY: u8 = 1;
const DONE: u8 = 2;
/// what the button shows, one install at a time
static STATE: AtomicU8 = AtomicU8::new(IDLE);

pub(crate) fn busy() -> bool {
    STATE.load(Ordering::Relaxed) == BUSY
}

/// installed in this run: the font only counts after a restart
pub(crate) fn done() -> bool {
    STATE.load(Ordering::Relaxed) == DONE
}

/// The font folder of the user here: ~/.local/share/fonts (or $XDG_DATA_HOME/fonts),
/// fontconfig and so the app read it. macos: ~/Library/Fonts, core text reads it.
fn font_dir() -> Option<std::path::PathBuf> {
    font_dir_for(
        cfg!(target_os = "macos"),
        std::env::var_os("HOME").filter(|v| !v.is_empty()),
        std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()),
    )
}

fn font_dir_for(
    mac: bool,
    home: Option<std::ffi::OsString>,
    xdg_data: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if mac {
        return home.map(|h| PathBuf::from(h).join("Library").join("Fonts"));
    }
    let data = xdg_data
        .map(PathBuf::from)
        .or_else(|| home.map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(data.join("fonts"))
}

pub(crate) fn can_install() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos")) && font_dir().is_some()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// only the exact file we pinned is kept
fn checked(bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("the file came back empty".into());
    }
    if hex(&Sha256::digest(bytes)) != SHA256 {
        return Err("the file is not the expected font (checksum differs)".into());
    }
    Ok(())
}

async fn download(dir: std::path::PathBuf) -> Result<(), String> {
    let client = netproxy::apply(reqwest::Client::builder())
        .timeout(std::time::Duration::from_secs(120))
        .https_only(true)
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(URL).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("the server said {}", resp.status()));
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if out.len() + chunk.len() > MAX_BYTES {
            return Err("the file is too big for this font".into());
        }
        out.extend_from_slice(&chunk);
    }
    // the checksum and the disk work are blocking, not on the async workers
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        checked(&out)?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // first a temporary name, a broken write never looks like a font
        let part = dir.join(format!("{FILE}.part"));
        std::fs::write(&part, &out).map_err(|e| e.to_string())?;
        std::fs::rename(&part, dir.join(FILE)).map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

impl Shell {
    /// the "Install Noto Emoji" button on the Appearance page
    pub(crate) fn install_emoji_font(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = font_dir().filter(|_| can_install()) else {
            return;
        };
        if self.demo {
            self.notice = Some("Demo mode: fonts are not downloaded".into());
            cx.notify();
            return;
        }
        if STATE.compare_exchange(IDLE, BUSY, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return;
        }
        self.notice = Some("Getting Noto Emoji (2 MB)...".into());
        let job = self.rt.spawn(download(dir));
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                match out {
                    Ok(()) => {
                        STATE.store(DONE, Ordering::Relaxed);
                        tracing::info!("emoji: Noto Emoji installed");
                        s.notice = Some("Noto Emoji installed. Restart Kopermail to use it.".into());
                    }
                    Err(e) => {
                        STATE.store(IDLE, Ordering::Relaxed);
                        tracing::warn!("emoji: Noto Emoji not installed: {e}");
                        s.notice = Some(format!("Noto Emoji could not be installed: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pinned_file_passes() {
        assert!(checked(b"").is_err());
        assert!(checked(b"not a font").is_err());
        assert_eq!(hex(&[0x0f, 0xa0]), "0fa0");
        assert_eq!(SHA256.len(), 64);
        assert!(URL.starts_with("https://") && URL.contains("b979dba4"));
    }

    #[test]
    fn the_font_goes_where_the_os_looks() {
        use std::path::PathBuf;
        let home = || Some("/Users/b".into());
        assert_eq!(font_dir_for(true, home(), Some("/x".into())), Some(PathBuf::from("/Users/b/Library/Fonts")));
        assert_eq!(font_dir_for(false, home(), None), Some(PathBuf::from("/Users/b/.local/share/fonts")));
        assert_eq!(font_dir_for(false, home(), Some("/d".into())), Some(PathBuf::from("/d/fonts")));
        assert_eq!(font_dir_for(true, None, None), None);
    }
}
