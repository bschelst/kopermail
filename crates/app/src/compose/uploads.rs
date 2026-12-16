// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Files dropped on a mail or picked with Attach file: the chip is there at once with
//! name and size, a thin bar fills while the file is read (and in demo mode while it
//! "goes up"), an x stops it, a failed one says why and has Retry. A file over the
//! limit of a mail gets a warning on its chip and is not read at all. Send waits for
//! the files that are still coming.

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::{Attachment, MAX_TOTAL_ATTACHMENT_BYTES};

use super::ComposeView;
use crate::theme::Palette;

/// one read at a time, so the bar moves
const PIECE: usize = 256 * 1024;
/// how often the bars are drawn again while something goes on
const TICK: Duration = Duration::from_millis(100);
/// the made up line speed of demo mode, bytes per tick (about 6 MB/s)
const DEMO_PER_TICK: u64 = 640 * 1024;
const MB: u64 = 1024 * 1024;
/// files at once, a whole photo folder would make the app hang
const MAX_AT_ONCE: usize = 25;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Phase {
    Reading,
    /// demo mode only: the made up upload
    Sending,
    Failed(String),
    /// over the limit of a mail, never read
    TooBig(String),
}

pub(crate) struct Pending {
    id: u64,
    path: PathBuf,
    pub name: String,
    pub size: u64,
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    pub phase: Phase,
    /// the read bytes, kept during the demo upload
    bytes: Option<Vec<u8>>,
}

impl Pending {
    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Reading | Phase::Sending)
    }

    /// 0..1 of the bar
    fn part(&self) -> f32 {
        if self.size == 0 {
            return 1.;
        }
        (self.done.load(Ordering::Relaxed) as f32 / self.size as f32).clamp(0., 1.)
    }
}

#[derive(Default)]
pub(crate) struct Uploads {
    list: Vec<Pending>,
    next: u64,
    ticking: bool,
    /// Send was pressed while files were still coming
    send_after: bool,
    /// the last one came in after such a Send: send at the next frame
    fire: bool,
    /// fetches of the files of the original (forward) or its pictures (reply) on the way
    originals: usize,
    /// the waiting Send was a Send anyway: the questions are not asked again
    anyway: bool,
}

/// "12.3 MB", "640 KB"
pub(crate) fn size_label(n: u64) -> String {
    if n >= MB {
        format!("{:.1} MB", n as f64 / MB as f64)
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}

/// The warning for a file that does not fit; None when it fits.
pub(crate) fn too_big(size: u64, already: u64, limit: u64) -> Option<String> {
    let limit_mb = limit / MB;
    if size > limit {
        Some(format!(
            "{} is over the {limit_mb} MB a mail can carry. Share it as a link instead.",
            size_label(size)
        ))
    } else if already.saturating_add(size) > limit {
        Some(format!(
            "With the other files this mail would be over {limit_mb} MB"
        ))
    } else {
        None
    }
}

/// What to say about the files that did not come along; None when all did.
fn skipped_note(total: usize, folders: usize, not_opened: &[String]) -> Option<String> {
    let mut say = Vec::new();
    if total > MAX_AT_ONCE {
        say.push(format!(
            "You can add {MAX_AT_ONCE} files at once, so the first {MAX_AT_ONCE} of the {total} were taken."
        ));
    }
    match folders {
        0 => {}
        1 => say.push("A folder can't be attached. Zip it first.".into()),
        n => say.push(format!("{n} folders can't be attached. Zip them first.")),
    }
    match not_opened {
        [] => {}
        [one] => say.push(format!("{one} could not be opened.")),
        more => say.push(format!("{} files could not be opened.", more.len())),
    }
    (!say.is_empty()).then(|| say.join(" "))
}

/// "Uploading 2 files…"
pub(crate) fn waiting_label(n: usize) -> String {
    match n {
        1 => "Uploading 1 file…".into(),
        n => format!("Uploading {n} files…"),
    }
}

/// Read a file in pieces, `done` follows. Stops (Err "stopped") when `stop` is set.
fn read_pieces(
    path: &std::path::Path,
    done: &AtomicU64,
    stop: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("Could not open the file: {e}"))?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; PIECE];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("Could not read the file: {e}"))?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() as u64 > MAX_TOTAL_ATTACHMENT_BYTES as u64 {
            return Err("The file grew over the limit while it was read".into());
        }
        done.store(out.len() as u64, Ordering::Relaxed);
    }
}

impl ComposeView {
    /// bytes of the files of this mail, ready or coming
    fn bytes_in_mail(&self) -> u64 {
        let local: u64 = self.attachments.iter().map(|a| a.bytes.len() as u64).sum();
        let coming: u64 = self
            .uploads
            .list
            .iter()
            .filter(|u| u.busy())
            .map(|u| u.size)
            .sum();
        local + coming + self.existing_attachments().map(|u| u.size).sum::<u64>()
    }

    pub(super) fn uploads_busy(&self) -> usize {
        self.uploads.list.iter().filter(|u| u.busy()).count()
    }

    /// What Send waits for: uploads, and the files of the original as one
    fn send_waits_on(&self) -> usize {
        self.uploads_busy() + self.uploads.originals
    }

    /// Send was clicked and waits for files (uploads or the original's)
    pub(super) fn send_waiting(&self) -> bool {
        self.uploads.send_after
    }

    /// A fetch of the files of the original starts.
    pub(super) fn originals_coming(&mut self, cx: &mut Context<Self>) {
        self.uploads.originals += 1;
        cx.notify();
    }

    /// A fetch of the files of the original is done. A Send that was pressed meanwhile
    /// goes now (before it went out without them), but not when files are missing:
    /// then the user sees what is missing and sends again himself
    /// the files of the original are still on the way
    pub(super) fn originals_pending(&self) -> bool {
        self.uploads.originals > 0
    }

    pub(super) fn originals_in(&mut self, missing: bool, cx: &mut Context<Self>) {
        // they are in (or will not come): the outbox has nothing to get any more
        self.originals_to_outbox = false;
        self.uploads.originals = self.uploads.originals.saturating_sub(1);
        if self.uploads.send_after && self.send_waits_on() == 0 {
            self.uploads.send_after = false;
            if missing {
                self.uploads.anyway = false;
                self.error = Some(
                    "Not sent: not all files of the original came in. Send again to send without them."
                        .into(),
                );
            } else {
                self.uploads.fire = true;
            }
        }
        cx.notify();
    }

    /// --demo-open=compose-attach: files as if dropped on the window (demo only).
    pub(crate) fn demo_attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.demo {
            self.start_uploads(paths, cx);
        }
    }

    pub(super) fn has_upload_chips(&self) -> bool {
        // also a waiting Send with only the files of the original coming: its line shows
        !self.uploads.list.is_empty() || self.uploads.send_after
    }

    /// Files from the picker or dropped on the window: a chip each, read off the ui thread.
    pub(super) fn start_uploads(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let total = paths.len();
        let (mut files, mut folders) = (0, 0);
        let mut not_opened = Vec::new();
        let mut taken = 0;
        for path in paths {
            let Ok(meta) = std::fs::metadata(&path) else {
                not_opened.push(
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                );
                continue;
            };
            if !meta.is_file() {
                folders += 1;
                continue;
            }
            files += 1;
            if taken == MAX_AT_ONCE {
                continue;
            }
            taken += 1;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "attachment".into());
            let warn = too_big(
                meta.len(),
                self.bytes_in_mail(),
                MAX_TOTAL_ATTACHMENT_BYTES as u64,
            );
            self.uploads.next += 1;
            let p = Pending {
                id: self.uploads.next,
                path,
                name,
                size: meta.len(),
                done: Arc::new(AtomicU64::new(0)),
                stop: Arc::new(AtomicBool::new(false)),
                phase: warn.map_or(Phase::Reading, Phase::TooBig),
                bytes: None,
            };
            let reading = p.phase == Phase::Reading;
            let id = p.id;
            self.uploads.list.push(p);
            if reading {
                self.read_one(id, cx);
            }
        }
        tracing::info!(
            "files to attach: {total}, folders {folders}, not opened {}",
            not_opened.len()
        );
        if let Some(note) = skipped_note(files, folders, &not_opened) {
            self.error = Some(note);
        }
        self.tick(cx);
        cx.notify();
    }

    fn read_one(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(p) = self.uploads.list.iter().find(|u| u.id == id) else {
            return;
        };
        let (path, done, stop) = (p.path.clone(), p.done.clone(), p.stop.clone());
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { read_pieces(&path, &done, &stop) })
                .await;
            let _ = this.update(cx, |v, cx| v.read_done(id, read, cx));
        })
        .detach();
    }

    fn read_done(&mut self, id: u64, read: Result<Vec<u8>, String>, cx: &mut Context<Self>) {
        let demo = self.demo;
        let Some(p) = self.uploads.list.iter_mut().find(|u| u.id == id) else {
            // stopped with its x meanwhile
            return;
        };
        match read {
            Ok(bytes) if demo => {
                // demo: no server, the upload is acted so the bar can be seen
                p.done.store(0, Ordering::Relaxed);
                p.bytes = Some(bytes);
                p.phase = Phase::Sending;
            }
            Ok(bytes) => {
                let name = p.name.clone();
                self.uploads.list.retain(|u| u.id != id);
                self.attachments.push(Attachment {
                    content_type: super::files::guess_content_type(&name).to_owned(),
                    name,
                    bytes,
                    inline_id: None,
                });
            }
            Err(e) if e == "stopped" => self.uploads.list.retain(|u| u.id != id),
            Err(e) => p.phase = Phase::Failed(e),
        }
        cx.notify();
    }

    /// Draw the bars again while something goes on; in demo mode also moves the acted upload.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.uploads.ticking {
            return;
        }
        self.uploads.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let go_on = this.update(cx, |v, cx| v.tick_once(cx)).unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick_once(&mut self, cx: &mut Context<Self>) -> bool {
        let mut landed = Vec::new();
        for p in self
            .uploads
            .list
            .iter_mut()
            .filter(|u| u.phase == Phase::Sending)
        {
            let now = (p.done.load(Ordering::Relaxed) + DEMO_PER_TICK).min(p.size);
            p.done.store(now, Ordering::Relaxed);
            // a name with "fail" in it fails half way, to see the error and Retry
            if p.name.to_lowercase().contains("fail") && now * 2 >= p.size {
                p.phase =
                    Phase::Failed("The server did not take the file (demo). Try again.".into());
                p.bytes = None;
            } else if now >= p.size {
                landed.push(p.id);
            }
        }
        for id in landed {
            if let Some(i) = self.uploads.list.iter().position(|u| u.id == id) {
                let p = self.uploads.list.remove(i);
                self.attachments.push(Attachment {
                    content_type: super::files::guess_content_type(&p.name).to_owned(),
                    name: p.name,
                    bytes: p.bytes.unwrap_or_default(),
                    inline_id: None,
                });
            }
        }
        let busy = self.uploads_busy();
        if self.uploads.send_after && self.send_waits_on() == 0 {
            self.uploads.send_after = false;
            // a failed one stops the send, the chip says why
            let failed = self
                .uploads
                .list
                .iter()
                .any(|u| matches!(u.phase, Phase::Failed(_)));
            if failed {
                self.error =
                    Some("Not sent: a file did not upload. Retry it or remove it first.".into());
            }
            self.uploads.fire = !failed;
        }
        cx.notify();
        let going = busy > 0 || mail::upload_progress::busy();
        if !going {
            self.uploads.ticking = false;
        }
        going
    }

    /// Send with files still coming: wait for them. True: the send waits.
    pub(super) fn send_waits_for_uploads(&mut self, anyway: bool, cx: &mut Context<Self>) -> bool {
        if self
            .uploads
            .list
            .iter()
            .any(|u| matches!(u.phase, Phase::Failed(_)))
        {
            self.error = Some("A file did not upload. Retry it or remove it first.".into());
            cx.notify();
            return true;
        }
        if self.send_waits_on() == 0 {
            return false;
        }
        // only the files of the original still come: the mail goes to the outbox now
        // and that one gets them. Not for PGP or S/MIME, those are sealed before the
        // queue, a file added after would not be in it
        let sealed = self.pgp.is_some() || self.smime.and_then(|m| m.some()).is_some();
        if self.uploads_busy() == 0 && self.originals_need.is_some() && !sealed {
            self.originals_to_outbox = true;
            return false;
        }
        self.uploads.send_after = true;
        self.uploads.anyway |= anyway;
        self.error = None;
        self.tick(cx);
        cx.notify();
        true
    }

    /// At each frame: the Send that waited goes now.
    pub(super) fn flush_uploads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.uploads.fire) {
            // after Send anyway the questions were answered already
            if std::mem::take(&mut self.uploads.anyway) {
                self.send_now(window, cx);
            } else {
                self.send(window, cx);
            }
        }
    }

    fn stop_upload(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(p) = self.uploads.list.iter().find(|u| u.id == id) {
            p.stop.store(true, Ordering::Relaxed);
        }
        self.uploads.list.retain(|u| u.id != id);
        if self.uploads.send_after && self.send_waits_on() == 0 {
            self.uploads.send_after = false;
        }
        cx.notify();
    }

    fn retry_upload(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(i) = self.uploads.list.iter().position(|u| u.id == id) else {
            return;
        };
        let p = self.uploads.list.remove(i);
        self.error = None;
        self.start_uploads(vec![p.path], cx);
    }

    /// The chips of the files that are coming, failed or too big.
    pub(super) fn upload_chips(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = self
            .uploads
            .list
            .iter()
            .map(|u| self.upload_chip(u, p, cx))
            .collect();
        if self.uploads.send_after {
            // Send waits for the files: say so, with a way back
            let wait = h_flex()
                .gap_2()
                .items_center()
                .text_sm()
                .text_color(p.muted)
                .child(match self.uploads_busy() {
                    0 => "Getting the files of the original mail… The mail goes out when they are in."
                        .to_owned(),
                    n => format!("{} The mail goes out when the upload is done.", waiting_label(n)),
                })
                .child(
                    Button::new("upload-cancel-send")
                        .label("Don't send")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.uploads.send_after = false;
                            v.uploads.fire = false;
                            v.uploads.anyway = false;
                            cx.notify();
                        })),
                )
                .into_any_element();
            out.push(wait);
        }
        out
    }

    fn upload_chip(&self, u: &Pending, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = u.id;
        let bad = matches!(u.phase, Phase::Failed(_) | Phase::TooBig(_));
        let (note, icon) = match &u.phase {
            Phase::Reading => (
                format!("Reading {}%", (u.part() * 100.) as u32),
                IconName::Paperclip,
            ),
            Phase::Sending => (
                format!("Uploading {}%", (u.part() * 100.) as u32),
                IconName::Upload,
            ),
            Phase::Failed(e) | Phase::TooBig(e) => (e.clone(), IconName::TriangleAlert),
        };
        let x = Button::new(("upload-x", id as usize))
            .icon(IconName::Close)
            .xsmall()
            .ghost()
            .tooltip(if u.busy() { "Stop" } else { "Remove" })
            .on_click(cx.listener(move |v, _, _, cx| v.stop_upload(id, cx)));
        let retry = matches!(u.phase, Phase::Failed(_)).then(|| {
            Button::new(("upload-retry", id as usize))
                .label("Retry")
                .xsmall()
                .ghost()
                .on_click(cx.listener(move |v, _, _, cx| v.retry_upload(id, cx)))
        });
        let bar = u.busy().then(|| {
            div()
                .h(px(3.))
                .w_full()
                .bg(p.border)
                .child(div().h_full().w(gpui::relative(u.part())).bg(p.accent))
        });
        v_flex()
            .id(("upload-chip", id as usize))
            .max_w(crate::theme::spx(420.))
            .border_1()
            .border_color(if bad { p.danger } else { p.border })
            .child(
                h_flex()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .text_sm()
                    .child(
                        div()
                            .flex_none()
                            .text_color(if bad { p.danger } else { p.muted })
                            .child(icon),
                    )
                    .child(div().min_w_0().truncate().child(u.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.muted)
                            .child(format!("({})", size_label(u.size))),
                    )
                    .children(retry)
                    .child(x),
            )
            .when(bad, |d| {
                d.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(p.danger)
                        .child(note.clone()),
                )
            })
            .when(!bad, |d| {
                d.child(
                    div()
                        .px_2()
                        .pb_0p5()
                        .text_xs()
                        .text_color(p.muted)
                        .child(note),
                )
            })
            .children(bar)
            .into_any_element()
    }
}

/// The bar on the chip of a ready file while it goes up to the server draft.
pub(crate) fn server_bar(name: &str, size: u64, p: &Palette) -> Option<AnyElement> {
    let sent = mail::upload_progress::sent(name, size)?;
    let part = if size == 0 {
        1.
    } else {
        (sent as f32 / size as f32).clamp(0., 1.)
    };
    Some(
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(3.))
            .bg(p.border)
            .child(div().h_full().w(gpui::relative(part)).bg(p.accent))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_was_left_out() {
        assert_eq!(skipped_note(MAX_AT_ONCE, 0, &[]), None);
        let many = skipped_note(40, 0, &[]).unwrap();
        assert!(many.contains("25") && many.contains("40"), "{many}");
        let both = skipped_note(3, 2, &["a.txt".into()]).unwrap();
        assert!(
            both.contains("2 folders") && both.contains("a.txt"),
            "{both}"
        );
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size_label(1), "1 KB");
        assert_eq!(size_label(30 * MB), "30.0 MB");
        assert_eq!(size_label(MB + MB / 2), "1.5 MB");
    }

    #[test]
    fn a_30_mb_file_gets_the_warning() {
        let limit = 25 * MB;
        assert!(too_big(30 * MB, 0, limit).is_some_and(|w| w.contains("over the 25 MB")));
        assert!(too_big(10 * MB, 20 * MB, limit).is_some());
        assert_eq!(too_big(10 * MB, 10 * MB, limit), None);
    }

    #[test]
    fn waiting_words() {
        assert_eq!(waiting_label(1), "Uploading 1 file…");
        assert_eq!(waiting_label(2), "Uploading 2 files…");
    }

    #[test]
    fn read_in_pieces_and_stop() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        std::fs::write(&f, vec![7u8; PIECE * 2 + 5]).unwrap();
        let (done, stop) = (AtomicU64::new(0), AtomicBool::new(false));
        let got = read_pieces(&f, &done, &stop).unwrap();
        assert_eq!(got.len(), PIECE * 2 + 5);
        assert_eq!(done.load(Ordering::Relaxed), got.len() as u64);
        stop.store(true, Ordering::Relaxed);
        assert_eq!(read_pieces(&f, &done, &stop), Err("stopped".into()));
        assert!(read_pieces(&dir.path().join("none"), &done, &AtomicBool::new(false)).is_err());
    }
}
