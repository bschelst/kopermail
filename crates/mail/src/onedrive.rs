// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! OneDrive through microsoft graph: the files you used lately. Only read; a file opens
//! in the browser (Word, Excel... on the web), nothing is downloaded here.

use anyhow::{Context as _, Result, bail};
use serde_json::Value;
use session::FetchRequest;

use crate::api::MailApi;

pub mod search;

/// at most this many files in the list
const MAX_FILES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DriveFile {
    pub name: String,
    /// where it opens in the browser
    pub url: String,
    /// unix seconds of the last change, 0 when unknown
    pub modified: i64,
    /// who changed it last
    pub by: String,
    /// "Word", "Excel", "PowerPoint", "PDF" or "Other", from the name
    pub kind: &'static str,
    pub size: u64,
    /// where the bytes are: the drive and the item in it (a shared file is in the
    /// drive of whoever shared it)
    pub drive_id: String,
    pub item_id: String,
    /// the folder or site it is in ("WorkersCouncil_BE"), empty when unknown
    pub location: String,
    /// whose file it is
    pub owner: String,
    /// a folder (only in "my files"), a click opens it
    pub folder: bool,
    /// in the drive of somebody else: shared with you
    pub shared: bool,
}

/// A drive or item id as graph gives them, nothing that could leave its path segment.
fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 300
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "!-_.".contains(c))
}

/// files bigger than this open in the browser only (the page gives at most this much)
pub const MAX_OPEN_BYTES: u64 = 6 * 1024 * 1024;

/// The kind of a file by its extension, for the filter chips.
pub fn kind_of(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "doc" | "docx" | "docm" | "odt" | "rtf" => "Word",
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" => "Excel",
        "ppt" | "pptx" | "pptm" | "odp" => "PowerPoint",
        "pdf" => "PDF",
        _ => "Other",
    }
}

fn text(v: &Value, path: &str) -> String {
    v.pointer(path)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}

fn first_text(it: &Value, paths: &[&str]) -> String {
    paths
        .iter()
        .map(|p| text(it, p))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

pub(crate) fn parse_files(v: &Value) -> Vec<DriveFile> {
    parse_items(v, false)
}

/// The items of an answer; folders only when asked (my files), recent has none.
pub(crate) fn parse_items(v: &Value, keep_folders: bool) -> Vec<DriveFile> {
    let Some(items) = v.get("value").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|it| {
            // a file shared with you has its facts in remoteItem
            let name = text(it, "/name");
            let url = crate::format::safe_link(&text(it, "/webUrl"))?;
            let folder = it.get("folder").is_some() || it.pointer("/remoteItem/folder").is_some();
            if name.is_empty() || (folder && !keep_folders) {
                return None;
            }
            let modified = [
                "/lastModifiedDateTime",
                "/remoteItem/lastModifiedDateTime",
                "/fileSystemInfo/lastModifiedDateTime",
                "/remoteItem/fileSystemInfo/lastModifiedDateTime",
            ]
            .iter()
            .find_map(|p| it.pointer(p))
            .and_then(Value::as_str)
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map_or(0, |t| t.timestamp());
            let by = first_text(
                it,
                &[
                    "/lastModifiedBy/user/displayName",
                    "/remoteItem/lastModifiedBy/user/displayName",
                    "/createdBy/user/displayName",
                    "/remoteItem/createdBy/user/displayName",
                    "/remoteItem/shared/sharedBy/user/displayName",
                ],
            );
            let owner = first_text(
                it,
                &[
                    "/remoteItem/shared/owner/user/displayName",
                    "/shared/owner/user/displayName",
                    "/remoteItem/createdBy/user/displayName",
                    "/createdBy/user/displayName",
                ],
            );
            let location = first_text(
                it,
                &["/remoteItem/parentReference/name", "/parentReference/name"],
            );
            let shared = it.get("remoteItem").is_some();
            let size = it
                .pointer("/size")
                .or_else(|| it.pointer("/remoteItem/size"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let (drive_id, item_id) = if it.get("remoteItem").is_some() {
                (
                    text(it, "/remoteItem/parentReference/driveId"),
                    text(it, "/remoteItem/id"),
                )
            } else {
                (text(it, "/parentReference/driveId"), text(it, "/id"))
            };
            Some(DriveFile {
                drive_id,
                item_id,
                location,
                owner,
                folder,
                shared,
                kind: kind_of(&name),
                name,
                url,
                modified,
                by,
                size,
            })
        })
        .take(MAX_FILES)
        .collect()
}

/// The bytes of a file, through the page (graph gives a short lived download address,
/// the browser follows it). Not for big files, those open in the browser.
pub async fn download(api: &impl MailApi, f: &DriveFile) -> Result<Vec<u8>> {
    use base64::Engine as _;
    if !safe_id(&f.drive_id) || !safe_id(&f.item_id) {
        anyhow::bail!("this file can not be fetched here, open it in the browser");
    }
    if f.size > MAX_OPEN_BYTES {
        anyhow::bail!(
            "{} is too big to fetch here, open it in the browser",
            f.name
        );
    }
    let path = format!(
        "{}v1.0/drives/{}/items/{}/content",
        session::GRAPH,
        crate::sync::encode_segment(&f.drive_id),
        crate::sync::encode_segment(&f.item_id)
    );
    let text = api.raw(FetchRequest::get_binary(path)).await?;
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .context("the file came back broken")
}

/// What is in a folder of your own drive (None: the top), folders first, then by name.
pub async fn children(api: &impl MailApi, folder: Option<&DriveFile>) -> Result<Vec<DriveFile>> {
    let path = match folder {
        None => format!("{}v1.0/me/drive/root/children?$top=200", session::GRAPH),
        Some(f) => {
            if !safe_id(&f.drive_id) || !safe_id(&f.item_id) {
                bail!("this folder can not be opened here");
            }
            format!(
                "{}v1.0/drives/{}/items/{}/children?$top=200",
                session::GRAPH,
                crate::sync::encode_segment(&f.drive_id),
                crate::sync::encode_segment(&f.item_id)
            )
        }
    };
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("onedrive gave an empty answer")?;
    let mut list = parse_items(&v, true);
    list.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(list)
}

/// The web address of the own OneDrive (the "my files" of the browser), only https.
pub async fn web_url(api: &impl MailApi) -> Result<Option<String>> {
    let v = api
        .request(FetchRequest::get(format!(
            "{}v1.0/me/drive?$select=webUrl",
            session::GRAPH
        )))
        .await?
        .unwrap_or(Value::Null);
    Ok(crate::format::safe_link(&text(&v, "/webUrl")).filter(|u| u.starts_with("https://")))
}

/// The files you used lately, newest first (graph: /me/drive/recent). That one stops
/// giving data after november 2026, it stays as the fallback when search fails and
/// for outlook.com, where the search api has no files.
pub async fn recent(api: &impl MailApi) -> Result<Vec<DriveFile>> {
    let v = api
        .request(FetchRequest::get(format!(
            "{}v1.0/me/drive/recent?$top=100",
            session::GRAPH
        )))
        .await?
        .context("onedrive gave an empty answer")?;
    // the field names of one file (no values), to see what this tenant gives
    if let Some(first) = v
        .get("value")
        .and_then(Value::as_array)
        .and_then(|l| l.first())
    {
        let keys: Vec<&str> = first
            .as_object()
            .map(|o| o.keys().map(String::as_str).collect())
            .unwrap_or_default();
        tracing::debug!("onedrive item fields: {keys:?}");
    }
    let mut list = parse_files(&v);
    list.sort_by_key(|f| std::cmp::Reverse(f.modified));
    tracing::info!("onedrive: {} recent files", list.len());
    Ok(list)
}

/// What the drive page says when graph refuses a personal (outlook.com) sign-in.
pub const PERSONAL_NO_ACCESS: &str =
    lang::tk!("OneDrive for Outlook.com accounts is not reachable through this sign-in. Open it in the browser.");

/// For a personal account: a 401 or 403 of graph becomes PERSONAL_NO_ACCESS.
/// The outlook.com sign-in gives graph a MSAuth1.0 token that graph does not take
/// for drive, and the session has no other token for the files. Raw answer goes to the log.
pub fn personal_refused(e: anyhow::Error) -> anyhow::Error {
    match crate::api::http_status(&e) {
        Some(401 | 403) => {
            tracing::info!("onedrive: graph refused the personal sign-in: {e:#}");
            anyhow::Error::msg(lang::text(PERSONAL_NO_ACCESS))
        }
        _ => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn files_parse_and_get_a_kind() {
        let v = json!({"value": [
            {"name": "Plan.docx", "webUrl": "https://contoso-my.sharepoint.com/x",
             "lastModifiedDateTime": "2026-11-28T10:00:00Z",
             "lastModifiedBy": {"user": {"displayName": "Ann"}}, "size": 1200},
            {"name": "Shared.xlsx", "webUrl": "https://contoso.sharepoint.com/y",
             "remoteItem": {"lastModifiedDateTime": "2026-11-29T10:00:00Z",
                            "parentReference": {"name": "BT_ITMS_BNL"},
                            "shared": {"owner": {"user": {"displayName": "Walter"}}},
                            "lastModifiedBy": {"user": {"displayName": "Bob"}}}},
            {"name": "Folder", "webUrl": "https://x.sharepoint.com/f", "folder": {}},
            {"name": "evil.pdf", "webUrl": "javascript:alert(1)"}
        ]});
        let l = parse_files(&v);
        assert_eq!(l.len(), 2, "no folder, no bad link");
        assert_eq!(l[0].kind, "Word");
        assert_eq!(l[0].by, "Ann");
        assert_eq!(l[1].by, "Bob");
        assert_eq!(l[1].kind, "Excel");
        assert!(l[0].item_id.is_empty(), "no ids given in this test");
        assert!(l[1].modified > l[0].modified);
        assert!(!l[0].shared && l[1].shared, "remoteItem: shared with you");
        assert_eq!(l[1].location, "BT_ITMS_BNL");
        assert_eq!(l[1].owner, "Walter");
        // my files keeps the folder
        let mine = parse_items(&v, true);
        assert!(mine.iter().any(|f| f.folder && f.name == "Folder"));
        assert_eq!(kind_of("a.PDF"), "PDF");
        assert_eq!(kind_of("noext"), "Other");
    }
}
