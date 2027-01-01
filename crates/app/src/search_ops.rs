// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The search box with operators (from:, is:unread, before:...) in the app: parse with
//! the local day, run on the cache, and the server search for it. Plain words keep the
//! search they always had.

use lang::tr;
use chrono::Datelike as _;
use gpui::{Context, Window};
use outlook_core::MessageSummary;
use outlook_core::search_query::{Day, Query};
use store::Store;

use crate::state::Shell;

/// today in the local zone
pub(crate) fn today() -> Day {
    let now = chrono::Local::now().date_naive();
    let fallback = Day {
        year: 2026,
        month: 1,
        day: 1,
    };
    let (Ok(m), Ok(d)) = (u8::try_from(now.month()), u8::try_from(now.day())) else {
        return fallback;
    };
    Day::new(now.year(), m, d).unwrap_or(fallback)
}

/// The start of that day here, with the clock of that day (summer or winter time).
fn day_start(d: Day) -> i64 {
    chrono::NaiveDate::from_ymd_opt(d.year, u32::from(d.month), u32::from(d.day))
        .map_or_else(|| d.start_unix(0), crate::calendar::local_midnight)
}

pub(crate) fn parse(text: &str) -> Query {
    Query::parse(text, today())
}

/// The local search: operators go through the query search, plain words the old way.
/// With a folder only in that one (the scope Current folder).
pub(crate) fn run_local(
    store: &Store,
    text: &str,
    folder: Option<&str>,
) -> store::Result<Vec<MessageSummary>> {
    let q = parse(text);
    if q.has_operators() {
        store.search_query_in(&q, &day_start, folder, store::MAX_PAGE)
    } else {
        store.search_in(text, folder, store::MAX_PAGE)
    }
}

/// The plain words of the text, for the people/calendar panel (from:ana is no name)
pub(crate) fn plain_words(text: &str) -> String {
    let q = parse(text);
    if !q.has_operators() {
        return text.to_owned();
    }
    q.terms
        .iter()
        .filter(|t| !t.negated)
        .filter_map(|t| match &t.filter {
            outlook_core::search_query::Filter::Text(w) => Some(w.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Shell {
    /// Put a new text in the search box and search with it, like typed.
    pub(crate) fn search_set_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| {
            s.set_value(text.clone(), window, cx);
            s.focus(window, cx);
        });
        self.search_typed(&text, cx);
        cx.notify();
    }

    /// Enter with operators: the server gets what it can do, the rest is checked on
    /// the hits here. False when the text has no operators (the old search then).
    pub(crate) fn search_server_query(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let q = parse(text);
        if !q.has_operators() {
            return false;
        }
        let imap = self.kind_of(&self.active_id).is_mail_server();
        let text = text.to_owned();
        let asked = text.trim().to_owned();
        let before = self.server_search_start(&asked);
        let ticket = self.server_gen;
        let account = self.active_id.clone();
        let failed = asked.clone();
        let ask = q.clone();
        let folder = self.server_scope_folder();
        let since = self.removals_so_far();
        self.server_or(
            tr!("Search"),
            move |h| async move { mail::kql::search(&h, &text, &ask, imap, 100, folder.as_deref()).await },
            move |shell, hits: Vec<MessageSummary>, cx| {
                // a answer of a earlier Enter with the same text: the new one comes still
                if shell.server_gen != ticket {
                    return;
                }
                // a search that is over (box cleared or changed) does not come back
                if shell.search.read(cx).value().trim() != asked || shell.active_id != account {
                    shell.server_search_end(&asked, Ok((hits.len(), 0)));
                    return;
                }
                let names: Vec<(String, String)> = shell
                    .folders
                    .iter()
                    .map(|f| (f.id.clone(), f.name.clone()))
                    .collect();
                let folder = |id: &str| names.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone());
                let store = shell.store.clone();
                let pinned = |id: &str| {
                    store
                        .lock()
                        .ok()
                        .and_then(|s| s.message(id).ok().flatten())
                        .is_some_and(|m| m.pinned)
                };
                let hits: Vec<MessageSummary> = hits
                    .into_iter()
                    .filter(|m| mail::kql::keeps(m, &q, &folder, &pinned))
                    .collect();
                let mut hits = hits;
                let mut gone = Vec::new();
                if let Ok(mut s) = shell.store.lock() {
                    // without what was deleted or moved while the server looked
                    (hits, gone) = crate::search_gone::split_gone(&s, hits, since);
                    // only hits of folders we know go in the cache
                    let known: Vec<_> = hits
                        .iter()
                        .filter(|m| shell.folders.iter().any(|f| f.id == m.folder_id))
                        .cloned()
                        .collect();
                    let _ = s.upsert_messages(&known);
                }
                shell.hits_left_out(&account, gone);
                let hits = shell.scoped_server_hits(hits);
                let new = hits.iter().filter(|m| !before.contains(&m.id)).count();
                shell.server_search_end(&asked, Ok((hits.len(), new)));
                shell.notice = Some(tr!("{n} found on the server", n = hits.len()));
                shell.show_results(Some(hits));
                shell.server_search = true;
            },
            move |shell, e| {
                // the newer search with this text says how it went
                if shell.server_gen == ticket {
                    shell.server_search_end(&failed, Err(e));
                }
            },
            cx,
        );
        true
    }

    /// A server search starts: the header of the list shows it until the answer, the
    /// status bar is taken by the sync often. Gives the ids that were found already.
    pub(crate) fn server_search_start(&mut self, asked: &str) -> std::collections::HashSet<String> {
        self.server_searching = Some(asked.to_owned());
        self.server_outcome = None;
        self.other_search_start();
        self.notice = Some(self.server_search_notice());
        self.search_results.iter().flatten().map(|m| m.id.clone()).collect()
    }

    /// The answer is there or it failed. A answer of a older text only stops its own
    /// spinner, the newer one keeps turning.
    pub(crate) fn server_search_end(&mut self, asked: &str, outcome: Result<(usize, usize), String>) {
        if self.server_searching.as_deref() == Some(asked) {
            self.server_searching = None;
        }
        // only the count, the search text can be private
        if let Ok((found, _)) = &outcome {
            tracing::info!("Search: {found} found on the server");
        }
        self.server_outcome = Some((asked.to_owned(), outcome));
    }

    /// A new Enter: answers of the other servers for the earlier one dont count anymore
    pub(crate) fn other_search_start(&mut self) {
        self.server_gen = self.server_gen.wrapping_add(1);
        self.server_more = None;
    }

    /// The server of an other account answered (scope All mailboxes), or it failed
    /// (None). Its hits count in the line under the title too
    pub(crate) fn other_server_answer(&mut self, ticket: u64, asked: &str, hits: Option<(usize, usize)>) {
        if ticket != self.server_gen {
            return;
        }
        let Some(m) = self.server_more.as_mut().filter(|m| m.asked == asked) else {
            return;
        };
        m.pending = m.pending.saturating_sub(1);
        match hits {
            Some((found, new)) => {
                m.found += found;
                m.new += new;
            }
            None => m.missed += 1,
        }
    }
}

/// What the servers of the other accounts said for one search (scope All mailboxes)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtherServers {
    pub asked: String,
    pub found: usize,
    pub new: usize,
    /// accounts that failed or have no session, they are not searched
    pub missed: usize,
    /// servers that did not answer yet
    pub pending: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_drop_operators() {
        assert_eq!(plain_words("ana is:unread -bob report"), "ana report");
        assert_eq!(plain_words("just words"), "just words");
        assert_eq!(plain_words("from:ana"), "");
    }

    #[test]
    fn local_search_picks_the_right_way() {
        let mut s = Store::open_in_memory().unwrap();
        let m = MessageSummary {
            id: "m1".into(),
            folder_id: "inbox".into(),
            subject: "Hello there".into(),
            from: "Ana".into(),
            from_address: "ana@x.com".into(),
            preview: String::new(),
            received: 1000,
            is_read: false,
            ..Default::default()
        };
        s.upsert_messages(std::slice::from_ref(&m)).unwrap();
        assert_eq!(run_local(&s, "hello there", None).unwrap().len(), 1);
        assert_eq!(run_local(&s, "from:ana is:unread", None).unwrap().len(), 1);
        assert!(run_local(&s, "from:ana is:read", None).unwrap().is_empty());
        // the scope current folder
        assert_eq!(run_local(&s, "hello", Some("inbox")).unwrap().len(), 1);
        assert!(run_local(&s, "hello", Some("sent")).unwrap().is_empty());
        assert!(run_local(&s, "from:ana", Some("sent")).unwrap().is_empty());
    }

    #[test]
    fn today_is_valid() {
        assert!(today().year >= 2024);
    }

    #[test]
    fn a_day_starts_on_its_own_midnight() {
        use chrono::{Local, TimeZone as _, Timelike as _};
        // winter and summer, one of the two is not on the clock of now
        for (m, d) in [(1, 15), (7, 15)] {
            let at = Local.timestamp_opt(day_start(Day::new(2026, m, d).unwrap()), 0).unwrap();
            assert_eq!((at.day(), at.hour()), (u32::from(d), 0));
        }
    }
}
