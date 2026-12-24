// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pull folders and the newest messages into the local cache.

use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};
use store::Store;

use crate::api::MailApi;
use crate::parse::{parse_folder_tree, parse_messages};

pub(crate) const API: &str = "/api/beta/me";
/// outlook well-known folder names, in the order they show in the folder list
/// the rank of Sent Items in WELL_KNOWN
const SENT_RANK: u32 = 2;
const WELL_KNOWN: [&str; 6] = [
    "inbox",
    "drafts",
    "sentitems",
    "deleteditems",
    "junkemail",
    "archive",
];

/// Small on purpose, this runs through the company proxy and we do not want to hammer it.
#[derive(Debug, Clone, Copy)]
pub struct SyncLimits {
    /// all folders, subfolders included
    pub folders: usize,
    /// how many of them get their messages pulled, well-known ones first
    pub message_folders: usize,
    pub messages_per_folder: u32,
    /// the same for the inbox, people look there first
    pub inbox_messages: u32,
    /// subfolder levels below the top
    pub depth: u32,
    /// walk the whole folder tree. Without it the cached tree is used, a big mailbox
    /// has hundreds of folders and that is one request per folder with subfolders.
    pub full_tree: bool,
    /// not when a whole walk was done less then this many seconds ago, also when that
    /// was before the app started. 0: always walk
    pub tree_fresh_secs: i64,
    /// ask the reaction count of the mails in Sent Items (work accounts only)
    pub sent_reactions: bool,
}

impl Default for SyncLimits {
    fn default() -> Self {
        Self {
            // a folder list is cheap, big mailboxes have hundreds of folders
            folders: 5000,
            message_folders: 30,
            messages_per_folder: 50,
            inbox_messages: store::MAX_PAGE,
            depth: 6,
            full_tree: true,
            tree_fresh_secs: 0,
            sent_reactions: false,
        }
    }
}

impl SyncLimits {
    /// Only the folder names and one page of the inbox, like outlook in a browser does.
    /// A other folder gets its list when it is opened, a mail its text.
    pub fn only_opened() -> Self {
        Self {
            message_folders: 1,
            inbox_messages: 50,
            tree_fresh_secs: 12 * 3600,
            ..Self::default()
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub folders: usize,
    pub messages: usize,
    /// folders whose message list failed, the rest still synced
    pub failed_folders: usize,
    pub first_error: Option<String>,
    /// the reaction count of the newest sent mails, when asked (sent_reactions)
    pub sent_reactions: Option<Vec<SentReactionCount>>,
}

/// A mail in Sent Items with its number of reactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentReactionCount {
    pub id: String,
    pub subject: String,
    /// unix seconds
    pub sent: i64,
    pub count: u32,
}

/// The reaction counts out of a Sent Items list answer.
pub(crate) fn sent_counts(list: &serde_json::Value) -> Vec<SentReactionCount> {
    use crate::parse::{clean_field, field};
    let Some(items) = field(list, "value").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(store::MAX_PAGE as usize)
        .filter_map(|m| {
            let id = clean_field(m, "Id", 512);
            let sent = field(m, "ReceivedDateTime")
                .and_then(serde_json::Value::as_str)
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())?
                .timestamp();
            (!id.is_empty()).then(|| SentReactionCount {
                count: crate::reactions::total_of(m).unwrap_or(0),
                subject: clean_field(m, "Subject", 300),
                id,
                sent,
            })
        })
        .collect()
}

/// Folder ids are base64 with / + =, so they must be escaped in the path.
pub(crate) fn encode_segment(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// the fields of a list row, shared with the server search
pub(crate) const SUMMARY_FIELDS: &str = "Subject,BodyPreview,ReceivedDateTime,IsRead,From,Flag,HasAttachments,ConversationId,Categories,InferenceClassification,IsDraft,Importance,ParentFolderId,ToRecipients,MentionsPreview";

/// MentionsPreview is a beta field: a server that does not know it gets the list
/// without it from then on (it would fail the whole list otherwise)
const MENTIONS: &str = ",MentionsPreview";
static MENTIONS_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A list of mails from the server, without @mentions when the server refuses those.
pub(crate) async fn list_json(api: &impl MailApi, path: &str) -> Result<serde_json::Value> {
    use std::sync::atomic::Ordering::Relaxed;
    if MENTIONS_OFF.load(Relaxed) {
        return api.get_json(&plain(path)).await;
    }
    match api.get_json(path).await {
        Err(e)
            if plain(path) != path
                && (format!("{e:#}").contains("MentionsPreview")
                    || crate::api::http_status(&e) == Some(400)) =>
        {
            // only off when it works without: a 400 for an other reason stays an error
            let again = api.get_json(&plain(path)).await?;
            tracing::info!("the server has no @mentions or sizes in lists, asked without them");
            MENTIONS_OFF.store(true, Relaxed);
            Ok(again)
        }
        other => other,
    }
}

/// the size of each mail comes as an extended property (there is no Size field)
const SIZE_EXPAND: &str = "&$expand=SingleValueExtendedProperties($filter=PropertyId%20eq%20'Integer%200x0E08'%20or%20PropertyId%20eq%20'Integer%200x1081')";

/// SIZE_EXPAND with the reaction count, for Sent Items of a work account
fn sent_expand() -> String {
    format!(
        "{}%20or%20PropertyId%20eq%20'{}')",
        SIZE_EXPAND.trim_end_matches(')'),
        crate::reactions::COUNT_PROP
            .replace(' ', "%20")
            .replace('{', "%7B")
            .replace('}', "%7D")
    )
}

fn sent_messages_path(folder_id: &str, top: u32) -> String {
    messages_path(folder_id, top).replace(SIZE_EXPAND, &sent_expand())
}

pub(crate) fn messages_path(folder_id: &str, top: u32) -> String {
    format!(
        "{API}/mailfolders/{}/messages?$top={top}&$select={SUMMARY_FIELDS}{SIZE_EXPAND}&$orderby=ReceivedDateTime%20desc",
        encode_segment(folder_id)
    )
}

/// The list without the extra parts a server may not know (mentions, size).
fn plain(path: &str) -> String {
    path.replace(MENTIONS, "")
        .replace(&sent_expand(), "")
        .replace(SIZE_EXPAND, "")
}

const FOLDER_FIELDS: &str =
    "$top=100&$select=Id,DisplayName,UnreadItemCount,ChildFolderCount,TotalItemCount";

/// The server gives a list in pages, even with a big $top: Sent Items and the rest
/// of the top level were on the second page. Follows the next links, a few at most.
pub(crate) async fn all_pages(api: &impl MailApi, first: &str) -> Result<serde_json::Value> {
    const MAX_PAGES: usize = 20;
    let mut all = Vec::new();
    let mut path = first.to_owned();
    for _ in 0..MAX_PAGES {
        let body = api.get_json(&path).await?;
        let n = crate::parse::field(&body, "value")
            .and_then(|v| v.as_array())
            .map_or(0, |list| {
                all.extend(list.iter().cloned());
                list.len()
            });
        let raw_next = crate::parse::field(&body, "@odata.nextLink").and_then(|v| v.as_str());
        let next = raw_next.and_then(next_path);
        // the path only, the query has no personal data but is long
        tracing::debug!(
            "list page {}: {n} items, next {:?}",
            path.split('?').next().unwrap_or_default(),
            raw_next.map(|l| l.split('?').next().unwrap_or_default())
        );
        match next {
            Some(n) => path = n,
            None => return Ok(serde_json::json!({ "value": all })),
        }
    }
    tracing::warn!("list still had more pages after {MAX_PAGES}, the rest is left out");
    Ok(serde_json::json!({ "value": all }))
}

/// Like all_pages but with a Prefer header (the calendar wants its times in utc) and a
/// cap on the rows, so a huge contact list or calendar can not eat all memory.
pub(crate) async fn pages(
    api: &impl MailApi,
    first: &str,
    prefer: Option<&str>,
    max_items: usize,
) -> Result<Vec<serde_json::Value>> {
    const MAX_PAGES: usize = 50;
    let mut all = Vec::new();
    let mut path = first.to_owned();
    for _ in 0..MAX_PAGES {
        let req = session::FetchRequest {
            prefer: prefer.map(str::to_owned),
            ..session::FetchRequest::get(path)
        };
        let body = api
            .request(req)
            .await?
            .context("empty answer where a list was expected")?;
        let list = crate::parse::field(&body, "value")
            .and_then(|v| v.as_array())
            .context("answer has no value list")?;
        for row in list {
            if all.len() >= max_items {
                tracing::warn!("list cut at {max_items} rows");
                return Ok(all);
            }
            all.push(row.clone());
        }
        let next = crate::parse::field(&body, "@odata.nextLink")
            .and_then(|v| v.as_str())
            .and_then(next_path);
        match next {
            Some(n) => path = n,
            None => return Ok(all),
        }
    }
    tracing::warn!("list still had more pages after {MAX_PAGES}, the rest is left out");
    Ok(all)
}

/// The path of a next link, only when it points to the same api.
fn next_path(link: &str) -> Option<String> {
    let start = link.find("/api/")?;
    let (origin, path) = link.split_at(start);
    // behind the company proxy the host has .mcas.ms at the end
    let origin = origin.to_ascii_lowercase();
    let origin = origin.strip_suffix(".mcas.ms").unwrap_or(&origin);
    let host_ok = origin.is_empty()
        || [
            "https://outlook.office.com",
            "https://outlook.office365.com",
            "https://outlook.cloud.microsoft",
        ]
        .contains(&origin);
    (host_ok && path.starts_with(API)).then(|| path.to_owned())
}

/// All folders breadth first, children right after the walk reaches them. The bool is
/// false when some child list failed, then nothing may be dropped from the cache.
async fn folder_tree(
    api: &impl MailApi,
    limits: SyncLimits,
) -> Result<(Vec<outlook_core::Folder>, bool)> {
    let top = all_pages(api, &format!("{API}/mailfolders?{FOLDER_FIELDS}"))
        .await
        .context("cannot list mail folders")?;
    let mut queue: std::collections::VecDeque<(outlook_core::Folder, u32, u32)> =
        parse_folder_tree(&top, None)?
            .into_iter()
            .map(|(f, n)| (f, n, 0))
            .collect();
    let mut out = Vec::new();
    let mut complete = true;
    while let Some((folder, children, level)) = queue.pop_front() {
        if out.len() >= limits.folders {
            complete = false;
            break;
        }
        if children > 0 && level < limits.depth {
            let path = format!(
                "{API}/mailfolders/{}/childfolders?{FOLDER_FIELDS}",
                encode_segment(&folder.id)
            );
            match all_pages(api, &path)
                .await
                .and_then(|b| parse_folder_tree(&b, Some(&folder.id)))
            {
                Ok(kids) => queue.extend(kids.into_iter().map(|(f, n)| (f, n, level + 1))),
                Err(e) => {
                    tracing::debug!("child folders failed: {e:#}");
                    complete = false;
                }
            }
        } else if children > 0 {
            complete = false;
        }
        out.push(folder);
    }
    Ok((out, complete))
}

/// Older mail of one folder from the server: the page before `before` (unix seconds,
/// the oldest one shown now). Goes in the cache, returns how many came.
pub async fn fetch_older(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    before: i64,
    top: u32,
) -> Result<usize> {
    if before <= 0 {
        let msgs = newest_page(api, store, folder_id, top).await?;
        lock(store)?.upsert_messages(&msgs)?;
        return Ok(msgs.len());
    }
    let mut path = messages_path(folder_id, top.clamp(1, store::MAX_PAGE));
    {
        let t = chrono::DateTime::from_timestamp(before, 0).context("bad date")?;
        let filter = format!("ReceivedDateTime lt {}", t.format("%Y-%m-%dT%H:%M:%SZ"));
        path.push_str("&$filter=");
        path.push_str(&encode_segment(&filter));
    }
    let body = list_json(api, &path).await?;
    let msgs = parse_messages(&body, folder_id)?;
    let mut st = lock(store)?;
    st.upsert_messages(&msgs)?;
    // nothing older at all: then the list goes down to the first mail
    let down_to = msgs.iter().map(|m| m.received).min().unwrap_or(i64::MIN);
    st.filled_down_to(folder_id, down_to)?;
    Ok(msgs.len())
}

/// The newest mails of a folder. When more then `top` came in since the cache was filled
/// there would stay a hole that "load older" never fills, so then a big page is asked.
async fn newest_page(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    top: u32,
) -> Result<Vec<outlook_core::MessageSummary>> {
    let top = top.clamp(1, store::MAX_PAGE);
    let known = lock(store)?.newest(folder_id)?;
    let msgs = parse_messages(&list_json(api, &messages_path(folder_id, top)).await?, folder_id)?;
    let full = known > 0 && top < store::MAX_PAGE && msgs.len() >= top as usize;
    let hole = full && {
        let st = lock(store)?;
        // a new mail with a old Date is new too, else one of those hides the hole
        msgs.iter()
            .all(|m| m.received > known || (m.arrived > known && matches!(st.message(&m.id), Ok(None))))
    };
    if !hole {
        return Ok(msgs);
    }
    let path = messages_path(folder_id, store::MAX_PAGE);
    parse_messages(&list_json(api, &path).await?, folder_id)
}

/// Older mail of one folder by time: all mail of `days` days before `before` (unix
/// seconds, the oldest one shown now), at most `cap` mails, a busy box has hundreds a
/// day. Nothing in that time (a quiet week): the page before it, so that is no end.
/// Known limit (the old page fetch had it too): mails of the very same second as the
/// oldest one, split over two pages, can be missed; the server sorts on that second only.
/// Goes in the cache, returns how many came.
pub async fn fetch_older_days(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
    before: i64,
    days: u32,
    cap: usize,
) -> Result<usize> {
    if before <= 0 {
        // nothing cached yet: just the newest page
        return fetch_older(api, store, folder_id, 0, store::MAX_PAGE).await;
    }
    let from = before.saturating_sub(i64::from(days.max(1)) * 86_400);
    let from_t = chrono::DateTime::from_timestamp(from, 0).context("bad date")?;
    let page = store::MAX_PAGE;
    let mut cursor = before;
    let mut got = 0;
    let mut down_to = before;
    while got < cap {
        let to_t = chrono::DateTime::from_timestamp(cursor, 0).context("bad date")?;
        let filter = format!(
            "ReceivedDateTime lt {} and ReceivedDateTime ge {}",
            to_t.format("%Y-%m-%dT%H:%M:%SZ"),
            from_t.format("%Y-%m-%dT%H:%M:%SZ")
        );
        let path = format!("{}&$filter={}", messages_path(folder_id, page), encode_segment(&filter));
        let msgs = parse_messages(&list_json(api, &path).await?, folder_id)?;
        lock(store)?.upsert_messages(&msgs)?;
        got += msgs.len();
        let oldest = msgs.iter().map(|m| m.received).min().unwrap_or(cursor);
        // a short page is the end of the time, a cursor that does not move would loop
        if msgs.len() < page as usize {
            down_to = from;
            break;
        }
        down_to = oldest.min(cursor);
        if oldest >= cursor {
            break;
        }
        cursor = oldest;
    }
    if got == 0 {
        return fetch_older(api, store, folder_id, from, 100).await;
    }
    lock(store)?.filled_down_to(folder_id, down_to)?;
    Ok(got)
}

/// The oldest mails of a folder, for "Oldest on top": a page at the far end of the list,
/// each next call the page after it. The count of the server says where the end is, so
/// this works the same for outlook and imap. True when the whole folder is here now.
pub async fn fetch_oldest(
    api: &impl MailApi,
    store: &Mutex<Store>,
    folder_id: &str,
) -> Result<bool> {
    const PAGE: u64 = 100;
    /// asked double, so a mail that was deleted in between leaves no hole
    const OVERLAP: u64 = 5;
    /// at most this many pages more when the count of the server is not right
    const TRIES: usize = 5;
    let path = format!(
        "{API}/mailfolders/{}?$select=Id,TotalItemCount",
        encode_segment(folder_id)
    );
    let body = api.get_json(&path).await?;
    let total = body
        .as_object()
        .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case("totalitemcount")))
        .and_then(|(_, v)| v.as_u64())
        .context("the server gave no count for this folder")?;
    let (have, end) = {
        let st = lock(store)?;
        (u64::from(st.old_have(folder_id)?), st.old_end(folder_id)?)
    };
    let left = total.saturating_sub(have);
    let mut skip = left.saturating_sub(PAGE);
    let top = (left - skip + OVERLAP).min(u64::from(store::MAX_PAGE));
    let mut after = skip + top;
    let page = async |skip: u64, top: u64| -> Result<Vec<outlook_core::MessageSummary>> {
        let path = format!("{}&$skip={skip}", messages_path(folder_id, top as u32));
        parse_messages(&list_json(api, &path).await?, folder_id)
    };
    let mut msgs = page(skip, top).await?;
    for _ in 0..TRIES {
        // the server counts mails it does not list: nothing new here, closer to the newest
        let new = msgs.iter().any(|m| end.is_none_or(|e| m.received > e));
        if new || skip == 0 {
            break;
        }
        after = skip;
        skip = skip.saturating_sub(PAGE);
        msgs = page(skip, after - skip).await?;
    }
    for _ in 0..TRIES {
        // old mails were deleted on the server: the page stops before the part we have
        let gap = msgs.iter().map(|m| m.received).min().is_some_and(|t| end.is_some_and(|e| t > e));
        if !gap {
            break;
        }
        let more = page(after, PAGE).await?;
        if more.is_empty() {
            break;
        }
        after += PAGE;
        msgs.extend(more);
    }
    Ok(lock(store)?.add_oldest(folder_id, &msgs, total, skip == 0)?)
}

/// How many days the n-th "Load older mail" of a folder asks: first one day, then
/// more, a quiet folder must not take twenty clicks for a month.
pub fn older_days(press: usize) -> u32 {
    const STEPS: [u32; 5] = [1, 2, 5, 10, 30];
    STEPS[press.min(STEPS.len() - 1)]
}

fn lock(store: &Mutex<Store>) -> Result<std::sync::MutexGuard<'_, Store>> {
    store
        .lock()
        .map_err(|_| anyhow!("mail cache is unavailable"))
}

/// Ask the id of each well-known folder. A failure only costs the nice order, never the sync.
async fn well_known_ranks(api: &impl MailApi) -> Vec<(String, u32)> {
    let mut ranks = Vec::new();
    for (rank, name) in (0u32..).zip(WELL_KNOWN) {
        match api
            .get_json(&format!("{API}/mailfolders/{name}?$select=Id"))
            .await
        {
            Ok(body) => {
                let id = body
                    .as_object()
                    .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case("id")))
                    .and_then(|(_, v)| v.as_str());
                if let Some(id) = id {
                    ranks.push((id.to_owned(), rank));
                }
            }
            Err(e) => tracing::info!("well-known folder {name}: {e:#}"),
        }
    }
    ranks
}

/// A well-known folder that did not answer this time (a hick-up of the server) keeps
/// the id of the last sync, when that folder is still in the tree. Else the inbox lost
/// its icon and its place on top till the next full sync.
fn keep_known_ranks(
    new: Vec<(String, u32)>,
    old: &[(String, u32)],
    folders: &[outlook_core::Folder],
) -> Vec<(String, u32)> {
    let mut out = new;
    for (id, rank) in old {
        let slot_free = !out.iter().any(|(i, r)| r == rank || i == id);
        if slot_free && folders.iter().any(|f| &f.id == id) {
            tracing::info!("well-known folder {rank} did not answer, the last one is kept");
            out.push((id.clone(), *rank));
        }
    }
    out.sort_by_key(|(_, r)| *r);
    out
}

/// When the whole tree was read last, kept in the cache of the account.
const TREE_READ: &str = "folder_tree_read";

fn tree_is_fresh(store: &Mutex<Store>, secs: i64) -> Result<bool> {
    let read = lock(store)?.get_kv(TREE_READ)?.map(|(_, at)| at);
    // a clock that went back gives a age below zero, that is not fresh
    Ok(read.is_some_and(|at| (0..secs).contains(&crate::mime_out::now().timestamp().saturating_sub(at))))
}

pub async fn sync(
    api: &impl MailApi,
    store: &Mutex<Store>,
    limits: SyncLimits,
) -> Result<SyncReport> {
    let cached = if limits.full_tree && !tree_is_fresh(store, limits.tree_fresh_secs)? {
        Vec::new()
    } else {
        lock(store)?.folders()?
    };
    if !cached.is_empty() {
        // only the top level fresh (one request), its unread counts are what people see
        match all_pages(api, &format!("{API}/mailfolders?{FOLDER_FIELDS}"))
            .await
            .and_then(|b| parse_folder_tree(&b, None))
        {
            Ok(top) => {
                // counts only: the tree itself changes on a full walk, never here
                let top: Vec<outlook_core::Folder> = top.into_iter().map(|(f, _)| f).collect();
                lock(store)?.update_unread(&top)?;
            }
            Err(e) => tracing::debug!("top folders: {e:#}"),
        }
        let folders = lock(store)?.folders()?;
        return sync_messages(api, store, limits, folders).await;
    }
    let (folders, complete) = folder_tree(api, limits).await?;
    if !complete {
        tracing::warn!("folder tree not complete, {} folders read", folders.len());
    }
    let old_ranks = lock(store)?.folder_ranks().unwrap_or_default();
    let ranks = keep_known_ranks(well_known_ranks(api).await, &old_ranks, &folders);
    let top_count = folders.iter().filter(|f| f.parent_id.is_none()).count();
    tracing::info!(
        "folder tree: {} folders, {top_count} on the top level",
        folders.len()
    );
    // the inbox hangs at the top level, always. A walk without it there read something
    // wrong, then the cached tree stays as it is instead of being broken up.
    let inbox_ok = ranks
        .iter()
        .find(|(_, r)| *r == 0)
        .is_none_or(|(id, _)| folders.iter().any(|f| &f.id == id && f.parent_id.is_none()));
    if !inbox_ok {
        tracing::error!("folder tree has no inbox on the top level, the cached tree is kept");
        let cached = lock(store)?.folders()?;
        return sync_messages(api, store, limits, cached).await;
    }
    lock(store)?.upsert_folders(&folders)?;
    // the top level list is always whole: a "top level" row it does not have is left
    // over from an older sync (before parents were kept) and goes
    let top: Vec<String> = folders
        .iter()
        .filter(|f| f.parent_id.is_none())
        .map(|f| f.id.clone())
        .collect();
    lock(store)?.drop_stale_top_level(&top)?;
    if complete {
        let ids: Vec<String> = folders.iter().map(|f| f.id.clone()).collect();
        lock(store)?.retain_folders(&ids)?;
    }

    lock(store)?.set_folder_ranks(&ranks)?;
    if complete {
        lock(store)?.put_kv(TREE_READ, b"1", crate::mime_out::now().timestamp())?;
    }
    sync_messages(api, store, limits, folders).await
}

/// The messages of the folders, well-known ones first.
async fn sync_messages(
    api: &impl MailApi,
    store: &Mutex<Store>,
    limits: SyncLimits,
    folders: Vec<outlook_core::Folder>,
) -> Result<SyncReport> {
    let ranks = lock(store)?.folder_ranks()?;
    // well-known folders get their mail first, the rest in list order
    let rank_of = |id: &str| {
        ranks
            .iter()
            .find(|(r, _)| r == id)
            .map_or(u32::MAX, |(_, n)| *n)
    };
    let mut order: Vec<&outlook_core::Folder> = folders.iter().collect();
    order.sort_by_key(|f| rank_of(&f.id));
    order.truncate(limits.message_folders);

    let mut report = SyncReport {
        folders: folders.len(),
        ..SyncReport::default()
    };
    let top = limits.messages_per_folder.clamp(1, store::MAX_PAGE);
    for folder in order {
        let top = if rank_of(&folder.id) == 0 {
            limits.inbox_messages.clamp(1, store::MAX_PAGE)
        } else {
            top
        };
        let sent = limits.sent_reactions && rank_of(&folder.id) == SENT_RANK;
        let parsed = if sent {
            let listed = list_json(api, &sent_messages_path(&folder.id, top)).await;
            if let Ok(b) = &listed {
                report.sent_reactions = Some(sent_counts(b));
            }
            listed.and_then(|b| parse_messages(&b, &folder.id))
        } else {
            newest_page(api, store, &folder.id, top).await
        };
        match parsed {
            Ok(msgs) => {
                lock(store)?.upsert_messages(&msgs)?;
                report.messages += msgs.len();
            }
            Err(e) => {
                // no session means every next folder fails the same, stop here
                if format!("{e:#}").contains("session is not running") {
                    return Err(e);
                }
                tracing::warn!("folder sync failed: {e:#}");
                report.failed_folders += 1;
                report.first_error.get_or_insert_with(|| format!("{e:#}"));
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn a_well_known_folder_that_did_not_answer_keeps_its_rank() {
        let f = |id: &str| outlook_core::Folder {
            id: id.into(),
            ..Default::default()
        };
        let tree = vec![f("in"), f("dr"), f("sent")];
        let old = vec![
            ("in".to_owned(), 0),
            ("dr".to_owned(), 1),
            ("gone".to_owned(), 2),
        ];
        // inbox did not answer this time, drafts did
        let got = keep_known_ranks(vec![("dr".to_owned(), 1)], &old, &tree);
        assert_eq!(got, vec![("in".to_owned(), 0), ("dr".to_owned(), 1)]);
        // a new answer wins over the old id, a folder no more in the tree is not kept
        let got = keep_known_ranks(vec![("sent".to_owned(), 0)], &old, &tree);
        assert_eq!(got, vec![("sent".to_owned(), 0), ("dr".to_owned(), 1)]);
    }

    struct Fake;

    impl MailApi for Fake {
        async fn get_json(&self, path: &str) -> Result<Value> {
            if path.starts_with("/api/beta/me/mailfolders?") {
                return Ok(json!({"value": [
                    {"Id": "in/box=", "DisplayName": "Inbox", "UnreadItemCount": 1},
                    {"Id": "broken", "DisplayName": "Broken"}
                ]}));
            }
            if path.starts_with("/api/beta/me/mailfolders/inbox?") {
                return Ok(json!({"Id": "in/box="}));
            }
            if path.contains("/mailfolders/in%2Fbox%3D/messages") {
                return Ok(
                    json!({"value": [{"Id": "m1", "Subject": "Hi", "ReceivedDateTime": "2026-11-27T10:00:00Z"}]}),
                );
            }
            Err(anyhow!("http 403"))
        }
    }

    fn block_on<F: Future>(f: F) -> F::Output {
        // tiny executor, the fake never really waits
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut f = std::pin::pin!(f);
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    #[test]
    fn older_mail_goes_in_growing_steps_of_days() {
        let got: Vec<u32> = (0..7).map(older_days).collect();
        assert_eq!(got, [1, 2, 5, 10, 30, 30, 30]);
    }

    #[test]
    fn older_mail_by_days_asks_a_time_window_and_falls_back_when_it_is_empty() {
        let two = json!({"value": [
            {"Id": "a", "Subject": "One", "ReceivedDateTime": "2026-12-01T10:00:00Z"},
            {"Id": "b", "Subject": "Two", "ReceivedDateTime": "2026-12-01T09:00:00Z"}
        ]});
        let api = crate::testkit::Routes::new(vec![("/api/beta/me/mailfolders/f/", Ok(two))]);
        let store = Mutex::new(Store::open_in_memory().unwrap());
        // 2 dec 00:00 utc, one day back
        let n = block_on(fetch_older_days(&api, &store, "f", 1_796_169_600, 1, 1000)).unwrap();
        assert_eq!(n, 2);
        let paths = api.paths();
        // a short page: one request, with both ends of the day in it
        assert_eq!(paths.len(), 1);
        assert!(paths[0].contains("2026-12-02T00%3A00%3A00Z") && paths[0].contains("2026-12-01T00%3A00%3A00Z"), "{}", paths[0]);
        // a quiet day: the page before it, so it is not the end
        let empty = crate::testkit::Routes::new(vec![("/api/beta/me/", Ok(json!({"value": []})))]);
        let n = block_on(fetch_older_days(&empty, &store, "f", 1_796_169_600, 1, 1000)).unwrap();
        assert_eq!((n, empty.paths().len()), (0, 2));
    }

    #[test]
    fn sync_keeps_going_when_one_folder_fails() {
        let store = Mutex::new(Store::open_in_memory().unwrap());
        let report = block_on(sync(&Fake, &store, SyncLimits::default())).unwrap();
        assert_eq!(
            (report.folders, report.messages, report.failed_folders),
            (2, 1, 1)
        );
        assert!(report.first_error.unwrap().contains("403"));
        let s = store.lock().unwrap();
        // inbox first through its well-known rank, even though "Broken" sorts before it
        let names: Vec<_> = s.folders().unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["Inbox", "Broken"]);
        assert_eq!(s.messages("in/box=", 10).unwrap()[0].subject, "Hi");
    }

    #[test]
    fn only_opened_lists_the_inbox_and_no_other_folder() {
        let tree = json!({"value": [
            {"Id": "a", "DisplayName": "Archive"}, {"Id": "in", "DisplayName": "Inbox"}
        ]});
        let api = crate::testkit::Routes::new(vec![
            ("/api/beta/me/mailfolders/inbox?", Ok(json!({"Id": "in"}))),
            ("/api/beta/me/mailfolders?", Ok(tree)),
            ("/api/beta/me/", Ok(json!({"value": []}))),
        ]);
        let store = Mutex::new(Store::open_in_memory().unwrap());
        block_on(sync(&api, &store, SyncLimits::only_opened())).unwrap();
        let lists: Vec<String> = api.paths().into_iter().filter(|p| p.contains("/messages?")).collect();
        assert_eq!(lists.len(), 1, "{lists:?}");
        assert!(lists[0].contains("/in/messages?$top=50"), "{lists:?}");
        // the next start of the app does not read the whole tree again
        let walks = |api: &crate::testkit::Routes| {
            api.paths().iter().filter(|p| p.contains("/mailfolders/inbox?")).count()
        };
        assert_eq!(walks(&api), 1);
        block_on(sync(&api, &store, SyncLimits::only_opened())).unwrap();
        assert_eq!(walks(&api), 1);
        // the Sync button does
        let all = SyncLimits { tree_fresh_secs: 0, ..SyncLimits::only_opened() };
        block_on(sync(&api, &store, all)).unwrap();
        assert_eq!(walks(&api), 2);
    }

    #[test]
    fn the_oldest_page_is_at_the_far_end() {
        let old = json!({"value": [
            {"Id": "b", "ReceivedDateTime": "2019-01-02T11:00:00Z"},
            {"Id": "a", "ReceivedDateTime": "2019-01-01T11:00:00Z"}
        ]});
        let api = crate::testkit::Routes::new(vec![
            ("/api/beta/me/mailfolders/f?", Ok(json!({"Id": "f", "TotalItemCount": 1000}))),
            ("/api/beta/me/mailfolders/f/messages", Ok(old)),
        ]);
        let store = Mutex::new(Store::open_in_memory().unwrap());
        let new = json!({"value": [{"Id": "n", "ReceivedDateTime": "2026-11-20T11:00:00Z"}]});
        let new = parse_messages(&new, "f").unwrap();
        lock(&store).unwrap().upsert_messages(&new).unwrap();
        assert!(!block_on(fetch_oldest(&api, &store, "f")).unwrap());
        let last = api.paths().pop().unwrap();
        assert!(last.contains("$top=105&") && last.ends_with("&$skip=900"), "{last}");
        // the normal list does not show them, and goes on from its own oldest
        assert_eq!(store.lock().unwrap().messages("f", 10).unwrap().len(), 1);
        // the next page starts before the two we have
        assert!(!block_on(fetch_oldest(&api, &store, "f")).unwrap());
        assert!(api.paths().iter().any(|p| p.ends_with("&$skip=898")), "{:?}", api.paths());
        // it gets the same two again, so it looks closer to the newest, not forever
        assert!(api.paths().pop().unwrap().ends_with("&$skip=398"), "{:?}", api.paths());
        // a small folder comes whole
        let api = crate::testkit::Routes::new(vec![
            ("/api/beta/me/mailfolders/f?", Ok(json!({"Id": "f", "TotalItemCount": 3}))),
            ("/api/beta/me/mailfolders/f/messages", Ok(json!({"value": []}))),
        ]);
        let store = Mutex::new(Store::open_in_memory().unwrap());
        assert!(block_on(fetch_oldest(&api, &store, "f")).unwrap());
    }

    #[test]
    fn more_new_mail_than_one_page_leaves_no_hole() {
        let list = json!({"value": [
            {"Id": "c", "ReceivedDateTime": "2026-11-27T12:00:00Z"},
            {"Id": "b", "ReceivedDateTime": "2026-11-27T11:00:00Z"}
        ]});
        let api = crate::testkit::Routes::new(vec![("/api/beta/me/", Ok(list))]);
        let store = Mutex::new(Store::open_in_memory().unwrap());
        // nothing known yet: one page is enough
        block_on(fetch_older(&api, &store, "f", 0, 2)).unwrap();
        assert_eq!(api.paths().len(), 1);
        // the newest known one is in the page: still one request
        block_on(fetch_older(&api, &store, "f", 0, 2)).unwrap();
        assert_eq!(api.paths().len(), 2);
        // all mails of the page are newer then what is known: the big page too
        let store = Mutex::new(Store::open_in_memory().unwrap());
        let old = json!({"value": [{"Id": "a", "ReceivedDateTime": "2026-11-20T11:00:00Z"}]});
        let old = parse_messages(&old, "f").unwrap();
        lock(&store).unwrap().upsert_messages(&old).unwrap();
        block_on(fetch_older(&api, &store, "f", 0, 2)).unwrap();
        let paths = api.paths();
        assert_eq!(paths.len(), 4, "{paths:?}");
        assert!(paths[3].contains(&format!("$top={}", store::MAX_PAGE)), "{paths:?}");
        // one of them with a old Date does not hide the hole
        let late = json!({"value": [
            {"Id": "c", "ReceivedDateTime": "2026-11-27T12:00:00Z"},
            {"Id": "d", "ReceivedDateTime": "2001-01-01T11:00:00Z", "ArrivedAt": 1_800_000_000}
        ]});
        let api = crate::testkit::Routes::new(vec![("/api/beta/me/", Ok(late))]);
        let store = Mutex::new(Store::open_in_memory().unwrap());
        lock(&store).unwrap().upsert_messages(&old).unwrap();
        block_on(fetch_older(&api, &store, "f", 0, 2)).unwrap();
        assert_eq!(api.paths().len(), 2);
    }

    #[test]
    fn sent_items_get_the_reaction_count() {
        let p = sent_messages_path("sent", 50);
        assert!(p.contains("0x0E08") && p.contains("ReactionsCount") && !p.contains(' '));
        // the plain list leaves both out
        assert!(!plain(&p).contains("$expand"));
        assert!(!messages_path("sent", 50).contains("ReactionsCount"));
        let list = json!({"value": [
            {"Id": "a", "Subject": "Plan", "ReceivedDateTime": "2026-11-27T10:00:00Z",
             "SingleValueExtendedProperties": [
                {"PropertyId": crate::reactions::COUNT_PROP, "Value": "2"}]},
            {"Id": "b", "ReceivedDateTime": "2026-11-27T10:00:00Z"},
            {"Id": "c", "ReceivedDateTime": "no date"},
            {"Subject": "no id", "ReceivedDateTime": "2026-11-27T10:00:00Z"}
        ]});
        let c = sent_counts(&list);
        assert_eq!(c.len(), 2);
        assert_eq!(
            (c[0].id.as_str(), c[0].count, c[0].subject.as_str()),
            ("a", 2, "Plan")
        );
        assert_eq!(c[1].count, 0);
        assert!(sent_counts(&json!([])).is_empty());
    }

    #[test]
    fn ids_are_escaped_and_paths_pass_validation() {
        assert_eq!(encode_segment("a/b+c="), "a%2Fb%2Bc%3D");
        let p = messages_path("AAMk/x+y=", 50);
        assert!(p.starts_with("/api/beta/me/mailfolders/AAMk%2Fx%2By%3D/messages?$top=50"));
        assert!(!p.contains(' '));
    }

    #[test]
    fn next_links_stay_on_the_api() {
        let api_path = format!("{API}/mailfolders?$skip=100");
        assert_eq!(
            next_path(&format!("https://outlook.office.com{api_path}")),
            Some(api_path.clone())
        );
        assert_eq!(
            next_path(&format!("https://outlook.office.com.mcas.ms{api_path}")),
            Some(api_path.clone())
        );
        assert_eq!(next_path(&format!("https://evil.example{api_path}")), None);
        assert_eq!(next_path("https://outlook.office.com/api/v2.0/x"), None);
    }

    struct NoMentions;

    impl MailApi for NoMentions {
        async fn get_json(&self, path: &str) -> Result<Value> {
            if path.contains("MentionsPreview") {
                anyhow::bail!(
                    "/x gave http 400: Could not find a property named 'MentionsPreview'"
                );
            }
            Ok(json!({"value": [{"Id": "1", "MentionsPreview": {"IsMentioned": true}}]}))
        }
    }

    #[test]
    fn a_server_without_mentions_still_gives_the_list() {
        let path = messages_path("inbox", 5);
        assert!(path.contains(MENTIONS));
        let v = crate::actions::tests::block_on(list_json(&NoMentions, &path)).unwrap();
        assert_eq!(v["value"][0]["Id"], "1");
        let msgs = parse_messages(&v, "inbox").unwrap();
        assert!(msgs[0].mentioned);
    }
}
