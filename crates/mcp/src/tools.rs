// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::{Arc, Mutex, RwLock};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData as McpError, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use store::Store;

use crate::policy::Policy;

const DEFAULT_LIMIT: u32 = 25;
/// the most messages one call gives back, what the schema promises
const MAX_LIMIT: u32 = 200;
/// the furthest an agent may page, far past any real folder. OFFSET in sqlite walks
/// all skipped rows, so a absurd number is refused in stead of counted out
const MAX_OFFSET: u32 = 10_000_000;
/// longest search text we accept, a subject line fits easy in this
const MAX_QUERY_CHARS: usize = 200;

/// the search text, trimmed. empty means no search. too long is refused
fn clean_query(query: Option<&str>) -> Result<Option<&str>, McpError> {
    let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) else {
        return Ok(None);
    };
    if q.chars().count() > MAX_QUERY_CHARS {
        return Err(McpError::invalid_params("query is too long", None));
    }
    Ok(Some(q))
}

/// longest text of one mail an agent gets, long quote chains are cut here
const MAX_BODY_CHARS: usize = 100_000;
/// longest html, signatures with styles make it long but not this long
const MAX_HTML_CHARS: usize = 500_000;

/// "2026-11-03" to unix seconds at 00:00 UTC. Only real days of years 1970..=9999
fn parse_day(day: &str) -> Option<i64> {
    let mut it = day.trim().splitn(3, '-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (i64, u32, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days_in = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1970..=9999).contains(&y) || d == 0 || d > days_in {
        return None;
    }
    // days from civil, the known algoritm of Howard Hinnant
    let (y, m, d) = (if m <= 2 { y - 1 } else { y }, i64::from(m), i64::from(d));
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400)
}

/// after and before of list_messages as a window, a bad day is refused
fn day_range(after: Option<&str>, before: Option<&str>) -> Result<store::ReceivedRange, McpError> {
    let one = |s: Option<&str>, name: &str| -> Result<Option<i64>, McpError> {
        match s.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(s) => parse_day(s).map(Some).ok_or_else(|| {
                McpError::invalid_params(format!("{name} must be a day like 2026-11-03"), None)
            }),
        }
    };
    Ok(store::ReceivedRange {
        from: one(after, "after")?,
        until: one(before, "before")?,
    })
}

/// the text cut at a char border, and if it was cut
fn cut_text(text: &str, max: usize) -> (&str, bool) {
    match text.char_indices().nth(max) {
        Some((at, _)) => (&text[..at], true),
        None => (text, false),
    }
}

/// what an agent asks for, kept in 1..=200. missing or 0 means the default
fn clamp_limit(limit: Option<u32>) -> u32 {
    match limit {
        None | Some(0) => DEFAULT_LIMIT,
        Some(n) => n.min(MAX_LIMIT),
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListMessages {
    /// folder id from list_folders
    pub folder_id: String,
    /// max 200, default 25
    pub limit: Option<u32>,
    /// skip this many messages, for the next page: give next_offset of the answer
    pub offset: Option<u32>,
    /// optional text to search in subject, sender and preview (case insensitive);
    /// searches the whole local cache of the folder, not only the newest
    pub query: Option<String>,
    /// only mails received on or after this day, like 2026-11-01 (UTC)
    pub after: Option<String>,
    /// only mails received before this day, like 2026-12-01 (UTC), the day itself not
    pub before: Option<String>,
}

/// get_message: the summary and, when it is in the cache, the text
#[derive(serde::Serialize)]
struct FullMessage<'a> {
    #[serde(flatten)]
    summary: &'a outlook_core::MessageSummary,
    /// None when the text was never downloaded
    body: Option<BodyOut<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_note: Option<&'static str>,
}

#[derive(serde::Serialize)]
struct BodyOut<'a> {
    from: &'a str,
    to: &'a [String],
    cc: &'a [String],
    bcc: &'a [String],
    /// plain text, also for html mails
    text: &'a str,
    /// the text was longer and is cut
    truncated: bool,
    /// only with with_html: the html as the sender made it, never run by us
    #[serde(skip_serializing_if = "Option::is_none")]
    html: Option<&'a str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    html_truncated: bool,
    /// only with with_html: the pictures of the text (src="cid:..."), get_picture
    /// gives one. None when the app never kept the attachment list
    #[serde(skip_serializing_if = "Option::is_none")]
    pictures: Option<Vec<crate::pictures::PictureOut>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pictures_note: Option<&'static str>,
}

/// one page of list_messages
#[derive(serde::Serialize)]
struct Page {
    messages: Vec<outlook_core::MessageSummary>,
    offset: u32,
    has_more: bool,
    /// the offset for the next page, only when there is one
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetMessage {
    pub message_id: String,
    /// also the html and the list of pictures in the text (logos, photos)
    pub with_html: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetPicture {
    pub message_id: String,
    /// content_id of a picture from get_message with_html
    pub content_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ProposeReply {
    pub message_id: String,
    /// plain text body, the user reviews it before anything is sent
    pub body: String,
}

/// One mailbox the server can read from, with its own cache.
#[derive(Clone)]
pub struct McpAccount {
    pub id: String,
    /// the address or name, so an agent can tell the mailboxes apart
    pub label: String,
    pub store: Arc<Mutex<Store>>,
}

/// the accounts, shared: an added or removed account counts at once
pub type Accounts = Arc<RwLock<Vec<McpAccount>>>;

#[derive(Clone)]
pub struct OutlookTools {
    accounts: Accounts,
    policy: Arc<RwLock<Policy>>,
    /// pictures of mails the app showed lately, None in tests
    pictures: Option<crate::pictures::PictureSource>,
    tool_router: ToolRouter<Self>,
}

fn lock_err() -> McpError {
    McpError::internal_error("store is unavailable", None)
}

fn store_err(e: store::StoreError) -> McpError {
    match e {
        store::StoreError::Invalid(msg) => McpError::invalid_params(msg, None),
        other => {
            tracing::error!("mcp store error: {other}");
            McpError::internal_error("store error", None)
        }
    }
}

/// between the account and the id in what an agent gets
const ID_SEP: char = ':';
const AMBIGUOUS: &str = "more than one mailbox has this id, use the id as list_folders or list_messages gives it";

/// Ids of an imap or pop account are only its folder and a number, so two accounts have
/// the same ones. With the account in front they are of one mail only.
fn with_account(account: &str, id: &str) -> String {
    format!("{account}{ID_SEP}{id}")
}

fn for_agent(account: &str, m: outlook_core::MessageSummary) -> outlook_core::MessageSummary {
    outlook_core::MessageSummary {
        id: with_account(account, &m.id),
        folder_id: with_account(account, &m.folder_id),
        ..m
    }
}

fn json_result<T: serde::Serialize>(value: T) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::success(vec![ContentBlock::json(value)?]))
}

#[tool_router]
impl OutlookTools {
    pub fn new(accounts: Accounts, policy: Arc<RwLock<Policy>>) -> Self {
        Self {
            accounts,
            policy,
            pictures: None,
            tool_router: Self::tool_router(),
        }
    }

    /// The same, with the pictures the app holds in memory.
    pub fn with_pictures(mut self, pictures: Option<crate::pictures::PictureSource>) -> Self {
        self.pictures = pictures;
        self
    }

    fn policy(&self) -> Policy {
        self.policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The accounts with something allowed, the rest an agent never sees.
    fn readable(&self, policy: &Policy) -> Vec<McpAccount> {
        self.accounts
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|a| policy.has_account(&a.id))
            .cloned()
            .collect()
    }

    /// The account an id from us is for, and the id as its cache has it. A bare id (from
    /// before, or typed) can be of any of them.
    fn owners<'a>(&self, policy: &Policy, id: &'a str) -> (Vec<McpAccount>, &'a str) {
        let all = self.readable(policy);
        let of = all.iter().find_map(|a| {
            let rest = id.strip_prefix(a.id.as_str())?.strip_prefix(ID_SEP)?;
            Some((vec![a.clone()], rest))
        });
        of.unwrap_or((all, id))
    }

    /// The account a message is in, when its folder is allowed. One answer for missing
    /// and forbidden, so an agent cannot probe for ids.
    fn find_message(
        &self,
        policy: &Policy,
        id: &str,
    ) -> Result<(McpAccount, outlook_core::MessageSummary), McpError> {
        let (owners, id) = self.owners(policy, id);
        let mut found = None;
        for a in owners {
            let msg = a
                .store
                .lock()
                .map_err(|_| lock_err())?
                .message(id)
                .map_err(store_err)?;
            if let Some(m) = msg.filter(|m| policy.can_read(&a.id, &m.folder_id)) {
                // two imap accounts can both have mail 7 in the inbox: no guess
                if found.replace((a, m)).is_some() {
                    return Err(McpError::invalid_params(AMBIGUOUS, None));
                }
            }
        }
        found.ok_or_else(|| McpError::invalid_params("message not found", None))
    }

    #[tool(
        description = "List the mail folders the user allowed agents to read, of every mailbox (account says which)."
    )]
    async fn list_folders(&self) -> Result<CallToolResult, McpError> {
        let policy = self.policy();
        let mut out = Vec::new();
        for a in self.readable(&policy) {
            let folders = a
                .store
                .lock()
                .map_err(|_| lock_err())?
                .folders()
                .map_err(store_err)?;
            for f in folders
                .into_iter()
                .filter(|f| policy.can_read(&a.id, &f.id))
            {
                out.push(serde_json::json!({
                    "id": with_account(&a.id, &f.id), "name": f.name, "unread": f.unread,
                    "parent_id": f.parent_id.as_deref().map(|p| with_account(&a.id, p)),
                    "account": a.label,
                }));
            }
        }
        json_result(out)
    }

    #[tool(
        description = "List messages in an allowed folder, newest first, at most 200 per call. The answer has has_more and next_offset: call again with offset = next_offset for the next page. Give query to get only the messages whose subject, sender or preview contains that text, also older ones. Give after and/or before (days like 2026-11-01, UTC) for only the mails received in that window. Only mails in the local cache are listed."
    )]
    async fn list_messages(
        &self,
        Parameters(p): Parameters<ListMessages>,
    ) -> Result<CallToolResult, McpError> {
        let policy = self.policy();
        let limit = clamp_limit(p.limit);
        let query = clean_query(p.query.as_deref())?;
        let range = day_range(p.after.as_deref(), p.before.as_deref())?;
        let (owners, folder_id) = self.owners(&policy, &p.folder_id);
        let mut owners = owners.into_iter().filter(|a| policy.can_read(&a.id, folder_id));
        let Some(account) = owners.next() else {
            return Err(McpError::invalid_params("folder is not allowed", None));
        };
        if owners.next().is_some() {
            return Err(McpError::invalid_params(AMBIGUOUS, None));
        }
        let store = &account.store;
        let store = store.lock().map_err(|_| lock_err())?;
        let offset = p.offset.unwrap_or(0);
        if offset > MAX_OFFSET {
            return Err(McpError::invalid_params("offset is too big", None));
        }
        let (messages, has_more) = match query {
            Some(q) => store.search_page(q, folder_id, range, offset, limit),
            None => store.messages_page(folder_id, range, offset, limit),
        }
        .map_err(store_err)?;
        let messages: Vec<_> = messages.into_iter().map(|m| for_agent(&account.id, m)).collect();
        let next_offset = has_more.then(|| offset + messages.len() as u32);
        json_result(Page {
            messages,
            offset,
            has_more,
            next_offset,
        })
    }

    #[tool(
        description = "Get one message by id, only from an allowed folder, with its full plain text (body.text, cut at 100000 chars). body is null when the text is not downloaded yet: then body_note says so. with_html: true also gives body.html and body.pictures, the pictures in the text (logos, photos of a signature): get one with get_picture."
    )]
    async fn get_message(
        &self,
        Parameters(p): Parameters<GetMessage>,
    ) -> Result<CallToolResult, McpError> {
        let (a, m) = self.find_message(&self.policy(), &p.message_id)?;
        let with_html = p.with_html.unwrap_or(false);
        let (body, pictures) = {
            let st = a.store.lock().map_err(|_| lock_err())?;
            let body = st.body(&m.id).map_err(store_err)?;
            let pictures = if with_html {
                crate::pictures::list(&st, &m.id, self.pictures.as_ref()).map_err(store_err)?
            } else {
                None
            };
            (body, pictures)
        };
        // the cache is asked with its own id, the agent gets the one with the account
        let m = for_agent(&a.id, m);
        let out = match &body {
            Some(b) => {
                let (text, truncated) = cut_text(&b.text, MAX_BODY_CHARS);
                let html = b.html.as_deref().filter(|_| with_html).map(|h| cut_text(h, MAX_HTML_CHARS));
                let pictures_note = (with_html && pictures.is_none()).then_some(
                    "the pictures are not in the local cache: open the mail in Kopermail first, or make the folder available offline",
                );
                FullMessage {
                    summary: &m,
                    body: Some(BodyOut {
                        from: &b.from,
                        to: &b.to,
                        cc: &b.cc,
                        bcc: &b.bcc,
                        text,
                        truncated,
                        html: html.map(|h| h.0),
                        html_truncated: html.is_some_and(|h| h.1),
                        pictures,
                        pictures_note,
                    }),
                    body_note: None,
                }
            }
            None => FullMessage {
                summary: &m,
                body: None,
                body_note: Some(
                    "the text is not in the local cache yet: open the mail in Kopermail or make the folder available offline",
                ),
            },
        };
        json_result(out)
    }

    #[tool(
        description = "Get one picture of the text of a message (a logo or photo, src=\"cid:...\" in the html), by the content_id from get_message with_html. Only png, jpeg, gif and webp from the local cache."
    )]
    async fn get_picture(
        &self,
        Parameters(p): Parameters<GetPicture>,
    ) -> Result<CallToolResult, McpError> {
        let (a, m) = self.find_message(&self.policy(), &p.message_id)?;
        let got = {
            let st = a.store.lock().map_err(|_| lock_err())?;
            crate::pictures::get(&st, &m.id, &p.content_id, self.pictures.as_ref()).map_err(store_err)?
        };
        match got {
            Ok((b64, mime)) => Ok(CallToolResult::success(vec![ContentBlock::image(b64, mime)])),
            Err(no) => Err(McpError::invalid_params(no.text(), None)),
        }
    }

    #[tool(
        description = "Propose a reply. It is never sent, the user sees it in the app and decides."
    )]
    async fn propose_reply(
        &self,
        Parameters(p): Parameters<ProposeReply>,
    ) -> Result<CallToolResult, McpError> {
        let policy = self.policy();
        if !policy.allow_draft_proposals {
            return Err(McpError::invalid_params(
                "draft proposals are turned off",
                None,
            ));
        }
        let (a, m) = self.find_message(&policy, &p.message_id)?;
        let id = a
            .store
            .lock()
            .map_err(|_| lock_err())?
            .propose_draft(&m.id, &p.body, "mcp")
            .map_err(store_err)?;
        json_result(serde_json::json!({ "proposal_id": id, "status": "waiting for the user" }))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for OutlookTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("kopermail", env!("CARGO_PKG_VERSION")))
            .with_instructions("Read-only access to the mail folders the user allowed. Replies are proposals only.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_stays_in_range() {
        assert_eq!(clamp_limit(None), DEFAULT_LIMIT);
        assert_eq!(clamp_limit(Some(0)), DEFAULT_LIMIT);
        assert_eq!(clamp_limit(Some(1)), 1);
        assert_eq!(clamp_limit(Some(200)), 200);
        assert_eq!(clamp_limit(Some(201)), MAX_LIMIT);
        assert_eq!(clamp_limit(Some(u32::MAX)), MAX_LIMIT);
    }

    /// the json answer of a list call
    fn page(res: &CallToolResult) -> serde_json::Value {
        let v = serde_json::to_value(res).unwrap();
        let text = v["content"][0]["text"].as_str().unwrap_or("{}");
        serde_json::from_str(text).unwrap()
    }

    /// how many messages the answer has
    fn count(res: &CallToolResult) -> usize {
        page(res)["messages"].as_array().map_or(0, Vec::len)
    }

    fn tools_with(n: usize) -> OutlookTools {
        let mut store = Store::open_in_memory().unwrap();
        // every 50th mail is a reboot alert, the rest is noise
        let msgs: Vec<_> = (0..n)
            .map(|i| outlook_core::MessageSummary {
                id: format!("m{i}"),
                folder_id: "inbox".into(),
                received: i as i64,
                subject: if i % 50 == 0 {
                    format!("Triggered: Unexpected reboot (Windows) on host:h{i}")
                } else {
                    format!("noise {i}")
                },
                ..Default::default()
            })
            .collect();
        store.upsert_messages(&msgs).unwrap();
        let accounts = Arc::new(RwLock::new(vec![McpAccount {
            id: "a".into(),
            label: "a@example.com".into(),
            store: Arc::new(Mutex::new(store)),
        }]));
        let policy = Policy::new([("a".to_string(), vec!["inbox".to_string()])], false);
        OutlookTools::new(accounts, Arc::new(RwLock::new(policy)))
    }

    fn list(t: &OutlookTools, folder: &str, limit: Option<u32>) -> Result<CallToolResult, McpError> {
        list_at(t, folder, limit, None, None)
    }

    fn list_at(
        t: &OutlookTools,
        folder: &str,
        limit: Option<u32>,
        offset: Option<u32>,
        query: Option<&str>,
    ) -> Result<CallToolResult, McpError> {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(t.list_messages(Parameters(ListMessages {
            folder_id: folder.into(),
            limit,
            offset,
            query: query.map(Into::into),
            after: None,
            before: None,
        })))
    }

    fn search(t: &OutlookTools, folder: &str, query: &str) -> Result<CallToolResult, McpError> {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(t.list_messages(Parameters(ListMessages {
            folder_id: folder.into(),
            limit: Some(200),
            offset: None,
            query: Some(query.into()),
            after: None,
            before: None,
        })))
    }

    #[test]
    fn query_finds_old_mails_past_the_newest_200() {
        // 1000 mails, the matches 0,50,..,950 are mostly older than the newest 200
        let t = tools_with(1000);
        assert_eq!(count(&search(&t, "inbox", "unexpected REBOOT").unwrap()), 20);
        assert_eq!(count(&search(&t, "inbox", "nothing like this").unwrap()), 0);
    }

    #[test]
    fn blank_query_lists_like_before() {
        let t = tools_with(30);
        assert_eq!(count(&search(&t, "inbox", "   ").unwrap()), 30);
    }

    #[test]
    fn bad_query_is_refused() {
        let t = tools_with(3);
        assert!(search(&t, "inbox", &"x".repeat(MAX_QUERY_CHARS + 1)).is_err());
        // a search does not open a folder that is not allowed
        assert!(search(&t, "sent", "reboot").is_err());
    }

    #[test]
    fn like_wildcards_are_plain_text() {
        let t = tools_with(100);
        assert_eq!(count(&search(&t, "inbox", "%").unwrap()), 0);
        assert_eq!(count(&search(&t, "inbox", "_").unwrap()), 0);
    }

    #[test]
    fn a_huge_limit_gives_at_most_200() {
        let t = tools_with(260);
        assert_eq!(count(&list(&t, "inbox", Some(100_000)).unwrap()), 200);
        assert_eq!(count(&list(&t, "inbox", Some(0)).unwrap()), DEFAULT_LIMIT as usize);
        assert_eq!(count(&list(&t, "inbox", None).unwrap()), DEFAULT_LIMIT as usize);
        assert_eq!(count(&list(&t, "inbox", Some(3)).unwrap()), 3);
    }

    #[test]
    fn paging_walks_the_whole_folder_once() {
        let t = tools_with(450);
        let mut seen = std::collections::HashSet::new();
        let mut offset = None;
        let mut pages = 0;
        loop {
            let p = page(&list_at(&t, "inbox", Some(200), offset, None).unwrap());
            for m in p["messages"].as_array().unwrap() {
                assert!(seen.insert(m["id"].as_str().unwrap().to_string()), "a mail came twice");
            }
            pages += 1;
            if !p["has_more"].as_bool().unwrap() {
                assert!(p.get("next_offset").is_none());
                break;
            }
            offset = Some(p["next_offset"].as_u64().unwrap() as u32);
        }
        assert_eq!((pages, seen.len()), (3, 450));
        // newest first: the first mail of the first page is the newest
        let first = page(&list(&t, "inbox", Some(1)).unwrap());
        assert_eq!(first["messages"][0]["id"], "a:m449");
        assert_eq!(first["next_offset"], 1);
    }

    #[test]
    fn a_search_pages_too() {
        // 1000 mails, 20 matches: pages of 8, 8 and 4
        let t = tools_with(1000);
        let q = Some("unexpected reboot");
        let a = page(&list_at(&t, "inbox", Some(8), None, q).unwrap());
        let c = page(&list_at(&t, "inbox", Some(8), Some(16), q).unwrap());
        assert_eq!((a["has_more"].as_bool(), a["next_offset"].as_u64()), (Some(true), Some(8)));
        assert_eq!(c["messages"].as_array().unwrap().len(), 4);
        assert_eq!(c["has_more"], false);
    }

    #[test]
    fn an_offset_past_the_end_is_empty_and_a_absurd_one_refused() {
        let t = tools_with(10);
        let p = page(&list_at(&t, "inbox", None, Some(10), None).unwrap());
        assert_eq!((p["messages"].as_array().unwrap().len(), p["has_more"].as_bool()), (0, Some(false)));
        assert!(list_at(&t, "inbox", None, Some(MAX_OFFSET + 1), None).is_err());
    }

    #[test]
    fn days_become_utc_midnight() {
        assert_eq!(parse_day("1970-01-01"), Some(0));
        assert_eq!(parse_day("2026-11-01"), Some(1_793_491_200));
        assert_eq!(parse_day("2024-02-29"), Some(1_709_164_800));
        for bad in ["2023-02-29", "2026-13-01", "2026-00-10", "2026-1-01", "x", "", "1969-12-31", "2026-11-01T00"] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
    }

    fn list_between(t: &OutlookTools, after: Option<&str>, before: Option<&str>) -> Result<CallToolResult, McpError> {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(t.list_messages(Parameters(ListMessages {
            folder_id: "inbox".into(),
            limit: Some(200),
            offset: None,
            query: None,
            after: after.map(Into::into),
            before: before.map(Into::into),
        })))
    }

    #[test]
    fn after_and_before_keep_only_that_window() {
        // mail i is received i days after 1 jan 1970
        let t = tools_with(0);
        let msgs: Vec<_> = (0..10)
            .map(|i| outlook_core::MessageSummary {
                id: format!("d{i}"),
                folder_id: "inbox".into(),
                received: i * 86_400 + 3600,
                ..Default::default()
            })
            .collect();
        t.accounts.read().unwrap()[0].store.lock().unwrap().upsert_messages(&msgs).unwrap();
        let ids = |r: CallToolResult| -> Vec<String> {
            page(&r)["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(ids(list_between(&t, Some("1970-01-03"), Some("1970-01-05")).unwrap()), ["a:d3", "a:d2"]);
        assert_eq!(ids(list_between(&t, Some("1970-01-09"), None).unwrap()), ["a:d9", "a:d8"]);
        assert_eq!(list_between(&t, None, Some("1970-01-02")).map(ids).unwrap(), ["a:d0"]);
        assert!(list_between(&t, Some("1970-02-30"), None).is_err());
        assert!(list_between(&t, None, Some("last month")).is_err());
    }

    #[test]
    fn long_text_is_cut_on_a_char() {
        assert_eq!(cut_text("héllo", 2), ("hé", true));
        assert_eq!(cut_text("héllo", 5), ("héllo", false));
        assert_eq!(cut_text("", 3), ("", false));
    }

    #[test]
    fn get_message_gives_the_text_when_it_is_cached() {
        let t = tools_with(2);
        let get = |id: &str| {
            let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
            page(&rt.block_on(t.get_message(Parameters(GetMessage { message_id: id.into(), with_html: None }))).unwrap())
        };
        let none = get("m1");
        assert!(none["body"].is_null());
        assert!(none["body_note"].is_string());
        t.accounts.read().unwrap()[0]
            .store
            .lock()
            .unwrap()
            .put_body(&outlook_core::MessageBody {
                id: "m1".into(),
                to: vec!["x@example.com".into()],
                from: "Me <me@example.com>".into(),
                text: "Hi\n\nBart\n+32 000 00 00 00".into(),
                ..Default::default()
            })
            .unwrap();
        let full = get("m1");
        assert_eq!(full["id"], "a:m1");
        assert!(full["body"]["text"].as_str().unwrap().ends_with("00 00"));
        assert_eq!(full["body"]["truncated"], false);
        assert!(full.get("body_note").is_none());
    }

    #[test]
    fn with_html_gives_the_html_and_the_pictures() {
        let t = tools_with(1);
        let a = t.accounts.read().unwrap()[0].clone();
        {
            let mut st = a.store.lock().unwrap();
            st.put_body(&outlook_core::MessageBody {
                id: "m0".into(),
                text: "Bart".into(),
                html: Some("<p>Bart</p><img src=\"cid:logo@x\">".into()),
                ..Default::default()
            })
            .unwrap();
        }
        let get = |html: Option<bool>| {
            let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
            page(&rt.block_on(t.get_message(Parameters(GetMessage { message_id: "m0".into(), with_html: html }))).unwrap())
        };
        // without the flag nothing extra, the answer stays small
        let plain = get(None);
        assert!(plain["body"].get("html").is_none() && plain["body"].get("pictures").is_none());
        // no kept list yet: the html and a note
        let full = get(Some(true));
        assert!(full["body"]["html"].as_str().unwrap().contains("cid:logo@x"));
        assert!(full["body"]["pictures_note"].is_string());
        let list = serde_json::json!([{"id": "a1", "name": "logo.png", "content_type": "image/png",
            "size": 10, "inline": true, "is_item": false, "content_id": "logo@x", "link": null}]);
        a.store.lock().unwrap().put_att_list("m0", &list.to_string()).unwrap();
        let full = get(Some(true));
        assert_eq!(full["body"]["pictures"][0]["content_id"], "logo@x");
        assert_eq!(full["body"]["pictures"][0]["cached"], false);
        // a picture of a folder that is not allowed is not found
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let r = rt.block_on(t.get_picture(Parameters(GetPicture { message_id: "m0".into(), content_id: "logo@x".into() })));
        assert!(r.is_err(), "not cached yet");
    }

    #[test]
    fn two_accounts_with_the_same_ids_are_kept_apart() {
        let t = tools_with(1);
        let mut store = Store::open_in_memory().unwrap();
        store
            .upsert_messages(&[outlook_core::MessageSummary {
                id: "m0".into(),
                folder_id: "inbox".into(),
                subject: "of the second".into(),
                ..Default::default()
            }])
            .unwrap();
        t.accounts.write().unwrap().push(McpAccount {
            id: "b".into(),
            label: "b@example.com".into(),
            store: Arc::new(Mutex::new(store)),
        });
        let both = ["a", "b"].map(|a| (a.to_string(), vec!["inbox".to_string()]));
        *t.policy.write().unwrap() = Policy::new(both, false);
        let first = |folder: &str| page(&list(&t, folder, None).unwrap())["messages"][0].clone();
        assert_eq!(first("b:inbox")["subject"], "of the second");
        assert_eq!(first("b:inbox")["id"], "b:m0");
        assert_ne!(first("a:inbox")["subject"], first("b:inbox")["subject"]);
        let policy = t.policy();
        assert_eq!(t.find_message(&policy, "b:m0").unwrap().1.subject, "of the second");
        assert_eq!(t.find_message(&policy, "a:m0").unwrap().0.id, "a");
        // without the account nobody knows which one: no guess
        assert!(t.find_message(&policy, "m0").is_err());
        assert!(list(&t, "inbox", None).is_err());
        // an account in front opens nothing that is not allowed
        assert!(list(&t, "b:sent", None).is_err());
    }

    #[test]
    fn other_folder_is_refused() {
        let t = tools_with(2);
        assert!(list(&t, "sent", Some(5)).is_err());
    }
}
