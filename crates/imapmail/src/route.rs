// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a request of the mail code asks, read from its path. The mail code speaks the
//! outlook rest api; for an imap account those requests come here and are answered
//! over imap. Only what the mail code really sends is known, the rest is "not here".

use session::{FetchRequest, Method};

use crate::filter::ListFilter;

const PREFIX: &str = "/api/beta/me";
/// most mails in one list answer
const MAX_TOP: u32 = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Me,
    TopFolders,
    Children(String),
    /// a folder by id or well-known name ("inbox", "sentitems"...)
    Folder(String),
    Messages {
        folder: String,
        top: u32,
        skip: u32,
        filter: Option<ListFilter>,
    },
    Search {
        text: String,
        top: u32,
        /// the text is the search box with operators (x-query), not plain words
        operators: bool,
    },
    Message(String),
    /// a mail opened to write on (load_draft asks the receipt fields, a read never does)
    LoadDraft(String),
    /// the attachment list of a mail
    Attachments(String),
    /// one attachment with its bytes
    Attachment(String, String),
    /// the whole mail as mime ($value)
    Mime(String),
    /// only the header lines of a mail ($select=InternetMessageHeaders)
    Headers(String),
    Patch(String, serde_json::Value),
    Move(String, String),
    Delete(String),
    /// a new empty mail
    NewDraft,
    /// a draft for a reply, reply all or forward of a mail
    CreateFrom {
        id: String,
        how: Answer,
    },
    AddFile(String, serde_json::Value),
    /// a big file of a draft: an upload address for its pieces
    UploadSession(String, serde_json::Value),
    RemoveFile(String, String),
    Send(String),
    /// a whole mime mail as it is (base64), a PGP mail built by the app
    SendMime(String),
    /// the size of the mailbox (QUOTA), a path only the app asks
    Quota,
    /// a whole mime mail (base64) put into a folder as it is, a path only the app asks
    /// (a copy out of an opened .pst)
    Import {
        folder: String,
        mime: String,
        seen: bool,
        flagged: bool,
    },
    /// a new folder at the top or under `parent`, for the mail import of the app
    CreateFolder {
        parent: Option<String>,
        name: String,
    },
    /// the master categories (the outlook and the graph path)
    Categories,
    /// a new master category, body with its DisplayName
    NewCategory(serde_json::Value),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Reply,
    ReplyAll,
    Forward,
}

fn decode(seg: &str) -> String {
    let bytes = seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| decode(k).eq_ignore_ascii_case(key))
        .map(|(_, v)| decode(v))
}

fn number(query: &str, key: &str, default: u32) -> u32 {
    query_value(query, key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn answer_of(seg: &str) -> Option<Answer> {
    match seg.to_ascii_lowercase().as_str() {
        "createreply" => Some(Answer::Reply),
        "createreplyall" => Some(Answer::ReplyAll),
        "createforward" => Some(Answer::Forward),
        _ => None,
    }
}

/// the body of a new folder: only a DisplayName, the name is checked by the backend
fn new_folder(parent: Option<String>, body: &serde_json::Value) -> Op {
    match body.get("DisplayName").and_then(serde_json::Value::as_str) {
        Some(name) => Op::CreateFolder { parent, name: name.to_owned() },
        None => Op::Unknown,
    }
}

pub fn route(req: &FetchRequest) -> Op {
    let Some(rest) = req.path.strip_prefix(PREFIX) else {
        return Op::Unknown;
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let segs: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(decode)
        .collect();
    let segs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let body = req.body.clone().unwrap_or(serde_json::Value::Null);
    match (req.method, segs.as_slice()) {
        (Method::Get, []) => Op::Me,
        (Method::Get, [m]) if m.eq_ignore_ascii_case("mailfolders") => Op::TopFolders,
        (Method::Get, [q]) if q.eq_ignore_ascii_case("x-quota") => Op::Quota,
        (Method::Get, [m]) if m.eq_ignore_ascii_case("mastercategories") => Op::Categories,
        (Method::Get, [o, m])
            if o.eq_ignore_ascii_case("outlook") && m.eq_ignore_ascii_case("mastercategories") =>
        {
            Op::Categories
        }
        (Method::Post, [m]) if m.eq_ignore_ascii_case("mastercategories") => Op::NewCategory(body),
        (Method::Get, [m, id, c])
            if m.eq_ignore_ascii_case("mailfolders") && c.eq_ignore_ascii_case("childfolders") =>
        {
            Op::Children((*id).to_owned())
        }
        (Method::Get, [m, id]) if m.eq_ignore_ascii_case("mailfolders") => {
            Op::Folder((*id).to_owned())
        }
        (Method::Get, [m, id, x])
            if m.eq_ignore_ascii_case("mailfolders") && x.eq_ignore_ascii_case("messages") =>
        {
            // a filter we can not do is "not here": never answer with more than was asked
            let filter = match query_value(query, "$filter").map(|f| ListFilter::parse(&f)) {
                Some(None) => return Op::Unknown,
                Some(Some(f)) => Some(f),
                None => None,
            };
            Op::Messages {
                folder: (*id).to_owned(),
                top: number(query, "$top", 50).clamp(1, MAX_TOP),
                skip: number(query, "$skip", 0),
                filter,
            }
        }
        (Method::Get, [m]) if m.eq_ignore_ascii_case("messages") => {
            let top = number(query, "$top", 50).clamp(1, MAX_TOP);
            match (query_value(query, "x-query"), query_value(query, "$search")) {
                (Some(q), _) => Op::Search {
                    text: q,
                    top,
                    operators: true,
                },
                (None, Some(q)) => Op::Search {
                    text: q.trim_matches('"').to_owned(),
                    top,
                    operators: false,
                },
                (None, None) => Op::Unknown,
            }
        }
        (Method::Get, [m, id])
            if m.eq_ignore_ascii_case("messages")
                && query_value(query, "$select")
                    .is_some_and(|v| v.contains("IsDeliveryReceiptRequested")) =>
        {
            Op::LoadDraft((*id).to_owned())
        }
        (Method::Get, [m, id])
            if m.eq_ignore_ascii_case("messages")
                && query_value(query, "$select")
                    .is_some_and(|v| v.eq_ignore_ascii_case("InternetMessageHeaders")) =>
        {
            Op::Headers((*id).to_owned())
        }
        (Method::Get, [m, id]) if m.eq_ignore_ascii_case("messages") => {
            Op::Message((*id).to_owned())
        }
        (Method::Get, [m, id, x])
            if m.eq_ignore_ascii_case("messages") && x.eq_ignore_ascii_case("attachments") =>
        {
            Op::Attachments((*id).to_owned())
        }
        (Method::Get, [m, id, x, a])
            if m.eq_ignore_ascii_case("messages") && x.eq_ignore_ascii_case("attachments") =>
        {
            Op::Attachment((*id).to_owned(), (*a).to_owned())
        }
        (Method::Get, [m, id, v]) if m.eq_ignore_ascii_case("messages") && *v == "$value" => {
            Op::Mime((*id).to_owned())
        }
        (Method::Patch, [m, id]) if m.eq_ignore_ascii_case("messages") => {
            Op::Patch((*id).to_owned(), body)
        }
        (Method::Delete, [m, id]) if m.eq_ignore_ascii_case("messages") => {
            Op::Delete((*id).to_owned())
        }
        (Method::Post, [m]) if m.eq_ignore_ascii_case("messages") => Op::NewDraft,
        (Method::Post, [m]) if m.eq_ignore_ascii_case("mailfolders") => new_folder(None, &body),
        (Method::Post, [m, id, c])
            if m.eq_ignore_ascii_case("mailfolders") && c.eq_ignore_ascii_case("childfolders") =>
        {
            new_folder(Some((*id).to_owned()), &body)
        }
        (Method::Post, [m]) if m.eq_ignore_ascii_case("sendMail") => match &req.body {
            Some(serde_json::Value::String(b64)) => Op::SendMime(b64.clone()),
            _ => Op::Unknown,
        },
        (Method::Post, [m, id, x])
            if m.eq_ignore_ascii_case("messages") && answer_of(x).is_some() =>
        {
            Op::CreateFrom {
                id: (*id).to_owned(),
                how: answer_of(x).unwrap_or(Answer::Reply),
            }
        }
        (Method::Post, [m, id, x, u])
            if m.eq_ignore_ascii_case("messages")
                && x.eq_ignore_ascii_case("attachments")
                && u.eq_ignore_ascii_case("createUploadSession") =>
        {
            Op::UploadSession((*id).to_owned(), body)
        }
        (Method::Post, [m, id, x])
            if m.eq_ignore_ascii_case("messages") && x.eq_ignore_ascii_case("attachments") =>
        {
            Op::AddFile((*id).to_owned(), body)
        }
        (Method::Delete, [m, id, x, f])
            if m.eq_ignore_ascii_case("messages") && x.eq_ignore_ascii_case("attachments") =>
        {
            Op::RemoveFile((*id).to_owned(), (*f).to_owned())
        }
        (Method::Post, [m, id, x])
            if m.eq_ignore_ascii_case("mailfolders") && x.eq_ignore_ascii_case("x-import") =>
        {
            match body.get("Mime").and_then(serde_json::Value::as_str) {
                Some(b64) => Op::Import {
                    folder: (*id).to_owned(),
                    mime: b64.to_owned(),
                    seen: body.get("IsRead").and_then(serde_json::Value::as_bool).unwrap_or(true),
                    flagged: body.get("Flagged").and_then(serde_json::Value::as_bool).unwrap_or(false),
                },
                None => Op::Unknown,
            }
        }
        (Method::Post, [m, id, x])
            if m.eq_ignore_ascii_case("messages") && x.eq_ignore_ascii_case("send") =>
        {
            Op::Send((*id).to_owned())
        }
        (Method::Post, [m, id, x])
            if m.eq_ignore_ascii_case("messages") && x.eq_ignore_ascii_case("move") =>
        {
            let dest = body
                .get("DestinationId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            Op::Move((*id).to_owned(), dest)
        }
        _ => Op::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn get(p: &str) -> FetchRequest {
        FetchRequest::get(p)
    }

    #[test]
    fn a_filter_is_never_dropped() {
        let ask = |f: &str| route(&get(&format!("/api/beta/me/mailfolders/inbox/messages?$select=Id&$top=100&$filter={f}&$skip=0")));
        let Op::Messages { filter: Some(f), .. } = ask("From%2FEmailAddress%2FAddress%20eq%20%27a%40x.com%27") else {
            panic!("no filter")
        };
        assert_eq!(f.from.as_deref(), Some("a@x.com"));
        assert_eq!(ask("Importance%20eq%20%27high%27"), Op::Unknown);
        assert_eq!(ask(""), Op::Unknown);
    }

    #[test]
    fn the_paths_of_the_mail_code_are_known() {
        assert_eq!(route(&get("/api/beta/me")), Op::Me);
        assert_eq!(route(&get(mail::size::QUOTA_PATH)), Op::Quota);
        assert_eq!(route(&get("/api/beta/me/mastercategories")), Op::Categories);
        assert_eq!(route(&get("/api/beta/me/outlook/masterCategories")), Op::Categories);
        assert_eq!(
            route(&get("/api/beta/me/mailfolders?$top=100&$select=Id")),
            Op::TopFolders
        );
        assert_eq!(
            route(&get(
                "/api/beta/me/mailfolders/f.SU5CT1g/childfolders?$top=100"
            )),
            Op::Children("f.SU5CT1g".into())
        );
        assert_eq!(
            route(&get("/api/beta/me/mailfolders/sentitems?$select=Id")),
            Op::Folder("sentitems".into())
        );
        assert_eq!(
            route(&get(
                "/api/beta/me/mailfolders/f.x/messages?$top=50&$select=Subject&$orderby=ReceivedDateTime%20desc"
            )),
            Op::Messages {
                folder: "f.x".into(),
                top: 50,
                skip: 0,
                filter: None,
            }
        );
        assert_eq!(
            route(&get(
                "/api/beta/me/messages?$search=%22hello%20you%22&$top=25"
            )),
            Op::Search {
                text: "hello you".into(),
                top: 25,
                operators: false
            }
        );
        assert_eq!(
            route(&get("/api/beta/me/messages?x-query=from%3Aa%20is%3Aunread&$top=5")),
            Op::Search {
                text: "from:a is:unread".into(),
                top: 5,
                operators: true
            }
        );
        assert_eq!(
            route(&get("/api/beta/me/messages/m.a%2Eb.1.2?$select=Body")),
            Op::Message("m.a.b.1.2".into())
        );
        assert_eq!(
            route(&get("/api/beta/me/messages/m.x?$select=InternetMessageHeaders")),
            Op::Headers("m.x".into())
        );
        assert_eq!(
            route(&get(
                "/api/beta/me/messages/m.x?$select=Subject,IsDeliveryReceiptRequested"
            )),
            Op::LoadDraft("m.x".into())
        );
        let mv = FetchRequest {
            method: Method::Post,
            body: Some(json!({"DestinationId": "deleteditems"})),
            ..get("/api/beta/me/messages/m.x.1.2/move")
        };
        assert_eq!(
            route(&mv),
            Op::Move("m.x.1.2".into(), "deleteditems".into())
        );
        let post = |p: &str| FetchRequest {
            method: Method::Post,
            ..get(p)
        };
        assert_eq!(route(&post("/api/beta/me/messages")), Op::NewDraft);
        assert_eq!(
            route(&post("/api/beta/me/messages/m.x.1.2/createreplyall")),
            Op::CreateFrom {
                id: "m.x.1.2".into(),
                how: Answer::ReplyAll
            }
        );
        assert_eq!(
            route(&post("/api/beta/me/messages/d.1.1/send")),
            Op::Send("d.1.1".into())
        );
        let mut imp = post("/api/beta/me/mailfolders/inbox/x-import");
        imp.body = Some(serde_json::json!({"Mime": "QQ==", "IsRead": false}));
        assert_eq!(
            route(&imp),
            Op::Import { folder: "inbox".into(), mime: "QQ==".into(), seen: false, flagged: false }
        );
        assert_eq!(route(&post("/api/beta/me/mailfolders/inbox/x-import")), Op::Unknown);
        let mut top = post("/api/beta/me/mailfolders");
        top.body = Some(serde_json::json!({"DisplayName": "Imported"}));
        assert_eq!(route(&top), Op::CreateFolder { parent: None, name: "Imported".into() });
        let mut sub = post("/api/beta/me/mailfolders/f.SU5CT1g/childfolders");
        sub.body = Some(serde_json::json!({"DisplayName": "Inbox"}));
        assert_eq!(route(&sub), Op::CreateFolder { parent: Some("f.SU5CT1g".into()), name: "Inbox".into() });
        assert_eq!(route(&post("/api/beta/me/mailfolders")), Op::Unknown);
        assert_eq!(route(&get("/api/beta/me/calendarview")), Op::Unknown);
        assert_eq!(route(&get("https://evil.example/api/beta/me")), Op::Unknown);
    }

    #[test]
    fn a_huge_top_is_cut() {
        match route(&get("/api/beta/me/mailfolders/f.x/messages?$top=99999")) {
            Op::Messages { top, .. } => assert_eq!(top, MAX_TOP),
            other => panic!("{other:?}"),
        }
    }
}
