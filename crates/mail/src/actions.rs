// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Actions on one message: open the full text, read/unread, flag, move, delete.
//! Paths follow the Graph message resource, under the /api/beta the web app uses.

use anyhow::{Context, Result};
use outlook_core::MessageBody;
use serde_json::{Value, json};
use session::{FetchRequest, Method};

use crate::api::MailApi;
use crate::parse::parse_body;
use crate::sync::{API, encode_segment};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagState {
    Flagged,
    NotFlagged,
    Complete,
}

impl FlagState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Flagged => "Flagged",
            Self::NotFlagged => "NotFlagged",
            Self::Complete => "Complete",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveTarget {
    Folder(String),
    Inbox,
    Archive,
    Junk,
    DeletedItems,
}

impl MoveTarget {
    /// well-known names work as a destination id, so no lookup is needed
    fn destination(&self) -> &str {
        match self {
            Self::Folder(id) => id,
            Self::Inbox => "inbox",
            Self::Archive => "archive",
            Self::Junk => "junkemail",
            Self::DeletedItems => "deleteditems",
        }
    }
}

pub(crate) fn message_path(id: &str) -> String {
    format!("{API}/messages/{}", encode_segment(id))
}

pub(crate) fn req(method: Method, path: String, body: Option<Value>) -> FetchRequest {
    FetchRequest {
        method,
        path,
        body,
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    }
}

/// The full mail. Html stays html (the reader renders it), text mail stays text.
pub async fn fetch_body(api: &impl MailApi, id: &str) -> Result<MessageBody> {
    let path = format!(
        "{}?$select=Body,ToRecipients,CcRecipients,BccRecipients,From",
        message_path(id)
    );
    let value = match api.request(req(Method::Get, path.clone(), None)).await {
        Ok(v) => v,
        // a body over the size the page passes on (pictures inside the html) comes cut
        // off and is no json anymore: ask it again as plain text, else it never opened
        Err(e) if format!("{e:#}").contains("not json") => {
            tracing::info!("message body too big as html, asked again as text: {e:#}");
            let text = FetchRequest {
                prefer: Some(TEXT_BODY.into()),
                ..req(Method::Get, path, None)
            };
            match api.request(text).await {
                Ok(v) => v,
                // still too big: the start of the mail with a word why, no error
                Err(e) if format!("{e:#}").contains("not json") => {
                    tracing::warn!("message body too big also as text, showing the preview");
                    let short = format!(
                        "{}?$select=BodyPreview,ToRecipients,CcRecipients,BccRecipients,From",
                        message_path(id)
                    );
                    api.request(req(Method::Get, short, None))
                        .await?
                        .map(with_preview_body)
                }
                Err(e) => return Err(e),
            }
        }
        Err(e) => return Err(e),
    }
    .context("the message came back empty")?;
    Ok(parse_body(&value, id))
}

/// A mail too big to open: its preview as the body, with what to do.
fn with_preview_body(mut v: Value) -> Value {
    let preview = v
        .get("BodyPreview")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let text = format!(
        "{preview}\n\n[This mail is too big to show here, only its start is shown. \
         Open it in Outlook on the web to see all of it.]"
    );
    if let Some(o) = v.as_object_mut() {
        o.insert("Body".into(), json!({ "ContentType": "Text", "Content": text }));
    }
    v
}

/// outlook gives the body as plain text with this header
const TEXT_BODY: &str = "outlook.body-content-type=\"text\"";

async fn patch(api: &impl MailApi, id: &str, body: Value) -> Result<()> {
    // without this outlook answers with the whole mail, body and all
    let request = FetchRequest {
        prefer: Some("return=minimal".into()),
        binary: false,
        ..req(Method::Patch, message_path(id), Some(body))
    };
    api.request(request).await?;
    Ok(())
}

pub async fn set_read(api: &impl MailApi, id: &str, read: bool) -> Result<()> {
    if api.personal() {
        return crate::owa_calls::set_read(api, id, read).await;
    }
    patch(api, id, json!({ "IsRead": read })).await
}

pub async fn set_flag(api: &impl MailApi, id: &str, state: FlagState) -> Result<()> {
    if api.personal() {
        return crate::owa_calls::set_flag(api, id, state.as_str()).await;
    }
    patch(api, id, json!({ "Flag": { "FlagStatus": state.as_str() } })).await
}

pub async fn set_categories(api: &impl MailApi, id: &str, categories: &[String]) -> Result<()> {
    let list: Vec<&str> = categories.iter().map(String::as_str).take(25).collect();
    patch(api, id, json!({ "Categories": list })).await
}

/// Focused inbox: move one message between Focused and Other.
pub async fn set_focused(api: &impl MailApi, id: &str, focused: bool) -> Result<()> {
    let class = if focused { "Focused" } else { "Other" };
    patch(api, id, json!({ "InferenceClassification": class })).await
}

/// "Always move to Focused/Other" for everything from one sender.
pub async fn always_focus(api: &impl MailApi, sender: &str, focused: bool) -> Result<()> {
    let addr = crate::compose::bare_address(sender).context("not a mail address")?;
    let body = json!({
        "ClassifyAs": if focused { "Focused" } else { "Other" },
        "SenderEmailAddress": { "Address": addr },
    });
    let path = format!("{API}/InferenceClassification/Overrides");
    api.request(req(Method::Post, path, Some(body))).await?;
    Ok(())
}

/// Who is signed in: (display name, mail address).
pub async fn me(api: &impl MailApi) -> Result<(String, String)> {
    let v = api.get_json(crate::sync::API).await?;
    let get = |k: &str| {
        crate::parse::field(&v, k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect::<String>()
    };
    let address = get("EmailAddress");
    if !is_internal_alias(&address) {
        return Ok((get("DisplayName"), address));
    }
    // a personal account signed in with an other address (bart@own.domain) gets an
    // inside address outlook_<hex>@outlook.com: the From of the last sent mail is the
    // one people see. Nothing sent yet: the inside one stays.
    let path = format!(
        "{}/mailfolders/sentitems/messages?$top=1&$select=From&$orderby=SentDateTime%20desc",
        crate::sync::API
    );
    let real = api
        .get_json(&path)
        .await
        .ok()
        .and_then(|v| {
            crate::parse::field(&v, "value")?
                .as_array()?
                .first()
                .and_then(|m| crate::parse::field(m, "From"))
                .and_then(|f| crate::parse::field(f, "EmailAddress"))
                .and_then(|e| crate::parse::field(e, "Address"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|a| a.contains('@') && a.len() <= 200 && !is_internal_alias(a));
    Ok((get("DisplayName"), real.unwrap_or(address)))
}

/// outlook_0123456789abcdef@outlook.com: the inside address of a personal account.
pub fn is_internal_alias(address: &str) -> bool {
    let a = address.to_ascii_lowercase();
    a.strip_prefix("outlook_")
        .and_then(|r| r.strip_suffix("@outlook.com"))
        .is_some_and(|hex| hex.len() >= 8 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The profile photo of the signed in user, None when there is none. A small size is
/// asked, the top bar shows it at 32 px.
pub async fn my_photo(api: &impl MailApi) -> Result<Option<Vec<u8>>> {
    let sized = format!("{}/photos/240x240/$value", crate::sync::API);
    match photo(api, sized).await {
        Ok(Some(b)) => Ok(Some(b)),
        // not every server knows the sizes, the plain photo then
        _ => photo(api, format!("{}/photo/$value", crate::sync::API)).await,
    }
}

/// The photo of somebody in the same organisation, None for outsiders and people
/// without one.
pub async fn user_photo(api: &impl MailApi, address: &str) -> Result<Option<Vec<u8>>> {
    let Some(addr) = crate::compose::bare_address(address) else {
        return Ok(None);
    };
    let enc = crate::sync::encode_segment(addr);
    let outlook = photo(api, format!("/api/beta/users/{enc}/photos/96x96/$value")).await;
    if let Ok(Some(found)) = outlook {
        return Ok(Some(found));
    }
    // the outlook route gives 404 or refuses for others on some tenants (the defender
    // proxy), also when there is a photo. graph has the same one
    if let Err(e) = &outlook {
        tracing::debug!("photo over outlook failed, trying graph: {e:#}");
    }
    let graph = format!("{}v1.0/users/{enc}/photos/96x96/$value", session::GRAPH);
    match photo(api, graph).await {
        Ok(found) => Ok(found),
        // outlook answered (no photo) and graph is not there: no photo, not a error
        // that is asked again and again
        // but a expired sign-in or a server in trouble is a failure, tried again soon,
        // not "no photo" that is kept a day
        Err(e) if outlook.is_ok() && !retry_later(&e) => {
            tracing::debug!("photo over graph: {e:#}");
            Ok(None)
        }
        // both failed: the error of outlook says more
        Err(e) => outlook.and(Err(e)),
    }
}

/// 401 and 5xx: the photo may well be there, ask again later.
fn retry_later(e: &anyhow::Error) -> bool {
    crate::api::http_status(e).is_some_and(|s| s == 401 || s >= 500)
}

async fn photo(api: &impl MailApi, path: String) -> Result<Option<Vec<u8>>> {
    use base64::Engine as _;
    const MAX_PHOTO: usize = 2 * 1024 * 1024;
    let text = match api.raw(session::FetchRequest::get_binary(path)).await {
        Ok(t) => t,
        // 404 is just "no photo"
        Err(e) if crate::api::http_status(&e) == Some(404) => {
            tracing::debug!("photo: none (404)");
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    // base64 is 4/3 of the bytes: a too big answer is not decoded at all
    if text.len() > MAX_PHOTO / 3 * 4 + 16 {
        tracing::info!("photo: too big ({} bytes of base64)", text.len());
        return Ok(None);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|e| anyhow::anyhow!("photo is no base64: {e}"))?;
    if bytes.is_empty() || bytes.len() > MAX_PHOTO {
        tracing::info!("photo: empty or too big ({} bytes)", bytes.len());
        return Ok(None);
    }
    match crate::attachments::image_type(&bytes) {
        Some(_) => Ok(Some(bytes)),
        None => {
            // a page of a proxy in place of the picture: only the size, no content in the log
            tracing::info!("photo: the answer is no picture ({} bytes)", bytes.len());
            Ok(None)
        }
    }
}

/// A moved message gets a new id on the server, that one is returned when the answer has it.
pub async fn move_to(api: &impl MailApi, id: &str, target: &MoveTarget) -> Result<Option<String>> {
    if api.personal() {
        let folder = match target {
            MoveTarget::Folder(f) => Some(f.as_str()),
            _ => None,
        };
        return crate::owa_calls::move_to(api, id, folder, target.destination()).await;
    }
    let path = format!("{}/move", message_path(id));
    let body = json!({ "DestinationId": target.destination() });
    let answer = api.request(req(Method::Post, path, Some(body))).await?;
    Ok(answer
        .as_ref()
        .and_then(|v| v.get("Id").or_else(|| v.get("id")))
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// Normal delete goes to Deleted Items like in outlook. Permanent skips that.
pub async fn delete(api: &impl MailApi, id: &str, permanent: bool) -> Result<()> {
    if permanent && api.personal() {
        crate::owa_calls::delete_for_good(api, id).await?;
    } else if permanent {
        api.request(req(Method::Delete, message_path(id), None))
            .await?;
    } else {
        move_to(api, id, &MoveTarget::DeletedItems).await?;
    }
    Ok(())
}

/// A delete that failed because the server has not the mail anymore, so it is what the
/// user wanted. A personal account says it with a 200 and a code in it. A 404 of the owa
/// service itself says nothing about the mail, that one stays a error.
pub fn delete_found_nothing(e: &anyhow::Error) -> bool {
    let why = format!("{e:#}");
    // a normal delete is a move to Deleted Items
    let service = ["DeleteItem", "MoveItem"].iter().any(|a| why.contains(&format!("owa {a} gave http ")));
    !service && (crate::api::http_status(e) == Some(404) || owa_mail_gone(e))
}

/// A personal account says the mail itself is not there. Also sure for a move: a target
/// folder that is gone has its own code, ErrorToFolderNotFound.
pub fn owa_mail_gone(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("owa refused it: ErrorItemNotFound")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Records every request and answers with a fixed value.
    #[derive(Default)]
    pub(crate) struct Recorder {
        pub calls: Mutex<Vec<FetchRequest>>,
        pub answer: Option<Value>,
    }

    impl MailApi for Recorder {
        async fn get_json(&self, _path: &str) -> Result<Value> {
            Ok(self.answer.clone().unwrap_or(Value::Null))
        }

        async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
            self.calls.lock().unwrap().push(req);
            Ok(self.answer.clone())
        }
    }

    pub(crate) fn block_on<F: Future>(f: F) -> F::Output {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let mut f = std::pin::pin!(f);
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    #[test]
    fn patch_move_and_delete_requests() {
        let api = Recorder {
            answer: Some(json!({"Id": "new/id"})),
            ..Default::default()
        };
        block_on(set_read(&api, "a/b", true)).unwrap();
        block_on(set_flag(&api, "a/b", FlagState::Flagged)).unwrap();
        let moved = block_on(move_to(&api, "a/b", &MoveTarget::Archive)).unwrap();
        block_on(delete(&api, "x", true)).unwrap();
        block_on(delete(&api, "y", false)).unwrap();
        assert_eq!(moved.as_deref(), Some("new/id"));

        let calls = api.calls.lock().unwrap();
        assert_eq!(calls[0].method, Method::Patch);
        assert_eq!(calls[0].path, "/api/beta/me/messages/a%2Fb");
        assert_eq!(calls[0].body, Some(json!({"IsRead": true})));
        assert_eq!(
            calls[1].body,
            Some(json!({"Flag": {"FlagStatus": "Flagged"}}))
        );
        assert_eq!(calls[2].path, "/api/beta/me/messages/a%2Fb/move");
        assert_eq!(calls[2].body, Some(json!({"DestinationId": "archive"})));
        assert_eq!(
            (calls[3].method, calls[3].path.as_str()),
            (Method::Delete, "/api/beta/me/messages/x")
        );
        assert_eq!(
            calls[4].body,
            Some(json!({"DestinationId": "deleteditems"}))
        );
    }

    #[test]
    fn html_body_is_kept_and_made_text() {
        let api = Recorder {
            answer: Some(
                json!({"Body": {"ContentType": "HTML", "Content": "<p>hello</p>"},
                "From": {"EmailAddress": {"Name": "Ann", "Address": "ann@x.com"}}}),
            ),
            ..Default::default()
        };
        let body = block_on(fetch_body(&api, "m")).unwrap();
        assert!(body.text.contains("hello"));
        assert_eq!(body.html.as_deref(), Some("<p>hello</p>"));
        assert_eq!(body.from, "Ann <ann@x.com>");
        assert!(api.calls.lock().unwrap()[0].prefer.is_none());
    }

    #[test]
    fn a_too_big_mail_shows_its_preview() {
        let v = with_preview_body(json!({"BodyPreview": "Join with link below"}));
        let body = parse_body(&v, "m");
        assert!(body.text.starts_with("Join with link below"));
        assert!(body.text.contains("too big"));
        assert!(body.html.is_none());
    }

    #[test]
    fn categories_and_focus() {
        let api = Recorder::default();
        block_on(set_categories(&api, "m", &["Red".into()])).unwrap();
        block_on(set_focused(&api, "m", false)).unwrap();
        block_on(always_focus(&api, "Ann <ann@x.com>", true)).unwrap();
        assert!(block_on(always_focus(&api, "nope", true)).is_err());
        let calls = api.calls.lock().unwrap();
        assert_eq!(calls[0].body, Some(json!({"Categories": ["Red"]})));
        assert_eq!(
            calls[1].body,
            Some(json!({"InferenceClassification": "Other"}))
        );
        assert_eq!(
            calls[2].path,
            "/api/beta/me/InferenceClassification/Overrides"
        );
        assert_eq!(
            calls[2].body.as_ref().unwrap()["SenderEmailAddress"]["Address"],
            "ann@x.com"
        );
    }

    #[test]
    fn inside_outlook_addresses() {
        assert!(super::is_internal_alias(
            "outlook_E36A2FAE1D0C2CC7@outlook.com"
        ));
        assert!(!super::is_internal_alias("bart@outlook.com"));
        assert!(!super::is_internal_alias("outlook_xyz@outlook.com"));
        assert!(!super::is_internal_alias("jan@example.org"));
    }
}
