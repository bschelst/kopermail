// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sessions of the accounts that are not open: start, events and sync.

use lang::tr;
use super::*;

impl Shell {
    /// At start: the extra accounts from the settings run in the background.
    pub fn start_other_accounts(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let data = data_dir(self);
        for e in self.settings.accounts.clone() {
            let dir = account_dir(&data, &e.id);
            let database = dir.join("mail.db");
            let store = match open_cache(self, &database) {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("account cache not opened: {err:#}");
                    continue;
                }
            };
            let mut rt = AccountRt {
                id: e.id.clone(),
                name: e.name.clone(),
                address: e.address.clone(),
                store: Arc::new(Mutex::new(store)),
                handle: None,
                tokens: TokenCache::default(),
                session: SessionState::Idle,
                profile: dir.join("browser-profile"),
                database,
                task: None,
                pump: None,
                syncing: false,
                last_full_tree: None,
                photo: None,
                unread_count: 0,
                kind: e.kind.clone(),
                folders: Vec::new(),
                ranks: Default::default(),
            };
            rt.unread_count = rt.unread();
            rt.refresh_folders(&self.settings.general.folder_labels, &mut self.folder_real);
            self.start_account_session(&mut rt, cx);
            let id = rt.id.clone();
            self.others.push(rt);
            // mails that waited in its cache from before a restart
            self.load_outbox(&id, cx);
            self.load_pending(&id, cx);
            self.load_local_drafts(&id, cx);
            self.refresh_mcp_accounts();
        }
        // a shared mailbox listed before its owner gets the session now
        self.bind_shared_all();
    }

    /// The session of a background account, its events come back with its id.
    pub(crate) fn start_account_session(&mut self, rt: &mut AccountRt, cx: &mut Context<Self>) {
        if self.still_signing_out(&rt.id, cx) || (rt.id == PRIMARY && self.removing_first) {
            return;
        }
        if rt.kind.is_mail_server() {
            self.start_server_session(rt, cx);
            return;
        }
        // a shared mailbox has no browser: it rides on the session of its owner
        if let settings::AccountKind::Shared { owner, address } = &rt.kind {
            if let Some((h, tokens, state)) = self.owner_session(owner, address) {
                rt.handle = Some(h);
                rt.tokens = tokens;
                rt.session = state;
            }
            return;
        }
        // a new account (no address yet) has no sign-in at all: the browser shows at
        // once, hidden first and visible later did not work for a second browser
        let fresh = rt.address.is_empty();
        if fresh {
            tracing::info!("account {}: sign-in window opens now", rt.id);
        }
        let cfg = SessionConfig {
            browser: self.settings.general.browser.clone(),
            profile_dir: rt.profile.clone(),
            headless: self.settings.general.headless && !fresh,
            account_hint: Some(rt.address.clone()).filter(|a| !a.is_empty()),
            account_name: self
                .custom_label(&rt.id)
                .or_else(|| Some(rt.name.clone()))
                .filter(|n| !n.is_empty()),
            // a personal microsoft account lives on outlook.live.com, also when it was
            // added as a work account (the address tells it)
            start_url: (rt.kind == settings::AccountKind::Personal
                || session::is_personal_address(&rt.address))
            .then(|| session::PERSONAL_START_URL.to_owned()),
            sign_in_window: fresh,
            label: rt.id.clone(),
            gateway: crate::gateway::target_for(
                &self.settings.general,
                &rt.id,
                &self.account_name(&rt.id),
            ),
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let tokens = rt.tokens.clone();
        let (handle, commands) = session::handle();
        rt.handle = Some(handle);
        rt.task = Some(self.rt.spawn(async move {
            if let Err(e) = session::run(cfg, tokens, tx, commands).await {
                tracing::warn!("account session ended: {e:#}");
            }
        }));
        let id = rt.id.clone();
        rt.pump = Some(cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let alive = this.update(cx, |shell, cx| {
                    shell.account_event(&id, ev, cx);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// An event of some account's session: the active one goes the usual way.
    pub fn account_event(&mut self, id: &str, ev: SessionEvent, cx: &mut Context<Self>) {
        // only a new state matters for them, the many endpoint events not
        let state_changed = matches!(ev, SessionEvent::State(_));
        self.on_account_event(id, ev, cx);
        if state_changed {
            self.bind_shared_of_owner(cx);
        }
        // the terminal version sees the new state (signed in, a new session) at once
        self.publish_link();
    }

    fn bind_shared_of_owner(&mut self, cx: &mut Context<Self>) {
        // its shared mailboxes follow the owner (signed in, new handle). This was only in
        // the pump of a background account, the session that started as the open one
        // has its own pump: after a switch to a shared mailbox of it, that mailbox kept
        // "Opening the sign-in window" while the owner was connected long ago
        self.repair_shared_owners(cx);
        self.bind_shared_all();
    }

    fn on_account_event(&mut self, id: &str, ev: SessionEvent, cx: &mut Context<Self>) {
        if id == self.active_id {
            self.on_session_event_pub(ev, cx);
            return;
        }
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        if let SessionEvent::WindowStays { minimized } = ev {
            self.tell_window_stays(id, minimized);
            return;
        }
        if let SessionEvent::State(s) = ev {
            let ready = matches!(s, SessionState::Ready { .. });
            self.others[i].session = s;
            if ready {
                self.sign_in_hidden.remove(id);
                self.sync_other(i, cx);
                // what waited for this account goes now, also when it is not the open one
                self.flush_outbox_for(id, cx);
                self.replay_pending(id, cx);
                self.upload_local_drafts_for(id, cx);
            }
        }
    }

    /// Background sync of an account that is not active, then its name and address.
    pub(crate) fn sync_other(&mut self, i: usize, cx: &mut Context<Self>) {
        let ahead = self.fetches_ahead(&self.others[i].id);
        let life = self.first_life;
        let o = &mut self.others[i];
        let (Some(h), false) = (o.handle.clone(), o.syncing) else {
            return;
        };
        o.syncing = true;
        // each sync did the whole tree here, with 1500 folders that is a lot of requests
        let full_tree = crate::sync::tree_due(o.last_full_tree, ahead);
        if full_tree {
            o.last_full_tree = Some(std::time::Instant::now());
        }
        let limits = mail::SyncLimits {
            full_tree,
            ..if ahead { mail::SyncLimits::default() } else { mail::SyncLimits::only_opened() }
        };
        // newest mail before the sync: what comes after is new
        let inbox = o.inbox();
        let since = inbox
            .as_ref()
            .and_then(|f| o.store.lock().ok().and_then(|s| s.newest(f).ok()))
            .unwrap_or(0);
        let store = o.store.clone();
        let id = o.id.clone();
        // a new account has no name yet: ask it at once, the label said "New account
        // (signing in)" until the whole first sync was done, minutes for a big mailbox
        let nameless = o.name.is_empty() && o.address.is_empty();
        let quick = nameless.then(|| {
            let h = h.clone();
            self.rt.spawn(async move { mail::me(&h).await.ok() })
        });
        let job = self.rt.spawn(async move {
            let who = mail::me(&h).await.ok();
            let report = mail::sync(&h, &store, limits).await;
            (who, report)
        });
        if let Some(quick) = quick {
            let id = id.clone();
            cx.spawn(async move |this, cx| {
                let Ok(Some((name, addr))) = quick.await else {
                    return;
                };
                let _ = this.update(cx, |s, cx| {
                    if s.first_life != life && id == PRIMARY {
                        return;
                    }
                    if let Some(o) = s.others.iter_mut().find(|o| o.id == id)
                        && o.name.is_empty()
                        && o.address.is_empty()
                    {
                        o.name = name;
                        o.address = addr.to_ascii_lowercase();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            let Ok((who, report)) = job.await else {
                let _ = this.update(cx, |s, cx| {
                    if s.active_id == id {
                        s.sync = SyncStatus::Failed(tr!("sync crashed").into());
                    }
                    s.end_background_sync(&id, since, false, false, cx);
                });
                return;
            };
            let _ = this.update(cx, |s, cx| {
                // removed while it was syncing: no name, no news of it any more
                if s.first_life != life && id == PRIMARY {
                    if let Some(o) = s.others.iter_mut().find(|o| o.id == id) {
                        o.syncing = false;
                    }
                    return;
                }
                if let Some(o) = s.others.iter_mut().find(|o| o.id == id) {
                    if let Some((name, addr)) = who {
                        o.name = name.clone();
                        o.address = addr.to_ascii_lowercase();
                        let (n, a) = (name, o.address.clone());
                        let id2 = id.clone();
                        s.update_settings(
                            move |st| {
                                if let Some(e) = st.accounts.iter_mut().find(|e| e.id == id2) {
                                    // an outlook.com address added as a work account:
                                    // from now on it starts on outlook.live.com
                                    if e.kind == settings::AccountKind::Microsoft
                                        && session::is_personal_address(&a)
                                    {
                                        e.kind = settings::AccountKind::Personal;
                                    }
                                    e.name = n;
                                    e.address = a;
                                }
                            },
                            cx,
                        );
                    }
                }
                // opened while it was syncing: the status on screen is the one of this sync
                if s.active_id == id {
                    s.sync = match &report {
                        Ok(r) => SyncStatus::Done(tr!("{folders} folders checked", folders = r.folders)),
                        Err(e) => SyncStatus::Failed(format!("{e:#}")),
                    };
                }
                if let Err(e) = &report {
                    tracing::warn!("background account sync: {e:#}");
                    s.explain_shared_error(&id, &format!("{e:#}"));
                }
                let clean = matches!(&report, Ok(r) if r.failed_folders == 0);
                s.end_background_sync(&id, since, report.is_ok(), clean, cx);
            });
        })
        .detach();
    }

    /// The end of a sync that did not start or not end as the open account. `done`: it
    /// went well, `clean`: also for every folder.
    pub(crate) fn end_background_sync(
        &mut self,
        id: &str,
        since: i64,
        done: bool,
        clean: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(o) = self.others.iter_mut().find(|o| o.id == id) {
            o.syncing = false;
            o.unread_count = o.unread();
            o.refresh_folders(&self.settings.general.folder_labels, &mut self.folder_real);
        }
        let open = self.active_id == id;
        if open || self.selected_folder.as_deref() == Some(ALL_INBOXES) {
            self.reload_from_store();
        }
        if done {
            // reply reminders due before now may be judged, only when no folder failed
            if clean {
                self.synced_this_run.insert(id.to_owned(), chrono::Utc::now().timestamp());
            }
            self.after_local_sync(id, cx);
            if open {
                self.notify_new_mail(since, cx);
            } else {
                self.announce_other(id, since, cx);
            }
            self.fill_offline_folders(id, cx);
        }
        // a push ping that came during the sync
        self.push_followup(id, cx);
        cx.notify();
    }

    /// New mail of a background account into the bell and notifications.
    pub(crate) fn announce_other(&mut self, id: &str, since: i64, cx: &mut Context<Self>) {
        if since == 0 {
            return; // first sync: everything is "new", no flood of cards
        }
        let Some(o) = self.others.iter().find(|o| o.id == id) else {
            return;
        };
        let Some(inbox) = o.inbox() else {
            return;
        };
        let new = o
            .store
            .lock()
            .ok()
            .and_then(|s| s.unread_since(&inbox, since, 20).ok())
            .unwrap_or_default();
        for m in &new {
            self.news_owner.insert(m.id.clone(), id.to_owned());
        }
        let label = o.label();
        let new = self.not_yet_announced(id, new);
        // muted (or a quiet group): the mail is there, but no notification, card or sound
        if !self.mail_may_notify(id) {
            return;
        }
        self.announce_mail(&new, Some(&label), cx);
        self.invite_popups_for(&new, id, cx);
    }
}
