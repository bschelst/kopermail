// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Cache maintenance: stats, cleanup, compact, clear. Runs on a blocking thread, a
//! VACUUM on a big cache takes a moment and must not freeze the window.

use std::sync::{Arc, Mutex};

use gpui::Context;
use store::{PruneReport, StorageStats, Store};

use crate::state::Shell;

const DAY: i64 = 24 * 3600;

#[derive(Debug, Clone)]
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
}

fn run(store: &Mutex<Store>, job: Job) -> Result<(Option<PruneReport>, StorageStats), String> {
    let mut s = store
        .lock()
        .map_err(|_| "the mail cache is unavailable".to_string())?;
    let report = match job {
        Job::Cleanup {
            keep_since,
            max_bodies,
            compact,
            keep,
        } => {
            let r = s
                .prune_except(keep_since, max_bodies, &keep)
                .map_err(|e| e.to_string())?;
            if compact && (r.messages > 0 || r.bodies > 0) {
                s.compact().map_err(|e| e.to_string())?;
            }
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

fn size_of(label: String, address: String, store: &Mutex<Store>) -> AccountSize {
    let got = store
        .lock()
        .ok()
        .and_then(|s| Some((s.stats().ok()?, s.local_bytes().ok()?)));
    match got {
        Some((stats, local)) => AccountSize {
            label,
            address,
            db: stats.bytes,
            texts: local.texts,
            files: local.files,
            failed: false,
        },
        None => AccountSize {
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
        let mut jobs: Vec<(String, String, Arc<Mutex<Store>>)> = vec![(
            self.custom_label(&self.active_id)
                .or(Some(name).filter(|n| !n.is_empty()))
                .or(Some(addr.clone()).filter(|a| !a.is_empty()))
                .unwrap_or_else(|| "This account".into()),
            addr,
            self.store.clone(),
        )];
        for o in self.others.iter().filter(|o| o.id != self.active_id) {
            jobs.push((
                self.custom_label(&o.id).unwrap_or_else(|| o.label()),
                o.address.clone(),
                o.store.clone(),
            ));
        }
        let task = self.rt.spawn_blocking(move || {
            let mut out: Vec<AccountSize> = jobs
                .into_iter()
                .map(|(l, a, st)| size_of(l, a, &st))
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
        let store: Arc<Mutex<Store>> = self.store.clone();
        let task = self.rt.spawn_blocking(move || run(&store, job));
        cx.spawn(async move |this, cx| {
            let outcome = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            tracing::debug!(ok = outcome.is_ok(), "storage job finished");
            let _ = this.update(cx, |shell, cx| {
                match outcome {
                    Ok((report, stats)) => {
                        shell.storage_stats = Some(stats);
                        if let Some(r) = report.filter(|r| r.messages > 0 || r.bodies > 0) {
                            shell.notice = Some(format!(
                                "Cleanup: {} old messages, {} cached texts removed",
                                r.messages, r.bodies
                            ));
                        } else if !done.is_empty() {
                            shell.notice = Some(done.into());
                        }
                        shell.refresh_lists(cx);
                    }
                    Err(e) => shell.notice = Some(format!("Cache: {e}")),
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
        self.storage_job(job, "Cleanup: nothing to remove", cx);
    }

    pub fn compact_now(&mut self, cx: &mut Context<Self>) {
        self.storage_job(Job::Compact, "Cache compacted", cx);
    }

    /// Asks first with what goes, a clear can not be undone.
    pub fn ask_clear_cache(&mut self, cx: &mut Context<Self>) {
        let text = clear_cache_text(self.storage_stats.as_ref());
        self.ask(
            "Clear the mail cache?",
            text,
            "Clear cache",
            true,
            |s, cx| s.clear_cache(cx),
            cx,
        );
    }

    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        self.body = None;
        self.selected_message = None;
        self.storage_job(Job::Clear, "Cache cleared, sync to fill it again", cx);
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
    const AFTER: &str = "Nothing on the server is touched, the next sync downloads it again.";
    match stats {
        Some(s) => format!(
            "This removes {} of cached mail from this computer: {} messages, {} full texts. {AFTER}",
            crate::settings::human_size(s.bytes),
            s.messages,
            s.bodies
        ),
        None => format!("This removes all cached mail from this computer. {AFTER}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let a = size_of("A".into(), "a@x.example".into(), &st);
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
