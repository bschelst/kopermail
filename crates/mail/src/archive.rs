// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The in-place archive of a microsoft 365 mailbox, read only, over the graph beta.
//! Everything goes to the main archive by its mailbox id (from /me/settings/exchange).
//! Content in an auxiliary archive answers 308 with a Location: the fetch in the page
//! follows that itself (same graph host, the page checks where it ended).
//! Well-known names like "inbox" do not work in the archive, only folder ids.

use std::fmt;

use anyhow::{Result, bail};
use outlook_core::{Folder, MessageBody, MessageSummary};
use serde_json::Value;
use session::FetchRequest;

use crate::api::{MailApi, http_status};
use crate::parse::{clean_field, parse_body, parse_folder_tree, parse_messages};

/// the folder ids of archive mails in our types start with this, so the app knows them
pub const FOLDER_PREFIX: &str = "archive:";
const MAX_ID: usize = 1024;
const FOLDERS_PAGE: u32 = 250;
const MESSAGES_PAGE: u32 = 100;
const FOLDER_FIELDS: &str = "id,displayName,childFolderCount,totalItemCount,unreadItemCount";
const MESSAGE_FIELDS: &str = "id,subject,bodyPreview,receivedDateTime,isRead,from,flag,\
     hasAttachments,conversationId,categories,importance,toRecipients,isDraft";

/// The archive api said no (no permission, not there, the preview is off...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveRefused {
    pub status: u16,
}

impl fmt::Display for ArchiveRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self.status {
            401 | 403 => "the server does not allow this app to read the archive",
            404 => "the archive or this folder was not found",
            308 => "the archive sent a redirect that could not be followed",
            _ => "the archive api refused the request",
        };
        write!(f, "{why} (http {})", self.status)
    }
}

impl std::error::Error for ArchiveRefused {}

fn refused(e: anyhow::Error) -> anyhow::Error {
    match http_status(&e) {
        Some(s @ (308 | 400 | 401 | 403 | 404 | 405 | 501)) => {
            anyhow::Error::new(ArchiveRefused { status: s }).context(format!("{e:#}"))
        }
        _ => e,
    }
}

/// The status when the archive api refused, for a clear line in the ui.
pub fn refused_status(e: &anyhow::Error) -> Option<u16> {
    e.chain()
        .find_map(|c| c.downcast_ref::<ArchiveRefused>())
        .map(|r| r.status)
}

/// One path segment: a mailbox or folder id. Letters, digits and `-_.~:@=` stay (all
/// fine in a path), the rest is encoded. Empty, too long or odd ids are refused.
fn segment(id: &str) -> Result<String> {
    if id.is_empty() || id.len() > MAX_ID || id == "." || id == ".." {
        bail!("not a valid archive id");
    }
    if id.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("not a valid archive id");
    }
    Ok(id
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b':'
            | b'@'
            | b'=' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect())
}

fn base(archive: &str) -> Result<String> {
    Ok(format!(
        "{}beta/users/{}/mailFolders",
        session::GRAPH,
        segment(archive)?
    ))
}

/// The id of the archive mailbox out of the exchange settings, None when there is none.
pub fn parse_archive_id(v: &Value) -> Option<String> {
    let id = clean_field(v, "inPlaceArchiveMailboxId", 200);
    let id = id.trim();
    (!id.is_empty() && segment(id).is_ok()).then(|| id.to_owned())
}

/// The id of the in-place archive mailbox (see also org::archive_mailbox_id).
pub async fn mailbox_id(api: &impl MailApi) -> Result<Option<String>> {
    let path = format!("{}beta/me/settings/exchange", session::GRAPH);
    let v = api
        .request(FetchRequest::get(path))
        .await
        .map_err(refused)?
        .unwrap_or(Value::Null);
    Ok(parse_archive_id(&v))
}

/// The archive folder id inside our folder id ("archive:AAMk.." to "AAMk..").
pub fn folder_key(folder_id: &str) -> &str {
    folder_id.strip_prefix(FOLDER_PREFIX).unwrap_or(folder_id)
}

/// Folder list json into folders with their child count. The ids get the prefix, the
/// parent is the prefixed parent id.
pub fn parse_archive_folders(v: &Value, parent: Option<&str>) -> Result<Vec<(Folder, u32)>> {
    let parent = parent.map(|p| format!("{FOLDER_PREFIX}{}", folder_key(p)));
    Ok(parse_folder_tree(v, parent.as_deref())?
        .into_iter()
        .filter(|(f, _)| f.id.len() <= MAX_ID)
        .map(|(mut f, kids)| {
            f.id = format!("{FOLDER_PREFIX}{}", f.id);
            if f.name.trim().is_empty() {
                f.name = "(no name)".into();
            }
            (f, kids)
        })
        .collect())
}

/// The folders under `parent` (None: the top of the archive).
pub async fn folders(
    api: &impl MailApi,
    archive: &str,
    parent: Option<&str>,
) -> Result<Vec<(Folder, u32)>> {
    let path = match parent {
        None => format!(
            "{}?$top={FOLDERS_PAGE}&$select={FOLDER_FIELDS}",
            base(archive)?
        ),
        Some(p) => format!(
            "{}/{}/childFolders?$top={FOLDERS_PAGE}&$select={FOLDER_FIELDS}",
            base(archive)?,
            segment(folder_key(p))?
        ),
    };
    let v = api
        .request(FetchRequest::get(path))
        .await
        .map_err(refused)?
        .unwrap_or(Value::Null);
    parse_archive_folders(&v, parent)
}

/// The newest mails of an archive folder. Their folder id is the prefixed one.
pub async fn messages(
    api: &impl MailApi,
    archive: &str,
    folder_id: &str,
) -> Result<Vec<MessageSummary>> {
    let path = format!(
        "{}/{}/messages?$top={MESSAGES_PAGE}&$orderby=receivedDateTime%20desc&$select={MESSAGE_FIELDS}",
        base(archive)?,
        segment(folder_key(folder_id))?
    );
    let v = api
        .request(FetchRequest::get(path))
        .await
        .map_err(refused)?
        .unwrap_or(Value::Null);
    let id = format!("{FOLDER_PREFIX}{}", folder_key(folder_id));
    parse_messages(&v, &id)
}

/// The full text of one archive mail.
pub async fn body(
    api: &impl MailApi,
    archive: &str,
    folder_id: &str,
    message_id: &str,
) -> Result<MessageBody> {
    let path = format!(
        "{}/{}/messages/{}?$select=body,from,toRecipients,ccRecipients,bccRecipients",
        base(archive)?,
        segment(folder_key(folder_id))?,
        segment(message_id)?
    );
    let v = api
        .request(FetchRequest::get(path))
        .await
        .map_err(refused)?
        .unwrap_or(Value::Null);
    if !v.is_object() {
        bail!("the archive gave no mail");
    }
    Ok(parse_body(&v, message_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;
    use serde_json::json;

    const ARCH: &str = "MBX:f10964a6@a7809c93";

    #[test]
    fn archive_id_from_the_settings() {
        let v = json!({"primaryMailboxId": "MBX:e0643f21@a7809c93",
                       "inPlaceArchiveMailboxId": ARCH});
        assert_eq!(parse_archive_id(&v).as_deref(), Some(ARCH));
        assert_eq!(
            parse_archive_id(&json!({"inPlaceArchiveMailboxId": ""})),
            None
        );
        assert_eq!(
            parse_archive_id(&json!({"inPlaceArchiveMailboxId": "a b"})),
            None
        );
        assert_eq!(parse_archive_id(&json!({})), None);
        assert_eq!(parse_archive_id(&Value::Null), None);
    }

    #[test]
    fn folder_list_gets_the_prefix_and_parent() {
        let v = json!({"value": [
            {"id": "AAMk1=", "displayName": "Inbox", "childFolderCount": 2, "totalItemCount": 9},
            {"id": "AAMk2=", "displayName": "", "childFolderCount": 0},
            {"displayName": "no id"}
        ]});
        let top = parse_archive_folders(&v, None).unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].0.id, "archive:AAMk1=");
        assert_eq!(top[0].0.name, "Inbox");
        assert_eq!(top[0].0.total, 9);
        assert_eq!(top[0].1, 2);
        assert_eq!(top[0].0.parent_id, None);
        assert_eq!(top[1].0.name, "(no name)");
        let kids = parse_archive_folders(&v, Some("archive:P1")).unwrap();
        assert_eq!(kids[0].0.parent_id.as_deref(), Some("archive:P1"));
        assert!(parse_archive_folders(&json!({"error": {}}), None).is_err());
    }

    #[test]
    fn segments_keep_ids_and_refuse_odd_ones() {
        assert_eq!(segment(ARCH).unwrap(), ARCH);
        assert_eq!(segment("a/b+c").unwrap(), "a%2Fb%2Bc");
        assert!(segment("").is_err());
        assert!(segment("..").is_err());
        assert!(segment("a b").is_err());
        assert!(segment(&"x".repeat(2000)).is_err());
    }

    #[test]
    fn lists_folders_and_messages_by_id() {
        let api = Routes::new(vec![
            (
                "https://graph.microsoft.com/beta/users/MBX:f10964a6@a7809c93/mailFolders/F1/messages",
                Ok(
                    json!({"value": [{"id": "m1", "subject": "Old", "isRead": true,
                    "from": {"emailAddress": {"name": "A", "address": "a@x.com"}}}]}),
                ),
            ),
            (
                "https://graph.microsoft.com/beta/users/MBX:f10964a6@a7809c93/mailFolders/F1/childFolders",
                Ok(json!({"value": [{"id": "K1", "displayName": "Kid"}]})),
            ),
            (
                "https://graph.microsoft.com/beta/users/MBX:f10964a6@a7809c93/mailFolders?",
                Ok(json!({"value": [{"id": "F1", "displayName": "Inbox", "childFolderCount": 1}]})),
            ),
        ]);
        let top = block_on(folders(&api, ARCH, None)).unwrap();
        assert_eq!(top[0].0.id, "archive:F1");
        let kids = block_on(folders(&api, ARCH, Some("archive:F1"))).unwrap();
        assert_eq!(kids[0].0.parent_id.as_deref(), Some("archive:F1"));
        let list = block_on(messages(&api, ARCH, "archive:F1")).unwrap();
        assert_eq!(list[0].folder_id, "archive:F1");
        assert_eq!(list[0].from_address, "a@x.com");
        assert!(list[0].is_read);
    }

    #[test]
    fn a_refusal_is_typed() {
        let api = Routes::new(vec![("https://graph.microsoft.com/beta/", Err(403))]);
        let e = block_on(folders(&api, ARCH, None)).unwrap_err();
        assert_eq!(refused_status(&e), Some(403));
        let e = block_on(mailbox_id(&api)).unwrap_err();
        assert_eq!(refused_status(&e), Some(403));
        let none = Routes::new(vec![]);
        // a 404 route of the fake: also typed
        let e = block_on(messages(&none, ARCH, "archive:F")).unwrap_err();
        assert_eq!(refused_status(&e), Some(404));
    }
}
