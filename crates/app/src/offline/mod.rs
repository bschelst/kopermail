// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Available offline" from the ui side: the toggle in the folder menu, the question
//! for a big folder, and the fill that runs in the background over the bulk lane.

mod account;
mod view;

pub(crate) use account::account_offline_item;

use lang::tr;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use gpui::Context;
use mail::offline::OfflineProgress;
use session::SessionHandle;
use store::Store;

use crate::folder_labels::key;
use crate::state::Shell;

/// a mail when the server gave no sizes for the folder, roughly
const GUESS_MAIL_BYTES: u64 = 60 * 1024;
/// how often the pane redraws the progress while a folder fills
const POLL: std::time::Duration = std::time::Duration::from_millis(1000);

/// Does turning this folder on need a question first?
pub(crate) fn needs_confirm(server_total: u64) -> bool {
    server_total > u64::from(settings::BIG_OFFLINE_FOLDER)
}

/// What the whole folder takes, from the average the server gave for the cached ones.
pub(crate) fn size_guess(server_total: u64, average: Option<u64>) -> u64 {
    server_total.saturating_mul(average.unwrap_or(GUESS_MAIL_BYTES))
}

/// 3800 as "3,800".
pub(crate) fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    lang::number(out)
}

/// The text of the "big folder" question.
pub(crate) fn big_folder_text(name: &str, total: u64, bytes: u64) -> String {
    tr!(
        "\"{name}\" has {mails} mails on the server. Keeping all of them with their texts, \
         pictures and attachments takes about {size} on this computer and a while to \
         download. It runs in the background, reading and sending stay fast.",
        name = name,
        mails = thousands(total),
        size = crate::settings::human_size(bytes)
    )
}

/// The cache and the session of one account.
pub(crate) type AccountParts = (Arc<Mutex<Store>>, Option<SessionHandle>);

impl Shell {
    pub(crate) fn is_offline(&self, account: &str, folder: &str) -> bool {
        self.settings.storage.is_offline(account, folder)
    }

    /// Store and session of an account, open or in the background.
    pub(crate) fn account_parts(&self, account: &str) -> Option<AccountParts> {
        if account == self.active_id {
            return Some((self.store.clone(), self.handle.clone()));
        }
        self.others
            .iter()
            .find(|o| o.id == account)
            .map(|o| (o.store.clone(), o.handle.clone()))
    }

    /// The folder as the account has it now (name and server count).
    pub(crate) fn folder_of(&self, account: &str, folder: &str) -> Option<outlook_core::Folder> {
        let list = if account == self.active_id {
            &self.folders
        } else {
            &self.others.iter().find(|o| o.id == account)?.folders
        };
        list.iter().find(|f| f.id == folder).cloned()
    }

    /// The menu item: on (with a question for a big folder) or off.
    pub(crate) fn toggle_offline(&mut self, account: String, folder: String, cx: &mut Context<Self>) {
        // on through the whole account: that switch is on the account, not here
        let storage = &self.settings.storage;
        if storage.account_offline(&account) && !storage.folder_offline(&account, &folder) {
            self.notice = Some(
                tr!("The whole account is available offline, turn it off on the account").into(),
            );
            cx.notify();
            return;
        }
        if self.is_offline(&account, &folder) {
            let name = self
                .folder_of(&account, &folder)
                .map_or_else(|| tr!("this folder").into(), |f| f.name);
            let text = self.offline_off_text();
            self.ask(
                tr!("Stop keeping {name} offline?", name = name),
                text,
                tr!("Turn off"),
                false,
                move |s, cx| s.offline_off(account, folder, cx),
                cx,
            );
            return;
        }
        let f = self.folder_of(&account, &folder);
        let total = f.as_ref().map_or(0, |f| u64::from(f.total));
        if !needs_confirm(total) {
            self.offline_on(account, folder, cx);
            return;
        }
        let name = f.map(|f| f.name).unwrap_or_else(|| tr!("This folder").into());
        let average = self
            .account_parts(&account)
            .and_then(|(st, _)| st.lock().ok()?.average_size(&folder).ok().flatten());
        let text = big_folder_text(&name, total, size_guess(total, average));
        self.ask(
            tr!("Make this folder available offline?"),
            text,
            tr!("Download all"),
            false,
            move |s, cx| s.offline_on(account, folder, cx),
            cx,
        );
    }

    fn offline_on(&mut self, account: String, folder: String, cx: &mut Context<Self>) {
        let (a, f) = (account.clone(), folder.clone());
        self.update_settings(move |st| st.storage.set_offline(&a, &f, true), cx);
        self.notice = Some(tr!("Available offline: the folder fills in the background").into());
        self.start_offline_fill(&account, &folder, cx);
        cx.notify();
    }

    fn offline_off(&mut self, account: String, folder: String, cx: &mut Context<Self>) {
        let (a, f) = (account.clone(), folder.clone());
        self.update_settings(move |st| st.storage.set_offline(&a, &f, false), cx);
        // still offline through the whole account: its files stay
        self.notice = Some(tr!("No longer available offline").into());
        if !self.is_offline(&account, &folder) {
            let fills = self.stop_offline(&account, &folder).into_iter().collect();
            self.clean_after_offline(&account, vec![folder], fills, cx);
        }
        cx.notify();
    }

    /// What the question says when offline goes off.
    pub(crate) fn offline_off_text(&self) -> String {
        tr!(
            "Mail older than {days} days and the downloaded files are removed from this computer, and the disk space is freed. Nothing on the server is touched.",
            days = self.settings.mail.sync_days
        )
    }

    /// Stop the fill of a folder, the files go in `clean_after_offline`.
    fn stop_offline(&mut self, account: &str, folder: &str) -> Option<Arc<OfflineProgress>> {
        let p = self.offline_jobs.remove(&key(account, folder))?;
        p.stop.store(true, Relaxed);
        Some(p)
    }

    /// Every offline folder of an account: fill what is missing (after a sync, new
    /// mail comes in whole). Without a session only the counts.
    pub(crate) fn fill_offline_folders(&mut self, account: &str, cx: &mut Context<Self>) {
        for folder in self.offline_folder_ids(account) {
            self.start_offline_fill(account, &folder, cx);
        }
    }

    /// Fill one folder in the background, unless it fills already.
    pub(crate) fn start_offline_fill(&mut self, account: &str, folder: &str, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let k = key(account, folder);
        if self
            .offline_jobs
            .get(&k)
            .is_some_and(|p| p.running.load(Relaxed))
        {
            return;
        }
        let Some((store, handle)) = self.account_parts(account) else {
            return;
        };
        let total = self
            .folder_of(account, folder)
            .map_or(0, |f| u64::from(f.total));
        let p = self
            .offline_jobs
            .entry(k)
            .or_insert_with(|| Arc::new(OfflineProgress::default()))
            .clone();
        p.stop.store(false, Relaxed);
        p.running.store(true, Relaxed);
        p.set_error(None);
        let cap = self.settings.storage.offline_attach_cap();
        let folder_id = folder.to_owned();
        let job = {
            let p = p.clone();
            self.rt.spawn(async move {
                let out = match handle {
                    Some(h) => {
                        let h = h.bulk();
                        mail::offline::fill_folder(&h, &store, &folder_id, total, cap, &p).await
                    }
                    // offline: what the cache has, nothing more
                    None => p.count(&store, &folder_id, total),
                };
                if let Err(e) = &out {
                    tracing::warn!("offline folder not filled: {e:#}");
                    // on the folder too, else it just stayed on 0% without a word
                    p.set_error(Some(format!("{e:#}")));
                }
                p.running.store(false, Relaxed);
            })
        };
        drop(job);
        let account = account.to_owned();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let running = p.running.load(Relaxed);
                let alive = this.update(cx, |s, cx| {
                    if !running && account == s.active_id {
                        // the mails that came show in the list
                        s.reload_from_store();
                    }
                    cx.notify();
                });
                if alive.is_err() || !running {
                    break;
                }
            }
        })
        .detach();
    }

    /// why the last fill of a folder stopped early, None when it did not
    pub(crate) fn offline_error(&self, account: &str, folder: &str) -> Option<String> {
        self.offline_jobs.get(&key(account, folder))?.error()
    }

    /// (ready, total, bytes) of an offline folder, None before it was counted.
    pub(crate) fn offline_progress(&self, account: &str, folder: &str) -> Option<(u64, u64, u64, bool)> {
        let p = self.offline_jobs.get(&key(account, folder))?;
        let (ready, total) = p.get();
        Some((ready, total, p.bytes(), p.running.load(Relaxed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_over_five_thousand_ask() {
        assert!(!needs_confirm(0));
        assert!(!needs_confirm(5000));
        assert!(needs_confirm(5001));
    }

    #[test]
    fn size_guess_uses_the_average_or_a_default() {
        assert_eq!(size_guess(10, Some(1000)), 10_000);
        assert_eq!(size_guess(2, None), 2 * GUESS_MAIL_BYTES);
        assert_eq!(size_guess(u64::MAX, Some(10)), u64::MAX);
    }

    #[test]
    fn numbers_get_commas() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1240), "1,240");
        assert_eq!(thousands(12_345_678), "12,345,678");
    }

    #[test]
    fn big_folder_text_shows_count_and_size() {
        let t = big_folder_text("Archive", 12_000, 700 * 1024 * 1024);
        assert!(t.contains("12,000 mails"));
        assert!(t.contains("700.0 MB"));
        assert!(t.contains("Archive"));
    }
}
