// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Folder work and work on many messages at once: create, rename, delete and empty
//! folders, mark all read, sweep a sender, and the server side search.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt as _;
use futures_util::stream::FuturesOrdered;
use outlook_core::MessageSummary;
use serde_json::{Value, json};
use session::{FetchRequest, Method};

use crate::actions::{MoveTarget, delete, delete_found_nothing, move_to, req, set_read};
use crate::api::{MailApi, answer_lost};
use crate::parse::{field, parse_messages};
use crate::sync::{API, SUMMARY_FIELDS, encode_segment};

/// one run never touches more than this, a sweep of a huge folder goes in rounds
pub const MAX_BULK: usize = 500;
/// bulk requests that run at the same time
const BULK_PARALLEL: usize = 4;
const PAGE: u32 = 100;
const MAX_FOLDER_NAME: usize = 255;
const MAX_QUERY: usize = 200;

fn folder_path(id: &str) -> String {
    format!("{API}/mailfolders/{}", encode_segment(id))
}

/// Where the messages of a search are: one folder or the whole mailbox.
pub(crate) fn messages_base(folder: Option<&str>) -> String {
    folder.map_or_else(|| API.to_owned(), folder_path)
}

fn clean_name(name: &str) -> Result<String> {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    if name.is_empty() {
        bail!("the folder needs a name");
    }
    if name.chars().count() > MAX_FOLDER_NAME {
        bail!("the folder name is too long");
    }
    Ok(name)
}

/// New folder at the top, or under `parent`. Returns the new id.
pub async fn create_folder(api: &impl MailApi, parent: Option<&str>, name: &str) -> Result<String> {
    let path = match parent {
        Some(p) => format!("{}/childfolders", folder_path(p)),
        None => format!("{API}/mailfolders"),
    };
    let body = json!({ "DisplayName": clean_name(name)? });
    let v = api
        .request(req(Method::Post, path, Some(body)))
        .await?
        .context("outlook made no folder")?;
    field(&v, "Id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .context("the new folder has no id")
}

pub async fn rename_folder(api: &impl MailApi, id: &str, name: &str) -> Result<()> {
    let body = json!({ "DisplayName": clean_name(name)? });
    api.request(req(Method::Patch, folder_path(id), Some(body)))
        .await?;
    Ok(())
}

/// Move a folder (with its subfolders and mail) under another folder.
pub async fn move_folder(api: &impl MailApi, id: &str, new_parent: &str) -> Result<()> {
    if id == new_parent {
        bail!("a folder can not go into itself");
    }
    let body = json!({ "DestinationId": new_parent });
    api.request(req(
        Method::Post,
        format!("{}/move", folder_path(id)),
        Some(body),
    ))
    .await?;
    Ok(())
}

/// The folder and what is in it go to Deleted Items, like in outlook.
pub async fn delete_folder(api: &impl MailApi, id: &str) -> Result<()> {
    api.request(req(Method::Delete, folder_path(id), None))
        .await?;
    Ok(())
}

/// Which messages of a folder a bulk action is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    All,
    Unread,
    From(String),
}

/// odata string literal, a quote is doubled
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn pick_filter(pick: &Pick) -> Result<Option<String>> {
    Ok(match pick {
        Pick::All => None,
        Pick::Unread => Some("IsRead eq false".into()),
        Pick::From(sender) => {
            let addr = crate::compose::bare_address(sender).context("not a mail address")?;
            Some(format!("From/EmailAddress/Address eq {}", literal(addr)))
        }
    })
}

pub(crate) fn ids_path(folder: &str, pick: &Pick) -> Result<String> {
    let mut path = format!("{}/messages?$select=Id&$top={PAGE}", folder_path(folder));
    if let Some(f) = pick_filter(pick)? {
        path.push_str("&$filter=");
        path.push_str(&encode_segment(&f));
    }
    Ok(path)
}

/// Ids of the picked messages, the newest pages first, at most MAX_BULK.
pub async fn message_ids(api: &impl MailApi, folder: &str, pick: &Pick) -> Result<Vec<String>> {
    let base = ids_path(folder, pick)?;
    let mut ids = Vec::new();
    let mut skip = 0usize;
    while ids.len() < MAX_BULK {
        let v = api.get_json(&format!("{base}&$skip={skip}")).await?;
        let page: Vec<String> = field(&v, "value")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(|m| field(m, "Id").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let n = page.len();
        ids.extend(page);
        // a mark-read or move changes the list under us, then skip must not grow
        if n < PAGE as usize {
            break;
        }
        skip += n;
    }
    ids.truncate(MAX_BULK);
    Ok(ids)
}

/// What to do with every picked message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BulkAction {
    MarkRead,
    Delete { permanent: bool },
    Move(MoveTarget),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BulkReport {
    pub done: Vec<String>,
    pub failed: usize,
    pub first_error: Option<String>,
    /// the list for a next round did not come: there can be more to do
    pub cut_off: bool,
}

/// How far a bulk action is, for the status bar: done (or failed) and the total.
#[derive(Debug, Default)]
pub struct BulkProgress {
    pub handled: std::sync::atomic::AtomicUsize,
    pub total: std::sync::atomic::AtomicUsize,
    /// done since the screen last took them, so the list and the count follow as it goes
    pub fresh: std::sync::Mutex<Vec<String>>,
}

impl BulkProgress {
    /// The mails done since the last call.
    pub fn take_fresh(&self) -> Vec<String> {
        std::mem::take(&mut *self.fresh.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// A few at a time (BULK_PARALLEL), the rest goes on when one fails.
pub async fn apply(api: &impl MailApi, ids: &[String], action: &BulkAction) -> BulkReport {
    apply_counted(api, ids, action, &BulkProgress::default()).await
}

/// The same, counting in `progress` as it goes.
pub async fn apply_counted(
    api: &impl MailApi,
    ids: &[String],
    action: &BulkAction,
    progress: &BulkProgress,
) -> BulkReport {
    use std::sync::atomic::Ordering;
    let mut report = BulkReport::default();
    // a round of a bigger run: the total only grows (it may be known up front)
    let after = progress.handled.load(Ordering::Relaxed) + ids.len().min(MAX_BULK);
    progress.total.fetch_max(after, Ordering::Relaxed);
    // a few at the same time, the answers come back in the order of `ids`. A named
    // async fn and no closure in a stream: that one lost its lifetimes in the Send
    // check where the app spawns this
    let mut todo = ids.iter().take(MAX_BULK);
    let mut running = FuturesOrdered::new();
    loop {
        while running.len() < BULK_PARALLEL {
            let Some(id) = todo.next() else { break };
            running.push_back(apply_one(api, id, action));
        }
        let Some((id, r)) = running.next().await else { break };
        // counted when it is done, the bar ran before the real work out
        progress.handled.fetch_add(1, Ordering::Relaxed);
        match r {
            Ok(()) => {
                report.done.push(id.clone());
                progress
                    .fresh
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(id.clone());
            }
            Err(e) => {
                report.failed += 1;
                report.first_error.get_or_insert_with(|| format!("{e:#}"));
            }
        }
    }
    report
}

/// the page gets this long to come back before the second try
const LOST_RETRY_AFTER: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 4 });

/// One mail of a bulk run. When its answer got lost it goes once more.
async fn apply_one<'a, A: MailApi>(
    api: &'a A,
    id: &'a String,
    action: &'a BulkAction,
) -> (&'a String, Result<()>) {
    let first = try_one(api, id, action).await;
    if !first.as_ref().is_err_and(answer_lost) {
        return (id, first);
    }
    tracing::info!("bulk: an answer got lost in a page load, that mail goes once more");
    tokio::time::sleep(LOST_RETRY_AFTER).await;
    let again = match try_one(api, id, action).await {
        // the first try did delete it
        Err(e) if matches!(action, BulkAction::Delete { .. }) && delete_found_nothing(&e) => Ok(()),
        r => r,
    };
    (id, again)
}

async fn try_one(api: &impl MailApi, id: &str, action: &BulkAction) -> Result<()> {
    match action {
        BulkAction::MarkRead => set_read(api, id, true).await,
        BulkAction::Delete { permanent } => delete(api, id, *permanent).await,
        BulkAction::Move(t) => move_to(api, id, t).await.map(|_| ()),
    }
}

/// Mark all read, empty a folder, sweep a sender: pick, then apply.
pub async fn bulk(
    api: &impl MailApi,
    folder: &str,
    pick: &Pick,
    action: &BulkAction,
) -> Result<BulkReport> {
    bulk_counted(api, folder, pick, action, &BulkProgress::default()).await
}

/// The same, counting in `progress`.
pub async fn bulk_counted(
    api: &impl MailApi,
    folder: &str,
    pick: &Pick,
    action: &BulkAction,
    progress: &BulkProgress,
) -> Result<BulkReport> {
    use std::sync::atomic::Ordering;
    // the whole size up front for "x of y", when the pick allows it
    if let Some(total) = picked_total(api, folder, pick).await {
        progress.total.store(total, Ordering::Relaxed);
    }
    // MAX_BULK at a time, again until nothing is left: an empty folder of 8000 mails
    // is 16 rounds, not one of 500
    let mut report = BulkReport::default();
    for round in 0..MAX_ROUNDS {
        let ids = match message_ids(api, folder, pick).await {
            Ok(ids) => ids,
            Err(e) if round == 0 => return Err(e),
            // the rounds before this one are done, the caller has to know which mails
            Err(e) => {
                report.first_error.get_or_insert_with(|| format!("{e:#}"));
                report.cut_off = true;
                break;
            }
        };
        if ids.is_empty() {
            break;
        }
        let round = apply_counted(api, &ids, action, progress).await;
        // nothing got done this round: stop, the same ones would come again
        let stuck = round.done.is_empty();
        report.failed += round.failed;
        if report.first_error.is_none() {
            report.first_error = round.first_error;
        }
        report.done.extend(round.done);
        if stuck || ids.len() < MAX_BULK {
            break;
        }
    }
    Ok(report)
}

/// rounds of MAX_BULK in one bulk action at most (100 000 mails)
const MAX_ROUNDS: usize = 200;

/// How many mails the pick will touch, from the folder counts; None when unknown.
async fn picked_total(api: &impl MailApi, folder: &str, pick: &Pick) -> Option<usize> {
    let field_name = match pick {
        Pick::All => "TotalItemCount",
        Pick::Unread => "UnreadItemCount",
        Pick::From(_) => return None,
    };
    let v = api
        .get_json(&format!("{}?$select={field_name}", folder_path(folder)))
        .await
        .ok()?;
    field(&v, field_name)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
}

/// The server search, like the search box in outlook web. With a folder only in that
/// one: the whole mailbox gives the newest hits and those were often all in the inbox.
pub async fn search(
    api: &impl MailApi,
    query: &str,
    top: u32,
    folder: Option<&str>,
) -> Result<Vec<MessageSummary>> {
    let q: String = query
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .take(MAX_QUERY)
        .collect();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let path = format!(
        "{}/messages?$search={}&$top={}&$select={SUMMARY_FIELDS}",
        messages_base(folder),
        encode_segment(&format!("\"{q}\"")),
        top.clamp(1, store::MAX_PAGE)
    );
    search_path(api, &path).await
}

/// Run a search path and give the hits their folder.
pub(crate) async fn search_path(api: &impl MailApi, path: &str) -> Result<Vec<MessageSummary>> {
    let v = crate::sync::list_json(api, path).await?;
    let mut list = parse_messages(&v, "")?;
    // a search hit knows its folder through ParentFolderId
    if let Some(items) = field(&v, "value").and_then(Value::as_array) {
        for m in &mut list {
            let parent = items
                .iter()
                .find(|i| field(i, "Id").and_then(Value::as_str) == Some(&m.id))
                .and_then(|i| field(i, "ParentFolderId"))
                .and_then(Value::as_str);
            if let Some(p) = parent {
                m.folder_id = p.to_owned();
            }
        }
    }
    Ok(list)
}

/// The mail as a .eml (MIME). Through the page it comes back as text, fine for MIME.
pub async fn mime(api: &impl MailApi, id: &str) -> Result<String> {
    let path = format!("{}/$value", crate::actions::message_path(id));
    let r = api.raw(FetchRequest::get(path)).await?;
    Ok(r)
}

/// Only the header lines of a mail as text, one "Name: Value" per line. Empty when
/// the server gave none, then the caller can fall back to the whole mail.
pub async fn headers(api: &impl MailApi, id: &str) -> Result<String> {
    let path = format!(
        "{}?$select=InternetMessageHeaders",
        crate::actions::message_path(id)
    );
    let v = api.get_json(&path).await?;
    let lines: Vec<String> = crate::parse::field(&v, "InternetMessageHeaders")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .take(500)
                .filter_map(|h| {
                    let name = crate::parse::field(h, "Name")?.as_str()?;
                    let value = crate::parse::field(h, "Value")?.as_str()?;
                    // a line break in a value would end the block early, later headers lost
                    let clean = |s: &str| s.replace(['\r', '\n'], " ");
                    Some(format!("{}: {}", clean(name), clean(value)))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(lines.join("\r\n"))
}

/// Unread count of one folder from the server, after mails left it.
pub async fn unread_count(api: &impl MailApi, folder_id: &str) -> Result<u32> {
    let v = api
        .get_json(&format!(
            "{API}/mailfolders/{}?$select=UnreadItemCount",
            encode_segment(folder_id)
        ))
        .await?;
    Ok(crate::parse::field(&v, "UnreadItemCount")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::{Recorder, block_on};

    #[test]
    fn folder_requests() {
        let api = Recorder {
            answer: Some(json!({"Id": "f2"})),
            ..Default::default()
        };
        assert_eq!(
            block_on(create_folder(&api, Some("f/1"), " Projects ")).unwrap(),
            "f2"
        );
        block_on(rename_folder(&api, "f2", "Work")).unwrap();
        assert!(block_on(rename_folder(&api, "f2", "  ")).is_err());
        block_on(delete_folder(&api, "f2")).unwrap();
        let c = api.calls.lock().unwrap();
        assert_eq!(c[0].path, "/api/beta/me/mailfolders/f%2F1/childfolders");
        assert_eq!(c[0].body, Some(json!({"DisplayName": "Projects"})));
        assert_eq!(c[1].method, Method::Patch);
        assert_eq!(c[2].method, Method::Delete);
    }

    #[test]
    fn filters_are_escaped() {
        let p = ids_path("inbox", &Pick::From("O'Neil <o'neil@x.com>".into())).unwrap();
        assert!(
            p.contains("$filter=From%2FEmailAddress%2FAddress%20eq%20%27o%27%27neil%40x.com%27")
        );
        assert!(ids_path("inbox", &Pick::From("nope".into())).is_err());
        assert!(
            ids_path("inbox", &Pick::Unread)
                .unwrap()
                .contains("IsRead%20eq%20false")
        );
        assert!(!p.contains(' ') && !p.contains('\''));
    }

    #[test]
    fn bulk_goes_on_after_a_failure() {
        let api = Recorder {
            answer: Some(json!({"value": [{"Id": "a"}, {"Id": "b"}]})),
            ..Default::default()
        };
        let r = block_on(bulk(&api, "inbox", &Pick::Unread, &BulkAction::MarkRead)).unwrap();
        assert_eq!(r.done, ["a", "b"]);
    }

    /// One round of mails, after that the list does not come anymore.
    #[derive(Default)]
    struct OneRound {
        given: std::sync::atomic::AtomicUsize,
        broken: bool,
    }

    impl MailApi for OneRound {
        async fn get_json(&self, path: &str) -> Result<Value> {
            if !path.contains("$skip=") {
                return Ok(Value::Null);
            }
            let from = self.given.fetch_add(PAGE as usize, std::sync::atomic::Ordering::Relaxed);
            if self.broken || from >= MAX_BULK {
                bail!("no connection");
            }
            let page: Vec<Value> = (from..from + PAGE as usize).map(|i| json!({"Id": format!("m{i}")})).collect();
            Ok(json!({ "value": page }))
        }

        async fn request(&self, _req: FetchRequest) -> Result<Option<Value>> {
            Ok(None)
        }
    }

    #[tokio::test]
    async fn a_next_round_that_fails_keeps_what_was_done() {
        let delete = BulkAction::Delete { permanent: true };
        let r = bulk(&OneRound::default(), "inbox", &Pick::All, &delete).await.unwrap();
        assert_eq!((r.done.len(), r.failed, r.cut_off), (MAX_BULK, 0, true));
        assert!(r.first_error.unwrap().contains("no connection"));
        // the first list already: nothing was done, that is an error
        let broken = OneRound { broken: true, ..Default::default() };
        assert!(bulk(&broken, "inbox", &Pick::All, &delete).await.is_err());
    }

    /// Gives these errors one by one, after that every request works.
    #[derive(Default)]
    struct Failing {
        errors: std::sync::Mutex<Vec<&'static str>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl MailApi for Failing {
        async fn get_json(&self, _path: &str) -> Result<Value> {
            Ok(Value::Null)
        }

        async fn request(&self, _req: FetchRequest) -> Result<Option<Value>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut errors = self.errors.lock().unwrap();
            if errors.is_empty() { Ok(None) } else { bail!(errors.remove(0)) }
        }
    }

    /// one mail through a bulk run: done, failed and how many requests it took
    async fn one_mail(errors: &[&'static str], action: BulkAction) -> (usize, usize, usize) {
        let api = Failing { errors: std::sync::Mutex::new(errors.to_vec()), ..Default::default() };
        let r = apply(&api, &["a".to_owned()], &action).await;
        (r.done.len(), r.failed, api.calls.into_inner())
    }

    #[tokio::test]
    async fn a_lost_answer_goes_once_more() {
        const LOST: &str = "Runtime.evaluate failed: devtools: Inspected target navigated or closed";
        const GONE: &str = "/api/beta/me/messages/:id gave http 404: {}";
        let delete = || BulkAction::Delete { permanent: true };
        assert_eq!(one_mail(&[LOST], delete()).await, (1, 0, 2));
        // the first try did delete it, only the answer was lost
        assert_eq!(one_mail(&[LOST, GONE], delete()).await, (1, 0, 2));
        // a move that finds nothing can also be the target folder, that stays a failure
        let to = BulkAction::Move(MoveTarget::Folder("f".into()));
        assert_eq!(one_mail(&[LOST, GONE], to).await, (0, 1, 2));
        // twice lost: no third try
        assert_eq!(one_mail(&[LOST, LOST], delete()).await, (0, 1, 2));
        // the server said no: not again
        assert_eq!(one_mail(&["x gave http 403: {}"], delete()).await, (0, 1, 1));
    }

    #[test]
    fn search_query_is_cleaned() {
        let api = Recorder {
            answer: Some(json!({"value": [{"Id": "m", "ParentFolderId": "inbox"}]})),
            ..Default::default()
        };
        assert!(block_on(search(&api, "  ", 10, None)).unwrap().is_empty());
        let hits = block_on(search(&api, "a \"b\" c", 10, Some("sent"))).unwrap();
        assert_eq!(hits[0].folder_id, "inbox");
    }
}
