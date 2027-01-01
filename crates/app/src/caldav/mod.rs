// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Calendars and contacts of CalDAV / CardDAV servers in the app: the local copy, the
//! sync (at start, every so many minutes and by hand) and what the calendar and People
//! get from it. The protocol itself is in the dav crate.

pub(crate) mod cache;
pub(crate) mod cal;
pub(crate) mod cal_write;
pub(crate) mod demo;
pub(crate) mod people;
pub(crate) mod setup;
pub(crate) mod setup_view;

use lang::tr;
pub(crate) use cal::local_tz;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dav::{CollState, DavClient, Kind, Login};
use gpui::Context;
pub(crate) use outlook_core::clock::unix_now as now;
use settings::{DavAccount, DavCollection};

use crate::state::Shell;

/// ids of dav calendars, events and contacts start with this
pub(crate) const PREFIX: &str = "dav:";
/// how often the timer looks if an account is due
const TICK: Duration = Duration::from_secs(60);

/// A short stable hash for ids and store keys (not for security).
pub(crate) fn short_hash(s: &str) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:012x}", h.finish() & 0xffff_ffff_ffff)
}

/// The calendar (or address book) id of a collection in the app.
pub(crate) fn coll_id(url: &str) -> String {
    format!("{PREFIX}{}", short_hash(url))
}

pub(crate) fn is_dav(id: &str) -> bool {
    id.starts_with(PREFIX)
}

pub(crate) fn secret_name(id: &str) -> String {
    format!("dav-password:{id}")
}

/// Where an event or contact lives on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemRef {
    pub acct: String,
    pub coll: String,
    pub href: String,
}

#[derive(Default)]
pub struct DavState {
    /// per collection url the local copy
    pub(crate) colls: HashMap<String, CollState>,
    pub(crate) loaded: bool,
    pub(crate) store: Option<Arc<Mutex<store::Store>>>,
    /// accounts that sync right now
    pub(crate) busy: HashSet<String>,
    /// the last error per account, shown in the settings
    pub(crate) errors: HashMap<String, String>,
    /// unix seconds of the last good sync per account
    pub(crate) last: HashMap<String, i64>,
    /// item key (hash of collection and href) to where it is
    pub(crate) index: HashMap<String, ItemRef>,
    pub(crate) timer: Option<gpui::Task<()>>,
    pub(crate) form: Option<setup::DavForm>,
    /// the dav calendar a new event goes in, None: the one of the account
    pub(crate) new_target: Option<String>,
}

/// One collection to sync, with what we have of it.
struct Job {
    url: String,
    kind: Kind,
    tokens: bool,
    state: CollState,
}

fn kind_of(c: &DavCollection) -> Kind {
    if c.is_calendar() { Kind::Cal } else { Kind::Card }
}

/// The name of an account on the screen. The local one is saved with its english name, so
/// that one is translated here. A name from the user or a server stays.
pub(crate) fn shown_name(a: &DavAccount) -> String {
    if a.local && a.name == "On this computer" { tr!("On this computer").to_owned() } else { a.name.clone() }
}

/// The same for a calendar or address book in it.
pub(crate) fn shown_coll(a: &DavAccount, c: &DavCollection) -> String {
    match c.name.as_str() {
        "Calendar" if a.local => tr!("Calendar").to_owned(),
        "Contacts" if a.local => tr!("Contacts").to_owned(),
        _ => c.name.clone(),
    }
}

impl Shell {
    pub(crate) fn dav_account(&self, id: &str) -> Option<&DavAccount> {
        self.settings.dav.iter().find(|a| a.id == id)
    }

    /// The collection with this app id, and its account.
    pub(crate) fn dav_coll(&self, coll_id: &str) -> Option<(&DavAccount, &DavCollection)> {
        self.settings.dav.iter().find_map(|a| {
            a.collections
                .iter()
                .find(|c| self::coll_id(&c.url) == coll_id)
                .map(|c| (a, c))
        })
    }

    /// The login of an account: its own password, or the one of the linked mail account.
    pub(crate) fn dav_login(&self, a: &DavAccount) -> Option<Login> {
        let name = if a.same_login && !a.linked.is_empty() {
            crate::accounts::imap_secret_name(&a.linked)
        } else {
            secret_name(&a.id)
        };
        let user = if a.username.is_empty() { a.email.clone() } else { a.username.clone() };
        vault::secret_get(&name).map(|pw| Login::new(user, pw))
    }

    /// The store of the dav copy, opened once.
    fn dav_store(&mut self) -> Option<Arc<Mutex<store::Store>>> {
        if let Some(s) = &self.dav.store {
            return Some(s.clone());
        }
        let opened = if self.demo {
            store::Store::open_in_memory().map_err(|e| e.to_string())
        } else {
            let db = self.paths.database.with_file_name("dav.db");
            vault::cache_key(&self.paths.cache_key)
                .map_err(|e| e.to_string())
                .and_then(|(k, _)| store::Store::open_encrypted(&db, k.hex()).map(|(s, _)| s).map_err(|e| e.to_string()))
        };
        match opened {
            Ok(s) => {
                let s = Arc::new(Mutex::new(s));
                self.dav.store = Some(s.clone());
                Some(s)
            }
            Err(e) => {
                tracing::warn!("dav: the local copy can not be opened: {e}");
                None
            }
        }
    }

    /// The copies of the switched on collections from the store, once.
    pub(crate) fn dav_load(&mut self) {
        if self.dav.loaded {
            return;
        }
        self.dav.loaded = true;
        if self.demo {
            crate::caldav::demo::fill(self);
            return;
        }
        let Some(store) = self.dav_store() else { return };
        let urls: Vec<String> = self
            .settings
            .dav
            .iter()
            .flat_map(|a| a.collections.iter().filter(|c| c.enabled).map(|c| c.url.clone()))
            .collect();
        let Ok(s) = store.lock() else { return };
        for u in urls {
            if let Some(st) = cache::load(&s, &u) {
                self.dav.colls.insert(u, st);
            }
        }
    }

    /// At start: the copy on screen, a sync of every account and the timer.
    pub fn start_dav(&mut self, cx: &mut Context<Self>) {
        self.dav_load();
        if self.demo || self.settings.dav.is_empty() {
            return;
        }
        let ids: Vec<String> = self.settings.dav.iter().map(|a| a.id.clone()).collect();
        for id in ids {
            self.dav_sync(&id, cx);
        }
        self.dav_timer(cx);
    }

    pub(crate) fn dav_timer(&mut self, cx: &mut Context<Self>) {
        if self.dav.timer.is_some() {
            return;
        }
        self.dav.timer = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let go_on = this.update(cx, |shell, cx| {
                let now = now();
                let due: Vec<String> = shell
                    .settings
                    .dav
                    .iter()
                    .filter(|a| a.refresh_mins > 0)
                    .filter(|a| {
                        let last = shell.dav.last.get(&a.id).copied().unwrap_or(0);
                        now - last >= i64::from(a.refresh_mins) * 60
                    })
                    .map(|a| a.id.clone())
                    .collect();
                for id in due {
                    shell.dav_sync(&id, cx);
                }
                // keeps ticking, cheap; an account added later is then synced too
                true
            });
            if !matches!(go_on, Ok(true)) {
                return;
            }
        }));
    }

    /// Sync all accounts now (the Refresh button).
    pub fn dav_sync_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.settings.dav.iter().map(|a| a.id.clone()).collect();
        if ids.is_empty() || self.demo {
            return;
        }
        for id in ids {
            self.dav_sync(&id, cx);
        }
        self.dav_timer(cx);
        self.notice = Some(tr!("Calendars and contacts: syncing").into());
    }

    /// Sync the switched on collections of one account (or only `only`).
    pub(crate) fn dav_sync_some(&mut self, id: &str, only: Option<String>, cx: &mut Context<Self>) {
        if self.demo || self.dav.busy.contains(id) {
            return;
        }
        self.dav_load();
        let Some(acct) = self.dav_account(id).cloned() else { return };
        // on this computer only: nothing to sync, the local copy is all there is
        if acct.local {
            self.dav.errors.remove(id);
            self.dav.last.insert(id.to_owned(), now());
            return;
        }
        let Some(login) = self.dav_login(&acct) else {
            self.dav.errors.insert(id.to_owned(), tr!("No password in the keyring, edit the account and type it again").into());
            return;
        };
        let jobs: Vec<Job> = acct
            .collections
            .iter()
            .filter(|c| c.enabled && only.as_ref().is_none_or(|o| *o == c.url))
            .map(|c| Job {
                url: c.url.clone(),
                kind: kind_of(c),
                tokens: c.tokens,
                state: self.dav.colls.get(&c.url).cloned().unwrap_or_default(),
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.dav.busy.insert(id.to_owned());
        let task = self.rt.spawn(async move {
            let client = DavClient::new(login)?;
            let mut out = Vec::new();
            for j in jobs {
                let r = match url::Url::parse(&j.url) {
                    Ok(u) => dav::sync::sync(&client, &u, j.kind, &j.state, j.tokens).await,
                    Err(e) => Err(dav::DavError::BadUrl(e.to_string())),
                };
                out.push((j.url, r));
            }
            Ok::<_, dav::DavError>(out)
        });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.dav.busy.remove(&id);
                match outcome {
                    Ok(Ok(list)) => shell.dav_apply(&id, list),
                    Ok(Err(e)) => {
                        shell.dav.errors.insert(id.clone(), e.to_string());
                    }
                    Err(e) => {
                        shell.dav.errors.insert(id.clone(), format!("crashed: {e}"));
                    }
                }
                shell.dav_refresh_views(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn dav_sync(&mut self, id: &str, cx: &mut Context<Self>) {
        self.dav_sync_some(id, None, cx);
    }

    /// The answers of a sync into the copy and the store.
    fn dav_apply(&mut self, id: &str, list: Vec<(String, dav::Result<(CollState, dav::SyncReport)>)>) {
        let mut failed: Option<String> = None;
        let mut changed: Vec<String> = Vec::new();
        for (url, r) in list {
            match r {
                Ok((st, rep)) => {
                    if !rep.unchanged {
                        changed.push(url.clone());
                    }
                    self.dav.colls.insert(url, st);
                }
                Err(e) => {
                    tracing::warn!("dav: a collection did not sync: {e}");
                    failed.get_or_insert_with(|| e.to_string());
                }
            }
        }
        match failed {
            Some(e) => {
                self.dav.errors.insert(id.to_owned(), e);
            }
            None => {
                self.dav.errors.remove(id);
                self.dav.last.insert(id.to_owned(), now());
            }
        }
        if changed.is_empty() {
            return;
        }
        let Some(store) = self.dav_store() else { return };
        let Ok(mut s) = store.lock() else { return };
        for u in changed {
            if let Some(st) = self.dav.colls.get(&u)
                && let Err(e) = cache::save(&mut s, &u, st, now())
            {
                tracing::warn!("dav: the copy could not be kept: {e}");
            }
        }
    }

    /// The copy of a collection that is switched off or gone.
    pub(crate) fn dav_forget(&mut self, url: &str) {
        self.dav.colls.remove(url);
        if let Some(store) = self.dav_store()
            && let Ok(mut s) = store.lock()
        {
            cache::forget(&mut s, url, now());
        }
    }

    /// After a sync or a change: the calendar and People show the new copy.
    pub(crate) fn dav_refresh_views(&mut self, cx: &mut Context<Self>) {
        self.dav_fill_people();
        // only the text can be changed, then the id of the event is still the same
        self.event_text_changed();
        if let Some((start, end)) = self.cal.loaded.or_else(|| {
            let (f, l) = self.cal.days();
            Some((crate::calendar::local_midnight(f), crate::calendar::local_midnight(l + chrono::Duration::days(1))))
        }) {
            self.dav_fill_calendar(start, end);
        }
        cx.notify();
    }
}
