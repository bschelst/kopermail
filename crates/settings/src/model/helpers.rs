// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The writing helper and the mail server for other programs.

use super::*;

/// A command line helper a message can be handed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCommand {
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl AgentCommand {
    /// The program is run directly, never through a shell, so only the name check is needed here.
    pub fn is_valid(&self) -> bool {
        let name_ok = !self.name.trim().is_empty() && self.name.len() <= 64;
        let program_ok = !self.program.trim().is_empty() && !self.program.contains('\0');
        let args_ok = self.args.len() <= 32 && self.args.iter().all(|a| !a.contains('\0'));
        name_ok && program_ok && args_ok
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    pub commands: Vec<AgentCommand>,
    /// the AI assistants: a command line agent or a chat api. Api keys are not here,
    /// they are in the system keyring (see vault::secret)
    pub profiles: Vec<agents::AgentProfile>,
    /// id of the one the AI panel uses
    pub chosen: Option<String>,
    /// where the AI panel of a mail is: "button" (open it with the AI button), "right"
    /// "bottom" (always there) or "floating" (a card over the page, bottom right)
    pub panel: String,
    /// the user's own instructions, added to every question (tone, language, name...)
    pub instructions: String,
    /// the panel made small (only its low bar), kept over a restart
    pub panel_small: bool,
    /// all AI features on or off. Off: no AI button, panel or task anywhere and no
    /// assistant is ever started. On by default, also for an old settings file
    pub enabled: bool,
    /// language codes for Translate, in the order of the user; empty: english and
    /// the language of the system
    pub translate_into: Vec<String>,
}

/// longest own instructions kept
pub const MAX_INSTRUCTIONS: usize = 4000;

pub(super) fn clean_instructions(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(MAX_INSTRUCTIONS)
        .collect::<String>()
        .trim()
        .to_owned()
}

// panel starts as "button", same as wat sanitized gives back
impl Default for Agents {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            profiles: Vec::new(),
            chosen: None,
            panel: "button".into(),
            instructions: String::new(),
            panel_small: false,
            enabled: true,
            translate_into: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mcp {
    /// off by default, a local server is only started when the user turns it on
    pub enabled: bool,
    pub port: u16,
    /// folder ids agents may read of the first account, from before there were more
    /// accounts; moved into `allowed` when the settings load
    pub allowed_folders: Vec<String>,
    /// per account the folder ids agents may read, none = nothing
    pub allowed: Vec<McpAllow>,
    pub allow_draft_proposals: bool,
}

/// The folders of one account agents may read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct McpAllow {
    pub account: String,
    pub folders: Vec<String>,
}

impl Mcp {
    pub fn folders_of(&self, account: &str) -> &[String] {
        self.allowed
            .iter()
            .find(|a| a.account == account)
            .map_or(&[][..], |a| a.folders.as_slice())
    }

    /// Allow or take away one folder of one account.
    pub fn toggle_folder(&mut self, account: &str, folder: &str) {
        if !self.allowed.iter().any(|a| a.account == account) {
            self.allowed.push(McpAllow {
                account: account.to_owned(),
                folders: Vec::new(),
            });
        }
        if let Some(a) = self.allowed.iter_mut().find(|a| a.account == account) {
            match a.folders.iter().position(|f| f == folder) {
                Some(i) => {
                    a.folders.remove(i);
                }
                None => a.folders.push(folder.to_owned()),
            }
        }
        self.allowed.retain(|a| !a.folders.is_empty());
    }
}

impl Default for Mcp {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_MCP_PORT,
            allowed_folders: Vec::new(),
            allowed: Vec::new(),
            allow_draft_proposals: true,
        }
    }
}

/// The folders of before (one account) go to the first account, once; a hand edited
/// list is kept within reason.
pub(super) fn mcp_migrated(mut m: Mcp) -> Mcp {
    if !m.allowed_folders.is_empty() {
        let old = std::mem::take(&mut m.allowed_folders);
        if !m.allowed.iter().any(|a| a.account == "primary") {
            m.allowed.push(McpAllow {
                account: "primary".into(),
                folders: old,
            });
        }
    }
    m.allowed.truncate(MAX_ACCOUNTS);
    for a in &mut m.allowed {
        a.folders.truncate(5000);
    }
    m.allowed
        .retain(|a| !a.account.is_empty() && !a.folders.is_empty());
    m
}
