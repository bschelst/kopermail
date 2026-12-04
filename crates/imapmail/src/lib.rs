//! Mail over imap for accounts that are not microsoft 365. The rest of the app talks
//! to a session with outlook rest requests; this answers those same requests over
//! imap, so the list, the reader and the rest work the same for these accounts.

mod answer;
pub mod auth;
mod backend;
mod conn;
mod convert;
mod criteria;
mod draft;
mod ids;
pub mod oauth;
mod ops;
pub mod pop;
mod quota;
mod route;
mod smtp;
pub mod token;

use anyhow::{Context as _, Result};
use outlook_core::SessionState;
use serde_json::Value;
use session::{CommandReceiver, FetchResponse, SessionEvent};
use tokio::sync::mpsc::UnboundedSender;

pub use auth::Auth;
use backend::Backend;
pub use conn::{Account, valid_host};
pub use draft::mime_from_fields;

/// A whole mime mail as the json the mail code reads for an opened mail (to show a PGP
/// mail after it was opened).
pub fn message_json(id: &str, raw: &[u8]) -> Option<Value> {
    convert::full(id, raw)
}
use route::Op;

fn ok(v: Option<Value>) -> FetchResponse {
    FetchResponse {
        status: if v.is_some() { 200 } else { 204 },
        // a string is a mail as mime ($value): as text, not as a json string
        body: match v {
            Some(Value::String(t)) => t,
            Some(v) => v.to_string(),
            None => String::new(),
        },
    }
}

/// An error as an http answer, so the mail code shows it like any other failure.
fn failed(status: u16, text: &str) -> FetchResponse {
    let msg: String = text.chars().take(300).collect();
    FetchResponse {
        status,
        body: serde_json::json!({"error": {"code": "imap", "message": msg}}).to_string(),
    }
}

/// The draft also in Drafts on the server (other programs see it, a restart keeps it).
/// A failure here does not stop the save: the draft is still here.
async fn save_on_server<B: Backend>(imap: &mut B, drafts: &mut draft::Drafts, id: &str) {
    let Some(d) = drafts.draft(id) else {
        return;
    };
    let bytes = match draft::build_draft(imap.account(), d) {
        Ok(m) => [
            format!("{}: {id}\r\n", ops::DRAFT_HEADER).into_bytes(),
            m.formatted(),
        ]
        .concat(),
        Err(e) => {
            tracing::debug!("imap: draft not built for the server yet: {e:#}");
            return;
        }
    };
    match imap.save_draft(id, &bytes).await {
        // the copy it was opened from is replaced by this one now
        Ok(()) => drop_old_copy(imap, drafts, id).await,
        Err(e) => tracing::warn!("imap: the draft is not saved on the server: {e:#}"),
    }
}

/// The server copy a draft was opened from, away (once).
async fn drop_old_copy<B: Backend>(imap: &mut B, drafts: &mut draft::Drafts, id: &str) {
    let Some(old) = drafts.draft(id).and_then(|d| d.replaces.clone()) else {
        return;
    };
    match imap.remove_message(&old).await {
        Ok(()) => drafts.replaced(id),
        Err(e) => tracing::warn!("imap: the old copy of the draft stays: {e:#}"),
    }
}

/// A mail opened to write on. From Drafts it becomes a draft here (fields, files,
/// thread), any other mail is just read.
async fn load_draft<B: Backend>(imap: &mut B, drafts: &mut draft::Drafts, id: &str) -> Result<Value> {
    if !imap.in_drafts(id).await {
        return imap.message(id).await;
    }
    let did = match drafts.adopted(id) {
        Some(did) => did,
        None => {
            let raw = imap.raw(id).await?;
            let mut fields = convert::full(id, &raw).context("the draft could not be read")?;
            let (thread, files) =
                convert::draft_parts(&raw).context("the draft could not be read")?;
            if let Some(m) = fields.as_object_mut() {
                // only what the compose code patches, the rest is the mail itself
                m.retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "Subject"
                            | "Body"
                            | "ToRecipients"
                            | "CcRecipients"
                            | "BccRecipients"
                            | "ReplyTo"
                    )
                });
            }
            drafts.adopt(id, fields, thread, files)?
        }
    };
    drafts.get(&did).context("this draft is gone")
}

async fn answer<B: Backend>(imap: &mut B, drafts: &mut draft::Drafts, op: Op) -> Result<Option<Value>> {
    // a draft lives here, not on the server
    match &op {
        // the files of a draft (opened again from the server they are in here)
        Op::Attachments(id) if draft::is_draft_id(id) => {
            return Ok(Some(drafts.files_json(id)));
        }
        Op::Message(id) if draft::is_draft_id(id) => {
            return drafts.get(id).map(Some).context("this draft is gone");
        }
        Op::Patch(id, body) if draft::is_draft_id(id) => {
            drafts.patch(id, body)?;
            save_on_server(imap, drafts, id).await;
            return Ok(None);
        }
        Op::Delete(id) if draft::is_draft_id(id) => {
            drop_old_copy(imap, drafts, id).await;
            drafts.discard(id);
            if let Err(e) = imap.drop_draft(id).await {
                tracing::warn!("imap: the draft copy on the server stays: {e:#}");
            }
            return Ok(None);
        }
        _ => {}
    }
    Ok(match op {
        Op::NewDraft => {
            let id = drafts.create(serde_json::json!({"Subject": ""}), None)?;
            Some(
                serde_json::json!({"Id": id, "Subject": "", "ToRecipients": [], "CcRecipients": []}),
            )
        }
        Op::CreateFrom { id, how } => {
            let raw = imap.raw(&id).await?;
            let me = imap.account().address.clone();
            let start =
                answer::start(&raw, how, &me).context("the original mail could not be read")?;
            let did = drafts.create(
                start.fields.clone(),
                Some((start.in_reply_to, start.references, id)),
            )?;
            for (name, ct, bytes) in start.files {
                drafts.add_raw_file(&did, name, ct, bytes)?;
            }
            let mut v = start.fields;
            v["Id"] = serde_json::json!(did);
            Some(v)
        }
        Op::SendMime(b64) => {
            use base64::Engine as _;
            let raw = base64::engine::general_purpose::STANDARD
                .decode(b64.as_bytes())
                .context("the mail is broken")?;
            let account = imap.account().clone();
            let login = imap.auth().login().await?;
            let sent = smtp::send_raw(&account, &login, &raw).await?;
            tracing::info!("imap: mime mail sent over {}", account.smtp_host);
            if let Err(e) = imap.keep_sent(&sent).await {
                tracing::warn!("imap: sent, but no copy in Sent: {e:#}");
            }
            None
        }
        Op::AddFile(id, body) => Some(drafts.add_file(&id, &body)?),
        Op::UploadSession(id, body) => Some(drafts.upload_session(&id, &body)?),
        Op::RemoveFile(id, file) => {
            drafts.remove_file(&id, &file)?;
            None
        }
        Op::Send(id) => {
            drop_old_copy(imap, drafts, &id).await;
            let d = drafts.take(&id).context("this draft is gone")?;
            let message = draft::build(imap.account(), &d)?;
            let account = imap.account().clone();
            let login = imap.auth().login().await?;
            smtp::send(&account, &login, &message).await?;
            tracing::info!("imap: mail sent over {}", account.smtp_host);
            if let Err(e) = imap.keep_sent(&message.formatted()).await {
                tracing::warn!("imap: sent, but no copy in Sent: {e:#}");
            }
            if let Some(original) = &d.answers {
                let _ = imap.mark_answered(original).await;
            }
            if let Err(e) = imap.drop_draft(&id).await {
                tracing::warn!("imap: sent, but the draft copy stays in Drafts: {e:#}");
            }
            None
        }
        Op::Import { folder, mime, seen, flagged } => {
            use base64::Engine as _;
            let raw = base64::engine::general_purpose::STANDARD
                .decode(mime.as_bytes())
                .context("the mail is broken")?;
            imap.import(&folder, &raw, seen, flagged).await?;
            None
        }
        Op::Me => Some(imap.me()),
        Op::Quota => Some(imap.quota().await?),
        Op::TopFolders => Some(imap.folders(None).await?),
        Op::Children(id) => Some(imap.folders(Some(&id)).await?),
        Op::Folder(id) => Some(imap.folder(&id).await?),
        Op::Messages { folder, top, skip } => Some(imap.messages(&folder, top, skip).await?),
        Op::Search {
            text,
            top,
            operators,
        } => Some(imap.search(&text, top, operators).await?),
        Op::LoadDraft(id) => Some(load_draft(imap, drafts, &id).await?),
        Op::Message(id) => Some(imap.message(&id).await?),
        // the mime as text: the mail code reads it as a string (like the web api gives it)
        Op::Attachments(id) => {
            let raw = imap.raw(&id).await?;
            Some(convert::attachment_list(&raw))
        }
        Op::Attachment(id, aid) => {
            let raw = imap.raw(&id).await?;
            Some(
                convert::attachment_one(&raw, &aid)
                    .context("that attachment is not in the mail")?,
            )
        }
        Op::Mime(id) => {
            let raw = imap.raw(&id).await?;
            return Ok(Some(Value::String(
                String::from_utf8_lossy(&raw).into_owned(),
            )));
        }
        Op::Patch(id, body) => {
            imap.patch(&id, &body).await?;
            None
        }
        Op::Move(id, dest) => {
            imap.move_to(&id, &dest).await?;
            None
        }
        Op::Delete(id) => {
            imap.delete(&id).await?;
            None
        }
        // answered with 501 before this is called
        Op::Unknown => None,
    })
}

/// The session of an imap account: log in once to show it works, then answer requests
/// until every handle is gone.
pub async fn run(
    account: Account,
    auth: Auth,
    events: UnboundedSender<SessionEvent>,
    commands: CommandReceiver,
) -> Result<()> {
    let _ = events.send(SessionEvent::State(SessionState::Starting));
    let mut imap = ops::Imap::new(account.clone(), auth);
    // a first login: a wrong password shows at once, not at the first click
    if let Err(e) = imap.folders(None).await {
        let text = format!("{e:#}");
        tracing::warn!("imap {}: {text}", account.imap_host);
        let _ = events.send(SessionEvent::State(SessionState::Failed(text)));
        imap.reset();
    } else {
        tracing::info!("imap {} signed in", account.imap_host);
        // no hosts: those are the outlook hosts of a browser session, the status bar
        // waits for an outlook one there. With the imap host in it an imap account
        // stayed on "Signing in, Outlook not ready yet" while it worked fine
        let _ = events.send(SessionEvent::State(SessionState::Ready { hosts: Vec::new() }));
    }
    serve(&mut imap, commands).await
}

/// Answer the requests of the mail code until every handle is gone.
pub(crate) async fn serve<B: Backend>(imap: &mut B, mut commands: CommandReceiver) -> Result<()> {
    let mut drafts = draft::Drafts::default();
    while let Some((req, reply)) = commands.next().await {
        // a piece of a big file of a draft
        if let Some(c) = &req.chunk {
            let resp = match drafts.upload_piece(&req.path, &c.data, &c.range) {
                Ok(()) => ok(None),
                Err(e) => failed(400, &format!("{e:#}")),
            };
            reply.send(Ok(resp));
            continue;
        }
        let op = route::route(&req);
        if op == Op::Unknown {
            // calendar, contacts, rules...: not for an imap account
            reply.send(Ok(failed(501, "not available for this account (imap or pop)")));
            continue;
        }
        let result = answer(imap, &mut drafts, op).await;
        let resp = match result {
            Ok(v) => ok(v),
            Err(e) => {
                // a broken connection is made again at the next request
                imap.reset();
                failed(502, &format!("{e:#}"))
            }
        };
        reply.send(Ok(resp));
    }
    Ok(())
}
