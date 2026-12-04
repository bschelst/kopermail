//! What the reader wants next to the body, in one small request: the meeting of an
//! invite mail, and the sender check of the receiving server (Authentication-Results).

use anyhow::{Result, bail};
use serde_json::Value;
use session::Method;

use crate::actions::{message_path, req};
use crate::api::MailApi;
use crate::calendar::{Event, parse_event};
use crate::parse::field;

/// longest reason text kept, a header is sender controlled in parts
const MAX_REASON: usize = 120;

/// The sender check as the receiving mail server wrote it down.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SenderCheck {
    /// no check found (mail inside the organisation often has none)
    #[default]
    Unknown,
    Passed,
    /// the server could not verify the sender: spoofing is possible
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MailExtras {
    /// the meeting this mail invites to (or cancels), None for an ordinary mail
    pub event: Option<Event>,
    pub sender: SenderCheck,
}

/// Value of `name=` in an Authentication-Results header, lowercase.
fn method_result<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header
        .split(|c: char| c == ';' || c.is_whitespace())
        .filter_map(|part| part.split_once('='))
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
}

/// Read the check from the topmost Authentication-Results, the one of our own server.
/// Lower ones can come from anywhere, so only the first counts.
pub fn sender_check(headers: &[(String, String)]) -> SenderCheck {
    let Some(value) = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("Authentication-Results"))
        .map(|(_, v)| v.to_ascii_lowercase())
    else {
        return SenderCheck::Unknown;
    };
    let result = |m| method_result(&value, m);
    let failed = |v: Option<&str>| matches!(v, Some("fail" | "softfail" | "permerror"));
    let (compauth, dmarc) = (result("compauth"), result("dmarc"));
    if failed(compauth) || (compauth.is_none() && failed(dmarc)) {
        let reason = ["spf", "dkim", "dmarc"]
            .iter()
            .filter_map(|m| result(m).map(|r| format!("{m} {r}")))
            .collect::<Vec<_>>()
            .join(", ");
        let reason: String = reason
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_REASON)
            .collect();
        return SenderCheck::Failed { reason };
    }
    if matches!(compauth, Some("pass" | "softpass"))
        || matches!(dmarc, Some("pass" | "bestguesspass"))
    {
        return SenderCheck::Passed;
    }
    SenderCheck::Unknown
}

fn headers_of(v: &Value) -> Vec<(String, String)> {
    field(v, "InternetMessageHeaders")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(500)
                .filter_map(|h| {
                    let name = field(h, "Name")?.as_str()?;
                    let value = field(h, "Value")?.as_str()?;
                    Some((name.to_owned(), value.chars().take(4000).collect()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The meeting and the sender check of one mail.
pub async fn mail_extras(api: &impl MailApi, message_id: &str) -> Result<MailExtras> {
    if message_id.is_empty() {
        bail!("no mail");
    }
    let path = format!(
        "{}?$select=Id,InternetMessageHeaders&$expand=Microsoft.OutlookServices.EventMessage/Event",
        message_path(message_id)
    );
    let v = api.request(req(Method::Get, path, None)).await?;
    let Some(v) = v else {
        return Ok(MailExtras::default());
    };
    Ok(MailExtras {
        event: field(&v, "Event").and_then(|e| parse_event(e, None)),
        sender: sender_check(&headers_of(&v)),
    })
}

/// A message id like `<x@y>`: one line, no spaces, within reason.
fn clean_id(raw: &str) -> Option<String> {
    let t = raw.trim();
    let ok = t.len() > 2
        && t.len() < 1000
        && t.starts_with('<')
        && t.ends_with('>')
        && !t.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| t.to_owned())
}

/// In-Reply-To and References for an answer on this mail, so it stays in the
/// thread (for a mail sent as whole MIME, like PGP). None when the server has no id.
pub async fn thread_headers(api: &impl MailApi, original_id: &str) -> Result<Option<String>> {
    if original_id.is_empty() {
        return Ok(None);
    }
    let path = format!(
        "{}?$select=Id,InternetMessageId,InternetMessageHeaders",
        message_path(original_id)
    );
    let Some(v) = api.request(req(Method::Get, path, None)).await? else {
        return Ok(None);
    };
    Ok(thread_lines(&v))
}

fn thread_lines(v: &Value) -> Option<String> {
    let id = field(v, "InternetMessageId")
        .and_then(Value::as_str)
        .and_then(clean_id)?;
    let old: Vec<String> = headers_of(v)
        .into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("References"))
        .map(|(_, r)| r.split_whitespace().filter_map(clean_id).collect())
        .unwrap_or_default();
    // the last ones are enough, a long thread does not make a huge header
    let mut refs: Vec<String> = old.into_iter().rev().take(20).collect();
    refs.reverse();
    refs.push(id.clone());
    Some(format!(
        "In-Reply-To: {id}\r\nReferences: {}\r\n",
        refs.join("\r\n ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;
    use serde_json::json;

    fn ar(v: &str) -> Vec<(String, String)> {
        vec![("Authentication-Results".into(), v.into())]
    }

    #[test]
    fn spoofed_sender_is_seen() {
        let bad = ar(
            "spf=fail (sender IP is 1.2.3.4) smtp.mailfrom=x.com; dkim=none; \
                      dmarc=fail action=quarantine header.from=bank.com;compauth=fail reason=000",
        );
        assert_eq!(
            sender_check(&bad),
            SenderCheck::Failed {
                reason: "spf fail, dkim none, dmarc fail".into()
            }
        );
        let good = ar("spf=pass; dkim=pass; dmarc=pass action=none; compauth=pass reason=100");
        assert_eq!(sender_check(&good), SenderCheck::Passed);
        assert_eq!(sender_check(&[]), SenderCheck::Unknown);
        // a second header lower down (from the sender) does not count
        let mut two = good.clone();
        two.extend(ar("compauth=fail"));
        assert_eq!(sender_check(&two), SenderCheck::Passed);
        // dmarc alone when there is no compauth
        assert!(matches!(
            sender_check(&ar("dmarc=fail")),
            SenderCheck::Failed { .. }
        ));
    }

    #[test]
    fn one_request_gives_meeting_and_check() {
        let v = json!({"Id": "m1",
        "InternetMessageHeaders": [{"Name": "Authentication-Results", "Value": "compauth=fail"}],
        "Event": {
            "Id": "e1", "Subject": "Overleg",
            "Start": {"DateTime": "2026-12-01T09:00:00", "TimeZone": "UTC"},
            "End": {"DateTime": "2026-12-01T10:00:00", "TimeZone": "UTC"}
        }});
        let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(v))]);
        let x = block_on(mail_extras(&api, "m1")).unwrap();
        assert_eq!(x.event.map(|e| e.id), Some("e1".into()));
        assert!(matches!(x.sender, SenderCheck::Failed { .. }));
        assert!(api.paths()[0].contains("EventMessage/Event"));
        let api = Routes::new(vec![("/api/beta/me/messages/m2", Ok(json!({"Id": "m2"})))]);
        assert_eq!(
            block_on(mail_extras(&api, "m2")).unwrap(),
            MailExtras::default()
        );
        assert!(block_on(mail_extras(&api, "")).is_err());
    }

    #[test]
    fn thread_lines_from_the_original() {
        let v = json!({
            "InternetMessageId": "<b@x>",
            "InternetMessageHeaders": [{"Name": "References", "Value": "<a@x> bad\r\nX: y <c@x>"}]
        });
        assert_eq!(
            thread_lines(&v).as_deref(),
            Some("In-Reply-To: <b@x>\r\nReferences: <a@x>\r\n <c@x>\r\n <b@x>\r\n")
        );
        assert!(thread_lines(&json!({"InternetMessageId": "<a b>"})).is_none());
        assert!(thread_lines(&json!({})).is_none());
    }
}
