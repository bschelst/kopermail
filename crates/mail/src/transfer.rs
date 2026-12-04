// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Whole mails in and out of a folder, for the .pst export and the copy out of a .pst:
//! the mails of a folder page by page, and a mime mail put into a folder as it is.

use anyhow::{Context, Result};
use base64::Engine as _;
use outlook_core::MessageSummary;
use serde_json::json;
use session::Method;

use crate::actions::req;
use crate::api::MailApi;
use crate::parse::parse_messages;
use crate::sync::{API, encode_segment, list_json, messages_path};

/// One page of the mails of a folder, newest first: `top` from `skip` on.
pub async fn page(api: &impl MailApi, folder_id: &str, top: u32, skip: u32) -> Result<Vec<MessageSummary>> {
    let mut path = messages_path(folder_id, top.clamp(1, 200));
    if skip > 0 {
        path.push_str(&format!("&$skip={skip}"));
    }
    let v = list_json(api, &path).await?;
    parse_messages(&v, folder_id)
}

/// A whole mime mail into a folder, read and flag state with it. Only an imap or pop
/// account knows this path: the outlook web api has no way to put a mime mail in a folder.
pub async fn put_mime(api: &impl MailApi, folder_id: &str, mime: &[u8], read: bool, flagged: bool) -> Result<()> {
    let path = format!("{API}/mailfolders/{}/x-import", encode_segment(folder_id));
    let body = json!({
        "Mime": base64::engine::general_purpose::STANDARD.encode(mime),
        "IsRead": read,
        "Flagged": flagged,
    });
    api.request(req(Method::Post, path, Some(body))).await.context("the account did not take the mail")?;
    Ok(())
}
