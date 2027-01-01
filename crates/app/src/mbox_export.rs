// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Export to .mbox: one folder to one file, or a whole account to a tree of files.
//! The mails come one by one from the server as raw MIME (the cache only has the
//! parsed text), go straight into a temp file next to the target, and that file is
//! renamed at the end. Runs in the background, shows how far it is, can be stopped.

use lang::{tr, trn};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use gpui::Context;
use outlook_core::Folder;
use pstmail::Cancel;
use session::SessionHandle;

use crate::state::Shell;

/// mails asked from the server per page
const PAGE: u32 = 50;
/// one mail may take this long, then it is skipped
const MAIL_WAIT: Duration = Duration::from_secs(90);
/// a guess for the question: mails per second from a server
const MAILS_PER_SEC: u64 = 6;
/// a guess when the server gave no sizes
const AVG_GUESS: u64 = 60 * 1024;
/// the card is drawn again this often while a job runs
const TICK: Duration = Duration::from_millis(300);
/// demo: a little wait per mail, so the progress shows
const DEMO_STEP: Duration = Duration::from_millis(250);
/// a folder of which the server gave no count: at most this many pages
const MAX_PAGES_UNKNOWN: u32 = 20_000;

#[derive(Default, Clone)]
pub(crate) struct Counts {
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
    pub skipped: Arc<AtomicUsize>,
}

pub(crate) struct MboxJob {
    pub title: String,
    pub counts: Counts,
    pub cancel: Arc<Cancel>,
    /// set when it is over: what came of it, and if that was a failure
    pub result: Option<(String, bool)>,
}

impl MboxJob {
    fn new(title: String, total: usize) -> Self {
        let counts = Counts::default();
        counts.total.store(total, Relaxed);
        Self { title, counts, cancel: Arc::new(Cancel::default()), result: None }
    }

    pub(crate) fn running(&self) -> bool {
        self.result.is_none()
    }

    /// --demo-open: a job halfway
    pub(crate) fn demo(title: &str, done: usize, total: usize, skipped: usize) -> Self {
        let j = Self::new(title.into(), total);
        j.counts.done.store(done, Relaxed);
        j.counts.skipped.store(skipped, Relaxed);
        j
    }
}

/// One folder and the file it goes to.
#[derive(Clone)]
struct Target {
    folder: String,
    file: PathBuf,
    /// mails in it as the server said, 0 when it did not say
    total: u32,
}

/// Pages asked at most for a folder: its count and a margin (mail that came in during
/// the export). A server that keeps sending full pages does not loop for ever.
fn page_cap(total: u32) -> u32 {
    if total == 0 {
        return MAX_PAGES_UNKNOWN;
    }
    let with_margin = u64::from(total) + u64::from(total) / 10 + 2 * u64::from(PAGE);
    u32::try_from(with_margin.div_ceil(u64::from(PAGE))).unwrap_or(MAX_PAGES_UNKNOWN)
}

/// What the server had in all, None when a folder did not say.
fn expected(targets: &[Target]) -> Option<usize> {
    targets
        .iter()
        .map(|t| (t.total > 0).then_some(t.total as usize))
        .sum()
}

/// the raw mails of one folder in the demo, with their time
type DemoMails = Vec<(Vec<u8>, i64)>;

/// Where the mails come from.
enum Source {
    Server(SessionHandle),
    /// --demo: made-up mails out of the cache, by folder id
    Demo(Vec<(String, DemoMails)>),
}

/// "about 12 MB, about 4 minutes" for the question
pub(crate) fn estimate(count: u64, avg_size: Option<u64>) -> String {
    let bytes = count.saturating_mul(avg_size.unwrap_or(AVG_GUESS));
    let size = crate::views::list_columns::size_label(bytes.max(1));
    let mins = count / MAILS_PER_SEC / 60;
    let time = match mins {
        0 => tr!("less than a minute").to_owned(),
        1 => tr!("about a minute").to_owned(),
        m if m < 120 => tr!("about {n} minutes", n = m),
        m => tr!("about {n} hours", n = m / 60),
    };
    tr!("about {size}, {time}", size = size, time = time)
}

fn question(what: &str, count: u64, avg: Option<u64>) -> String {
    tr!(
        "{count} mails from {what}, {size}. It runs in the background, you can go on working.\n\n\
         The .mbox file is not encrypted: anyone who can open it can read these mails.", count = count, what = what, size = estimate(count, avg))
}

impl Shell {
    fn mbox_busy(&mut self, cx: &mut Context<Self>) -> bool {
        let busy = self.mbox_job.as_ref().is_some_and(MboxJob::running);
        if busy {
            self.notice = Some(tr!("An .mbox export is running already").into());
            cx.notify();
        }
        busy
    }

    /// what the server said, or what the cache has when it said nothing
    fn mbox_count(&self, account: &str, f: &Folder) -> u64 {
        if f.total > 0 {
            return u64::from(f.total);
        }
        self.store_for(account)
            .and_then(|st| st.lock().ok().and_then(|st| st.folder_stats(&f.id).ok()))
            .map_or(0, |s| s.messages)
    }

    /// The folders of an account, the open one or one in the background.
    fn folders_of(&self, account: &str) -> Vec<Folder> {
        if account == self.active_id {
            return self.folders.clone();
        }
        self.others.iter().find(|o| o.id == account).map(|o| o.folders.clone()).unwrap_or_default()
    }

    fn avg_size(&self, account: &str, ids: &[String]) -> Option<u64> {
        let store = self.store_for(account)?;
        let st = store.lock().ok()?;
        let sizes: Vec<u64> = ids.iter().filter_map(|id| st.average_size(id).ok().flatten()).collect();
        (!sizes.is_empty()).then(|| sizes.iter().sum::<u64>() / sizes.len() as u64)
    }

    /// Folder menu "Export to .mbox...": ask, then where.
    pub(crate) fn ask_mbox_folder(&mut self, id: String, cx: &mut Context<Self>) {
        if self.mbox_busy(cx) {
            return;
        }
        let Some(f) = self.folders.iter().find(|f| f.id == id).cloned() else { return };
        let account = self.active_id.clone();
        let text = question(
            &f.name,
            self.mbox_count(&account, &f),
            self.avg_size(&account, std::slice::from_ref(&id)),
        );
        self.ask(tr!("Export to .mbox?"), text, tr!("Export..."), false, move |s, cx| s.pick_mbox_file(f, cx), cx);
    }

    fn pick_mbox_file(&mut self, f: Folder, cx: &mut Context<Self>) {
        let name = mail::mbox_paths::file_name(&f.name);
        let target = cx.prompt_for_new_path(&self.download_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else { return };
            let _ = this.update(cx, |s, cx| {
                let total = f.total as usize;
                let t = Target { folder: f.id.clone(), file: path.clone(), total: f.total };
                let account = s.active_id.clone();
                let title = tr!("Exporting {name} to {path}", name = f.name, path = path.display());
                s.start_mbox(title, &account, vec![t], total, cx)
            });
        })
        .detach();
    }

    /// Account menu "Export account to .mbox...": ask, then a folder to put the tree in.
    /// Also for an account that is not the open one.
    pub(crate) fn ask_mbox_account(&mut self, account: String, cx: &mut Context<Self>) {
        if self.mbox_busy(cx) {
            return;
        }
        let folders = self.folders_of(&account);
        if folders.is_empty() {
            self.notice = Some(tr!("This account has no folders to export").into());
            cx.notify();
            return;
        }
        let ids: Vec<String> = folders.iter().map(|f| f.id.clone()).collect();
        let total: u64 = folders.iter().map(|f| self.mbox_count(&account, f)).sum();
        let name = self.account_name(&account);
        let text = format!(
            "{}\n\n{}",
            question(&trn!(ids.len(), "{n} folder of {name}", "{n} folders of {name}", name = name), total, self.avg_size(&account, &ids)),
            tr!("Every folder becomes its own .mbox file, in a new folder.")
        );
        self.ask(
            tr!("Export the account to .mbox?"),
            text,
            tr!("Pick a folder..."),
            false,
            move |s, cx| s.pick_mbox_dir(account, cx),
            cx,
        );
    }

    fn pick_mbox_dir(&mut self, account: String, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Export here").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dirs))) = pick.await else { return };
            let Some(dir) = dirs.into_iter().next() else { return };
            let _ = this.update(cx, |s, cx| s.start_mbox_account(&account, dir, cx));
        })
        .detach();
    }

    fn start_mbox_account(&mut self, account: &str, dir: PathBuf, cx: &mut Context<Self>) {
        let name = mail::mbox_paths::safe_name(&self.account_name(account));
        let day = chrono::Local::now().format("%Y-%m-%d");
        let root = free_dir(&dir, &tr!("{name} mbox {day}", name = name, day = day));
        let folders = self.folders_of(account);
        let targets: Vec<Target> = mail::mbox_paths::tree_paths(&folders)
            .into_iter()
            .map(|(folder, rel)| {
                let total = folders.iter().find(|f| f.id == folder).map_or(0, |f| f.total);
                Target { folder, file: root.join(rel), total }
            })
            .collect();
        let total = folders.iter().map(|f| f.total as usize).sum();
        let title = tr!("Exporting {account} to {root}", account = self.account_name(account), root = root.display());
        self.start_mbox(title, account, targets, total, cx);
    }

    /// --demo-open=mbox-run: the account of the demo into `dir`, no questions.
    pub(crate) fn demo_mbox_run(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let account = self.active_id.clone();
        self.start_mbox_account(&account, dir, cx);
    }

    fn mbox_source(&self, account: &str, targets: &[Target]) -> Option<Source> {
        if self.demo {
            let store = self.store_for(account)?;
            let st = store.lock().ok()?;
            let list = targets
                .iter()
                .map(|t| {
                    let mails = st
                        .messages(&t.folder, 500)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|m| {
                            let body = st.body(&m.id).ok().flatten();
                            (demo_mime(&m, body.as_ref()), m.received)
                        })
                        .collect();
                    (t.folder.clone(), mails)
                })
                .collect();
            return Some(Source::Demo(list));
        }
        self.handle_for(account).map(|h| Source::Server(h.bulk()))
    }

    fn start_mbox(
        &mut self,
        title: String,
        account: &str,
        targets: Vec<Target>,
        total: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.mbox_source(account, &targets) else {
            self.notice = Some(tr!("Sign in first, the mails come from the account").into());
            cx.notify();
            return;
        };
        let total = match &source {
            Source::Demo(l) => l.iter().map(|(_, m)| m.len()).sum(),
            Source::Server(_) => total,
        };
        let want = match &source {
            Source::Demo(_) => Some(total),
            Source::Server(_) => expected(&targets),
        };
        // one folder of the open account: fetched again after the export, so the list
        // shows the mail that came in meanwhile (the export had it already)
        let refresh = (targets.len() == 1 && account == self.active_id && !self.demo)
            .then(|| targets[0].folder.clone());
        let job = MboxJob::new(title, total);
        let (counts, cancel) = (job.counts.clone(), job.cancel.clone());
        self.mbox_job = Some(job);
        let work = self.rt.spawn(async move { export_all(&source, &targets, &counts, &cancel).await });
        let counts = self.mbox_job.as_ref().map(|j| j.counts.clone()).unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let out = work.await;
            let _ = this.update(cx, |s, cx| {
                let (text, failed) = end_text(out, &counts, want);
                s.notice = Some(text.clone());
                if let Some(j) = s.mbox_job.as_mut() {
                    j.result = Some((text, failed));
                }
                if let Some(folder) = refresh {
                    s.refresh_folder_quietly(folder, store::MAX_PAGE, cx);
                }
                cx.notify();
            });
        })
        .detach();
        self.tick_mbox(cx);
        cx.notify();
    }

    fn tick_mbox(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = this.update(cx, |s, cx| {
                    cx.notify();
                    s.mbox_job.as_ref().is_some_and(MboxJob::running)
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Stop of the card while it runs, Close after.
    pub(crate) fn mbox_stop_or_close(&mut self, cx: &mut Context<Self>) {
        match self.mbox_job.as_ref() {
            Some(j) if j.running() => j.cancel.cancel(),
            _ => self.mbox_job = None,
        }
        cx.notify();
    }
}

fn end_text(
    out: Result<anyhow::Result<usize>, tokio::task::JoinError>,
    c: &Counts,
    want: Option<usize>,
) -> (String, bool) {
    let (done, skipped) = (c.done.load(Relaxed), c.skipped.load(Relaxed));
    let written = done.saturating_sub(skipped);
    let left = if skipped > 0 { tr!(", {skipped} skipped", skipped = skipped) } else { String::new() };
    match out {
        Ok(Ok(files)) => {
            let files = if files == 1 { String::new() } else { tr!(" in {files} files", files = files) };
            // more than counted: mail came in during the export, that is fine and no
            // error. Less: mails moved away meanwhile (paging by skip), say so
            let off = want.filter(|w| done < *w);
            let server = off.map_or(String::new(), |w| {
                tr!(", {n} of the {all} on the server not (moved during the export?)", n = w - done, all = w)
            });
            (
                tr!(".mbox export done: {written} mails written{files}{left}{server}", written = written, files = files, left = left, server = server),
                skipped > 0 || off.is_some(),
            )
        }
        Ok(Err(e)) if pstmail::is_cancelled(&e) => {
            (tr!(".mbox export stopped after {written} mails, the unfinished file was removed", written = written), true)
        }
        Ok(Err(e)) => (tr!(".mbox export failed: {e}", e = format!("{:#}", e)), true),
        Err(e) => (tr!(".mbox export crashed: {e}", e = e), true),
    }
}

/// `dir/name`, or `dir/name (2)` when that is there already.
fn free_dir(dir: &Path, name: &str) -> PathBuf {
    let mut p = dir.join(name);
    let mut n = 2;
    while p.exists() && n < 1000 {
        p = dir.join(format!("{name} ({n})"));
        n += 1;
    }
    p
}

/// Every target in turn; returns the number of files written.
async fn export_all(src: &Source, targets: &[Target], c: &Counts, cancel: &Cancel) -> anyhow::Result<usize> {
    let mut files = 0;
    for t in targets {
        cancel.check()?;
        let parent = t.file.parent().map(Path::to_path_buf).unwrap_or_default();
        std::fs::create_dir_all(&parent)?;
        // next to the target, so the rename at the end stays on the same disk
        let tmp = tempfile::Builder::new().prefix(".kopermail-").suffix(".part").tempfile_in(&parent)?;
        {
            let mut w = BufWriter::new(tmp.as_file());
            export_folder(src, &t.folder, t.total, &mut w, c, cancel).await?;
            w.flush()?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist(&t.file).map_err(|e| e.error)?;
        files += 1;
    }
    Ok(files)
}

async fn export_folder(
    src: &Source,
    folder: &str,
    total: u32,
    w: &mut impl std::io::Write,
    c: &Counts,
    cancel: &Cancel,
) -> anyhow::Result<()> {
    match src {
        Source::Server(h) => server_folder(h, folder, total, w, c, cancel).await,
        Source::Demo(list) => {
            let mails = list.iter().find(|(f, _)| f == folder).map(|(_, m)| m.as_slice()).unwrap_or_default();
            for (raw, when) in mails {
                cancel.check()?;
                tokio::time::sleep(DEMO_STEP).await;
                mail::mbox::write_message(w, raw, *when)?;
                c.done.fetch_add(1, Relaxed);
            }
            Ok(())
        }
    }
}

/// Page by page; one mail at a time is in memory.
async fn server_folder(
    h: &SessionHandle,
    folder: &str,
    total: u32,
    w: &mut impl std::io::Write,
    c: &Counts,
    cancel: &Cancel,
) -> anyhow::Result<()> {
    let mut skip = 0u32;
    let mut first_before: Option<String> = None;
    for _ in 0..page_cap(total) {
        cancel.check()?;
        let page = mail::transfer::page(h, folder, PAGE, skip).await?;
        // the same page again: the server does not page, stop before it loops
        let first = page.first().map(|m| m.id.clone());
        if first.is_some() && first == first_before {
            anyhow::bail!("the server sent the same mails again, stopped");
        }
        first_before = first;
        for m in &page {
            cancel.check()?;
            match fetch(h, &m.id, m.size).await {
                Some(raw) => mail::mbox::write_message(w, raw.as_bytes(), m.received)?,
                None => {
                    c.skipped.fetch_add(1, Relaxed);
                }
            }
            c.done.fetch_add(1, Relaxed);
        }
        if page.len() < PAGE as usize {
            return Ok(());
        }
        skip = skip.saturating_add(PAGE);
    }
    anyhow::bail!("the server kept sending mail past the count of the folder, stopped")
}

/// The raw mail, None when it is too big, takes too long or fails.
async fn fetch(h: &SessionHandle, id: &str, size: u64) -> Option<String> {
    if size > mail::mbox::MAX_MAIL_BYTES {
        tracing::warn!("mbox export: a mail of {size} bytes skipped");
        return None;
    }
    match tokio::time::timeout(MAIL_WAIT, mail::folders::mime(h, id)).await {
        Ok(Ok(raw)) if raw.len() as u64 <= mail::mbox::MAX_MAIL_BYTES => Some(raw),
        Ok(Ok(raw)) => {
            tracing::warn!("mbox export: a mail of {} bytes skipped", raw.len());
            None
        }
        Ok(Err(e)) => {
            tracing::warn!("mbox export: a mail could not be fetched: {e:#}");
            None
        }
        Err(_) => {
            tracing::warn!("mbox export: a mail took too long");
            None
        }
    }
}

/// A plain MIME mail out of a demo summary and its text.
fn demo_mime(m: &outlook_core::MessageSummary, body: Option<&outlook_core::MessageBody>) -> Vec<u8> {
    let one = |s: &str| s.replace(['\r', '\n'], " ");
    let date = chrono::DateTime::from_timestamp(m.received, 0).unwrap_or_default().to_rfc2822();
    let text = body.map_or_else(|| m.preview.clone(), |b| b.text.clone());
    format!(
        "From: {from} <{from_address}>\r\nTo: you@example.com\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <{id}@demo.invalid>\r\n\
         MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{n}\r\n", from = one(&m.from), from_address = one(&m.from_address), subject = one(&m.subject), date = date, id = one(&m.id), n = text.replace('\n', "\r\n"))
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_reads_well() {
        assert_eq!(estimate(10, Some(1024)), "about 10 KB, less than a minute");
        assert!(estimate(720, None).ends_with("about 2 minutes"));
        assert!(estimate(200_000, Some(50_000)).contains("hours"));
    }

    #[test]
    fn pages_are_capped_by_the_folder_count() {
        assert_eq!(page_cap(0), MAX_PAGES_UNKNOWN);
        // 100 mails: 2 pages and the margin, never thousands
        let cap = page_cap(100);
        assert!((3..=6).contains(&cap), "{cap}");
        assert!(page_cap(u32::MAX) >= u32::MAX / PAGE);
        let t = |total| Target { folder: "f".into(), file: PathBuf::new(), total };
        assert_eq!(expected(&[t(3), t(4)]), Some(7));
        assert_eq!(expected(&[t(3), t(0)]), None);
    }

    #[test]
    fn the_end_says_when_the_count_differs() {
        let c = Counts::default();
        c.done.store(5, Relaxed);
        let (text, bad) = end_text(Ok(Ok(1)), &c, Some(5));
        assert_eq!(text, ".mbox export done: 5 mails written");
        assert!(!bad);
        let (text, bad) = end_text(Ok(Ok(1)), &c, Some(7));
        assert_eq!(
            text,
            ".mbox export done: 5 mails written, 2 of the 7 on the server not (moved during the export?)"
        );
        assert!(bad);
        // a mail that came in during the export is no problem
        let (text, bad) = end_text(Ok(Ok(1)), &c, Some(4));
        assert_eq!(text, ".mbox export done: 5 mails written");
        assert!(!bad);
        assert!(!end_text(Ok(Ok(1)), &c, None).1);
    }

    #[test]
    fn free_dir_does_not_reuse_one() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(free_dir(d.path(), "x"), d.path().join("x"));
        std::fs::create_dir(d.path().join("x")).unwrap();
        assert_eq!(free_dir(d.path(), "x"), d.path().join("x (2)"));
    }

    #[test]
    fn demo_mails_have_no_header_injection_and_read_back() {
        let m = outlook_core::MessageSummary {
            id: "a".into(),
            subject: "Hi\r\nBcc: evil@x".into(),
            from: "Sam".into(),
            from_address: "sam@example.com".into(),
            preview: "From now on\nline two".into(),
            received: 1_796_342_400,
            ..Default::default()
        };
        let raw = demo_mime(&m, None);
        let text = String::from_utf8(raw.clone()).unwrap();
        assert!(text.contains("Subject: Hi  Bcc: evil@x\r\n"));
        let mut out = Vec::new();
        mail::mbox::write_message(&mut out, &raw, 0).unwrap();
        let back = mail::mbox::read_messages(&out);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0], text.replace("\r\n", "\n").into_bytes());
    }

    #[tokio::test]
    async fn a_demo_export_writes_and_renames() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("sub").join("Inbox.mbox");
        let mails = vec![(b"Subject: 1\n\nFrom me\n".to_vec(), 0), (b"Subject: 2\n\nx\n".to_vec(), 0)];
        let src = Source::Demo(vec![("inbox".into(), mails)]);
        let t = vec![Target { folder: "inbox".into(), file: file.clone(), total: 2 }];
        let c = Counts::default();
        let n = export_all(&src, &t, &c, &Cancel::default()).await.unwrap();
        assert_eq!(n, 1);
        assert_eq!(c.done.load(Relaxed), 2);
        let back = mail::mbox::read_messages(&std::fs::read(&file).unwrap());
        assert_eq!(back[0], b"Subject: 1\n\nFrom me\n".to_vec());
        // no temp file left
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn a_stopped_export_leaves_no_file() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("Inbox.mbox");
        let src = Source::Demo(vec![("inbox".into(), vec![(b"x\n".to_vec(), 0)])]);
        let cancel = Cancel::default();
        cancel.cancel();
        let t = Target { folder: "inbox".into(), file: file.clone(), total: 1 };
        let r = export_all(&src, &[t], &Counts::default(), &cancel).await;
        assert!(pstmail::is_cancelled(&r.unwrap_err()));
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }
}
