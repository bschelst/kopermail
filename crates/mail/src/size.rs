// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How big a mailbox is on the server, for the statistics page.
//!
//! Microsoft: there is no size field on a folder, but the extended property
//! PR_MESSAGE_SIZE_EXTENDED (tag 0x0E08, a 64 bit number, so "Long 0x0E08") gives the
//! bytes of one folder. The size of the mailbox is the sum over all folders, children
//! included. That is one list request per folder that has children, so it is asked
//! when the statistics page opens, never in the sync.
//!
//! IMAP: the imap session answers QUOTA_PATH with the STORAGE numbers of
//! GETQUOTAROOT INBOX, already in bytes.

use anyhow::{Context, Result};
use serde_json::Value;

use crate::api::MailApi;
use crate::parse::{ext_number, field};
use crate::sync::{API, all_pages, encode_segment};

/// made up path, only the imap session knows it
pub const QUOTA_PATH: &str = "/api/beta/me/x-quota";

/// a walk over more folders than this stops, the size is then too low and not shown
const MAX_FOLDERS: usize = 2000;
const MAX_DEPTH: u32 = 12;

const SIZE_FIELDS: &str = "$top=100&$select=Id,ChildFolderCount&$expand=SingleValueExtendedProperties($filter=PropertyId%20eq%20'Long%200x0E08')";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailboxSize {
    /// bytes in use
    pub used: u64,
    /// the quota in bytes, when the server tells it
    pub limit: Option<u64>,
}

/// The size of one folder out of a folder list row, None when the property is missing.
pub fn folder_bytes(row: &Value) -> Option<u64> {
    ext_number(row, "0x0E08")
}

/// The imap answer of QUOTA_PATH. "Used" null: the server has no QUOTA extension.
pub fn parse_quota(v: &Value) -> Option<MailboxSize> {
    let used = field(v, "Used")?.as_u64()?;
    let limit = field(v, "Limit").and_then(Value::as_u64).filter(|l| *l > 0);
    Some(MailboxSize { used, limit })
}

/// The size of the mailbox. Ok(None): the server does not give it.
pub async fn mailbox_size(api: &impl MailApi, imap: bool) -> Result<Option<MailboxSize>> {
    if imap {
        let v = api.get_json(QUOTA_PATH).await.context("cannot get the quota")?;
        return Ok(parse_quota(&v));
    }
    folder_sum(api).await
}

/// rows of a folder list: (id, children, bytes)
fn rows(body: &Value) -> Vec<(String, u64, Option<u64>)> {
    field(body, "value")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(|r| {
                    let id = field(r, "Id")?.as_str()?.to_owned();
                    let kids = field(r, "ChildFolderCount").and_then(Value::as_u64).unwrap_or(0);
                    Some((id, kids, folder_bytes(r)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The list with hidden folders when the server knows that switch, else without.
async fn list(api: &impl MailApi, base: &str, hidden: &mut bool) -> Result<Value> {
    if *hidden {
        match all_pages(api, &format!("{base}?{SIZE_FIELDS}&includeHiddenFolders=true")).await {
            Ok(v) => return Ok(v),
            Err(e) => {
                tracing::debug!("folder sizes without hidden folders: {e:#}");
                *hidden = false;
            }
        }
    }
    all_pages(api, &format!("{base}?{SIZE_FIELDS}")).await
}

/// Sum over the whole folder tree. None when no folder had the size property, or the
/// tree was too big to walk (a part of the size is worse than none).
async fn folder_sum(api: &impl MailApi) -> Result<Option<MailboxSize>> {
    Ok(folder_sizes(api).await?.map(|list| MailboxSize {
        used: list.iter().fold(0u64, |a, (_, b)| a.saturating_add(*b)),
        limit: None,
    }))
}

/// The bytes of every folder (id, bytes), children included, for the storage page.
/// None like `folder_sum`: no size property anywhere, or a tree too big to walk.
pub async fn folder_sizes(api: &impl MailApi) -> Result<Option<Vec<(String, u64)>>> {
    let mut hidden = true;
    let top = list(api, &format!("{API}/mailfolders"), &mut hidden)
        .await
        .context("cannot list mail folders")?;
    let mut queue: std::collections::VecDeque<(String, u64, Option<u64>, u32)> =
        rows(&top).into_iter().map(|(i, k, b)| (i, k, b, 0)).collect();
    let mut out = Vec::new();
    let mut seen = 0usize;
    // a server that gives the same folder on more pages (or a loop in the tree): once
    let mut walked = std::collections::HashSet::new();
    while let Some((id, kids, bytes, level)) = queue.pop_front() {
        if !walked.insert(id.clone()) {
            continue;
        }
        seen += 1;
        if seen > MAX_FOLDERS || (kids > 0 && level >= MAX_DEPTH) {
            tracing::warn!("folder sizes: tree too big or deep, no size");
            return Ok(None);
        }
        if kids > 0 {
            let base = format!("{API}/mailfolders/{}/childfolders", encode_segment(&id));
            let body = list(api, &base, &mut hidden).await.context("cannot list child folders")?;
            queue.extend(rows(&body).into_iter().map(|(i, k, b)| (i, k, b, level + 1)));
        }
        if let Some(b) = bytes {
            out.push((id, b));
        }
    }
    tracing::debug!(folders = seen, sized = out.len(), "folder sizes walked");
    Ok((!out.is_empty()).then_some(out))
}

/// The quota of a microsoft mailbox, in bytes. The store properties "prohibit send and
/// receive" (0x666A) and "prohibit send" (0x666E), in KB, read from the folder root.
/// Not sure every server gives them there: None then, the page shows no percentage and
/// the log says it.
const QUOTA_FIELDS: &str = "$select=Id&$expand=SingleValueExtendedProperties($filter=PropertyId%20eq%20'Integer%200x666A'%20or%20PropertyId%20eq%20'Integer%200x666E')";

pub async fn microsoft_quota(api: &impl MailApi) -> Option<u64> {
    let url = format!("{API}/mailfolders/msgfolderroot?{QUOTA_FIELDS}");
    match api.get_json(&url).await {
        Ok(v) => {
            let q = quota_of_root(&v);
            tracing::info!("mailbox quota from the server: {}", q.map_or("none".into(), |b| format!("{b} bytes")));
            q
        }
        Err(e) => {
            tracing::info!("mailbox quota not readable: {e:#}");
            None
        }
    }
}

/// exchange keeps "unlimited" as the biggest 32 bit number (or -1, that does not
/// parse as a u64): no bar for that
const QUOTA_UNLIMITED_KB: u64 = 0x7FFF_FFFF;

/// The quota out of the root folder row: send-and-receive first, else send. 0 or
/// "unlimited" is no quota.
pub fn quota_of_root(row: &Value) -> Option<u64> {
    ["0x666A", "0x666E"]
        .iter()
        .filter_map(|t| ext_number(row, t))
        .find(|kb| *kb > 0 && *kb < QUOTA_UNLIMITED_KB)
        .map(|kb| kb.saturating_mul(1024))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;
    use serde_json::json;

    fn folder(id: &str, kids: u64, bytes: &str) -> Value {
        json!({"Id": id, "ChildFolderCount": kids, "SingleValueExtendedProperties": [
            {"PropertyId": "Long 0xe08", "Value": bytes}
        ]})
    }

    #[test]
    fn the_size_property_is_read_as_text_or_number() {
        assert_eq!(folder_bytes(&folder("a", 0, "123456789012")), Some(123_456_789_012));
        // camel case and a number in stead of text
        let camel = json!({"id": "a", "singleValueExtendedProperties": [
            {"propertyId": "Long 0x0E08", "value": 42}
        ]});
        assert_eq!(folder_bytes(&camel), Some(42));
        assert_eq!(folder_bytes(&json!({"Id": "a"})), None);
    }

    #[test]
    fn quota_json_with_and_without_limit() {
        assert_eq!(
            parse_quota(&json!({"Used": 2048, "Limit": 4096})),
            Some(MailboxSize { used: 2048, limit: Some(4096) })
        );
        assert_eq!(
            parse_quota(&json!({"Used": 5, "Limit": null})),
            Some(MailboxSize { used: 5, limit: None })
        );
        // no quota extension on the server
        assert_eq!(parse_quota(&json!({"Used": null})), None);
    }

    #[test]
    fn sizes_of_all_folders_and_children_add_up() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/mailfolders/P/childfolders",
                Ok(json!({"value": [folder("C", 0, "30")]})),
            ),
            (
                "/api/beta/me/mailfolders?",
                Ok(json!({"value": [folder("I", 0, "100"), folder("P", 1, "20")]})),
            ),
        ]);
        let s = block_on(mailbox_size(&api, false)).unwrap();
        assert_eq!(s, Some(MailboxSize { used: 150, limit: None }));
        assert!(api.paths()[0].contains("includeHiddenFolders=true"));
    }

    #[test]
    fn no_hidden_switch_then_the_plain_list() {
        let api = Routes::new(vec![
            ("/api/beta/me/mailfolders?$top=100&$select=Id,ChildFolderCount&$expand=SingleValueExtendedProperties($filter=PropertyId%20eq%20'Long%200x0E08')&includeHiddenFolders", Err(400)),
            ("/api/beta/me/mailfolders?", Ok(json!({"value": [folder("I", 0, "7")]}))),
        ]);
        let s = block_on(mailbox_size(&api, false)).unwrap();
        assert_eq!(s.map(|s| s.used), Some(7));
    }

    #[test]
    fn no_property_anywhere_is_no_size() {
        let api = Routes::new(vec![(
            "/api/beta/me/mailfolders?",
            Ok(json!({"value": [{"Id": "I", "ChildFolderCount": 0}]})),
        )]);
        assert_eq!(block_on(mailbox_size(&api, false)).unwrap(), None);
    }

    #[test]
    fn every_folder_gets_its_own_size() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/mailfolders/P/childfolders",
                Ok(json!({"value": [folder("C", 0, "30")]})),
            ),
            (
                "/api/beta/me/mailfolders?",
                Ok(json!({"value": [folder("I", 0, "100"), folder("P", 1, "20")]})),
            ),
        ]);
        let mut got = block_on(folder_sizes(&api)).unwrap().unwrap();
        got.sort();
        assert_eq!(got, vec![("C".into(), 30), ("I".into(), 100), ("P".into(), 20)]);
    }

    #[test]
    fn the_quota_comes_from_the_root_in_kb() {
        let row = |a: Value, b: Value| json!({"Id": "r", "SingleValueExtendedProperties": [
            {"PropertyId": "Integer 0x666a", "Value": a},
            {"PropertyId": "Integer 0x666e", "Value": b}
        ]});
        // 2 GB send and receive wins over send
        assert_eq!(quota_of_root(&row(json!("2075648"), json!("1992294"))), Some(2_075_648 * 1024));
        // no send-and-receive: the send one
        assert_eq!(quota_of_root(&row(json!("0"), json!(100))), Some(100 * 1024));
        // unlimited or missing is no quota
        assert_eq!(quota_of_root(&row(json!("2147483647"), json!("-1"))), None);
        assert_eq!(quota_of_root(&json!({"Id": "r"})), None);
    }

    #[test]
    fn a_broken_quota_answer_is_no_quota() {
        let api = Routes::new(vec![("/api/beta/me/mailfolders/msgfolderroot", Err(403))]);
        assert_eq!(block_on(microsoft_quota(&api)), None);
    }

    #[test]
    fn imap_asks_the_quota_path() {
        let api = Routes::new(vec![(QUOTA_PATH, Ok(json!({"Used": 1024, "Limit": 2048})))]);
        let s = block_on(mailbox_size(&api, true)).unwrap();
        assert_eq!(s, Some(MailboxSize { used: 1024, limit: Some(2048) }));
    }
}
