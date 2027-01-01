// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The two long jobs around .pst files: export folders of an account to a new .pst, and
//! copy folders of an opened .pst into an imap or pop account. Both run off the ui
//! thread mail by mail, show how far they are and can be stopped.

use lang::tr;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use gpui::Context;
use outlook_core::Folder;
use pstmail::{Cancel, ExportMail, PstWriter};
use session::SessionHandle;

use crate::state::Shell;

/// mails asked from the account at once while exporting
const PAGE: u32 = 100;
/// the dialog is drawn again this often while a job runs
const TICK: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogKind {
    /// folders of the open account into a new .pst
    Export,
    /// folders of the opened .pst in `slot` into a folder of the open account
    Import { slot: usize },
}

pub(crate) struct PstDialog {
    pub kind: DialogKind,
    /// export: folder ids of the account, import: folder ids of the .pst
    pub picked: HashSet<String>,
    /// import: the folder of the account the mails go into
    pub target: Option<String>,
    pub error: Option<String>,
}

#[derive(Default, Clone)]
pub(crate) struct Counts {
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
    pub skipped: Arc<AtomicUsize>,
}

pub(crate) struct Job {
    pub title: String,
    pub counts: Counts,
    pub cancel: Arc<Cancel>,
    /// set when it is over: what came of it, and if that was a failure
    pub result: Option<(String, bool)>,
}

impl Job {
    fn new(title: String, total: usize) -> Self {
        let counts = Counts::default();
        counts.total.store(total, Relaxed);
        Self { title, counts, cancel: Arc::new(Cancel::default()), result: None }
    }

    /// a job halfway, for --demo-open
    pub(crate) fn demo(title: &str, done: usize, total: usize, skipped: usize) -> Self {
        let job = Self::new(title.into(), total);
        job.counts.done.store(done, Relaxed);
        job.counts.skipped.store(skipped, Relaxed);
        job
    }

    pub(crate) fn running(&self) -> bool {
        self.result.is_none()
    }
}

/// A file name out of an account name: no slashes or odd characters.
fn file_safe(s: &str) -> String {
    let out: String = s.chars().map(|c| if c.is_alphanumeric() || " .-_@".contains(c) { c } else { '_' }).take(80).collect();
    if out.trim().is_empty() { "mail".into() } else { out.trim().to_owned() }
}

/// The names from the top of the tree down to `id`, for the folder in the .pst.
fn names_to(folders: &[Folder], id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = folders.iter().find(|f| f.id == id);
    while let Some(f) = at {
        if out.len() > 64 {
            break;
        }
        out.push(f.name.clone());
        at = f.parent_id.as_deref().and_then(|p| folders.iter().find(|g| g.id == p));
    }
    out.reverse();
    out
}

/// Pages through one folder of the account and feeds every mail to the writer.
async fn export_folder(
    h: &SessionHandle,
    id: &str,
    tx: &tokio::sync::mpsc::Sender<Cmd>,
    counts: &Counts,
    cancel: &Cancel,
) -> anyhow::Result<()> {
    let mut skip = 0u32;
    loop {
        cancel.check()?;
        let page = mail::transfer::page(h, id, PAGE, skip).await?;
        for m in &page {
            cancel.check()?;
            match mail::folders::mime(h, &m.id).await {
                Ok(text) => {
                    let mail = ExportMail { mime: text.into_bytes(), read: m.is_read, flagged: m.flagged, draft: m.is_draft, received: m.received };
                    tx.send(Cmd::Mail(Box::new(mail))).await.map_err(|_| anyhow::anyhow!(tr!("the file writer stopped")))?;
                }
                Err(e) => {
                    tracing::warn!("pst export: a mail could not be fetched: {e:#}");
                    counts.skipped.fetch_add(1, Relaxed);
                }
            }
            counts.done.fetch_add(1, Relaxed);
        }
        if page.len() < PAGE as usize {
            return Ok(());
        }
        skip = skip.saturating_add(PAGE);
    }
}

enum Cmd {
    Folder(Vec<String>),
    Mail(Box<ExportMail>),
    Finish,
}

/// The writer on a thread of its own: the pst crate is not Send, the file stays there.
fn writer_thread(path: PathBuf, name: String, mut rx: tokio::sync::mpsc::Receiver<Cmd>, skipped: Arc<AtomicUsize>) -> anyhow::Result<usize> {
    let mut w = PstWriter::create(&path, &name)?;
    // the feeder counts in `skipped` too (mails it could not fetch), so only the
    // new ones of the writer are added, a store would wipe those
    let mut seen = 0;
    while let Some(cmd) = rx.blocking_recv() {
        match cmd {
            Cmd::Folder(names) => w.folder(&names)?,
            Cmd::Mail(m) => {
                w.add(&m)?;
                let now = w.progress().skipped;
                skipped.fetch_add(now.saturating_sub(seen), Relaxed);
                seen = now;
            }
            Cmd::Finish => {
                let done = w.finish()?;
                return Ok(done.written);
            }
        }
    }
    // the sender went without Finish: stopped, the writer throws its file away
    anyhow::bail!("cancelled")
}

impl Shell {
    fn pst_account_kind_ok(&self) -> bool {
        matches!(self.kind_of(&self.active_id), settings::AccountKind::Imap { .. } | settings::AccountKind::Pop { .. })
    }

    /// File > Export > Outlook data file: pick folders of the open account.
    pub fn open_pst_export(&mut self, cx: &mut Context<Self>) {
        if self.pst.job.as_ref().is_some_and(Job::running) {
            self.notice = Some(tr!("A .pst job is running already").into());
        } else if self.folders.is_empty() {
            self.notice = Some(tr!("This account has no folders to export").into());
        } else {
            self.pst.job = None;
            self.pst.dialog = Some(PstDialog { kind: DialogKind::Export, picked: HashSet::new(), target: None, error: None });
        }
        cx.notify();
    }

    /// "Import into account..." of an opened .pst: only into an imap or pop account, the
    /// outlook web api can not take a whole mail.
    pub fn open_pst_import(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.pst.job.as_ref().is_some_and(Job::running) {
            self.notice = Some(tr!("A .pst job is running already").into());
        } else if !self.pst_account_kind_ok() {
            self.notice = Some(tr!("Mails from a .pst go into an IMAP or POP account: open that account first").into());
        } else {
            self.pst.job = None;
            self.pst.dialog = Some(PstDialog { kind: DialogKind::Import { slot }, picked: HashSet::new(), target: None, error: None });
        }
        cx.notify();
    }

    pub(crate) fn pst_toggle_pick(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(d) = self.pst.dialog.as_mut()
            && !d.picked.remove(&id)
        {
            d.picked.insert(id);
        }
        cx.notify();
    }

    pub(crate) fn pst_pick_all(&mut self, all: bool, cx: &mut Context<Self>) {
        let ids: Vec<String> = match self.pst.dialog.as_ref().map(|d| d.kind) {
            Some(DialogKind::Export) => self.folders.iter().map(|f| f.id.clone()).collect(),
            Some(DialogKind::Import { slot }) => self.pst.file(slot).map(|f| f.tree.iter().map(|t| t.id.clone()).collect()).unwrap_or_default(),
            None => Vec::new(),
        };
        if let Some(d) = self.pst.dialog.as_mut() {
            d.picked = if all { ids.into_iter().collect() } else { HashSet::new() };
        }
        cx.notify();
    }

    pub(crate) fn pst_set_target(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(d) = self.pst.dialog.as_mut() {
            d.target = Some(id);
        }
        cx.notify();
    }

    /// Cancel of the dialog: stops a running job, else closes.
    pub(crate) fn pst_dialog_cancel(&mut self, cx: &mut Context<Self>) {
        match self.pst.job.as_ref() {
            Some(j) if j.running() => j.cancel.cancel(),
            _ => {
                self.pst.dialog = None;
                self.pst.job = None;
            }
        }
        cx.notify();
    }

    /// OK of the dialog: export or copy.
    pub(crate) fn pst_dialog_go(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.pst.dialog.as_mut() else { return };
        if d.picked.is_empty() {
            d.error = Some(tr!("Pick at least one folder").into());
            cx.notify();
            return;
        }
        match d.kind {
            DialogKind::Export => self.ask_export_path(cx),
            DialogKind::Import { slot } => self.start_pst_import(slot, cx),
        }
    }

    fn ask_export_path(&mut self, cx: &mut Context<Self>) {
        let dir = self.download_dir();
        let name = format!("{}.pst", file_safe(&self.account_name(&self.active_id)));
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else { return };
            let _ = this.update(cx, |s, cx| s.start_pst_export(path, cx));
        })
        .detach();
    }

    /// Redraw while the job runs, the counters move on other threads.
    fn tick_while_running(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = this.update(cx, |s, cx| {
                    cx.notify();
                    s.pst.job.as_ref().is_some_and(Job::running)
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn finish_job(&mut self, text: String, failed: bool) {
        if let Some(j) = self.pst.job.as_mut() {
            j.result = Some((text, failed));
        }
    }

    pub(crate) fn start_pst_export(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(d) = self.pst.dialog.as_ref() else { return };
        let Some(h) = self.handle.clone() else {
            self.notice = Some(tr!("Sign in first, the mails come from the account").into());
            cx.notify();
            return;
        };
        // in the order of the tree, parents first
        let picked: Vec<(String, Vec<String>)> = crate::views::folder_tree(&self.folders)
            .into_iter()
            .filter(|(_, f)| d.picked.contains(&f.id))
            .map(|(_, f)| (f.id.clone(), names_to(&self.folders, &f.id)))
            .collect();
        let total: usize = self.folders.iter().filter(|f| d.picked.contains(&f.id)).map(|f| f.total as usize).sum();
        let job = Job::new(tr!("Exporting to {path}", path = path.display()), total);
        let (counts, cancel) = (job.counts.clone(), job.cancel.clone());
        self.pst.job = Some(job);
        let name = self.account_name(&self.active_id);
        let (tx, rx) = tokio::sync::mpsc::channel::<Cmd>(16);
        let skipped = counts.skipped.clone();
        let writer = self.rt.spawn_blocking(move || writer_thread(path, name, rx, skipped));
        let work = self.rt.spawn(async move {
            for (id, names) in picked {
                tx.send(Cmd::Folder(names)).await.map_err(|_| anyhow::anyhow!(tr!("the file writer stopped")))?;
                export_folder(&h, &id, &tx, &counts, &cancel).await?;
            }
            tx.send(Cmd::Finish).await.map_err(|_| anyhow::anyhow!(tr!("the file writer stopped")))?;
            anyhow::Ok(())
        });
        cx.spawn(async move |this, cx| {
            let fed = work.await;
            let written = writer.await;
            let _ = this.update(cx, |s, cx| {
                let (text, failed) = match (fed, written) {
                    (_, Ok(Ok(n))) => (tr!("{n} mails written to the .pst", n = n), false),
                    // the writer's own error first, the feeder then only says it stopped
                    (_, Ok(Err(e))) if !pstmail::is_cancelled(&e) => (tr!("The file could not be written: {e}", e = format!("{:#}", e)), true),
                    (Ok(Err(e)), _) if !pstmail::is_cancelled(&e) => (tr!("The export failed: {e}", e = format!("{:#}", e)), true),
                    (Ok(_), Ok(Err(_))) => (tr!("Stopped, no file was made").into(), true),
                    (Err(e), _) | (_, Err(e)) => (tr!("The export crashed: {e}", e = e), true),
                };
                s.finish_job(text, failed);
                cx.notify();
            });
        })
        .detach();
        self.tick_while_running(cx);
        cx.notify();
    }

    fn start_pst_import(&mut self, slot: usize, cx: &mut Context<Self>) {
        let Some(d) = self.pst.dialog.as_mut() else { return };
        let Some(target) = d.target.clone() else {
            d.error = Some(tr!("Pick the folder of the account the mails go into").into());
            cx.notify();
            return;
        };
        let chosen = d.picked.clone();
        let (Some(file), Some(h)) = (self.pst.file(slot), self.handle.clone()) else { return };
        let picked: Vec<u32> = file.folders.iter().filter(|f| chosen.contains(&pstmail::folder_id(slot, f.nid))).map(|f| f.nid).collect();
        let total: usize = file.folders.iter().filter(|f| picked.contains(&f.nid)).map(|f| f.total as usize).sum();
        let path = file.path.clone();
        let job = Job::new(tr!("Copying from {name}", name = file.name), total);
        let (counts, cancel) = (job.counts.clone(), job.cancel.clone());
        self.pst.job = Some(job);
        let rt = self.rt.clone();
        let work = self.rt.spawn(async move {
            for folder in picked {
                let p = path.clone();
                let nids = rt.spawn_blocking(move || pstmail::folder_mail_nids(&p, folder)).await??;
                for nid in nids {
                    cancel.check()?;
                    let p = path.clone();
                    let one = rt.spawn_blocking(move || pstmail::mail_as_mime(&p, nid)).await?;
                    let put = match one {
                        Ok(m) => mail::transfer::put_mime(&h, &target, &m.bytes, m.read, m.flagged).await,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = put {
                        tracing::warn!("pst copy: a mail left out: {e:#}");
                        counts.skipped.fetch_add(1, Relaxed);
                    }
                    counts.done.fetch_add(1, Relaxed);
                }
            }
            anyhow::Ok(())
        });
        let counts = self.pst.job.as_ref().map(|j| j.counts.clone()).unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let out = work.await;
            let _ = this.update(cx, |s, cx| {
                let (done, skipped) = (counts.done.load(Relaxed), counts.skipped.load(Relaxed));
                let (text, failed) = match out {
                    Ok(Ok(())) => (tr!("{n} mails copied, {skipped} left out", n = done - skipped, skipped = skipped), skipped > 0),
                    Ok(Err(e)) if pstmail::is_cancelled(&e) => (tr!("Stopped after {n} mails", n = done - skipped), true),
                    Ok(Err(e)) => (tr!("The copy failed: {e}", e = format!("{:#}", e)), true),
                    Err(e) => (tr!("The copy crashed: {e}", e = e), true),
                };
                s.finish_job(text, failed);
                // the new mails show at the next sync, now
                s.start_sync(Duration::ZERO, cx);
                cx.notify();
            });
        })
        .detach();
        self.tick_while_running(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mime(subject: &str) -> Vec<u8> {
        format!("From: a@example.com\r\nTo: b@example.com\r\nSubject: {subject}\r\nDate: Mon, 1 Jan 2024 10:00:00 +0000\r\n\r\nhi\r\n").into_bytes()
    }

    fn mail(bytes: Vec<u8>) -> Cmd {
        Cmd::Mail(Box::new(ExportMail { mime: bytes, read: true, flagged: false, draft: false, received: 0 }))
    }

    #[test]
    fn the_writer_keeps_the_skips_of_the_feeder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.pst");
        let (tx, rx) = tokio::sync::mpsc::channel::<Cmd>(16);
        // the feeder could not fetch two mails already
        let skipped = Arc::new(AtomicUsize::new(2));
        let feed = std::thread::spawn(move || {
            tx.blocking_send(Cmd::Folder(vec!["Inbox".into()])).unwrap();
            tx.blocking_send(mail(mime("one"))).unwrap();
            tx.blocking_send(mail(Vec::new())).unwrap();
            tx.blocking_send(mail(mime("two"))).unwrap();
            tx.blocking_send(Cmd::Finish).unwrap();
        });
        let written = writer_thread(path.clone(), "Export".into(), rx, skipped.clone()).unwrap();
        feed.join().unwrap();
        assert_eq!(written, 2);
        assert_eq!(skipped.load(Relaxed), 3);
        let folders = pstmail::folders(&path).unwrap();
        assert!(folders.iter().any(|f| f.name == "Inbox" && f.total == 2));
    }

    #[test]
    fn a_stopped_export_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.pst");
        let (tx, rx) = tokio::sync::mpsc::channel::<Cmd>(16);
        tx.blocking_send(Cmd::Folder(vec!["Inbox".into()])).unwrap();
        tx.blocking_send(mail(mime("one"))).unwrap();
        drop(tx);
        let out = writer_thread(path.clone(), "Export".into(), rx, Arc::default());
        assert!(out.is_err());
        assert!(!path.exists());
        assert!(!dir.path().join("out.pst.part").exists());
    }

    #[test]
    fn names_go_from_the_top_down() {
        let f = |id: &str, parent: Option<&str>| Folder {
            id: id.into(),
            name: id.to_uppercase(),
            parent_id: parent.map(Into::into),
            ..Folder::default()
        };
        let list = [f("a", None), f("b", Some("a")), f("c", Some("b"))];
        assert_eq!(names_to(&list, "c"), ["A", "B", "C"]);
        assert_eq!(file_safe("me/you:x"), "me_you_x");
        assert_eq!(file_safe("///"), "___");
        assert_eq!(file_safe("  "), "mail");
    }
}
