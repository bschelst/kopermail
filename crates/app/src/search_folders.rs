// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Search folders like outlook has them: a saved search shown as a folder. On a
//! microsoft account it is made on the server first (outlook shows it too), when that
//! is refused or the account is imap it runs on the cache. The definitions are kept in
//! the settings either way, so a folder exchange threw away can be made again.

use lang::tr;
use std::collections::HashSet;

use gpui::Context;
use mail::search_folders::{self as server, ServerFilter};
use outlook_core::MessageSummary;
use outlook_core::clock::unix_now as now;
use settings::{AccountKind, SearchFolder, SearchKind};
use store::LocalFilter;

use crate::search_run::still_there;
use crate::state::Shell;

/// selected_folder of a search folder: this and the id of its definition
pub const PREFIX: &str = "search:";
const DAY: i64 = 24 * 60 * 60;
/// mails asked of a server search folder at once
const SERVER_TOP: u32 = 200;

#[derive(Default)]
pub struct SearchFolderState {
    /// accounts whose "Search Folders" node is open
    pub open: HashSet<String>,
    pub dialog: Option<crate::views::search_folder_dialog::NewSearchFolder>,
    pub creating: bool,
    /// the shown server folder is still loading
    pub loading: bool,
    /// why the shown folder has nothing (refused, failed)
    pub error: Option<String>,
    /// the last answer of the server for the shown folder
    pub server_list: Vec<MessageSummary>,
    /// `removals_so_far` from before that answer was asked
    pub server_since: u64,
    /// the server could not be read: the shown folder runs on the cache this time
    pub local_view: bool,
}

/// The name a new folder gets, like outlook names them.
pub fn default_name(kind: SearchKind, terms: &[String], number: u32) -> String {
    let name = match kind {
        SearchKind::Unread => tr!("Unread mail").into(),
        SearchKind::Flagged => tr!("For follow up").into(),
        SearchKind::UnreadOrFlagged => tr!("Unread or for follow up").into(),
        SearchKind::Important => tr!("Important mail").into(),
        SearchKind::FromPeople => tr!("Mail from {terms}", terms = terms.join(", ")),
        SearchKind::ToMe => tr!("Sent directly to me").into(),
        SearchKind::Categorized => tr!("Categorized mail").into(),
        SearchKind::Large => tr!("Larger than {number} KB", number = number),
        SearchKind::Old => tr!("Older than {number} days", number = number),
        SearchKind::Attachments => tr!("Mail with attachments").into(),
        SearchKind::Words => tr!("Containing {terms}", terms = terms.join(", ")),
    };
    name.chars().take(settings::MAX_SEARCH_NAME).collect()
}

/// The filter on the server, None: this template only works on the cache. Large and
/// Old have no clean graph field (size) or would need a moving date, sent to me needs a
/// lambda on toRecipients that is not documented for search folders.
pub fn server_filter(def: &SearchFolder) -> Option<ServerFilter> {
    Some(match def.search_kind()? {
        SearchKind::Unread => ServerFilter::Unread,
        SearchKind::Flagged => ServerFilter::Flagged,
        SearchKind::UnreadOrFlagged => ServerFilter::UnreadOrFlagged,
        SearchKind::Important => ServerFilter::Important,
        SearchKind::FromPeople => ServerFilter::From(def.terms.clone()),
        SearchKind::Categorized => ServerFilter::Categorized,
        SearchKind::Attachments => ServerFilter::Attachments,
        SearchKind::Words => ServerFilter::SubjectWords(def.terms.clone()),
        SearchKind::ToMe | SearchKind::Large | SearchKind::Old => return None,
    })
}

/// The filter on the cache. `me` is the address of the account, `now` unix seconds.
pub fn local_filter(def: &SearchFolder, me: &str, now: i64) -> Option<LocalFilter> {
    Some(match def.search_kind()? {
        SearchKind::Unread => LocalFilter::Unread,
        SearchKind::Flagged => LocalFilter::Flagged,
        SearchKind::UnreadOrFlagged => LocalFilter::UnreadOrFlagged,
        SearchKind::Important => LocalFilter::Important,
        SearchKind::FromPeople => LocalFilter::From(def.terms.clone()),
        SearchKind::ToMe if me.is_empty() => return None,
        SearchKind::ToMe => LocalFilter::ToMe(me.to_owned()),
        SearchKind::Categorized => LocalFilter::Categorized,
        SearchKind::Large => LocalFilter::LargerThan(u64::from(def.number) * 1024),
        SearchKind::Old => LocalFilter::OlderThan(now - i64::from(def.number) * DAY),
        SearchKind::Attachments => LocalFilter::Attachments,
        SearchKind::Words => LocalFilter::Words(def.terms.clone()),
    })
}

/// A new definition id: letters and digits, not one in use.
fn new_id(taken: &[SearchFolder]) -> String {
    let base = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut n = 0u32;
    loop {
        let id = format!("sf{base:x}{n}");
        if !taken.iter().any(|f| f.id == id) {
            return id;
        }
        n += 1;
    }
}

/// The template has a filter the server knows.
pub(crate) fn kind_on_server(kind: SearchKind) -> bool {
    !matches!(kind, SearchKind::ToMe | SearchKind::Large | SearchKind::Old)
}

/// The server can hold search folders for this kind of account (the session is graph).
pub(crate) fn server_account(kind: &AccountKind) -> bool {
    matches!(kind, AccountKind::Microsoft | AccountKind::Personal)
}

impl Shell {
    /// The shown folder is a search folder.
    pub(crate) fn in_search_folder(&self) -> bool {
        self.selected_folder
            .as_deref()
            .is_some_and(|f| f.starts_with(PREFIX))
    }

    pub(crate) fn shown_search_folder(&self) -> Option<&SearchFolder> {
        let id = self.selected_folder.as_deref()?.strip_prefix(PREFIX)?;
        self.settings.search_folders.iter().find(|f| f.id == id)
    }

    pub(crate) fn search_folders_of(&self, account: &str) -> Vec<&SearchFolder> {
        self.settings
            .search_folders
            .iter()
            .filter(|f| f.account == account)
            .collect()
    }

    fn my_address(&self) -> String {
        self.account
            .as_ref()
            .map(|a| a.1.clone())
            .unwrap_or_default()
    }

    /// The list of the shown search folder: the server answer (fresh from the cache where
    /// it is there), or the filter on the cache.
    pub(crate) fn reload_search_folder(&mut self) {
        let def = self.shown_search_folder().cloned();
        let Ok(store) = self.store.lock() else { return };
        self.folders = crate::folder_labels::labeled(store.folders().unwrap_or_default(), &self.active_id, &self.settings.general.folder_labels, &mut self.folder_real);
        self.inbox_id = store.folder_by_rank(0).ok().flatten();
        self.other_summary = None;
        self.empty_why = None;
        self.thread_counts.clear();
        self.conv_children.clear();
        let Some(def) = def else {
            drop(store);
            self.messages.clear();
            return;
        };
        self.messages = if def.server_id.is_some() && !self.search_folders.local_view {
            server_rows(&store, self.search_folders.server_list.clone(), self.search_folders.server_since)
        } else {
            match local_filter(&def, &self.my_address(), now()) {
                Some(f) => store.filtered(&f, self.shown_limit()).unwrap_or_else(|e| {
                    tracing::warn!("search folder on the cache failed: {e}");
                    Vec::new()
                }),
                None => Vec::new(),
            }
        };
        drop(store);
        self.apply_list_view();
    }

    /// Show a search folder of any account in the list.
    pub(crate) fn open_search_folder(&mut self, account: &str, id: &str, cx: &mut Context<Self>) {
        if account != self.active_id {
            self.switch_account(account, cx);
            // the account could not be opened
            if account != self.active_id {
                return;
            }
        }
        self.search_folders.server_list.clear();
        self.search_folders.local_view = false;
        self.search_folders.error = None;
        self.search_folders.loading = false;
        self.select_folder(format!("{PREFIX}{id}"));
        if let Some(def) = self.shown_search_folder().cloned()
            && def.server_id.is_some()
        {
            self.fetch_server_search(def, true, cx);
        }
        cx.notify();
    }

    fn fetch_server_search(&mut self, def: SearchFolder, may_remake: bool, cx: &mut Context<Self>) {
        let Some(sid) = def.server_id.clone() else {
            return;
        };
        let Some(h) = self.handle.clone().filter(|_| !self.demo) else {
            self.show_cache_instead(tr!("not signed in"), cx);
            return;
        };
        self.search_folders.loading = true;
        let shown = format!("{PREFIX}{}", def.id);
        let since = self.removals_so_far();
        let task = self
            .rt
            .spawn(async move { server::messages(&h, &sid, SERVER_TOP).await });
        cx.spawn(async move |this, cx| {
            let out = match task.await {
                Ok(r) => r,
                Err(e) => Err(anyhow::anyhow!("the search folder call crashed: {e}")),
            };
            let _ = this.update(cx, |s, cx| {
                if s.selected_folder.as_deref() != Some(shown.as_str()) {
                    return;
                }
                s.search_folders.loading = false;
                match out {
                    Ok(list) => {
                        let known: Vec<MessageSummary> = list
                            .iter()
                            .filter(|m| !m.folder_id.is_empty())
                            .cloned()
                            .collect();
                        s.with_store(|st| {
                            // also not what is still on its way out
                            let known = still_there(st, known, since);
                            st.upsert_messages(&known)
                        });
                        s.search_folders.server_list = list;
                        s.search_folders.server_since = since;
                        s.reload_from_store();
                    }
                    Err(e) if server::gone(&e) && may_remake => {
                        tracing::info!("search folder gone on the server, made again");
                        s.remake_on_server(def, cx);
                    }
                    Err(e) => s.show_cache_instead(&format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The server could not give the list: the same search on the cache for now.
    fn show_cache_instead(&mut self, why: &str, cx: &mut Context<Self>) {
        tracing::info!("search folder: server list failed, the cache is used: {why}");
        self.search_folders.local_view = true;
        self.notice =
            Some(tr!("The server search folder could not be read, showing cached mail").into());
        self.reload_from_store();
        cx.notify();
    }

    /// Exchange dropped it (45 days unused): make it again from the saved definition.
    /// When that fails too it becomes a local one.
    fn remake_on_server(&mut self, def: SearchFolder, cx: &mut Context<Self>) {
        let (Some(filter), Some(h)) = (server_filter(&def), self.handle.clone()) else {
            self.make_local(&def.id, cx);
            return;
        };
        self.search_folders.loading = true;
        let name = def.name.clone();
        let task = self
            .rt
            .spawn(async move { server::create(&h, &name, &filter).await });
        cx.spawn(async move |this, cx| {
            let out = task.await.unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
            let _ = this.update(cx, |s, cx| {
                s.search_folders.loading = false;
                match out {
                    Ok(sid) => {
                        let id = def.id.clone();
                        s.update_settings(
                            |st| {
                                if let Some(f) = st.search_folders.iter_mut().find(|f| f.id == id) {
                                    f.server_id = Some(sid.clone());
                                }
                            },
                            cx,
                        );
                        let fresh = s
                            .settings
                            .search_folders
                            .iter()
                            .find(|f| f.id == def.id)
                            .cloned();
                        if let Some(fresh) = fresh
                            && s.in_search_folder()
                        {
                            s.fetch_server_search(fresh, false, cx);
                        }
                    }
                    Err(e) => {
                        tracing::info!("search folder could not be made again: {e:#}");
                        s.make_local(&def.id, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A server folder that is no more: from now on it runs on the cache.
    fn make_local(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.update_settings(
            |st| {
                if let Some(f) = st.search_folders.iter_mut().find(|f| f.id == id) {
                    f.server_id = None;
                }
            },
            cx,
        );
        self.notice =
            Some(tr!("The search folder is gone on the server, it runs on the cached mail now").into());
        self.reload_from_store();
    }

    /// Save a new search folder: on the server when the account and the template allow
    /// it, else (or when the server says no) only here.
    pub(crate) fn create_search_folder(&mut self, def: SearchFolder, cx: &mut Context<Self>) {
        let mut def = def;
        def.id = new_id(&self.settings.search_folders);
        def.server_id = None;
        let Some(clean) = settings::clean_search_folder(def) else {
            self.notice = Some(tr!("That search folder can not be saved").into());
            return;
        };
        let on_server = !self.demo && server_account(&self.kind_of(&clean.account));
        let handle = self.handle_for(&clean.account).filter(|_| on_server);
        let (Some(filter), Some(h)) = (server_filter(&clean), handle) else {
            self.save_search_folder(clean, None, cx);
            return;
        };
        self.search_folders.creating = true;
        let name = clean.name.clone();
        let task = self
            .rt
            .spawn(async move { server::create(&h, &name, &filter).await });
        cx.spawn(async move |this, cx| {
            let out = task.await.unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
            let _ = this.update(cx, |s, cx| {
                s.search_folders.creating = false;
                match out {
                    Ok(sid) => s.save_search_folder(clean, Some(sid), cx),
                    Err(e) => {
                        tracing::info!("search folder not made on the server: {e:#}");
                        s.save_search_folder(clean, None, cx);
                        s.notice = Some(
                            tr!("The server did not take the search folder, it is saved here and \
                             searches the cached mail")
                                .into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_search_folder(
        &mut self,
        def: SearchFolder,
        server_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let local = server_id.is_none();
        let (account, id) = (def.account.clone(), def.id.clone());
        let def = SearchFolder { server_id, ..def };
        self.update_settings(|st| st.search_folders.push(def), cx);
        if !self.settings.search_folders.iter().any(|f| f.id == id) {
            self.notice = Some(tr!("No room for more search folders on this account").into());
            return;
        }
        self.notice = Some(if local {
            tr!("Search folder saved, it searches the cached mail").into()
        } else {
            tr!("Search folder made on the server").into()
        });
        self.search_folders.open.insert(account.clone());
        self.open_search_folder(&account, &id, cx);
    }

    /// Ask, then remove it here and on the server. The mails stay where they are.
    pub(crate) fn ask_delete_search_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(def) = self.settings.search_folders.iter().find(|f| f.id == id) else {
            return;
        };
        let text = if def.server_id.is_some() {
            tr!("\"{name}\" goes away, also on the server. The mails in it stay in their own folders.", name = def.name)
        } else {
            tr!("\"{name}\" goes away. The mails in it stay in their own folders.", name = def.name)
        };
        self.ask(
            tr!("Delete search folder"),
            text,
            tr!("Delete"),
            true,
            move |s, cx| s.delete_search_folder(&id, cx),
            cx,
        );
    }

    fn delete_search_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(def) = self
            .settings
            .search_folders
            .iter()
            .find(|f| f.id == id)
            .cloned()
        else {
            return;
        };
        let shown = self.shown_search_folder().is_some_and(|f| f.id == id);
        let gone = id.to_owned();
        self.update_settings(|st| st.search_folders.retain(|f| f.id != gone), cx);
        if shown {
            match self.inbox_id.clone() {
                Some(inbox) => self.select_folder(inbox),
                None => self.messages.clear(),
            }
        }
        if let (Some(sid), Some(h)) = (def.server_id, self.handle_for(&def.account))
            && !self.demo
        {
            self.server_via(
                h,
                tr!("Deleting the search folder on the server"),
                move |h| async move { server::delete(&h, &sid).await },
                |_, _, _| {},
                cx,
            );
        }
        cx.notify();
    }

    /// The text of the list when a search folder shows nothing.
    pub(crate) fn search_folder_hint(&self) -> Option<String> {
        if !self.in_search_folder() {
            return None;
        }
        let def = self.shown_search_folder()?;
        Some(if self.search_folders.loading {
            tr!("Loading the search folder...").into()
        } else if let Some(e) = &self.search_folders.error {
            e.clone()
        } else if def.search_kind() == Some(SearchKind::ToMe) && self.my_address().is_empty() {
            tr!("The address of this account is not known yet, sign in first.").into()
        } else {
            tr!("No mail matches this search folder.").into()
        })
    }

    /// The title of the list for a search folder.
    pub(crate) fn search_folder_title(&self) -> Option<String> {
        self.shown_search_folder().map(|f| f.name.clone())
    }
}

/// The answer of the server as the list shows it: like the cache has the mails now, and
/// without what was moved or deleted. The cache first, a moved mail can be there already in
/// its new folder.
fn server_rows(store: &store::Store, list: Vec<MessageSummary>, since: u64) -> Vec<MessageSummary> {
    let now = list
        .into_iter()
        .map(|m| store.message(&m.id).ok().flatten().unwrap_or(m))
        .collect();
    still_there(store, now, since)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_list_follows_the_cache() {
        let mail = |id: &str, folder: &str| MessageSummary {
            id: id.into(),
            folder_id: folder.into(),
            ..Default::default()
        };
        let mut s = store::Store::open_in_memory().unwrap();
        let answer = vec![mail("a", "inbox"), mail("b", "inbox"), mail("c", "inbox")];
        s.upsert_messages(&answer).unwrap();
        let since = s.removals_so_far();
        // a is deleted, b moved and synced in its new folder, c is not in the cache
        for id in ["a", "b", "c"] {
            s.remove_message(id).unwrap();
            s.removal_done(id).unwrap();
        }
        s.upsert_messages(&[mail("b", "other")]).unwrap();
        let rows = server_rows(&s, [answer, vec![mail("d", "inbox")]].concat(), since);
        let got: Vec<_> = rows.iter().map(|m| (m.id.as_str(), m.folder_id.as_str())).collect();
        assert_eq!(got, [("b", "other"), ("d", "inbox")]);
    }

    fn def(kind: SearchKind) -> SearchFolder {
        SearchFolder {
            id: "sf1".into(),
            account: "primary".into(),
            name: "x".into(),
            kind: kind.key().into(),
            terms: vec!["a@b.com".into()],
            number: 100,
            server_id: None,
        }
    }

    #[test]
    fn only_filterable_templates_go_to_the_server() {
        for k in SearchKind::ALL {
            let on_server = server_filter(&def(k)).is_some();
            let expected = !matches!(k, SearchKind::ToMe | SearchKind::Large | SearchKind::Old);
            assert_eq!(on_server, expected, "{k:?}");
            // every template works on the cache
            assert!(local_filter(&def(k), "me@x.com", 0).is_some(), "{k:?}");
        }
        assert!(local_filter(&def(SearchKind::ToMe), "", 0).is_none());
        assert_eq!(
            local_filter(&def(SearchKind::Large), "", 0),
            Some(LocalFilter::LargerThan(100 * 1024))
        );
        assert_eq!(
            local_filter(&def(SearchKind::Old), "", 1000 * DAY),
            Some(LocalFilter::OlderThan(900 * DAY))
        );
    }

    #[test]
    fn names_and_ids() {
        assert_eq!(
            default_name(SearchKind::Large, &[], 100),
            "Larger than 100 KB"
        );
        assert_eq!(
            default_name(SearchKind::FromPeople, &["a@b.c".into(), "d@e.f".into()], 0),
            "Mail from a@b.c, d@e.f"
        );
        let id = new_id(&[]);
        assert!(id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric()));
    }
}
