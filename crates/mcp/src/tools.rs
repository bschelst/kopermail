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

    #[tool(description = "List the newest messages in an allowed folder.")]
    async fn list_messages(
        &self,
        Parameters(p): Parameters<ListMessages>,
    ) -> Result<CallToolResult, McpError> {
        let policy = self.policy();
        let limit = clamp_limit(p.limit);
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
        let msgs = store
            .lock()
            .map_err(|_| lock_err())?
            .messages(&p.folder_id, limit)
            .map_err(store_err)?;
        json_result(msgs)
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

    /// how many items the json answer has
    fn count(res: &CallToolResult) -> usize {
        let v = serde_json::to_value(res).unwrap();
        let text = v["content"][0]["text"].as_str().unwrap_or("[]");
        serde_json::from_str::<Vec<serde_json::Value>>(text)
            .map(|l| l.len())
            .unwrap_or(0)
    }

    fn tools_with(n: usize) -> OutlookTools {
        let mut store = Store::open_in_memory().unwrap();
        let msgs: Vec<_> = (0..n)
            .map(|i| outlook_core::MessageSummary {
                id: format!("m{i}"),
                folder_id: "inbox".into(),
                received: i as i64,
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
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(t.list_messages(Parameters(ListMessages {
            folder_id: folder.into(),
            limit,
        })))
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
    fn other_folder_is_refused() {
        let t = tools_with(2);
        assert!(list(&t, "sent", Some(5)).is_err());
    }
}
