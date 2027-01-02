// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of the translation call: request building and answer parsing.

use super::*;

fn body(r: &Req) -> Value {
    serde_json::from_slice(&r.body).unwrap()
}

#[test]
fn deepl_host_by_key() {
    assert_eq!(deepl_endpoint("abc-123:fx"), DEEPL_FREE);
    assert_eq!(deepl_endpoint("abc-123"), DEEPL_PRO);
}

#[test]
fn deepl_request() {
    let s = Service::Deepl {
        key: "k-1:fx".into(),
    };
    let r = build(&s, "Hallo", "en").unwrap();
    assert_eq!(r.url, DEEPL_FREE);
    assert_eq!(r.auth.as_deref(), Some("DeepL-Auth-Key k-1:fx"));
    assert_eq!(body(&r), json!({"text": ["Hallo"], "target_lang": "EN-GB"}));
    let r = build(&s, "x", "nl").unwrap();
    assert_eq!(body(&r)["target_lang"], "NL");
    for norwegian in ["no", "nb"] {
        assert_eq!(body(&build(&s, "x", norwegian).unwrap())["target_lang"], "NB");
    }
    // the key is not in the debug text
    assert!(!format!("{r:?} {s:?}").contains("k-1"));
    assert!(build(&Service::Deepl { key: " ".into() }, "x", "nl").is_err());
    assert!(build(&s, "  ", "nl").is_err());
    assert!(build(&s, "x", "Dutch").is_err());
}

#[test]
fn libre_request() {
    let url = libre_url("https://lt.example.com/sub/").unwrap();
    let s = Service::Libre {
        url: url.clone(),
        key: None,
    };
    for norwegian in ["no", "nb"] {
        assert_eq!(body(&build(&s, "x", norwegian).unwrap())["target"], "nb");
    }
    let r = build(&s, "Hello", "pt-br").unwrap();
    assert_eq!(r.url, "https://lt.example.com/sub/translate");
    assert!(r.auth.is_none());
    assert_eq!(
        body(&r),
        json!({"q": "Hello", "source": "auto", "target": "pt", "format": "text"})
    );
    let s = Service::Libre {
        url,
        key: Some("sec".into()),
    };
    let r = build(&s, "Hello", "nl").unwrap();
    assert_eq!(body(&r)["api_key"], "sec");
    assert!(!format!("{r:?} {s:?}").contains("sec"));
}

#[test]
fn libre_address_rules() {
    assert!(libre_url("https://lt.example.com").is_ok());
    assert!(libre_url("http://localhost:5000").is_ok());
    assert!(libre_url("http://127.0.0.1:5000/").is_ok());
    assert!(libre_url("http://[::1]:5000").is_ok());
    assert!(libre_url("http://lt.example.com").is_err());
    assert!(libre_url("http://localhost.evil.com").is_err());
    assert!(libre_url("ftp://lt.example.com").is_err());
    assert!(libre_url("https://user:pw@lt.example.com").is_err());
    assert!(libre_url("https://lt.example.com/?a=1").is_err());
    assert!(libre_url("not a url").is_err());
}

#[test]
fn deepl_answer() {
    let ok = br#"{"translations":[{"detected_source_language":"EN","text":"Hallo, wereld"}]}"#;
    assert_eq!(
        parse_deepl(ok).unwrap(),
        Translated {
            text: "Hallo, wereld".into(),
            from: Some("EN".into())
        }
    );
    assert!(parse_deepl(b"{}").is_err());
    assert!(parse_deepl(br#"{"translations":[]}"#).is_err());
    assert!(parse_deepl(br#"{"translations":[{"text":5}]}"#).is_err());
    assert!(parse_deepl(b"<html>").is_err());
}

#[test]
fn libre_answer() {
    let ok = br#"{"translatedText":"Hallo","detectedLanguage":{"confidence":90,"language":"en"}}"#;
    assert_eq!(
        parse_libre(ok).unwrap(),
        Translated {
            text: "Hallo".into(),
            from: Some("en".into())
        }
    );
    let e = parse_libre(br#"{"error":"Invalid API key"}"#).unwrap_err();
    assert!(e.contains("Invalid API key"));
    assert!(parse_libre(br#"{"translatedText":3}"#).is_err());
    assert!(parse_libre(b"[]").is_err());
}

#[test]
fn errors_are_plain() {
    assert!(status_text("DeepL", 403, b"").contains("API key"));
    assert!(status_text("DeepL", 456, b"").contains("quota"));
    assert_eq!(
        status_text("LibreTranslate", 400, br#"{"error":"nl is not supported"}"#),
        "LibreTranslate said 400: nl is not supported"
    );
    assert_eq!(status_text("DeepL", 500, b"oops"), "DeepL said 500");
}

#[test]
fn long_text_is_cut() {
    let (t, cut) = cap_text("short");
    assert_eq!((t, cut), ("short", false));
    let long = "a".repeat(MAX_CHARS + 10);
    let (t, cut) = cap_text(&long);
    assert!(cut && t.chars().count() == MAX_CHARS);
    // multi byte: the byte cap, on a char boundary
    let wide = "€".repeat(MAX_CHARS - 10);
    let (t, cut) = cap_text(&wide);
    assert!(cut && t.len() <= MAX_BYTES && t.len() > MAX_BYTES - 3);
    assert!(t.chars().all(|c| c == '€'));
}

#[test]
fn escaped_text_stays_under_the_deepl_limit() {
    // quotes and control chars grow in json, the request must still fit
    for unit in ["\"", "\\", "a\n", "\u{01}", "a\"\u{02}€"] {
        let big = unit.repeat(MAX_CHARS);
        let (t, _) = cap_text(&big);
        let s = Service::Deepl {
            key: "abc:fx".into(),
        };
        let r = build(&s, t, "nl").unwrap();
        assert!(r.body.len() < 128 * 1024, "{unit:?}: {}", r.body.len());
    }
    // plain text under the caps goes whole
    let ok = "a\"b\n".repeat(1000);
    assert_eq!(cap_text(&ok), (ok.as_str(), false));
}
