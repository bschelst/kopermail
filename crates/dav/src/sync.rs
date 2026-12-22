// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Keep a local copy of one collection up to date.
//!
//! With a sync token (RFC 6578) we ask only what changed. Without one, or when the
//! server forgot our token: the ctag tells if anything changed at all, then the etags of
//! all members are compared and only new or changed ones are fetched (multiget in
//! batches of 50, single GETs when a server has no multiget).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::DavClient;
use crate::discover::Kind;
use crate::link::join;
use crate::xml::{self, CALDAV, CARDDAV, CS, DAV};
use crate::{DavError, MAX_ITEM, MAX_ITEMS, Result};

const BATCH: usize = 50;
/// rounds of a truncated (507) sync report before we give up on it
const MAX_ROUNDS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub etag: String,
    pub data: String,
}

/// The local copy: per member url its etag and text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CollState {
    pub ctag: Option<String>,
    pub sync_token: Option<String>,
    pub items: BTreeMap<String, Item>,
    /// fingerprint of a listing that would remove more than the half, refused once.
    /// The same listing on the next sync is taken as real
    pub pending_remove: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncReport {
    pub fetched: usize,
    pub removed: usize,
    /// nothing changed (ctag the same or an empty sync report)
    pub unchanged: bool,
    pub by_token: bool,
}

/// What to fetch and what to drop: remote is (url, etag) of every member, the fetch
/// list keeps the etag the listing gave.
pub fn plan(local: &BTreeMap<String, Item>, remote: &[(String, String)]) -> (Vec<(String, String)>, Vec<String>) {
    let fetch = remote
        .iter()
        .filter(|(u, e)| local.get(u).is_none_or(|i| i.etag != *e || e.is_empty()))
        .cloned()
        .collect();
    let there: std::collections::HashSet<&str> = remote.iter().map(|(u, _)| u.as_str()).collect();
    let remove = local.keys().filter(|k| !there.contains(k.as_str())).cloned().collect();
    (fetch, remove)
}

fn same(a: &Url, b: &Url) -> bool {
    a.as_str().trim_end_matches('/') == b.as_str().trim_end_matches('/')
}

/// Busy, rate limited or no connection: that passes, so no heavier plan b for it but
/// a error, the next sync tries again.
pub fn is_transient(e: &DavError) -> bool {
    matches!(e, DavError::Status(429 | 503) | DavError::Net(_))
}

/// Less then this many local objects and the mass remove guard stays off.
const GUARD_MIN: usize = 4;

/// More than the half of the local copy gone in one listing: more likely a half answer
/// of the server than the user that cleaned up.
fn too_many_gone(local: usize, gone: usize) -> bool {
    local >= GUARD_MIN && gone * 2 > local
}

/// Count and FNV-1a of the listed urls, stable over versions and platforms.
fn fingerprint(remote: &[(String, String)]) -> String {
    let mut urls: Vec<&str> = remote.iter().map(|(u, _)| u.as_str()).collect();
    urls.sort_unstable();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for u in &urls {
        for b in u.bytes().chain(std::iter::once(b'\n')) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{}:{h:016x}", urls.len())
}

/// What fetch got. `handled` counts also the objects left out on purpose (too big,
/// empty, gone), not the ones that failed: those come again with the next sync.
#[derive(Debug, Default)]
pub struct Fetched {
    pub items: Vec<(String, Item)>,
    pub handled: usize,
}

/// The members with their data, multiget first. `want` is (url, etag of the listing).
pub async fn fetch(client: &DavClient, coll: &Url, kind: Kind, want: &[(String, String)]) -> Result<Fetched> {
    let mut out = Fetched::default();
    let mut multiget = true;
    for batch in want.chunks(BATCH) {
        let parsed: Vec<(Url, &str)> = batch.iter().filter_map(|(u, e)| Url::parse(u).ok().map(|u| (u, e.as_str()))).collect();
        if multiget {
            let hrefs: Vec<String> = parsed.iter().map(|(u, _)| u.path().to_owned()).collect();
            match client.report(coll, "1", xml::multiget(kind == Kind::Card, &hrefs)).await {
                Ok(ms) => {
                    take_multiget(coll, kind, &ms, &parsed, &mut out);
                    continue;
                }
                // busy or rate limited is not broken: no 50 extra requests then
                Err(e) if is_transient(&e) => return Err(e),
                // a server that breaks on multiget (also with a 500) gets each object on its
                // own, and the next batches dont ask the multiget again
                Err(e @ (DavError::Status(_) | DavError::NotFound | DavError::Invalid(_))) => {
                    tracing::info!("dav: multiget not usable ({e}), getting the objects one by one");
                    multiget = false;
                }
                Err(e) => return Err(e),
            }
        }
        get_each(client, &parsed, &mut out).await?;
    }
    Ok(out)
}

fn take_multiget(coll: &Url, kind: Kind, ms: &xml::Multistatus, asked: &[(Url, &str)], out: &mut Fetched) {
    let (ns, local) = match kind {
        Kind::Cal => (CALDAV, "calendar-data"),
        Kind::Card => (CARDDAV, "address-data"),
    };
    let listed: std::collections::HashMap<&str, &str> = asked.iter().map(|(u, e)| (u.as_str(), *e)).collect();
    for r in &ms.responses {
        let Ok(u) = join(coll, &r.href) else { continue };
        let Some(&listed_etag) = listed.get(u.as_str()) else { continue };
        if r.status == Some(404) {
            // gone in the mean time, the next listing has it not any more
            out.handled += 1;
            continue;
        }
        let Some(data) = r.prop(ns, local).map(|p| p.text.clone()) else { continue };
        out.handled += 1;
        if data.len() > MAX_ITEM || data.trim().is_empty() {
            tracing::warn!("dav: skipped a too big or empty object");
            continue;
        }
        let etag = match r.text(DAV, "getetag") {
            Some(e) if !e.is_empty() => e.to_owned(),
            _ => listed_etag.to_owned(),
        };
        out.items.push((u.to_string(), Item { etag, data }));
    }
}

/// One GET per object. One object the server can not give is skipped, the rest is kept.
async fn get_each(client: &DavClient, want: &[(Url, &str)], out: &mut Fetched) -> Result<()> {
    for (u, listed) in want {
        match client.get(u).await {
            Ok(a) if a.body.len() > MAX_ITEM || a.body.trim().is_empty() => {
                tracing::warn!("dav: skipped a too big or empty object");
                out.handled += 1;
            }
            Ok(a) => {
                // the etag of the listing first, on a GET some servers send none or a other
                // form, then every sync would see it as changed
                let etag = if listed.is_empty() { a.etag.unwrap_or_default() } else { (*listed).to_owned() };
                out.items.push((u.to_string(), Item { etag, data: a.body }));
                out.handled += 1;
            }
            Err(DavError::NotFound | DavError::TooBig) => out.handled += 1,
            Err(e) if is_transient(&e) || matches!(e, DavError::Auth) => return Err(e),
            Err(e) => tracing::warn!("dav: skipped a object the server could not give ({e})"),
        }
    }
    Ok(())
}

/// The new copy: the old one without the removed, with the fetched.
fn apply(old: &CollState, fetched: Vec<(String, Item)>, removed: &[String]) -> BTreeMap<String, Item> {
    let mut items = old.items.clone();
    for r in removed {
        items.remove(r);
    }
    for (u, i) in fetched {
        if items.len() >= MAX_ITEMS && !items.contains_key(&u) {
            break;
        }
        items.insert(u, i);
    }
    items
}

/// RFC 6578. None when the server does not take (any more) our token: then the slow way.
async fn by_token(client: &DavClient, coll: &Url, kind: Kind, state: &CollState) -> Result<Option<(CollState, SyncReport)>> {
    let mut token = state.sync_token.clone().unwrap_or_default();
    let mut changed: BTreeMap<String, String> = BTreeMap::new();
    let mut removed: Vec<String> = Vec::new();
    for _ in 0..MAX_ROUNDS {
        let ms = match client.report(coll, "0", xml::sync_collection(&token)).await {
            Ok(ms) => ms,
            Err(e) if is_transient(&e) => return Err(e),
            // some servers give a 500 (or a broken answer) on sync-collection while the
            // rest works, then the etags are compared like for a server without it
            // Conflict is a 412: some servers say so for a token they do not know any more
            Err(e @ (DavError::Status(_) | DavError::NotFound | DavError::Invalid(_) | DavError::Conflict)) => {
                tracing::info!("dav: sync-collection not usable ({e}), comparing etags");
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let mut more = false;
        for r in &ms.responses {
            let Ok(u) = join(coll, &r.href) else { continue };
            if same(&u, coll) {
                more |= r.status == Some(507);
                continue;
            }
            if r.status == Some(404) {
                changed.remove(u.as_str());
                removed.push(u.to_string());
                continue;
            }
            let etag = r.text(DAV, "getetag").unwrap_or_default().to_owned();
            let known = state.items.get(u.as_str()).is_some_and(|i| i.etag == etag && !etag.is_empty());
            if !known && changed.len() < MAX_ITEMS {
                changed.insert(u.to_string(), etag);
            }
        }
        let next = ms.sync_token.unwrap_or_default();
        if next.is_empty() {
            return Ok(None);
        }
        let stuck = next == token;
        token = next;
        if !more || stuck {
            break;
        }
    }
    let want: Vec<(String, String)> = changed.into_iter().collect();
    let fetched = fetch(client, coll, kind, &want).await?;
    // a object that failed: keep the old token so the next sync asks it again
    let token = if fetched.handled >= want.len() { Some(token) } else { state.sync_token.clone() };
    let report = SyncReport {
        fetched: fetched.items.len(),
        removed: removed.len(),
        unchanged: fetched.items.is_empty() && removed.is_empty(),
        by_token: true,
    };
    let items = apply(state, fetched.items, &removed);
    Ok(Some((
        CollState {
            ctag: state.ctag.clone(),
            sync_token: token,
            items,
            pending_remove: None,
        },
        report,
    )))
}

/// ctag and etag compare.
async fn by_etags(client: &DavClient, coll: &Url, kind: Kind, state: &CollState) -> Result<(CollState, SyncReport)> {
    // the ctag only saves work, a server that breaks on it still gets its list read
    let ms = match client.propfind(coll, "0", xml::propfind_ctag()).await {
        Ok((_, ms)) => ms,
        Err(e) if is_transient(&e) => return Err(e),
        Err(e @ (DavError::Status(_) | DavError::Invalid(_))) => {
            tracing::info!("dav: ctag not usable ({e}), reading the whole list");
            crate::xml::Multistatus::default()
        }
        Err(e) => return Err(e),
    };
    let me = ms.responses.first();
    let ctag = me.and_then(|r| r.text(CS, "getctag")).map(str::to_owned);
    let token = me.and_then(|r| r.text(DAV, "sync-token")).map(str::to_owned);
    if ctag.is_some() && ctag == state.ctag {
        let report = SyncReport {
            unchanged: true,
            ..SyncReport::default()
        };
        return Ok((
            CollState {
                sync_token: token.or_else(|| state.sync_token.clone()),
                ..state.clone()
            },
            report,
        ));
    }
    // a 404 here is the collection itself gone, that one goes up
    let (list, by_query) = match client.propfind(coll, "1", xml::propfind_etags()).await {
        Ok((_, list)) => (list, false),
        Err(e) if is_transient(&e) => return Err(e),
        Err(e @ (DavError::Status(_) | DavError::Invalid(_))) => {
            tracing::info!("dav: listing by propfind not usable ({e}), asking by query");
            let list = client.report(coll, "1", xml::query_etags(kind == Kind::Card)).await;
            match list {
                Ok(l) => (l, true),
                Err(q) => {
                    tracing::warn!("dav: listing by query failed too ({q}), propfind gave: {e}");
                    return Err(q);
                }
            }
        }
        Err(e) => return Err(e),
    };
    let mut remote: Vec<(String, String)> = Vec::new();
    for r in &list.responses {
        let Ok(u) = join(coll, &r.href) else { continue };
        let is_dir = r.prop(DAV, "resourcetype").is_some_and(|t| t.has_child(DAV, "collection"));
        if same(&u, coll) || is_dir || r.status.is_some_and(|s| s >= 300) {
            continue;
        }
        remote.push((u.to_string(), r.text(DAV, "getetag").unwrap_or_default().to_owned()));
        if remote.len() >= MAX_ITEMS {
            break;
        }
    }
    // the query is only the plan b of a broken server: a empty answer there is more
    // likely the server again than a calendar that got empty, so the local copy stays
    if by_query && remote.is_empty() && !state.items.is_empty() {
        return Err(DavError::Invalid("the server listed nothing, the local copy is kept".into()));
    }
    let (want, removed) = plan(&state.items, &remote);
    // a half answer (also a 207) would delete the rest of the local copy, so refuse it
    // and keep all like it is. The same listing twice in a row is taken as a real delete
    if too_many_gone(state.items.len(), removed.len()) {
        let print = fingerprint(&remote);
        if state.pending_remove.as_deref() != Some(print.as_str()) {
            tracing::warn!(
                "dav: the listing would remove {} of {} objects, the local copy is kept until the next sync says the same",
                removed.len(),
                state.items.len()
            );
            // no ctag and no token: the next sync must list again to compare
            let held = CollState {
                ctag: None,
                sync_token: None,
                items: state.items.clone(),
                pending_remove: Some(print),
            };
            let report = SyncReport {
                unchanged: true,
                ..SyncReport::default()
            };
            return Ok((held, report));
        }
        tracing::info!("dav: the same short listing twice, the removes are real");
    }
    let fetched = fetch(client, coll, kind, &want).await?;
    // not all came: without the ctag the next sync compares again and gets the rest
    let all_came = fetched.handled >= want.len();
    let ctag = ctag.filter(|_| all_came);
    // same for the token, else by_token only asks changes after it and the missed one stays away
    let token = token.filter(|_| all_came);
    let report = SyncReport {
        fetched: fetched.items.len(),
        removed: removed.len(),
        unchanged: fetched.items.is_empty() && removed.is_empty(),
        by_token: false,
    };
    let items = apply(state, fetched.items, &removed);
    Ok((
        CollState {
            ctag,
            sync_token: token,
            items,
            pending_remove: None,
        },
        report,
    ))
}

/// Bring one collection up to date. `try_token`: the server gave a sync-token when the
/// collection was found, so sync-collection is worth a try on the first run.
pub async fn sync(client: &DavClient, coll: &Url, kind: Kind, state: &CollState, try_token: bool) -> Result<(CollState, SyncReport)> {
    if state.sync_token.is_some() || try_token {
        let start = if state.sync_token.is_some() {
            state.clone()
        } else {
            // a first run with a token: start from nothing, a stale copy would keep
            // objects the server removed
            CollState::default()
        };
        if let Some(done) = by_token(client, coll, kind, &start).await? {
            return Ok(done);
        }
        tracing::debug!("dav: sync token refused, comparing etags");
    }
    let fresh = CollState {
        sync_token: None,
        ..state.clone()
    };
    by_etags(client, coll, kind, &fresh).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(e: &str) -> Item {
        Item {
            etag: e.into(),
            data: String::new(),
        }
    }

    #[test]
    fn plan_fetches_new_and_changed_and_drops_gone() {
        let mut local = BTreeMap::new();
        local.insert("a".to_owned(), item("1"));
        local.insert("b".to_owned(), item("1"));
        local.insert("c".to_owned(), item("1"));
        let remote = vec![
            ("a".to_owned(), "1".to_owned()),
            ("b".to_owned(), "2".to_owned()),
            ("d".to_owned(), "1".to_owned()),
        ];
        let (fetch, remove) = plan(&local, &remote);
        assert_eq!(fetch, vec![("b".to_owned(), "2".to_owned()), ("d".to_owned(), "1".to_owned())]);
        assert_eq!(remove, vec!["c"]);
        // no etag from the server: always fetch, we can not know
        let (fetch, _) = plan(&local, &[("a".to_owned(), String::new())]);
        assert_eq!(fetch, vec![("a".to_owned(), String::new())]);
    }

    #[test]
    fn transient_errors_are_known() {
        assert!(is_transient(&DavError::Status(429)));
        assert!(is_transient(&DavError::Status(503)));
        assert!(is_transient(&DavError::Net("timed out".into())));
        assert!(!is_transient(&DavError::Status(500)));
        assert!(!is_transient(&DavError::Auth));
    }

    #[test]
    fn fingerprint_ignores_order_and_etags() {
        let a = vec![("x".to_owned(), "1".to_owned()), ("y".to_owned(), "2".to_owned())];
        let b = vec![("y".to_owned(), "9".to_owned()), ("x".to_owned(), String::new())];
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_ne!(fingerprint(&a), fingerprint(&a[..1]));
    }

    #[test]
    fn mass_remove_guard() {
        // small calendars may get empty
        assert!(!too_many_gone(3, 3));
        assert!(!too_many_gone(4, 2));
        assert!(too_many_gone(4, 3));
        assert!(too_many_gone(10, 10));
        assert!(!too_many_gone(10, 5));
    }

    #[test]
    fn apply_keeps_the_rest() {
        let mut old = CollState::default();
        old.items.insert("a".into(), item("1"));
        old.items.insert("b".into(), item("1"));
        let items = apply(&old, vec![("c".into(), item("9"))], &["a".into()]);
        assert_eq!(items.keys().collect::<Vec<_>>(), vec!["b", "c"]);
    }
}
