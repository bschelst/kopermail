// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! JSON from /api/beta into our types. Outlook REST answers PascalCase, Graph camelCase,
//! so every key is looked up case-insensitive. Missing or odd fields never panic.

use anyhow::{Context, Result};
use chrono::DateTime;
use outlook_core::{Folder, MessageSummary};
use serde_json::Value;

const MAX_SUBJECT: usize = 1000;
const MAX_PREVIEW: usize = 500;
const MAX_NAME: usize = 256;

pub(crate) fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

fn text(v: &Value, key: &str, max: usize) -> String {
    let s = field(v, key).and_then(Value::as_str).unwrap_or_default();
    decode_entities(s).chars().take(max).collect()
}

/// A name or address, always on one line: it is used in header lines too
fn person(v: &Value, key: &str) -> String {
    let one: String = text(v, key, MAX_NAME)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    one.trim().to_owned()
}

/// Server text for our types: no control characters, at most `max` chars.
pub(crate) fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A string field, cleaned. Missing or no string gives "".
pub(crate) fn clean_field(v: &Value, key: &str, max: usize) -> String {
    clean(
        field(v, key).and_then(Value::as_str).unwrap_or_default(),
        max,
    )
}

/// A list of strings, cleaned, empty ones dropped, at most `max_items`.
pub(crate) fn clean_list(v: &Value, key: &str, max: usize, max_items: usize) -> Vec<String> {
    field(v, key)
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(|s| clean(s, max))
                .filter(|s| !s.trim().is_empty())
                .take(max_items)
                .collect()
        })
        .unwrap_or_default()
}

/// BodyPreview comes with html escapes (&lt; &quot; ...). Only the common named ones and
/// numeric ones, anything unknown stays as it is.
pub(crate) fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        // only that far, else every & looks through all of the text after it
        let decoded = tail
            .bytes()
            .take(11)
            .position(|b| b == b';')
            .and_then(|end| entity(&tail[1..end]).map(|c| (c, end)));
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            // no control characters out of a preview
            char::from_u32(code).filter(|c| !c.is_control() || *c == '\n')
        }
    }
}

fn items(body: &Value) -> Result<&Vec<Value>> {
    field(body, "value")
        .and_then(Value::as_array)
        .context("answer has no value list")
}

fn unix_seconds(iso: &str) -> i64 {
    DateTime::parse_from_rfc3339(iso)
        .map(|d| d.timestamp())
        .unwrap_or(0)
}

/// Folders without an id are skipped, a list with one broken entry still works.
pub fn parse_folders(body: &Value) -> Result<Vec<Folder>> {
    Ok(parse_folder_tree(body, None)?
        .into_iter()
        .map(|(f, _)| f)
        .collect())
}

/// Folders with how many child folders each has, so the sync knows where to go deeper.
pub fn parse_folder_tree(body: &Value, parent: Option<&str>) -> Result<Vec<(Folder, u32)>> {
    Ok(items(body)?
        .iter()
        .filter_map(|f| {
            let id = text(f, "Id", MAX_NAME * 4);
            if id.is_empty() {
                return None;
            }
            let unread = field(f, "UnreadItemCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            let name = text(f, "DisplayName", MAX_NAME);
            let total = field(f, "TotalItemCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            let children = field(f, "ChildFolderCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            let folder = Folder {
                id,
                name,
                unread,
                total,
                parent_id: parent.map(str::to_owned),
            };
            Some((folder, children))
        })
        .collect())
}

/// (display name or address, bare address)
fn sender(m: &Value) -> (String, String) {
    let addr = field(m, "From").and_then(|f| field(f, "EmailAddress"));
    let Some(addr) = addr else {
        return (String::new(), String::new());
    };
    let name = person(addr, "Name");
    let address = person(addr, "Address");
    if name.is_empty() {
        (address.clone(), address)
    } else {
        (name, address)
    }
}

fn strings(m: &Value, key: &str, max: usize) -> Vec<String> {
    field(m, key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(|s| s.chars().take(MAX_NAME).collect::<String>())
                .filter(|s| !s.is_empty())
                .take(max)
                .collect()
        })
        .unwrap_or_default()
}

fn str_is(m: &Value, key: &str, want: &str) -> bool {
    field(m, key)
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case(want))
}

/// Flag.FlagStatus is NotFlagged, Flagged or Complete. Only Flagged counts as flagged.
fn is_flagged(m: &Value) -> bool {
    field(m, "Flag")
        .and_then(|f| field(f, "FlagStatus"))
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("flagged"))
}

/// Address list like ToRecipients into "Name <address>" strings.
pub(crate) fn recipients(m: &Value, key: &str) -> Vec<String> {
    let Some(list) = field(m, key).and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|r| field(r, "EmailAddress"))
        .map(|a| {
            let name = person(a, "Name");
            let addr = person(a, "Address");
            let name = if name == addr { "" } else { name.as_str() };
            outlook_core::address_line(name, &addr)
        })
        .filter(|s| !s.is_empty())
        .take(500)
        .collect()
}

/// The body of one message. An html body is kept for the reader and also made plain text.
pub fn parse_body(m: &Value, id: &str) -> outlook_core::MessageBody {
    const MAX_BODY: usize = 2 * 1024 * 1024;
    let body = field(m, "Body");
    let content = body
        .and_then(|b| field(b, "Content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is_html = body.is_some_and(|b| str_is(b, "ContentType", "html"));
    let (html, text) = if is_html {
        let text = crate::format::html_to_text(content);
        (Some(content.to_owned()), text)
    } else {
        // no entity decode here, a text body comes without html escapes
        (None, content.to_owned())
    };
    let from = recipients(&serde_json::json!({ "x": [field(m, "From")] }), "x")
        .into_iter()
        .next()
        .unwrap_or_default();
    outlook_core::MessageBody {
        id: id.to_owned(),
        to: recipients(m, "ToRecipients"),
        cc: recipients(m, "CcRecipients"),
        bcc: recipients(m, "BccRecipients"),
        from,
        text: text.chars().take(MAX_BODY).collect(),
        html,
    }
}

/// The size of a mail: the extended property PR_MESSAGE_SIZE (0x0E08) the list asks
/// for, it comes back as text. 0 when it is not there.
/// A number property the list asked as an extended property (it comes back as text),
/// found by its tag: "0xe08" for the size, "0x1081" for the last action.
pub(crate) fn ext_number(m: &Value, tag: &str) -> Option<u64> {
    let norm = |id: &str| {
        let id = id.to_ascii_lowercase();
        id.rsplit("0x")
            .next()
            .unwrap_or_default()
            .trim_start_matches('0')
            .to_owned()
    };
    let want = norm(tag);
    field(m, "SingleValueExtendedProperties")?
        .as_array()?
        .iter()
        .find(|p| {
            field(p, "PropertyId")
                .and_then(Value::as_str)
                .is_some_and(|id| norm(id) == want)
        })
        .and_then(|p| field(p, "Value"))
        .and_then(|v| {
            v.as_str()
                .and_then(|t| t.trim().parse().ok())
                .or_else(|| v.as_u64())
        })
}

/// The size of a mail: PR_MESSAGE_SIZE (0x0E08). 0 when it is not there.
fn message_size(m: &Value) -> u64 {
    ext_number(m, "0x0E08").unwrap_or(0)
}

/// What I did with a mail last, PR_LAST_VERB_EXECUTED (0x1081): 102 reply, 103 reply
/// all, 104 forward. 0 nothing, 1 replied, 2 forwarded.
fn last_verb(m: &Value) -> u8 {
    match ext_number(m, "0x1081") {
        Some(102 | 103) => 1,
        Some(104) => 2,
        _ => 0,
    }
}

pub fn parse_messages(body: &Value, folder_id: &str) -> Result<Vec<MessageSummary>> {
    Ok(items(body)?
        .iter()
        .filter_map(|m| {
            let id = text(m, "Id", MAX_NAME * 4);
            if id.is_empty() {
                return None;
            }
            let received = field(m, "ReceivedDateTime")
                .and_then(Value::as_str)
                .map(unix_seconds)
                .unwrap_or(0);
            let (from, from_address) = sender(m);
            Some(MessageSummary {
                id,
                folder_id: folder_id.to_owned(),
                subject: text(m, "Subject", MAX_SUBJECT),
                from,
                from_address,
                conversation_id: text(m, "ConversationId", MAX_NAME * 4),
                categories: strings(m, "Categories", 25),
                // only an explicit "other" leaves the focused tab
                focused: !str_is(m, "InferenceClassification", "other"),
                is_draft: field(m, "IsDraft")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                high_importance: str_is(m, "Importance", "high"),
                pinned: false,
                to: recipients(m, "ToRecipients")
                    .join("; ")
                    .chars()
                    .take(MAX_NAME * 4)
                    .collect(),
                // the list gives the type of a meeting mail with it
                invite: field(m, "@odata.type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.contains("EventMessage")),
                size: message_size(m),
                verb: last_verb(m),
                // only the imap sync fills this in, out of the headers
                sender_auth: field(m, "SenderAuth")
                    .and_then(Value::as_u64)
                    .filter(|c| *c <= u64::from(outlook_core::sender_auth::FAILED))
                    .map_or(0, |c| c as u8),
                // same, the time of the own server
                arrived: field(m, "ArrivedAt").and_then(Value::as_i64).unwrap_or(0).max(0),
                mentioned: field(m, "MentionsPreview")
                    .and_then(|v| field(v, "IsMentioned"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                preview: text(m, "BodyPreview", MAX_PREVIEW),
                received,
                is_read: field(m, "IsRead").and_then(Value::as_bool).unwrap_or(false),
                flagged: is_flagged(m),
                has_attachments: field(m, "HasAttachments")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entities_are_only_looked_for_close_by() {
        assert_eq!(decode_entities("a &lt;b&gt; &#x20ac; & é;&é&;"), "a <b> € & é;&é&;");
        assert_eq!(decode_entities("&#00000065;&#000000065;"), "A&#000000065;");
        let many = "&".repeat(400_000);
        let at = std::time::Instant::now();
        assert_eq!(decode_entities(&many), many);
        assert!(at.elapsed().as_secs() < 5);
    }

    #[test]
    fn folders_pascal_and_camel_case() {
        let body = json!({"value": [
            {"Id": "AAMk1=", "DisplayName": "Inbox", "UnreadItemCount": 3},
            {"id": "AAMk2=", "displayName": "Sent Items", "unreadItemCount": 0},
            {"DisplayName": "no id, skipped"}
        ]});
        let f = parse_folders(&body).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].name.as_str(), f[0].unread), ("Inbox", 3));
        assert_eq!(f[1].name, "Sent Items");
    }

    #[test]
    fn messages_with_missing_and_odd_fields() {
        let body = json!({"value": [
            {"Id": "m1", "Subject": "Hi", "BodyPreview": "text", "IsRead": true,
             "ReceivedDateTime": "2026-11-27T10:00:00Z",
             "From": {"EmailAddress": {"Name": "Ann", "Address": "ann@example.com"}}},
            {"Id": "m2", "ReceivedDateTime": "not a date", "From": {"EmailAddress": {"Address": "x@example.com"}}},
            {"Id": "m3", "ReceivedDateTime": "2026-11-27T10:00:00.1234567Z", "UnreadItemCount": "weird"}
        ]});
        let m = parse_messages(&body, "inbox").unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].from, "Ann");
        assert!(m[0].is_read && m[0].received > 0);
        assert_eq!((m[1].from.as_str(), m[1].received), ("x@example.com", 0));
        assert!(m[2].received > 0 && m[2].subject.is_empty() && !m[2].is_read);
    }

    #[test]
    fn long_fields_are_cut() {
        let body = json!({"value": [{"Id": "m", "Subject": "s".repeat(5000), "BodyPreview": "p".repeat(5000)}]});
        let m = parse_messages(&body, "f").unwrap();
        assert_eq!(m[0].subject.len(), MAX_SUBJECT);
        assert_eq!(m[0].preview.len(), MAX_PREVIEW);
    }

    #[test]
    fn flags_attachments_and_body() {
        let m = json!({"Id": "m", "Flag": {"FlagStatus": "Flagged"}, "HasAttachments": true,
            "Body": {"ContentType": "Text", "Content": "line 1\nline 2"},
            "ToRecipients": [{"EmailAddress": {"Name": "Ann", "Address": "ann@x.com"}},
                             {"EmailAddress": {"Address": "bob@x.com"}}]});
        let list = parse_messages(&json!({"value": [m.clone()]}), "f").unwrap();
        assert!(list[0].flagged && list[0].has_attachments);
        let body = parse_body(&m, "m");
        assert_eq!(body.to, ["Ann <ann@x.com>", "bob@x.com"]);
        assert_eq!(body.text, "line 1\nline 2");
        let done = json!({"value": [{"Id": "m", "Flag": {"FlagStatus": "Complete"}}]});
        assert!(!parse_messages(&done, "f").unwrap()[0].flagged);
    }

    #[test]
    fn a_name_is_always_one_line() {
        // also as entity, those are decoded
        let m = json!({"Id": "m",
            "From": {"EmailAddress": {"Name": "Ann\nX: y", "Address": "ann@x.com"}},
            "ToRecipients": [{"EmailAddress": {"Name": "Bob&#10;X: y", "Address": "bob@x.com"}}]});
        let list = parse_messages(&json!({"value": [m.clone()]}), "f").unwrap();
        assert_eq!(list[0].from, "Ann X: y");
        assert!(parse_body(&m, "m").to.iter().all(|t| !t.contains('\n')));
    }

    #[test]
    fn entities_are_decoded() {
        assert_eq!(
            decode_entities("&lt;a@b.com&gt; &quot;x&quot; &amp; &#39;y&#39; &#x41;"),
            "<a@b.com> \"x\" & 'y' A"
        );
        assert_eq!(
            decode_entities("Tom & Jerry &unknown; &#0; &"),
            "Tom & Jerry &unknown; &#0; &"
        );
        assert_eq!(decode_entities("no entities"), "no entities");
    }

    #[test]
    fn no_value_list_is_an_error() {
        assert!(parse_folders(&json!({"error": {"code": "x"}})).is_err());
        assert!(parse_messages(&json!([]), "f").is_err());
    }

    #[test]
    fn size_and_last_action_from_extended_properties() {
        let v = serde_json::json!({"value": [{
            "Id": "1", "ReceivedDateTime": "2026-11-29T10:00:00Z",
            "SingleValueExtendedProperties": [
                {"PropertyId": "Integer 0xe08", "Value": "5120"},
                {"PropertyId": "Integer 0x1081", "Value": "104"}
            ]
        }]});
        let m = &parse_messages(&v, "f").unwrap()[0];
        assert_eq!((m.size, m.verb), (5120, 2), "forwarded");
        assert_eq!(
            ext_number(&v["value"][0], "0x0E08"),
            Some(5120),
            "leading zero or not"
        );
    }
}
