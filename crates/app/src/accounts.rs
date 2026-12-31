// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! More Microsoft 365 accounts. One account is active: it fills the folder pane, the
//! list and the reader like before. The others run beside it, each with its own browser
//! profile, session and encrypted cache under accounts/<id>, and sync in the background.
//! Switching swaps the active parts with the ones of the chosen account.

mod names;
pub(crate) mod remove_first;
mod shared;
mod running;
mod changes;

use lang::tr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{Context, Task};
use outlook_core::{MessageSummary, SessionState};
use session::{SessionConfig, SessionEvent, SessionHandle, TokenCache};
use settings::ExtraAccount;
use store::Store;

use crate::state::Shell;
use crate::sync::SyncStatus;

/// the id of the first account, the one in the data folder itself
pub const PRIMARY: &str = "primary";
/// the folder id of the combined inbox in the folder pane
pub const ALL_INBOXES: &str = "::all-inboxes";
/// the local Outbox and Local drafts as a folder in the list, of all accounts
pub const OUTBOX: &str = "::outbox";
pub const LOCAL_DRAFTS: &str = "::local-drafts";

/// An account that is not the active one right now.
pub struct AccountRt {
    pub id: String,
    pub name: String,
    pub address: String,
    pub store: Arc<Mutex<Store>>,
    pub handle: Option<SessionHandle>,
    pub tokens: TokenCache,
    pub session: SessionState,
    pub profile: PathBuf,
    pub database: PathBuf,
    pub task: Option<tokio::task::JoinHandle<()>>,
    pub pump: Option<Task<()>>,
    pub syncing: bool,
    /// when its whole folder tree was read in this run
    pub last_full_tree: Option<std::time::Instant>,
    pub photo: Option<Arc<crate::views::avatar::Pic>>,
    /// unread mail in its inbox, kept after every sync (not asked per frame)
    pub unread_count: u32,
    /// microsoft 365 (a browser session) or imap
    pub kind: settings::AccountKind,
    /// its folders and their well-known ranks, for its tree in the pane (kept after a
    /// sync, never asked per frame)
    pub folders: Vec<outlook_core::Folder>,
    pub ranks: std::collections::HashMap<String, u32>,
}

impl AccountRt {
    pub fn inbox(&self) -> Option<String> {
        self.store.lock().ok()?.folder_by_rank(0).ok().flatten()
    }

    /// The folders from its cache again, after a sync.
    pub fn refresh_folders(
        &mut self,
        labels: &[settings::FolderLabel],
        real: &mut std::collections::HashMap<String, String>,
    ) {
        if let Ok(s) = self.store.lock() {
            self.folders = crate::folder_labels::labeled(
                s.folders().unwrap_or_default(),
                &self.id,
                labels,
                real,
            );
            self.ranks = s.folder_ranks().unwrap_or_default().into_iter().collect();
        }
    }

    pub fn unread(&self) -> u32 {
        let Some(inbox) = self.inbox() else {
            return 0;
        };
        self.store
            .lock()
            .ok()
            .and_then(|s| s.folders().ok())
            .and_then(|f| f.into_iter().find(|f| f.id == inbox).map(|f| f.unread))
            .unwrap_or(0)
    }

    pub fn label(&self) -> String {
        // the inside address of a personal account says nothing: the name instead
        if mail::is_internal_alias(&self.address) {
            return if self.name.is_empty() {
                tr!("Outlook.com account").into()
            } else {
                format!("{} (Outlook.com)", self.name)
            };
        }
        if !self.address.is_empty() {
            self.address.clone()
        } else if !self.name.is_empty() {
            self.name.clone()
        } else {
            tr!("New account (signing in)").into()
        }
    }
}

/// Folder of an extra account in the data folder.
fn account_dir(data: &std::path::Path, id: &str) -> PathBuf {
    data.join("accounts").join(id)
}

/// The data folder: where the first account's cache is. `paths` is of the open account,
/// so with an other one open the first is between the others (a new account got its
/// folder inside the one of the open account, and a removed one kept its folder).
fn data_dir(shell: &Shell) -> PathBuf {
    let database = shell
        .others
        .iter()
        .find(|o| o.id == PRIMARY)
        .map_or(&shell.paths.database, |o| &o.database);
    database
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default()
}

fn open_cache(shell: &Shell, database: &std::path::Path) -> anyhow::Result<Store> {
    // the same key as the first account, from the keyring
    let (key, _) = vault::cache_key(&shell.paths.cache_key)?;
    if let Some(dir) = database.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let (store, _) = Store::open_encrypted(database, key.hex())?;
    // opened here is always a background account: a small page cache, it gets the
    // big one when it becomes the open account
    if let Err(e) = store.set_background(true) {
        tracing::debug!("page cache not made small: {e}");
    }
    Ok(store)
}

/// The page cache size of a account cache, without waiting on a sync that holds it.
fn set_cache_background(rt: &tokio::runtime::Runtime, store: &Arc<Mutex<Store>>, background: bool) {
    let apply = move |st: &Store| {
        if let Err(e) = st.set_background(background) {
            tracing::debug!("page cache size not changed: {e}");
        }
    };
    // two quick switches can give two waiting tasks in any order: each one sets
    // the last wanted size, not his own
    let key = Arc::as_ptr(store) as usize;
    wanted_sizes().insert(key, background);
    if let Ok(st) = store.try_lock() {
        apply(&st);
        return;
    }
    let store = store.clone();
    rt.spawn_blocking(move || match store.lock() {
        Ok(st) => {
            let last = wanted_sizes().get(&key).copied().unwrap_or(background);
            if let Err(e) = st.set_background(last) {
                tracing::debug!("page cache size not changed: {e}");
            }
        }
        Err(_) => tracing::debug!("page cache size not changed: store poisoned"),
    });
}

/// The page cache size wanted last per cache, for the tasks that wait on a busy one.
fn wanted_sizes() -> std::sync::MutexGuard<'static, std::collections::HashMap<usize, bool>> {
    static WANTED: std::sync::OnceLock<Mutex<std::collections::HashMap<usize, bool>>> =
        std::sync::OnceLock::new();
    WANTED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

impl Shell {
    pub fn has_more_accounts(&self) -> bool {
        !self.settings.accounts.is_empty()
    }

    /// The account a mail belongs to when it is not in the active one.
    pub(crate) fn owner_of(&self, mail_id: &str) -> Option<String> {
        if let Some(o) = self.news_owner.get(mail_id) {
            return Some(o.clone());
        }
        // the open account first: a id can be in more accounts
        if self.store.lock().ok().and_then(|s| s.message(mail_id).ok().flatten()).is_some() {
            return None;
        }
        self.others
            .iter()
            .find(|o| {
                o.store
                    .lock()
                    .ok()
                    .and_then(|s| s.message(mail_id).ok().flatten())
                    .is_some()
            })
            .map(|o| o.id.clone())
    }

    /// The combined inbox: the active inbox and the ones of the other accounts, newest
    /// first. The id of every row says which account it is from (row_owner.rs).
    pub fn all_inboxes(&mut self, limit: u32) -> Vec<MessageSummary> {
        use crate::state::oldest_first::rows_of;
        // (account, mail): the account only for the order of mails of the same second
        let mut all: Vec<(String, MessageSummary)> = Vec::new();
        let focus = self.list_focus();
        let oldest = self.oldest_on_top();
        let mut ends: Vec<Option<i64>> = Vec::new();
        // only the accounts of the group the pane shows, and of the group All inboxes is set to
        if let Some(inbox) = self.inbox_id.clone()
            && self.in_combined(&self.active_id)
            && let Ok(s) = self.store.lock()
        {
            ends.push(s.old_end(&inbox).ok().flatten());
            for m in rows_of(&s, &inbox, focus, limit, oldest) {
                all.push((self.active_id.clone(), m));
            }
        }
        for o in &self.others {
            if !self.in_combined(&o.id) {
                continue;
            }
            let Some(inbox) = o.inbox() else {
                continue;
            };
            if let Ok(s) = o.store.lock() {
                ends.push(s.old_end(&inbox).ok().flatten());
                for m in rows_of(&s, &inbox, focus, limit, oldest) {
                    all.push((o.id.clone(), crate::row_owner::row_of(&o.id, &self.active_id, m)));
                }
            }
        }
        sort_newest_first(&mut all);
        let mut all: Vec<MessageSummary> = all.into_iter().map(|(_, m)| m).collect();
        if oldest {
            return crate::state::oldest_first::cut_oldest(all, &ends, limit as usize);
        }
        all.truncate(limit as usize);
        all
    }

    /// Open a mail of the combined inbox: its account becomes active first.
    pub(crate) fn open_from_all(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(owner) = self.other_owner(id) else {
            return false;
        };
        // the switch goes to a inbox and back, that closes every opened thread
        let open_threads = std::mem::take(&mut self.expanded_convs);
        self.switch_account(&owner, cx);
        // stay in the combined view, now with the right account behind it
        self.selected_folder = Some(ALL_INBOXES.to_owned());
        self.expanded_convs = open_threads;
        self.expanded_in = self.selected_folder.clone();
        self.reload_from_store();
        self.open_message_here(crate::row_owner::real_id(id).to_owned(), cx);
        true
    }

    /// The open account is an added one (not the first): it can go.
    pub(crate) fn active_is_extra(&self) -> bool {
        self.active_id != PRIMARY
    }
}

impl Shell {
    /// The folder and cache of a new account.
    pub(crate) fn account_cache(&self, id: &str) -> anyhow::Result<(Store, PathBuf, PathBuf)> {
        let dir = account_dir(&data_dir(self), id);
        let database = dir.join("mail.db");
        let store = open_cache(self, &database)?;
        Ok((store, database, dir))
    }

    pub(crate) fn start_imap(&mut self, rt: &mut AccountRt, cx: &mut Context<Self>) {
        self.start_server_session(rt, cx);
    }
}

/// Keyring name of the password of an imap account.
pub(crate) fn imap_secret_name(id: &str) -> String {
    format!("imap-password:{id}")
}

/// Newest first, and mails of the same second always in the same order: by account,
/// then by their own id. Before the open account came first, and a click on a mail of
/// a other account made that account the open one, so its copy jumped to the top.
fn sort_newest_first(all: &mut [(String, MessageSummary)]) {
    all.sort_by(|(a_acc, a), (b_acc, b)| {
        b.received
            .cmp(&a.received)
            .then_with(|| a_acc.cmp(b_acc))
            .then_with(|| crate::row_owner::real_id(&a.id).cmp(crate::row_owner::real_id(&b.id)))
    });
}

#[cfg(test)]
mod order_tests {
    use super::*;

    fn row(account: &str, id: &str, at: i64) -> (String, MessageSummary) {
        let m = MessageSummary { id: id.into(), received: at, ..MessageSummary::default() };
        (account.into(), m)
    }

    fn order(rows: &[(String, MessageSummary)]) -> Vec<String> {
        rows.iter().map(|(a, m)| format!("{a}/{}", m.id)).collect()
    }

    #[test]
    fn the_same_second_keeps_its_order_whatever_account_is_open() {
        // the open account comes first out of the merge, once a and once b
        let mut a_open = vec![row("a", "1", 100), row("b", "9", 100), row("b", "8", 200)];
        let mut b_open = vec![row("b", "9", 100), row("b", "8", 200), row("a", "1", 100)];
        sort_newest_first(&mut a_open);
        sort_newest_first(&mut b_open);
        assert_eq!(order(&a_open), ["b/8", "a/1", "b/9"]);
        assert_eq!(order(&a_open), order(&b_open));
    }
}
