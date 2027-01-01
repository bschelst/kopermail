// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The read only mail server for other programs: its tokens, port and accounts.

use lang::tr;
use super::*;

/// For the mcp server: the pictures of the text of a mail the reader showed lately,
/// out of memory (only the last few mails, gone with a lock or a account removed).
/// The server checks the folder is allowed before it asks
fn mcp_pictures() -> mcp::PictureSource {
    std::sync::Arc::new(|owner: Option<&str>, id: &str| {
        let (list, pics) = mail::attachments::recall_pictures(owner?, id)?;
        let bare = |c: &str| c.trim().trim_start_matches('<').trim_end_matches('>').to_owned();
        Some(
            pics.into_iter()
                .map(|(cid, bytes)| {
                    let info = list.iter().find(|a| a.content_id.as_deref().map(bare).as_deref() == Some(bare(&cid).as_str()));
                    mcp::MemPicture {
                        name: info.map(|a| a.name.clone()).unwrap_or_default(),
                        content_type: info.map(|a| a.content_type.clone()).unwrap_or_default(),
                        content_id: cid,
                        bytes,
                    }
                })
                .collect(),
        )
    })
}

pub(super) fn policy_from(s: &Settings) -> Policy {
    Policy::new(
        s.mcp
            .allowed
            .iter()
            .map(|a| (a.account.clone(), a.folders.clone())),
        s.mcp.allow_draft_proposals,
    )
}

impl Shell {
    /// What agents may read now. With the app locked that is nothing.
    pub(crate) fn refresh_policy(&self) {
        let now = if self.lock.locked { Policy::default() } else { policy_from(&self.settings) };
        *self.policy.write().unwrap_or_else(|e| e.into_inner()) = now;
    }

    /// The file of the named tokens, next to the one token of before.
    fn mcp_tokens_path(&self) -> PathBuf {
        self.paths.mcp_token.with_file_name("mcp-tokens.json")
    }

    /// The mailboxes for the mcp server: the open account and the others, each with
    /// its own cache. Called after every change of accounts.
    pub(crate) fn refresh_mcp_accounts(&self) {
        let mut list = vec![mcp::McpAccount {
            id: self.active_id.clone(),
            label: self
                .account
                .as_ref()
                .map(|a| a.1.clone())
                .unwrap_or_else(|| self.active_id.clone()),
            store: self.store.clone(),
        }];
        // the unused first account is an empty mailbox, agents should not see it
        list.extend(self.others.iter().filter(|o| !self.hidden_account(&o.id)).map(|o| mcp::McpAccount {
            id: o.id.clone(),
            label: o.label(),
            store: o.store.clone(),
        }));
        *self.mcp_accounts.write().unwrap_or_else(|e| e.into_inner()) = list;
        self.publish_link();
    }

    pub(super) fn start_mcp(&mut self, cx: &mut Context<Self>) {
        match mcp::load_tokens(&self.mcp_tokens_path(), &self.paths.mcp_token) {
            Ok(list) => self.mcp_tokens = list,
            Err(e) => {
                self.notice = Some(tr!("MCP tokens: {e}", e = format!("{:#}", e)));
                return;
            }
        }
        // the first time: one token, so the copy button works at once
        if self.mcp_tokens.is_empty() {
            self.add_mcp_token(tr!("Default").into());
        }
        self.sync_token_set();
        self.refresh_mcp_accounts();
        let (port, tokens, accounts, policy) = (
            self.settings.mcp.port,
            self.mcp_token_set.clone(),
            self.mcp_accounts.clone(),
            self.policy.clone(),
        );
        let task = self
            .rt
            .spawn(async move { mcp::serve(port, tokens, accounts, policy, Some(mcp_pictures())).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |shell, cx| {
                match result {
                    Ok(handle) if shell.settings.mcp.enabled => shell.mcp = Some(handle),
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!("local server on port {port} did not start: {e:#}");
                        shell.status_log.detail(format!("{e:#}"));
                        shell.notice = Some(tr!(
                            "The local server for other apps could not start on port {port}. \
                             Is the port in use? Pick another in Settings > Local server (MCP)", port = port))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A new token with a name; the server takes it at once.
    pub fn add_mcp_token(&mut self, name: String) -> Option<mcp::AccessToken> {
        if self.mcp_tokens.len() >= 50 {
            self.notice = Some(tr!("That is a lot of tokens, delete some first").into());
            return None;
        }
        let token = mcp::AccessToken::generate();
        self.mcp_tokens.push(mcp::NamedToken {
            name: mcp::clean_name(&name),
            created: chrono::Utc::now().timestamp(),
            token: token.clone(),
        });
        if let Err(e) = mcp::save_tokens(&self.mcp_tokens_path(), &self.valid_mcp_tokens()) {
            self.notice = Some(tr!("MCP token not saved: {e}", e = format!("{:#}", e)));
        }
        self.sync_token_set();
        Some(token)
    }

    /// Delete a token: agents that use it get refused from now on.
    pub fn delete_mcp_token(&mut self, name: &str, created: i64, cx: &mut Context<Self>) {
        // by name and time, not by place: the list can change while the question is open
        let Some(index) = self
            .mcp_tokens
            .iter()
            .position(|t| t.name == name && t.created == created)
        else {
            return;
        };
        let gone = self.mcp_tokens[index].clone();
        // stays on this list, also a restart of the server reads the old file again
        self.mcp_revoked.push(gone.token.clone());
        let valid = self.valid_mcp_tokens();
        let saved = mcp::save_tokens(&self.mcp_tokens_path(), &valid);
        self.sync_token_set();
        self.notice = Some(match saved {
            Ok(()) => {
                self.mcp_tokens = valid;
                tr!("Token \"{name}\" deleted", name = gone.name)
            }
            // it stays in the list, so it can be deleted again
            Err(e) => {
                tracing::warn!("mcp token list not saved: {e:#}");
                tr!("The token is refused now, but the list could not be saved: it works again after a restart. Try to delete it again").into()
            }
        });
        cx.notify();
    }

    /// A new port for the server: checked, saved, and the server moves to it.
    pub fn set_mcp_port(&mut self, port: Option<u16>, cx: &mut Context<Self>) {
        let Some(port) = port.filter(|p| *p >= 1024) else {
            self.notice = Some(tr!("A port is a number from 1024 to 65535").into());
            cx.notify();
            return;
        };
        self.update_settings(move |s| s.mcp.port = port, cx);
        self.restart_mcp(cx);
        self.notice = Some(tr!(
            "MCP is on port {port} now: give your agents the new address", port = port));
    }

    /// The server again on an other port (the setting changed).
    pub fn restart_mcp(&mut self, cx: &mut Context<Self>) {
        self.mcp = None;
        if self.settings.mcp.enabled {
            self.start_mcp(cx);
        }
        cx.notify();
    }
}
