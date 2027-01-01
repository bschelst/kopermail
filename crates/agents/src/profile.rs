// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

const CLAUDE_COMMAND: &str =
    "claude -p --output-format stream-json --verbose --session-id {session_id}";
const COPILOT_COMMAND: &str = "copilot -p {prompt} --output-format json --session-id {session_id}";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputFormat {
    #[default]
    ClaudeStreamJson,
    CopilotJsonl,
    Text,
}

/// Where a run is answered. Missing JSON stays a command, so older settings keep working.
/// Debug is by hand: the derived one printed the api key in every log line
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentBackend {
    #[default]
    Command,
    OpenAi {
        base_url: String,
        model: String,
        #[serde(default)]
        api_key: String,
    },
    Anthropic {
        model: String,
        #[serde(default)]
        api_key: String,
        /// empty: the official server. Else an own gateway or proxy in front of it
        #[serde(default)]
        base_url: String,
    },
}

fn redacted(key: &str) -> &'static str {
    if key.is_empty() { "" } else { "<redacted>" }
}

impl std::fmt::Debug for AgentBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Command => f.write_str("Command"),
            Self::OpenAi {
                base_url,
                model,
                api_key,
            } => f
                .debug_struct("OpenAi")
                .field("base_url", base_url)
                .field("model", model)
                .field("api_key", &redacted(api_key))
                .finish(),
            Self::Anthropic {
                model,
                api_key,
                base_url,
            } => f
                .debug_struct("Anthropic")
                .field("model", model)
                .field("api_key", &redacted(api_key))
                .field("base_url", base_url)
                .finish(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    pub command: String,
    pub output: OutputFormat,
    pub backend: AgentBackend,
    /// only for a command line agent: the model it must use. Empty is its own default,
    /// that one moves along when the agent is updated
    pub model: String,
}

/// A model name as it may go to a agent or a api: no spaces, no quotes, no switch
/// (a leading dash), not too long. It ends as one argument on a command line
/// how a model setting reads in the list of assistants
fn model_text(model: &str) -> String {
    match crate::newest::family_setting(model) {
        Some(family) => lang::tr!("newest {family} (follows new releases)", family = family),
        None if model.trim().is_empty() => lang::tr!("no model").into(),
        None => model.to_owned(),
    }
}

pub fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 128
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@'))
}

impl AgentProfile {
    /// the switch that picks a model for this command line agent, None when we dont
    /// know one for it (then the model field is not shown)
    pub fn model_flag(&self) -> Option<&'static str> {
        if !self.is_command() {
            return None;
        }
        if self.output == OutputFormat::ClaudeStreamJson {
            return Some("--model");
        }
        let program = std::path::Path::new(self.command_program())
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match program.as_str() {
            "codex" | "gemini" | "qwen" => Some("-m"),
            "agent" | "cursor-agent" | "agy" => Some("--model"),
            // the github cli agent, put together so it is not one word in the source
            concat!("co", "pilot") => Some("--model"),
            _ => None,
        }
    }

    pub fn is_command(&self) -> bool {
        matches!(self.backend, AgentBackend::Command)
    }

    pub fn backend_label(&self) -> String {
        match &self.backend {
            AgentBackend::Command if self.model_flag().is_none() => String::new(),
            AgentBackend::Command if self.model.trim().is_empty() => {
                lang::tr!("model: default of the agent (follows its updates)").into()
            }
            AgentBackend::Command => lang::tr!("model: {name}", name = self.model.trim()),
            AgentBackend::OpenAi {
                base_url, model, ..
            } => {
                format!("{} · {base_url}", lang::tr!("model: {name}", name = model_text(model)))
            }
            AgentBackend::Anthropic { model, .. } => {
                format!("Anthropic · model: {}", model_text(model))
            }
        }
    }

    /// Is one of these the program, also with a path or behind a wrapper (`npx -y name`).
    /// Only looked at before the prompt.
    pub(crate) fn runs(&self, names: &[&str]) -> bool {
        self.is_command()
            && crate::template::split_command(&self.command)
                .iter()
                .take_while(|t| !t.contains('{'))
                .filter_map(|t| std::path::Path::new(t).file_stem()?.to_str())
                .any(|stem| names.iter().any(|n| stem.eq_ignore_ascii_case(n)))
    }

    /// What the user should know before mail text goes to a command line program, with a
    /// space in front. Empty for an api.
    pub fn risk_text(&self) -> String {
        if !self.is_command() {
            return String::new();
        }
        let mut out = String::from(lang::tr!(
            " It is a program on this computer: a mail can try to make it read your files, and \
             not every program can be stopped from that."
        ));
        if self.command.contains("{prompt}") {
            out.push_str(lang::tr!(" While it runs, other users of this computer can see the text in the list of processes."));
        }
        out
    }

    pub fn command_program(&self) -> &str {
        self.command.split_whitespace().next().unwrap_or("")
    }

    pub fn claude_host() -> Self {
        Self::cli(
            "claude-host",
            "Claude Code",
            CLAUDE_COMMAND,
            OutputFormat::ClaudeStreamJson,
        )
    }

    pub fn copilot_host() -> Self {
        Self::cli(
            "copilot-host",
            "Copilot CLI",
            COPILOT_COMMAND,
            OutputFormat::CopilotJsonl,
        )
    }

    pub fn codex_host() -> Self {
        Self::cli(
            "codex",
            "Codex CLI",
            // no {prompt}: without it the question is read from stdin, an argument
            // is visible for everyone on the machine in the process list
            "codex exec --skip-git-repo-check",
            OutputFormat::Text,
        )
    }

    pub fn cursor_host() -> Self {
        Self::cli(
            "cursor",
            "Cursor CLI",
            "agent -p --trust {prompt}",
            OutputFormat::Text,
        )
    }

    pub fn agy_host() -> Self {
        Self::cli("agy", "Antigravity CLI", "agy -p {prompt}", OutputFormat::Text)
    }

    /// gemini cli: without a terminal on stdin it runs headless and reads the prompt
    /// from there. So no {prompt}, the mail text never is an argument (also no .cmd
    /// shim trouble on windows). No --yolo. Mail text is not trusted, so no extensions
    /// and no mcp servers of the user: only a server name that does not exist is allowed.
    /// Its plan mode (read only) is still experimental, so that one we dont use yet.
    /// The approval mode is set on purpose: a yolo in the own settings of the user
    /// would else let a mail run commands
    pub fn gemini_host() -> Self {
        Self::cli(
            "gemini-cli",
            "Gemini CLI",
            "gemini --approval-mode default -e none --allowed-mcp-server-names kopermail-none",
            OutputFormat::Text,
        )
    }

    /// qwen code, a fork of gemini cli: prompt on stdin the same way. Plan mode is
    /// there read only, it only answers and dont touch files or run commands. Safe
    /// mode skips context files, hooks, extensions, skills and mcp servers of the user
    pub fn qwen_host() -> Self {
        Self::cli(
            "qwen-code",
            "Qwen Code",
            "qwen --approval-mode plan --safe-mode",
            OutputFormat::Text,
        )
    }

    pub fn ollama() -> Self {
        Self::open_ai("ollama", "Ollama", "http://127.0.0.1:11434/v1", "")
    }

    // no fixed model: gpt-4o goes away, the list from the server is current
    pub fn openai() -> Self {
        Self::open_ai("openai", "OpenAI", "https://api.openai.com/v1", "")
    }

    pub fn openrouter() -> Self {
        Self::open_ai(
            "openrouter",
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "openrouter/auto",
        )
    }

    /// grok of xAI: an openai-compatible api. No model set, the list comes from the
    /// server once the key is in (model names there change often)
    pub fn grok() -> Self {
        Self::open_ai("grok", "Grok (xAI)", "https://api.x.ai/v1", "")
    }

    /// gemini of google, by its openai-compatible endpoint. Model from the list too
    pub fn gemini() -> Self {
        Self::open_ai(
            "gemini",
            "Gemini (Google)",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "",
        )
    }

    pub fn openai_compatible() -> Self {
        Self::open_ai(
            "openai-compatible",
            "OpenAI-compatible",
            "http://127.0.0.1:8080/v1",
            "",
        )
    }

    pub fn anthropic() -> Self {
        Self {
            id: "anthropic".to_string(),
            name: "Anthropic".to_string(),
            backend: AgentBackend::Anthropic {
                // a family, not a fixed version: the newest one is looked up when
                // asked, so a new release needs no new kopermail
                model: format!("{}sonnet", crate::newest::NEWEST),
                api_key: String::new(),
                base_url: String::new(),
            },
            ..Self::default()
        }
    }

    fn cli(id: &str, name: &str, command: &str, output: OutputFormat) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            command: command.to_string(),
            output,
            backend: AgentBackend::Command,
            model: String::new(),
        }
    }

    // the key is never in here, that one comes from the keyring later
    fn open_ai(id: &str, name: &str, base_url: &str, model: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            backend: AgentBackend::OpenAi {
                base_url: base_url.to_string(),
                model: model.to_string(),
                api_key: String::new(),
            },
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // fields of the old profile format (environment, open_session_command) are
    // just skipped, the profile itself stays
    #[test]
    fn an_old_saved_profile_still_loads() {
        let old = r#"{"id":"claude-host","name":"Claude Code","environment":"Host",
            "command":"claude -p","output":"ClaudeStreamJson",
            "open_session_command":"","mcp_config_flag":"--mcp-config"}"#;
        let profile: AgentProfile = serde_json::from_str(old).unwrap();
        assert_eq!(profile.id, "claude-host");
        assert_eq!(profile.command, "claude -p");
        assert!(profile.is_command());
        let saved = serde_json::to_string(&profile).unwrap();
        assert!(!saved.contains("environment") && !saved.contains("open_session"));
        assert!(!saved.contains("mcp_config_flag"));
    }

    #[test]
    fn debug_output_never_shows_the_api_key() {
        let mut profile = AgentProfile::openai();
        if let AgentBackend::OpenAi { api_key, .. } = &mut profile.backend {
            *api_key = "sk-very-secret-123".into();
        }
        let shown = format!("{profile:?}");
        assert!(!shown.contains("sk-very-secret-123"), "{shown}");
        assert!(shown.contains("<redacted>") && shown.contains("api.openai.com"));
        let anth = AgentBackend::Anthropic {
            model: "m".into(),
            api_key: "secret-anth".into(),
            base_url: String::new(),
        };
        assert!(!format!("{anth:?}").contains("secret-anth"));
        assert_eq!(format!("{:?}", AgentBackend::Command), "Command");
    }

    #[test]
    fn model_names_are_plain_or_refused() {
        for ok in ["sonnet", "gpt-5.1", "llama3:8b", "org/model@v2"] {
            assert!(valid_model(ok), "{ok}");
        }
        for bad in ["", "-x", "--yolo", "a b", "a\"b", "x;rm", &"m".repeat(129)] {
            assert!(!valid_model(bad), "{bad}");
        }
    }

    #[test]
    fn each_known_agent_has_its_model_switch() {
        assert_eq!(AgentProfile::claude_host().model_flag(), Some("--model"));
        assert_eq!(AgentProfile::copilot_host().model_flag(), Some("--model"));
        assert_eq!(AgentProfile::codex_host().model_flag(), Some("-m"));
        assert_eq!(AgentProfile::cursor_host().model_flag(), Some("--model"));
        assert_eq!(AgentProfile::gemini_host().model_flag(), Some("-m"));
        assert_eq!(AgentProfile::qwen_host().model_flag(), Some("-m"));
        assert_eq!(AgentProfile::agy_host().model_flag(), Some("--model"));
        assert_eq!(AgentProfile::anthropic().model_flag(), None);
        // the api one starts on a family, not on a fixed version
        let AgentBackend::Anthropic { model, .. } = AgentProfile::anthropic().backend else {
            panic!("not the api")
        };
        assert_eq!(crate::newest::family_setting(&model), Some("sonnet"));
        assert_eq!(
            AgentProfile::anthropic().backend_label(),
            "Anthropic · model: newest sonnet (follows new releases)"
        );
    }
}
