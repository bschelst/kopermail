// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mails send with Microsoft Purview Message Encryption. The rest api gives only a
//! wrapper with a "Read the message" button, the mail itself is encrypted. Exchange
//! opens it for the receiver in the web app, so it is asked there (owa GetItem).
//! That request runs in the page of the session browser, also when that browser is
//! on a other machine behind kopermail-gateway: the same way as the rest api.
//!
//! The answer is not kept in the cache: the sender wanted it encrypted, it stays only
//! in memory while the mail is open.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::api::MailApi;
use crate::owa;

/// a wrapper is small, a bigger mail is no wrapper (and is not searched through)
const MAX_WRAPPER: usize = 512 * 1024;
/// the longest decrypted mail taken, the same order as a normal body
const MAX_BODY: usize = 4 * 1024 * 1024;

/// The mail is the wrapper of a encrypted mail: its button goes to owa with
/// `viewmodel=ReadMessageItem` and the InternetMessageID. That link is the same in
/// every language, the text around it is not.
pub fn is_wrapper(html: &str) -> bool {
    if html.len() > MAX_WRAPPER {
        return false;
    }
    let low = html.to_ascii_lowercase();
    low.contains("viewmodel=readmessageitem") && low.contains("internetmessageid=")
}

/// The body forms asked, in this order. Exchange decrypts only for a client that says
/// it can handle rights, plain Body gave the wrapper again. Which form gives the mail
/// differs, so the next is tried when one gives the wrapper or a error
const BODY_FIELDS: [&str; 3] = ["Body", "NormalizedBody", "UniqueBody"];

/// The GetItem request for one body form of one mail, as html, with the rights state.
fn get_item(rest_id: &str, field: &str) -> Value {
    let prop = |f: &str| json!({ "__type": "PropertyUri:#Exchange", "FieldURI": f });
    owa::envelope(
        "GetItem",
        json!({
            "__type": "GetItemRequest:#Exchange",
            "ItemShape": {
                "__type": "ItemResponseShape:#Exchange",
                "BaseShape": "IdOnly",
                "BodyType": "HTML",
                "ClientSupportsIrm": true,
                "AdditionalProperties": [prop(field), prop("RightsManagementLicenseData")],
            },
            "ItemIds": [owa::item_id(rest_id)],
        }),
    )
}

/// The decryption state exchange gives (a number), for the log only.
fn decryption_status(resp: &Value) -> Option<i64> {
    let item = resp.get("Items")?.as_array()?.first()?;
    item.get("RightsManagementLicenseData")?.get("RightsManagedMessageDecryptionStatus")?.as_i64()
}

/// The body field out of the first response message: (html or text, is html).
fn body_of(resp: &Value, field: &str) -> Option<(String, bool)> {
    let item = resp.get("Items")?.as_array()?.first()?;
    let body = item.get(field)?;
    let value = body.get("Value")?.as_str()?;
    if value.trim().is_empty() {
        return None;
    }
    let is_html = body
        .get("BodyType")
        .and_then(Value::as_str)
        .is_none_or(|t| t.eq_ignore_ascii_case("html"));
    let mut cut = value.len().min(MAX_BODY);
    while !value.is_char_boundary(cut) {
        cut -= 1;
    }
    Some((value[..cut].to_owned(), is_html))
}

/// The opened mail: its html (or text) when exchange gave more then the wrapper again.
pub async fn open(api: &impl MailApi, rest_id: &str) -> Result<(String, bool)> {
    if rest_id.is_empty() {
        bail!("no mail");
    }
    // the first fault is kept, it says the most. owa_calls logs the status itself
    let mut first: Option<anyhow::Error> = None;
    for field in BODY_FIELDS {
        let fault = match crate::owa_calls::call(api, "GetItem", get_item(rest_id, field)).await {
            Ok(resp) => {
                // only the field name and the state number, never the text
                tracing::info!("protected mail: {field}, decryption status {:?}", decryption_status(&resp));
                match body_of(&resp, field) {
                    Some((body, _)) if is_wrapper(&body) => anyhow::anyhow!("the server gave the protected wrapper again"),
                    Some(found) => return Ok(found),
                    None => anyhow::anyhow!("the server gave no {field} for the protected mail"),
                }
            }
            Err(e) => e.context(format!("asking {field}")),
        };
        first.get_or_insert(fault);
    }
    Err(first.unwrap_or_else(|| anyhow::anyhow!("the server gave no text for the protected mail")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wrapper_is_known_by_its_link() {
        let w = r#"<a href="https://outlook.office365.com/owa/?viewmodel=ReadMessageItem&amp;InternetMessageID=%3cA%40B%3e">Lees het bericht</a>"#;
        assert!(is_wrapper(w));
        assert!(!is_wrapper("<p>Hello, see https://outlook.office365.com/owa/</p>"));
        assert!(!is_wrapper(&"x".repeat(MAX_WRAPPER + 1)));
    }

    #[test]
    fn the_request_and_the_answer() {
        let r = get_item("AA-b_c", "NormalizedBody");
        assert_eq!(r["__type"], "GetItemJsonRequest:#Exchange");
        assert_eq!(r["Body"]["ItemIds"][0]["Id"], "AA/b+c");
        assert_eq!(r["Body"]["ItemShape"]["ClientSupportsIrm"], true);
        assert_eq!(r["Body"]["ItemShape"]["AdditionalProperties"][0]["FieldURI"], "NormalizedBody");
        let normal = json!({"Items": [{"NormalizedBody": {"BodyType": "HTML", "Value": "<p>x</p>"},
            "RightsManagementLicenseData": {"RightsManagedMessageDecryptionStatus": 0}}]});
        assert_eq!(body_of(&normal, "NormalizedBody"), Some(("<p>x</p>".into(), true)));
        assert_eq!(body_of(&normal, "Body"), None);
        assert_eq!(decryption_status(&normal), Some(0));
        let resp = json!({"Items": [{"Body": {"BodyType": "HTML", "Value": "<p>secret</p>"}}]});
        assert_eq!(body_of(&resp, "Body"), Some(("<p>secret</p>".into(), true)));
        let text = json!({"Items": [{"Body": {"BodyType": "Text", "Value": "plain"}}]});
        assert_eq!(body_of(&text, "Body"), Some(("plain".into(), false)));
        assert_eq!(body_of(&json!({"Items": [{"Body": {"Value": " "}}]}), "Body"), None);
        assert_eq!(body_of(&json!({}), "Body"), None);
    }
}
