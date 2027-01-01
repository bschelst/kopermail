// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The import itself, on a blocking thread: unzip when needed, find the sources, make
//! the folders under "Imported" and put each mail in with the same call the .pst copy
//! uses. Counts go to the card through atomics, Stop is checked between mails.

use lang::{tr, trn};
use std::collections::HashMap;
use std::fs;
use std::io::{BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, bail};
use session::SessionHandle;

use super::mbox::{Item, MboxReader};
use super::meta::{self, Dedupe};
use super::scan::{self, Kind, Source};
use super::{CANCELLED, MAX_MAIL, TOP};

/// after so many failed puts in a row the account is gone, the run stops
const MAX_FAILS_IN_A_ROW: usize = 20;

#[derive(Default)]
pub(crate) struct Counts {
    pub done: AtomicUsize,
    pub skipped: AtomicUsize,
    pub too_big: AtomicUsize,
    pub dupes: AtomicUsize,
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
}

/// what the run did, per folder path ("Imported/Inbox") the mails put in
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub folders: Vec<(String, usize)>,
}

pub(crate) struct Run {
    pub picked: PathBuf,
    /// a temp folder for an unpacked zip goes under here
    pub tmp_base: PathBuf,
    pub handle: SessionHandle,
    pub rt: tokio::runtime::Handle,
    pub counts: Arc<Counts>,
    pub cancel: Arc<AtomicBool>,
    pub current: Arc<Mutex<String>>,
}

fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

impl Run {
    fn check(&self) -> Result<()> {
        if self.cancel.load(Relaxed) {
            bail!(CANCELLED);
        }
        Ok(())
    }

    fn say(&self, text: String) {
        if let Ok(mut c) = self.current.lock() {
            *c = text;
        }
    }

    pub(crate) fn go(self) -> Result<Outcome> {
        // the unpacked zip lives as long as this, then it is removed
        let mut _unpacked = None;
        let root = if is_zip(&self.picked) {
            fs::create_dir_all(&self.tmp_base)?;
            let tmp = tempfile::Builder::new()
                .prefix("zip-")
                .tempdir_in(&self.tmp_base)
                .context("no temp folder for the zip")?;
            self.say(tr!("Unpacking the zip...").into());
            let r =
                super::zip::extract(&self.picked, tmp.path(), super::zip::LIMITS, &self.cancel)?;
            self.counts.skipped.fetch_add(r.refused, Relaxed);
            let root = tmp.path().to_owned();
            _unpacked = Some(tmp);
            root
        } else {
            self.picked.clone()
        };
        let sources = scan::discover(&root)?;
        if sources.is_empty() {
            bail!("no mail found in {}", self.picked.display());
        }
        let total: u64 = sources.iter().map(scan::source_size).sum();
        self.counts.bytes_total.store(total.max(1), Relaxed);
        let top = self.block(mail::folders::create_folder(&self.handle, None, TOP))?;
        let mut ids: HashMap<Vec<String>, String> = HashMap::new();
        let mut dedupe = Dedupe::default();
        let mut out = Outcome::default();
        for src in &sources {
            self.check()?;
            let folder = self.folder_for(&top, &src.names, &mut ids)?;
            let shown = format!("{TOP}/{}", src.names.join("/"));
            self.say(tr!("Importing into {shown}", shown = shown));
            let n = self.one_source(src, &folder, &mut dedupe)?;
            match out.folders.iter_mut().find(|(f, _)| *f == shown) {
                Some((_, c)) => *c += n,
                None => out.folders.push((shown, n)),
            }
        }
        if dedupe.unchecked() > 0 {
            tracing::info!(
                "import: {} mails not checked for doubles, more than the dedupe keeps",
                dedupe.unchecked()
            );
        }
        Ok(out)
    }

    /// only from go(), and that runs in spawn_blocking: never on the ui thread
    fn block<T>(&self, f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
        self.rt.block_on(f)
    }

    /// the folder of a path under Imported, made one level at a time
    fn folder_for(
        &self,
        top: &str,
        names: &[String],
        ids: &mut HashMap<Vec<String>, String>,
    ) -> Result<String> {
        let mut parent = top.to_owned();
        for depth in 1..=names.len() {
            let key = names[..depth].to_vec();
            if let Some(id) = ids.get(&key) {
                parent = id.clone();
                continue;
            }
            let id = self
                .block(mail::folders::create_folder(
                    &self.handle,
                    Some(&parent),
                    &names[depth - 1],
                ))
                .with_context(|| {
                    tr!("the folder {name} could not be made", name = names[..depth].join("/"))
                })?;
            ids.insert(key, id.clone());
            parent = id;
        }
        Ok(parent)
    }

    fn one_source(&self, src: &Source, folder: &str, dedupe: &mut Dedupe) -> Result<usize> {
        let mut put = 0usize;
        let mut fails = 0usize;
        let mut take = |raw: &[u8], read: bool, flagged: bool| -> Result<()> {
            self.check()?;
            if !meta::looks_like_mail(raw) {
                self.counts.skipped.fetch_add(1, Relaxed);
                return Ok(());
            }
            if !dedupe.first(raw) {
                self.counts.dupes.fetch_add(1, Relaxed);
                return Ok(());
            }
            match self.block(mail::transfer::put_mime(
                &self.handle,
                folder,
                raw,
                read,
                flagged,
            )) {
                Ok(()) => {
                    put += 1;
                    fails = 0;
                    self.counts.done.fetch_add(1, Relaxed);
                }
                Err(e) => {
                    tracing::warn!("mail import: a mail left out: {e:#}");
                    self.counts.skipped.fetch_add(1, Relaxed);
                    fails += 1;
                    if fails >= MAX_FAILS_IN_A_ROW {
                        return Err(e.context("the account takes no more mails"));
                    }
                }
            }
            Ok(())
        };
        match src.kind {
            Kind::Mbox => {
                let f = fs::File::open(&src.path)
                    .with_context(|| tr!("{src} can not be read", src = src.path.display()))?;
                let mut r = MboxReader::new(BufReader::with_capacity(256 * 1024, f), MAX_MAIL);
                let mut last = 0u64;
                while let Some(item) = r.next_mail()? {
                    match item {
                        Item::Mail(raw) => {
                            let (read, flagged) = meta::mbox_flags(&raw);
                            take(&raw, read, flagged)?;
                        }
                        Item::TooBig(_) => {
                            self.counts.too_big.fetch_add(1, Relaxed);
                        }
                    }
                    let now = r.bytes_read();
                    self.counts.bytes_done.fetch_add(now - last, Relaxed);
                    last = now;
                }
            }
            Kind::Maildir | Kind::EmlDir | Kind::Eml => {
                for (path, in_new) in scan::mail_files(src) {
                    let len = fs::symlink_metadata(&path).map(|m| m.len()).unwrap_or(0);
                    self.counts.bytes_done.fetch_add(len, Relaxed);
                    if len > MAX_MAIL {
                        self.counts.too_big.fetch_add(1, Relaxed);
                        continue;
                    }
                    let mut raw = Vec::new();
                    // read with the cap too, the file may grow after the size was taken
                    let ok = fs::File::open(&path)
                        .and_then(|f| f.take(MAX_MAIL + 1).read_to_end(&mut raw));
                    if ok.is_err() || raw.len() as u64 > MAX_MAIL {
                        self.counts.skipped.fetch_add(1, Relaxed);
                        continue;
                    }
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let (read, flagged) = if src.kind == Kind::Maildir {
                        meta::maildir_flags(&name, in_new)
                    } else {
                        (true, false)
                    };
                    take(&raw, read, flagged)?;
                }
            }
        }
        Ok(put)
    }
}

/// "Imported 1234 mails into Imported/Inbox, 3 skipped"
pub(crate) fn summary(out: &Outcome, skipped: usize, too_big: usize, dupes: usize) -> String {
    let n: usize = out.folders.iter().map(|(_, c)| c).sum();
    let mut into: Vec<&str> = out
        .folders
        .iter()
        .filter(|(_, c)| *c > 0)
        .map(|(f, _)| f.as_str())
        .collect();
    let more = into.len().saturating_sub(3);
    into.truncate(3);
    let mut text = trn!(
        n, "Imported {n} mail into {folders}", "Imported {n} mails into {folders}", folders = if into.is_empty() {
            TOP.to_owned()
        } else {
            into.join(", ")
        });
    if more > 0 {
        text.push_str(&trn!(more, " and {n} more folder", " and {n} more folders"));
    }
    let left = skipped + too_big;
    if left > 0 {
        text.push_str(&tr!(", {left} skipped", left = left));
    }
    if too_big > 0 {
        text.push_str(&tr!(" ({too_big} over {size} MB)", too_big = too_big, size = MAX_MAIL >> 20));
    }
    if dupes > 0 {
        text.push_str(&tr!(", {dupes} double", dupes = dupes));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_text() {
        let out = Outcome {
            folders: vec![("Imported/Inbox".into(), 1234)],
        };
        assert_eq!(
            summary(&out, 3, 0, 0),
            "Imported 1234 mails into Imported/Inbox, 3 skipped"
        );
        let out = Outcome {
            folders: (0..5).map(|i| (format!("Imported/F{i}"), 1)).collect(),
        };
        assert_eq!(
            summary(&out, 0, 1, 2),
            "Imported 5 mails into Imported/F0, Imported/F1, Imported/F2 and 2 more folders, 1 skipped (1 over 50 MB), 2 double"
        );
    }
}
