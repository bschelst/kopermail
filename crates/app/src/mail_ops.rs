// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The actions next to the basic ones: pins, snooze, categories, focused inbox, sweep,
//! mark all read, empty folder, attachments, .eml export, server search, drafts.

use std::path::PathBuf;
use std::time::Duration;

use gpui::Context;
use mail::attachments::AttachmentInfo;
use mail::folders::{BulkAction, BulkReport, Pick};
use mail::{ComposeKind, MoveTarget};
use store::{PendingOp, Place};

use crate::pending::Change;
use crate::state::Shell;

/// snooze presets in the More menu, seconds from now
pub const SNOOZE_HOUR: i64 = 3600;

/// html bigger than this gets its styled lines made in the background
const RICH_IN_BACKGROUND: usize = 100_000;

/// Characters that turn the reading direction, with them a name can look like an other one.
pub(crate) fn turns_text(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// letters of a name or subject in a notification
const MAX_NOTE_TEXT: usize = 200;

/// A name or subject for a notification: one line, the sender can't fake a second one.
fn note_text(s: &str) -> String {
    s.chars()
        .filter(|&c| !turns_text(c))
        .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .take(MAX_NOTE_TEXT)
        .collect()
}

/// Linux desktops read tags in the body, a subject must not make a link there.
fn note_body(s: &str) -> String {
    if cfg!(all(unix, not(target_os = "macos"))) {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod note_tests {
    use super::{note_body, note_text};

    #[test]
    fn a_sender_can_not_fake_a_notification() {
        assert_eq!(note_text("Ann\nYour bank\u{202e}x"), "Ann Your bankx");
        assert_eq!(note_text(&"é".repeat(500)).chars().count(), 200);
        #[cfg(target_os = "linux")]
        assert_eq!(note_body("<a href='x'>R&D</a>"), "&lt;a href='x'&gt;R&amp;D&lt;/a&gt;");
        let _ = note_body("");
    }
}

impl Shell {
    pub fn download_dir(&self) -> PathBuf {
        self.settings
            .mail
            .download_dir
            .clone()
            .or_else(|| directories::UserDirs::new().and_then(|d| d.download_dir().map(Into::into)))
            .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()))
            .unwrap_or_else(std::env::temp_dir)
    }

    /// After a body is there: styled lines, the thread and the attachment list.
    pub(crate) fn after_open(&mut self, id: &str, cx: &mut Context<Self>) {
        // the styled lines (find, plain view) of a big mail took a second on the ui
        // thread, those come in the background now
        let html = self.body.as_ref().and_then(|b| b.html.clone());
        self.rich = Vec::new();
        match html {
            Some(h) if h.len() > RICH_IN_BACKGROUND => {
                let mid = id.to_owned();
                let job = cx.background_executor().spawn(async move {
                    let t = std::time::Instant::now();
                    let rich = mail::format::html_to_rich(&h);
                    tracing::info!("rich text of the mail made in {} ms (background)", t.elapsed().as_millis());
                    rich
                });
                cx.spawn(async move |this, cx| {
                    let rich = job.await;
                    let _ = this.update(cx, |s, cx| {
                        if s.body.as_ref().is_some_and(|b| b.id == mid) {
                            s.rich = rich;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Some(h) => self.rich = mail::format::html_to_rich(&h),
            None => {}
        }
        self.render_mail(false, cx);
        self.load_invite(id, cx);
        self.pgp_check(id, cx);
        let conv = self
            .selected()
            .map(|m| m.conversation_id.clone())
            .unwrap_or_default();
        self.thread = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.conversation(&conv).ok())
            .filter(|t| t.len() > 1)
            .unwrap_or_default();
        self.attachments.clear();
        // an offline folder kept the list, no server needed
        if let Some(list) = mail::offline::cached_list(&self.store, id) {
            self.attachments = list.into_iter().filter(|a| !a.inline).collect();
            self.pgp_check(id, cx);
            return;
        }
        if self.selected().is_some_and(|m| m.has_attachments) && self.handle.is_some() {
            let mid = id.to_owned();
            self.server(
                "Listing attachments",
                move |h| async move { mail::attachments::list(&h, &mid).await },
                {
                    let id = id.to_owned();
                    move |shell, list: Vec<AttachmentInfo>, cx| {
                        if shell.selected_message.as_deref() == Some(id.as_str()) {
                            shell.attachments = list.into_iter().filter(|a| !a.inline).collect();
                            // a signed or encrypted mail shows by its .asc parts
                            shell.pgp_check(&id, cx);
                        }
                    }
                },
                cx,
            );
        }
    }

    /// ctrl adds or removes one, shift takes the range from the opened one.
    pub fn click_message(&mut self, id: String, ctrl: bool, shift: bool, cx: &mut Context<Self>) {
        self.keys_on_list = true;
        // a mail of another account in the combined inbox: that account first
        if !ctrl
            && !shift
            && self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES)
            && self.open_from_all(id.clone(), cx)
        {
            return;
        }
        // a hit of another account (all mailboxes): in its own account
        if !ctrl && !shift && self.open_hit_of_other(&id, cx) {
            return;
        }
        if !ctrl && !shift {
            self.selection.clear();
            self.open_message(id, cx);
            return;
        }
        if self.selection.is_empty()
            && let Some(cur) = &self.selected_message
        {
            self.selection.insert(cur.clone());
        }
        if shift {
            let list = self.visible_messages();
            let from = self
                .selected_message
                .as_ref()
                .and_then(|c| list.iter().position(|m| &m.id == c))
                .unwrap_or(0);
            if let Some(to) = list.iter().position(|m| m.id == id) {
                let (a, b) = if from <= to { (from, to) } else { (to, from) };
                let ids: Vec<String> = list[a..=b].iter().map(|m| m.id.clone()).collect();
                self.selection.extend(ids);
            }
        } else if !self.selection.remove(&id) {
            self.selection.insert(id);
        }
    }

    /// The check box of a row: pick or unpick that mail, the open one stays open.
    pub fn toggle_check(&mut self, id: String) {
        if !self.selection.remove(&id) {
            self.selection.insert(id);
        }
    }

    /// The box above the list: all shown mails picked, or none.
    pub fn toggle_check_all(&mut self) {
        let ids: Vec<String> = self
            .visible_messages()
            .iter()
            .map(|m| m.id.clone())
            .collect();
        if !ids.is_empty() && ids.iter().all(|i| self.selection.contains(i)) {
            self.selection.clear();
        } else {
            self.selection.extend(ids);
        }
    }

    fn local_each(
        &mut self,
        ids: &[String],
        f: impl Fn(&mut store::Store, &str) -> store::Result<()>,
    ) {
        for id in ids {
            // in All inboxes a mail can be of an other account: its own cache
            let store = self.other_owner(id).and_then(|o| self.store_for(&o)).unwrap_or_else(|| self.store.clone());
            let Ok(mut s) = store.lock() else { continue };
            if let Err(e) = f(&mut s, id) {
                self.notice = Some(format!("Cache: {e}"));
            }
        }
    }

    /// The account of a mail when that is not the open one (All inboxes, search over
    /// all accounts), None for a mail of the open account.
    pub(crate) fn other_owner(&self, id: &str) -> Option<String> {
        self.mail_owner
            .get(id)
            .filter(|o| **o != self.active_id && self.others.iter().any(|x| &x.id == *o))
            .cloned()
    }

    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.targets();
        let pin = !self.selected().is_some_and(|m| m.pinned);
        self.local_each(&ids, |s, id| s.set_pinned(id, pin));
        self.refresh_lists(cx);
        self.notice = Some(
            if pin {
                "Pinned (only in this app)"
            } else {
                "Unpinned"
            }
            .into(),
        );
    }

    /// Hidden until `secs` from now, then it comes back unread at the top.
    pub fn snooze(&mut self, secs: i64, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.targets();
        let until = chrono::Utc::now().timestamp() + secs.max(60);
        self.local_each(&ids, |s, id| s.snooze(id, Some(until)));
        self.selection.clear();
        self.selected_message = None;
        self.body = None;
        self.refresh_lists(cx);
        self.notice = Some("Snoozed (only in this app, keep it running)".into());
    }

    /// Snoozed mail whose time came: unread again, on the server too.
    pub(crate) fn wake_snoozed(&mut self, cx: &mut Context<Self>) {
        let woken = self
            .store
            .lock()
            .ok()
            .and_then(|mut s| s.take_woken().ok())
            .unwrap_or_default();
        for id in woken {
            self.set_read(&id, false, cx);
        }
    }

    pub fn toggle_category(&mut self, name: String, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.targets();
        let has = self
            .selected()
            .is_some_and(|m| m.categories.contains(&name));
        let mut changes = Vec::with_capacity(ids.len());
        for id in ids {
            let current = self
                .store
                .lock()
                .ok()
                .and_then(|s| s.message(&id).ok().flatten())
                .map(|m| m.categories)
                .unwrap_or_default();
            let mut next: Vec<String> = current.into_iter().filter(|c| c != &name).collect();
            if !has {
                next.push(name.clone());
            }
            let cats = next.clone();
            self.local_each(std::slice::from_ref(&id), move |s, id| {
                s.set_categories(id, &cats)
            });
            changes.push(Change::new(id, PendingOp::Categories(next)));
        }
        let ids: Vec<String> = changes.iter().map(|c: &Change| c.id.clone()).collect();
        self.keep_local_choice(&ids);
        self.send_changes("Categorizing", changes, |_, _, _| {}, cx);
        self.refresh_lists(cx);
    }

    /// Move between the Focused and Other tab, optionally for this sender from now on.
    pub fn set_focus_of_selected(&mut self, focused: bool, always: bool, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.targets();
        let sender = self.selected().map(|m| m.from_address.clone());
        self.local_each(&ids, |s, id| s.set_focused(id, focused));
        self.keep_local_choice(&ids);
        self.selection.clear();
        self.refresh_lists(cx);
        let changes = ids
            .into_iter()
            .map(|id| Change::new(id, PendingOp::Focused(focused)))
            .collect();
        self.send_changes("Moving between Focused and Other", changes, |_, _, _| {}, cx);
        if always
            && let Some(addr) = sender.as_ref().filter(|a| !a.is_empty())
            && self.is_local_account(&self.active_id)
        {
            // imap and pop: kept here, there is no server side for it
            self.always_focus_local(addr, focused, cx);
            return;
        }
        if always && let Some(addr) = sender.filter(|a| !a.is_empty()) {
            self.server(
                "Always move this sender",
                move |h| async move { mail::always_focus(&h, &addr, focused).await },
                |_, _, _| {},
                cx,
            );
        }
    }

    pub(crate) fn run_bulk(
        &mut self,
        what: &'static str,
        folder: String,
        pick: Pick,
        action: BulkAction,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            self.notice = Some("Demo mode: nothing changed on a server".into());
            return;
        }
        let removes = !matches!(action, BulkAction::MarkRead);
        let marks_read = matches!(action, BulkAction::MarkRead);
        self.notice = Some(format!("{what}..."));
        let count_folder = folder.clone();
        self.bulk_busy.insert(folder.clone());
        let progress = std::sync::Arc::new(mail::folders::BulkProgress::default());
        let counted = progress.clone();
        self.watch_bulk(what, progress.clone(), count_folder.clone(), removes, cx);
        self.server(
            what,
            move |h| async move {
                // the bulk lane: a sweep of thousands does not hold up sending or reading
                mail::folders::bulk_counted(&h.bulk(), &folder, &pick, &action, &counted).await
            },
            move |shell, r: BulkReport, cx| {
                shell.bulk_busy.remove(&count_folder);
                // the watcher stops at this: handled is set to the end
                progress
                    .handled
                    .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
                shell.recount(count_folder, cx);
                let done = r.done.clone();
                shell.local_each(&done, |s, id| {
                    if removes {
                        s.remove_message(id)
                    } else if marks_read {
                        s.set_read(id, true)
                    } else {
                        Ok(())
                    }
                });
                shell.notice = Some(match r.first_error {
                    None => format!("{what}: {} done", r.done.len()),
                    Some(e) => format!("{what}: {} done, {} failed ({e})", r.done.len(), r.failed),
                });
                shell.refresh_lists(cx);
            },
            cx,
        );
    }

    /// "Empty folder: 300 of 1245" in the status bar while a bulk action runs, once a
    /// second, so a long one shows it is busy.
    fn watch_bulk(
        &mut self,
        what: &'static str,
        progress: std::sync::Arc<mail::folders::BulkProgress>,
        folder: String,
        removes: bool,
        cx: &mut Context<Self>,
    ) {
        use std::sync::atomic::Ordering;
        cx.spawn(async move |this, cx| {
            // a run that failed never says it is done: stop when nothing moved for a while
            const STILL_TICKS: u32 = 300;
            let (mut still, mut last) = (0u32, 0usize);
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let handled = progress.handled.load(Ordering::Relaxed);
                let total = progress.total.load(Ordering::Relaxed);
                if handled == usize::MAX {
                    return;
                }
                still = if handled == last { still + 1 } else { 0 };
                last = handled;
                if still > STILL_TICKS {
                    let f = folder.clone();
                    let _ = this.update(cx, |s, cx| {
                        s.bulk_busy.remove(&f);
                        cx.notify();
                    });
                    return;
                }
                let alive = this.update(cx, |s, cx| {
                    // what is done so far leaves the list (or turns read) and the count
                    // of the folder follows, not only at the end
                    let fresh = progress.take_fresh();
                    if !fresh.is_empty() {
                        // the unread ones among them lower the count right away, here in the
                        // cache; the server count comes once at the end (a request a second
                        // while microsoft throttles would only make it slower)
                        let unread_gone = s
                            .store
                            .lock()
                            .map(|st| {
                                fresh
                                    .iter()
                                    .filter(|id| {
                                        st.message(id).ok().flatten().is_some_and(|m| !m.is_read)
                                    })
                                    .count() as u32
                            })
                            .unwrap_or(0);
                        s.local_each(&fresh, |st, id| {
                            if removes {
                                st.remove_message(id)
                            } else {
                                st.set_read(id, true)
                            }
                        });
                        if unread_gone > 0 {
                            let now = s
                                .folders
                                .iter()
                                .find(|f| f.id == folder)
                                .map_or(0, |f| f.unread);
                            let left = now.saturating_sub(unread_gone);
                            s.with_store(|st| st.set_unread(&folder, left));
                        }
                        s.refresh_lists(cx);
                    }
                    if total > 0 {
                        s.notice = Some(format!("{what}: {handled} of {total}"));
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn mark_folder_read(&mut self, folder: String, cx: &mut Context<Self>) {
        self.run_bulk(
            "Mark all read",
            folder,
            Pick::Unread,
            BulkAction::MarkRead,
            cx,
        );
    }

    /// Everything in the folder away for good. Meant for Deleted Items and Junk.
    pub fn empty_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        let name = self
            .folders
            .iter()
            .find(|f| f.id == folder)
            .map_or_else(|| "this folder".to_owned(), |f| format!("\"{}\"", f.name));
        self.ask(
            format!("Empty {name}?"),
            "Every mail in it is deleted for good. This can not be undone.",
            "Empty folder",
            true,
            move |s, cx| {
                s.run_bulk(
                    "Empty folder",
                    folder,
                    Pick::All,
                    BulkAction::Delete { permanent: true },
                    cx,
                )
            },
            cx,
        );
    }

    /// Sweep: everything from the sender of the opened mail in this folder.
    pub fn sweep(&mut self, action: BulkAction, cx: &mut Context<Self>) {
        let (Some(folder), Some(sender)) = (
            self.selected_folder.clone(),
            self.selected()
                .map(|m| m.from_address.clone())
                .filter(|a| !a.is_empty()),
        ) else {
            self.notice = Some("Open a mail of the sender first".into());
            return;
        };
        self.ask(
            "Sweep this folder?",
            format!("Every mail from {sender} in this folder is handled at once."),
            "Sweep",
            true,
            move |s, cx| s.run_bulk("Sweep", folder, Pick::From(sender), action, cx),
            cx,
        );
    }

    /// Save an attachment of any message, a mail window uses this for its own mail.
    pub fn save_attachment_of(
        &mut self,
        mid: String,
        info: AttachmentInfo,
        cx: &mut Context<Self>,
    ) {
        if mid.starts_with(pstmail::FOLDER_PREFIX) {
            self.pst_attachment(mid, info.id, false, cx);
            return;
        }
        if crate::eml_open::is_eml(&mid) {
            self.eml_attachment(mid, info, false, cx);
            return;
        }
        let dir = self.download_dir();
        let name = info.name.clone();
        let key = saved_key(&mid, &info.id);
        self.saving_files.insert(key.clone());
        self.notice = Some(format!("Saving {name}..."));
        cx.notify();
        if let Some(bytes) = mail::offline::cached_file(&self.store, &mid, &info.id) {
            self.save_kept(dir, info.name.clone(), bytes, Some(key), cx);
            return;
        }
        self.server(
            "Saving the attachment",
            move |h| async move {
                let bytes = mail::attachments::download(&h, &mid, &info).await?;
                tokio::task::spawn_blocking(move || {
                    mail::attachments::save_to(&dir, &info.name, &bytes)
                })
                .await?
            },
            move |shell, path: PathBuf, cx| {
                shell.notice = Some(format!("Saved to {}", path.display()));
                shell.saving_files.remove(&key);
                shell.saved_files.insert(key, path);
                cx.notify();
            },
            cx,
        );
    }

    /// Open an attachment with the program of the system, like outlook: downloaded
    /// into the cache of the app (not Downloads), then opened. Files that can run code
    /// never open this way, those can only be saved.
    pub fn open_attachment_of(
        &mut self,
        mid: String,
        info: AttachmentInfo,
        cx: &mut Context<Self>,
    ) {
        if crate::eml_open::is_eml(&mid) {
            self.eml_attachment(mid, info, true, cx);
            return;
        }
        // an attached mail has no file name with an extension, it is no program:
        // it is fetched as a .eml and opened like that
        if info.is_item && !mid.starts_with(pstmail::FOLDER_PREFIX) {
            self.open_attached_item(mid, info, cx);
            return;
        }
        if mid.starts_with(pstmail::FOLDER_PREFIX) && !is_risky_file(&info.name) {
            self.pst_attachment(mid, info.id, true, cx);
            return;
        }
        if is_risky_file(&info.name) {
            self.notice = Some(format!(
                "{} can run code: save it and check it first",
                info.name
            ));
            cx.notify();
            return;
        }
        if let Some(bytes) = self.held_files.get(&mid) {
            self.open_held_file(info.name, bytes, cx);
            return;
        }
        let dir = match settings::project_dirs() {
            Ok(d) => d.cache_dir().join("attachments"),
            Err(e) => {
                self.notice = Some(format!("Cannot open: {e}"));
                return;
            }
        };
        self.notice = Some(format!("Opening {}...", info.name));
        cx.notify();
        if let Some(bytes) = mail::offline::cached_file(&self.store, &mid, &info.id) {
            self.save_kept(dir, info.name.clone(), bytes, None, cx);
            return;
        }
        self.server(
            "Opening the attachment",
            move |h| async move {
                let bytes = mail::attachments::download(&h, &mid, &info).await?;
                tokio::task::spawn_blocking(move || {
                    mail::attachments::save_to(&dir, &info.name, &bytes)
                })
                .await?
            },
            |shell, path: PathBuf, cx| {
                shell.notice = None;
                cx.open_with_system(&path);
            },
            cx,
        );
    }

    /// An attached mail: its MIME from the server, shown in a mail window of Kopermail
    /// (no outside program needed, there was none for .eml on some systems).
    fn open_attached_item(&mut self, mid: String, info: AttachmentInfo, cx: &mut Context<Self>) {
        self.notice = Some(format!("Opening {}...", info.name));
        cx.notify();
        let name = crate::compose::eml_file_name(&info.name);
        self.server(
            "Opening the attached mail",
            move |h| async move { mail::attachments::item_mime(&h, &mid, &info).await },
            move |shell, mime: String, cx| {
                shell.notice = None;
                shell.open_eml_bytes(name, mime.into_bytes(), cx);
            },
            cx,
        );
    }

    /// An attachment of an offline folder, from the cache: saved (`key` set) or
    /// written to the cache folder and opened.
    pub(crate) fn save_kept(
        &mut self,
        dir: PathBuf,
        name: String,
        bytes: Vec<u8>,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let task = self
            .rt
            .spawn_blocking(move || mail::attachments::save_to(&dir, &name, &bytes));
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                match out {
                    Ok(Ok(path)) => match key {
                        Some(key) => {
                            shell.notice = Some(format!("Saved to {}", path.display()));
                            shell.saving_files.remove(&key);
                            shell.saved_files.insert(key, path);
                        }
                        None => {
                            shell.notice = None;
                            cx.open_with_system(&path);
                        }
                    },
                    Ok(Err(e)) => shell.notice = Some(format!("Saving failed: {e:#}")),
                    Err(e) => shell.notice = Some(format!("Saving crashed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_as_eml(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            return;
        };
        let dir = self.download_dir();
        let name = format!(
            "{}.eml",
            if m.subject.trim().is_empty() {
                "mail"
            } else {
                m.subject.trim()
            }
        );
        self.server(
            "Saving as .eml",
            move |h| async move {
                let text = mail::folders::mime(&h, &m.id).await?;
                tokio::task::spawn_blocking(move || {
                    mail::attachments::save_to(&dir, &name, text.as_bytes())
                })
                .await?
            },
            |shell, path: PathBuf, _| shell.notice = Some(format!("Saved to {}", path.display())),
            cx,
        );
    }

    /// Delete or move one message by id (from a mail window), the main list follows.
    pub fn remove_message_id(
        &mut self,
        id: String,
        target: Option<MoveTarget>,
        cx: &mut Context<Self>,
    ) {
        if self.archive_read_only() {
            return;
        }
        if self.selected_message.as_deref() == Some(id.as_str()) {
            match target {
                Some(t) => self.move_selected(t, cx),
                None => self.delete_selected(false, cx),
            }
            return;
        }
        self.local_each(std::slice::from_ref(&id), |s, id| s.remove_message(id));
        self.refresh_lists(cx);
        let (what, op) = match &target {
            Some(t) => ("Moving", PendingOp::Move(crate::pending::place_of(t))),
            None => ("Deleting", PendingOp::Delete { permanent: false }),
        };
        self.send_changes(what, vec![Change::new(id, op)], |_, _, _| {}, cx);
    }

    /// Only links that passed format::safe_link get here. A meeting is of the open
    /// account.
    pub fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        let account = self.active_id.clone();
        self.open_link_of(url, &account, cx);
    }

    /// The same, for a link of an other account (a meeting in the combined calendar):
    /// Rusty Teams gets the Teams account of that one.
    pub fn open_link_of(&mut self, url: &str, account: &str, cx: &mut Context<Self>) {
        // tracker protection: utm_ and click ids out before the browser sees it
        let url = if self.settings.privacy.clean_links {
            mail::trackers::clean_link(url)
        } else {
            url.to_owned()
        };
        let Some(u) = mail::format::safe_link(&url) else {
            self.notice = Some("That link was blocked".into());
            cx.notify();
            return;
        };
        // a teams meeting goes where the setting says
        let teams = settings::teams_account_of(&self.settings.general.teams_accounts, account)
            .map(str::to_owned);
        let how = self.settings.general.teams_meetings;
        let program = self.settings.general.teams_program.as_deref();
        if let Some(line) = crate::teams_app::open(&u, how, program, teams.as_deref(), cx) {
            self.notice = Some(line);
            cx.notify();
        }
    }

    pub fn search_server(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() || self.handle.is_none() {
            return;
        }
        if self.demo {
            self.notice = Some("Demo: there is no server to search".into());
            return;
        }
        if self.search_server_query(&text, cx) {
            return;
        }
        let asked = text.trim().to_owned();
        let before = self.server_search_start(&asked);
        let failed = asked.clone();
        self.server_or(
            "Search",
            move |h| async move { mail::folders::search(&h, &text, 100).await },
            move |shell, hits: Vec<outlook_core::MessageSummary>, cx| {
                // the box was cleared (or changed) while the server looked: the answer
                // is for a search that is over, it put the results back after the x
                if shell.search.read(cx).value().trim() != asked {
                    shell.server_search_end(&asked, Ok((hits.len(), 0)));
                    return;
                }
                if let Ok(mut s) = shell.store.lock() {
                    // only hits of folders we know go in the cache
                    let known: Vec<_> = hits
                        .iter()
                        .filter(|m| shell.folders.iter().any(|f| f.id == m.folder_id))
                        .cloned()
                        .collect();
                    let _ = s.upsert_messages(&known);
                }
                let hits = shell.scoped_server_hits(hits);
                let new = hits.iter().filter(|m| !before.contains(&m.id)).count();
                shell.server_search_end(&asked, Ok((hits.len(), new)));
                shell.notice = Some(format!("{} found on the server", hits.len()));
                shell.search_results = Some(hits);
                shell.server_search = true;
            },
            move |shell, e| shell.server_search_end(&failed, Err(e)),
            cx,
        );
    }

    /// A mail in Drafts opens in the compose window again.
    pub fn open_draft(&mut self, id: String, cx: &mut Context<Self>) {
        if self.demo {
            self.open_compose(ComposeKind::New, cx);
            return;
        }
        self.server(
            "Opening the draft",
            move |h| async move { mail::load_draft(&h, &id).await },
            |shell, (draft, dref), cx| {
                shell.open_compose_with(ComposeKind::New, Some((draft, Some(dref))), cx)
            },
            cx,
        );
    }

    /// Ask a name, make the category on the server and put it on the selected mail.
    pub fn new_category(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.ask_text(
            "New category",
            "It is kept for the whole mailbox. The selected mail gets it right away.",
            "Name",
            "Create",
            |s, name, cx| {
                let preset = (s.categories.len() % 25) as u8;
                s.server(
                    "Creating the category",
                    move |h| async move { mail::mailbox::create_category(&h, &name, preset).await },
                    |shell, cat, cx| {
                        let name = cat.name.clone();
                        shell.categories.push(cat);
                        shell.toggle_category(name, cx);
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    /// The colours of the categories. A failure stays in the log: the app works without
    /// them (no colour dots), a red line for it only worries.
    pub fn load_categories(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.handle.clone() else {
            return;
        };
        let task = self
            .rt
            .spawn(async move { mail::mailbox::categories(&h).await });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(cats)) => {
                let _ = this.update(cx, |s, cx| {
                    s.categories = cats;
                    cx.notify();
                });
            }
            Ok(Err(e)) => tracing::warn!("categories not loaded: {e:#}"),
            Err(e) => tracing::warn!("categories task stopped: {e}"),
        })
        .detach();
    }

    /// Sync every few minutes and wake snoozed mail, as long as the session lives.
    pub(crate) fn start_sync_timer(&mut self, cx: &mut Context<Self>) {
        self.sync_timer = Some(cx.spawn(async move |this, cx| {
            let mut beat = crate::auto_sync::Beat::default();
            let mut mem = crate::mem_log::MemBeat::default();
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if mem.tick() {
                    crate::mem_log::log_memory("half hour");
                }
                let alive = this.update(cx, |shell, cx| {
                    shell.wake_snoozed(cx);
                    shell.reply_reminder_tick(cx);
                    // words added to the dictionary go into the settings
                    let learned = crate::spell::take_learned();
                    if !learned.is_empty() {
                        shell.update_settings(
                            move |s| {
                                for w in learned {
                                    if !s.mail.own_words.contains(&w) {
                                        s.mail.own_words.push(w);
                                    }
                                }
                            },
                            cx,
                        );
                    }
                    shell.bell_tick(cx);
                    shell.update_tick(cx);
                    shell.auto_sync_tick(&mut beat, cx);
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// Desktop notification for mail that came in with the last sync.
    pub(crate) fn notify_new_mail(&mut self, since: i64, cx: &mut Context<Self>) {
        let n = self.settings.notifications.clone();
        if (!n.enabled && !n.in_app && !n.invite_popups) || since == 0 {
            return;
        }
        let Some(inbox) = self.inbox_id.clone() else {
            return;
        };
        let new = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.unread_since(&inbox, since, 20).ok())
            .unwrap_or_default();
        let new = self.not_yet_announced(new);
        if self.mail_may_notify(&self.active_id) {
            self.announce_mail(&new, None, cx);
            let me = self.active_id.clone();
            self.invite_popups_for(&new, &me, cx);
        }
    }

    /// Only the mails not told before; they count as told from now on. Kept small: a
    /// mail older than the last few hundred is not new any more anyway.
    pub(crate) fn not_yet_announced(
        &mut self,
        new: Vec<outlook_core::MessageSummary>,
    ) -> Vec<outlook_core::MessageSummary> {
        const KEEP: usize = 500;
        if self.announced.len() > KEEP {
            self.announced.clear();
        }
        new.into_iter().filter(|m| self.announced.insert(m.id.clone())).collect()
    }

    /// Bell, cards and the desktop notification for new mail. `account` is set for mail
    /// of an account that is not the active one, it goes in front of the title.
    pub(crate) fn announce_mail(
        &mut self,
        new: &[outlook_core::MessageSummary],
        account: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let n = self.settings.notifications.clone();
        if new.is_empty() || (!n.enabled && !n.in_app) {
            return;
        }
        self.bell_mail(new, cx);
        // the desktop notification is a setting of its own
        if !n.enabled {
            return;
        }
        // shortly after the last one: that one is replaced with the count of both, so a
        // few syncs (or accounts) after another give one popup, not a pile of them
        let lines: Vec<String> = new
            .iter()
            .map(|m| format!("{}: {}", note_text(&m.from), note_text(&m.subject)))
            .collect();
        let merge = self
            .mail_note
            .as_ref()
            .filter(|m| m.at.elapsed() < NOTE_MERGE)
            .map(|m| (m.id, m.count, m.lines.clone()));
        // the mails of the one it replaces stay behind its buttons
        let mut mails: Vec<(String, String)> = new
            .iter()
            .map(|m| (self.owner_of(&m.id).unwrap_or_else(|| self.active_id.clone()), m.id.clone()))
            .collect();
        if let Some(old) = merge.as_ref().and_then(|(id, ..)| self.note_mails.get(id)) {
            mails.extend(old.mails.iter().cloned());
        }
        let (replace, count, lines) = match merge {
            Some((id, count, old)) => (
                Some(id),
                count + new.len(),
                lines.into_iter().chain(old).take(3).collect::<Vec<_>>(),
            ),
            None => (None, new.len(), lines.into_iter().take(3).collect()),
        };
        let (summary, body) = if !n.show_preview {
            (format!("{count} new mail"), String::new())
        } else if count == 1 {
            (note_text(&new[0].from), note_text(&new[0].subject))
        } else {
            (format!("{count} new mails"), lines.join("\n"))
        };
        // the account only when it is about this one batch
        let summary = match account.filter(|_| replace.is_none()) {
            Some(a) => format!("{a}: {summary}"),
            None => summary,
        };
        // locked: who wrote and about what stays off the desktop
        let (summary, body) = if self.lock.locked {
            ("New mail".to_owned(), String::new())
        } else {
            (summary, body)
        };
        let mut note = notify_rust::Notification::new();
        crate::note_icon::apply(&mut note);
        note.appname(settings::DISPLAY_NAME)
            .summary(&summary)
            .body(&note_body(&body));
        if let Some(id) = replace {
            note.id(id);
        }
        if n.sound {
            note.sound_name(::settings::sound_for_os(&n.sound_name));
        }
        // linux over our own bus code: there the click is checked on who sends it
        #[cfg(target_os = "linux")]
        {
            let list = crate::note_buttons::buttons(count, self.lock.locked);
            // only when we know all the mails it is about
            if !list.is_empty() && mails.len() == count && crate::note_buttons::room_for_buttons() {
                let body = note_body(&body);
                let text = crate::note_bus::NoteText {
                    app: settings::DISPLAY_NAME,
                    summary: &summary,
                    body: &body,
                    replace,
                    sound: n.sound.then_some(n.sound_name.as_str()),
                };
                // over our own bus code, there the click is checked on who sends it
                match crate::note_bus::show(&text, list) {
                    Ok(shown) => {
                        self.mail_note = Some(MailNote {
                            id: shown.id,
                            at: std::time::Instant::now(),
                            count,
                            lines,
                        });
                        let id = shown.id;
                        self.watch_note(id, move || shown.wait(), mails, cx);
                        return;
                    }
                    // then it comes without buttons
                    Err(e) => tracing::debug!("notification with buttons: {e}"),
                }
            }
        }
        // windows and macOS: the buttons through notify-rust, the answer on a thread
        #[cfg(not(target_os = "linux"))]
        {
            let list = crate::note_buttons::buttons(count, self.lock.locked);
            if !list.is_empty() && mails.len() == count && crate::note_buttons::room_for_buttons() {
                if let Some(wait) = crate::note_buttons::show_with_buttons(&mut note, list) {
                    let id = crate::note_buttons::next_note_id();
                    self.watch_note(id, wait, mails, cx);
                    return;
                }
            }
        }
        // a missing notification daemon is no reason to bother the user
        match note.show() {
            Ok(_handle) => {
                // only the freedesktop daemon gives an id to replace later
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    self.mail_note = Some(MailNote {
                        id: _handle.id(),
                        at: std::time::Instant::now(),
                        count,
                        lines,
                    });
                    self.note_mails.remove(&_handle.id());
                }
            }
            Err(e) => tracing::debug!("notification: {e}"),
        }
    }

    /// This notification is closed or answered, a next one must not replace it.
    pub(crate) fn note_gone(&mut self, id: u32) {
        if self.mail_note.as_ref().is_some_and(|n| n.id == id) {
            self.mail_note = None;
        }
    }

    pub fn move_targets(&mut self, target: MoveTarget, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        if self.selection.len() > 1 {
            let n = self.selection.len();
            let (what, yes) = match &target {
                MoveTarget::Archive => ("Archive", "Archive"),
                _ => ("Move", "Move"),
            };
            self.ask(
                format!("{what} {n} messages?"),
                "All selected messages go, not only the one that is open.",
                yes,
                false,
                move |s, cx| s.move_many(target, cx),
                cx,
            );
        } else if matches!(target, MoveTarget::Archive) {
            self.archive_selected(cx);
        } else {
            self.move_selected(target, cx);
        }
    }

    /// Backspace archives, easy by accident: "Archived" with an Undo that moves it back.
    fn archive_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(_)) = (self.selected_folder.clone(), &self.selected_message) else {
            return;
        };
        let account = self.active_id.clone();
        self.remove_selected(
            "Archiving",
            PendingOp::Move(Place::Archive),
            cx,
            move |s, new_ids, cx| s.archived(account, new_ids, folder, 1, cx),
        );
    }

    /// The card after an archive. Without the new ids (the server did not tell) there
    /// is nothing to move back, then it only says what happened.
    fn archived(
        &mut self,
        account: String,
        ids: Vec<String>,
        folder: String,
        n: usize,
        cx: &mut Context<Self>,
    ) {
        let text = if n == 1 {
            "Archived".to_owned()
        } else {
            format!("{n} messages archived")
        };
        let action = (!ids.is_empty()).then_some(crate::undo::UndoAction::Unarchive {
            account,
            ids,
            folder,
        });
        self.offer_undo(text, action, cx);
    }

    fn move_many(&mut self, target: MoveTarget, cx: &mut Context<Self>) {
        if matches!(target, MoveTarget::Archive) {
            self.archive_many(cx);
            return;
        }
        {
            let ids = self.targets();
            self.selection.clear();
            self.local_each(&ids, |s, id| s.remove_message(id));
            self.selected_message = None;
            self.body = None;
            self.refresh_lists(cx);
            // two at a time in one job: all at once makes microsoft throttle (429)
            let place = crate::pending::place_of(&target);
            let changes = ids
                .into_iter()
                .map(|id| Change::new(id, PendingOp::Move(place.clone())))
                .collect();
            self.send_changes("Moving", changes, |_, _, _| {}, cx);
            // the count follows once the server is done with the last one
            if let Some(f) = self.selected_folder.clone() {
                self.recount_later(f, cx);
            }
        }
    }

    pub fn delete_targets(&mut self, permanent: bool, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let n = self.targets().len();
        if n == 0 {
            return;
        }
        // for good can not be undone: always ask, also for one mail
        if !needs_delete_question(n, permanent) {
            self.delete_selected(false, cx);
            return;
        }
        let (title, text) = delete_question(n, permanent);
        self.ask(
            title,
            text,
            if permanent {
                "Delete for good"
            } else {
                "Delete"
            },
            true,
            move |s, cx| {
                if n > 1 {
                    s.delete_many(permanent, cx)
                } else {
                    s.delete_selected(permanent, cx)
                }
            },
            cx,
        );
    }

    fn archive_many(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        let ids = self.targets();
        let n = ids.len();
        let account = self.active_id.clone();
        self.selection.clear();
        self.local_each(&ids, |s, id| s.remove_message(id));
        self.selected_message = None;
        self.body = None;
        self.refresh_lists(cx);
        let back = folder.clone();
        let changes = ids
            .into_iter()
            .map(|id| Change::new(id, PendingOp::Move(Place::Archive)))
            .collect();
        // the ones that did move can still come back, the undo takes those
        self.send_changes(
            "Archiving",
            changes,
            move |s, sent, cx| s.archived(account, sent.moved, back, n, cx),
            cx,
        );
        self.recount_later(folder, cx);
    }

    fn delete_many(&mut self, permanent: bool, cx: &mut Context<Self>) {
        {
            let ids = self.targets();
            self.selection.clear();
            self.local_each(&ids, |s, id| s.remove_message(id));
            self.selected_message = None;
            self.body = None;
            self.refresh_lists(cx);
            // two at a time in one job: all at once makes microsoft throttle (429)
            let changes = ids
                .into_iter()
                .map(|id| Change::new(id, PendingOp::Delete { permanent }))
                .collect();
            self.send_changes("Deleting", changes, |_, _, _| {}, cx);
            // the count follows once the server is done with the last one
            if let Some(f) = self.selected_folder.clone() {
                self.recount_later(f, cx);
            }
        }
    }
}

/// More than one mail, or gone for good: ask first. One mail to Deleted Items not.
fn needs_delete_question(n: usize, permanent: bool) -> bool {
    permanent || n > 1
}

fn delete_question(n: usize, permanent: bool) -> (String, &'static str) {
    match (n, permanent) {
        (1, true) => (
            "Delete this message for good?".into(),
            "It does not go to Deleted Items and can not be brought back.",
        ),
        (_, true) => (
            format!("Delete {n} messages for good?"),
            "They do not go to Deleted Items and can not be brought back.",
        ),
        (_, false) => (format!("Delete {n} messages?"), "They go to Deleted Items."),
    }
}

/// in the mail crate, so the terminal app has the same list
pub(crate) use mail::attachments::is_risky_file;

/// The key of one attachment of one mail in the saved list.
pub(crate) fn saved_key(message_id: &str, attachment_id: &str) -> String {
    format!("{message_id}:{attachment_id}")
}

/// The Save button of an attachment, it shows what happened: saving, then saved with
/// a click that opens the file.
pub(crate) fn save_state(
    shell: &Shell,
    message_id: &str,
    attachment_id: &str,
) -> (Option<PathBuf>, bool) {
    let key = saved_key(message_id, attachment_id);
    (
        shell.saved_files.get(&key).cloned(),
        shell.saving_files.contains(&key),
    )
}

#[cfg(test)]
mod risky_tests {
    use super::is_risky_file;

    #[test]
    fn only_harmless_files_open_with_a_click() {
        for ok in [
            "sessions.csv",
            "Plan.DOCX",
            "photo.jpeg",
            "report.pdf",
            "a.b.txt",
        ] {
            assert!(!is_risky_file(ok), "{ok}");
        }
        for bad in [
            "setup.exe",
            "run.SH",
            "x.js",
            "invoice.pdf.exe",
            "macro.xlsm",
            "noext",
            "a.desktop",
        ] {
            assert!(is_risky_file(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_for_good_always_asks() {
        assert!(needs_delete_question(1, true));
        assert!(needs_delete_question(3, true));
        assert!(needs_delete_question(2, false));
        assert!(!needs_delete_question(1, false));
    }

    #[test]
    fn the_question_says_for_good_and_how_many() {
        assert!(delete_question(1, true).0.contains("this message for good"));
        assert!(delete_question(4, true).0.starts_with("Delete 4"));
        assert_eq!(delete_question(2, false).1, "They go to Deleted Items.");
    }
}

/// a new-mail notification within this time of the last one takes its place
const NOTE_MERGE: std::time::Duration = std::time::Duration::from_secs(180);

/// The last desktop notification of new mail, to replace it in stead of adding one.
/// Only made on linux (the daemon gives the id), elsewhere every one is new.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub(crate) struct MailNote {
    id: u32,
    at: std::time::Instant,
    count: usize,
    lines: Vec<String>,
}
