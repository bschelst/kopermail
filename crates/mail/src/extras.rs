// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the reader wants next to the body, in one small request: the meeting of an
//! invite mail, and the sender check of the receiving server (Authentication-Results).

use anyhow::{Result, bail};
use serde_json::Value;
use session::Method;

use crate::actions::{message_path, req};
use crate::api::MailApi;
use crate::calendar::{Event, parse_event};
use crate::parse::field;
use outlook_core::sender_auth::Verdict;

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
    /// the mail comes from a mailing list that can be left (List-Unsubscribe)
    pub unsubscribe: Option<crate::unsubscribe::Unsubscribe>,
    /// the sender asks a read receipt
    pub receipt: Option<crate::receipt::ReceiptAsk>,
    /// Message-ID of the mail, for the receipt
    pub message_id: Option<String>,
    /// outlook reactions on the mail (work accounts only), None when there are none
    pub reactions: Option<crate::reactions::Reactions>,
}

/// a server that refused the reactions in the extras gets them no more (this run)
static REACTIONS_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Read the check from the topmost Authentication-Results, the one of our own server.
/// Lower ones can come from anywhere, so only the first counts.
pub fn sender_check(headers: &[(String, String)]) -> SenderCheck {
    let Some(value) = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("Authentication-Results"))
    else {
        return SenderCheck::Unknown;
    };
    match outlook_core::sender_auth::verdict(&value.1) {
        Verdict::Unknown => SenderCheck::Unknown,
        Verdict::Passed => SenderCheck::Passed,
        Verdict::Failed(reason) => SenderCheck::Failed { reason },
    }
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

fn extras_path(message_id: &str, reactions: bool) -> String {
    let more = if reactions {
        format!(",{}", crate::reactions::all_props_expand())
    } else {
        String::new()
    };
    format!(
        "{}?$select=Id,InternetMessageId,InternetMessageHeaders,IsReadReceiptRequested,From&$expand=Microsoft.OutlookServices.EventMessage/Event{more}",
        message_path(message_id)
    )
}

/// The meeting and the sender check of one mail. `reactions`: ask the outlook
/// reactions too in the same request (only for a work account).
pub async fn mail_extras(
    api: &impl MailApi,
    message_id: &str,
    reactions: bool,
) -> Result<MailExtras> {
    use std::sync::atomic::Ordering::Relaxed;
    if message_id.is_empty() {
        bail!("no mail");
    }
    let reactions = reactions && !REACTIONS_OFF.load(Relaxed);
    let asked = api
        .request(req(Method::Get, extras_path(message_id, reactions), None))
        .await;
    let v = match asked {
        // the invite and the sender check must not break on the reactions: once more without
        Err(e) if reactions && crate::api::http_status(&e) == Some(400) => {
            let v = api
                .request(req(Method::Get, extras_path(message_id, false), None))
                .await?;
            tracing::info!("the server gives no reactions with the extras, asked without them");
            REACTIONS_OFF.store(true, Relaxed);
            v
        }
        other => other?,
    };
    let Some(v) = v else {
        return Ok(MailExtras::default());
    };
    Ok(extras_of(&v))
}

/// The extras out of the answer for one mail.
fn extras_of(v: &Value) -> MailExtras {
    let headers = headers_of(v);
    let first = |name: &str| {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    let from = field(v, "From")
        .and_then(|f| field(f, "EmailAddress"))
        .and_then(|e| field(e, "Address"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let flag = field(v, "IsReadReceiptRequested")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    MailExtras {
        event: field(v, "Event").and_then(|e| parse_event(e, None)),
        sender: sender_check(&headers),
        unsubscribe: first("List-Unsubscribe")
            .and_then(|l| crate::unsubscribe::parse(l, first("List-Unsubscribe-Post"))),
        receipt: crate::receipt::receipt_request(&headers, from, flag),
        message_id: field(v, "InternetMessageId")
            .and_then(Value::as_str)
            .and_then(clean_id),
        reactions: (!crate::reactions::disallowed(&headers))
            .then(|| crate::reactions::reactions_of(v))
            .flatten(),
    }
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
        let x = block_on(mail_extras(&api, "m1", false)).unwrap();
        assert_eq!(x.event.map(|e| e.id), Some("e1".into()));
        assert!(matches!(x.sender, SenderCheck::Failed { .. }));
        assert!(api.paths()[0].contains("EventMessage/Event"));
        let api = Routes::new(vec![("/api/beta/me/messages/m2", Ok(json!({"Id": "m2"})))]);
        assert_eq!(
            block_on(mail_extras(&api, "m2", false)).unwrap(),
            MailExtras::default()
        );
        assert!(block_on(mail_extras(&api, "", false)).is_err());
    }

    #[test]
    fn reactions_come_with_the_extras() {
        use crate::reactions::{COUNT_PROP, OWNER_PROP, ReactionKind};
        let v = json!({"Id": "m1", "SingleValueExtendedProperties": [
            {"PropertyId": COUNT_PROP, "Value": "2"},
            {"PropertyId": OWNER_PROP, "Value": "like"}]});
        let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(v.clone()))]);
        let x = block_on(mail_extras(&api, "m1", true)).unwrap();
        let r = x.reactions.unwrap();
        assert_eq!((r.total, r.mine), (2, Some(ReactionKind::Like)));
        assert!(api.paths()[0].contains("ReactionsCount"));
        // one request, not two
        assert_eq!(api.paths().len(), 1);
        // turned off by the sender
        let mut off = v;
        off["InternetMessageHeaders"] = json!([{"Name": "X-MS-Reactions", "Value": "disallow"}]);
        assert!(extras_of(&off).reactions.is_none());
    }

    #[test]
    fn list_and_receipt_from_the_headers() {
        let v = json!({"Id": "m1", "InternetMessageId": "<n1@news.example>",
            "From": {"EmailAddress": {"Address": "news@news.example"}},
            "InternetMessageHeaders": [
                {"Name": "List-Unsubscribe", "Value": "<https://news.example/u?x=1>"},
                {"Name": "List-Unsubscribe-Post", "Value": "List-Unsubscribe=One-Click"},
                {"Name": "Disposition-Notification-To", "Value": "<news@news.example>"}
            ]});
        let x = extras_of(&v);
        assert!(x.unsubscribe.is_some_and(|u| u.one_click));
        assert!(x.receipt.is_some_and(|r| r.matches_sender));
        assert_eq!(x.message_id.as_deref(), Some("<n1@news.example>"));
        // the flag of the server alone, mail without headers
        let x = extras_of(&json!({"IsReadReceiptRequested": true,
            "From": {"EmailAddress": {"Address": "a@x.example"}}}));
        assert_eq!(x.receipt.map(|r| r.to), Some("a@x.example".into()));
        assert!(x.unsubscribe.is_none());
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
