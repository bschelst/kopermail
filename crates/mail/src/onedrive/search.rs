// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The parts of OneDrive that /me/drive/recent and /me/drive/sharedWithMe gave, through
//! the microsoft search api now (those two stop giving data after november 2026).
//! Also the "browse by" lists (people, meetings, media) and the followed sites.
//! Search on files is for work or school accounts only, outlook.com has none.

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use session::{FetchRequest, Method};

use super::{DriveFile, parse_items, text};
use crate::api::MailApi;

/// how many hits one search asks
const PAGE: u64 = 200;
/// photos and videos, by extension (the FileType of the search index)
const MEDIA: [&str; 14] = [
    "jpg", "jpeg", "png", "gif", "heic", "heif", "bmp", "webp", "tif", "tiff", "mp4", "mov", "m4v",
    "avi",
];

/// A site you follow, for quick access.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Site {
    /// "host,guid,guid" as graph gives it
    pub id: String,
    pub name: String,
    pub url: String,
}

/// One person in "people": who shared or owns files with you, and how many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub files: usize,
}

/// A value as a KQL phrase in quotes. Control chars make it no value at all, quotes
/// and backslashes are dropped (kql has no escape for them in a phrase).
pub fn kql_phrase(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.len() > 400 || s.chars().any(char::is_control) {
        return None;
    }
    let clean: String = s.chars().filter(|c| !matches!(c, '"' | '\\')).collect();
    (!clean.trim().is_empty()).then(|| format!("\"{clean}\""))
}

/// A mail address that can go into a query: one @, a dot in the domain, no spaces.
fn valid_address(a: &str) -> bool {
    a.len() <= 254
        && a.split_once('@').is_some_and(|(u, d)| {
            !u.is_empty() && d.contains('.') && !d.contains('@') && !d.starts_with('.')
        })
        && !a
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\' | '(' | ')'))
}

/// The search request for files: kql, newest change first.
fn files_request(kql: &str) -> Value {
    json!({"requests": [{
        "entityTypes": ["driveItem"],
        "query": {"queryString": kql},
        "from": 0,
        "size": PAGE,
        "sortProperties": [{"name": "LastModifiedTime", "isDescending": true}],
    }]})
}

/// The hits of a search answer as files. The file sits in `resource`; when it has no
/// id the hitId is the item id. Folders and bad links are left out.
pub(crate) fn parse_hits(v: &Value) -> Vec<DriveFile> {
    let resources: Vec<Value> = v
        .pointer("/value/0/hitsContainers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("hits").and_then(Value::as_array))
        .flatten()
        .filter_map(|h| {
            let mut r = h.get("resource")?.clone();
            if r.get("id").is_none()
                && let (Some(id), Some(o)) = (h.get("hitId").cloned(), r.as_object_mut())
            {
                o.insert("id".into(), id);
            }
            Some(r)
        })
        .collect();
    parse_items(&json!({ "value": resources }), false)
        .into_iter()
        .map(|mut f| {
            // the index gives "Ann Smith;Provisioning User": the first is the person
            for s in [&mut f.owner, &mut f.by] {
                if let Some((first, _)) = s.split_once(';') {
                    *s = first.trim().to_owned();
                }
            }
            if f.location.is_empty() {
                f.location = site_of_url(&f.url);
            }
            f
        })
        .collect()
}

/// The site name from a sharepoint address (".../sites/Finance/..." gives "Finance").
fn site_of_url(url: &str) -> String {
    let mut parts = url.split('/');
    while let Some(p) = parts.next() {
        if p == "sites" || p == "teams" {
            return parts
                .next()
                .map(|s| s.replace("%20", " "))
                .unwrap_or_default();
        }
    }
    String::new()
}

/// A file by its name is a photo or a video.
pub fn is_media(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| MEDIA.contains(&e.to_ascii_lowercase().as_str()))
}

/// The people of the files shared with you: the owner, else who changed it last, most
/// files first.
pub fn group_by_person(files: &[DriveFile]) -> Vec<Person> {
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for f in files {
        let who = person_of(f);
        if !who.is_empty() {
            *counts.entry(who.to_owned()).or_default() += 1;
        }
    }
    let mut out: Vec<Person> = counts
        .into_iter()
        .map(|(name, files)| Person { name, files })
        .collect();
    out.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Who a shared file belongs to, for "people".
pub fn person_of(f: &DriveFile) -> &str {
    if f.owner.is_empty() { &f.by } else { &f.owner }
}

/// A 401 or 403 means the sign-in has no right for this, say that short.
fn refused(e: anyhow::Error, what: &str) -> anyhow::Error {
    match crate::api::http_status(&e) {
        Some(401 | 403) => anyhow!("{what}: the sign-in of this account does not allow it"),
        Some(400) => anyhow!("{what}: the search service did not take the query"),
        _ => e.context(what.to_owned()),
    }
}

async fn search_files(api: &impl MailApi, kql: &str, what: &str) -> Result<Vec<DriveFile>> {
    let req = FetchRequest {
        method: Method::Post,
        body: Some(files_request(kql)),
        ..FetchRequest::get(format!("{}v1.0/search/query", session::GRAPH))
    };
    let v = api
        .request(req)
        .await
        .map_err(|e| refused(e, what))?
        .context("the search gave an empty answer")?;
    Ok(parse_hits(&v))
}

/// The own address of the account (for "shared with me").
pub async fn my_address(api: &impl MailApi) -> Result<String> {
    let v = api
        .request(FetchRequest::get(format!(
            "{}v1.0/me?$select=mail,userPrincipalName",
            session::GRAPH
        )))
        .await?
        .context("graph gave no profile")?;
    [text(&v, "/mail"), text(&v, "/userPrincipalName")]
        .into_iter()
        .find(|a| valid_address(a))
        .context("no usable address for this account")
}

/// "path:" on the own OneDrive address, only for an https address.
fn path_clause(drive_url: &str) -> Option<String> {
    drive_url
        .starts_with("https://")
        .then(|| kql_phrase(drive_url))
        .flatten()
        .map(|p| format!("path:{p}"))
}

/// Home: your own documents and the ones shared with you, latest change first.
pub async fn recent(api: &impl MailApi, drive_url: &str, me: &str) -> Result<Vec<DriveFile>> {
    let mut scope: Vec<String> = path_clause(drive_url).into_iter().collect();
    if valid_address(me)
        && let Some(a) = kql_phrase(me)
    {
        scope.push(format!("SharedWithUsersOWSUSER:{a}"));
    }
    if scope.is_empty() {
        bail!("no OneDrive address to search in");
    }
    let kql = format!("isDocument=true AND ({})", scope.join(" OR "));
    let mut list = search_files(api, &kql, "recent files").await?;
    for f in &mut list {
        f.shared = !drive_url.is_empty() && !f.url.starts_with(drive_url);
    }
    Ok(list)
}

/// Shared with you: files somebody shared with you by name ("specific people").
pub async fn shared_with_me(api: &impl MailApi, me: &str) -> Result<Vec<DriveFile>> {
    let addr = valid_address(me)
        .then(|| kql_phrase(me))
        .flatten()
        .context("no usable address for this account")?;
    let kql = format!("isDocument=true AND SharedWithUsersOWSUSER:{addr}");
    let mut list = search_files(api, &kql, "shared files").await?;
    for f in &mut list {
        f.shared = true;
    }
    Ok(list)
}

/// Media: the photos and videos in your own OneDrive.
pub async fn media(api: &impl MailApi, drive_url: &str) -> Result<Vec<DriveFile>> {
    let path = path_clause(drive_url).context("the address of your OneDrive is not known")?;
    let types: Vec<String> = MEDIA.iter().map(|t| format!("filetype:{t}")).collect();
    let kql = format!("{path} AND ({})", types.join(" OR "));
    let list = search_files(api, &kql, "photos and videos").await?;
    Ok(list.into_iter().filter(|f| is_media(&f.name)).collect())
}

/// Meetings: teams puts the recordings of your meetings in the Recordings folder of
/// your OneDrive. No such folder: nothing recorded yet.
pub async fn recordings(api: &impl MailApi) -> Result<Vec<DriveFile>> {
    let path = format!(
        "{}v1.0/me/drive/root:/Recordings:/children?$top=200",
        session::GRAPH
    );
    match api.request(FetchRequest::get(path)).await {
        Ok(v) => {
            let mut list = parse_items(&v.unwrap_or(Value::Null), false);
            list.sort_by_key(|f| std::cmp::Reverse(f.modified));
            Ok(list)
        }
        Err(e) if crate::api::http_status(&e) == Some(404) => Ok(Vec::new()),
        Err(e) => Err(refused(e, "meeting recordings")),
    }
}

/// A site id as graph gives them: "host,guid,guid".
pub fn safe_site_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 300
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '.' | '-'))
}

pub(crate) fn parse_sites(v: &Value) -> Vec<Site> {
    let Some(items) = v.get("value").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .filter_map(|it| {
            let id = text(it, "/id");
            let url = crate::format::safe_link(&text(it, "/webUrl"))?;
            if !safe_site_id(&id) || !url.starts_with("https://") || !seen.insert(id.clone()) {
                return None;
            }
            let name = [text(it, "/displayName"), text(it, "/name")]
                .into_iter()
                .find(|n| !n.trim().is_empty())
                .unwrap_or_else(|| site_of_url(&url));
            Some(Site { id, name, url })
        })
        .take(100)
        .collect()
}

/// Quick access: the sharepoint sites you follow.
pub async fn followed_sites(api: &impl MailApi) -> Result<Vec<Site>> {
    let v = api
        .request(FetchRequest::get(format!(
            "{}v1.0/me/followedSites?$select=id,displayName,name,webUrl",
            session::GRAPH
        )))
        .await
        .map_err(|e| refused(e, "followed sites"))?
        .unwrap_or(Value::Null);
    let mut sites = parse_sites(&v);
    sites.sort_by_key(|s| s.name.to_lowercase());
    Ok(sites)
}

/// The top of the document library of a site, folders first. Deeper folders go
/// through `children` (their items carry the drive id).
pub async fn site_root(api: &impl MailApi, site: &Site) -> Result<Vec<DriveFile>> {
    if !safe_site_id(&site.id) {
        bail!("this site can not be opened here");
    }
    let path = format!(
        "{}v1.0/sites/{}/drive/root/children?$top=200",
        session::GRAPH,
        crate::sync::encode_segment(&site.id)
    );
    let v = api
        .request(FetchRequest::get(path))
        .await
        .map_err(|e| refused(e, "site files"))?
        .context("the site gave an empty answer")?;
    let mut list = parse_items(&v, true);
    list.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(name: &str, url: &str, owner: &str, by: &str) -> Value {
        json!({"hitId": format!("id-{name}"), "resource": {
            "@odata.type": "#microsoft.graph.driveItem",
            "name": name, "webUrl": url,
            "lastModifiedDateTime": "2026-11-20T10:00:00Z",
            "createdBy": {"user": {"displayName": owner}},
            "lastModifiedBy": {"user": {"displayName": by}},
            "parentReference": {"driveId": "b!abc", "siteId": "x"}
        }})
    }

    fn answer(hits: Vec<Value>) -> Value {
        json!({"value": [{"searchTerms": [], "hitsContainers": [
            {"total": hits.len(), "moreResultsAvailable": false, "hits": hits}
        ]}]})
    }

    #[test]
    fn kql_values_are_quoted_and_cleaned() {
        assert_eq!(
            kql_phrase("ann@contoso.com").as_deref(),
            Some("\"ann@contoso.com\"")
        );
        assert_eq!(kql_phrase("a\" OR x:\"y").as_deref(), Some("\"a OR x:y\""));
        assert_eq!(kql_phrase("back\\slash").as_deref(), Some("\"backslash\""));
        assert_eq!(kql_phrase("line\nbreak"), None);
        assert_eq!(kql_phrase("\"\""), None);
        assert_eq!(kql_phrase("   "), None);
        assert!(valid_address("ann@contoso.com"));
        assert!(!valid_address("ann@contoso.com OR x"));
        assert!(!valid_address("a\"b@c.com"));
        assert!(!valid_address("nobody"));
        assert_eq!(
            path_clause("https://contoso-my.sharepoint.com/personal/ann/Documents").as_deref(),
            Some("path:\"https://contoso-my.sharepoint.com/personal/ann/Documents\"")
        );
        assert_eq!(path_clause("javascript:x"), None);
    }

    #[test]
    fn hits_become_files_and_group_by_person() {
        let v = answer(vec![
            hit(
                "Plan.docx",
                "https://c.sharepoint.com/sites/Finance/Plan.docx",
                "Ann;Provisioning User",
                "Bob",
            ),
            hit(
                "Budget.xlsx",
                "https://c.sharepoint.com/sites/Finance/Budget.xlsx",
                "Ann",
                "Ann",
            ),
            hit(
                "Deck.pptx",
                "https://c-my.sharepoint.com/personal/walt/Deck.pptx",
                "",
                "Walter",
            ),
            hit("bad.pdf", "javascript:alert(1)", "Eve", "Eve"),
            json!({"hitId": "f", "resource": {"name": "Folder", "folder": {},
                   "webUrl": "https://c.sharepoint.com/sites/x/f"}}),
        ]);
        let files = parse_hits(&v);
        assert_eq!(files.len(), 3, "no bad link, no folder");
        assert_eq!(files[0].owner, "Ann", "the part before ; is the person");
        assert_eq!(files[0].item_id, "id-Plan.docx", "hitId is the item id");
        assert_eq!(files[0].drive_id, "b!abc");
        assert_eq!(files[0].location, "Finance");
        assert!(files[0].modified > 0);
        let people = group_by_person(&files);
        assert_eq!(
            people,
            vec![
                Person {
                    name: "Ann".into(),
                    files: 2
                },
                Person {
                    name: "Walter".into(),
                    files: 1
                },
            ]
        );
        assert!(parse_hits(&json!({})).is_empty());
    }

    #[test]
    fn media_is_photos_and_videos() {
        assert!(is_media("IMG_0001.HEIC"));
        assert!(is_media("trip.mp4"));
        assert!(!is_media("Plan.docx"));
        assert!(!is_media("jpg"));
        let v = answer(vec![
            hit(
                "a.jpg",
                "https://c-my.sharepoint.com/personal/a/a.jpg",
                "A",
                "A",
            ),
            hit(
                "b.docx",
                "https://c-my.sharepoint.com/personal/a/b.docx",
                "A",
                "A",
            ),
        ]);
        let only: Vec<_> = parse_hits(&v)
            .into_iter()
            .filter(|f| is_media(&f.name))
            .collect();
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].name, "a.jpg");
    }

    #[test]
    fn followed_sites_parse_and_skip_bad_ones() {
        let v = json!({"value": [
            {"id": "c.sharepoint.com,1111-22,3333-44", "displayName": "Finance",
             "webUrl": "https://c.sharepoint.com/sites/Finance"},
            {"id": "c.sharepoint.com,1111-22,3333-44", "displayName": "Twice",
             "webUrl": "https://c.sharepoint.com/sites/Finance"},
            {"id": "c.sharepoint.com,5,6", "name": "",
             "webUrl": "https://c.sharepoint.com/sites/Legal%20Team"},
            {"id": "../../me", "displayName": "Evil", "webUrl": "https://c.sharepoint.com/x"},
            {"id": "c.sharepoint.com,7,8", "displayName": "Http", "webUrl": "http://c.sharepoint.com/x"}
        ]});
        let sites = parse_sites(&v);
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].name, "Finance");
        assert_eq!(sites[1].name, "Legal Team", "name from the address");
        assert!(safe_site_id("c.sharepoint.com,1,2"));
        assert!(!safe_site_id("a/b"));
        assert!(!safe_site_id(""));
    }

    #[test]
    fn the_request_asks_newest_first() {
        let r = files_request("isDocument=true");
        assert_eq!(r["requests"][0]["entityTypes"][0], "driveItem");
        assert_eq!(
            r["requests"][0]["sortProperties"][0]["name"],
            "LastModifiedTime"
        );
        assert_eq!(r["requests"][0]["sortProperties"][0]["isDescending"], true);
    }
}
