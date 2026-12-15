// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! More Microsoft 365 accounts. One account is active: it fills the folder pane, the
//! list and the reader like before. The others run beside it, each with its own browser
//! profile, session and encrypted cache under accounts/<id>, and sync in the background.
//! Switching swaps the active parts with the ones of the chosen account.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{Context, Task};
use outlook_core::{MessageSummary, SessionState};
use session::{SessionConfig, SessionEvent, SessionHandle, TokenCache};
use settings::ExtraAccount;
use store::Store;

use crate::state::Shell;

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
                "Outlook.com account".into()
            } else {
                format!("{} (Outlook.com)", self.name)
            };
        }
        if !self.address.is_empty() {
            self.address.clone()
        } else if !self.name.is_empty() {
            self.name.clone()
        } else {
            "New account (signing in)".into()
        }
    }
}

/// Folder of an extra account in the data folder.
fn account_dir(data: &std::path::Path, id: &str) -> PathBuf {
    data.join("accounts").join(id)
}

/// The data folder: where the first account's cache is.
fn data_dir(shell: &Shell) -> PathBuf {
    shell
        .paths
        .database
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

    /// Every account id in the order of the settings (up and down): the ones in the
    /// order list first, then the rest as they were added (the first account first).
    /// An unused first account is left out once there are others (only imap or pop,
    /// no microsoft): it showed up as an empty Microsoft 365 account in pickers, the
    /// accounts popup and the mcp list.
    pub(crate) fn ordered_accounts(&self) -> Vec<String> {
        let skip_primary = !self.settings.accounts.is_empty() && self.hidden_account(PRIMARY);
        let all: Vec<String> = std::iter::once(PRIMARY.to_owned())
            .filter(|_| !skip_primary)
            .chain(self.settings.accounts.iter().map(|a| a.id.clone()))
            .collect();
        let mut out: Vec<String> = Vec::new();
        for id in &self.settings.general.account_order {
            if all.contains(id) && !out.contains(id) {
                out.push(id.clone());
            }
        }
        for id in all {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// The name the user gave an account, None: it has none.
    pub(crate) fn custom_label(&self, id: &str) -> Option<String> {
        self.settings
            .general
            .account_labels
            .iter()
            .find(|l| l.account == id)
            .map(|l| l.label.clone())
            .filter(|l| !l.is_empty())
    }

    /// "Rename...": asks a name of your own for the account.
    pub(crate) fn ask_rename_account(
        &mut self,
        id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_text(
            "Rename account",
            "A name of your own for this account, shown instead of its address.",
            "Name",
            "Rename",
            move |s, label, cx| s.set_account_label(id, Some(label), cx),
            window,
            cx,
        );
    }

    /// A name of your own for an account, or None for the address again.
    pub(crate) fn set_account_label(
        &mut self,
        id: String,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let label = label
            .map(|l| settings::clean_account_label(&l))
            .filter(|l| !l.is_empty());
        self.update_settings(
            move |st| {
                let list = &mut st.general.account_labels;
                list.retain(|l| l.account != id);
                if let Some(label) = label {
                    list.push(settings::AccountLabel { account: id, label });
                }
            },
            cx,
        );
        cx.notify();
    }

    /// "Quiet until 21:00" while an account is quiet, None when it is not.
    pub(crate) fn mute_note(&self, id: &str) -> Option<String> {
        let now = chrono::Utc::now().timestamp();
        if !self.settings.general.is_muted(id, now) {
            return None;
        }
        let until = self
            .settings
            .general
            .muted
            .iter()
            .find(|m| m.account == id)
            .map_or(0, |m| m.until);
        if until == 0 {
            return Some("Quiet for good".into());
        }
        let at = chrono::DateTime::from_timestamp(until, 0)?.with_timezone(&chrono::Local);
        let day = if at.date_naive() == chrono::Local::now().date_naive() {
            String::new()
        } else {
            format!("{} ", at.format("%a %-d %b"))
        };
        Some(format!("Quiet until {day}{}", at.format("%H:%M")))
    }

    /// The name of an account for a choice: its address, else its name, else its id.
    pub(crate) fn account_name(&self, id: &str) -> String {
        if let Some(l) = self.custom_label(id) {
            return l;
        }
        if let (true, Some((name, addr))) = (id == self.active_id, &self.account) {
            return if addr.is_empty() {
                name.clone()
            } else {
                addr.clone()
            };
        }
        if let Some(o) = self.others.iter().find(|o| o.id == id) {
            return o.label();
        }
        self.settings
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| {
                if a.address.is_empty() {
                    a.name.clone()
                } else {
                    a.address.clone()
                }
            })
            .filter(|s| !s.is_empty())
            .or_else(|| self.primary_fallback(id))
            .unwrap_or_else(|| id.to_owned())
    }

    /// the first account has no row in settings, so never show its id "primary" to the user
    fn primary_fallback(&self, id: &str) -> Option<String> {
        (id == PRIMARY).then(|| {
            self.settings
                .general
                .account
                .clone()
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "your account".into())
        })
    }

    /// One place up or down in the account order (folder pane, settings).
    pub(crate) fn move_account(&mut self, id: &str, up: bool, cx: &mut Context<Self>) {
        let mut order = self.ordered_accounts();
        let Some(i) = order.iter().position(|a| a == id) else {
            return;
        };
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        let Some(j) = j.filter(|j| *j < order.len()) else {
            return;
        };
        order.swap(i, j);
        self.update_settings(move |s| s.general.account_order = order, cx);
        cx.notify();
    }

    /// The session of a shared mailbox: the handle of its owner for its address, the
    /// tokens and the state of the owner. None while the owner has no session.
    fn owner_session(
        &self,
        owner: &str,
        address: &str,
    ) -> Option<(SessionHandle, TokenCache, SessionState)> {
        let (h, tokens, state) = if owner == self.active_id {
            (
                self.handle.clone()?,
                self.tokens.clone(),
                self.session.clone(),
            )
        } else {
            let o = self.others.iter().find(|o| o.id == owner)?;
            (o.handle.clone()?, o.tokens.clone(), o.session.clone())
        };
        // a shared mailbox of a shared mailbox is no thing
        if h.mailbox().is_some() {
            return None;
        }
        Some((h.for_mailbox(address)?, tokens, state))
    }

    /// Every shared mailbox gets the session of its owner again: after a start, a
    /// switch, or when the owner signed in (its handle and state change then).
    pub(crate) fn bind_shared_all(&mut self) {
        let shared_of = |kind: &settings::AccountKind| match kind {
            settings::AccountKind::Shared { owner, address } => {
                Some((owner.clone(), address.clone()))
            }
            _ => None,
        };
        let active = shared_of(&self.kind_of(&self.active_id))
            .and_then(|(owner, address)| self.owner_session(&owner, &address));
        if let Some((h, tokens, state)) = active {
            self.handle = Some(h);
            self.tokens = tokens;
            self.session = state;
        }
        for i in 0..self.others.len() {
            let Some((owner, address)) = shared_of(&self.others[i].kind) else {
                continue;
            };
            if let Some((h, tokens, state)) = self.owner_session(&owner, &address) {
                let o = &mut self.others[i];
                o.handle = Some(h);
                o.tokens = tokens;
                o.session = state;
            }
        }
    }

    /// "Open shared mailbox": asks the address, adds it as an account on the session of
    /// the open microsoft 365 account. The server says whether there is access.
    /// The account whose session opens a shared mailbox: the open one when it is
    /// microsoft 365, else the first that is. None: no microsoft 365 account at all
    /// (imap or outlook.com have no shared mailboxes).
    pub(crate) fn shared_owner(&self) -> Option<String> {
        let m365 = |k: &settings::AccountKind| matches!(k, settings::AccountKind::Microsoft);
        // an unused first account has no session, it can open nothing
        if m365(&self.kind_of(&self.active_id)) && !self.hidden_account(&self.active_id) {
            return Some(self.active_id.clone());
        }
        self.others
            .iter()
            .find(|o| m365(&o.kind) && !self.hidden_account(&o.id))
            .map(|o| o.id.clone())
    }

    /// The microsoft 365 accounts in the set order, with their address (lower case,
    /// empty while it never signed in).
    pub(crate) fn m365_accounts(&self) -> Vec<(String, String)> {
        self.ordered_accounts()
            .into_iter()
            .filter(|id| matches!(self.kind_of(id), settings::AccountKind::Microsoft))
            .map(|id| {
                let addr = if id == self.active_id {
                    self.account.as_ref().map(|a| a.1.clone())
                } else {
                    self.others
                        .iter()
                        .find(|o| o.id == id)
                        .map(|o| o.address.clone())
                };
                (id, addr.unwrap_or_default().to_ascii_lowercase())
            })
            .collect()
    }

    /// A shared mailbox on an account of an other domain (it was picked for you before
    /// you could choose) moves to the one account of its own domain. Only when exactly
    /// one account has that domain: no guessing.
    pub(crate) fn repair_shared_owners(&mut self, cx: &mut Context<Self>) {
        let domain = |a: &str| a.rsplit_once('@').map(|(_, d)| d.to_owned());
        let m365 = self.m365_accounts();
        let mut moves: Vec<(String, String)> = Vec::new();
        for a in &self.settings.accounts {
            let settings::AccountKind::Shared { owner, address } = &a.kind else {
                continue;
            };
            let Some(want) = domain(address) else {
                continue;
            };
            let owner_domain = m365
                .iter()
                .find(|(id, _)| id == owner)
                .and_then(|(_, ad)| domain(ad));
            // the owner never signed in yet: its domain is not known, leave it
            if owner_domain.is_none() || owner_domain.as_deref() == Some(want.as_str()) {
                continue;
            }
            let same: Vec<&String> = m365
                .iter()
                .filter(|(_, ad)| domain(ad).as_deref() == Some(want.as_str()))
                .map(|(id, _)| id)
                .collect();
            if let [only] = same.as_slice() {
                moves.push((a.id.clone(), (*only).clone()));
            }
        }
        if moves.is_empty() {
            return;
        }
        for (shared, owner) in &moves {
            tracing::info!("shared mailbox {shared} moves to account {owner}, its own domain");
            for o in self.others.iter_mut().filter(|o| &o.id == shared) {
                if let settings::AccountKind::Shared { owner: x, .. } = &mut o.kind {
                    *x = owner.clone();
                }
            }
        }
        let moved: Vec<String> = moves.iter().map(|(s, _)| s.clone()).collect();
        self.update_settings(
            move |s| {
                for (shared, owner) in &moves {
                    for a in s.accounts.iter_mut().filter(|a| &a.id == shared) {
                        if let settings::AccountKind::Shared { owner: x, .. } = &mut a.kind {
                            *x = owner.clone();
                        }
                    }
                }
            },
            cx,
        );
        // on the right session now, and its mail at once
        self.bind_shared_all();
        for id in moved {
            if let Some(i) = self.others.iter().position(|o| o.id == id) {
                self.sync_other(i, cx);
            }
        }
    }

    /// A shared mailbox the server does not know (ErrorInvalidUser): say so on screen,
    /// with its address and the account it goes through, not only in the log.
    fn explain_shared_error(&mut self, id: &str, error: &str) {
        let settings::AccountKind::Shared { owner, address } = self.kind_of(id) else {
            return;
        };
        if !error.contains("ErrorInvalidUser") && !error.contains("ErrorNonExistentMailbox") {
            return;
        }
        let through = self.account_name(&owner);
        self.notice = Some(format!(
            "{through} does not know the mailbox {address}: check the address, or add it through an other account"
        ));
    }

    /// "Add shared mailbox" through `owner`: the account whose session opens it.
    pub(crate) fn ask_shared_mailbox(
        &mut self,
        owner: Option<String>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = owner.or_else(|| self.shared_owner()) else {
            self.notice = Some("Shared mailboxes need a Microsoft 365 account".into());
            cx.notify();
            return;
        };
        let through = self.account_name(&owner);
        self.ask_text(
            "Open shared mailbox",
            format!("The address of a mailbox you have full access to, opened through {through}."),
            "shared@contoso.com",
            "Open",
            move |s, address, cx| s.add_shared_mailbox(address, owner, cx),
            window,
            cx,
        );
    }

    fn add_shared_mailbox(&mut self, address: String, owner: String, cx: &mut Context<Self>) {
        let address = address.trim().to_ascii_lowercase();
        let kind = settings::AccountKind::Shared {
            owner: owner.clone(),
            address: address.clone(),
        };
        if !kind.is_valid() {
            self.notice = Some(format!("\"{address}\" is no mail address"));
            cx.notify();
            return;
        }
        let known = self.settings.accounts.iter().any(|a| {
            matches!(&a.kind, settings::AccountKind::Shared { address: x, owner: o }
                if *x == address && *o == owner)
        });
        if known {
            self.notice = Some(format!("{address} is open already"));
            cx.notify();
            return;
        }
        if self.settings.accounts.len() + 1 >= settings::MAX_ACCOUNTS {
            self.notice = Some("That is the most accounts in one window".into());
            return;
        }
        let id = format!("s{}", chrono::Utc::now().timestamp_millis());
        let dir = account_dir(&data_dir(self), &id);
        let database = dir.join("mail.db");
        let store = match open_cache(self, &database) {
            Ok(s) => s,
            Err(e) => {
                self.notice = Some(format!("The mailbox can not be opened: {e:#}"));
                return;
            }
        };
        let entry = ExtraAccount {
            id: id.clone(),
            address: address.clone(),
            name: address.clone(),
            kind: kind.clone(),
        };
        self.update_settings(move |s| s.accounts.push(entry), cx);
        let mut rt = AccountRt {
            id,
            name: address.clone(),
            address,
            store: Arc::new(Mutex::new(store)),
            handle: None,
            tokens: TokenCache::default(),
            session: SessionState::Idle,
            profile: dir.join("browser-profile"),
            database,
            task: None,
            pump: None,
            syncing: false,
            photo: None,
            unread_count: 0,
            kind,
            folders: Vec::new(),
            ranks: Default::default(),
        };
        self.start_account_session(&mut rt, cx);
        tracing::info!("shared mailbox added on the session of {owner}");
        self.others.push(rt);
        self.refresh_mcp_accounts();
        // its folders now, not at the next round of the background sync
        let i = self.others.len() - 1;
        self.sync_other(i, cx);
        self.notice = Some("Shared mailbox added, its folders are loading".into());
        cx.notify();
    }

    /// The session of a background account, its events come back with its id.
    pub(crate) fn start_account_session(&mut self, rt: &mut AccountRt, cx: &mut Context<Self>) {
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
                    // its shared mailboxes follow the owner (signed in, new handle)
                    shell.repair_shared_owners(cx);
                    shell.bind_shared_all();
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
        self.on_account_event(id, ev, cx);
        // the terminal version sees the new state (signed in, a new session) at once
        self.publish_link();
    }

    fn on_account_event(&mut self, id: &str, ev: SessionEvent, cx: &mut Context<Self>) {
        if id == self.active_id {
            self.on_session_event_pub(ev, cx);
            return;
        }
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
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
        let o = &mut self.others[i];
        let (Some(h), false) = (o.handle.clone(), o.syncing) else {
            return;
        };
        o.syncing = true;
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
            let report = mail::sync(&h, &store, mail::SyncLimits::default()).await;
            (who, report)
        });
        if let Some(quick) = quick {
            let id = id.clone();
            cx.spawn(async move |this, cx| {
                let Ok(Some((name, addr))) = quick.await else {
                    return;
                };
                let _ = this.update(cx, |s, cx| {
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
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(o) = s.others.iter_mut().find(|o| o.id == id) {
                    o.syncing = false;
                    o.unread_count = o.unread();
                    o.refresh_folders(&s.settings.general.folder_labels, &mut s.folder_real);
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
                match report {
                    Err(e) => {
                        tracing::warn!("background account sync: {e:#}");
                        s.explain_shared_error(&id, &format!("{e:#}"));
                    }
                    Ok(r) => {
                        // reply reminders due before now may be judged, only when no folder failed
                        if r.failed_folders == 0 {
                            s.synced_this_run
                                .insert(id.clone(), chrono::Utc::now().timestamp());
                        }
                        s.after_local_sync(&id, cx);
                        s.announce_other(&id, since, cx);
                        s.fill_offline_folders(&id, cx);
                    }
                }
                if s.selected_folder.as_deref() == Some(ALL_INBOXES) {
                    s.reload_from_store();
                }
                // a push ping that came during the sync
                s.push_followup(&id, cx);
                cx.notify();
            });
        })
        .detach();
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
            self.mail_owner.insert(m.id.clone(), id.to_owned());
        }
        let label = o.label();
        let new = self.not_yet_announced(new);
        // muted (or a quiet group): the mail is there, but no notification, card or sound
        if !self.mail_may_notify(id) {
            return;
        }
        self.announce_mail(&new, Some(&label), cx);
        self.invite_popups_for(&new, id, cx);
    }

    /// The account a mail belongs to when it is not in the active one.
    pub(crate) fn owner_of(&self, mail_id: &str) -> Option<String> {
        if let Some(o) = self.mail_owner.get(mail_id) {
            return Some(o.clone());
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

    /// A new account: its own folder, and a sign-in window for it.
    pub fn add_account(&mut self, cx: &mut Context<Self>) {
        self.add_account_of(settings::AccountKind::Microsoft, cx);
    }

    /// A new outlook.com (personal microsoft) account.
    pub fn add_personal_account(&mut self, cx: &mut Context<Self>) {
        self.add_account_of(settings::AccountKind::Personal, cx);
    }

    fn add_account_of(&mut self, kind: settings::AccountKind, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some("Demo mode: no accounts to add".into());
            return;
        }
        if self.settings.accounts.len() + 1 >= settings::MAX_ACCOUNTS {
            self.notice = Some("That is the most accounts in one window".into());
            return;
        }
        let id = format!("a{}", chrono::Utc::now().timestamp_millis());
        crate::org::forget_cache(&id);
        let dir = account_dir(&data_dir(self), &id);
        tracing::info!("adding account {id}: own profile, a sign-in window opens");
        // in the list before the session starts: that one looks up where its browser runs
        self.mark_for_gateway(&id, cx);
        let database = dir.join("mail.db");
        let store = match open_cache(self, &database) {
            Ok(s) => s,
            Err(e) => {
                self.notice = Some(format!("The account can not be made: {e:#}"));
                return;
            }
        };
        let entry = ExtraAccount {
            id: id.clone(),
            address: String::new(),
            name: String::new(),
            kind: kind.clone(),
        };
        self.update_settings(move |s| s.accounts.push(entry), cx);
        let mut rt = AccountRt {
            id,
            name: String::new(),
            address: String::new(),
            store: Arc::new(Mutex::new(store)),
            handle: None,
            tokens: TokenCache::default(),
            session: SessionState::Idle,
            profile: dir.join("browser-profile"),
            database,
            task: None,
            pump: None,
            syncing: false,
            photo: None,
            unread_count: 0,
            kind,
            folders: Vec::new(),
            ranks: Default::default(),
        };
        // a new profile has no sign-in: the session opens the sign-in window itself
        self.start_account_session(&mut rt, cx);
        let new_id = rt.id.clone();
        self.others.push(rt);
        self.refresh_mcp_accounts();
        self.open_if_first(&new_id, cx);
        self.notice = Some("Sign in with the account in the window that opens".into());
        cx.notify();
    }

    /// Make another account the active one: swap its parts with the active ones.
    pub fn switch_account(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_id {
            return;
        }
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        self.keep_group_scope(id, cx);
        // teams status and directory belong to one tenant: an other account starts clean,
        // late answers of the old one are dropped by the generation of the dots
        self.dots.reset();
        self.photos.forget_disk();
        self.account_gen = self.account_gen.wrapping_add(1);
        // a translation belongs to a mail of the old account, mail ids repeat
        self.mt_clear();
        // the mail tabs are of the old account, they go
        self.mail_tabs.clear();
        self.dir_cards = Default::default();
        // categories are per mailbox (an imap one has its own list), the first sync of
        // the new one loads them again
        self.categories.clear();
        // a mail in the undo send window keeps waiting: it knows its own account and
        // goes out trough that one, also after the switch
        let mut next = self.others.remove(i);
        // the kind of the open account, asked before active_id changes below (after it
        // the new account was found and the old one got its kind: the wrong badge)
        let current_kind = self
            .settings
            .accounts
            .iter()
            .find(|a| a.id == self.active_id)
            .map(|a| a.kind.clone())
            .unwrap_or_default();
        // the active account becomes a background one with its own parts
        let mut current = AccountRt {
            id: std::mem::replace(&mut self.active_id, next.id.clone()),
            name: self
                .account
                .as_ref()
                .map(|a| a.0.clone())
                .unwrap_or_default(),
            address: self
                .account
                .as_ref()
                .map(|a| a.1.clone())
                .unwrap_or_default(),
            store: std::mem::replace(&mut self.store, next.store.clone()),
            handle: std::mem::replace(&mut self.handle, next.handle.take()),
            tokens: std::mem::replace(&mut self.tokens, next.tokens.clone()),
            session: std::mem::replace(&mut self.session, next.session.clone()),
            profile: std::mem::replace(&mut self.paths.profile, next.profile.clone()),
            database: std::mem::replace(&mut self.paths.database, next.database.clone()),
            task: std::mem::replace(&mut self.session_task, next.task.take()),
            pump: std::mem::replace(&mut self.pump, next.pump.take()),
            syncing: false,
            photo: std::mem::replace(&mut self.account_photo, next.photo.take()),
            unread_count: 0,
            // the kind of the account that was open (the first one is microsoft)
            kind: current_kind,
            folders: std::mem::take(&mut self.folders),
            ranks: std::mem::take(&mut self.folder_ranks),
        };
        self.account =
            (!next.address.is_empty()).then(|| (next.name.clone(), next.address.clone()));
        current.unread_count = current.unread();
        self.others.push(current);
        // the open account reads a lot, the one that went to the back only syncs
        set_cache_background(&self.rt, &self.store, false);
        if let Some(o) = self.others.last() {
            set_cache_background(&self.rt, &o.store, true);
        }
        self.bind_shared_all();
        // everything that was about the other mailbox starts over
        self.selected_folder = None;
        self.selected_message = None;
        self.selection.clear();
        self.body = None;
        self.search_results = None;
        self.filled.clear();
        self.last_full_tree = None;
        self.cal = Default::default();
        // the account picked on People stays picked, its list loads again
        self.people = crate::people::PeopleState {
            account: self.people.account.take(),
            ..Default::default()
        };
        self.org = Default::default();
        self.reload_from_store();
        // every tree stays as it was: the one of the account that was open keeps its
        // state in its place, and the clicked one is open only when it was open (a
        // favorite of a closed account opens without the tree jumping open)
        if self.tree_open {
            let old = self.others.last().map(|o| o.id.clone()).unwrap_or_default();
            self.others_open.insert(old);
        }
        self.tree_open = self.others_open.remove(id);
        if self.inbox_id.is_some() && self.selected_folder != self.inbox_id {
            self.selected_folder = self.inbox_id.clone();
            self.reload_from_store();
        }
        if self.account_photo.is_none() && self.handle.is_some() {
            self.load_account_photo(cx);
        }
        // the mcp server reads every mailbox from its own cache, the open one changed
        self.refresh_mcp_accounts();
        // normally its outbox went at its Ready already, this is only a extra try
        let now_open = self.active_id.clone();
        self.flush_outbox_for(&now_open, cx);
        self.replay_pending(&now_open, cx);
        self.upload_local_drafts_for(&now_open, cx);
        // mails the server refused while this account was in the background open now
        self.open_refused_for(&now_open, cx);
        self.notice = Some(format!(
            "Now showing {}",
            self.account
                .as_ref()
                .map(|a| a.1.as_str())
                .unwrap_or("the other account")
        ));
        cx.notify();
    }

    /// Remove an extra account: its session stops, its folder (profile and cache) goes.
    pub fn remove_account(&mut self, id: String, cx: &mut Context<Self>) {
        if id == PRIMARY {
            return;
        }
        if id == self.active_id {
            // the next account that is in use, not always the first: with only imap
            // accounts that one is the hidden empty microsoft one
            let next = self
                .ordered_accounts()
                .into_iter()
                .find(|a| *a != id)
                .unwrap_or_else(|| PRIMARY.to_owned());
            self.switch_account(&next, cx);
        }
        if let Some(i) = self.others.iter().position(|o| o.id == id)
            && let Some(o) = self.others.get_mut(i)
        {
            if let Some(t) = o.task.take() {
                t.abort();
            }
            o.pump = None;
            self.others.remove(i);
            self.push_forget(&id);
            let lost = self.drop_outbox_of(&id);
            self.drop_local_drafts_of(&id);
            // the pictures a reader kept in memory go too
            mail::attachments::forget_pictures();
            if lost > 0 {
                tracing::warn!("account removed with {lost} mail(s) still in its outbox");
            }
            self.refresh_mcp_accounts();
        }
        let dir = account_dir(&data_dir(self), &id);
        // its secrets go with it
        vault::secret_delete(&imap_secret_name(&id));
        vault::secret_delete(&crate::server_session::google_secret_name(&id));
        let id2 = id.clone();
        self.update_settings(
            move |s| {
                s.accounts.retain(|a| a.id != id2);
                // off its gateway too, a later account with the same id may not end up there
                s.general.gateways = settings::with_account_on(&s.general.gateways, &id2, None);
                // its local rules and sender choices go with it
                s.local_mail.forget(&id2);
                // and it leaves its group
                s.account_groups = s.account_groups.without_account(&id2);
            },
            cx,
        );
        // the browser needs a moment to let go of its profile
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            let res = std::fs::remove_dir_all(&dir);
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match res {
                    Ok(()) => "Account removed".into(),
                    Err(e) => format!("Account removed, its folder stayed: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The combined inbox: the active inbox and the ones of the other accounts, newest
    /// first. Remembers which account every mail is from.
    pub fn all_inboxes(&mut self, limit: u32) -> Vec<MessageSummary> {
        let mut all: Vec<MessageSummary> = Vec::new();
        self.mail_owner.clear();
        let focus = self.list_focus();
        // only the accounts of the group the pane shows, and of the group All inboxes is set to
        if let Some(inbox) = self.inbox_id.clone()
            && self.in_combined(&self.active_id)
            && let Ok(s) = self.store.lock()
        {
            for m in s.messages_in(&inbox, focus, limit).unwrap_or_default() {
                self.mail_owner.insert(m.id.clone(), self.active_id.clone());
                all.push(m);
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
                for m in s.messages_in(&inbox, focus, limit).unwrap_or_default() {
                    self.mail_owner.insert(m.id.clone(), o.id.clone());
                    all.push(m);
                }
            }
        }
        all.sort_by_key(|m| std::cmp::Reverse(m.received));
        all.truncate(limit as usize);
        all
    }

    /// Open a mail of the combined inbox: its account becomes active first.
    pub fn open_from_all(&mut self, id: String, cx: &mut Context<Self>) -> bool {
        let Some(owner) = self.mail_owner.get(&id).cloned() else {
            return false;
        };
        if owner == self.active_id {
            return false;
        }
        self.switch_account(&owner, cx);
        // stay in the combined view, now with the right account behind it
        self.selected_folder = Some(ALL_INBOXES.to_owned());
        self.reload_from_store();
        self.open_message(id, cx);
        true
    }

    /// The open account is an added one (not the first): it can go.
    pub(crate) fn active_is_extra(&self) -> bool {
        self.active_id != PRIMARY
    }

    /// Ask, then remove the open added account and go back to the first one.
    pub(crate) fn ask_remove_active(&mut self, cx: &mut Context<Self>) {
        if !self.active_is_extra() {
            return;
        }
        let id = self.active_id.clone();
        let who = self
            .account
            .as_ref()
            .map(|(_, a)| a.clone())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "this account".into());
        tracing::info!("asking to remove account {id}");
        let text = self.remove_account_question(&id);
        self.ask(
            format!("Remove {who}?"),
            text,
            "Remove",
            true,
            move |s, cx| s.remove_account(id, cx),
            cx,
        );
        cx.notify();
    }

    /// "Remove this account" under the empty list of an account that was just added and
    /// never signed in (no folders in its cache yet). An account that only starts up
    /// again does not get it.
    pub(crate) fn cancel_account_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::component::button::Button> {
        use gpui_kit::component::Sizable as _;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let waiting = !matches!(self.session, SessionState::Ready { .. });
        let never_synced = self.folders.is_empty();
        (self.active_is_extra() && waiting && never_synced && !self.demo).then(|| {
            Button::new("cancel-account")
                .label("Remove this account")
                .small()
                .danger().outline()
                .tooltip("Stop the sign-in and remove this account again")
                .on_click(cx.listener(|this, _, _, cx| this.ask_remove_active(cx)))
        })
    }

    /// Sign out a background microsoft 365 account: its session stops and its browser
    /// profile (the sign-in) goes. The account and its cache stay, Sign in brings it back.
    /// Asks first, like the sign out of the first account: its sign-in goes.
    pub(crate) fn sign_out_other(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_owned();
        let who = self.account_name(&id);
        self.ask(
            format!("Sign out of {who}?"),
            "This forgets the sign-in of this account on this computer. Signing in again can \
             ask for your password and a second factor (code or app).",
            "Sign out",
            true,
            move |s, cx| s.sign_out_other_now(&id, cx),
            cx,
        );
    }

    fn sign_out_other_now(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(o) = self.others.iter_mut().find(|o| o.id == id) else {
            return;
        };
        if let Some(t) = o.task.take() {
            t.abort();
        }
        o.pump = None;
        o.handle = None;
        o.session = SessionState::Idle;
        tracing::info!("account {id}: signed out");
        if o.profile.exists()
            && let Err(e) = std::fs::remove_dir_all(&o.profile)
        {
            self.notice = Some(format!("Could not remove the sign-in of that account: {e}"));
        } else {
            self.notice = Some("Signed out".into());
        }
        cx.notify();
    }

    /// Start the session of a background account again (after a failed sign-in),
    /// with the browser in view.
    pub(crate) fn sign_in_again(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        let mut rt = self.others.remove(i);
        if let Some(t) = rt.task.take() {
            t.abort();
        }
        rt.pump = None;
        // empty address: the session starts with its window in view
        let address = std::mem::take(&mut rt.address);
        tracing::info!("account {id}: sign in again");
        self.start_account_session(&mut rt, cx);
        rt.address = address;
        rt.session = SessionState::Starting;
        self.others.insert(i, rt);
        cx.notify();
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
