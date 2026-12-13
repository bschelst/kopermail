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

fn json_result<T: serde::Serialize>(value: T) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::success(vec![ContentBlock::json(value)?]))
}

#[tool_router]
impl OutlookTools {
    pub fn new(accounts: Accounts, policy: Arc<RwLock<Policy>>) -> Self {
        Self {
            accounts,
            policy,
            tool_router: Self::tool_router(),
        }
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

    /// The account a message is in, when its folder is allowed. One answer for missing
    /// and forbidden, so an agent cannot probe for ids.
    fn find_message(
        &self,
        policy: &Policy,
        id: &str,
    ) -> Result<(McpAccount, outlook_core::MessageSummary), McpError> {
        for a in self.readable(policy) {
            let msg = a
                .store
                .lock()
                .map_err(|_| lock_err())?
                .message(id)
                .map_err(store_err)?;
            if let Some(m) = msg.filter(|m| policy.can_read(&a.id, &m.folder_id)) {
                return Ok((a, m));
            }
        }
        Err(McpError::invalid_params("message not found", None))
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
                    "id": f.id, "name": f.name, "unread": f.unread,
                    "parent_id": f.parent_id, "account": a.label,
                }));
            }
        }
        json_result(out)
    }

    #[tool(
        description = "List messages in an allowed folder, newest first, at most 200 per call. The answer has has_more and next_offset: call again with offset = next_offset for the next page. Give query to get only the messages whose subject, sender or preview contains that text, also older ones."
    )]
    async fn list_messages(
        &self,
        Parameters(p): Parameters<ListMessages>,
    ) -> Result<CallToolResult, McpError> {
        let policy = self.policy();
        let limit = clamp_limit(p.limit);
        let query = clean_query(p.query.as_deref())?;
        // only the store of the one account is cloned, not all of them
        let store = self
            .accounts
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|a| policy.can_read(&a.id, &p.folder_id))
            .map(|a| Arc::clone(&a.store));
        let Some(store) = store else {
            return Err(McpError::invalid_params("folder is not allowed", None));
        };
        let store = store.lock().map_err(|_| lock_err())?;
        let offset = p.offset.unwrap_or(0);
        if offset > MAX_OFFSET {
            return Err(McpError::invalid_params("offset is too big", None));
        }
        let (messages, has_more) = match query {
            Some(q) => store.search_page(q, &p.folder_id, offset, limit),
            None => store.messages_page(&p.folder_id, offset, limit),
        }
        .map_err(store_err)?;
        let next_offset = has_more.then(|| offset + messages.len() as u32);
        json_result(Page {
            messages,
            offset,
            has_more,
            next_offset,
        })
    }

    #[tool(description = "Get one message by id, only from an allowed folder.")]
    async fn get_message(
        &self,
        Parameters(p): Parameters<GetMessage>,
    ) -> Result<CallToolResult, McpError> {
        let (_, m) = self.find_message(&self.policy(), &p.message_id)?;
        json_result(m)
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
        let (a, _) = self.find_message(&policy, &p.message_id)?;
        let id = a
            .store
            .lock()
            .map_err(|_| lock_err())?
            .propose_draft(&p.message_id, &p.body, "mcp")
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
        })))
    }

    fn search(t: &OutlookTools, folder: &str, query: &str) -> Result<CallToolResult, McpError> {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(t.list_messages(Parameters(ListMessages {
            folder_id: folder.into(),
            limit: Some(200),
            offset: None,
            query: Some(query.into()),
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
        assert_eq!(first["messages"][0]["id"], "m449");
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
    fn other_folder_is_refused() {
        let t = tools_with(2);
        assert!(list(&t, "sent", Some(5)).is_err());
    }
}
