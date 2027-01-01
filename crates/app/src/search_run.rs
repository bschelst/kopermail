// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Local mail search while typing: waits a moment until the typing stops and runs the
//! query on the tokio side, so a big cache does not stall the window per key. An answer
//! of an older query (the user typed on) is thrown away.

use lang::tr;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::Context;
use outlook_core::MessageSummary;
use settings::SearchScope;
use store::{ReaderSpec, Store};

use crate::row_owner::{real_id, row_of, rows_after_switch};
use crate::search_gone::split_gone;
use crate::state::Shell;

/// quiet time after the last key before the cache is searched
const DEBOUNCE: Duration = Duration::from_millis(180);
/// how long after a search lost in a page load the second try comes, the same wait as
/// the to do list (a page load takes some seconds)
pub(crate) const SEARCH_RETRY_AFTER: Duration = Duration::from_secs(4);

/// The server search. When the session loaded outlook again during the call (token
/// over, a parked tab that woke up) the call is lost, not refused: once more then.
pub(crate) async fn server_search(
    h: &session::SessionHandle,
    text: &str,
    folder: Option<&str>,
) -> anyhow::Result<Vec<MessageSummary>> {
    retry_once(SEARCH_RETRY_AFTER, || mail::folders::search(h, text, 100, folder)).await
}

/// Runs `call`, and one time more after `wait` when the first one was lost in a page
/// load. A real refusal (403, bad query) is not tried again.
pub(crate) async fn retry_once<T, F, Fut>(wait: Duration, mut call: F) -> anyhow::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    match call().await {
        Err(e) if crate::session_lost::search_lost(&e) => {
            tracing::info!("call lost in a page load, trying again: {e:#}");
            tokio::time::sleep(wait).await;
            call().await
        }
        r => r,
    }
}

/// Numbers the searches; only the newest one may show its result.
#[derive(Debug, Default)]
pub struct SearchTicket {
    newest: u64,
}

impl SearchTicket {
    /// A new search, every older one is stale from now on.
    pub fn next(&mut self) -> u64 {
        self.newest = self.newest.wrapping_add(1);
        self.newest
    }

    pub fn is_current(&self, ticket: u64) -> bool {
        ticket == self.newest
    }
}

/// The own read-only connection of the search, kept between searches so its page
/// cache stays warm. Made new when the cache file changed (other account active).
#[derive(Default, Clone)]
pub struct SearchReader(Arc<Mutex<Option<(PathBuf, Store)>>>);

impl SearchReader {
    /// None when the reader cannot open, the caller falls back to the shared store.
    fn search(
        &self,
        spec: &ReaderSpec,
        text: &str,
        folder: Option<&str>,
    ) -> Option<Vec<MessageSummary>> {
        let mut slot = self.0.lock().ok()?;
        let fresh = slot.as_ref().map(|(p, _)| p.as_path()) != Some(spec.path());
        if fresh {
            match spec.open() {
                Ok(reader) => *slot = Some((spec.path().to_path_buf(), reader)),
                Err(e) => {
                    tracing::warn!("search reader: {e}");
                    *slot = None;
                    return None;
                }
            }
        }
        crate::search_ops::run_local(&slot.as_ref()?.1, text, folder).ok()
    }
}

/// One local search, on a worker thread. The shared store is locked only for a
/// moment to see which cache file is active (or for the in-memory demo cache).
fn search_cache(
    shared: &Arc<Mutex<Store>>,
    reader: &SearchReader,
    text: &str,
    folder: Option<&str>,
) -> Option<Vec<MessageSummary>> {
    let t = std::time::Instant::now();
    let spec = shared.lock().ok()?.reader_spec();
    let hits = spec
        .and_then(|spec| reader.search(&spec, text, folder))
        .or_else(|| {
            let s = shared.lock().ok()?;
            Some(crate::search_ops::run_local(&s, text, folder).unwrap_or_default())
        });
    tracing::debug!("local search in {} ms", t.elapsed().as_millis());
    hits
}

/// The scope the box really uses. All with one account is the mailbox, Current folder
/// without a real folder open (a search folder) too. In All inboxes the mails of
/// more accounts are on screen, so the current folder or mailbox is all of them: a
/// search there in only the open account missed the rest
pub(crate) fn effective_scope(
    chosen: SearchScope,
    has_others: bool,
    real_folder: bool,
    combined: bool,
) -> SearchScope {
    match chosen {
        _ if combined && has_others => SearchScope::All,
        SearchScope::All if !has_others => SearchScope::Mailbox,
        SearchScope::Folder if !real_folder => SearchScope::Mailbox,
        s => s,
    }
}

/// The hits of the other accounts (scope All mailboxes), as rows while `open` is open.
fn search_others(
    others: &[(String, Arc<Mutex<Store>>)],
    open: &str,
    text: &str,
) -> Vec<MessageSummary> {
    let mut out = Vec::new();
    for (id, store) in others {
        let Ok(s) = store.lock() else {
            continue;
        };
        let hits = crate::search_ops::run_local(&s, text, None).unwrap_or_default();
        out.extend(hits.into_iter().map(|m| row_of(id, open, m)));
    }
    out
}

/// The own hits and the ones of other accounts in one list, newest first, at most
/// one page.
pub(crate) fn merge_hits(
    own: Vec<MessageSummary>,
    others: Vec<MessageSummary>,
) -> Vec<MessageSummary> {
    let mut seen: HashSet<String> = own.iter().map(|m| m.id.clone()).collect();
    let mut all = own;
    for m in others {
        if seen.insert(m.id.clone()) {
            all.push(m);
        }
    }
    all.sort_by_key(|m| std::cmp::Reverse(m.received));
    all.truncate(store::MAX_PAGE as usize);
    all
}

/// The hits of a server without what the user moved or deleted, see Store::still_there.
pub(crate) fn still_there(store: &store::Store, hits: Vec<MessageSummary>, since: u64) -> Vec<MessageSummary> {
    store.still_there(&hits, since).unwrap_or_else(|e| {
        tracing::warn!("a deleted mail can show in the search: {e}");
        hits
    })
}

impl Shell {
    /// The other accounts a search with scope All mailboxes looks in: with a group
    /// picked only its accounts, in All inboxes the accounts that list shows
    fn search_other_ids(&self) -> Vec<String> {
        let combined = self.combined_open();
        self.others
            .iter()
            .filter(|o| !self.hidden_account(&o.id))
            .filter(|o| if combined { self.in_combined(&o.id) } else { self.in_group_scope(&o.id) })
            .map(|o| o.id.clone())
            .collect()
    }

    /// Enter with scope All mailboxes: the server of every other work or outlook.com
    /// account is asked too. Before only the open account went to its server, the
    /// others were only searched in the cache here, so a mail that was never fetched
    /// in them was not found and "the server found 0" was wrong
    pub(crate) fn search_other_servers(&mut self, asked: &str, cx: &mut Context<Self>) {
        if self.search_scope() != SearchScope::All {
            return;
        }
        let open = self.active_id.clone();
        let ticket = self.server_gen;
        let ids = self.search_other_ids();
        let wanted: Vec<_> = self
            .others
            .iter()
            .filter(|o| ids.contains(&o.id) && !o.kind.is_mail_server())
            .collect();
        // a account without session (not signed in) is counted, not silent skipped
        let missed = wanted.iter().filter(|o| o.handle.is_none()).count();
        let targets: Vec<(String, session::SessionHandle)> = wanted
            .iter()
            .filter_map(|o| Some((o.id.clone(), o.handle.clone()?)))
            .collect();
        if targets.is_empty() && missed == 0 {
            return;
        }
        self.server_more = Some(crate::search_ops::OtherServers {
            asked: asked.to_owned(),
            missed,
            pending: targets.len(),
            ..Default::default()
        });
        for (id, handle) in targets {
            let (text, asked, open) = (asked.to_owned(), asked.to_owned(), open.clone());
            let (failed, name) = (asked.clone(), self.account_name(&id));
            let since = self
                .store_for(&id)
                .and_then(|s| s.lock().ok().map(|s| s.removals_so_far()))
                .unwrap_or(u64::MAX);
            self.server_via_or(
                handle,
                tr!("Search in an other mailbox"),
                move |h| async move { server_search(&h, &text, None).await },
                move |shell, hits: Vec<MessageSummary>, cx| {
                    // a earlier Enter, the box changed or an other account was opened
                    if shell.server_gen != ticket
                        || shell.search.read(cx).value().trim() != asked
                        || shell.active_id != open
                    {
                        // still one less to wait for, else the spinner kept turning
                        shell.other_server_answer(ticket, &asked, Some((0, 0)));
                        return;
                    }
                    // without what was deleted or moved there while its server looked
                    let (hits, gone) = match shell.store_for(&id).as_ref().map(|s| s.lock()) {
                        Some(Ok(s)) => split_gone(&s, hits, since),
                        _ => (hits, Vec::new()),
                    };
                    shell.hits_left_out(&id, gone);
                    tracing::info!("Search: {} found on the server of an other account", hits.len());
                    let rows: Vec<MessageSummary> =
                        hits.into_iter().map(|m| row_of(&id, &open, m)).collect();
                    let known: HashSet<String> =
                        shell.search_results.iter().flatten().map(|m| m.id.clone()).collect();
                    let new = rows.iter().filter(|m| !known.contains(&m.id)).count();
                    shell.other_server_answer(ticket, &asked, Some((rows.len(), new)));
                    let own = shell.search_results.take().unwrap_or_default();
                    shell.show_results(Some(merge_hits(own, rows)));
                    shell.server_search = true;
                    cx.notify();
                },
                move |shell, _| {
                    if shell.server_gen != ticket {
                        return;
                    }
                    // server_via_or put a notice already, this one says which mailbox
                    shell.notice = Some(tr!("The server search in {name} failed", name = name));
                    shell.other_server_answer(ticket, &failed, None);
                },
                cx,
            );
        }
    }

    /// The scope the box really uses, see effective_scope.
    pub(crate) fn search_scope(&self) -> SearchScope {
        effective_scope(
            self.settings.mail.search_scope,
            !self.others.is_empty(),
            self.scope_folder().is_some(),
            self.combined_open(),
        )
    }

    /// Is All inboxes open (the mails of more accounts in one list)?
    pub(crate) fn combined_open(&self) -> bool {
        self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES)
    }

    /// The open folder when it is a real folder of this account.
    pub(crate) fn scope_folder(&self) -> Option<String> {
        let id = self.selected_folder.as_ref()?;
        self.folders.iter().any(|f| &f.id == id).then(|| id.clone())
    }

    /// A new scope from the list in the box: kept in the settings, the search runs again.
    pub(crate) fn set_search_scope(&mut self, scope: SearchScope, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.mail.search_scope = scope, cx);
        let text = self.search.read(cx).value().trim().to_owned();
        if !text.is_empty() {
            self.server_search = false;
            self.gone_hits.clear();
            self.search_in_background(text, None, cx);
        }
        cx.notify();
    }

    /// The folder the server search stays in: the scope is Current folder and it is a
    /// outlook account. A mail server keeps the search over all, the hits are filtered after
    pub(crate) fn server_scope_folder(&self) -> Option<String> {
        let outlook = !self.kind_of(&self.active_id).is_mail_server();
        (outlook && self.search_scope() == SearchScope::Folder)
            .then(|| self.scope_folder())
            .flatten()
    }

    /// What a server answer shows with the scope: only the open folder, or with the
    /// hits of the other accounts that the local search found already.
    pub(crate) fn scoped_server_hits(&self, hits: Vec<MessageSummary>) -> Vec<MessageSummary> {
        match (self.search_scope(), self.scope_folder()) {
            (SearchScope::Folder, Some(f)) => {
                hits.into_iter().filter(|m| m.folder_id == f).collect()
            }
            (SearchScope::All, _) => {
                let others: Vec<MessageSummary> = self
                    .search_results
                    .iter()
                    .flatten()
                    .filter(|m| self.other_owner(&m.id).is_some())
                    .cloned()
                    .collect();
                merge_hits(hits, others)
            }
            _ => hits,
        }
    }

    /// The text while the server looks, it says where.
    pub(crate) fn server_search_notice(&self) -> String {
        match self.search_scope() {
            SearchScope::Folder => tr!("Searching this folder on the server...").into(),
            _ => tr!("Searching the whole mailbox...").into(),
        }
    }

    /// A hit of another account (scope All mailboxes) opens in its account, the
    /// results stay. False when the mail is of the open account.
    pub(crate) fn open_hit_of_other(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.search_results.is_none() {
            return false;
        }
        let Some(owner) = self.other_owner(id) else {
            return false;
        };
        // the switch empties the results, so they wait here
        let (results, server) = (self.search_results.take(), self.server_search);
        let gone = std::mem::take(&mut self.gone_hits);
        let combined = self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES);
        let was = self.active_id.clone();
        self.switch_account(&owner, cx);
        if combined {
            // stay in All inboxes, else Exit search ends in an other folder
            self.selected_folder = Some(crate::accounts::ALL_INBOXES.to_owned());
            self.reload_from_store();
        }
        self.show_results(results.map(|r| rows_after_switch(r, &was, &self.active_id)));
        self.server_search = server;
        self.gone_hits = gone;
        self.open_message_here(real_id(id).to_owned(), cx);
        true
    }

    /// Out of search, the box itself as it is: the results, the server flag, the AI
    /// line and the found mails of the AI panel go.
    pub(crate) fn leave_search_state(&mut self) {
        self.search_ticket.next();
        self.show_results(None);
        self.gone_hits.clear();
        self.server_search = false;
        self.server_searching = None;
        self.server_outcome = None;
        self.search_ai.pending = None;
        self.ai.results = None;
    }

    /// Exit search like outlook: the box empty, the folder back in the list.
    pub(crate) fn exit_search(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.search_ai.busy {
            self.search_ai_stop(cx);
        }
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.global = None;
        self.leave_search_state();
        cx.notify();
    }

    /// The search box changed: the global hits (in memory) at once, the mail search
    /// after DEBOUNCE off the ui thread.
    pub(crate) fn search_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_owned();
        // the panel of people and meetings gets only the plain words
        self.global_search(&crate::search_ops::plain_words(&text));
        self.server_search = false;
        self.gone_hits.clear();
        // the line of the server is for the text it was asked, typing makes it old
        self.server_outcome = None;
        // an edit makes the AI line a normal search again
        self.search_ai.drop_pending_unless(&text);
        if text.is_empty() {
            self.leave_search_state();
            return;
        }
        self.search_in_background(text, Some(DEBOUNCE), cx);
    }

    /// Search the box text again after the cache changed (sync, delete, move), off the
    /// ui thread too. The old hits stay on screen until the new ones are there.
    pub(crate) fn search_again(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().trim().to_owned();
        if text.is_empty() || self.server_search {
            return;
        }
        self.search_in_background(text, None, cx);
    }

    pub(crate) fn search_in_background(
        &mut self,
        text: String,
        wait: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        let ticket = self.search_ticket.next();
        // in an opened .pst the file is searched, not the cache
        if self.in_pst() {
            self.pst_search(text, ticket, cx);
            return;
        }
        let (store, reader, rt) = (
            self.store.clone(),
            self.search_reader.clone(),
            self.rt.clone(),
        );
        let account = self.active_id.clone();
        let scope = self.search_scope();
        let folder = (scope == SearchScope::Folder)
            .then(|| self.scope_folder())
            .flatten();
        let others: Vec<(String, Arc<Mutex<Store>>)> = if scope == SearchScope::All {
            let ids = self.search_other_ids();
            self.others
                .iter()
                .filter(|o| ids.contains(&o.id))
                .map(|o| (o.id.clone(), o.store.clone()))
                .collect()
        } else {
            Vec::new()
        };
        cx.spawn(async move |this, cx| {
            if let Some(wait) = wait {
                cx.background_executor().timer(wait).await;
                let still = this.update(cx, |s, _| s.search_ticket.is_current(ticket));
                if !matches!(still, Ok(true)) {
                    return;
                }
            }
            let asked = text.clone();
            let open = account.clone();
            let job = rt.spawn_blocking(move || {
                let own = search_cache(&store, &reader, &text, folder.as_deref())?;
                Some(merge_hits(own, search_others(&others, &open, &text)))
            });
            let Ok(Some(hits)) = job.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                // typed on, cleared or a server search came in meanwhile: not ours anymore
                let same = s.search.read(cx).value().trim() == asked;
                if s.search_ticket.is_current(ticket) && !s.server_search && same {
                    // an other account can be open by now
                    let hits = rows_after_switch(hits, &account, &s.active_id);
                    // what left the rows of before is not for these, the cache has it when it is back
                    s.gone_hits.clear();
                    s.show_results(Some(hits));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MessageSummary, SearchScope, SearchTicket, effective_scope, merge_hits, real_id, retry_once,
        row_of,
    };
    use std::cell::Cell;
    use std::time::Duration;

    fn run<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(f)
    }

    /// counts the calls, the answers come in order
    fn calls(answers: Vec<Result<u32, &'static str>>) -> (anyhow::Result<u32>, usize) {
        let n = Cell::new(0);
        let r = run(retry_once(Duration::ZERO, || {
            let i = n.get();
            n.set(i + 1);
            let a = answers[i.min(answers.len() - 1)];
            async move { a.map_err(|e| anyhow::anyhow!("{e}")) }
        }));
        (r, n.get())
    }

    #[test]
    fn a_search_lost_in_a_page_load_goes_once_more() {
        let lost = "Runtime.evaluate failed: devtools: Inspected target navigated or closed";
        let (r, n) = calls(vec![Err(lost), Ok(7)]);
        assert_eq!((r.unwrap(), n), (7, 2));
        // twice lost: one retry, then the error
        let (r, n) = calls(vec![Err(lost), Err(lost)]);
        assert!(r.is_err() && n == 2);
        // refused is refused, no second try
        let (r, n) = calls(vec![Err("search gave http 403: {}"), Ok(1)]);
        assert!(r.is_err() && n == 1);
        let (r, n) = calls(vec![Ok(3)]);
        assert_eq!((r.unwrap(), n), (3, 1));
    }

    /// like `calls`, but the error is the hung page with a context on top, as the
    /// session gives it back after it reloaded the page
    fn hung_then(second: Result<u32, &'static str>) -> (anyhow::Result<u32>, usize) {
        let n = Cell::new(0);
        let r = run(retry_once(Duration::ZERO, || {
            let i = n.get();
            n.set(i + 1);
            async move {
                if i == 0 {
                    Err(anyhow::anyhow!("Runtime.evaluate timed out").context("mail text"))
                } else {
                    second.map_err(|e| anyhow::anyhow!("{e}"))
                }
            }
        }));
        (r, n.get())
    }

    #[test]
    fn a_hung_search_goes_once_more() {
        let (r, n) = hung_then(Ok(5));
        assert_eq!((r.unwrap(), n), (5, 2));
        // hung again: still only the one retry
        let (r, n) = hung_then(Err("Runtime.evaluate timed out"));
        assert!(r.is_err() && n == 2);
    }

    #[test]
    fn a_server_text_with_timed_out_is_not_tried_again() {
        let (r, n) = calls(vec![Err("search gave http 504: the request timed out"), Ok(1)]);
        assert!(r.is_err() && n == 1);
    }

    #[test]
    fn all_inboxes_searches_every_account_it_shows() {
        for chosen in [SearchScope::Folder, SearchScope::Mailbox, SearchScope::All] {
            assert_eq!(effective_scope(chosen, true, false, true), SearchScope::All);
        }
        // one account only: there is nothing more to search
        assert_eq!(
            effective_scope(SearchScope::Mailbox, false, false, true),
            SearchScope::Mailbox
        );
        // a normal folder keeps the choice
        assert_eq!(
            effective_scope(SearchScope::Mailbox, true, true, false),
            SearchScope::Mailbox
        );
        assert_eq!(
            effective_scope(SearchScope::Folder, true, true, false),
            SearchScope::Folder
        );
        assert_eq!(
            effective_scope(SearchScope::Folder, true, false, false),
            SearchScope::Mailbox
        );
        assert_eq!(
            effective_scope(SearchScope::All, false, true, false),
            SearchScope::Mailbox
        );
    }

    fn mail(id: &str, received: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            received,
            ..Default::default()
        }
    }

    #[test]
    fn hits_of_other_accounts_merge_newest_first() {
        let own = vec![mail("a", 10), mail("b", 30)];
        // an id of the own ones in an other account is a mail of its own
        let others = vec![
            row_of("acc2", "acc1", mail("c", 20)),
            row_of("acc2", "acc1", mail("a", 99)),
        ];
        let all = merge_hits(own, others);
        let ids: Vec<&str> = all.iter().map(|m| real_id(&m.id)).collect();
        assert_eq!(ids, ["a", "b", "c", "a"]);
        assert_ne!(all[0].id, all[3].id);
    }

    #[test]
    fn only_the_newest_search_counts() {
        let mut t = SearchTicket::default();
        let a = t.next();
        assert!(t.is_current(a));
        let b = t.next();
        assert!(!t.is_current(a));
        assert!(t.is_current(b));
    }

    #[test]
    fn wraps_without_panic() {
        let mut t = SearchTicket { newest: u64::MAX };
        let a = t.next();
        assert_eq!(a, 0);
        assert!(t.is_current(a));
    }
}
