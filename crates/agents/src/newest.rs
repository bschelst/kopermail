// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Newest of a family" for a chat api. No list of names in here: the families come
//! out of the model list of the server self, so a new model or a new family of a
//! provider needs no new kopermail. When the server tells the family (anthropic
//! `line`, ollama `details.family`) that one counts, else it is the id without its
//! version: `gpt-5.1-mini` is `gpt-mini`, `o4-mini` is `o-mini`, `gemini-2.5-flash`
//! is `gemini-flash`.

use std::cmp::Reverse;

use serde_json::Value;

/// a model setting that starts with this is a family, looked up on every question
pub const NEWEST: &str = "newest:";

/// `70b`, `8b`, `1.5b`, `500m`: a size, that is a other model and no version
fn is_size(part: &str) -> bool {
    let Some(num) = part.strip_suffix(['b', 'B', 'm', 'M']) else {
        return false;
    };
    !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// one part of a id without its version digits: `4o` -> `o`, `o3` -> `o`, `5.1` -> ``
fn without_version(part: &str) -> String {
    if is_size(part) {
        return part.to_ascii_lowercase();
    }
    part.chars()
        .filter(|c| !c.is_ascii_digit() && *c != '.')
        .collect::<String>()
        .to_ascii_lowercase()
}

/// the family of a model id, None when nothing is left of it
pub fn family_of(id: &str) -> Option<String> {
    // gemini lists `models/gemini-..`, openrouter has a `~` before its moving aliases
    let id = id.trim().trim_start_matches("models/").trim_start_matches('~');
    let (vendor, name) = match id.rsplit_once('/') {
        Some((v, n)) => (Some(v), n),
        None => (None, id),
    };
    // a tag after `:` (ollama size, openrouter `:free`) is a other model, so it stays
    // in the family. Only `latest` goes, that is the same model
    let (name, tag) = match name.split_once(':') {
        Some((n, t)) if !t.eq_ignore_ascii_case("latest") => (n, Some(t.to_ascii_lowercase())),
        Some((n, _)) => (n, None),
        None => (name, None),
    };
    let parts: Vec<String> = name
        .split(['-', '_'])
        .map(without_version)
        .filter(|p| !p.is_empty() && p != "latest")
        .collect();
    if parts.is_empty() || parts.iter().all(|p| is_size(p)) {
        return None;
    }
    let mut fam = parts.join("-");
    if let Some(t) = tag {
        fam = format!("{fam}:{t}");
    }
    Some(match vendor {
        Some(v) => format!("{}/{fam}", v.to_ascii_lowercase()),
        None => fam,
    })
}

/// the family as the server tells it, else from the id
fn family_in_list(model: &Value, id: &str) -> Option<String> {
    let told = model["line"]
        .as_str()
        .or_else(|| model["details"]["family"].as_str())
        .map(str::trim)
        .filter(|f| !f.is_empty());
    match told {
        // a size tag (ollama `llama3.2:3b`) stays apart, a other size is a other model
        Some(f) => {
            let tag = id.split_once(':').map(|(_, t)| t).filter(|t| is_size(t));
            Some(match tag {
                Some(t) => format!("{}:{}", f.to_ascii_lowercase(), t.to_ascii_lowercase()),
                None => f.to_ascii_lowercase(),
            })
        }
        None => family_of(id),
    }
}

/// the models of a list response with their id: `data` (openai, anthropic and the
/// like) or ollama `models`, `id` or else `name`
pub fn entries(list: &Value) -> Vec<(&str, &Value)> {
    list["data"]
        .as_array()
        .or_else(|| list["models"].as_array())
        .map(|models| {
            models
                .iter()
                .filter_map(|m| Some((m["id"].as_str().or_else(|| m["name"].as_str())?, m)))
                .collect()
        })
        .unwrap_or_default()
}

/// the families in a list response, sorted, each once
pub fn families(list: &Value, usable: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = entries(list)
        .into_iter()
        .filter(|(id, _)| usable(id))
        .filter_map(|(id, m)| family_in_list(m, id))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The same family, also when one has the vendor in front: `claude-sonnet` (from a
/// id) and `sonnet` (as anthropic names it in its list) are one family
pub fn same_family(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim().to_ascii_lowercase(), b.trim().to_ascii_lowercase());
    !a.is_empty()
        && !b.is_empty()
        && (a == b || a.ends_with(&format!("-{b}")) || b.ends_with(&format!("-{a}")))
}

/// the family in a model setting, None when it is a plain model name
pub fn family_setting(model: &str) -> Option<&str> {
    model.trim().strip_prefix(NEWEST).filter(|f| !f.is_empty())
}

/// What makes one model newer than a other, most important first:
/// - its date when the server gives one (`created` seconds, `created_at` text, ollama
///   `modified_at`). An unknown date at anthropic is epoch, that one just loses
/// - a `-latest` alias, it follows the newest by itself
/// - the version numbers in the id, without dates (a snapshot date is no version)
/// - the shorter id: the alias `gpt-5-mini` before the snapshot `gpt-5-mini-2025-08-07`
fn age_key(model: &Value, id: &str) -> (i64, String, bool, Vec<u64>, Reverse<usize>) {
    let num = model["created"].as_i64().unwrap_or(0);
    let text = model["created_at"]
        .as_str()
        .or_else(|| model["modified_at"].as_str())
        .unwrap_or("")
        .to_owned();
    let low = id.to_ascii_lowercase();
    let latest = low.contains("latest");
    let version = low
        .split(['-', '_', ':', '/'])
        .filter(|p| !is_size(p))
        .flat_map(|p| p.split(|c: char| !c.is_ascii_digit()))
        .filter(|d| !d.is_empty())
        // a version has short numbers. From a year or date on (2025-08-07,
        // 20241022) it is a snapshot date, that and all after it is no version
        .take_while(|d| d.len() < 4)
        .filter_map(|d| d.parse::<u64>().ok())
        .collect();
    (num, text, latest, version, Reverse(id.len()))
}

/// the newest id of `family` in a model list
pub fn newest_id(list: &Value, family: &str, usable: impl Fn(&str) -> bool) -> Option<String> {
    let family = family.trim().to_ascii_lowercase();
    entries(list)
        .into_iter()
        // the family as the server tells it (`sonnet`) or as the id has it
        // (`claude-sonnet`): a setting made with either one keeps working
        .filter(|(id, m)| {
            let told = family_in_list(m, id);
            let own = family_of(id);
            usable(id)
                && [told, own].iter().flatten().any(|f| same_family(f, &family))
        })
        .map(|(id, m)| (age_key(m, id), id))
        // max_by keeps the last of equal ones: walk backwards so the first one in
        // the list wins a tie (the lists come newest first mostly)
        .rev()
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, id)| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn family_is_the_id_without_versions() {
        let f = |id| family_of(id);
        assert_eq!(f("claude-sonnet-5-5").as_deref(), Some("claude-sonnet"));
        assert_eq!(f("claude-3-5-sonnet-20241022").as_deref(), Some("claude-sonnet"));
        assert_eq!(f("gpt-5.1-mini").as_deref(), Some("gpt-mini"));
        assert_eq!(f("gpt-5").as_deref(), Some("gpt"));
        assert_eq!(f("gpt-4o").as_deref(), Some("gpt-o"));
        assert_eq!(f("o3-mini"), f("o4-mini"));
        assert_eq!(f("o3-mini").as_deref(), Some("o-mini"));
        assert_eq!(f("chatgpt-4o-latest").as_deref(), Some("chatgpt-o"));
        assert_eq!(f("models/gemini-2.5-flash").as_deref(), Some("gemini-flash"));
        assert_eq!(f("gemini-flash-latest").as_deref(), Some("gemini-flash"));
        assert_eq!(f("gemini-2.5-flash-8b").as_deref(), Some("gemini-flash-8b"));
        assert_eq!(f("grok-4-fast").as_deref(), Some("grok-fast"));
        assert_eq!(
            f("meta-llama/llama-3.3-70b-instruct").as_deref(),
            Some("meta-llama/llama-70b-instruct")
        );
        assert_eq!(f("meta-llama/llama-3.3-70b-instruct:free").as_deref(), Some("meta-llama/llama-70b-instruct:free"));
        assert_eq!(f("qwen2.5:7b").as_deref(), Some("qwen:7b"));
        assert_eq!(f("llama3.2:latest").as_deref(), Some("llama"));
        assert_eq!(f("70b"), None);
    }

    #[test]
    fn family_told_by_the_server_wins() {
        let list = json!({"data": [
            {"id": "claude-sonnet-5", "line": "sonnet", "created_at": "2026-03-01T00:00:00Z"},
            {"id": "claude-sonnet-5-5", "line": "sonnet", "created_at": "2026-10-01T00:00:00Z"},
            {"id": "claude-opus-5-5", "line": "opus", "created_at": "2026-11-01T00:00:00Z"}
        ]});
        let all = |_: &str| true;
        assert_eq!(families(&list, all), vec!["opus", "sonnet"]);
        assert_eq!(newest_id(&list, "sonnet", all).as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(newest_id(&list, "Sonnet", all).as_deref(), Some("claude-sonnet-5-5"));
        // the default setting has the family from the id, that one is found too
        assert_eq!(newest_id(&list, "claude-sonnet", all).as_deref(), Some("claude-sonnet-5-5"));
        let ollama = json!({"models": [
            {"name": "llama3.1:8b", "modified_at": "2025-01-01T00:00:00Z", "details": {"family": "llama"}},
            {"name": "llama3.2:8b", "modified_at": "2025-06-01T00:00:00Z", "details": {"family": "llama"}},
            {"name": "llama3.2:70b", "modified_at": "2025-07-01T00:00:00Z", "details": {"family": "llama"}}
        ]});
        assert_eq!(newest_id(&ollama, "llama:8b", all).as_deref(), Some("llama3.2:8b"));
    }

    #[test]
    fn newest_by_date_then_alias_then_version() {
        let all = |_: &str| true;
        let anth = json!({"data": [
            {"id": "claude-sonnet-5", "created_at": "2026-03-01T00:00:00Z"},
            {"id": "claude-sonnet-5-5", "created_at": "2026-10-01T00:00:00Z"},
            {"id": "claude-3-5-sonnet-20241022", "created_at": "2024-10-22T00:00:00Z"}
        ]});
        assert_eq!(newest_id(&anth, "claude-sonnet", all).as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(newest_id(&anth, "claude-haiku", all), None);
        let open = json!({"data": [
            {"id": "gpt-5-mini", "created": 1_700_000_000},
            {"id": "gpt-5.1-mini", "created": 1_760_000_000}
        ]});
        assert_eq!(newest_id(&open, "gpt-mini", all).as_deref(), Some("gpt-5.1-mini"));
        // no dates: a latest alias, else the higher version, a snapshot date is none
        let plain = json!({"data": [{"id": "gemini-2.0-flash"}, {"id": "gemini-2.5-flash"}]});
        assert_eq!(newest_id(&plain, "gemini-flash", all).as_deref(), Some("gemini-2.5-flash"));
        let alias = json!({"data": [{"id": "gemini-2.5-flash"}, {"id": "gemini-flash-latest"}]});
        assert_eq!(newest_id(&alias, "gemini-flash", all).as_deref(), Some("gemini-flash-latest"));
        let snap = json!({"data": [{"id": "gpt-5-mini-2025-08-07"}, {"id": "gpt-5-mini"}]});
        assert_eq!(newest_id(&snap, "gpt-mini", all).as_deref(), Some("gpt-5-mini"));
        // a model the caller can not use is skipped
        assert_eq!(
            newest_id(&plain, "gemini-flash", |id| !id.contains("2.5")).as_deref(),
            Some("gemini-2.0-flash")
        );
    }

    #[test]
    fn vendor_in_front_is_the_same_family() {
        assert!(same_family("claude-sonnet", "sonnet"));
        assert!(same_family("Sonnet", "claude-sonnet"));
        assert!(!same_family("claude-sonnet", "opus"));
        assert!(!same_family("gpt-mini", "o-mini"));
        assert!(!same_family("", "sonnet"));
        // without a line field in the list the short name still finds it
        let list = json!({"data": [{"id": "claude-sonnet-5-5"}, {"id": "claude-opus-5-5"}]});
        assert_eq!(newest_id(&list, "sonnet", |_| true).as_deref(), Some("claude-sonnet-5-5"));
    }

    #[test]
    fn only_a_newest_setting_is_a_family() {
        assert_eq!(family_setting("newest:gpt-mini"), Some("gpt-mini"));
        assert_eq!(family_setting("newest:"), None);
        assert_eq!(family_setting("gpt-5.1-mini"), None);
    }
}
