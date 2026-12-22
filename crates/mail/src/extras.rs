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
use crate::calendar::{Event, PREFER_UTC, Proposal, event_of_mail, parse_event, proposal_of_mail};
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
    /// what the server checked and where the mail came from, for "Verify sender"
    pub sender_info: SenderInfo,
    /// the mail comes from a mailing list that can be left (List-Unsubscribe)
    pub unsubscribe: Option<crate::unsubscribe::Unsubscribe>,
    /// the sender asks a read receipt
    pub receipt: Option<crate::receipt::ReceiptAsk>,
    /// Message-ID of the mail, for the receipt
    pub message_id: Option<String>,
    /// outlook reactions on the mail (work accounts only), None when there are none
    pub reactions: Option<crate::reactions::Reactions>,
    /// a answer mail to a meeting of the user, with a new time the attendee proposed
    pub proposal: Option<Proposal>,
    /// not everything is known (lookup failed, or an invite not in the calendar yet):
    /// look again when the mail is opened again
    pub ask_again: bool,
}

/// The details behind the sender check, shown when the user looks at a sender.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SenderInfo {
    pub auth: outlook_core::sender_auth::Details,
    /// address the bounces go to (Return-Path), the envelope sender
    pub return_path: Option<String>,
    /// first Reply-To address, answers go there in stead of the From
    pub reply_to: Option<String>,
}

/// The address out of `Name <a@b>` or a bare `a@b`, the first one of a list. A `<` in
/// a quoted name does not count: `"a <good@x>" <evil@y>` is evil@y
fn one_address(raw: &str) -> Option<String> {
    let (mut quoted, mut escaped) = (false, false);
    let (mut open, mut bracket, mut end) = (None, None, raw.len());
    for (i, c) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '<' if !quoted => open = Some(i),
            '>' if !quoted => bracket = open.take().map(|a| (a + 1, i)).or(bracket),
            ',' if !quoted && open.is_none() => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let inner = match bracket {
        Some((a, b)) => &raw[a..b],
        None => &raw[..end],
    };
    let addr = inner.trim();
    // only plain ascii on the screen: no hidden or right-to-left chars in a address
    let ok = addr.len() <= 200
        && addr.contains('@')
        && addr.chars().all(|c| c.is_ascii_graphic());
    ok.then(|| addr.to_ascii_lowercase())
}

/// The details out of the headers, from the topmost Authentication-Results (the own server).
pub fn sender_info(headers: &[(String, String)]) -> SenderInfo {
    let first = |name: &str| {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    SenderInfo {
        auth: first("Authentication-Results")
            .map(outlook_core::sender_auth::details)
            .unwrap_or_default(),
        return_path: first("Return-Path").and_then(one_address),
        reply_to: first("Reply-To").and_then(one_address),
    }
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
    let mut x = extras_of(&v);
    if x.event.is_none() && is_invite(&v) {
        x.event = meeting_in_mail(api, message_id).await;
        x.ask_again = true;
    }
    // a answer to a own meeting can carry a new time, that field is only on the whole mail
    if is_invite(&v) && x.event.as_ref().is_some_and(|e| is_answer_of_attendee(&v, e)) {
        match whole_mail(api, message_id).await {
            Some(m) => x.proposal = proposal_of_mail(&m),
            // not cached as "no proposal", the next open asks again
            None => x.ask_again = true,
        }
    }
    Ok(x)
}

/// A meeting mail about a own meeting that a attendee sent: a answer. The invite or
/// cancel that the organizer sent self (in sent items, also from a alias or by a
/// delegate) costs no extra request, that sender is no attendee.
fn is_answer_of_attendee(v: &Value, e: &Event) -> bool {
    let from = field(v, "From")
        .and_then(|f| field(f, "EmailAddress"))
        .and_then(|a| field(a, "Address"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    e.is_organizer
        && !e.is_cancelled
        && !from.is_empty()
        && !from.eq_ignore_ascii_case(&e.organizer_address)
        && e.attendees.iter().any(|a| a.address.eq_ignore_ascii_case(from))
}

async fn whole_mail(api: &impl MailApi, message_id: &str) -> Option<Value> {
    let ask = session::FetchRequest {
        prefer: Some(PREFER_UTC.into()),
        ..req(Method::Get, message_path(message_id), None)
    };
    match api.request(ask).await {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("meeting answer not read whole: {e:#}");
            None
        }
    }
}

fn is_invite(v: &Value) -> bool {
    field(v, "@odata.type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.contains("EventMessage"))
}

/// The times out of the invite mail itself. The whole mail is asked: these fields are only
/// on an invite, naming them in a select is refused.
async fn meeting_in_mail(api: &impl MailApi, message_id: &str) -> Option<Event> {
    let ask = session::FetchRequest {
        prefer: Some(PREFER_UTC.into()),
        ..req(Method::Get, message_path(message_id), None)
    };
    match api.request(ask).await {
        Ok(Some(v)) => {
            let found = event_of_mail(&v);
            tracing::info!("invite without calendar item, time in the mail: {}", found.is_some());
            found
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("invite without calendar item, mail not read: {e:#}");
            None
        }
    }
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
        sender_info: sender_info(&headers),
        unsubscribe: first("List-Unsubscribe")
            .and_then(|l| crate::unsubscribe::parse(l, first("List-Unsubscribe-Post"))),
        receipt: crate::receipt::receipt_request(&headers, from, flag),
        message_id: field(v, "InternetMessageId")
            .and_then(Value::as_str)
            .and_then(clean_id),
        reactions: (!crate::reactions::disallowed(&headers))
            .then(|| crate::reactions::reactions_of(v))
            .flatten(),
        proposal: None,
        ask_again: false,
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
    fn sender_info_from_the_headers() {
        let h = |n: &str, v: &str| (n.to_string(), v.to_string());
        let i = sender_info(&[
            h("Return-Path", "<Bounce@Send.example.com>"),
            h("Reply-To", "\"Help, desk\" <help@example.com>, other@x.com"),
            h("Authentication-Results", "spf=fail smtp.mailfrom=send.example.com"),
            h("Authentication-Results", "spf=pass smtp.mailfrom=fake.example"),
        ]);
        assert_eq!(i.return_path.as_deref(), Some("bounce@send.example.com"));
        assert_eq!(i.auth.mailed_by.as_deref(), Some("send.example.com"));
        assert_eq!(i.auth.checks[0].1, "fail");
        assert_eq!(sender_info(&[h("Reply-To", "no address")]).reply_to, None);
        let fake = sender_info(&[h("Reply-To", "\"a <good@x.com>\" <evil@y.com>")]);
        assert_eq!(fake.reply_to.as_deref(), Some("evil@y.com"));
        let hidden = sender_info(&[h("Return-Path", "<a@x\u{202e}y.com>")]);
        assert_eq!(hidden.return_path, None);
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
    fn invite_without_calendar_item_still_has_a_time() {
        let mail = |zone: &str| {
            json!({"@odata.type": "#Microsoft.OutlookServices.EventMessage", "Id": "m1",
            "Subject": "Overleg", "MeetingMessageType": "MeetingRequest",
            "From": {"EmailAddress": {"Name": "Eva", "Address": "eva@x.example"}},
            "Location": {"DisplayName": "Room 4"},
            "StartDateTime": {"DateTime": "2026-12-01T09:00:00.0000000", "TimeZone": zone},
            "EndDateTime": {"DateTime": "2026-12-01T10:00:00.0000000", "TimeZone": zone}})
        };
        let ask = |v: Value| {
            let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(v))]);
            let x = block_on(mail_extras(&api, "m1", false)).unwrap();
            (x, api.paths().len())
        };
        let (x, calls) = ask(mail("UTC"));
        let e = x.event.unwrap();
        assert!(x.ask_again && e.id.is_empty() && !e.is_cancelled);
        assert_eq!((e.end - e.start, calls), (3600, 2));
        assert_eq!((e.organizer.as_str(), e.location.as_str()), ("Eva", "Room 4"));
        // a wrong hour is worse than none
        assert!(ask(mail("W. Europe Standard Time")).0.event.is_none());
        let mut off = mail("UTC");
        off["MeetingMessageType"] = json!("MeetingCancelled");
        assert!(ask(off).0.event.unwrap().is_cancelled);
        // an ordinary mail costs one request
        let (x, calls) = ask(json!({"Id": "m1"}));
        assert!(x.event.is_none() && !x.ask_again && calls == 1);
    }

    #[test]
    fn a_answer_to_a_own_meeting_brings_the_proposed_time() {
        let mail = |from: &str| {
            json!({"@odata.type": "#Microsoft.OutlookServices.EventMessage", "Id": "m1",
            "From": {"EmailAddress": {"Address": from}},
            "Event": {"Id": "e1", "IsOrganizer": true,
                "Organizer": {"EmailAddress": {"Name": "Me", "Address": "me@x.example"}},
                "Attendees": [{"EmailAddress": {"Name": "Eva", "Address": "eva@x.example"}}],
                "Start": {"DateTime": "2026-12-23T10:00:00"}, "End": {"DateTime": "2026-12-23T10:30:00"}},
            "ProposedNewTime": {"Start": {"DateTime": "2026-12-23T11:00:00", "TimeZone": "UTC"},
                "End": {"DateTime": "2026-12-23T11:30:00", "TimeZone": "UTC"}}})
        };
        let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(mail("eva@x.example")))]);
        let x = block_on(mail_extras(&api, "m1", false)).unwrap();
        assert_eq!(x.proposal.map(|p| p.end - p.start), Some(1800));
        assert_eq!(api.paths().len(), 2);
        // the invite the organizer sent self costs no second request
        let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(mail("ME@x.example")))]);
        let x = block_on(mail_extras(&api, "m1", false)).unwrap();
        assert!(x.proposal.is_none());
        assert_eq!(api.paths().len(), 1);
        // sent from a alias of the organizer or by a delegate: no attendee, no proposal
        let api = Routes::new(vec![("/api/beta/me/messages/m1", Ok(mail("alias@x.example")))]);
        let x = block_on(mail_extras(&api, "m1", false)).unwrap();
        assert!(x.proposal.is_none());
        assert_eq!(api.paths().len(), 1);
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
