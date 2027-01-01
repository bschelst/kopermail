// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The speech model for Dictate: download it in the folder of the app, remove it, and
//! which one is used. The same on linux, windows and mac.

use lang::tr;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use dictate::models::{MODELS, Model, by_id};
use gpui::Context;

use crate::state::Shell;

/// how often the percent on the screen moves
const SHOW_EVERY: Duration = Duration::from_millis(300);
/// no byte for this long: the connection is dead
const SILENT: Duration = Duration::from_secs(60);

/// A download that runs.
pub(crate) struct SpeechGet {
    pub model: &'static Model,
    got: Arc<AtomicU64>,
    job: Option<tokio::task::AbortHandle>,
}

impl SpeechGet {
    /// 0 to 100
    pub fn percent(&self) -> u64 {
        (self.got.load(Ordering::Relaxed) * 100 / self.model.bytes.max(1)).min(100)
    }

    /// only for the demo screens
    pub fn fake(model: &'static Model) -> Self {
        Self { model, got: Arc::new(AtomicU64::new(model.bytes * 42 / 100)), job: None }
    }
}

/// Not in the roaming profile of windows, the files are too big for that.
pub(crate) fn speech_dir() -> Option<PathBuf> {
    settings::project_dirs().ok().map(|p| p.data_local_dir().join("speech"))
}

/// "190 MB"
pub(crate) fn size_of(m: &Model) -> String {
    format!("{} MB", m.bytes.div_ceil(1_000_000))
}

/// The file while it comes in. Stopped or broken: it goes away again.
struct Part {
    file: Option<std::fs::File>,
    path: PathBuf,
    keep: bool,
}

impl Part {
    fn create(path: PathBuf) -> std::io::Result<Self> {
        let file = std::fs::File::create(&path)?;
        Ok(Self { file: Some(file), path, keep: false })
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match &mut self.file {
            Some(f) => f.write_all(bytes),
            None => Ok(()),
        }
    }

    /// Everything is in: to the disk, checked, and only then under its real name.
    fn finish(mut self, model: &Model, done: &Path) -> Result<(), String> {
        if let Some(f) = self.file.take() {
            f.sync_all().map_err(|e| e.to_string())?;
        }
        model.check(&self.path)?;
        std::fs::rename(&self.path, done).map_err(|e| e.to_string())?;
        self.keep = true;
        Ok(())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // closed first, windows does not remove a open file
        self.file = None;
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Another name each time: a stopped download may still check its file while a new one starts.
fn part_name(model: &Model) -> String {
    static TURN: AtomicU64 = AtomicU64::new(0);
    format!("{}.{}-{}.part", model.file, std::process::id(), TURN.fetch_add(1, Ordering::Relaxed))
}

/// Half files of a time the app was ended in the middle.
fn sweep(dir: &Path) {
    let own = format!(".{}-", std::process::id());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".part") && !name.contains(&own) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

async fn download(model: &'static Model, dir: PathBuf, got: Arc<AtomicU64>) -> Result<(), String> {
    let client = netproxy::apply(reqwest::Client::builder())
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(SILENT)
        .https_only(true)
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(model.url()).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(tr!("the server said {status}", status = resp.status()));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    sweep(&dir);
    let done = model.path(&dir);
    let mut part = Part::create(dir.join(part_name(model))).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        total += chunk.len() as u64;
        if total > model.bytes {
            return Err(tr!("the file is bigger than it should be").into());
        }
        part.write(&chunk).map_err(|e| e.to_string())?;
        got.store(total, Ordering::Relaxed);
    }
    // the checksum of 190 MB takes a moment
    tokio::task::spawn_blocking(move || part.finish(model, &done)).await.map_err(|e| e.to_string())?
}

/// The model to dictate with: the one of the settings, else another that is there.
fn usable(asked: &str, there: impl Fn(&Model) -> bool) -> Option<&'static Model> {
    std::iter::once(by_id(asked)).chain(MODELS).find(|m| there(m))
}

impl Shell {
    pub(crate) fn speech_installed(&self, m: &Model) -> bool {
        speech_dir().is_some_and(|d| m.installed(&d))
    }

    pub(crate) fn speech_model(&self) -> Option<&'static Model> {
        usable(&self.settings.mail.speech_model, |m| self.speech_installed(m))
    }

    pub(crate) fn get_speech_model(&mut self, model: &'static Model, cx: &mut Context<Self>) {
        if self.speech_get.is_some() {
            return;
        }
        // the demo fetches nothing from the internet
        if self.demo {
            self.notice = Some(tr!("Demo mode: speech models are not downloaded").into());
            cx.notify();
            return;
        }
        let Some(dir) = speech_dir() else {
            self.notice = Some(tr!("There is no folder to keep the speech model in").into());
            cx.notify();
            return;
        };
        let got = Arc::new(AtomicU64::new(0));
        let job = self.rt.spawn(download(model, dir, got.clone()));
        self.speech_get = Some(SpeechGet { model, got, job: Some(job.abort_handle()) });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SHOW_EVERY).await;
                let Ok(()) = this.update(cx, |_, cx| cx.notify()) else { return };
                if job.is_finished() {
                    break;
                }
            }
            let out = job.await;
            let _ = this.update(cx, |s, cx| {
                s.speech_get = None;
                match out {
                    Ok(Ok(())) => {
                        tracing::info!("dictate: model {} downloaded", model.id);
                        s.update_settings(|st| st.mail.speech_model = model.id.into(), cx);
                        s.notice = Some(tr!("The speech model is in, you can dictate now").into());
                    }
                    Err(e) if e.is_cancelled() => s.notice = Some(tr!("The download is stopped").into()),
                    Err(e) => s.speech_failed(&e.to_string()),
                    Ok(Err(e)) => s.speech_failed(&e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn speech_failed(&mut self, why: &str) {
        tracing::warn!("dictate: model not downloaded: {why}");
        self.notice = Some(tr!("The speech model could not be downloaded: {why}", why = why));
    }

    pub(crate) fn stop_speech_get(&mut self, cx: &mut Context<Self>) {
        match self.speech_get.as_ref().map(|g| g.job.clone()) {
            Some(Some(job)) => job.abort(),
            _ => self.speech_get = None,
        }
        cx.notify();
    }

    pub(crate) fn remove_speech_model(&mut self, model: &'static Model, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some(tr!("Demo mode: speech models stay where they are").into());
            cx.notify();
            return;
        }
        let Some(dir) = speech_dir() else { return };
        self.notice = Some(match model.remove(&dir) {
            Ok(()) => tr!("The speech model {name} is removed", name = lang::text_in(model.name)),
            Err(e) => tr!("The speech model could not be removed: {e}", e = e),
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picked_model_goes_first() {
        assert_eq!(usable("base", |_| true).map(|m| m.id), Some("base"));
        // picked one is gone: the other one that is there
        assert_eq!(usable("base", |m| m.id == "large").map(|m| m.id), Some("large"));
        assert_eq!(usable("small", |_| false), None);
    }

    #[test]
    fn a_broken_download_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.part");
        let mut p = Part::create(path.clone()).unwrap();
        p.write(b"half").unwrap();
        assert!(path.is_file());
        let done = dir.path().join("x.bin");
        assert!(p.finish(&MODELS[0], &done).is_err());
        assert!(!path.exists() && !done.exists());
    }

    #[test]
    fn old_half_files_go() {
        let dir = tempfile::tempdir().unwrap();
        let (old, own) = (dir.path().join("x.bin.0-1.part"), dir.path().join(part_name(&MODELS[0])));
        let model = dir.path().join("x.bin");
        for f in [&old, &own, &model] {
            std::fs::write(f, b"x").unwrap();
        }
        sweep(dir.path());
        assert!(!old.exists() && own.exists() && model.exists());
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(size_of(by_id("small")), "191 MB");
        assert_eq!(SpeechGet::fake(by_id("small")).percent(), 41);
    }
}
