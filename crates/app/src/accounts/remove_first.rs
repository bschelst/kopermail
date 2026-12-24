// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Remove the first account. Its cache file is in the data folder itself, next to the
//! other accounts, so it is made empty in stead of deleted. After it the app is like the
//! first account was never used: hidden when there are others, else the welcome popup.
//!
//! The files go when nothing uses them any more. A marker file in the data folder says
//! that it is not finished: a quit half way is finished at the next start.

use super::*;

/// the longest wait for syncs that still write in the old cache
const LAST_WRITES: std::time::Duration = std::time::Duration::from_secs(20);
const MARKER: &str = "remove-first-account";

impl Shell {
    pub(super) fn remove_first_account(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some("Demo mode, there is no account to remove".into());
            cx.notify();
            return;
        }
        if self.removing_first {
            return;
        }
        // first of all: without the marker a quit half way brings the account back
        let dir = data_dir(self);
        if let Err(e) = std::fs::write(dir.join(MARKER), b"") {
            tracing::warn!("no marker for the account that is removed: {e}");
            self.notice = Some(format!("Account not removed, the data folder is not writable: {e}"));
            cx.notify();
            return;
        }
        tracing::info!("removing the first account");
        // a shared mailbox opens with the sign-in of its account, without it it is dead
        for id in self.shared_of_first() {
            self.remove_account(id, cx);
        }
        let next = self
            .ordered_accounts()
            .into_iter()
            .find(|a| a != PRIMARY && self.others.iter().any(|o| o.id == *a));
        if self.active_id == PRIMARY
            && let Some(next) = next
        {
            self.switch_account(&next, cx);
        }
        // from here it is hidden and can not start again
        self.removing_first = true;
        self.first_life = self.first_life.wrapping_add(1);
        // the end of its sync is not listened to any more, a status that stays on Running
        // stops every next sync
        self.sync = crate::sync::SyncStatus::Idle;
        let (store, profile) = self.stop_first();
        self.forget_first_in_memory();
        // asked before the settings forget on which gateway it runs
        let gateway = self.gateway_forget_job(self.gateway_target(PRIMARY), PRIMARY);
        // a change of the file from outside comes in first, else it looks like our own save
        self.update_settings(|_| {}, cx);
        let (before, seen) = (self.settings.clone(), self.settings_seen);
        self.update_settings(|s| s.forget_account(PRIMARY), cx);
        // the file did not take it: the marker stays, the next start does it again
        let unsaved = (self.settings_seen == seen
            && settings::on_disk::change_patch(&before, &self.settings).is_some())
        .then(|| "the settings could not be saved".to_owned());
        self.refresh_mcp_accounts();
        self.notice = Some("Removing the account...".into());

        let sign_in = self.rt.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            session::remove_profile(&profile).await
        });
        cx.spawn(async move |this, cx| {
            // the browser needs a moment to let go of its profile
            let sign_in = super::changes::job_failure(sign_in).await.map(|e| format!("its sign-in: {e}"));
            let (store, left) = cx
                .background_executor()
                .spawn(async move {
                    // a sync that still writes may not reach the cache of the next account
                    let busy = (!last_write_done(&store)).then(|| "a sync is still busy".to_owned());
                    let cache = wipe_cache(&store);
                    // a marker that stays would delete the next sign-in at a later start
                    let left = sign_in.or(busy).or(cache).or(unsaved).or_else(|| drop_marker(&dir));
                    (store, left)
                })
                .await;
            let done = left.is_none().then_some(store);
            let text = match left {
                None => "Account removed".to_owned(),
                Some(e) => format!("Account removed. The rest goes at the next start: {e}"),
            };
            let _ = this.update(cx, |s, cx| s.first_removed(done, text.clone(), cx));
            if let Some(job) = gateway
                && let Some(e) = super::changes::forget_failure(job).await
            {
                let _ = this.update(cx, |s, cx| {
                    s.notice = Some(format!("{text}. Its sign-in is still on the gateway: {e}"));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// The shared mailboxes that open with the sign-in of the first account.
    pub(crate) fn shared_of_first(&self) -> Vec<String> {
        shared_with_first(&self.settings)
    }

    /// Its session stops, open or in the background. Gives its cache and its profile. An
    /// empty cache in memory takes the place, so the window never waits on the old one.
    fn stop_first(&mut self) -> (Arc<Mutex<Store>>, PathBuf) {
        let empty = Store::open_in_memory()
            .map(|s| Arc::new(Mutex::new(s)))
            .inspect_err(|e| tracing::warn!("no empty cache: {e}"))
            .ok();
        if let Some(o) = self.others.iter_mut().find(|o| o.id == PRIMARY) {
            if let Some(t) = o.task.take() {
                t.abort();
            }
            o.pump = None;
            o.handle = None;
            o.tokens.clear();
            o.session = SessionState::Idle;
            o.name.clear();
            o.address.clear();
            o.photo = None;
            o.unread_count = 0;
            o.folders.clear();
            o.ranks = Default::default();
            o.last_full_tree = None;
            let old = o.store.clone();
            o.store = empty.unwrap_or_else(|| old.clone());
            return (old, o.profile.clone());
        }
        // it is the only account: the window goes empty
        self.stop_session();
        self.endpoints.clear();
        self.forget_open_parts(PRIMARY);
        self.forget_open_view();
        self.account = None;
        self.account_photo = None;
        self.last_full_tree = None;
        self.folders.clear();
        self.folder_ranks = Default::default();
        self.messages.clear();
        self.inbox_id = None;
        self.storage_stats = None;
        let old = self.store.clone();
        self.store = empty.unwrap_or_else(|| old.clone());
        (old, self.paths.profile.clone())
    }

    fn forget_first_in_memory(&mut self) {
        self.news_owner.retain(|_, o| o != PRIMARY);
        self.whole_folders.retain(|(o, _)| o != PRIMARY);
        self.pending_reminders.retain(|p| p.account != PRIMARY);
        self.synced_this_run.remove(PRIMARY);
        self.sign_in_hidden.remove(PRIMARY);
        self.push_forget(PRIMARY);
        // a mail in its undo time goes too, else it was sent from the next account
        if self.pending_send.as_ref().is_some_and(|p| p.q.account == PRIMARY) {
            self.pending_send = None;
            tracing::warn!("account removed with a mail still in its undo time");
        }
        let lost = self.drop_outbox_of(PRIMARY);
        if lost > 0 {
            tracing::warn!("account removed with {lost} mail(s) still in its outbox");
        }
        self.drop_local_drafts_of(PRIMARY);
        mail::attachments::forget_pictures();
        self.jump.forget_account(PRIMARY);
        crate::org::forget_cache(PRIMARY);
    }

    /// `done`: its cache, empty now. None: something stayed, then the first account stays
    /// out of use till the next start.
    fn first_removed(
        &mut self,
        done: Option<Arc<Mutex<Store>>>,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(store) = done {
            let open = self.active_id == PRIMARY;
            set_cache_background(&self.rt, &store, !open);
            if open {
                self.store = store;
            } else if let Some(o) = self.others.iter_mut().find(|o| o.id == PRIMARY) {
                o.store = store;
            }
            self.removing_first = false;
            self.refresh_mcp_accounts();
        }
        self.notice = Some(text);
        self.refresh_pending();
        if self.account_sizes.is_some() {
            self.refresh_account_sizes(cx);
        }
        self.reload_from_store();
        // nothing left: the welcome popup asks for an account, like on a new install.
        // One that was added in the meantime opens
        if self.active_id == PRIMARY {
            self.start_onboarding(cx);
        }
        cx.notify();
    }
}

/// A sync that was busy keeps the cache till its last write. Its session is gone, so
/// that is soon. False: something still has it after LAST_WRITES.
fn last_write_done(store: &Arc<Mutex<Store>>) -> bool {
    let start = std::time::Instant::now();
    while Arc::strong_count(store) > 1 {
        if start.elapsed() > LAST_WRITES {
            tracing::warn!("the cache of the removed account is still in use");
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    true
}

/// The marker away, why not when it stays.
fn drop_marker(dir: &std::path::Path) -> Option<String> {
    let e = std::fs::remove_file(dir.join(MARKER)).err()?;
    if e.kind() == std::io::ErrorKind::NotFound {
        return None;
    }
    tracing::warn!("the marker of the removed account stays: {e}");
    Some(format!("its marker: {e}"))
}

/// Is a removal of the first account not finished yet?
pub(crate) fn removal_open(database: &std::path::Path) -> bool {
    database.with_file_name(MARKER).exists()
}

/// At start, before the cache opens: finish a removal that was cut off by a quit. Not
/// saved settings keep the marker, else the old address comes back.
pub(crate) fn finish_removal(
    database: &std::path::Path,
    profile: &std::path::Path,
    file: &std::path::Path,
    settings: &mut settings::Settings,
) {
    if !removal_open(database) {
        return;
    }
    if let Err(e) = forget_first(database, file, settings) {
        tracing::warn!("removed account, the settings still have it: {e}");
        return;
    }
    let mut left: Vec<String> = Vec::new();
    // the runtime of the app is not there yet
    let done = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(anyhow::Error::from)
        .and_then(|rt| rt.block_on(session::remove_profile(profile)));
    if let Err(e) = done {
        left.push(format!("{}: {e:#}", profile.display()));
    }
    for end in ["", "-wal", "-shm"] {
        let mut file = database.as_os_str().to_owned();
        file.push(end);
        if let Err(e) = std::fs::remove_file(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            left.push(format!("{}: {e}", std::path::Path::new(&file).display()));
        }
    }
    if left.is_empty() {
        if database.parent().and_then(drop_marker).is_none() {
            tracing::info!("the removal of the first account is finished");
        }
    } else {
        tracing::warn!("removed account, still there: {}", left.join(", "));
    }
}

/// The first account and its shared mailboxes out of the settings, and saved. The folder
/// of a shared one goes before, after it nothing knows that folder any more.
fn forget_first(
    database: &std::path::Path,
    file: &std::path::Path,
    settings: &mut settings::Settings,
) -> anyhow::Result<()> {
    let before = settings.clone();
    for id in shared_with_first(settings) {
        if let Some(data) = database.parent()
            && settings::ExtraAccount::valid_id(&id)
            && let Err(e) = std::fs::remove_dir_all(account_dir(data, &id))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            anyhow::bail!("the folder of the shared mailbox {id}: {e}");
        }
        settings.forget_account(&id);
    }
    settings.forget_account(PRIMARY);
    if settings::on_disk::change_patch(&before, settings).is_some() {
        settings::on_disk::save_seen(file, settings)?;
    }
    Ok(())
}

fn shared_with_first(settings: &settings::Settings) -> Vec<String> {
    settings
        .accounts
        .iter()
        .filter(|a| {
            matches!(&a.kind, settings::AccountKind::Shared { owner, .. } if owner == PRIMARY)
        })
        .map(|a| a.id.clone())
        .collect()
}

/// The cache empty, what went wrong when it is not.
fn wipe_cache(store: &Mutex<Store>) -> Option<String> {
    let e = store.lock().unwrap_or_else(|e| e.into_inner()).wipe().err()?;
    tracing::warn!("the cache of the removed account is not empty: {e}");
    Some(format!("its cache: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_is_empty_after_it() {
        let mut s = Store::open_in_memory().unwrap();
        s.outbox_add(PRIMARY, b"waits").unwrap();
        let store = Mutex::new(s);
        assert_eq!(wipe_cache(&store), None);
        assert!(store.lock().unwrap().outbox(PRIMARY).unwrap().is_empty());
    }

    #[test]
    fn a_quit_half_way_is_finished_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("remove-half-{}", std::process::id()));
        let (db, profile) = (dir.join("mail.db"), dir.join("browser-profile"));
        let other = dir.join("accounts").join("a1").join("mail.db");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        for f in [&db, &dir.join("mail.db-wal"), &other] {
            std::fs::write(f, b"x").unwrap();
        }
        let file = dir.join("settings.json");
        let mut s = settings::Settings::default();
        s.general.account = Some("me@example.com".into());
        // no marker: nothing may go
        finish_removal(&db, &profile, &file, &mut s);
        assert!(db.exists() && profile.exists() && s.general.account.is_some());
        std::fs::write(dir.join(MARKER), b"").unwrap();
        finish_removal(&db, &profile, &file, &mut s);
        assert!(s.general.account.is_none(), "the address may not come back");
        assert!(settings::load(&file).general.account.is_none() && file.exists());
        assert!(!db.exists() && !profile.exists() && !dir.join("mail.db-wal").exists());
        assert!(!removal_open(&db));
        assert!(other.exists(), "the other accounts stay");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
