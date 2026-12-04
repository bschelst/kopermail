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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncReport {
    pub fetched: usize,
    pub removed: usize,
    /// nothing changed (ctag the same or an empty sync report)
    pub unchanged: bool,
    pub by_token: bool,
}

/// What to fetch and what to drop: remote is (url, etag) of every member.
pub fn plan(local: &BTreeMap<String, Item>, remote: &[(String, String)]) -> (Vec<String>, Vec<String>) {
    let fetch = remote
        .iter()
        .filter(|(u, e)| local.get(u).is_none_or(|i| i.etag != *e || e.is_empty()))
        .map(|(u, _)| u.clone())
        .collect();
    let there: std::collections::HashSet<&str> = remote.iter().map(|(u, _)| u.as_str()).collect();
    let remove = local.keys().filter(|k| !there.contains(k.as_str())).cloned().collect();
    (fetch, remove)
}

fn same(a: &Url, b: &Url) -> bool {
    a.as_str().trim_end_matches('/') == b.as_str().trim_end_matches('/')
}

/// The members with their data, multiget first.
pub async fn fetch(client: &DavClient, coll: &Url, kind: Kind, urls: &[String]) -> Result<Vec<(String, Item)>> {
    let mut out = Vec::new();
    for batch in urls.chunks(BATCH) {
        let parsed: Vec<Url> = batch.iter().filter_map(|u| Url::parse(u).ok()).collect();
        let hrefs: Vec<String> = parsed.iter().map(|u| u.path().to_owned()).collect();
        match client.report(coll, "1", xml::multiget(kind == Kind::Card, &hrefs)).await {
            Ok(ms) => {
                let (ns, local) = match kind {
                    Kind::Cal => (CALDAV, "calendar-data"),
                    Kind::Card => (CARDDAV, "address-data"),
                };
                for r in &ms.responses {
                    let Ok(u) = join(coll, &r.href) else { continue };
                    let Some(data) = r.prop(ns, local).map(|p| p.text.clone()) else { continue };
                    if data.len() > MAX_ITEM || data.trim().is_empty() {
                        tracing::warn!("dav: skipped a too big or empty object");
                        continue;
                    }
                    let etag = r.text(DAV, "getetag").unwrap_or_default().to_owned();
                    out.push((u.to_string(), Item { etag, data }));
                }
            }
            Err(DavError::Status(400 | 403 | 404 | 405 | 415 | 501)) => {
                for u in &parsed {
                    match client.get(u).await {
                        Ok(a) if a.body.len() <= MAX_ITEM => out.push((
                            u.to_string(),
                            Item {
                                etag: a.etag.unwrap_or_default(),
                                data: a.body,
                            },
                        )),
                        Ok(_) => tracing::warn!("dav: skipped a too big object"),
                        Err(DavError::NotFound) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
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
            Err(DavError::Status(400 | 403 | 405 | 409 | 412 | 415 | 501)) => return Ok(None),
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
    let urls: Vec<String> = changed.into_keys().collect();
    let fetched = fetch(client, coll, kind, &urls).await?;
    let report = SyncReport {
        fetched: fetched.len(),
        removed: removed.len(),
        unchanged: fetched.is_empty() && removed.is_empty(),
        by_token: true,
    };
    let items = apply(state, fetched, &removed);
    Ok(Some((
        CollState {
            ctag: state.ctag.clone(),
            sync_token: Some(token),
            items,
        },
        report,
    )))
}

/// ctag and etag compare.
async fn by_etags(client: &DavClient, coll: &Url, kind: Kind, state: &CollState) -> Result<(CollState, SyncReport)> {
    let (_, ms) = client.propfind(coll, "0", xml::propfind_ctag()).await?;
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
    let (_, list) = client.propfind(coll, "1", xml::propfind_etags()).await?;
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
    let (want, removed) = plan(&state.items, &remote);
    let fetched = fetch(client, coll, kind, &want).await?;
    let report = SyncReport {
        fetched: fetched.len(),
        removed: removed.len(),
        unchanged: fetched.is_empty() && removed.is_empty(),
        by_token: false,
    };
    let items = apply(state, fetched, &removed);
    Ok((CollState { ctag, sync_token: token, items }, report))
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
        assert_eq!(fetch, vec!["b", "d"]);
        assert_eq!(remove, vec!["c"]);
        // no etag from the server: always fetch, we can not know
        let (fetch, _) = plan(&local, &[("a".to_owned(), String::new())]);
        assert_eq!(fetch, vec!["a"]);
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
