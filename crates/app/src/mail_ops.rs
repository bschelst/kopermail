// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The actions next to the basic ones: pins, snooze, categories, focused inbox, sweep,
//! mark all read, empty folder, attachments, .eml export, server search, drafts.

mod files;
mod news;
mod moving;
mod bulk;

use lang::tr;
pub(crate) use files::save_state;
pub(crate) use news::{MailNote, turns_text};

use std::path::PathBuf;
use std::time::Duration;

use gpui::Context;
use mail::attachments::AttachmentInfo;
use mail::folders::{BulkAction, BulkReport, Pick};
use mail::{ComposeKind, MoveTarget};
use store::{PendingOp, Place};

use crate::pending::Change;
use crate::row_owner::changes_for;
use crate::state::Shell;

/// snooze presets in the More menu, seconds from now
pub const SNOOZE_HOUR: i64 = 3600;

/// html bigger than this gets its styled lines made in the background
const RICH_IN_BACKGROUND: usize = 100_000;

/// letters of a name or subject in a notification
const MAX_NOTE_TEXT: usize = 200;

impl Shell {
    /// The styled lines of the mail before go, the memory of a big one back to the system.
    pub(crate) fn drop_rich(&mut self) {
        if std::mem::take(&mut self.rich).len() > crate::mem_trim::BIG_LINES {
            crate::mem_trim::soon();
        }
    }

    /// After a body is there: styled lines, the thread and the attachment list.
    pub(crate) fn after_open(&mut self, id: &str, cx: &mut Context<Self>) {
        // the styled lines (find, plain view) of a big mail took a second on the ui
        // thread, those come in the background now
        let html = self.body.as_ref().and_then(|b| b.html.clone());
        self.drop_rich();
        match html {
            Some(h) if h.len() > RICH_IN_BACKGROUND => {
                let big = h.len() > crate::mem_trim::BIG_HTML;
                let mid = id.to_owned();
                let job = cx.background_executor().spawn(async move {
                    let t = std::time::Instant::now();
                    let rich = mail::format::html_to_rich(&h);
                    tracing::info!("rich text of the mail made in {} ms (background)", t.elapsed().as_millis());
                    rich
                });
                cx.spawn(async move |this, cx| {
                    let rich = job.await;
                    // the parsed page behind it is gone now, that was the most of it
                    if big {
                        crate::mem_trim::soon();
                    }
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
        self.open_protected(id, cx);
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
        self.show_open_in_thread();
        // when no conversation shows, the log tells if the cache had one
        tracing::debug!(
            "conversation of the opened mail: {} mails in the cache (id {})",
            self.thread.len(),
            if conv.is_empty() { "empty" } else { "known" }
        );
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
                tr!("Listing attachments"),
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
        self.keys_on_thread = false;
        if !ctrl && !shift {
            self.selection.clear();
            self.open_message(id, cx);
            return;
        }
        // shift takes the open one with the range, when it has a row
        if !shift
            && self.selection.is_empty()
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
                // never the ones of a collapsed group in between, nobody sees those
                let ids: Vec<String> = self
                    .shown_rows()
                    .into_iter()
                    .filter(|i| (a..=b).contains(i))
                    .map(|i| list[i].id.clone())
                    .collect();
                self.selection.extend(ids);
                // one row (the open mail is in a closed group, or it was a click on that
                // one): the actions only look at two or more, so it is a plain click
                if self.selection.len() < 2 {
                    self.selection.clear();
                    self.open_message(id, cx);
                    return;
                }
                self.pick_end = Some(id);
            }
        } else {
            self.toggle_check(id);
        }
    }

    /// The check box of a row: pick or unpick that mail, the open one stays open.
    pub fn toggle_check(&mut self, id: String) {
        self.pick_end = None;
        if !self.selection.remove(&id) {
            self.selection.insert(id);
        }
    }

    /// The box above the list: all shown mails picked, or none.
    pub fn toggle_check_all(&mut self) {
        self.pick_end = None;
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

    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let on = self.picked();
        let pin = !self.lead().is_some_and(|m| m.pinned);
        self.local_each(&on, |s, id| s.set_pinned(id, pin));
        self.refresh_lists(cx);
        self.notice = Some(
            if pin {
                tr!("Pinned (only in this app)")
            } else {
                tr!("Unpinned")
            }
            .into(),
        );
    }

    /// Hidden until `secs` from now, then it comes back unread at the top.
    pub fn snooze(&mut self, secs: i64, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let on = self.picked();
        let until = chrono::Utc::now().timestamp() + secs.max(60);
        self.local_each(&on, |s, id| s.snooze(id, Some(until)));
        self.selection.clear();
        self.selected_message = None;
        self.body = None;
        self.refresh_lists(cx);
        self.notice = Some(tr!("Snoozed (only in this app, keep it running)").into());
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
        let on = self.picked();
        let has = self
            .lead()
            .is_some_and(|m| m.categories.contains(&name));
        let mut changes = Vec::with_capacity(on.len());
        for t in &on {
            let current = self
                .store_for(&t.account)
                .and_then(|s| s.lock().ok()?.message(&t.id).ok().flatten())
                .map(|m| m.categories)
                .unwrap_or_default();
            let mut next: Vec<String> = current.into_iter().filter(|c| c != &name).collect();
            if !has {
                next.push(name.clone());
            }
            let cats = next.clone();
            self.local_each(std::slice::from_ref(t), move |s, id| {
                s.set_categories(id, &cats)
            });
            changes.push((t.account.clone(), Change::new(t.id.clone(), PendingOp::Categories(next))));
        }
        self.keep_local_choice(&on);
        self.send_changes(tr!("Categorizing"), changes, |_, _, _| {}, cx);
        self.refresh_lists(cx);
    }

    /// Move between the Focused and Other tab, optionally for this sender from now on.
    pub fn set_focus_of_selected(&mut self, focused: bool, always: bool, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let on = self.picked();
        let sender = self.lead().map(|m| m.from_address.clone());
        self.local_each(&on, |s, id| s.set_focused(id, focused));
        self.keep_local_choice(&on);
        self.selection.clear();
        self.refresh_lists(cx);
        let changes = changes_for(&on, &PendingOp::Focused(focused));
        self.send_changes(tr!("Moving between Focused and Other"), changes, |_, _, _| {}, cx);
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
                tr!("Always move this sender"),
                move |h| async move { mail::always_focus(&h, &addr, focused).await },
                |_, _, _| {},
                cx,
            );
        }
    }

    pub fn search_server(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        if self.handle.is_none() {
            // imap or pop open: no outlook server here, but with scope All the
            // work accounts in the group are asked still
            if !self.demo {
                // the answer of a search of before does not count anymore, so nor its spinner
                self.server_searching = None;
                self.other_search_start();
                self.search_other_servers(text.trim(), cx);
            }
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Demo: there is no server to search").into());
            return;
        }
        if self.search_server_query(&text, cx) {
            return;
        }
        let asked = text.trim().to_owned();
        let before = self.server_search_start(&asked);
        let ticket = self.server_gen;
        self.search_other_servers(&asked, cx);
        let account = self.active_id.clone();
        let failed = asked.clone();
        let folder = self.server_scope_folder();
        let since = self.removals_so_far();
        self.server_or(
            tr!("Search"),
            move |h| async move {
                crate::search_run::server_search(&h, &text, folder.as_deref()).await
            },
            move |shell, hits: Vec<outlook_core::MessageSummary>, cx| {
                // the box was cleared (or changed) while the server looked: the answer
                // is for a search that is over, it put the results back after the x
                // a answer of a earlier Enter with the same text: the new one comes still
                if shell.server_gen != ticket {
                    return;
                }
                if shell.search.read(cx).value().trim() != asked || shell.active_id != account {
                    shell.server_search_end(&asked, Ok((hits.len(), 0)));
                    return;
                }
                let mut hits = hits;
                let mut gone = Vec::new();
                if let Ok(mut s) = shell.store.lock() {
                    // without what was deleted or moved while the server looked
                    (hits, gone) = crate::search_gone::split_gone(&s, hits, since);
                    // only hits of folders we know go in the cache
                    let known: Vec<_> = hits
                        .iter()
                        .filter(|m| shell.folders.iter().any(|f| f.id == m.folder_id))
                        .cloned()
                        .collect();
                    let _ = s.upsert_messages(&known);
                }
                shell.hits_left_out(&account, gone);
                let hits = shell.scoped_server_hits(hits);
                // only the own rows: the hits of the other servers that came in
                // before are counted in server_more already
                let (found, new) = {
                    let own: Vec<_> =
                        hits.iter().filter(|m| shell.other_owner(&m.id).is_none()).collect();
                    (own.len(), own.iter().filter(|m| !before.contains(&m.id)).count())
                };
                shell.server_search_end(&asked, Ok((found, new)));
                shell.notice = Some(tr!("{found} found on the server", found = found));
                shell.show_results(Some(hits));
                shell.server_search = true;
            },
            move |shell, e| {
                // the newer search with this text says how it went
                if shell.server_gen == ticket {
                    shell.server_search_end(&failed, Err(e));
                }
            },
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
            tr!("Opening the draft"),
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
            tr!("New category"),
            tr!("It is kept for the whole mailbox. The selected mail gets it right away."),
            tr!("Name"),
            tr!("Create"),
            |s, name, cx| {
                let preset = (s.categories.len() % 25) as u8;
                s.server(
                    tr!("Creating the category"),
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
}

/// in the mail crate, so the terminal app has the same list
pub(crate) use mail::attachments::is_risky_file;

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
            // not on the old list of bad types, the reason for the safe list
            "help.chm",
            "start.jnlp",
            "page.html",
            "logo.svg",
            "notes.one",
            "x.settingcontent-ms",
            "trailing.",
        ] {
            assert!(is_risky_file(bad), "{bad}");
        }
    }
}

/// a new-mail notification within this time of the last one takes its place
const NOTE_MERGE: std::time::Duration = std::time::Duration::from_secs(180);
