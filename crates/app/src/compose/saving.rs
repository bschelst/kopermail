// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Keep, send, throw away and close a new mail.

use lang::tr;
use super::*;

impl ComposeView {
    pub(crate) fn draft(&self, cx: &gpui::App) -> Draft {
        let read = |e: &Entity<InputState>| e.read(cx).value().to_string();
        // with what is typed but no token yet, somebody typed in again is not taken off
        let now = recips::Recipients {
            to: split_addresses(&self.field_text(AddressField::To, cx)),
            cc: split_addresses(&self.field_text(AddressField::Cc, cx)),
            bcc: split_addresses(&self.field_text(AddressField::Bcc, cx)),
        };
        Draft {
            to: now.to.clone(),
            cc: now.cc.clone(),
            bcc: now.bcc.clone(),
            reply_to: split_addresses(&read(&self.reply_to)),
            subject: read(&self.subject),
            body: if self.html {
                self.editor.read(cx).html()
            } else {
                self.editor.read(cx).text()
            },
            html: self.html,
            importance: self.importance,
            sensitivity: self.sensitivity,
            read_receipt: self.read_receipt,
            delivery_receipt: self.delivery_receipt,
            categories: self.categories.clone(),
            send_at: self.send_at,
            remind_at: self.remind.at,
            pgp: self.pgp,
            smime: self.smime.and_then(|m| m.some()),
            // the outbox gives a new mark when it goes out, this mail was not sent yet
            outbox_id: None,
            maybe_sent: self.maybe_sent.clone(),
            leaving: self.leaving.clone(),
            sealed_quote: self.sealed_quote,
            // with other addresses the account itself is written out too: a draft saved
            // with an alias before goes back to the account then, the server and the
            // imap draft keep a From that is left out
            from: self.from.clone().or_else(|| {
                (!self.senders.is_empty() && !self.from_label.is_empty())
                    .then(|| self.from_label.clone())
            }),
            // a picture deleted from the text is no attachment anymore, a inline part that
            // is no picture goes as plain file (it was dropped before without a word)
            attachments: {
                let used = self.editor.read(cx).picture_ids();
                self.attachments
                    .iter()
                    .cloned()
                    .filter_map(|a| pictures::kept_or_file(a, |id| used.iter().any(|u| u == id)))
                    .collect()
            },
            links: self.links.clone(),
            own_quote: self.own_quote,
            // the sender himself was taken off: then the reply-to goes too, the user picks
            // who gets it
            exact_recipients: self.exact_recipients || recips::sender_off(self.reply_sender.as_ref(), &self.reply_put, &now),
            // someone was taken off: the server may not fill that one in again. The rest of
            // its list counts, only the server knows the reply-to
            recipients_off: {
                let mut off = recips::taken_off(&self.recipients_off, &now);
                off.extend(recips::taken_off(&self.reply_put, &now));
                off
            },
            // the one place: every copy of this mail (outbox, local draft, quit, a
            // reopen) knows the files of the original are still coming. A server draft
            // can not hold it, there it falls off by itself
            originals: if self.originals_pending() {
                self.originals_need.clone()
            } else {
                None
            },
            // a local draft or the outbox keeps them: opened again, Send still asks
            missing_files: self.originals_missing.iter().map(orig_plan::Missing::note).collect(),
            missing_ok: self.missing_ok,
            item_copies: self.item_copies.clone(),
            file_copies: self.file_copies.clone(),
            taken_off: self.taken_off.clone(),
            item_keys_old: false,
            item_keys_kept_test: false,
        }
    }

    /// The mail as it goes out: pictures with a border, shadow or frame get it drawn in
    /// their pixels, many mail programs skip that css. The originals stay in
    /// `self.attachments`, so a change later starts from them. A saved draft keeps the
    /// originals with the format in the html, it opens again as it was.
    /// The drawing is heavy with big photos, so it runs in the background. Gives the
    /// draft and how many pictures went without their effect.
    pub(super) fn sent_draft(&self, d: Draft, cx: &gpui::App) -> Task<(Draft, usize)> {
        if !d.html {
            return Task::ready((d, 0));
        }
        let (doc, pictures, avail) = self.editor.read(cx).bake_input();
        let sigs = self.signatures.clone();
        cx.background_executor().spawn(async move {
            let baked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::editor::bake_doc(&doc, &pictures, avail)
            }));
            let (d, failed) = match baked {
                Ok(b) => {
                    let failed = b.failed;
                    (with_baked(d, b), failed)
                }
                Err(_) => {
                    // the mail is not lost: as it is in the editor, the format as css
                    tracing::warn!("drawing the picture effects crashed, sending without");
                    (d, 1)
                }
            };
            // the drawn outlook signature goes out as its real html
            let (body, attachments) = sig_exact::expand(d.body, d.attachments, &sigs);
            (Draft { body, attachments, ..d }, failed)
        })
    }

    /// Quick checks so a typo shows here and not as a failed send later.
    pub(super) fn check(&self, d: &Draft) -> Result<(), String> {
        for (field, list) in [
            (tr!("To"), &d.to),
            (tr!("Cc"), &d.cc),
            (tr!("Bcc"), &d.bcc),
            (tr!("Reply to"), &d.reply_to),
        ] {
            if let Some(bad) = list.iter().find(|a| mail::bare_address(a).is_none()) {
                return Err(tr!("Not a mail address in {field}: {bad}", field = field, bad = bad));
            }
        }
        let nobody = d.to.is_empty() && d.cc.is_empty() && d.bcc.is_empty();
        match self.kind {
            ComposeKind::New if nobody => return Err(tr!("Add at least one recipient").into()),
            ComposeKind::Forward(_) if d.to.is_empty() => {
                return Err(tr!("A forward needs at least one To recipient").into());
            }
            _ => {}
        }
        if let Some(at) = d.send_at
            && at <= chrono::Utc::now().timestamp() + 60
        {
            return Err(tr!("The send time is in the past").into());
        }
        Ok(())
    }

    pub(super) fn start_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        self._autosave = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSAVE_EVERY).await;
                let go = this.update_in(cx, |v, window, cx| {
                    let d = v.draft(cx);
                    let empty = v.nothing_written(&d, cx);
                    let changed = v.saved_print != Some(fingerprint(&d));
                    // only here on this computer: try the server again when it is there
                    // (one that stays here: only to get the old draft off it)
                    let again = v.local_row.is_some() && (!stays_here(&d) || !d.leaving.is_empty());
                    let to_server = again && {
                        v.refresh_handle(cx);
                        v.handle.is_some()
                    };
                    if !v.busy && !empty && (changed || to_server) {
                        v.save(false, window, cx);
                    }
                });
                if go.is_err() {
                    return;
                }
            }
        }));
    }

    /// Save to Drafts. `close` shuts the window after a good save.
    /// Gone after send, discard or close: the tab in the main window, or the window.
    pub(crate) fn close_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.embedded {
            window.remove_window();
            return;
        }
        self.close_tab(cx);
    }

    /// The tab in the main window goes.
    pub(super) fn close_tab(&mut self, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        if let Some(shell) = self.shell.upgrade() {
            // later, never while the main window is in an update of its own
            cx.defer(move |cx| shell.update(cx, |s, cx| s.close_compose_tab(id, cx)));
        }
    }

    /// An untouched new mail. Its body can still have html without a letter in it, that one
    /// was kept as a empty draft. A draft that is saved already is never untouched: made
    /// empty it has to be saved empty.
    pub(super) fn nothing_written(&self, d: &Draft, cx: &gpui::App) -> bool {
        if self.dref.is_some() || self.local_row.is_some() {
            return false;
        }
        let editor = self.editor.read(cx);
        let no_body = d.body.trim().is_empty()
            || (matches!(self.kind, ComposeKind::New)
                && editor.text().trim().is_empty()
                && editor.picture_ids().is_empty()
                // a table without text in it is work too
                && !d.body.to_ascii_lowercase().contains("<table"));
        no_body
            && d.subject.trim().is_empty()
            && d.to.is_empty()
            // the automatic copies are not typed by the user
            && d.cc.iter().chain(&d.bcc).all(|a| auto_copies::is_auto(a, &self.auto_keys))
            && d.reply_to.is_empty()
            && d.attachments.is_empty()
            && d.links.is_empty()
    }

    /// The x on its tab: save what was typed, then close. Nothing to save: close.
    pub(crate) fn close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.merge_keeps_open(cx) {
            return;
        }
        // opened offline and signed in after: the old handle said "not signed in"
        self.refresh_handle(cx);
        let d = self.draft(cx);
        let saved = self.saved_print == Some(fingerprint(&d));
        let empty = self.nothing_written(&d, cx);
        // demo saves nothing by design, the status line says so already
        if self.sending {
            // the pictures are still drawn for a send, ask if that one stops
            self.ask_stop_send(window, cx);
        } else if self.demo || saved || empty {
            self.close_view(window, cx);
        } else if self.busy {
            // a autosave is running, close when that one is done
            self.close_after_save = true;
        } else {
            self.close_keeping_here(window, cx);
        }
    }

    /// Close at once: the draft is kept on this computer and goes to Drafts in the
    /// background. Before the window stayed open until the server answered, on a slow
    /// session that was up to a minute. Keeping here fails: the old way, save then close
    fn close_keeping_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.keep_local(cx) {
            tracing::warn!("draft not kept here on close ({e}), saving to the server first");
            self.save(true, window, cx);
            return;
        }
        tracing::info!("draft kept on this computer on close, it goes to Drafts in the background");
        self.close_view(window, cx);
        let (shell, account) = (self.shell.clone(), self.account.clone());
        let Some(row) = self.local_row else {
            return;
        };
        // later, never inside a update of the shell. The row is marked closed there
        // first: a separate window can still live a moment and then it was skipped
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.local_draft_closed(&account, row, cx));
        });
    }

    pub(super) fn save(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.sending {
            return;
        }
        self.refresh_handle(cx);
        if self.demo {
            self.status = Some(tr!("Demo mode: drafts are not saved").into());
            cx.notify();
            return;
        }
        if stays_here(&self.draft(cx)) {
            match self.keep_here(cx) {
                Ok(()) if close => self.close_view(window, cx),
                Ok(()) => {}
                Err(e) => {
                    self.error = Some(tr!("Not saved on this computer: {e}", e = e));
                    if close {
                        self.ask_close_unsaved(tr!("Not saved on this computer: {e}", e = e), window, cx);
                    }
                }
            }
            cx.notify();
            return;
        }
        let Some(handle) = self.handle.clone() else {
            // no session: kept on this computer, it goes to Drafts later
            self.save_failed(tr!("not signed in").into(), close, window, cx);
            return;
        };
        let draft = self.draft(cx);
        // the print of what is on screen, so a later change is still seen
        let print = fingerprint(&draft);
        let draft = draft.for_saving();
        let (kind, dref) = (self.kind.clone(), self.dref.clone());
        self.busy = true;
        self.saving = true;
        self.status = Some(tr!("Saving...").into());
        let task = self.rt.spawn(async move {
            // a session that does not answer may not keep the save (and Send) blocked
            match tokio::time::timeout(SAVE_TIMEOUT, mail::save(&handle, &kind, &draft, dref)).await
            {
                Ok(r) => r,
                Err(_) => Err(anyhow::anyhow!("the server did not answer in time")),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match task.await {
                Ok(r) => r.map_err(|e| format!("{e:#}")),
                Err(e) => Err(format!("crashed: {e}")),
            };
            let _ = this.update_in(cx, |v, window, cx| {
                v.saving = false;
                if v.sending {
                    // Send came during this save: only its draft counts, the send goes on
                    if let Ok(r) = outcome {
                        v.dref = Some(r);
                        v.drop_local_row(cx);
                    }
                    // the send was waiting on this save, now it can go
                    if let Some((draft, failed)) = v.baked.take() {
                        v.busy = false;
                        v.sending = false;
                        v.status = None;
                        v.queue_baked(draft, failed, window, cx);
                    }
                    return;
                }
                v.busy = false;
                match outcome {
                    Ok(r) => {
                        v.dref = Some(r);
                        v.saved_print = Some(print);
                        v.drop_local_row(cx);
                        v.status = Some(tr!(
                            "Saved to Drafts {now}", now = chrono::Local::now().format("%H:%M")));
                        v.error = None;
                        if v.discard_after_save {
                            // Discard was clicked during the save: the new draft goes too
                            v.discard_after_save = false;
                            v.discard_confirmed(Some(window), cx);
                            return;
                        }
                        if std::mem::take(&mut v.close_after_save) {
                            // the x came during this save, check again (maybe save once more)
                            v.close_request(window, cx);
                            cx.notify();
                            return;
                        }
                        // drafts of when Encrypt was on
                        v.retract(cx);
                        if v.draft(cx).encrypts() {
                            // Encrypt went on during this save, the server has the text now
                            v.encrypt_changed(cx);
                            cx.notify();
                            return;
                        }
                        // typed on during the save: keep the window, that text is not saved yet
                        let changed = fingerprint(&v.draft(cx)) != print;
                        if close && !changed && !v.merge_keeps_open(cx) {
                            v.close_view(window, cx);
                        } else if close && changed {
                            v.status =
                                Some(tr!("Saved, but you changed it meanwhile, save again").into());
                        }
                    }
                    Err(e) => {
                        if v.discard_after_save {
                            // Discard came during a save that failed: nothing to keep
                            v.discard_after_save = false;
                            v.discard_confirmed(Some(window), cx);
                            return;
                        }
                        let closing = std::mem::take(&mut v.close_after_save) || close;
                        v.save_failed(e, closing, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.merging() {
            self.merge_ask(cx);
            return;
        }
        // a save that runs does not hold Send: the outbox sends it, with the draft of
        // the save when that one is back before the pictures are done
        if self.sending || self.send_waits_for_uploads(false, cx) {
            return;
        }
        self.refresh_handle(cx);
        let draft = self.draft(cx);
        if let Err(e) = self.check(&draft) {
            self.error = Some(e);
            cx.notify();
            return;
        }
        // no subject or a forgotten file: ask first, the bar under Send has Send anyway
        let own_text = self.editor.read(cx).text();
        // a forward has the files of the original with it
        let has_files = !draft.attachments.is_empty()
            || !draft.links.is_empty()
            || self.dref.as_ref().is_some_and(|r| !r.uploaded.is_empty())
            || matches!(self.started_as(), ComposeKind::Forward(_));
        if self.smime_missing_before_send(&draft, cx) {
            return;
        }
        let mut warn = checks::send_warnings(&draft.subject, &own_text, has_files);
        warn.extend(checks::seal_warnings(&draft));
        if !warn.is_empty() {
            self.send_warn = Some(warn);
            cx.notify();
            return;
        }
        self.send_now(window, cx);
    }

    /// Send without the questions, after Send anyway.
    pub(crate) fn send_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a list was picked after the question of a normal Send: that one has its own
        if self.merging() {
            self.send_warn = None;
            self.merge_ask(cx);
            return;
        }
        // Send anyway comes here direct: also that one waits for files still coming
        self.originals_to_outbox = false;
        if self.sending || self.send_waits_for_uploads(true, cx) {
            return;
        }
        let to_outbox =
            std::mem::take(&mut self.originals_to_outbox) && self.originals_pending();
        // files of the original that can not go: never without a yes of the user. Also
        // a second Send comes here, before that one went without them. Also when the
        // outbox gets the rest: it leaves out only the ones said yes to here
        if orig_plan::must_ask(&self.originals_missing, self.missing_ok) {
            tracing::info!("send: {} file(s) of the original missing, asking first", self.originals_missing.len());
            self.send_warn = None;
            self.missing_ask = true;
            cx.notify();
            return;
        }
        self.send_warn = None;
        // a drawing left on the canvas goes along, also without "Insert drawing"
        self.draw_flush(cx);
        let mut draft = self.draft(cx);
        // the files of the original still coming: the outbox gets them and the window
        // closes now. Not for a sealed mail or "Send anyway": that one goes without
        if to_outbox && draft.originals.is_some() {
            tracing::info!("send: the files of the original are not in yet, the outbox gets them");
        } else {
            draft.originals = None;
        }
        // a picture that went missing on the way out is easy to see in the log then
        tracing::info!(
            "send: {} files kept of {}, {} pictures in the text",
            draft.attachments.len(),
            self.attachments.len(),
            self.editor.read(cx).picture_ids().len()
        );
        if let Err(e) = self.check(&draft) {
            self.error = Some(e);
            cx.notify();
            return;
        }
        // the To line is final now: keep the language for that person
        self.remember_spell_lang(cx);
        // busy while the pictures are drawn: a second click does nothing
        self.busy = true;
        self.sending = true;
        self.send_gen += 1;
        let gen_now = self.send_gen;
        self.status = Some(tr!("Sending...").into());
        cx.notify();
        let bake = self.sent_draft(draft, cx);
        cx.spawn_in(window, async move |this, cx| {
            let (draft, failed) = bake.await;
            let _ = this.update_in(cx, |v, window, cx| {
                if v.send_gen != gen_now || !v.sending {
                    // stopped with the x meanwhile, this one does not go
                    return;
                }
                if v.saving {
                    // a autosave is still on the way, wait for its draft
                    v.baked = Some((draft, failed));
                    return;
                }
                v.busy = false;
                v.sending = false;
                v.status = None;
                if std::mem::take(&mut v.discard_after_save) {
                    // Discard came during the drawing: that wins, nothing goes out
                    v.discard_confirmed(Some(window), cx);
                    return;
                }
                v.queue_baked(draft, failed, window, cx);
            });
        })
        .detach();
    }

    fn queue_baked(
        &mut self,
        draft: Draft,
        failed: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.waits_for_account(cx) {
            return;
        }
        if failed > 0 {
            let _ = self.shell.update(cx, |s, cx| {
                s.notice = Some(no_effect_note(failed, true));
                cx.notify();
            });
        }
        let (kind, dref) = (self.kind.clone(), self.dref.clone());
        // it goes out through the account it was written from, not the open one
        let account = self.account.clone();
        let _ = self.shell.update(cx, |s, cx| {
            s.queue_send(account, kind, draft, dref, cx);
            cx.notify();
        });
        // it is in the outbox now, the local copy may not go to Drafts after
        self.drop_local_row(cx);
        self._autosave = None;
        self.close_view(window, cx);
    }

    /// The mail goes to an other account, with its copy on this computer. The old copy
    /// only goes when the new one is there.
    pub(super) fn move_to_account(&mut self, next: String, cx: &mut Context<Self>) -> Result<(), String> {
        let old = std::mem::replace(&mut self.account, next);
        let old_row = self.local_row.take();
        // a draft on the server is in the old mailbox, the new one does not know it
        let old_dref = self.dref.take();
        let kept = self.keep_local(cx);
        let new = std::mem::replace(&mut self.account, old);
        if kept.is_err() {
            self.local_row = old_row;
            self.dref = old_dref;
            return kept;
        }
        let new_row = std::mem::replace(&mut self.local_row, old_row);
        self.drop_local_row(cx);
        self.account = new;
        self.local_row = new_row;
        self.refresh_handle(cx);
        self.take_from_choices(cx);
        kept
    }

    /// The From addresses of the account it goes from now.
    pub(super) fn take_from_choices(&mut self, cx: &gpui::App) {
        if let Some(shell) = self.shell.upgrade() {
            (self.from_label, self.senders) = shell.read(cx).from_choices(&self.account);
        }
        self.from = super::from_part::known_sender(&self.senders, self.from.as_deref());
    }

    /// No account to send it from: the mail stays open, and saved on this computer.
    pub(super) fn waits_for_account(&mut self, cx: &mut Context<Self>) -> bool {
        let account = self.account.clone();
        let Ok(Some((why, next))) = self.shell.update(cx, |s, cx| s.sender_missing(&account, cx))
        else {
            return false;
        };
        self.busy = false;
        self.sending = false;
        // files that are only in the draft of the old mailbox can not come along
        let left = match (&next, &self.dref) {
            (Some(_), Some(r)) => super::switch_account::left_behind(&self.draft(cx), r),
            _ => Vec::new(),
        };
        let kept = match next {
            Some(next) => self.move_to_account(next, cx),
            None => self.keep_local(cx),
        };
        self.error = Some(match kept {
            Ok(()) if !left.is_empty() => {
                tr!("{why}. Attach these files again, they were in the old account: {names}", why = why, names = left.join(", "))
            }
            Ok(()) => why.to_owned(),
            Err(e) => tr!("{why}. It is not saved on this computer: {e}", why = why, e = e),
        });
        cx.notify();
        true
    }

    /// Ask first: the dialog of the main window for a tab there, the own prompt of the
    /// window for a mail in a window of its own.
    pub(super) fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = tr!("Discard this mail?");
        // signed in or out since this mail was opened
        self.refresh_handle(cx);
        let on_server = match (self.dref.is_some(), self.draft(cx).encrypts()) {
            (true, false) => OnServer::Draft,
            (true, true) => OnServer::Readable,
            _ if !self.leaving.is_empty() => OnServer::Readable,
            (false, false) if self.busy && !self.sending => OnServer::Saving,
            _ => OnServer::Nothing,
        };
        let text = discard_text(on_server, self.handle.is_some() || self.demo);
        let me = cx.entity().downgrade();
        if self.embedded {
            if let Some(shell) = self.shell.upgrade() {
                shell.update(cx, |s, cx| {
                    s.ask(
                        title,
                        text,
                        tr!("Discard"),
                        true,
                        move |_, cx| {
                            let _ = me.update(cx, |v, cx| v.discard_confirmed(None, cx));
                        },
                        cx,
                    )
                });
            }
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            title,
            Some(text),
            &[tr!("Discard"), tr!("Cancel")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update_in(cx, |v, window, cx| v.discard_confirmed(Some(window), cx));
            }
        })
        .detach();
    }

    /// After the yes. `window` is None from the dialog of the main window (a tab).
    fn discard_confirmed(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.discard_armed = true;
        if self.sending {
            // a send that still draws its pictures stops, the discard wins
            self.stop_send();
        }
        if self.busy {
            // a save is running, without its result the server draft would stay
            self.discard_after_save = true;
            self.status = Some(tr!("Discarding after the save...").into());
            cx.notify();
            return;
        }
        self._autosave = None;
        // readable ones of a encrypted mail: the shell keeps on trying, this view is gone
        let mut leaving = std::mem::take(&mut self.leaving);
        let mut dref = self.dref.clone();
        if self.draft(cx).encrypts()
            && let Some(r) = dref.take()
        {
            // the mail it was opened from is readable too
            leaving.extend(r.ids());
        }
        if !leaving.is_empty() {
            let (account, shell) = (self.account.clone(), self.shell.clone());
            // later, like drop_local_row, and before it: the row knows them till then
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| s.erase_leaving(&account, leaving, cx));
            });
        }
        self.drop_local_row(cx);
        if let (Some(r), true, false) = (dref, self.handle.is_some(), self.demo) {
            let (account, shell) = (self.account.clone(), self.shell.clone());
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| s.discard_server_draft(&account, r.ids(), cx));
            });
        }
        match window {
            Some(window) => self.close_view(window, cx),
            None => self.close_tab(cx),
        }
    }
}

/// What the server has of a mail that is thrown away.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnServer {
    Nothing,
    Draft,
    /// the first save is on its way
    Saving,
    /// a readable one of a mail that is encrypted now
    Readable,
}

/// What Discard does. A draft that is on the server goes to Deleted Items there, only what
/// was typed after the last save is really gone.
fn discard_text(on_server: OnServer, signed_in: bool) -> &'static str {
    match (on_server, signed_in) {
        (OnServer::Draft, false) => {
            tr!("You are not signed in, so the saved draft stays in Drafts on the server. What you typed after the last save is lost.")
        }
        (OnServer::Draft, true) => {
            tr!("The saved draft goes to Deleted Items. What you typed after the last save is lost.")
        }
        (OnServer::Saving, true) => {
            tr!("This mail is being saved to Drafts now. That copy goes to Deleted Items, what you typed after it is lost. When the save does not work everything is lost.")
        }
        (OnServer::Readable, true) => {
            tr!("What you wrote is thrown away, and the copy without encryption is deleted from the server. This can not be undone.")
        }
        (OnServer::Readable, false) => {
            tr!("What you wrote is thrown away. The copy without encryption on the server is deleted when you are signed in again. This can not be undone.")
        }
        (OnServer::Nothing | OnServer::Saving, _) => tr!("What you wrote is thrown away. This can not be undone."),
    }
}

#[cfg(test)]
mod tests {
    use super::{OnServer, discard_text};

    #[test]
    fn discard_only_says_gone_for_good_when_it_is() {
        assert!(discard_text(OnServer::Draft, true).contains("Deleted Items"));
        // nobody can move it there without a session
        assert!(discard_text(OnServer::Draft, false).contains("stays in Drafts"));
        assert!(discard_text(OnServer::Nothing, false).contains("can not be undone"));
        assert!(discard_text(OnServer::Saving, true).contains("Deleted Items"));
        assert!(!discard_text(OnServer::Saving, false).contains("Deleted Items"));
        for signed_in in [true, false] {
            let t = discard_text(OnServer::Readable, signed_in);
            assert!(t.contains("server") && t.contains("can not be undone"));
        }
    }
}
