// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! File > Import mail: an mbox, a folder of .eml files, a Maildir, a Thunderbird profile
//! or a .zip with one of those, into folders under "Imported" of the open imap account.
//! Runs off the ui thread with a small card that shows how far it is, with Stop.

mod card;
mod mbox;
mod meta;
mod run;
mod scan;
mod tmp_wipe;
mod zip;

use lang::tr;
pub(crate) use tmp_wipe::wipe_at_start as wipe_tmp_at_start;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::Context;

use crate::state::Shell;

/// the parent folder of everything imported
pub(crate) const TOP: &str = "Imported";
/// a mail bigger then this is skipped and counted
pub(crate) const MAX_MAIL: u64 = 50 * 1024 * 1024;
pub(crate) const CANCELLED: &str = "cancelled";
const TICK: Duration = Duration::from_millis(300);

pub(crate) fn is_cancelled(e: &anyhow::Error) -> bool {
    e.to_string() == CANCELLED
}

pub(crate) struct ImportJob {
    pub title: String,
    pub counts: Arc<run::Counts>,
    pub cancel: Arc<AtomicBool>,
    pub current: Arc<Mutex<String>>,
    /// set when it is over: the text and if it failed
    pub result: Option<(String, bool)>,
}

impl ImportJob {
    pub(crate) fn running(&self) -> bool {
        self.result.is_none()
    }
}

impl Shell {
    /// File > Import mail...: a file or a folder, then the picker.
    pub fn open_mail_import(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some(tr!("Demo mode: no mail is imported").into());
        } else if self.mail_import.as_ref().is_some_and(ImportJob::running) {
            self.notice = Some(tr!("A mail import is running already").into());
        } else if !matches!(self.kind_of(&self.active_id), settings::AccountKind::Imap { .. }) {
            self.notice = Some(tr!("Imported mail goes into folders of an IMAP account: open that account first").into());
        } else {
            self.ask_choice(
                tr!("Import mail"),
                tr!("Pick one file (.mbox, .eml or a .zip with mail in it) or a folder (a Maildir, a folder with .eml files or a Thunderbird profile). The mail goes into folders under Imported."),
                tr!("A folder..."),
                tr!("A file..."),
                false,
                |s, file, cx| s.pick_import_source(file, cx),
                cx,
            );
            return;
        }
        cx.notify();
    }

    fn pick_import_source(&mut self, file: bool, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: file,
            directories: !file,
            multiple: false,
            prompt: Some(tr!("Import").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |s, cx| s.start_mail_import(path, cx));
        })
        .detach();
    }

    fn start_mail_import(&mut self, picked: PathBuf, cx: &mut Context<Self>) {
        let Some(handle) = self.handle.clone() else {
            self.notice = Some(tr!("Sign in first, the mail goes into the account").into());
            cx.notify();
            return;
        };
        let tmp_base = match settings::data_dir() {
            Ok(d) => d.join(tmp_wipe::TMP_DIR),
            Err(e) => {
                self.notice = Some(tr!("No data folder for the import: {e}", e = e));
                cx.notify();
                return;
            }
        };
        let name = picked.file_name().map(|n| n.to_string_lossy().chars().take(80).collect::<String>()).unwrap_or_default();
        let job = ImportJob {
            title: tr!("Importing {name}", name = name),
            counts: Arc::default(),
            cancel: Arc::default(),
            current: Arc::new(Mutex::new(tr!("Looking for mail...").into())),
            result: None,
        };
        let r = run::Run {
            picked,
            tmp_base,
            handle,
            rt: self.rt.handle().clone(),
            counts: job.counts.clone(),
            cancel: job.cancel.clone(),
            current: job.current.clone(),
        };
        let counts = job.counts.clone();
        self.mail_import = Some(job);
        let work = self.rt.spawn_blocking(move || r.go());
        cx.spawn(async move |this, cx| {
            let out = work.await;
            let _ = this.update(cx, |s, cx| {
                let (skipped, too_big, dupes) = (counts.skipped.load(Relaxed), counts.too_big.load(Relaxed), counts.dupes.load(Relaxed));
                let (text, failed) = match out {
                    Ok(Ok(o)) => (run::summary(&o, skipped, too_big, dupes), false),
                    Ok(Err(e)) if is_cancelled(&e) => (tr!("Stopped after {n} mails", n = counts.done.load(Relaxed)), true),
                    Ok(Err(e)) => (tr!("The import failed: {e}", e = format!("{:#}", e)), true),
                    Err(e) => (tr!("The import crashed: {e}", e = e), true),
                };
                s.notice = Some(text.clone());
                if let Some(j) = s.mail_import.as_mut() {
                    j.result = Some((text, failed));
                }
                // the new folders and mails show at the next sync, now
                s.start_sync(Duration::ZERO, cx);
                cx.notify();
            });
        })
        .detach();
        self.tick_mail_import(cx);
        cx.notify();
    }

    fn tick_mail_import(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = this.update(cx, |s, cx| {
                    cx.notify();
                    s.mail_import.as_ref().is_some_and(ImportJob::running)
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Stop while it runs, else close the card.
    pub(crate) fn mail_import_stop_or_close(&mut self, cx: &mut Context<Self>) {
        match self.mail_import.as_ref() {
            Some(j) if j.running() => j.cancel.store(true, Relaxed),
            _ => self.mail_import = None,
        }
        cx.notify();
    }
}
