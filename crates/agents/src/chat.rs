// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::newest;
use crate::profile::{AgentBackend, AgentProfile};

const TURN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
// the version of the api contract, the body we send and parse is written for this one.
// Not a setting on purpose: an other version needs code changes too
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// the official server, when the profile has no own address
const ANTHROPIC_BASE: &str = "https://api.anthropic.com";
const MAX_TOKENS: u32 = 4096;
/// an answer or a model list is never this big, more is a wrong server
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// the api gives 20 models per page without this, 1000 is its maximum
const ANTHROPIC_MODELS_ROUTE: &str = "models?limit=1000";

/// One question to a chat api, the answer as text
pub async fn complete_text(
    profile: &AgentProfile,
    system: &str,
    user: &str,
) -> Result<String, String> {
    let (url, key, anthropic, setting) = endpoint(profile)?;
    let family = newest::family_setting(&setting).map(str::to_owned);
    let model = match &family {
        Some(f) => newest_of_family(profile, f, false).await?,
        None => setting.clone(),
    };
    let first = ask(&url, &key, anthropic, &model, system, user).await;
    let Err(e) = &first else { return first };
    // the model is gone or renamed at the provider: once more with the newest of
    // the same family as the server lists it now, not from the cache
    let Some(family) = family.or_else(|| newest::family_of(&model)) else {
        return first;
    };
    if !model_refused(e) {
        return first;
    }
    match newest_of_family(profile, &family, true).await {
        Ok(other) if other != model => {
            tracing::warn!("ai: model {model} was refused, now {other}");
            ask(&url, &key, anthropic, &other, system, user).await
        }
        _ => first,
    }
}

/// One short question with the model of the profile and no other model when it
/// fails, for the test button. Gives the model that was used and the answer
pub async fn test_ask(profile: &AgentProfile, user: &str) -> Result<(String, String), String> {
    let (url, key, messages_api, setting) = endpoint(profile)?;
    let model = match newest::family_setting(&setting) {
        Some(f) => newest_of_family(profile, f, false).await?,
        None => setting,
    };
    let answer = ask(&url, &key, messages_api, &model, "", user).await?;
    Ok((model, answer))
}

async fn ask(
    url: &str,
    key: &str,
    anthropic: bool,
    model: &str,
    system: &str,
    user: &str,
) -> Result<String, String> {
    let body = if anthropic {
        anthropic_body(model, system, user)
    } else {
        openai_body(model, system, user)
    };
    let value = post(url, key, anthropic, &body).await?;
    if anthropic {
        parse_anthropic(&value)
    } else {
        parse_openai(&value)
    }
}

/// a error that says the model is not there (gone, renamed, a typo). A quota, a
/// overloaded server, a key or a too long mail is not: a other model does not help
fn model_refused(error: &str) -> bool {
    let low = error.to_ascii_lowercase();
    low.starts_with("http 404")
        || low.contains("model_not_found")
        || low.contains("not_found_error")
        || low.contains("not_found")
}

const MODEL_LIST_LIMIT: usize = 400;

/// how long a looked up newest model is used before the list is asked again
const FAMILY_TTL: Duration = Duration::from_secs(6 * 3600);

/// server + family -> the model id it was and when we asked
static FAMILY_CACHE: Mutex<Option<HashMap<String, (String, Instant)>>> = Mutex::new(None);

/// `newest:claude-sonnet` -> the newest of that family the server has now (any
/// provider), so a profile never stays on a old fixed version. Asked once per few
/// hours. When the list fails a older answer is still good, else the error
/// `fresh` skips the cache, after a refused model
async fn newest_of_family(
    profile: &AgentProfile,
    family: &str,
    fresh: bool,
) -> Result<String, String> {
    let (url, key, anthropic) = models_endpoint(profile)?;
    // per key too: a other account can see other models. Only a hash, the key
    // self stays out of this map
    let slot = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        format!("{url} {:x} {family}", h.finish())
    };
    let cached = FAMILY_CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(&slot).cloned()));
    if let Some((id, at)) = &cached
        && !fresh
        && at.elapsed() < FAMILY_TTL
    {
        return Ok(id.clone());
    }
    let found = get(&key, &url, anthropic).await.and_then(|v| {
        newest::newest_id(&v, family, is_chat_model)
            .ok_or_else(|| format!("the server has no {family} model"))
    });
    match (found, cached) {
        (Ok(id), _) => {
            tracing::debug!("ai: {family} is now {id}");
            if let Ok(mut c) = FAMILY_CACHE.lock() {
                c.get_or_insert_with(HashMap::new).insert(slot, (id.clone(), Instant::now()));
            }
            Ok(id)
        }
        (Err(_), Some((id, _))) => Ok(id),
        (Err(e), None) => Err(format!("could not look up the newest {family}: {e}")),
    }
}

pub async fn list_models(profile: &AgentProfile) -> Result<Vec<String>, String> {
    list_models_and_families(profile).await.map(|(names, _)| names)
}

/// the model names and the families in them (for "Newest <family>")
pub async fn list_models_and_families(
    profile: &AgentProfile,
) -> Result<(Vec<String>, Vec<String>), String> {
    let (url, key, anthropic) = models_endpoint(profile)?;
    let value = get(&key, &url, anthropic).await?;
    let families = newest::families(&value, is_chat_model);
    let mut names = model_names(&value);
    names.sort_by_key(|left| left.to_ascii_lowercase());
    names.dedup();
    names.truncate(MODEL_LIST_LIMIT);
    if names.is_empty() {
        return Err("the endpoint listed no models".to_owned());
    }
    Ok((names, families))
}

pub async fn probe_backend(profile: &AgentProfile) -> Result<String, String> {
    let names = list_models(profile).await?;
    Ok(match names.len() {
        1 => names[0].clone(),
        2..=4 => names.join(", "),
        count => format!("{count} models"),
    })
}

fn models_endpoint(profile: &AgentProfile) -> Result<(String, String, bool), String> {
    match &profile.backend {
        AgentBackend::OpenAi {
            base_url, api_key, ..
        } => Ok((models_url(base_url), api_key.clone(), false)),
        AgentBackend::Anthropic {
            api_key, base_url, ..
        } => {
            if api_key.trim().is_empty() {
                return Err("the Anthropic key is empty".to_owned());
            }
            Ok((anthropic_url(base_url, ANTHROPIC_MODELS_ROUTE), api_key.clone(), true))
        }
        AgentBackend::Command => Err("this agent is a command".to_owned()),
    }
}

fn openai_body(model: &str, system: &str, user: &str) -> Value {
    let mut chat = Vec::new();
    if !system.is_empty() {
        chat.push(json!({"role": "system", "content": system}));
    }
    chat.push(json!({"role": "user", "content": user}));
    json!({"model": model, "messages": chat, "stream": false})
}

fn anthropic_body(model: &str, system: &str, user: &str) -> Value {
    let mut body = json!({
        "model": model,
        "max_tokens": MAX_TOKENS,
        "messages": [{"role": "user", "content": user}],
    });
    if !system.is_empty() {
        body["system"] = Value::String(system.to_owned());
    }
    body
}

/// One base for both routes of an openai-like server. Trailing slash and a pasted
/// /chat/completions go off. Ollama answers the OpenAI route only under /v1 and
/// lists its models on its own /api/tags, so there we keep the bare origin
enum OpenAiBase {
    Plain(String),
    Ollama(String),
}

fn openai_base(base_url: &str) -> OpenAiBase {
    let base = base_url.trim().trim_end_matches('/');
    let base = base.strip_suffix("/chat/completions").unwrap_or(base);
    let base = base.trim_end_matches('/');
    if is_ollama(base) {
        let origin = base.strip_suffix("/v1").unwrap_or(base);
        OpenAiBase::Ollama(origin.to_owned())
    } else {
        OpenAiBase::Plain(base.to_owned())
    }
}

/// the host:port part of an url, without user info
fn authority(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.rsplit_once('@').map_or(host, |(_, host)| host)
}

// the default port of ollama, only in the host part (not somewhere in a path)
fn is_ollama(base: &str) -> bool {
    authority(base).ends_with(":11434")
}

fn chat_url(base_url: &str) -> String {
    match openai_base(base_url) {
        OpenAiBase::Ollama(origin) => format!("{origin}/v1/chat/completions"),
        OpenAiBase::Plain(base) => format!("{base}/chat/completions"),
    }
}

/// `<base>/v1/<route>`, with the official server for an empty base. A base that
/// already ends on /v1 gets no second one
fn anthropic_url(base_url: &str, route: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let base = if base.is_empty() { ANTHROPIC_BASE } else { base };
    let base = base.strip_suffix("/v1").unwrap_or(base);
    format!("{base}/v1/{route}")
}

fn models_url(base_url: &str) -> String {
    match openai_base(base_url) {
        OpenAiBase::Ollama(origin) => format!("{origin}/api/tags"),
        OpenAiBase::Plain(base) => format!("{base}/models"),
    }
}

/// http (not https) to an other machine: the key and the mail go over the wire in
/// plain text. The settings page shows a warning for it
pub fn is_plain_http_remote(base_url: &str) -> bool {
    let base = base_url.trim();
    // the same parser as the request: with an own split `http://a.com\\@localhost` was
    // this computer here and a.com on the wire
    let Ok(url) = reqwest::Url::parse(base) else {
        return base.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("http:"));
    };
    if url.scheme() != "http" {
        return false;
    }
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_ascii_lowercase();
    // a real ip parse: "127.0.0.1.evil.com" is no loopback
    let loopback = host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    !loopback
}

/// https, or http on this computer. Checked at every request, not only when the form is
/// saved: the key and the mail go along
pub fn usable_url(url: &str) -> Result<(), String> {
    let https = reqwest::Url::parse(url.trim()).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
    if https && !is_plain_http_remote(url) {
        Ok(())
    } else {
        Err(lang::tr!("The address must be https, or http on this computer").to_owned())
    }
}

async fn post(url: &str, key: &str, anthropic: bool, body: &Value) -> Result<Value, String> {
    usable_url(url)?;
    let client = client(TURN_TIMEOUT, url)?;
    let request = authorize(client.post(url).json(body), key, anthropic);
    read_json(request).await
}

async fn get(key: &str, url: &str, anthropic: bool) -> Result<Value, String> {
    usable_url(url)?;
    let client = client(PROBE_TIMEOUT, url)?;
    let request = authorize(client.get(url), key, anthropic);
    read_json(request).await
}

fn endpoint(profile: &AgentProfile) -> Result<(String, String, bool, String), String> {
    match &profile.backend {
        AgentBackend::OpenAi {
            base_url,
            model,
            api_key,
        } => {
            if model.trim().is_empty() {
                return Err("choose a model first".to_owned());
            }
            Ok((chat_url(base_url), api_key.clone(), false, model.clone()))
        }
        AgentBackend::Anthropic {
            model,
            api_key,
            base_url,
        } => {
            if api_key.trim().is_empty() {
                return Err("the Anthropic key is empty".to_owned());
            }
            if model.trim().is_empty() {
                return Err("choose a model first".to_owned());
            }
            Ok((
                anthropic_url(base_url, "messages"),
                api_key.clone(),
                true,
                model.clone(),
            ))
        }
        AgentBackend::Command => Err("this agent is a command".to_owned()),
    }
}

fn client(timeout: std::time::Duration, url: &str) -> Result<reqwest::Client, String> {
    let builder = netproxy::apply(reqwest::Client::builder());
    // http is only for this computer (usable_url), a proxy would read it all
    let http = reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "http");
    let builder = if http { builder.no_proxy() } else { builder };
    // no redirects: the key header would go along to an other host
    builder
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())
}

fn authorize(
    request: reqwest::RequestBuilder,
    key: &str,
    anthropic: bool,
) -> reqwest::RequestBuilder {
    if anthropic {
        return request
            .header("x-api-key", key)
            .header("anthropic-version", ANTHROPIC_VERSION);
    }
    if key.trim().is_empty() {
        request
    } else {
        request.bearer_auth(key)
    }
}

async fn read_json(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let mut response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    if status.is_redirection() {
        return Err(format!("HTTP {status}: the server sends us elsewhere, use that address"));
    }
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if bytes.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(format!("HTTP {status}: the answer is too big"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
        let body = String::from_utf8_lossy(&bytes);
        let snippet: String = body.trim().chars().take(180).collect();
        if snippet.is_empty() {
            format!("HTTP {status} with an empty body")
        } else {
            format!("HTTP {status}: {snippet}")
        }
    })?;
    if !status.is_success() {
        // the status and the kind of error go along: only a gone model is a reason
        // to try a other one (model_refused), a quota or a key never is
        let kind = error_kind(&value).map(|k| format!(" {k}")).unwrap_or_default();
        let message = api_error(&value).or_else(|| api_error(&value[0]));
        return Err(match message {
            Some(m) => format!("HTTP {}{kind}: {m}", status.as_u16()),
            None => format!("HTTP {status}{kind}"),
        });
    }
    Ok(value)
}

/// `model_not_found` (openai), `not_found_error` (anthropic) and the like
fn error_kind(value: &Value) -> Option<String> {
    let e = if value["error"].is_object() { &value["error"] } else { &value[0]["error"] };
    e["code"]
        .as_str()
        .or_else(|| e["type"].as_str())
        .or_else(|| e["status"].as_str())
        .map(str::to_owned)
}

fn api_error(value: &Value) -> Option<String> {
    value["error"]["message"]
        .as_str()
        .or_else(|| value["error"].as_str())
        .map(str::to_owned)
}

fn non_empty(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("the model returned an empty answer".to_owned());
    }
    Ok(text.to_owned())
}

fn parse_openai(value: &Value) -> Result<String, String> {
    if let Some(message) = api_error(value) {
        return Err(message);
    }
    non_empty(value["choices"][0]["message"]["content"].as_str().unwrap_or(""))
}

// all text blocks after each other, other kinds of blocks are skipped
fn parse_anthropic(value: &Value) -> Result<String, String> {
    if let Some(message) = api_error(value) {
        return Err(message);
    }
    let text = value["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"].as_str() == Some("text"))
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    non_empty(&text)
}

/// Models that can not chat (embeddings, pictures, speech) stay out of the list, a
/// pick of one of those only gave an error on the first question.
fn is_chat_model(id: &str) -> bool {
    const NOT_CHAT: [&str; 11] = [
        "embed", "tts", "whisper", "dall-e", "image", "moderation", "transcribe",
        "realtime", "audio", "imagen", "veo",
    ];
    let low = id.to_ascii_lowercase();
    !NOT_CHAT.iter().any(|w| low.contains(w))
}

fn model_names(value: &Value) -> Vec<String> {
    // the id is what the api takes: openrouter also has a "name", but that is a
    // label ("Meta: Llama ..."). ollama /api/tags only has the name
    newest::entries(value)
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| is_chat_model(id))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_address_is_official_or_the_own_one() {
        assert_eq!(anthropic_url("", "messages"), "https://api.anthropic.com/v1/messages");
        assert_eq!(anthropic_url("  ", "models"), "https://api.anthropic.com/v1/models");
        assert_eq!(
            anthropic_url("https://gw.example.com/", "messages"),
            "https://gw.example.com/v1/messages"
        );
        // already with /v1: not twice
        assert_eq!(
            anthropic_url("https://gw.example.com/v1", "models"),
            "https://gw.example.com/v1/models"
        );
    }

    #[test]
    fn old_anthropic_profile_without_address_still_loads() {
        let old = r#"{"type":"anthropic","model":"m","api_key":""}"#;
        let b: AgentBackend = serde_json::from_str(old).unwrap();
        assert_eq!(
            b,
            AgentBackend::Anthropic {
                model: "m".into(),
                api_key: String::new(),
                base_url: String::new(),
            }
        );
    }

    #[test]
    fn model_list_takes_the_id_and_skips_non_chat_models() {
        let openrouter = json!({"data": [
            {"id": "meta-llama/llama-3.3-70b-instruct", "name": "Meta: Llama 3.3 70B Instruct"},
            {"id": "openai/text-embedding-3-small", "name": "OpenAI: Embedding"}
        ]});
        assert_eq!(model_names(&openrouter), vec!["meta-llama/llama-3.3-70b-instruct"]);
        let ollama = json!({"models": [{"name": "llama3:8b"}]});
        assert_eq!(model_names(&ollama), vec!["llama3:8b"]);
        let openai = json!({"data": [{"id": "gpt-x"}, {"id": "tts-1"}, {"id": "dall-e-3"}]});
        assert_eq!(model_names(&openai), vec!["gpt-x"]);
    }

    #[test]
    fn openai_answer_is_trimmed_and_empty_is_an_error() {
        let text = parse_openai(&json!({
            "choices": [{"message": {"content": " hello "}}]
        }));
        assert_eq!(text, Ok("hello".to_owned()));
        assert!(parse_openai(&json!({"choices": [{"message": {"content": ""}}]})).is_err());
        let error = parse_openai(&json!({"error": {"message": "bad key"}}));
        assert_eq!(error, Err("bad key".to_owned()));
    }

    #[test]
    fn anthropic_text_blocks_are_joined() {
        let text = parse_anthropic(&json!({
            "content": [
                {"type": "text", "text": "one"},
                {"type": "tool_use", "id": "t1", "name": "x", "input": {}},
                {"type": "text", "text": "two"}
            ]
        }));
        assert_eq!(text, Ok("one\ntwo".to_owned()));
        assert!(parse_anthropic(&json!({"content": []})).is_err());
    }

    #[test]
    fn bodies_have_the_system_text_only_when_given() {
        let open = openai_body("m", "", "q");
        assert_eq!(open["messages"].as_array().map(Vec::len), Some(1));
        assert_eq!(open["model"], "m");
        let open = openai_body("m", "sys", "q");
        assert_eq!(open["messages"][0]["role"], "system");
        let anth = anthropic_body("m", "", "q");
        assert!(anth.get("system").is_none());
        assert_eq!(anthropic_body("m", "sys", "q")["system"], "sys");
    }

    #[test]
    fn model_lists_keep_ollama_names_and_openai_ids() {
        let ollama = model_names(&json!({
            "models": [{"name": "llama3.2:latest"}, {"name": "qwen2.5:7b"}]
        }));
        assert_eq!(ollama, ["llama3.2:latest", "qwen2.5:7b"]);
        let openai = model_names(&json!({"data": [{"id": "gpt-4o"}, {"id": "gpt-4o-mini"}]}));
        assert_eq!(openai, ["gpt-4o", "gpt-4o-mini"]);
        let many = model_names(&json!({
            "data": (0..12).map(|index| json!({"id": format!("m{index}")})).collect::<Vec<_>>()
        }));
        assert_eq!(many.len(), 12);
    }

    #[test]
    fn ollama_models_use_the_native_tags_path() {
        assert_eq!(
            models_url("http://127.0.0.1:11434/v1"),
            "http://127.0.0.1:11434/api/tags"
        );
        assert_eq!(
            chat_url("http://127.0.0.1:11434/v1"),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            chat_url("http://mac-01.lan:11434"),
            "http://mac-01.lan:11434/v1/chat/completions"
        );
    }

    #[test]
    fn chat_and_model_urls_share_one_base() {
        let cases = [
            // base, chat, models
            ("https://api.openai.com/v1", "https://api.openai.com/v1/chat/completions", "https://api.openai.com/v1/models"),
            ("https://api.openai.com/v1/", "https://api.openai.com/v1/chat/completions", "https://api.openai.com/v1/models"),
            (" https://x.ai/v1/chat/completions/ ", "https://x.ai/v1/chat/completions", "https://x.ai/v1/models"),
            ("http://127.0.0.1:11434/v1/", "http://127.0.0.1:11434/v1/chat/completions", "http://127.0.0.1:11434/api/tags"),
            ("http://localhost:11434/v1/chat/completions", "http://localhost:11434/v1/chat/completions", "http://localhost:11434/api/tags"),
            // the port only counts in the host, not in a path
            ("https://gw.example.com/p:11434/v1", "https://gw.example.com/p:11434/v1/chat/completions", "https://gw.example.com/p:11434/v1/models"),
            ("http://u:pw@box:11434", "http://u:pw@box:11434/v1/chat/completions", "http://u:pw@box:11434/api/tags"),
        ];
        for (base, chat, models) in cases {
            assert_eq!(chat_url(base), chat, "chat of {base}");
            assert_eq!(models_url(base), models, "models of {base}");
        }
    }

    #[test]
    fn the_anthropic_model_list_asks_for_all_pages_at_once() {
        assert_eq!(
            anthropic_url("", ANTHROPIC_MODELS_ROUTE),
            "https://api.anthropic.com/v1/models?limit=1000"
        );
    }

    #[test]
    fn plain_http_only_warns_for_other_machines() {
        assert!(!is_plain_http_remote("http://127.0.0.1:11434/v1"));
        assert!(!is_plain_http_remote("http://localhost:8080/v1"));
        assert!(!is_plain_http_remote("http://[::1]:8080/v1"));
        assert!(!is_plain_http_remote("https://api.openai.com/v1"));
        assert!(!is_plain_http_remote(""));
        assert!(is_plain_http_remote("http://mac-01.lan:11434"));
        assert!(is_plain_http_remote("HTTP://10.0.0.5/v1"));
        assert!(is_plain_http_remote("http://localhost.evil.com/v1"));
        assert!(is_plain_http_remote("http://127.0.0.1.evil.com/v1"));
        assert!(!is_plain_http_remote("http://127.0.0.2:8080"));
        assert!(is_plain_http_remote("http://evil.com\\@localhost/v1"));
        assert!(is_plain_http_remote("http://localhost@evil.com/v1"));
        assert!(is_plain_http_remote("http:evil.com"));
        assert!(usable_url("https://a.com/v1").is_ok() && usable_url("http://localhost:1/v1").is_ok());
        for bad in ["http://a.com/v1", "http://evil.com\\@localhost/v1", "ftp://a.com", "a.com", ""] {
            assert!(usable_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_model_errors_try_a_other_model() {
        assert!(model_refused("HTTP 404 not_found_error: model: claude-x"));
        assert!(model_refused("HTTP 400 model_not_found: The model `gpt-x` does not exist"));
        assert!(model_refused("HTTP 404 Not Found"));
        assert!(!model_refused("HTTP 401 authentication_error: invalid x-api-key"));
        assert!(!model_refused("HTTP 429 RESOURCE_EXHAUSTED: quota for model gemini-x"));
        assert!(!model_refused("HTTP 400 invalid_request_error: This model does not support prefill"));
        assert!(!model_refused("HTTP 529 overloaded_error: Overloaded"));
        assert!(!model_refused("error sending request"));
    }
}
