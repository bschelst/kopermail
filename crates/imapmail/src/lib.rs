// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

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
mod filter;
pub mod idle;
mod ids;
mod keywords;
pub mod oauth;
mod ops;
pub mod pop;
mod quota;
mod refusal;
mod route;
mod smtp;

pub use smtp::MAYBE_SENT;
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

/// A sign in with `password` and out again, before a new account is saved: a wrong
/// password or server shows in the form, not later as a failed session. The
/// incoming server only, the smtp server takes the same name and password mostly
pub async fn check_login(a: &Account, password: &str, pop: bool) -> Result<()> {
    let login = auth::Login::Password(password.to_owned());
    if pop {
        return pop::check_login(a, &login).await;
    }
    let mut s = conn::connect(a, &login).await?;
    // a slow logout is no problem, the login was good
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), s.logout()).await;
    Ok(())
}

/// An .eml file for the reader of the app: (list row, the whole mail, its attachments),
/// shaped like the web api gives them. None when the bytes are no mail.
pub fn read_eml(id: &str, raw: &[u8]) -> Option<(serde_json::Value, serde_json::Value, serde_json::Value)> {
    let full = convert::full(id, raw)?;
    let ts = convert::mail_date(raw).unwrap_or(0);
    let flags = convert::Flags { seen: true, ..Default::default() };
    let size = u32::try_from(raw.len()).ok();
    let mut row = convert::summary(id, "eml", raw, &flags, ts, size);
    // no server got it, only the Date is known
    row["ArrivedAt"] = 0.into();
    Some((row, full, convert::attachment_list(raw)))
}

/// One attachment of an .eml with its bytes (base64 in ContentBytes).
pub fn eml_attachment(raw: &[u8], aid: &str) -> Option<serde_json::Value> {
    convert::attachment_one(raw, aid)
}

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
    failed_as("imap", status, text)
}

/// The code in the answer when nobody knows if the mail went out. The outbox looks for it.
pub const UNCONFIRMED: &str = "imap-unconfirmed";

fn failed_as(code: &str, status: u16, text: &str) -> FetchResponse {
    let msg: String = text.chars().take(300).collect();
    FetchResponse {
        status,
        body: serde_json::json!({"error": {"code": code, "message": msg}}).to_string(),
    }
}

/// The draft also in Drafts on the server (other programs see it, a restart keeps it).
/// The draft here is only in memory, so a failure goes back to the compose: it keeps
/// the draft on the device then, else a crash or restart loses it.
async fn save_on_server<B: Backend>(imap: &mut B, drafts: &mut draft::Drafts, id: &str) -> Result<()> {
    let d = drafts.draft(id).ok_or(refusal::DraftGone)?;
    let mail = draft::build_draft(imap.account(), d)
        .context("the draft could not be made for the server")?;
    let bytes = [
        format!("{}: {id}\r\n", ops::DRAFT_HEADER).into_bytes(),
        mail.formatted(),
    ]
    .concat();
    imap.save_draft(id, &bytes)
        .await
        .context("the draft is not saved on the server")?;
    // the copy it was opened from is replaced by this one now
    drop_old_copy(imap, drafts, id).await;
    Ok(())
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
    drafts.get(&did).ok_or_else(|| refusal::DraftGone.into())
}

async fn answer<B: Backend>(imap: &mut B, drafts: &mut draft::Drafts, op: Op) -> Result<Option<Value>> {
    // a draft lives here, not on the server
    match &op {
        // the files of a draft (opened again from the server they are in here)
        Op::Attachments(id) if draft::is_draft_id(id) => {
            return Ok(Some(drafts.files_json(id)));
        }
        Op::Message(id) if draft::is_draft_id(id) => {
            return drafts.get(id).map(Some).ok_or_else(|| refusal::DraftGone.into());
        }
        Op::Patch(id, body) if draft::is_draft_id(id) => {
            drafts.patch(id, body)?;
            // the patch stays here, only the answer tells it is not on the server
            save_on_server(imap, drafts, id).await?;
            return Ok(None);
        }
        Op::Delete(id) if draft::is_draft_id(id) => {
            // a failure goes back: the caller has to know a readable copy is left. The
            // draft stays here then, so a next try still finds the old copy
            if let Some(old) = drafts.draft(id).and_then(|d| d.replaces.clone()) {
                imap.erase_message(&old).await?;
                drafts.replaced(id);
            }
            imap.erase_draft(id).await?;
            drafts.discard(id);
            return Ok(None);
        }
        // thrown away in the compose. It has no mail id of the server, so the move below
        // did not find it and the draft stayed in Drafts
        Op::Move(id, _) if draft::is_draft_id(id) => {
            if let Some(old) = drafts.draft(id).and_then(|d| d.replaces.clone()) {
                imap.remove_message(&old).await?;
                drafts.replaced(id);
            }
            match imap.drop_draft(id).await {
                // no search on a header there: the server keeps its copy, the draft here goes
                Err(e) if ops::no_header_search(&e) => tracing::warn!("imap: the draft stays in Drafts: {e:#}"),
                other => other?,
            }
            drafts.discard(id);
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
            // the ones over the limit are named above the quote, the writer sees them
            if !start.left.is_empty() {
                tracing::info!("imap forward: {} file(s) of the original named as not forwarded", start.left.len());
            }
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
            let login = imap.auth().login().await.map_err(|e| refusal::NoLogin(format!("{e:#}")))?;
            let sent = smtp::send_raw(&account, &login, &raw).await?;
            tracing::info!("imap: mime mail sent over {}", account.smtp_host);
            // it went: what follows may fail, never make it look like the send failed
            if after_send(imap.keep_sent(&sent), "sent, but no copy in Sent").await {
                imap.reset();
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
            // the draft stays (here and on the server) until the mail went: a send that
            // fails leaves it to try again, iso losing what was written
            let (message, old_copy) = {
                let d = drafts.draft(&id).ok_or(refusal::DraftGone)?;
                (draft::build(imap.account(), d)?, d.replaces.clone())
            };
            let account = imap.account().clone();
            let login = imap.auth().login().await.map_err(|e| refusal::NoLogin(format!("{e:#}")))?;
            smtp::send(&account, &login, &message).await?;
            tracing::info!("imap: mail sent over {}", account.smtp_host);
            // it went. From here nothing may make it look failed: a "try again" would send
            // it a second time. So the draft goes here at once, and every step after is
            // only a warning, each with its own time limit
            let answers = drafts.take(&id).and_then(|d| d.answers);
            let mut stuck = false;
            if let Some(old) = old_copy {
                stuck |= after_send(imap.remove_message(&old), "the old copy of the draft stays").await;
            }
            stuck |= after_send(imap.keep_sent(&message.formatted()), "sent, but no copy in Sent").await;
            if let Some(original) = answers {
                stuck |= after_send(imap.mark_answered(&original), "sent, not marked as answered").await;
            }
            stuck |= after_send(imap.drop_draft(&id), "sent, but the draft copy stays in Drafts").await;
            if stuck {
                imap.reset();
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
        Op::CreateFolder { parent, name } => Some(imap.create_folder(parent.as_deref(), &name).await?),
        Op::Me => Some(imap.me()),
        Op::Categories => {
            // no list on the server: a failure only leaves the found ones out
            let in_use = match imap.categories_in_use().await {
                Ok(l) => l,
                Err(e) => {
                    tracing::debug!("imap: no keywords of the inbox: {e:#}");
                    imap.reset();
                    Vec::new()
                }
            };
            Some(keywords::master_list(&in_use))
        }
        Op::NewCategory(body) => Some(keywords::new_category(&body)?),
        Op::Quota => Some(imap.quota().await?),
        Op::TopFolders => Some(imap.folders(None).await?),
        Op::Children(id) => Some(imap.folders(Some(&id)).await?),
        Op::Folder(id) => Some(imap.folder(&id).await?),
        Op::Messages { folder, top, skip, filter } => {
            Some(imap.messages(&folder, filter.as_ref(), top, skip).await?)
        }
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
        Op::Headers(id) => {
            let head = imap.header(&id).await?;
            Some(convert::header_list(&id, &head))
        }
        Op::Mime(id) => {
            let raw = imap.raw_capped(&id).await?;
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
            // a normal delete is a move to deleted items, this one is for good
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
/// the longest one request may take, also a big file over a slow line. Not for a send:
/// stopping that half way can leave a mail that went out but looks failed (sent twice
/// after a retry). Smtp has its own limit per command, see smtp.rs
const OP_WAIT: std::time::Duration = std::time::Duration::from_secs(300);
/// each imap step after a send (Sent copy, drop the draft) may take this long
const AFTER_SEND_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// A step after the mail went: a failure or no answer is only a warning. True when it
/// failed or got no answer in time (then the connection is made again).
async fn after_send<T>(step: impl std::future::Future<Output = Result<T>>, what: &str) -> bool {
    match tokio::time::timeout(AFTER_SEND_WAIT, step).await {
        Ok(Ok(_)) => false,
        // the connection can be broken: made again, the next step must not use a dead one
        Ok(Err(e)) => {
            tracing::warn!("imap: {what}: {e:#}");
            true
        }
        Err(_) => {
            tracing::warn!("imap: {what}: no answer in time");
            true
        }
    }
}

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
        // a server that stops answering (wifi gone, laptop slept) must not hold every next
        // request of this account forever: after OP_WAIT the connection is made again
        let sending = matches!(op, Op::Send(_) | Op::SendMime(_));
        let result = if sending {
            Ok(answer(imap, &mut drafts, op).await)
        } else {
            tokio::time::timeout(OP_WAIT, answer(imap, &mut drafts, op)).await
        };
        let resp = match result {
            Ok(Ok(v)) => ok(v),
            // a no for good (a bad category, a server that keeps none): no retry, the
            // connection is fine
            Ok(Err(e)) if e.downcast_ref::<keywords::Refused>().is_some() => {
                failed(400, &format!("{e:#}"))
            }
            Ok(Err(e)) => {
                // a broken connection is made again at the next request
                imap.reset();
                let status = refusal::status_of(&e);
                match e.downcast_ref::<smtp::SendError>() {
                    Some(u @ smtp::SendError::Unknown(_)) => failed_as(UNCONFIRMED, status, &u.to_string()),
                    _ => failed(status, &format!("{e:#}")),
                }
            }
            Err(_) => {
                imap.reset();
                tracing::warn!("imap: the server did not answer in {}s, connection made again", OP_WAIT.as_secs());
                failed(504, "the mail server did not answer in time, try again")
            }
        };
        reply.send(Ok(resp));
    }
    Ok(())
}
