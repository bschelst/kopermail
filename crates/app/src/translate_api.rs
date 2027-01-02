// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The call to a translation service: DeepL (api-free.deepl.com for a ":fx" key, else
//! api.deepl.com) or a LibreTranslate server. Only plain text goes out, capped. The key
//! goes in a header (DeepL) or the body (LibreTranslate), never in a url or a log line.

use lang::tr;
use std::time::Duration;

use serde_json::{Value, json};

/// at most this many characters of a mail go out
pub(crate) const MAX_CHARS: usize = 50_000;
/// and at most this many bytes as json string (so after the escaping): DeepL takes
/// 128 KiB for the whole request
const MAX_BYTES: usize = 100_000;
/// a answer bigger then this is not a translation of our text
const MAX_REPLY: usize = 1_000_000;
const WAIT: Duration = Duration::from_secs(45);
const DEEPL_FREE: &str = "https://api-free.deepl.com/v2/translate";
const DEEPL_PRO: &str = "https://api.deepl.com/v2/translate";

/// Who translates, with its secret.
#[derive(Clone)]
pub(crate) enum Service {
    Deepl { key: String },
    Libre { url: url::Url, key: Option<String> },
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never a key in a log line
        match self {
            Service::Deepl { .. } => f.write_str("Deepl(***)"),
            Service::Libre { url, .. } => write!(f, "Libre({url}, ***)"),
        }
    }
}

impl Service {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Service::Deepl { .. } => "DeepL",
            Service::Libre { .. } => "LibreTranslate",
        }
    }
}

/// A request ready to send.
pub(crate) struct Req {
    pub url: String,
    /// the Authorization header (DeepL)
    pub auth: Option<String>,
    pub body: Vec<u8>,
}

impl std::fmt::Debug for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Req({}, {} bytes)", self.url, self.body.len())
    }
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Translated {
    pub text: String,
    /// the language the service found ("EN"), when it says
    pub from: Option<String>,
}

/// How many bytes a char takes in a json string, like serde_json writes it.
fn json_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{08}' | '\u{0c}' => 2,
        c if (c as u32) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

/// The start of the text that may go out, and if it was cut. The byte cap counts the
/// escaped size, quotes and newlines are two bytes in the request.
pub(crate) fn cap_text(text: &str) -> (&str, bool) {
    let mut sent = 0;
    for (n, (i, c)) in text.char_indices().enumerate() {
        sent += json_len(c);
        if n >= MAX_CHARS || sent > MAX_BYTES {
            return (&text[..i], true);
        }
    }
    (text, false)
}

/// The LibreTranslate address checked: https, or http only on this computer. No user
/// or password in it, no query.
pub(crate) fn libre_url(input: &str) -> Result<url::Url, &'static str> {
    let u = url::Url::parse(input.trim()).map_err(|_| tr!("that is not a web address"))?;
    let local = matches!(
        u.host(),
        Some(url::Host::Domain("localhost"))
            | Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
            | Some(url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST))
    );
    match u.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err(tr!("use https (http only for localhost or 127.0.0.1)")),
        _ => return Err(tr!("the address must start with https://")),
    }
    if u.host_str().is_none_or(str::is_empty) {
        return Err(tr!("the address has no server name"));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(tr!("no user name or password in the address, use the API key"));
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Err(tr!("no ? or # in the address"));
    }
    Ok(u)
}

/// The /translate under the server address (also when it lives in a sub path).
fn libre_endpoint(base: &url::Url) -> String {
    format!("{}/translate", base.as_str().trim_end_matches('/'))
}

/// A free DeepL key ends in ":fx" and has its own host.
pub(crate) fn deepl_endpoint(key: &str) -> &'static str {
    if key.trim().ends_with(":fx") {
        DEEPL_FREE
    } else {
        DEEPL_PRO
    }
}

/// DeepL wants EN-GB / EN-US and PT-PT / PT-BR as target, the rest is the code in caps.
fn deepl_target(code: &str) -> String {
    match code {
        "en" => "EN-GB".into(),
        "pt" => "PT-PT".into(),
        // both services call norwegian bokmål
        "no" => "NB".into(),
        c => c.to_ascii_uppercase(),
    }
}

/// LibreTranslate knows the plain 2 letter codes.
fn libre_target(code: &str) -> String {
    match code.split('-').next().unwrap_or(code).to_ascii_lowercase() {
        c if c == "no" => "nb".into(),
        c => c,
    }
}

/// The request for `text` (already capped) into the language `target` ("nl").
pub(crate) fn build(s: &Service, text: &str, target: &str) -> Result<Req, String> {
    if !settings::valid_lang_code(target) {
        return Err(tr!("the language to translate into is not valid").into());
    }
    if text.trim().is_empty() {
        return Err(tr!("this mail has no text to translate").into());
    }
    Ok(match s {
        Service::Deepl { key } => {
            let key = key.trim();
            if key.is_empty() || key.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(tr!("the DeepL key looks wrong, set it again in Settings").into());
            }
            Req {
                url: deepl_endpoint(key).into(),
                auth: Some(format!("DeepL-Auth-Key {key}")),
                body: json!({"text": [text], "target_lang": deepl_target(target)})
                    .to_string()
                    .into_bytes(),
            }
        }
        Service::Libre { url, key } => {
            let mut body = json!({
                "q": text,
                "source": "auto",
                "target": libre_target(target),
                "format": "text",
            });
            if let Some(k) = key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
                body["api_key"] = Value::String(k.to_owned());
            }
            Req {
                url: libre_endpoint(url),
                auth: None,
                body: body.to_string().into_bytes(),
            }
        }
    })
}

/// a short, printable piece of a error text of the service
fn short(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// `{"translations":[{"detected_source_language":"EN","text":"..."}]}`
pub(crate) fn parse_deepl(bytes: &[u8]) -> Result<Translated, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| tr!("DeepL sent no valid answer"))?;
    let list = v
        .get("translations")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
        .ok_or(tr!("DeepL sent no translation"))?;
    let mut text = String::new();
    for t in list {
        text.push_str(
            t.get("text")
                .and_then(Value::as_str)
                .ok_or(tr!("DeepL sent no text"))?,
        );
    }
    let from = list[0]
        .get("detected_source_language")
        .and_then(Value::as_str)
        .filter(|l| l.len() <= 10 && l.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        .map(str::to_owned);
    Ok(Translated { text, from })
}

/// `{"translatedText":"...","detectedLanguage":{"language":"en"}}` or `{"error":"..."}`
pub(crate) fn parse_libre(bytes: &[u8]) -> Result<Translated, String> {
    let v: Value =
        serde_json::from_slice(bytes).map_err(|_| tr!("LibreTranslate sent no valid answer"))?;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        return Err(tr!("LibreTranslate: {e}", e = short(e)));
    }
    let text = match v.get("translatedText") {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(l)) => l
            .iter()
            .map(|t| t.as_str().ok_or(tr!("LibreTranslate sent no text")))
            .collect::<Result<String, _>>()?,
        _ => return Err(tr!("LibreTranslate sent no translation").into()),
    };
    let from = v
        .pointer("/detectedLanguage/language")
        .and_then(Value::as_str)
        .filter(|l| l.len() <= 10 && l.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        .map(str::to_owned);
    Ok(Translated { text, from })
}

/// A plain sentence for a http status, the key is never in it.
fn status_text(name: &str, code: u16, body: &[u8]) -> String {
    match code {
        401 | 403 => tr!("{name} refused the API key, check it in Settings", name = name),
        413 => tr!("the mail is too long for {name}", name = name),
        429 | 529 => tr!("{name} is busy, try again in a moment", name = name),
        456 => tr!("the {name} quota is used up", name = name),
        _ => {
            // LibreTranslate says why in {"error": ...}
            let why = serde_json::from_slice::<Value>(body)
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(short))
                .or_else(|| v_message(body));
            match why {
                Some(w) => tr!("{name} said {code}: {text}", name = name, code = code, text = w),
                None => tr!("{name} said {code}", name = name, code = code),
            }
        }
    }
}

/// DeepL says why in {"message": ...}
fn v_message(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(body)
        .ok()?
        .get("message")
        .and_then(Value::as_str)
        .map(short)
}

/// Send it and read the answer (capped).
pub(crate) async fn translate(
    s: Service,
    text: String,
    target: String,
) -> Result<Translated, String> {
    let req = build(&s, &text, &target)?;
    let name = s.name();
    // http is only allowed for a server on this computer, libre_url checked that
    let https_only = !matches!(&s, Service::Libre { url, .. } if url.scheme() == "http");
    let client = netproxy::apply(reqwest::Client::builder())
        .timeout(WAIT)
        .https_only(https_only)
        // the key must not follow a redirect to some other place
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| tr!("the translation could not start").to_owned())?;
    let mut call = client
        .post(&req.url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(req.body);
    if let Some(a) = req.auth {
        call = call.header(reqwest::header::AUTHORIZATION, a);
    }
    let mut resp = call.send().await.map_err(|e| {
        if e.is_timeout() {
            tr!("{name} did not answer in time", name = name)
        } else {
            tr!("could not reach {name}", name = name)
        }
    })?;
    let code = resp.status().as_u16();
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| tr!("the answer of {name} broke off", name = name))?
    {
        if out.len() + chunk.len() > MAX_REPLY {
            return Err(tr!("the answer of {name} is too big", name = name));
        }
        out.extend_from_slice(&chunk);
    }
    if !(200..300).contains(&code) {
        return Err(status_text(name, code, &out));
    }
    match s {
        Service::Deepl { .. } => parse_deepl(&out),
        Service::Libre { .. } => parse_libre(&out),
    }
}

#[cfg(test)]
#[path = "translate_api_tests.rs"]
mod tests;
