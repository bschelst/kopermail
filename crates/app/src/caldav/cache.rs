// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The local copy of the dav collections in an encrypted store of its own (dav.db next
//! to the mail cache, same key). One collection can be bigger than one kv value (an
//! address book with photos), so its objects go in pieces of a few MB.

use dav::{CollState, Item};
use serde::{Deserialize, Serialize};
use store::Store;

/// under the 8 MB of one kv value, json adds a bit
const PIECE: usize = 6 * 1024 * 1024;
/// 40 pieces is 240 MB, far more than any calendar
const MAX_PIECES: usize = 40;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Meta {
    ctag: Option<String>,
    sync_token: Option<String>,
    pieces: usize,
}

fn key(url: &str) -> String {
    format!("dav:{}", super::short_hash(url))
}

/// Keep one collection. Too big: the rest is not kept, the next start fetches it again.
pub(crate) fn save(store: &mut Store, url: &str, st: &CollState, now: i64) -> Result<(), String> {
    let mut pieces: Vec<Vec<(&String, &Item)>> = vec![Vec::new()];
    let mut size = 0;
    for (href, item) in &st.items {
        let n = href.len() + item.data.len() + item.etag.len() + 64;
        if size + n > PIECE && pieces.last().is_some_and(|p| !p.is_empty()) {
            if pieces.len() >= MAX_PIECES {
                tracing::warn!("dav: a collection is too big to keep all of it");
                break;
            }
            pieces.push(Vec::new());
            size = 0;
        }
        size += n;
        if let Some(p) = pieces.last_mut() {
            p.push((href, item));
        }
    }
    let base = key(url);
    for (i, p) in pieces.iter().enumerate() {
        let bytes = serde_json::to_vec(p).map_err(|e| e.to_string())?;
        store.put_kv(&format!("{base}:{i}"), &bytes, now).map_err(|e| e.to_string())?;
    }
    let meta = Meta {
        // a part that was not kept: no ctag, so the next sync compares the etags
        ctag: st.ctag.clone().filter(|_| pieces.len() < MAX_PIECES),
        sync_token: st.sync_token.clone().filter(|_| pieces.len() < MAX_PIECES),
        pieces: pieces.len(),
    };
    let bytes = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    store.put_kv(&base, &bytes, now).map_err(|e| e.to_string())
}

pub(crate) fn load(store: &Store, url: &str) -> Option<CollState> {
    let base = key(url);
    let (bytes, _) = store.get_kv(&base).ok()??;
    let meta: Meta = serde_json::from_slice(&bytes).ok()?;
    let mut st = CollState {
        ctag: meta.ctag,
        sync_token: meta.sync_token,
        ..CollState::default()
    };
    for i in 0..meta.pieces.min(MAX_PIECES) {
        let Ok(Some((b, _))) = store.get_kv(&format!("{base}:{i}")) else {
            // a piece gone: start over, a half copy would hide events
            return Some(CollState::default());
        };
        let list: Vec<(String, Item)> = serde_json::from_slice(&b).unwrap_or_default();
        st.items.extend(list);
    }
    Some(st)
}

/// A collection switched off or an account removed: its copy goes.
pub(crate) fn forget(store: &mut Store, url: &str, now: i64) {
    let base = key(url);
    let pieces = store
        .get_kv(&base)
        .ok()
        .flatten()
        .and_then(|(b, _)| serde_json::from_slice::<Meta>(&b).ok())
        .map_or(0, |m| m.pieces.min(MAX_PIECES));
    for i in 0..pieces {
        let _ = store.put_kv(&format!("{base}:{i}"), b"[]", now);
    }
    let _ = store.put_kv(&base, b"{}", now);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_collection_comes_back_as_it_went() {
        let mut s = Store::open_in_memory().unwrap();
        let mut st = CollState {
            ctag: Some("c1".into()),
            sync_token: Some("t1".into()),
            ..CollState::default()
        };
        for i in 0..30 {
            st.items.insert(
                format!("https://x/c/{i}.ics"),
                Item {
                    etag: format!("e{i}"),
                    // big ones, so there are pieces
                    data: "x".repeat(400 * 1024),
                },
            );
        }
        save(&mut s, "https://x/c/", &st, 1).unwrap();
        assert_eq!(load(&s, "https://x/c/"), Some(st));
        forget(&mut s, "https://x/c/", 2);
        assert_eq!(load(&s, "https://x/c/").map(|s| s.items.len()), Some(0));
        assert!(load(&s, "https://other/").is_none());
    }

    #[test]
    fn a_local_calendar_is_kept_under_its_own_url() {
        // the urls of settings::DavAccount::new_local, they never go on the network
        let acct = settings::DavAccount::new_local("loc1");
        let (cal, card) = (&acct.collections[0].url, &acct.collections[1].url);
        let mut s = Store::open_in_memory().unwrap();
        let mut st = CollState::default();
        st.items.insert(format!("{cal}e1.ics"), Item { etag: "\"local-1\"".into(), data: "BEGIN:VCALENDAR".into() });
        save(&mut s, cal, &st, 1).unwrap();
        assert_eq!(load(&s, cal), Some(st));
        // the address book next to it stays empty, the two do not mix
        assert!(load(&s, card).is_none());
    }
}
