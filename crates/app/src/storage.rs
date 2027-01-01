// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Cache maintenance: stats, cleanup, compact, clear. Runs on a blocking thread, a
//! VACUUM on a big cache takes a moment and must not freeze the window.

use lang::tr;
use std::sync::{Arc, Mutex};

use gpui::Context;
use store::{PruneReport, StorageStats, Store};

use crate::state::Shell;

const DAY: i64 = 24 * 3600;

enum Job {
    Cleanup {
        keep_since: i64,
        max_bodies: u32,
        compact: bool,
        /// "Available offline" folders, cleanup leaves them alone
        keep: Vec<String>,
    },
    Compact,
    Clear,
    /// "Available offline" went off: the kept files of these folders away, then the
    /// normal cleanup, and always the space back to the disk
    OfflineOff {
        /// empty: the folder list was not there yet, then all that is not kept
        folders: Vec<String>,
        /// fills that were told to stop, they can still write a last file
        fills: Vec<Arc<mail::offline::OfflineProgress>>,
        keep_since: i64,
        max_bodies: u32,
        keep: Vec<String>,
    },
}

/// Wait until the stopped fills are really done, at most this long. Never with the
/// store locked, they need it themself.
const FILL_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

fn wait_for_fills(job: &Job) {
    let Job::OfflineOff { fills, .. } = job else {
        return;
    };
    let start = std::time::Instant::now();
    let busy = || fills.iter().any(|f| f.running.load(std::sync::atomic::Ordering::Relaxed));
    while busy() && start.elapsed() < FILL_WAIT {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// the rank of the Drafts folder, see folder_by_rank
pub(crate) const DRAFTS_RANK: u32 = 1;

/// The folders the cleanup leaves alone: also Drafts. A draft of years ago is still not
/// sent, and it left the list after each sync.
fn with_drafts(s: &Store, keep: &[String]) -> Result<Vec<String>, String> {
    let drafts = s.folder_by_rank(DRAFTS_RANK).map_err(|e| e.to_string())?;
    let new = drafts.filter(|d| !keep.contains(d));
    Ok(keep.iter().cloned().chain(new).collect())
}

fn run(store: &Mutex<Store>, job: Job) -> Result<(Option<PruneReport>, StorageStats), String> {
    wait_for_fills(&job);
    let mut s = store
        .lock()
        .map_err(|_| tr!("the mail cache is unavailable").to_string())?;
    let report = match job {
        Job::Cleanup {
            keep_since,
            max_bodies,
            compact,
            keep,
        } => {
            let keep = with_drafts(&s, &keep)?;
            let r = s
                .prune_except(keep_since, max_bodies, &keep)
                .map_err(|e| e.to_string())?;
            if compact && (r.messages > 0 || r.bodies > 0) {
                s.compact().map_err(|e| e.to_string())?;
            }
            Some(r)
        }
        Job::OfflineOff {
            folders,
            fills: _,
            keep_since,
            max_bodies,
            keep,
        } => {
            let folders = if folders.is_empty() {
                let all = s.folders().map_err(|e| e.to_string())?;
                all.into_iter().map(|f| f.id).filter(|f| !keep.contains(f)).collect()
            } else {
                folders
            };
            for f in &folders {
                s.drop_offline_files(f).map_err(|e| e.to_string())?;
            }
            let keep = with_drafts(&s, &keep)?;
            let r = s
                .prune_except(keep_since, max_bodies, &keep)
                .map_err(|e| e.to_string())?;
            // without this the file stays as big as it was
            s.compact().map_err(|e| e.to_string())?;
            Some(r)
        }
        Job::Compact => {
            s.compact().map_err(|e| e.to_string())?;
            None
        }
        Job::Clear => {
            s.clear().map_err(|e| e.to_string())?;
            None
        }
    };
    let stats = s.stats().map_err(|e| e.to_string())?;
    Ok((report, stats))
}

/// What one account keeps on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AccountSize {
    /// the id of the account, for the Clear button
    pub id: String,
    pub label: String,
    pub address: String,
    /// the whole cache file
    pub db: u64,
    pub texts: u64,
    pub files: u64,
    /// the cache could not be read
    pub failed: bool,
}

impl AccountSize {
    /// the cache file, never less than what is counted in it
    pub(crate) fn total(&self) -> u64 {
        self.db.max(self.texts.saturating_add(self.files))
    }
}

fn size_of(id: String, label: String, address: String, store: &Mutex<Store>) -> AccountSize {
    let count = |s: &Store| Some((s.stats().ok()?, s.local_bytes().ok()?));
    // on a own read-only connection: the count goes over all mail texts and held the
    // main lock that long, the list and the reader waited for it
    let spec = store.lock().ok().and_then(|s| s.reader_spec());
    let got = match spec.and_then(|spec| spec.open().ok()) {
        Some(own) => count(&own),
        None => store.lock().ok().and_then(|s| count(&s)),
    };
    match got {
        Some((stats, local)) => AccountSize {
            id,
            label,
            address,
            db: stats.bytes,
            texts: local.texts,
            files: local.files,
            failed: false,
        },
        None => AccountSize {
            id,
            label,
            address,
            failed: true,
            ..AccountSize::default()
        },
    }
}

impl Shell {
    /// The local size of every account, counted in the background (a sync may hold a
    /// cache for a while). Biggest first.
    pub(crate) fn refresh_account_sizes(&mut self, cx: &mut Context<Self>) {
        let (name, addr) = self.account.clone().unwrap_or_default();
        let addr = if addr.is_empty() {
            self.settings.general.account.clone().unwrap_or_default()
        } else {
            addr
        };
        let mut jobs: Vec<(String, String, String, Arc<Mutex<Store>>)> = vec![(
            self.active_id.clone(),
            self.custom_label(&self.active_id)
                .or(Some(name).filter(|n| !n.is_empty()))
                .or(Some(addr.clone()).filter(|a| !a.is_empty()))
                .unwrap_or_else(|| tr!("This account").into()),
            addr,
            self.store.clone(),
        )];
        for o in self.others.iter().filter(|o| o.id != self.active_id) {
            jobs.push((
                o.id.clone(),
                self.custom_label(&o.id).unwrap_or_else(|| o.label()),
                o.address.clone(),
                o.store.clone(),
            ));
        }
        let task = self.rt.spawn_blocking(move || {
            let mut out: Vec<AccountSize> = jobs
                .into_iter()
                .map(|(id, l, a, st)| size_of(id, l, a, &st))
                .collect();
            out.sort_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.label.cmp(&b.label)));
            out
        });
        cx.spawn(async move |this, cx| {
            if let Ok(list) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.account_sizes = Some(list);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn storage_job(&mut self, job: Job, done: &'static str, cx: &mut Context<Self>) {
        let account = self.active_id.clone();
        self.storage_job_of(&account, job, done, cx);
    }

    /// The same for the cache of any account.
    fn storage_job_of(
        &mut self,
        account: &str,
        job: Job,
        done: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store_for(account) else {
            self.notice = Some(tr!("No cache for this account").into());
            cx.notify();
            return;
        };
        let account = account.to_owned();
        let emptied = matches!(job, Job::Clear);
        let task = self.rt.spawn_blocking(move || run(&store, job));
        cx.spawn(async move |this, cx| {
            let outcome = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            tracing::debug!(ok = outcome.is_ok(), "storage job finished");
            let _ = this.update(cx, |shell, cx| {
                match outcome {
                    Ok((report, stats)) => {
                        if account == shell.active_id {
                            shell.storage_stats = Some(stats);
                        } else if emptied
                            && let Some(i) = shell.others.iter().position(|o| o.id == account)
                        {
                            // its folders come back with the next sync, start that now
                            shell.sync_other(i, cx);
                        }
                        // the list of Disk usage shows the new size at once
                        if shell.account_sizes.is_some() {
                            shell.refresh_account_sizes(cx);
                        }
                        if let Some(r) = report.filter(|r| r.messages > 0 || r.bodies > 0) {
                            shell.notice = Some(tr!(
                                "Cleanup: {messages} old messages, {bodies} cached texts removed", messages = r.messages, bodies = r.bodies));
                        } else if !done.is_empty() {
                            shell.notice = Some(done.into());
                        }
                        shell.refresh_lists(cx);
                    }
                    Err(e) => shell.notice = Some(tr!("Cache: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A few counts and two pragmas, cheap enough to do right away.
    pub fn refresh_storage_stats(&mut self) {
        // try_lock: a running sync holds the cache, the page then counts in the background
        if let Ok(s) = self.store.try_lock() {
            self.storage_stats = s.stats().ok();
        }
    }

    /// Counts in the background, so a sync that holds the cache does not freeze the page.
    pub fn refresh_storage_stats_async(&mut self, cx: &mut Context<Self>) {
        self.refresh_storage_stats();
        if self.storage_stats.is_some() {
            return;
        }
        let store = self.store.clone();
        let task = self
            .rt
            .spawn_blocking(move || store.lock().ok().and_then(|s| s.stats().ok()));
        cx.spawn(async move |this, cx| {
            if let Ok(stats) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.storage_stats = stats;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Keep period from Mail > Keep offline, body limit from Storage.
    pub fn cleanup_now(&mut self, cx: &mut Context<Self>) {
        let keep_days = i64::from(self.settings.mail.sync_days);
        let job = Job::Cleanup {
            keep_since: chrono::Utc::now().timestamp() - keep_days * DAY,
            max_bodies: self.settings.storage.max_cached_bodies,
            compact: self.settings.storage.compact_after_cleanup,
            keep: self.offline_folder_ids(&self.active_id),
        };
        self.storage_job(job, tr!("Cleanup: nothing to remove"), cx);
    }

    pub fn compact_now(&mut self, cx: &mut Context<Self>) {
        self.storage_job(Job::Compact, tr!("Cache compacted"), cx);
    }

    /// Asks first with what goes, a clear can not be undone.
    pub fn ask_clear_cache(&mut self, cx: &mut Context<Self>) {
        let text = clear_cache_text(self.storage_stats.as_ref());
        self.ask(
            tr!("Clear the mail cache?"),
            text,
            tr!("Clear cache"),
            true,
            |s, cx| s.clear_cache(cx),
            cx,
        );
    }

    /// The Clear button of one account under Disk usage.
    pub(crate) fn ask_clear_account(&mut self, a: &AccountSize, cx: &mut Context<Self>) {
        if a.id == self.active_id {
            self.ask_clear_cache(cx);
            return;
        }
        let id = a.id.clone();
        self.ask(
            tr!("Clear the mail cache of {name}?", name = a.label),
            tr!(
                "This removes {size} of cached mail from this computer. Nothing on the server is touched, the next sync downloads the recent mail again.",
                size = crate::settings::human_size(a.total())
            ),
            tr!("Clear cache"),
            true,
            move |s, cx| s.storage_job_of(&id, Job::Clear, tr!("Cache of the account cleared"), cx),
            cx,
        );
    }

    /// "Available offline" went off for these folders: what was only here for that goes
    /// and the file gets smaller.
    pub(crate) fn clean_after_offline(
        &mut self,
        account: &str,
        folders: Vec<String>,
        fills: Vec<Arc<mail::offline::OfflineProgress>>,
        cx: &mut Context<Self>,
    ) {
        let keep_days = i64::from(self.settings.mail.sync_days);
        let job = Job::OfflineOff {
            folders,
            fills,
            keep_since: chrono::Utc::now().timestamp() - keep_days * DAY,
            max_bodies: self.settings.storage.max_cached_bodies,
            keep: self.offline_folder_ids(account),
        };
        self.storage_job_of(account, job, tr!("No longer available offline, disk space freed"), cx);
    }

    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        self.body = None;
        self.selected_message = None;
        crate::open_files::clear();
        self.storage_job(Job::Clear, tr!("Cache cleared, sync to fill it again"), cx);
    }

    /// After a sync, when the setting is on.
    pub(crate) fn auto_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.settings.storage.auto_cleanup {
            self.cleanup_now(cx);
        }
    }
}

/// the text of the clear dialog, with the size and the count when they are known
fn clear_cache_text(stats: Option<&StorageStats>) -> String {
    match stats {
        Some(s) => tr!(
            "This removes {size} of cached mail from this computer: {mails} messages, {texts} full texts. \
             Nothing on the server is touched, the next sync downloads it again.",
            size = crate::settings::human_size(s.bytes),
            mails = s.messages,
            texts = s.bodies
        ),
        None => tr!(
            "This removes all cached mail from this computer. Nothing on the server is touched, \
             the next sync downloads it again."
        )
        .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cleanup_takes_old_mail_but_no_old_draft() {
        let folder = |id: &str| outlook_core::Folder { id: id.into(), ..Default::default() };
        let mail = |id: &str, folder: &str, received| outlook_core::MessageSummary {
            id: id.into(),
            folder_id: folder.into(),
            received,
            ..Default::default()
        };
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_folders(&[folder("inbox"), folder("drafts")]).unwrap();
        s.set_folder_ranks(&[("inbox".into(), 0), ("drafts".into(), DRAFTS_RANK)]).unwrap();
        s.upsert_messages(&[mail("old", "inbox", 10), mail("new", "inbox", 500), mail("draft", "drafts", 10)])
            .unwrap();
        let s = Mutex::new(s);
        let there = |id: &str| s.lock().unwrap().message(id).unwrap().is_some();
        let job = Job::Cleanup { keep_since: 100, max_bodies: 10, compact: false, keep: Vec::new() };
        assert_eq!(run(&s, job).unwrap().0.unwrap().messages, 1);
        assert!(!there("old") && there("new") && there("draft"));
        // the same when "available offline" goes off
        let job = Job::OfflineOff {
            folders: Vec::new(),
            fills: Vec::new(),
            keep_since: 600,
            max_bodies: 10,
            keep: Vec::new(),
        };
        run(&s, job).unwrap();
        assert!(!there("new") && there("draft"));
    }

    #[test]
    fn clear_text_without_stats() {
        let t = clear_cache_text(None);
        assert!(t.contains("all cached mail"));
        assert!(t.contains("next sync"));
    }

    #[test]
    fn clear_text_with_stats() {
        let stats = StorageStats {
            bytes: 5 * 1024 * 1024,
            messages: 1234,
            bodies: 56,
            ..Default::default()
        };
        let t = clear_cache_text(Some(&stats));
        assert!(t.contains("5.0 MB"));
        assert!(t.contains("1234 messages"));
        assert!(t.contains("56 full texts"));
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn a_cache_is_counted_and_never_smaller_than_its_parts() {
        let st = Mutex::new(Store::open_in_memory().expect("store"));
        let a = size_of("1".into(), "A".into(), "a@x.example".into(), &st);
        assert!(!a.failed);
        assert!(a.total() >= a.texts + a.files);
        let odd = AccountSize {
            db: 10,
            texts: 30,
            files: 5,
            ..AccountSize::default()
        };
        assert_eq!(odd.total(), 35);
    }
}
