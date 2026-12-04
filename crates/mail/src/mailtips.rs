// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Out-of-office of a recipient, from the getMailTips action. Outlook shows this as the
//! "Automatic reply" mailtip next to a name; we use it on the sender card. Work accounts
//! only, the signed-in user already has the Mail.Read the action asks for.
//!
//! The request and the field names follow Graph's getMailTips over the Outlook REST api
//! (PascalCase, like the other calls here). The shape still has to be checked against a
//! real answer on a live mailbox before it is shown, it comes from the docs not a capture.

use anyhow::Result;
use serde_json::{Value, json};

use crate::actions::req;
use crate::api::MailApi;
use crate::sync::API;

/// The out-of-office of one recipient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfOffice {
    /// the reply text the recipient set
    pub message: String,
    /// when it is scheduled to end, unix seconds; None for an always-on reply or unknown
    pub until: Option<i64>,
}

/// getMailTips takes many recipients at once, but keep it sane.
const MAX_ADDRESSES: usize = 100;

/// Ask the out-of-office (automatic reply) of each address. The answer pairs every address
/// the server returned with its out-of-office, None when the recipient set none.
pub async fn out_of_office(
    api: &impl MailApi,
    addresses: &[String],
) -> Result<Vec<(String, Option<OutOfOffice>)>> {
    let addresses: Vec<&String> = addresses.iter().take(MAX_ADDRESSES).collect();
    if addresses.is_empty() {
        return Ok(Vec::new());
    }
    let body = json!({
        "EmailAddresses": addresses,
        "MailTipsOptions": "AutomaticReplies",
    });
    let answer = api
        .request(req(
            session::Method::Post,
            format!("{API}/getMailTips"),
            Some(body),
        ))
        .await?
        .unwrap_or(Value::Null);
    Ok(parse(&answer))
}

/// The out-of-office per address out of a getMailTips answer.
fn parse(v: &Value) -> Vec<(String, Option<OutOfOffice>)> {
    let Some(list) = v.get("value").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|tip| {
            let address = tip
                .get("EmailAddress")
                .and_then(|e| e.get("Address"))
                .and_then(Value::as_str)?
                .to_owned();
            Some((address, out_of_office_of(tip)))
        })
        .collect()
}

fn out_of_office_of(tip: &Value) -> Option<OutOfOffice> {
    let auto = tip.get("AutomaticReplies")?;
    let message = auto
        .get("Message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if message.is_empty() {
        return None;
    }
    Some(OutOfOffice {
        message: message.to_owned(),
        until: auto
            .get("ScheduledEndTime")
            .and_then(|t| t.get("DateTime"))
            .and_then(Value::as_str)
            .and_then(parse_time),
    })
}

/// A `2026-12-08T17:00:00.000...` date-time to unix seconds; the fraction and zone are
/// dropped, the server gives utc here.
fn parse_time(dt: &str) -> Option<i64> {
    let trimmed = dt.split('.').next().unwrap_or(dt);
    chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Value {
        json!({
            "value": [
                {
                    "EmailAddress": { "Address": "oof@x.com", "Name": "Out" },
                    "AutomaticReplies": {
                        "Message": "  Hello, I am out of office until Monday.  ",
                        "ScheduledEndTime": { "DateTime": "2026-12-08T17:00:00.0000000", "TimeZone": "UTC" }
                    }
                },
                {
                    "EmailAddress": { "Address": "here@x.com", "Name": "Here" },
                    "AutomaticReplies": { "Message": "" }
                },
                { "EmailAddress": { "Address": "none@x.com" } }
            ]
        })
    }

    #[test]
    fn reads_out_of_office_and_trims() {
        let got = parse(&answer());
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].0, "oof@x.com");
        let oof = got[0].1.as_ref().unwrap();
        assert_eq!(oof.message, "Hello, I am out of office until Monday.");
        let want = chrono::NaiveDate::from_ymd_opt(2026, 12, 8)
            .unwrap()
            .and_hms_opt(17, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        assert_eq!(oof.until, Some(want));
        // an empty message means no out-of-office
        assert_eq!(got[1].1, None);
        // no AutomaticReplies at all means none
        assert_eq!(got[2].1, None);
    }

    #[test]
    fn empty_answer_is_empty() {
        assert!(parse(&Value::Null).is_empty());
        assert!(parse(&json!({ "value": [] })).is_empty());
    }
}
