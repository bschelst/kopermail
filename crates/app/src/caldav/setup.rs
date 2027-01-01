// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Calendar > Calendars & contacts: add a CalDAV / CardDAV account (a server
//! url, or only the address and the app finds it), pick which calendars and address
//! books to show, change or remove it later. An imap or pop account can lend its login.

use lang::tr;
use gpui::{AppContext as _, Context, Entity, Window};
use gpui_kit::component::input::InputState;
use settings::{AccountKind, DavAccount, DavCollection};

use crate::state::Shell;

/// minutes between two syncs for a new account
pub(crate) const DEFAULT_REFRESH: u32 = 15;
const MAX_PASSWORD: usize = 1024;

pub(crate) struct FoundRow {
    pub coll: dav::Collection,
    pub on: bool,
}

pub struct DavForm {
    /// a new number for each search: a late answer of a other form or login is dropped
    pub(crate) search: u64,
    /// server, address, user name and linked account `found` belongs to
    pub(crate) found_for: [String; 4],
    pub server: Entity<InputState>,
    pub email: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    /// the mail account whose login is used
    pub linked: Option<String>,
    /// an existing dav account being changed
    pub editing: Option<String>,
    /// what the server has, with the ones to show switched on
    pub(crate) found: Vec<FoundRow>,
    pub busy: bool,
    pub error: Option<String>,
    pub refresh_mins: u32,
}

/// 0 is a form that did not search yet
static NEXT_SEARCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// (id, shown name, address, user, mail server) of the imap / pop accounts
pub(crate) fn mail_accounts(s: &settings::Settings) -> Vec<(String, String, String, String, String)> {
    s.accounts
        .iter()
        .filter_map(|a| {
            let (host, user) = match &a.kind {
                AccountKind::Imap { imap_host, username, .. } => (imap_host.clone(), username.clone()),
                AccountKind::Pop { pop_host, username, .. } => (pop_host.clone(), username.clone()),
                _ => return None,
            };
            let name = if a.address.is_empty() { a.name.clone() } else { a.address.clone() };
            Some((a.id.clone(), name, a.address.clone(), user, host))
        })
        .collect()
}

fn clean(s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.len() > max || s.chars().any(char::is_control) {
        return Err(tr!("A field is too long or has odd characters").into());
    }
    Ok(s.to_owned())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_owned()
}

fn kind_name(k: dav::Kind) -> &'static str {
    match k {
        dav::Kind::Cal => "cal",
        dav::Kind::Card => "card",
    }
}

/// The settings entry of a found collection (switched on or off).
pub(crate) fn pref_of(c: &dav::Collection, on: bool) -> DavCollection {
    DavCollection {
        url: c.url.clone(),
        kind: kind_name(c.kind).into(),
        name: c.name.clone(),
        color: c.color.clone().unwrap_or_default(),
        enabled: on,
        can_write: c.can_write,
        tokens: c.sync_token.is_some(),
    }
}

/// The collection again from what the settings keep (for the list of an account).
fn coll_of(p: &DavCollection) -> dav::Collection {
    dav::Collection {
        url: p.url.clone(),
        kind: if p.is_calendar() { dav::Kind::Cal } else { dav::Kind::Card },
        name: p.name.clone(),
        color: Some(p.color.clone()).filter(|c| !c.is_empty()),
        can_write: p.can_write,
        sync_token: p.tokens.then(String::new),
        ..dav::Collection::default()
    }
}

impl Shell {
    /// Open the form: a new account, or `edit` one (its collections listed).
    pub fn open_dav_form(&mut self, edit: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let a = edit.as_ref().and_then(|id| self.dav_account(id)).cloned().unwrap_or_default();
        let field = |hint: &str, v: &str, window: &mut Window, cx: &mut Context<Self>| {
            let (hint, v) = (hint.to_owned(), v.to_owned());
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(v))
        };
        let server = field(tr!("https://cloud.example.com/remote.php/dav (empty: found from the address)"), &a.server, window, cx);
        let email = field("you@example.com", &a.email, window, cx);
        let username = field(tr!("User name (empty: the address)"), &a.username, window, cx);
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(if edit.is_some() { tr!("Password (empty: keep the one in the keyring)") } else { tr!("Password or app password") })
                .masked(true)
        });
        server.update(cx, |s, cx| s.focus(window, cx));
        let found = a.collections.iter().map(|c| FoundRow { coll: coll_of(c), on: c.enabled }).collect();
        self.dav.form = Some(DavForm {
            search: 0,
            found_for: [
                a.server.clone(),
                a.email.clone(),
                a.username.clone(),
                if a.same_login { a.linked.clone() } else { String::new() },
            ],
            server,
            email,
            username,
            password,
            linked: Some(a.linked.clone()).filter(|l| a.same_login && !l.is_empty()),
            editing: edit,
            found,
            busy: false,
            error: None,
            refresh_mins: if a.id.is_empty() { DEFAULT_REFRESH } else { a.refresh_mins },
        });
        cx.notify();
    }

    /// "Use the login of" an imap / pop account: its address and user name go in.
    pub(crate) fn dav_form_link(&mut self, linked: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let info = linked.as_ref().and_then(|id| mail_accounts(&self.settings).into_iter().find(|m| &m.0 == id));
        let Some(f) = self.dav.form.as_mut() else { return };
        f.linked = linked;
        // a answer that still comes is for the login of before
        (f.search, f.busy) = (0, false);
        if let Some((_, _, address, user, _)) = info {
            let (email, username) = (f.email.clone(), f.username.clone());
            email.update(cx, |s, cx| s.set_value(address, window, cx));
            username.update(cx, |s, cx| s.set_value(user, window, cx));
        }
        cx.notify();
    }

    fn dav_form_error(&mut self, e: impl Into<String>) {
        if let Some(f) = self.dav.form.as_mut() {
            f.error = Some(e.into());
            f.busy = false;
        }
    }

    /// The password of the form: typed, the linked account's, or the kept one.
    fn dav_form_password(&self, cx: &gpui::App) -> Result<String, String> {
        let f = self.dav.form.as_ref().ok_or("no form")?;
        let typed = f.password.read(cx).value().to_string();
        if typed.len() > MAX_PASSWORD {
            return Err(tr!("That password is too long").into());
        }
        if let Some(l) = &f.linked {
            return vault::secret_get(&crate::accounts::imap_secret_name(l))
                .ok_or_else(|| tr!("That mail account has no password in the keyring").to_owned());
        }
        if !typed.is_empty() {
            return Ok(typed);
        }
        f.editing
            .as_ref()
            .and_then(|id| vault::secret_get(&super::secret_name(id)))
            .ok_or_else(|| tr!("Type the password").to_owned())
    }

    /// "Find calendars": discovery with what is typed.
    pub(crate) fn dav_discover(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.dav.form.as_ref() else { return };
        let read = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let (server, email, user) = (read(&f.server), read(&f.email), read(&f.username));
        let link = f.linked.clone().unwrap_or_default();
        let found_for = [&server, &email, &user, &link].map(|s| s.trim().to_owned());
        let mail_host = f
            .linked
            .as_ref()
            .and_then(|id| mail_accounts(&self.settings).into_iter().find(|m| &m.0 == id))
            .map(|m| m.4);
        let checked = (|| {
            let server = clean(&server, 2048)?;
            let email = clean(&email, 254)?;
            let user = clean(&user, 254)?;
            if server.is_empty() && !email.contains('@') {
                return Err(tr!("Type the server address, or your mail address to look it up").to_owned());
            }
            let url = if server.is_empty() { None } else { Some(dav::link::parse_typed(&server).map_err(|e| e.to_string())?) };
            let user = if user.is_empty() { email.clone() } else { user };
            if user.is_empty() {
                return Err(tr!("Type the user name").to_owned());
            }
            Ok((url, email, user))
        })();
        let (url, email, user) = match checked {
            Ok(v) => v,
            Err(e) => {
                self.dav_form_error(e);
                cx.notify();
                return;
            }
        };
        if self.demo {
            if let Some(f) = self.dav.form.as_mut() {
                f.found_for = found_for;
                f.found = super::demo::found().into_iter().map(|coll| FoundRow { coll, on: true }).collect();
                f.error = None;
            }
            cx.notify();
            return;
        }
        let password = match self.dav_form_password(cx) {
            Ok(p) => p,
            Err(e) => {
                self.dav_form_error(e);
                cx.notify();
                return;
            }
        };
        let search = NEXT_SEARCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(f) = self.dav.form.as_mut() {
            f.busy = true;
            f.error = None;
            f.search = search;
        }
        let start = dav::Start { url, email: Some(email).filter(|e| e.contains('@')), mail_host };
        let task = self.rt.spawn(async move {
            let client = dav::DavClient::new(dav::Login::new(user, password))?;
            dav::discover::discover(&client, &start).await
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                let Some(f) = shell.dav.form.as_mut().filter(|f| f.search == search) else { return };
                f.busy = false;
                match outcome {
                    Ok(Ok(found)) => {
                        f.found_for = found_for;
                        // what was on stays on, the new ones come on
                        let was: Vec<(String, bool)> = f.found.iter().map(|r| (r.coll.url.clone(), r.on)).collect();
                        f.found = found
                            .calendars
                            .into_iter()
                            .chain(found.address_books)
                            .map(|coll| {
                                let on = was.iter().find(|(u, _)| *u == coll.url).is_none_or(|(_, on)| *on);
                                FoundRow { coll, on }
                            })
                            .collect();
                    }
                    Ok(Err(e)) => f.error = Some(e.to_string()),
                    Err(e) => f.error = Some(tr!("crashed: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn dav_form_toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(r) = self.dav.form.as_mut().and_then(|f| f.found.get_mut(i)) {
            r.on = !r.on;
        }
        cx.notify();
    }

    /// Save the form as an account; the password to the keyring.
    pub(crate) fn dav_form_save(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.dav.form.as_ref() else { return };
        if f.found.is_empty() {
            self.dav_form_error(tr!("Find the calendars first"));
            cx.notify();
            return;
        }
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        let (server, email, username) = (read(&f.server), read(&f.email), read(&f.username));
        // else the password goes to a server that was found with a other login
        let link = f.linked.clone().unwrap_or_default();
        if [&server, &email, &username, &link].map(|s| s.as_str()) != f.found_for.each_ref().map(|s| s.trim()) {
            self.dav_form_error(tr!("The server or the login changed: find the calendars again"));
            cx.notify();
            return;
        }
        let typed = f.password.read(cx).value().to_string();
        let id = f.editing.clone().unwrap_or_else(new_id);
        let is_new = f.editing.is_none();
        if is_new && self.settings.dav.len() >= settings::MAX_DAV_ACCOUNTS {
            self.dav_form_error(tr!("That is the most calendar accounts"));
            cx.notify();
            return;
        }
        let name = dav::link::parse_typed(&server)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| email.clone());
        let collections: Vec<DavCollection> = f.found.iter().map(|r| pref_of(&r.coll, r.on)).collect();
        let account = DavAccount {
            id: id.clone(),
            name,
            server,
            email,
            username,
            linked: f.linked.clone().unwrap_or_default(),
            same_login: f.linked.is_some(),
            collections,
            refresh_mins: f.refresh_mins,
            // the form is for a server, a local one is made by dav_add_local
            local: false,
        };
        if f.linked.is_none() && !typed.is_empty() && !self.demo {
            if let Err(e) = vault::secret_set(&super::secret_name(&id), &typed) {
                self.dav_form_error(tr!("The password could not go into the keyring: {e}", e = e));
                cx.notify();
                return;
            }
        } else if f.linked.is_none() && is_new && !self.demo {
            self.dav_form_error(tr!("Type the password"));
            cx.notify();
            return;
        }
        // the copies of collections that went off are not kept
        let off: Vec<String> = self
            .dav_account(&id)
            .map(|old| {
                old.collections
                    .iter()
                    .filter(|c| c.enabled && !account.collections.iter().any(|n| n.url == c.url && n.enabled))
                    .map(|c| c.url.clone())
                    .collect()
            })
            .unwrap_or_default();
        for u in off {
            self.dav_forget(&u);
        }
        let entry = account.clone();
        self.update_settings(
            move |s| match s.dav.iter_mut().find(|a| a.id == entry.id) {
                Some(a) => *a = entry,
                None => s.dav.push(entry),
            },
            cx,
        );
        self.dav.form = None;
        self.dav.errors.remove(&id);
        self.notice = Some(tr!("Calendars and contacts added, they sync now").into());
        if self.demo {
            self.dav_refresh_views(cx);
        } else {
            self.dav_sync(&id, cx);
            self.dav_timer(cx);
        }
        cx.notify();
    }

    /// Remove an account after a question: its copies and password go too.
    pub(crate) fn dav_ask_remove(&mut self, id: String, cx: &mut Context<Self>) {
        let name = self.dav_account(&id).map(super::shown_name).unwrap_or_default();
        let local = self.dav_account(&id).is_some_and(|a| a.local);
        // a local one has no copy anywhere else: say that it is really gone
        let text = if local {
            tr!("Every event and contact in it is deleted. There is no copy on a server, \
             only a backup of Kopermail brings them back.")
        } else {
            tr!("Nothing changes on the server, only this app stops showing them.")
        };
        self.ask(
            tr!("Remove the calendars and contacts of {name}?", name = name),
            text,
            tr!("Remove"),
            true,
            move |s, cx| {
                let urls: Vec<String> = s
                    .dav_account(&id)
                    .map(|a| a.collections.iter().map(|c| c.url.clone()).collect())
                    .unwrap_or_default();
                for u in urls {
                    s.dav_forget(&u);
                }
                if !s.demo {
                    vault::secret_delete(&super::secret_name(&id));
                }
                let gone = id.clone();
                s.update_settings(move |st| st.dav.retain(|a| a.id != gone), cx);
                s.dav.errors.remove(&id);
                s.dav_refresh_views(cx);
            },
            cx,
        );
    }

    /// A calendar and address book "On this computer", one at most. They show in
    /// Calendar and People at once, new events and contacts go there.
    pub(crate) fn dav_add_local(&mut self, cx: &mut Context<Self>) {
        if self.settings.dav.iter().any(|a| a.local) {
            return;
        }
        if self.settings.dav.len() >= settings::MAX_DAV_ACCOUNTS {
            self.notice = Some(tr!("There are too many calendar accounts already").into());
            cx.notify();
            return;
        }
        let acct = settings::DavAccount::new_local(&new_id());
        let id = acct.id.clone();
        self.update_settings(move |st| st.dav.push(acct), cx);
        // the empty copies so the views have something to show at once
        let urls: Vec<String> = self
            .dav_account(&id)
            .map(|a| a.collections.iter().map(|c| c.url.clone()).collect())
            .unwrap_or_default();
        for u in urls {
            self.dav.colls.entry(u).or_default();
        }
        self.dav.last.insert(id, super::now());
        self.notice = Some(tr!("Calendar and contacts on this computer added").into());
        self.dav_refresh_views(cx);
        cx.notify();
    }

    /// The copies of the local collections, for a backup. Loaded from the store first:
    /// the calendar may not have been opened yet.
    pub(crate) fn dav_local_copies(&mut self) -> std::collections::BTreeMap<String, dav::CollState> {
        self.dav_load();
        self.settings
            .dav
            .iter()
            .filter(|a| a.local)
            .flat_map(|a| a.collections.iter().map(|c| c.url.clone()))
            .filter_map(|u| self.dav.colls.get(&u).map(|st| (u, st.clone())))
            .collect()
    }

    /// The local events and contacts of a backup into the local account here. What
    /// is here already stays as it is, only the missing ones come in. Returns how many.
    pub(crate) fn dav_restore_local(
        &mut self,
        targets: &[(String, String)],
        from: &std::collections::BTreeMap<String, dav::CollState>,
        cx: &mut Context<Self>,
    ) -> usize {
        self.dav_load();
        let mut added = 0;
        let mut changed = Vec::new();
        for (src, dst) in targets {
            // only local urls, a hand made backup can not write into a server copy
            if !src.starts_with(settings::LOCAL_SCHEME) || !dst.starts_with(settings::LOCAL_SCHEME) {
                continue;
            }
            let Some(st) = from.get(src) else { continue };
            let before = added;
            let here = self.dav.colls.entry(dst.clone()).or_default();
            for (href, item) in &st.items {
                // the item under the url of here: same name, the other collection
                let Some(name) = href.strip_prefix(src.as_str()) else { continue };
                if name.is_empty() || name.contains('/') {
                    continue;
                }
                let key = format!("{dst}{name}");
                if !here.items.contains_key(&key) {
                    here.items.insert(key, item.clone());
                    added += 1;
                }
            }
            // saved once each, and only when something came in
            if added > before && !changed.contains(dst) {
                changed.push(dst.clone());
            }
        }
        if !changed.is_empty()
            && let Some(store) = self.dav_store()
            && let Ok(mut s) = store.lock()
        {
            for u in &changed {
                if let Some(st) = self.dav.colls.get(u)
                    && let Err(e) = super::cache::save(&mut s, u, st, super::now())
                {
                    tracing::warn!("restore: the local calendar could not be kept: {e}");
                }
            }
        }
        self.dav_refresh_views(cx);
        added
    }

    /// How often an account syncs by itself.
    pub(crate) fn dav_form_refresh(&mut self, mins: u32, cx: &mut Context<Self>) {
        if let Some(f) = self.dav.form.as_mut() {
            f.refresh_mins = mins.min(settings::MAX_DAV_REFRESH);
        }
        cx.notify();
    }
}
