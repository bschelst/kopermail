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
    let mut hidden = true;
    let top = list(api, &format!("{API}/mailfolders"), &mut hidden)
        .await
        .context("cannot list mail folders")?;
    let mut queue: std::collections::VecDeque<(String, u64, Option<u64>, u32)> =
        rows(&top).into_iter().map(|(i, k, b)| (i, k, b, 0)).collect();
    let (mut used, mut seen, mut sized) = (0u64, 0usize, 0usize);
    while let Some((id, kids, bytes, level)) = queue.pop_front() {
        seen += 1;
        if seen > MAX_FOLDERS || (kids > 0 && level >= MAX_DEPTH) {
            tracing::warn!("folder sizes: tree too big or deep, no size");
            return Ok(None);
        }
        if let Some(b) = bytes {
            used = used.saturating_add(b);
            sized += 1;
        }
        if kids > 0 {
            let base = format!("{API}/mailfolders/{}/childfolders", encode_segment(&id));
            let body = list(api, &base, &mut hidden).await.context("cannot list child folders")?;
            queue.extend(rows(&body).into_iter().map(|(i, k, b)| (i, k, b, level + 1)));
        }
    }
    tracing::debug!(folders = seen, sized, "mailbox size summed");
    Ok((sized > 0).then_some(MailboxSize { used, limit: None }))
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
    fn imap_asks_the_quota_path() {
        let api = Routes::new(vec![(QUOTA_PATH, Ok(json!({"Used": 1024, "Limit": 2048})))]);
        let s = block_on(mailbox_size(&api, true)).unwrap();
        assert_eq!(s, Some(MailboxSize { used: 1024, limit: Some(2048) }));
    }
}
