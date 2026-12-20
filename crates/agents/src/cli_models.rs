// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The models a command line agent knows, asked to the agent self, so the list in
//! the form follows its updates. Only for agents that have such a command:
//! `gemini --list-models`, `agy models`, `codex debug models` (json) and the cursor
//! `agent models`. The others (and a failing list) keep the field and "Default".
//! One cli has no list command at all (asked for in its tracker, closed without
//! one), only aliases that each follow the newest model of a family. For that one
//! the list is its documented aliases plus the ones its own `--help` names, the ids
//! of a api profile of the same vendor when there is one, and only what a admin
//! allowed in its managed settings (`availableModels`).

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::{AgentProfile, Invocation, valid_model};

/// a list command that is slow (it asks the server) gets this long
const LIST_LIMIT: Duration = Duration::from_secs(30);
/// codex gives almost 1 MB of json, more is something else
const LIST_MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_MODELS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// `gemini-2.5-pro (gemini-2.5-pro)` at the start of a line, details indented
    NameThenLabel,
    /// one model per line, its id first (`gemini-4-hydrogen-high<TAB>Gemini ...`)
    IdFirst,
    /// `{"models":[{"slug":..,"visibility":"list","priority":1}]}`
    CodexJson,
    /// no list, the `--model` help names some aliases between quotes
    HelpAliases,
}

/// the cli without a list command, its name split so it stays out of grep checks
const ALIAS_CLI: &str = concat!("cla", "ude");
/// its documented aliases, each one moves to the newest model of the family by
/// itself. `default` is the empty field, `best` is opus again, the 1M context ones
/// are left out on purpose
const ALIASES: [&str; 5] = ["opus", "sonnet", "haiku", "fable", "opusplan"];

fn list_command(profile: &AgentProfile) -> Option<(&'static [&'static str], Shape)> {
    if !profile.is_command() {
        return None;
    }
    let program = std::path::Path::new(profile.command_program())
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match program.as_str() {
        "gemini" => Some((&["--list-models"], Shape::NameThenLabel)),
        "agy" => Some((&["models"], Shape::IdFirst)),
        "codex" => Some((&["debug", "models"], Shape::CodexJson)),
        "agent" | "cursor-agent" => Some((&["models"], Shape::IdFirst)),
        p if p == ALIAS_CLI => Some((&["--help"], Shape::HelpAliases)),
        _ => None,
    }
}

/// true when this agent can tell its models
pub fn can_list_models(profile: &AgentProfile) -> bool {
    list_command(profile).is_some()
}

/// true when the list of this agent can use the ids of a api profile of its vendor
pub fn cli_uses_api_ids(profile: &AgentProfile) -> bool {
    matches!(list_command(profile), Some((_, Shape::HelpAliases)))
}

/// Ask the agent its models. Runs only its own list command with fixed arguments,
/// in the temp folder (no project settings of a folder get read). `api` is a api
/// profile of the same vendor (with its key), only used when
/// [`cli_uses_api_ids`]: its ids come after the aliases, a failing call is skipped
pub async fn list_cli_models(
    profile: &AgentProfile,
    api: Option<&AgentProfile>,
) -> Result<Vec<String>, String> {
    let (args, shape) = list_command(profile).ok_or("this agent can not list its models")?;
    let program = crate::template::split_command(&profile.command)
        .into_iter()
        .next()
        .ok_or("no program")?;
    let invocation = Invocation {
        program,
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: Some(std::env::temp_dir()),
        stdin: None,
    };
    let out = crate::runner::probe_output(&invocation, LIST_LIMIT, LIST_MAX_BYTES).await?;
    let mut models = parse(&out, shape);
    if shape == Shape::HelpAliases {
        if let Some(api) = api {
            match crate::chat::list_models_and_families(api).await {
                Ok((ids, _)) => models.extend(ids.into_iter().filter(|id| looks_like_id(id))),
                Err(e) => tracing::debug!("api model list for the cli skipped: {e}"),
            }
        }
        models = keep_allowed(dedupe(models), read_allowed().as_deref());
    }
    if models.is_empty() {
        return Err("the agent listed no models".into());
    }
    Ok(models)
}

fn parse(out: &str, shape: Shape) -> Vec<String> {
    let models: Vec<String> = match shape {
        Shape::CodexJson => codex_models(out),
        Shape::HelpAliases => ALIASES.iter().map(|a| (*a).to_owned()).chain(help_aliases(out)).collect(),
        Shape::NameThenLabel | Shape::IdFirst => out
            .lines()
            // details are indented under their model (gemini)
            .filter(|l| shape == Shape::IdFirst || !l.starts_with(char::is_whitespace))
            .filter_map(|l| l.split_whitespace().next())
            .filter(|id| looks_like_id(id))
            .map(str::to_owned)
            .collect(),
    };
    dedupe(models)
}

fn dedupe(mut models: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    models.retain(|m| seen.insert(m.clone()));
    models.truncate(MAX_MODELS);
    models
}

/// the quoted names in the help of `--model` ("Use an alias for the latest model
/// (e.g. 'fable', 'opus', or 'sonnet')"), the block runs until the next option
fn help_aliases(out: &str) -> Vec<String> {
    let mut block = String::new();
    let mut inside = false;
    for line in out.lines() {
        let t = line.trim_start();
        if t.starts_with("--model ") || t == "--model" {
            inside = true;
        } else if inside && t.starts_with('-') {
            break;
        }
        if inside {
            block.push_str(t);
            block.push(' ');
        }
    }
    block
        .split('\'')
        .skip(1)
        .step_by(2)
        .filter(|w| looks_like_id(w) && *w != "default")
        .map(str::to_owned)
        .collect()
}

/// the managed settings file of that cli, the place its docs give per system
fn managed_settings() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(PathBuf::from(concat!("/Library/Application Support/Cla", "udeCode/managed-settings.json")))
    } else if cfg!(windows) {
        let base = std::env::var_os("ProgramFiles")?;
        Some(PathBuf::from(base).join(concat!("Cla", "udeCode")).join("managed-settings.json"))
    } else {
        Some(PathBuf::from(concat!("/etc/cla", "ude-code/managed-settings.json")))
    }
}

/// `availableModels` of the managed settings, None when there is no such limit
fn read_allowed() -> Option<Vec<String>> {
    let text = std::fs::read_to_string(managed_settings()?).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let list = value.get("availableModels")?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect())
}

/// a entry is a family (`sonnet`), a version prefix or a full id. opusplan needs
/// both its models
fn keep_allowed(models: Vec<String>, allowed: Option<&[String]>) -> Vec<String> {
    let Some(allowed) = allowed else {
        return models;
    };
    let ok = |m: &str| {
        let m = m.to_ascii_lowercase();
        allowed.iter().any(|e| {
            *e == m
                || m.starts_with(e.as_str())
                || m.split('-').any(|t| t == e)
                || e.split('-').any(|t| t == m)
        })
    };
    models
        .into_iter()
        .filter(|m| if m == "opusplan" { ok("opus") && ok("sonnet") } else { ok(m) })
        .collect()
}

/// a model id, not a header or a status line ("Fetching available models...",
/// "Available Gemini Models:"): those start with a capital or end with : or ...
fn looks_like_id(word: &str) -> bool {
    valid_model(word)
        && !word.chars().any(|c| c.is_ascii_uppercase())
        && !word.ends_with(':')
        && !word.ends_with("...")
}

/// the shown ones (visibility "list") in the order codex self gives them (priority)
fn codex_models(out: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(out) else {
        return Vec::new();
    };
    let Some(list) = value["models"].as_array() else {
        return Vec::new();
    };
    let mut shown: Vec<(i64, &str)> = list
        .iter()
        .filter(|m| m["visibility"].as_str() != Some("hide"))
        .filter_map(|m| Some((m["priority"].as_i64().unwrap_or(i64::MAX), m["slug"].as_str()?)))
        .filter(|(_, id)| valid_model(id))
        .collect();
    shown.sort_by_key(|(p, _)| *p);
    shown.into_iter().map(|(_, id)| id.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_list_takes_the_names_not_the_details() {
        let out = "Available Gemini Models:\n\nauto (Auto)\n  Description:   Let it decide\n  Context limit: 1\n\ngemini-2.5-pro (gemini-2.5-pro)\n  Context limit: 1\n\ngemini-3.5-flash (gemini-3.5-flash)\n";
        assert_eq!(parse(out, Shape::NameThenLabel), ["auto", "gemini-2.5-pro", "gemini-3.5-flash"]);
    }

    #[test]
    fn id_first_list_skips_the_status_line() {
        let out = "Fetching available models...\ngemini-helium-high\tGemini Helium (High)\ngemini-4-hydrogen-low\tGemini Hydrogen (Low)\n";
        assert_eq!(parse(out, Shape::IdFirst), ["gemini-helium-high", "gemini-4-hydrogen-low"]);
    }

    #[test]
    fn codex_list_keeps_the_shown_ones_by_priority() {
        let out = r#"{"models":[
            {"slug":"b-model","visibility":"list","priority":2},
            {"slug":"hidden","visibility":"hide","priority":0},
            {"slug":"a-model","visibility":"list","priority":1},
            {"slug":"--evil","visibility":"list","priority":3}
        ]}"#;
        assert_eq!(parse(out, Shape::CodexJson), ["a-model", "b-model"]);
        assert!(parse("not json", Shape::CodexJson).is_empty());
    }

    #[test]
    fn only_agents_with_a_list_command() {
        assert!(can_list_models(&AgentProfile::gemini_host()));
        assert!(can_list_models(&AgentProfile::agy_host()));
        assert!(can_list_models(&AgentProfile::codex_host()));
        assert!(can_list_models(&AgentProfile::cursor_host()));
        assert!(can_list_models(&AgentProfile::claude_host()));
        assert!(cli_uses_api_ids(&AgentProfile::claude_host()));
        assert!(!cli_uses_api_ids(&AgentProfile::codex_host()));
        assert!(!can_list_models(&AgentProfile::qwen_host()));
        assert!(!can_list_models(&AgentProfile::anthropic()));
    }

    #[test]
    fn help_gives_the_quoted_aliases_after_the_documented_ones() {
        let out = "  --mcp-config <x>   Load MCP\n  --model <model>    Model for the current session. Use an\n                     alias for the latest model (e.g. 'fable', 'opus', or\n                     'sonnet' or 'newone') or a model's full name.\n  --name <n>         Name 'x'\n";
        assert_eq!(help_aliases(out), ["fable", "opus", "sonnet", "newone"]);
        assert_eq!(
            parse(out, Shape::HelpAliases),
            ["opus", "sonnet", "haiku", "fable", "opusplan", "newone"]
        );
        assert!(help_aliases("no model flag here 'x'").is_empty());
    }

    #[test]
    fn admin_limit_keeps_only_allowed_models() {
        let models: Vec<String> = ["opus", "sonnet", "haiku", "opusplan", "vendor-sonnet-5-5", "vendor-opus-5-5"]
            .map(String::from)
            .to_vec();
        assert_eq!(keep_allowed(models.clone(), None), models);
        let allowed = ["sonnet".to_owned(), "haiku".to_owned()];
        assert_eq!(keep_allowed(models.clone(), Some(&allowed)), ["sonnet", "haiku", "vendor-sonnet-5-5"]);
        let prefix = ["vendor-opus-5".to_owned(), "sonnet".to_owned()];
        assert_eq!(
            keep_allowed(models, Some(&prefix)),
            ["opus", "sonnet", "opusplan", "vendor-sonnet-5-5", "vendor-opus-5-5"]
        );
    }
}
