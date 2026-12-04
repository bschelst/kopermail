// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Did a mail go out already? After a send that broke on the way (a timeout, a 5xx) the
//! server may have sent it anyway. Each outbox mail carries a mark: a named property
//! on the server draft (exchange keeps it on the item when it moves to Sent Items) and
//! the same mark in the Message-ID (an imap account builds the mime itself). Before a
//! retry the app looks for that mark in the newest mails of Sent Items.

use anyhow::{Context, Result};
use serde_json::Value;

use crate::api::MailApi;
use crate::parse::field;
use crate::sync::API;

/// The named property with the mark. imapmail reads the same name (see its draft.rs).
pub const OUTBOX_MARK_PROP: &str =
    "String {6b1f8f3e-2c4a-4d8e-9a57-3f1c0e7d5b21} Name KopermailOutboxId";

/// only the newest few, a retry comes minutes after the send and not days
const LOOK_BACK: u32 = 25;

/// What the server has of one marked mail.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SentCheck {
    /// it is in Sent Items (or waits in the Outbox, a scheduled one): it went out
    pub sent: bool,
    /// drafts that carry the mark, left behind by the broken send
    pub drafts: Vec<String>,
}

/// A mark is a uuid made by the app, anything else is refused before it goes in a url.
pub fn valid_mark(mark: &str) -> bool {
    (16..=64).contains(&mark.len()) && mark.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The ids in a list answer that carry `mark`, by the property or in the Message-ID.
pub(crate) fn marked_ids(list: &Value, mark: &str) -> Vec<String> {
    let Some(items) = field(list, "value").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|m| {
            let by_prop = field(m, "SingleValueExtendedProperties")
                .and_then(Value::as_array)
                .is_some_and(|ps| {
                    ps.iter()
                        .any(|p| field(p, "Value").and_then(Value::as_str) == Some(mark))
                });
            let by_header = field(m, "InternetMessageId")
                .and_then(Value::as_str)
                .is_some_and(|i| i.contains(mark));
            by_prop || by_header
        })
        .filter_map(|m| field(m, "Id").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn list_path(folder: &str, order: &str) -> String {
    // the filter in the expand only gives our property back, not every one of the mail
    let prop = OUTBOX_MARK_PROP
        .replace(' ', "%20")
        .replace('{', "%7B")
        .replace('}', "%7D");
    format!(
        "{API}/mailfolders/{folder}/messages?$top={LOOK_BACK}&$select=Id,InternetMessageId&$orderby={order}%20desc&$expand=SingleValueExtendedProperties($filter=PropertyId%20eq%20'{prop}')"
    )
}

async fn marked_in(
    api: &impl MailApi,
    folder: &str,
    order: &str,
    mark: &str,
) -> Result<Vec<String>> {
    let v = api
        .get_json(&list_path(folder, order))
        .await
        .with_context(|| format!("{folder} could not be looked in"))?;
    Ok(marked_ids(&v, mark))
}

/// Look for the mark. An error means: not known, the caller must not send then.
pub async fn find_sent(api: &impl MailApi, mark: &str, scheduled: bool) -> Result<SentCheck> {
    anyhow::ensure!(valid_mark(mark), "not a outbox mark");
    let mut sent = !marked_in(api, "sentitems", "SentDateTime", mark)
        .await?
        .is_empty();
    // a scheduled mail waits in the Outbox of exchange until its time. An imap account
    // has no such folder and no scheduled send, a error there is no answer
    if !sent && scheduled {
        match marked_in(api, "outbox", "LastModifiedDateTime", mark).await {
            Ok(ids) => sent = !ids.is_empty(),
            Err(e) => tracing::debug!("outbox folder not looked in: {e:#}"),
        }
    }
    // Sent Items answered, so the connection works: a broken Drafts answer only means
    // a leftover draft can stay
    let drafts = match marked_in(api, "drafts", "LastModifiedDateTime", mark).await {
        Ok(ids) => ids,
        Err(e) => {
            tracing::debug!("drafts not looked in for the mark: {e:#}");
            Vec::new()
        }
    };
    Ok(SentCheck { sent, drafts })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use serde_json::json;

    const MARK: &str = "0f9a7c1e2b3d4e5f8a9b0c1d2e3f4a5b";

    #[test]
    fn finds_the_mark_by_property_or_message_id() {
        let list = json!({"value": [
            {"Id": "a", "InternetMessageId": "<x@y>"},
            {"Id": "b", "SingleValueExtendedProperties": [
                {"PropertyId": OUTBOX_MARK_PROP, "Value": MARK}
            ]},
            {"Id": "c", "InternetMessageId": format!("<{MARK}@example.com>")},
            {"Id": "d", "SingleValueExtendedProperties": [
                {"PropertyId": OUTBOX_MARK_PROP, "Value": "other"}
            ]},
        ]});
        assert_eq!(marked_ids(&list, MARK), ["b", "c"]);
        assert!(marked_ids(&json!({}), MARK).is_empty());
    }

    #[test]
    fn only_a_uuid_like_mark_goes_in_a_url() {
        assert!(valid_mark(MARK));
        assert!(valid_mark("6b1f8f3e-2c4a-4d8e-9a57-3f1c0e7d5b21"));
        assert!(!valid_mark("short"));
        assert!(!valid_mark("0f9a7c1e2b3d4e5f'or'1'eq'1aaaaaa"));
    }

    #[test]
    fn found_in_sent_with_a_leftover_draft() {
        let api = crate::testkit::Routes::new(vec![
            (
                "/api/beta/me/mailfolders/sentitems/",
                Ok(json!({"value": [{"Id": "s1", "InternetMessageId": format!("<{MARK}@x>")}]})),
            ),
            (
                "/api/beta/me/mailfolders/drafts/",
                Ok(
                    json!({"value": [{"Id": "d1", "SingleValueExtendedProperties": [{"PropertyId": "x", "Value": MARK}]}]}),
                ),
            ),
        ]);
        let c = block_on(find_sent(&api, MARK, false)).unwrap();
        assert_eq!(
            c,
            SentCheck {
                sent: true,
                drafts: vec!["d1".into()]
            }
        );
        let paths = api.paths();
        assert!(paths[0].contains("$top=25"), "{}", paths[0]);
        assert!(paths[0].contains("%7B6b1f8f3e"), "{}", paths[0]);
    }

    #[test]
    fn not_found_and_a_broken_check() {
        let api = crate::testkit::Routes::new(vec![
            (
                "/api/beta/me/mailfolders/sentitems/",
                Ok(json!({"value": []})),
            ),
            ("/api/beta/me/mailfolders/outbox/", Err(404)),
            ("/api/beta/me/mailfolders/drafts/", Ok(json!({"value": []}))),
        ]);
        // the outbox folder that is not there does not break a scheduled one
        assert_eq!(
            block_on(find_sent(&api, MARK, true)).unwrap(),
            SentCheck::default()
        );
        let down =
            crate::testkit::Routes::new(vec![("/api/beta/me/mailfolders/sentitems/", Err(503))]);
        assert!(block_on(find_sent(&down, MARK, false)).is_err());
        assert!(block_on(find_sent(&down, "bad mark'", false)).is_err());
    }
}
