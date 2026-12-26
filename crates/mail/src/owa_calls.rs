// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The changes of a personal outlook.com account through owa service.svc, see owa.rs
//! for the json. Each call logs its shape and, when it fails, the whole answer, so one
//! try shows what the server wants.

use anyhow::{Context, Result};
use serde_json::Value;
use session::{FetchRequest, Method};

use crate::api::MailApi;
use crate::compose::{ComposeKind, Draft, DraftRef};
use crate::owa::{self, Disposition, Parts, UriStyle};

/// the log keeps this much of a error answer
const ERROR_LOG_CHARS: usize = 4000;

/// The error fields of a owa answer (ResponseCode, MessageText, exception name), no
/// mail content. "no error code" when there is none or it is no json.
fn error_code_of(text: &str) -> String {
    fn find(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, val) in m {
                    let wanted = matches!(k.as_str(), "ResponseCode" | "MessageText" | "ExceptionName" | "ErrorCode");
                    match val {
                        Value::String(s) if wanted && out.len() < 4 => {
                            out.push(format!("{k}={}", s.chars().take(200).collect::<String>()))
                        }
                        _ => find(val, out),
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| find(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        find(&v, &mut out);
    }
    if out.is_empty() { "no error code".to_owned() } else { out.join(", ") }
}

fn post(action: &str, body: Value) -> FetchRequest {
    FetchRequest {
        method: Method::Post,
        path: session::owa_path(action),
        body: Some(body),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    }
}

/// One operation: its first response message when it worked.
pub(crate) async fn call(api: &impl MailApi, action: &str, body: Value) -> Result<Value> {
    tracing::info!("owa {action}: request {}", owa::shape(&body));
    let (status, text) = api.fetch_status(post(action, body)).await?;
    let failed = |why: &str| {
        // the answer can hold mail or contact data: in the normal log only the error code
        // of the server, the whole answer only in debug
        tracing::info!("owa {action}: http {status}, {why}, {}", error_code_of(&text));
        let cut: String = text.chars().take(ERROR_LOG_CHARS).collect();
        tracing::debug!("owa {action}: answer: {cut}");
    };
    if !(200..300).contains(&status) {
        failed("not 2xx");
        let short: String = text.chars().take(200).collect();
        anyhow::bail!("owa {action} gave http {status}: {short}");
    }
    let v: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => {
            failed("no json");
            anyhow::bail!("owa {action} answered with no json");
        }
    };
    match owa::first_response(&v) {
        Ok(item) => {
            tracing::info!("owa {action}: ok");
            Ok(item.clone())
        }
        Err(e) => {
            failed("refused");
            Err(e.context(format!("owa {action}")))
        }
    }
}

/// An UpdateItem: first with the EWS names of the fields, once more with the short
/// ones when the server did not take the first form (not for access denied).
async fn update_both(api: &impl MailApi, make: impl Fn(UriStyle) -> Result<Value>) -> Result<Value> {
    match call(api, "UpdateItem", make(UriStyle::Ews)?).await {
        Ok(v) => Ok(v),
        Err(e) if format!("{e:#}").contains("AccessDenied") => Err(e),
        Err(e) => {
            tracing::info!("owa UpdateItem: tried again with the short field names after: {e:#}");
            call(api, "UpdateItem", make(UriStyle::Short)?).await
        }
    }
}

pub(crate) async fn set_read(api: &impl MailApi, id: &str, read: bool) -> Result<()> {
    update_both(api, |s| Ok(owa::update_read(id, read, s))).await?;
    Ok(())
}

pub(crate) async fn set_flag(api: &impl MailApi, id: &str, status: &str) -> Result<()> {
    update_both(api, |s| Ok(owa::update_flag(id, status, s))).await?;
    Ok(())
}

/// The new id of the moved mail, when the answer has it.
pub(crate) async fn move_to(
    api: &impl MailApi,
    id: &str,
    folder_id: Option<&str>,
    well_known: &str,
) -> Result<Option<String>> {
    let r = call(api, "MoveItem", owa::move_item(id, folder_id, well_known)).await?;
    Ok(owa::new_item_id(&r))
}

pub(crate) async fn delete_for_good(api: &impl MailApi, id: &str) -> Result<()> {
    call(api, "DeleteItem", owa::delete_item(id)).await?;
    Ok(())
}

/// The files of the draft not on the server yet go up, they are kept in `r.uploaded`.
async fn put_files(api: &impl MailApi, r: &mut DraftRef, d: &Draft) -> Result<()> {
    // on content: two different files with the same name and size go both
    let new: Vec<crate::compose::Attachment> = crate::compose::not_uploaded(&d.attachments, &r.uploaded, crate::compose::ItemCopies::of(d))
        .into_iter()
        .cloned()
        .collect();
    if !r.remove.is_empty() {
        // DeleteAttachment is not done on this route yet, the file stays on the draft
        tracing::info!("owa: {} removed file(s) stay on the server draft", r.remove.len());
        r.put_back(|_| true);
    }
    // links are in the text already here, see compose::owa_draft
    if !d.links.is_empty() {
        tracing::warn!("owa: {} link attachment(s) not in the text", d.links.len());
    }
    if new.is_empty() {
        return Ok(());
    }
    call(api, "CreateAttachment", owa::create_attachments(&r.id, &new, d.html)).await?;
    r.uploaded.extend(new.iter().map(|a| crate::compose::UploadedAttachment {
        id: String::new(),
        name: a.name.clone(),
        size: a.bytes.len() as u64,
        hash: Some(a.content_key()),
        link: Some(false),
    }));
    Ok(())
}

/// The server makes a forward with every file of the original, one that was taken off can
/// not be deleted on this route
fn can_leave_out(kind: &ComposeKind, d: &Draft) -> Result<()> {
    let forward = matches!(kind, ComposeKind::Forward(_)) && !d.own_quote;
    anyhow::ensure!(
        !forward || d.taken_off.is_empty(),
        "this account can not leave a file of the original off a forward. Copy the text into a new mail"
    );
    Ok(())
}

/// Save to Drafts: made the first time, written again after that.
pub(crate) async fn save(
    api: &impl MailApi,
    kind: &ComposeKind,
    d: &Draft,
    p: &Parts<'_>,
    existing: Option<DraftRef>,
) -> Result<DraftRef> {
    let mut r = match existing {
        Some(r) => {
            update_both(api, |s| owa::update_draft(&r.id, d, p, s)).await?;
            r
        }
        None => {
            can_leave_out(kind, d)?;
            let made = call(api, "CreateItem", owa::create_item(kind, d, p, Disposition::SaveOnly)?).await?;
            let id = owa::new_item_id(&made).context("owa made the draft but gave no id")?;
            DraftRef {
                id,
                ..DraftRef::default()
            }
        }
    };
    put_files(api, &mut r, d).await?;
    Ok(r)
}

/// Send. Without files and without a saved draft in one CreateItem, else through a
/// draft: save, files, then an UpdateItem that sends it.
pub(crate) async fn send(
    api: &impl MailApi,
    kind: &ComposeKind,
    d: &Draft,
    p: &Parts<'_>,
    existing: Option<DraftRef>,
) -> Result<()> {
    // the time is not set on this route: going now would be a surprise, the mail
    // comes back to the writer with the reason
    anyhow::ensure!(
        d.send_at.is_none(),
        "this account can not send at a later time, remove the send time and send it again"
    );
    // a save puts these back in the list, a send would go out with them
    anyhow::ensure!(
        !existing.as_ref().is_some_and(|r| r.remove.iter().any(|id| !id.is_empty())),
        "this account can not take a file off a saved draft. Copy the text into a new mail"
    );
    if existing.is_none() {
        can_leave_out(kind, d)?;
    }
    if existing.is_none() && d.attachments.is_empty() {
        call(api, "CreateItem", owa::create_item(kind, d, p, Disposition::SendAndSaveCopy)?).await?;
        return Ok(());
    }
    let r = save(api, kind, d, p, existing).await?;
    update_both(api, |s| owa::send_draft(&r.id, d, p, s)).await?;
    Ok(())
}

/// Send a mail that is built here (PGP, S/MIME) as it is.
pub(crate) async fn send_mime(api: &impl MailApi, mime: &[u8]) -> Result<()> {
    call(api, "CreateItem", owa::send_mime(mime)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::error_code_of;

    #[test]
    fn only_the_error_fields_go_in_the_log() {
        let t = r#"{"Body":{"ResponseMessages":{"Items":[{"ResponseCode":"ErrorItemNotFound","MessageText":"gone","Items":[{"Subject":"secret plan"}]}]}}}"#;
        let got = error_code_of(t);
        assert!(got.contains("ResponseCode=ErrorItemNotFound") && got.contains("MessageText=gone"));
        assert!(!got.contains("secret"));
        assert_eq!(error_code_of("<html>500</html>"), "no error code");
    }
}
