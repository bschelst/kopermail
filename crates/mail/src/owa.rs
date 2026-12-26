// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The json of the owa routes (/owa/service.svc?action=...) for a personal outlook.com
//! account: its rest api reads, but every change there answers 403 ErrorAccessDenied.
//! The web app of outlook.live.com changes mail through service.svc, in the json form of
//! the exchange web services (each object has a "__type" like "Message:#Exchange").
//!
//! What is known for sure: the envelope (a Header of JsonRequestHeaders and a Body),
//! the Action and X-OWA-CANARY headers, and the names of the operations. The fields
//! inside follow the EWS schema, that part is NOT checked against the live server yet,
//! so every call logs its shape (names only, never content) and the whole error answer.

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::compose::{ComposeKind, Draft};

/// how a message goes after CreateItem / UpdateItem
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disposition {
    SaveOnly,
    SendAndSaveCopy,
}

impl Disposition {
    fn as_str(self) -> &'static str {
        match self {
            Self::SaveOnly => "SaveOnly",
            Self::SendAndSaveCopy => "SendAndSaveCopy",
        }
    }
}

/// The names of a property path: the EWS form ("message:IsRead"), or the short one some
/// owa json uses ("IsRead"). Which one the server wants is not sure, see `update_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UriStyle {
    Ews,
    Short,
}

fn uri(full: &'static str, style: UriStyle) -> &'static str {
    match style {
        UriStyle::Ews => full,
        UriStyle::Short => full.split_once(':').map_or(full, |(_, s)| s),
    }
}

/// The rest api id ("AAMk...-..._...") as owa wants it: plain base64. The two are the
/// same id in an other alphabet (url safe vs standard). An id that is base64 already
/// stays as it is.
pub(crate) fn ews_id(rest_id: &str) -> String {
    rest_id.replace('-', "/").replace('_', "+")
}

/// Back to the rest form, so the cache keeps one kind of id.
pub(crate) fn rest_id(ews: &str) -> String {
    ews.replace('/', "-").replace('+', "_")
}

/// The Header every request has. UTC: the times we send are UTC already.
pub(crate) fn header() -> Value {
    json!({
        "__type": "JsonRequestHeaders:#Exchange",
        "RequestServerVersion": "Exchange2013",
        "TimeZoneContext": {
            "__type": "TimeZoneContext:#Exchange",
            "TimeZoneDefinition": { "__type": "TimeZoneDefinitionType:#Exchange", "Id": "UTC" },
        },
    })
}

pub(crate) fn envelope(action: &str, body: Value) -> Value {
    json!({
        "__type": format!("{action}JsonRequest:#Exchange"),
        "Header": header(),
        "Body": body,
    })
}

pub(crate) fn item_id(rest: &str) -> Value {
    json!({ "__type": "ItemId:#Exchange", "Id": ews_id(rest) })
}

fn mailboxes(list: &[String]) -> Result<Vec<Value>> {
    list.iter()
        .map(|raw| {
            let addr = crate::compose::bare_address(raw)
                .with_context(|| format!("not a mail address: {raw}"))?;
            Ok(json!({
                "__type": "EmailAddress:#Exchange",
                "EmailAddress": addr,
                "RoutingType": "SMTP",
                "MailboxType": "Mailbox",
            }))
        })
        .collect()
}

/// The body as owa takes it: html, or text for a plain mail.
fn body_content(html: &str, is_html: bool) -> Value {
    json!({
        "__type": "BodyContentType:#Exchange",
        "BodyType": if is_html { "HTML" } else { "Text" },
        "Value": html,
    })
}

/// What goes out of a draft: subject, people, body. `body` is made by the compose code
/// (the same html the rest route sends).
pub(crate) struct Parts<'a> {
    pub subject: &'a str,
    pub body: &'a str,
    pub body_html: bool,
    pub to: &'a [String],
    pub cc: &'a [String],
}

fn message(d: &Draft, p: &Parts) -> Result<Value> {
    let mut m = json!({
        "__type": "Message:#Exchange",
        "Subject": p.subject,
        "Body": body_content(p.body, p.body_html),
        "ToRecipients": mailboxes(p.to)?,
        "CcRecipients": mailboxes(p.cc)?,
        "BccRecipients": mailboxes(&d.bcc)?,
        "Importance": importance(d),
        "IsReadReceiptRequested": d.read_receipt,
        "IsDeliveryReceiptRequested": d.delivery_receipt,
    });
    if !d.reply_to.is_empty() {
        m["ReplyTo"] = json!(mailboxes(&d.reply_to)?);
    }
    if let Some(f) = owa_from(d)? {
        m["From"] = f;
    }
    Ok(m)
}

/// An other From address (alias) as the web app wants it, None for the account itself.
fn owa_from(d: &Draft) -> Result<Option<Value>> {
    let Some(f) = d.from.as_deref().filter(|f| !f.trim().is_empty()) else {
        return Ok(None);
    };
    let mailbox = mailboxes(std::slice::from_ref(&f.to_owned()))?.remove(0);
    Ok(Some(json!({ "__type": "SingleRecipientType:#Exchange", "Mailbox": mailbox })))
}

fn importance(d: &Draft) -> &'static str {
    match d.importance {
        crate::compose::Importance::Low => "Low",
        crate::compose::Importance::Normal => "Normal",
        crate::compose::Importance::High => "High",
    }
}

fn folder(distinguished: &str) -> Value {
    json!({
        "__type": "TargetFolderId:#Exchange",
        "BaseFolderId": { "__type": "DistinguishedFolderId:#Exchange", "Id": distinguished },
    })
}

/// CreateItem of a new mail, or of a reply / forward on the original. A reply whose
/// text has the quote in it already (own_quote) goes as a new message: the server
/// would add the original a second time under a ReplyToItem.
pub(crate) fn create_item(kind: &ComposeKind, d: &Draft, p: &Parts, how: Disposition) -> Result<Value> {
    let reference = match kind {
        ComposeKind::Reply(id) => Some(("ReplyToItem:#Exchange", id)),
        ComposeKind::ReplyAll(id) => Some(("ReplyAllToItem:#Exchange", id)),
        ComposeKind::Forward(id) => Some(("ForwardItem:#Exchange", id)),
        ComposeKind::New => None,
    };
    let item = match reference {
        Some((ty, id)) if !d.own_quote => json!({
            "__type": ty,
            "ReferenceItemId": item_id(id),
            "NewBodyContent": body_content(p.body, p.body_html),
            "Subject": p.subject,
            "ToRecipients": mailboxes(p.to)?,
            "CcRecipients": mailboxes(p.cc)?,
            "BccRecipients": mailboxes(&d.bcc)?,
        }),
        _ => message(d, p)?,
    };
    Ok(create_request(item, how))
}

/// The whole mail as mime goes out as it is, with a copy in Sent Items. The people come
/// out of its headers.
pub(crate) fn send_mime(mime: &[u8]) -> Value {
    let item = json!({
        "__type": "Message:#Exchange",
        "MimeContent": {
            "__type": "MimeContentType:#Exchange",
            "CharacterSet": "UTF-8",
            "Value": base64::engine::general_purpose::STANDARD.encode(mime),
        },
    });
    create_request(item, Disposition::SendAndSaveCopy)
}

fn create_request(item: Value, how: Disposition) -> Value {
    let saved_in = match how {
        Disposition::SaveOnly => "drafts",
        Disposition::SendAndSaveCopy => "sentitems",
    };
    envelope(
        "CreateItem",
        json!({
            "__type": "CreateItemRequest:#Exchange",
            "Items": [item],
            "SavedItemFolderId": folder(saved_in),
            "MessageDisposition": how.as_str(),
            "ClientSupportsIrm": true,
            "OutboundCharset": "AutoDetect",
        }),
    )
}

fn set_field(path: &'static str, style: UriStyle, item: Value) -> Value {
    json!({
        "__type": "SetItemField:#Exchange",
        "Path": { "__type": "PropertyUri:#Exchange", "FieldURI": uri(path, style) },
        "Item": item,
    })
}

fn update(id: &str, updates: Vec<Value>, how: Disposition) -> Value {
    envelope(
        "UpdateItem",
        json!({
            "__type": "UpdateItemRequest:#Exchange",
            "ItemChanges": [{
                "__type": "ItemChange:#Exchange",
                "Updates": updates,
                "ItemId": item_id(id),
            }],
            "ConflictResolution": "AlwaysOverwrite",
            "MessageDisposition": how.as_str(),
            "SuppressReadReceipts": true,
        }),
    )
}

/// Read or unread.
pub(crate) fn update_read(id: &str, read: bool, style: UriStyle) -> Value {
    let item = json!({ "__type": "Message:#Exchange", "IsRead": read });
    update(id, vec![set_field("message:IsRead", style, item)], Disposition::SaveOnly)
}

/// The flag: "Flagged", "NotFlagged" or "Complete".
pub(crate) fn update_flag(id: &str, status: &str, style: UriStyle) -> Value {
    let item = json!({
        "__type": "Message:#Exchange",
        "Flag": { "__type": "FlagType:#Exchange", "FlagStatus": status },
    });
    update(id, vec![set_field("item:Flag", style, item)], Disposition::SaveOnly)
}

/// The fields of a saved draft written again.
pub(crate) fn update_draft(id: &str, d: &Draft, p: &Parts, style: UriStyle) -> Result<Value> {
    let m = |k: &str, v: Value| json!({ "__type": "Message:#Exchange", k: v });
    let mut updates = vec![
        set_field("item:Subject", style, m("Subject", json!(p.subject))),
        set_field("item:Body", style, m("Body", body_content(p.body, p.body_html))),
        set_field("message:ToRecipients", style, m("ToRecipients", json!(mailboxes(p.to)?))),
        set_field("message:CcRecipients", style, m("CcRecipients", json!(mailboxes(p.cc)?))),
        set_field("message:BccRecipients", style, m("BccRecipients", json!(mailboxes(&d.bcc)?))),
        set_field("item:Importance", style, m("Importance", json!(importance(d)))),
    ];
    if let Some(f) = owa_from(d)? {
        updates.push(set_field("message:From", style, m("From", f)));
    }
    Ok(update(id, updates, Disposition::SaveOnly))
}

/// A saved draft goes out, a copy in Sent Items. The web app has no SendItem (http
/// 500, not in its service method map): it sends a draft with an UpdateItem that
/// writes the fields once more and says SendAndSaveCopy.
pub(crate) fn send_draft(id: &str, d: &Draft, p: &Parts, style: UriStyle) -> Result<Value> {
    let mut v = update_draft(id, d, p, style)?;
    v["Body"]["MessageDisposition"] = json!(Disposition::SendAndSaveCopy.as_str());
    v["Body"]["SavedItemFolderId"] = folder("sentitems");
    Ok(v)
}

/// Where a move goes: a folder id of the rest api, or a well known name.
pub(crate) fn move_item(id: &str, folder_id: Option<&str>, well_known: &str) -> Value {
    let base = match folder_id {
        Some(f) => json!({ "__type": "FolderId:#Exchange", "Id": ews_id(f) }),
        None => json!({ "__type": "DistinguishedFolderId:#Exchange", "Id": well_known }),
    };
    envelope(
        "MoveItem",
        json!({
            "__type": "MoveItemRequest:#Exchange",
            "ItemIds": [item_id(id)],
            "ToFolderId": { "__type": "TargetFolderId:#Exchange", "BaseFolderId": base },
            "ReturnNewItemIds": true,
        }),
    )
}

/// A folder with its permissions, nothing more. AllProperties leaves them out, they have
/// to be asked by name.
pub(crate) fn get_folder_rights(id: &str) -> Value {
    envelope(
        "GetFolder",
        json!({
            "__type": "GetFolderRequest:#Exchange",
            "FolderShape": {
                "__type": "FolderResponseShape:#Exchange",
                "BaseShape": "IdOnly",
                "AdditionalProperties": [
                    { "__type": "PropertyUri:#Exchange", "FieldURI": "folder:PermissionSet" },
                ],
            },
            "FolderIds": [{ "__type": "FolderId:#Exchange", "Id": ews_id(id) }],
        }),
    )
}

/// Gone for good (the normal delete is a move to Deleted Items).
pub(crate) fn delete_item(id: &str) -> Value {
    envelope(
        "DeleteItem",
        json!({
            "__type": "DeleteItemRequest:#Exchange",
            "ItemIds": [item_id(id)],
            "DeleteType": "HardDelete",
            "SuppressReadReceipts": true,
        }),
    )
}

/// Files on a saved draft. Pictures in the text keep their cid.
pub(crate) fn create_attachments(parent: &str, files: &[crate::compose::Attachment], html: bool) -> Value {
    use base64::Engine as _;
    let list: Vec<Value> = files
        .iter()
        .map(|a| {
            let mut f = json!({
                "__type": "FileAttachment:#Exchange",
                "Name": a.name,
                "ContentType": a.content_type,
                "Content": base64::engine::general_purpose::STANDARD.encode(&a.bytes),
            });
            if let Some(cid) = a.inline_id.as_ref().filter(|_| html) {
                f["IsInline"] = json!(true);
                f["ContentId"] = json!(cid);
            }
            f
        })
        .collect();
    envelope(
        "CreateAttachment",
        json!({
            "__type": "CreateAttachmentRequest:#Exchange",
            "ParentItemId": item_id(parent),
            "Attachments": list,
        }),
    )
}

/// The answer of one operation: Ok with its first response message, or what went
/// wrong (the ResponseCode and MessageText of exchange).
pub(crate) fn first_response(answer: &Value) -> Result<&Value> {
    let item = answer
        .pointer("/Body/ResponseMessages/Items/0")
        .context("owa answered without ResponseMessages")?;
    let class = item["ResponseClass"].as_str().unwrap_or_default();
    if class != "Success" {
        let code = item["ResponseCode"].as_str().unwrap_or("unknown");
        let text = item["MessageText"].as_str().unwrap_or_default();
        bail!("owa refused it: {code} {text}");
    }
    Ok(item)
}

/// The id of the item a CreateItem / MoveItem answer has, in the rest form.
pub(crate) fn new_item_id(response: &Value) -> Option<String> {
    response
        .pointer("/Items/0/ItemId/Id")
        .and_then(Value::as_str)
        .map(rest_id)
}

/// The names and __types of a request, never a value: for the log while the route is
/// not checked against the server yet.
pub(crate) fn shape(v: &Value) -> String {
    fn walk(v: &Value, out: &mut String, depth: usize) {
        if depth > 6 || out.len() > 600 {
            return;
        }
        match v {
            Value::Object(m) => {
                out.push('{');
                if let Some(t) = m.get("__type").and_then(Value::as_str) {
                    out.push_str(t);
                    out.push(' ');
                }
                for (k, x) in m.iter().filter(|(k, _)| k.as_str() != "__type") {
                    out.push_str(k);
                    if matches!(x, Value::Object(_) | Value::Array(_)) {
                        walk(x, out, depth + 1);
                    }
                    out.push(' ');
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                if let Some(first) = a.first() {
                    walk(first, out, depth + 1);
                }
                out.push(']');
            }
            _ => {}
        }
    }
    let mut out = String::new();
    walk(v, &mut out, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft {
            to: vec!["Ann <ann@example.com>".into()],
            bcc: vec!["b@example.com".into()],
            subject: "Hi".into(),
            body: "<p>x</p>".into(),
            html: true,
            ..Draft::default()
        }
    }

    fn parts<'a>(d: &'a Draft) -> Parts<'a> {
        Parts {
            subject: &d.subject,
            body: &d.body,
            body_html: true,
            to: &d.to,
            cc: &d.cc,
        }
    }

    #[test]
    fn ids_go_between_the_two_alphabets() {
        assert_eq!(ews_id("AAMk-a_b="), "AAMk/a+b=");
        assert_eq!(rest_id("AAMk/a+b="), "AAMk-a_b=");
        assert_eq!(ews_id(&ews_id("x-y")), "x/y");
    }

    #[test]
    fn a_new_mail_is_sent_with_create_item() {
        let d = draft();
        let v = create_item(&ComposeKind::New, &d, &parts(&d), Disposition::SendAndSaveCopy).unwrap();
        assert_eq!(v["__type"], "CreateItemJsonRequest:#Exchange");
        assert_eq!(v["Header"]["__type"], "JsonRequestHeaders:#Exchange");
        let b = &v["Body"];
        assert_eq!(b["__type"], "CreateItemRequest:#Exchange");
        assert_eq!(b["MessageDisposition"], "SendAndSaveCopy");
        assert_eq!(b["SavedItemFolderId"]["BaseFolderId"]["Id"], "sentitems");
        let m = &b["Items"][0];
        assert_eq!(m["__type"], "Message:#Exchange");
        assert_eq!(m["ToRecipients"][0]["EmailAddress"], "ann@example.com");
        assert_eq!(m["BccRecipients"][0]["RoutingType"], "SMTP");
        assert_eq!(m["Body"]["BodyType"], "HTML");
        assert!(m.get("ReplyTo").is_none());
    }

    #[test]
    fn an_alias_is_the_from() {
        let d = Draft { from: Some("Info <info@example.com>".into()), ..draft() };
        let v = create_item(&ComposeKind::New, &d, &parts(&d), Disposition::SaveOnly).unwrap();
        let m = &v["Body"]["Items"][0];
        assert_eq!(m["From"]["Mailbox"]["EmailAddress"], "info@example.com");
        let u = update_draft("a", &d, &parts(&d), UriStyle::Ews).unwrap();
        assert!(u.to_string().contains("info@example.com"));
        assert!(m.get("From").is_some() && message(&draft(), &parts(&draft())).unwrap().get("From").is_none());
    }

    #[test]
    fn a_reply_points_at_the_original() {
        let d = draft();
        let kind = ComposeKind::ReplyAll("AA-b_c".into());
        let v = create_item(&kind, &d, &parts(&d), Disposition::SaveOnly).unwrap();
        let it = &v["Body"]["Items"][0];
        assert_eq!(it["__type"], "ReplyAllToItem:#Exchange");
        assert_eq!(it["ReferenceItemId"]["Id"], "AA/b+c");
        assert_eq!(it["NewBodyContent"]["Value"], "<p>x</p>");
        assert_eq!(v["Body"]["SavedItemFolderId"]["BaseFolderId"]["Id"], "drafts");
        // the quote is in the text already: a plain message, no second quote
        let own = Draft { own_quote: true, ..draft() };
        let v = create_item(&kind, &own, &parts(&own), Disposition::SaveOnly).unwrap();
        assert_eq!(v["Body"]["Items"][0]["__type"], "Message:#Exchange");
    }

    #[test]
    fn a_bad_address_stops_it() {
        let d = Draft { to: vec!["nope".into()], ..draft() };
        assert!(create_item(&ComposeKind::New, &d, &parts(&d), Disposition::SaveOnly).is_err());
    }

    #[test]
    fn read_flag_move_delete_shapes() {
        let r = update_read("a-b", true, UriStyle::Ews);
        assert_eq!(r["__type"], "UpdateItemJsonRequest:#Exchange");
        let ch = &r["Body"]["ItemChanges"][0];
        assert_eq!(ch["ItemId"]["Id"], "a/b");
        assert_eq!(ch["Updates"][0]["Path"]["FieldURI"], "message:IsRead");
        assert_eq!(ch["Updates"][0]["Item"]["IsRead"], true);
        let short = update_read("a", false, UriStyle::Short);
        assert_eq!(short["Body"]["ItemChanges"][0]["Updates"][0]["Path"]["FieldURI"], "IsRead");
        let f = update_flag("a", "Complete", UriStyle::Ews);
        let upd = &f["Body"]["ItemChanges"][0]["Updates"][0];
        assert_eq!(upd["Path"]["FieldURI"], "item:Flag");
        assert_eq!(upd["Item"]["Flag"]["FlagStatus"], "Complete");
        let m = move_item("a", None, "deleteditems");
        assert_eq!(m["Body"]["ToFolderId"]["BaseFolderId"]["Id"], "deleteditems");
        let m = move_item("a", Some("F-1"), "");
        assert_eq!(m["Body"]["ToFolderId"]["BaseFolderId"]["__type"], "FolderId:#Exchange");
        assert_eq!(m["Body"]["ToFolderId"]["BaseFolderId"]["Id"], "F/1");
        let d = delete_item("a");
        assert_eq!(d["Body"]["DeleteType"], "HardDelete");
    }

    #[test]
    fn the_permissions_are_asked_by_name() {
        let v = get_folder_rights("AAMk-x_y");
        assert_eq!(v["__type"], "GetFolderJsonRequest:#Exchange");
        assert_eq!(v["Body"]["FolderIds"][0]["Id"], "AAMk/x+y");
        let more = &v["Body"]["FolderShape"]["AdditionalProperties"][0];
        assert_eq!(more["FieldURI"], "folder:PermissionSet");
    }

    #[test]
    fn draft_update_and_files() {
        let d = draft();
        let u = update_draft("a", &d, &parts(&d), UriStyle::Ews).unwrap();
        let ups = u["Body"]["ItemChanges"][0]["Updates"].as_array().unwrap();
        assert_eq!(ups.len(), 6);
        assert_eq!(ups[0]["Item"]["Subject"], "Hi");
        let files = vec![crate::compose::Attachment {
            name: "p.png".into(),
            content_type: "image/png".into(),
            bytes: vec![1, 2, 3],
            inline_id: Some("pic1".into()),
        }];
        let a = create_attachments("a", &files, true);
        let f = &a["Body"]["Attachments"][0];
        assert_eq!(f["Content"], "AQID");
        assert_eq!(f["IsInline"], true);
        assert_eq!(f["ContentId"], "pic1");
        let plain = create_attachments("a", &files, false);
        assert!(plain["Body"]["Attachments"][0].get("IsInline").is_none());
    }

    #[test]
    fn answers_are_read() {
        let ok = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Success", "ResponseCode": "NoError",
             "Items": [{"ItemId": {"Id": "AB/c+d", "ChangeKey": "x"}}]}
        ]}}});
        let r = first_response(&ok).unwrap();
        assert_eq!(new_item_id(r).as_deref(), Some("AB-c_d"));
        let bad = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorAccessDenied", "MessageText": "no"}
        ]}}});
        let e = first_response(&bad).unwrap_err().to_string();
        assert!(e.contains("ErrorAccessDenied"));
        assert!(first_response(&json!({})).is_err());
    }

    #[test]
    fn the_shape_has_no_values() {
        let d = draft();
        let v = create_item(&ComposeKind::New, &d, &parts(&d), Disposition::SaveOnly).unwrap();
        let s = shape(&v);
        assert!(s.contains("CreateItemRequest:#Exchange"));
        assert!(s.contains("ToRecipients"));
        assert!(!s.contains("ann@example.com"));
        assert!(!s.contains("Hi"));
    }
}
