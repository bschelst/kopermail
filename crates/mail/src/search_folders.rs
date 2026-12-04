// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Search folders on the exchange server, made through graph under the well-known
//! "searchfolders" folder, so outlook for windows shows them too. Their mails are read
//! with the same list call as a normal folder.

use std::collections::HashMap;

use anyhow::{Context as _, Result, bail};
use outlook_core::MessageSummary;
use serde_json::{Value, json};
use session::{FetchRequest, Method};

use crate::api::{MailApi, http_status};
use crate::parse::{field, parse_messages};

/// addresses or words in one filter
const MAX_TERMS: usize = 10;
const MAX_TERM_LEN: usize = 254;
const MAX_NAME: usize = 120;

/// What a server search folder looks for. Only what graph can filter on is here,
/// the other templates run on the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerFilter {
    Unread,
    Flagged,
    UnreadOrFlagged,
    Important,
    /// sender is one of these addresses
    From(Vec<String>),
    Attachments,
    Categorized,
    /// any of the words in the subject (graph can not filter on the body)
    SubjectWords(Vec<String>),
}

/// A string as an OData literal: in single quotes, a quote in it doubled.
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn terms(list: &[String]) -> Result<Vec<String>> {
    let out: Vec<String> = list
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .take(MAX_TERMS)
        .map(str::to_owned)
        .collect();
    if out.is_empty() {
        bail!("the search folder has nothing to search for");
    }
    if out
        .iter()
        .any(|t| t.chars().count() > MAX_TERM_LEN || t.chars().any(char::is_control))
    {
        bail!("a search term is too long or has odd characters");
    }
    Ok(out)
}

/// The filterQuery of a search folder.
pub fn filter_query(f: &ServerFilter) -> Result<String> {
    Ok(match f {
        ServerFilter::Unread => "isRead eq false".into(),
        ServerFilter::Flagged => "flag/flagStatus eq 'flagged'".into(),
        ServerFilter::UnreadOrFlagged => "isRead eq false or flag/flagStatus eq 'flagged'".into(),
        ServerFilter::Important => "importance eq 'high'".into(),
        ServerFilter::Attachments => "hasAttachments eq true".into(),
        ServerFilter::Categorized => "categories/any()".into(),
        ServerFilter::From(list) => terms(list)?
            .iter()
            .map(|a| {
                format!(
                    "from/emailAddress/address eq {}",
                    literal(&a.to_lowercase())
                )
            })
            .collect::<Vec<_>>()
            .join(" or "),
        ServerFilter::SubjectWords(list) => terms(list)?
            .iter()
            .map(|w| format!("contains(subject, {})", literal(w)))
            .collect::<Vec<_>>()
            .join(" or "),
    })
}

fn graph(path: &str) -> String {
    format!("{}v1.0/me/mailFolders/{path}", session::GRAPH)
}

fn req(method: Method, path: String, body: Option<Value>) -> FetchRequest {
    FetchRequest {
        method,
        body,
        ..FetchRequest::get(path)
    }
}

/// A server folder id: the base64 characters exchange uses, as one path segment.
fn safe_id(id: &str) -> Result<String> {
    let ok = !id.is_empty()
        && id.len() <= 512
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_=+/".contains(c));
    if !ok {
        bail!("not a folder id");
    }
    Ok(crate::sync::encode_segment(id))
}

fn id_of(v: &Value) -> Result<String> {
    let id = field(v, "id")
        .and_then(Value::as_str)
        .context("the server gave no folder id")?;
    safe_id(id)?;
    Ok(id.to_owned())
}

/// Make the folder on the server, searching the whole mailbox. Gives its id.
pub async fn create(api: &impl MailApi, name: &str, filter: &ServerFilter) -> Result<String> {
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    if name.is_empty() {
        bail!("a search folder needs a name");
    }
    let query = filter_query(filter)?;
    // the real id of the top of the mailbox, the docs do not say sourceFolderIds takes
    // a well-known name
    let root = api
        .request(FetchRequest::get(graph("msgfolderroot?$select=id")))
        .await?
        .context("the server gave no mailbox root")?;
    let root = id_of(&root)?;
    let body = json!({
        "@odata.type": "microsoft.graph.mailSearchFolder",
        "displayName": name,
        "includeNestedFolders": true,
        "sourceFolderIds": [root],
        "filterQuery": query,
    });
    let v = api
        .request(req(
            Method::Post,
            graph("searchfolders/childFolders"),
            Some(body),
        ))
        .await?
        .context("the server gave no new search folder back")?;
    let id = id_of(&v)?;
    tracing::info!("search folder made on the server");
    Ok(id)
}

/// Remove it from the server. Already gone (404) is fine.
pub async fn delete(api: &impl MailApi, id: &str) -> Result<()> {
    let path = graph(&safe_id(id)?);
    match api.request(req(Method::Delete, path, None)).await {
        Err(e) if gone(&e) => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Ok(()),
    }
}

/// The server has no such folder (anymore): exchange drops unused ones after 45 days.
pub fn gone(e: &anyhow::Error) -> bool {
    http_status(e) == Some(404)
}

/// The newest mails of a server search folder. Each keeps the folder it really is in.
pub async fn messages(api: &impl MailApi, id: &str, top: u32) -> Result<Vec<MessageSummary>> {
    safe_id(id)?;
    let path = crate::sync::messages_path(id, top.clamp(1, store::MAX_PAGE));
    let body = crate::sync::list_json(api, &path).await?;
    let parents: HashMap<String, String> = field(&body, "value")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|m| {
                    let id = field(m, "Id")?.as_str()?;
                    let parent = field(m, "ParentFolderId")?.as_str()?;
                    Some((id.to_owned(), parent.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut list = parse_messages(&body, "")?;
    for m in &mut list {
        if let Some(p) = parents.get(&m.id) {
            m.folder_id = p.chars().take(512).collect();
        }
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;

    #[test]
    fn filters_are_odata_and_quotes_are_doubled() {
        assert_eq!(
            filter_query(&ServerFilter::Unread).unwrap(),
            "isRead eq false"
        );
        assert_eq!(
            filter_query(&ServerFilter::UnreadOrFlagged).unwrap(),
            "isRead eq false or flag/flagStatus eq 'flagged'"
        );
        assert_eq!(
            filter_query(&ServerFilter::From(vec![
                "O'Brien@X.com".into(),
                " b@y.org ".into()
            ]))
            .unwrap(),
            "from/emailAddress/address eq 'o''brien@x.com' or from/emailAddress/address eq 'b@y.org'"
        );
        assert_eq!(
            filter_query(&ServerFilter::SubjectWords(vec!["it's".into()])).unwrap(),
            "contains(subject, 'it''s')"
        );
        assert_eq!(
            filter_query(&ServerFilter::Categorized).unwrap(),
            "categories/any()"
        );
        assert!(filter_query(&ServerFilter::From(vec!["  ".into()])).is_err());
        assert!(filter_query(&ServerFilter::SubjectWords(vec!["a\nb".into()])).is_err());
        assert!(filter_query(&ServerFilter::SubjectWords(vec!["x".repeat(300)])).is_err());
    }

    #[test]
    fn create_finds_the_root_then_posts_under_searchfolders() {
        let api = Routes::new(vec![
            (
                "https://graph.microsoft.com/v1.0/me/mailFolders/msgfolderroot",
                Ok(json!({"id": "ROOT=="})),
            ),
            (
                "https://graph.microsoft.com/v1.0/me/mailFolders/searchfolders/childFolders",
                Ok(json!({"id": "SF1"})),
            ),
        ]);
        let id = block_on(create(&api, " Unread mail ", &ServerFilter::Unread)).unwrap();
        assert_eq!(id, "SF1");
        let calls = api.calls.lock().unwrap();
        assert_eq!(calls[1].method, Method::Post);
        let body = calls[1].body.clone().unwrap();
        assert_eq!(body["displayName"], "Unread mail");
        assert_eq!(body["sourceFolderIds"][0], "ROOT==");
        assert_eq!(body["includeNestedFolders"], true);
        assert_eq!(body["filterQuery"], "isRead eq false");
    }

    #[test]
    fn a_refused_create_is_an_error_and_a_gone_delete_is_not() {
        let api = Routes::new(vec![("https://graph.microsoft.com/", Err(403))]);
        assert!(block_on(create(&api, "x", &ServerFilter::Unread)).is_err());
        let api = Routes::new(vec![("https://graph.microsoft.com/", Err(404))]);
        assert!(block_on(delete(&api, "SF1")).is_ok());
        assert!(block_on(delete(&api, "../x")).is_err());
    }

    #[test]
    fn messages_keep_their_real_folder() {
        let api = Routes::new(vec![(
            "/api/beta/me/mailfolders/SF1/messages",
            Ok(json!({"value": [
                {"Id": "M1", "Subject": "hi", "ParentFolderId": "INBOX", "IsRead": false},
                {"Id": "M2", "Subject": "yo"}
            ]})),
        )]);
        let list = block_on(messages(&api, "SF1", 50)).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].folder_id, "INBOX");
        assert_eq!(list[1].folder_id, "");
        let api = Routes::new(vec![]);
        let e = block_on(messages(&api, "SF1", 50)).unwrap_err();
        assert!(gone(&e));
    }
}
