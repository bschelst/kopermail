// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Make, save, send and load a draft on the server.

use super::*;

/// Make the server draft. For a reply outlook fills recipients, subject and the quote.
pub async fn create(api: &impl MailApi, kind: &ComposeKind) -> Result<DraftRef> {
    let (path, body) = match kind {
        ComposeKind::New => (format!("{API}/messages"), json!({ "Subject": "" })),
        ComposeKind::Reply(id) => (format!("{}/createreply", message_path(id)), json!({})),
        ComposeKind::ReplyAll(id) => (format!("{}/createreplyall", message_path(id)), json!({})),
        ComposeKind::Forward(id) => (format!("{}/createforward", message_path(id)), json!({})),
    };
    let answer = api
        .request(post(path, body))
        .await?
        .context("outlook made no draft")?;
    let id = id_of(&answer).context("the new draft has no id")?;
    let is_new = matches!(kind, ComposeKind::New);
    // createforward put the files of the original on the draft itself: they are known
    // as uploaded, so compose shows them and nothing goes up a second time
    let uploaded = if matches!(kind, ComposeKind::Forward(_)) {
        server_copies(api, &id, &html_of(&answer)).await
    } else {
        Vec::new()
    };
    Ok(DraftRef {
        id,
        quoted_html: if is_new {
            String::new()
        } else {
            html_of(&answer)
        },
        server_to: recipients(&answer, "ToRecipients"),
        server_cc: recipients(&answer, "CcRecipients"),
        server_subject: if is_new {
            String::new()
        } else {
            field(&answer, "Subject")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        },
        uploaded,
        remove: Vec::new(),
        removed: Vec::new(),
        opened_from: None,
    })
}

async fn delete_attachment(api: &impl MailApi, draft_id: &str, id: &str) -> Result<()> {
    let path = format!(
        "{}/attachments/{}",
        message_path(draft_id),
        crate::sync::encode_segment(id)
    );
    let del = FetchRequest {
        method: Method::Delete,
        path,
        body: None,
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    };
    api.request(del).await.map(|_| ())
}

/// After a 404 on removing `gone`: look on the draft if the file is still there under
/// a other id and delete that one. Can it not be checked the save fails, the remove
/// stays on the list and is tried again, better then sending a removed file
async fn clear_left_over(api: &impl MailApi, r: &DraftRef, gone: &UploadedAttachment) -> Result<()> {
    let on_draft = crate::attachments::list(api, &r.id)
        .await
        .context("could not check if a removed file is still on the draft")?;
    // a kept file that is on the remove list too is not kept, its own turn comes
    let kept: Vec<UploadedAttachment> =
        r.uploaded.iter().filter(|u| !r.remove.contains(&u.id)).cloned().collect();
    let Some(other) = left_over(&on_draft, &kept, gone)? else {
        return Ok(());
    };
    tracing::warn!("compose: the removed file {:?} was still on the draft with a other id, deleted that one", gone.name);
    match delete_attachment(api, &r.id, &other).await {
        Err(e) if crate::api::http_status(&e) == Some(404) => {
            // that one went too in the mean time: done when no copy is left now
            let now = crate::attachments::list(api, &r.id)
                .await
                .context("could not check if a removed file is still on the draft")?;
            match left_over(&now, &kept, gone)? {
                None => Ok(()),
                Some(_) => Err(e),
            }
        }
        done => done,
    }
}

/// The id of a copy of `gone` still on the draft: same name and size, and more of
/// those on the server then the kept files of that name and size. A kept file is never
/// taken, only a id we do not know. Has a kept file lost its id too, the unknown one can
/// be that file or the removed one: a error then, deleting could lose a file and leaving
/// it could send a removed one. The user gets out by removing both
pub(super) fn left_over(
    on_draft: &[crate::attachments::AttachmentInfo],
    uploaded: &[UploadedAttachment],
    gone: &UploadedAttachment,
) -> Result<Option<String>> {
    let same = |name: &str, size: u64| name == gone.name && size == gone.size;
    let kept: Vec<&str> = uploaded
        .iter()
        .filter(|u| u.id != gone.id && same(&u.name, u.size))
        .map(|u| u.id.as_str())
        .collect();
    let unknown = on_draft
        .iter()
        .filter(|a| !a.inline && a.id != gone.id && same(&a.name, a.size))
        .find(|a| !kept.contains(&a.id.as_str()));
    let Some(unknown) = unknown else {
        return Ok(None);
    };
    if kept.iter().any(|id| !on_draft.iter().any(|a| a.id == *id)) {
        bail!(
            "it is not clear which file {:?} on the draft was removed, remove all files with that name and add the right one again",
            gone.name
        );
    }
    Ok(Some(unknown.id.clone()))
}

/// The files the server copied from the original onto a new forward draft. Not the
/// pictures the quote shows, those are no chip. A failed list is no failed forward, the
/// server has them anyway
async fn server_copies(api: &impl MailApi, draft_id: &str, quote: &str) -> Vec<UploadedAttachment> {
    match crate::attachments::list(api, draft_id).await {
        Ok(list) => {
            tracing::info!("compose: the forward draft got {} file(s) of the original from the server", list.len());
            copies_of(list, quote)
        }
        Err(e) => {
            tracing::warn!("compose: the files on the forward draft are not listed: {e:#}");
            Vec::new()
        }
    }
}

/// `quote` is the html of the draft. Is it not known every inline one counts as picture
pub(super) fn copies_of(list: Vec<crate::attachments::AttachmentInfo>, quote: &str) -> Vec<UploadedAttachment> {
    let picture = |a: &crate::attachments::AttachmentInfo| {
        a.inline && (quote.is_empty() || a.content_id.as_deref().is_some_and(|c| text_has_cid(quote, c)))
    };
    list.into_iter().filter(|a| !picture(a)).map(as_uploaded).collect()
}

/// A file the server put on the draft itself, no content key
pub(super) fn as_uploaded(a: crate::attachments::AttachmentInfo) -> UploadedAttachment {
    UploadedAttachment {
        id: a.id,
        name: a.name,
        size: a.size,
        hash: None,
        link: Some(a.link.is_some()),
    }
}

/// Write the draft to the server: fields, removed and new attachments.
/// The new files of `draft` are on the server afterwards and listed in `r.uploaded`.
pub async fn update(api: &impl MailApi, r: &mut DraftRef, draft: &Draft) -> Result<()> {
    check_attachments(&draft.attachments, &r.uploaded, ItemCopies::of(draft))?;
    let patch = FetchRequest {
        method: Method::Patch,
        path: message_path(&r.id),
        body: Some(patch_json(draft, r)?),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    };
    api.request(patch).await?;
    // no id, no delete: such a file is shown as a file on the draft
    r.put_back(str::is_empty);
    // one by one off the list, a failure keeps the rest for the next save
    while let Some(id) = r.remove.first().cloned() {
        // already gone is removed too. Before this one 404 stopped every save and send
        // of the draft for good, the patch above showed the draft itself is still there
        match delete_attachment(api, &r.id, &id).await {
            Ok(()) => {}
            Err(e) if crate::api::http_status(&e) == Some(404) => {
                tracing::warn!("compose: a removed file was not on the draft any more: {e:#}");
                // a 404 says only this id is gone, not the file. Is it there with a other
                // id it would go out with the mail, the user removed it
                // a draft of a older version has no `removed`: a file removed from the list
                // of local files is still in `uploaded` until this save
                let gone = r
                    .removed
                    .iter()
                    .chain(r.uploaded.iter())
                    .find(|u| u.id == id)
                    .cloned();
                match gone {
                    Some(gone) => clear_left_over(api, r, &gone).await?,
                    // name and size not known, a copy with a other id can not be found.
                    // Stopping here would block this draft for ever (the old bug)
                    None => tracing::warn!("compose: removed file {id:?} is gone and its name is not known, not checked for a copy"),
                }
            }
            Err(e) => return Err(e),
        }
        r.remove.remove(0);
        r.removed.retain(|u| u.id != id);
        r.uploaded.retain(|u| u.id != id);
    }
    // on content, not name and size: two different files of the same size both go
    for a in not_uploaded(&draft.attachments, &r.uploaded, ItemCopies::of(draft)) {
        let mut up = upload(api, &r.id, a, draft.html).await?;
        if up.id.is_empty() {
            up.id = id_on_draft(api, r, &up).await.unwrap_or_default();
        }
        r.uploaded.push(up);
    }
    let mut not_taken = Vec::new();
    for l in &draft.links {
        let done = r.uploaded.iter().any(|u| u.name == l.name && u.is_link());
        if done {
            continue;
        }
        match upload_link(api, &r.id, l).await {
            Ok(up) => r.uploaded.push(up),
            Err(e) => {
                tracing::debug!("link attachment refused: {e:#}");
                not_taken.push(l);
            }
        }
    }
    if !not_taken.is_empty() {
        let d = with_link_list(draft, &not_taken);
        let body = json!({ "Body": body_json(&d, &r.quoted_html)? });
        let patch = FetchRequest {
            method: Method::Patch,
            path: message_path(&r.id),
            body: Some(body),
            prefer: None,
            binary: false,
            chunk: None,
            text_body: false,
            image: None,
            piece: None,
        };
        api.request(patch).await?;
    }
    Ok(())
}

/// A file sent in pieces comes back without id, without it the user could not take it off
/// again. The one we do not know with that name is it. None when that is not sure
async fn id_on_draft(api: &impl MailApi, r: &DraftRef, up: &UploadedAttachment) -> Option<String> {
    let list = crate::attachments::list(api, &r.id)
        .await
        .inspect_err(|e| tracing::warn!("compose: the id of a big file is not known: {e:#}"))
        .ok()?;
    let mut new = list
        .into_iter()
        // not a picture of the quote with the same name
        .filter(|a| !a.inline && clean_file_name(&a.name) == up.name)
        .filter(|a| !r.uploaded.iter().any(|u| u.id == a.id));
    let one = new.next()?;
    new.next().is_none().then_some(one.id)
}

/// How the draft ids of an imap or pop account start, see is_draft_id in imapmail/src/draft.rs.
/// An id of exchange has no dot in it.
const LOCAL_DRAFT: &str = "d.";

/// Create when needed, then write. Returns the draft so the next save updates it.
pub async fn save(
    api: &impl MailApi,
    kind: &ComposeKind,
    draft: &Draft,
    existing: Option<DraftRef>,
) -> Result<DraftRef> {
    // check before the server has a half draft
    check_attachments(
        &draft.attachments,
        existing.as_ref().map_or(&[], |r| &r.uploaded),
        ItemCopies::of(draft),
    )?;
    if api.personal() {
        let base = existing.clone().unwrap_or_default();
        let draft = &owa_draft(draft);
        let f = owa_parts(draft, &base)?;
        return crate::owa_calls::save(api, kind, draft, &f.parts(), existing).await;
    }
    // a forward with its own quote is a new mail: createforward would put the files of
    // the original on it a second time, compose has them as files of its own already
    let make = if matches!(kind, ComposeKind::Forward(_)) && draft.own_quote {
        &ComposeKind::New
    } else {
        kind
    };
    let had_draft = existing.is_some();
    let mut r = match existing {
        Some(r) => r,
        None => make_draft(api, make, draft).await?,
    };
    if let Err(e) = update(api, &mut r, draft).await {
        // the server draft of a earlier save can be gone (deleted, moved, or the outbox
        // kept a old id), then a new one is made in stead of failing for ever
        if !had_draft || crate::api::http_status(&e) != Some(404) || !draft_gone(api, &r.id).await {
            return Err(e);
        }
        // createforward puts the files of the original on the new one again, else a file
        // that was only on the lost draft is gone: say it, never send without
        if !matches!(make, ComposeKind::Forward(_)) {
            let lost = only_on_server(draft, &r);
            if !lost.is_empty() {
                bail!(
                    "the draft is not on the server any more and these files were only there: {}. Remove all files with that name and add the right ones again",
                    lost.join(", ")
                );
            }
        }
        tracing::warn!("compose: the saved draft is not on the server any more ({e:#}), a new one is made");
        check_attachments(&draft.attachments, &[], ItemCopies::of(draft))?;
        let old = std::mem::replace(&mut r, make_draft(api, make, draft).await?);
        update(api, &mut r, draft).await?;
        // an imap account knows its drafts only while the app runs, but the copy in
        // Drafts can be there still. The new one is saved, so that one may go
        if old.id.starts_with(LOCAL_DRAFT) {
            // the files went on after the mail was written there, so that copy has none yet
            if !r.uploaded.is_empty()
                && let Err(e) = update(api, &mut r, draft).await
            {
                tracing::warn!("compose: the new copy of the draft has no files yet, the old one stays: {e:#}");
                return Ok(r);
            }
            if let Err(e) = discard_for_good(api, &old.id).await {
                tracing::warn!("compose: an old copy of the draft can still be in Drafts: {e:#}");
            }
        }
    }
    Ok(r)
}

/// Make the server draft, a reply to a original that is gone goes as new mail.
async fn make_draft(api: &impl MailApi, make: &ComposeKind, draft: &Draft) -> Result<DraftRef> {
    match create(api, make).await {
        Ok(mut r) => {
            if matches!(make, ComposeKind::Forward(_))
                && let Err(e) = super::taken::take_off(api, &mut r, draft).await
            {
                // this draft has a file the user removed, it may not stay around
                if let Err(gone) = discard(api, &r.id).await {
                    tracing::warn!("compose: the new forward draft could not be removed: {gone:#}");
                }
                return Err(e);
            }
            Ok(r)
        }
        Err(e) if original_gone(make, &e) => as_new_mail(api, make, draft, e).await,
        Err(e) => Err(e),
    }
}

/// True only when the server says the draft itself is not found, a 404 of one
/// attachment or a other failure is no reason to make a second draft.
async fn draft_gone(api: &impl MailApi, id: &str) -> bool {
    let probe = FetchRequest::get(format!("{}?$select=Id", message_path(id)));
    match api.request(probe).await {
        Ok(_) => false,
        Err(e) => crate::api::http_status(&e) == Some(404),
    }
}

/// The original of a reply or forward is not there any more: moved (exchange gives it a
/// new id then) or deleted, mostly while the mail waited in the outbox.
fn original_gone(kind: &ComposeKind, e: &anyhow::Error) -> bool {
    !matches!(kind, ComposeKind::New) && crate::api::http_status(e) == Some(404)
}

/// A reply that has its own people and subject goes as a new mail, only the link to the
/// conversation is lost and the quote when compose did not have it self. The people must
/// be the full list compose worked out (exact_recipients), else the sender could be
/// missing. A plain forward is not, it would go without the files of the original.
async fn as_new_mail(
    api: &impl MailApi,
    kind: &ComposeKind,
    draft: &Draft,
    e: anyhow::Error,
) -> Result<DraftRef> {
    let is_reply = matches!(kind, ComposeKind::Reply(_) | ComposeKind::ReplyAll(_));
    let has_people = draft.exact_recipients && !(draft.to.is_empty() && draft.cc.is_empty());
    if !is_reply || !has_people || draft.subject.trim().is_empty() {
        tracing::warn!("compose: the original mail is gone: {e:#}");
        bail!(
            "the original mail is not in the mailbox any more (moved or deleted), so this can not go as a reply. Open it and copy the text into a new mail"
        );
    }
    tracing::warn!("compose: the original mail is gone ({e:#}), the reply goes as a new mail");
    create(api, &ComposeKind::New).await
}

pub(super) fn can_send(kind: &ComposeKind, draft: &Draft, r: &DraftRef) -> Result<()> {
    let (to, cc) = final_recipients(draft, r);
    let any = !(to.is_empty() && cc.is_empty() && draft.bcc.is_empty());
    match kind {
        ComposeKind::Forward(_) if to.is_empty() => {
            bail!("a forward needs at least one To recipient")
        }
        _ if !any => bail!("add at least one recipient"),
        _ => Ok(()),
    }
}

/// Send a saved draft. With a send time exchange holds it until then.
pub async fn send_draft(api: &impl MailApi, draft_id: &str) -> Result<()> {
    api.request(post(format!("{}/send", message_path(draft_id)), json!({})))
        .await?;
    Ok(())
}

/// Save and send in one go. When the send fails the draft stays in Drafts.
pub async fn send(
    api: &impl MailApi,
    kind: &ComposeKind,
    draft: &Draft,
    existing: Option<DraftRef>,
) -> Result<()> {
    if api.personal() {
        let base = existing.clone().unwrap_or_default();
        // a ReplyToItem gets its people from the original on the server, the rest
        // must have them here
        let server_fills = matches!(kind, ComposeKind::Reply(_) | ComposeKind::ReplyAll(_))
            && !draft.own_quote;
        if !server_fills {
            can_send(kind, draft, &base)?;
        }
        let draft = &owa_draft(draft);
        let f = owa_parts(draft, &base)?;
        return crate::owa_calls::send(api, kind, draft, &f.parts(), existing).await;
    }
    let r = save(api, kind, draft, existing).await?;
    can_send(kind, draft, &r)?;
    send_draft(api, &r.id).await
}

/// Throw a draft away (it goes to Deleted Items like in outlook).
pub async fn discard(api: &impl MailApi, draft_id: &str) -> Result<()> {
    crate::actions::delete(api, draft_id, false).await
}

/// The readable draft of a mail that goes out encrypted: gone for good, not to Deleted
/// Items where it can still be read. Not there any more is fine too.
pub async fn discard_for_good(api: &impl MailApi, draft_id: &str) -> Result<()> {
    // the owa calls answer 200 with this code in it in stead of a 404
    let gone = |e: &anyhow::Error| {
        crate::api::http_status(e) == Some(404) || format!("{e:#}").contains("owa refused it: ErrorItemNotFound")
    };
    match crate::actions::delete(api, draft_id, true).await {
        Err(e) if !gone(&e) => Err(e),
        _ => Ok(()),
    }
}

/// `discard_for_good` for more drafts. Gives the ones that are still there.
pub async fn discard_all(api: &impl MailApi, ids: Vec<String>) -> Vec<String> {
    let mut left = Vec::new();
    for id in ids {
        if let Err(e) = discard_for_good(api, &id).await {
            tracing::warn!("a readable draft of an encrypted mail stays on the server: {e:#}");
            left.push(id);
        }
    }
    left
}

/// Open a draft from the Drafts folder again. The html body comes back as plain text
/// to edit, formatting is lost then.
pub async fn load_draft(api: &impl MailApi, id: &str) -> Result<(Draft, DraftRef)> {
    let path = format!(
        "{}?$select=Subject,ToRecipients,CcRecipients,BccRecipients,ReplyTo,From,Body,Importance,IsReadReceiptRequested,IsDeliveryReceiptRequested,Categories",
        message_path(id)
    );
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("the draft came back empty")?;
    // the editor takes the html as it is, formatting stays
    let body = html_of(&v);
    let flag = |k: &str| field(&v, k).and_then(Value::as_bool).unwrap_or(false);
    let draft = Draft {
        to: recipients(&v, "ToRecipients"),
        cc: recipients(&v, "CcRecipients"),
        bcc: recipients(&v, "BccRecipients"),
        reply_to: recipients(&v, "ReplyTo"),
        subject: field(&v, "Subject")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        body,
        html: true,
        importance: Importance::parse(
            field(&v, "Importance")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ),
        read_receipt: flag("IsReadReceiptRequested"),
        delivery_receipt: flag("IsDeliveryReceiptRequested"),
        categories: field(&v, "Categories")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        // an alias stays the From when the draft is opened again; the compose window
        // keeps it only when it is still an address of the account
        from: {
            let one = json!({ "From": [field(&v, "From").cloned().unwrap_or(Value::Null)] });
            crate::parse::recipients(&one, "From").into_iter().next().filter(|f| !f.is_empty())
        },
        ..Draft::default()
    };
    // the id it answers with: the same on outlook, on imap a draft made from the
    // copy in Drafts (that one is written on from here)
    let asked = id;
    let id = field(&v, "Id")
        .and_then(Value::as_str)
        .filter(|i| !i.is_empty() && i.len() <= 1000 && !i.chars().any(char::is_control))
        .unwrap_or(id);
    // without the list nobody knows the draft has files: with Encrypt on it was taken off
    // the server then, with the only copy of them
    let list = crate::attachments::list(api, id)
        .await
        .context("the files of the draft could not be read")?;
    // the pictures in the text (a drawing, a pasted one) come back with their bytes,
    // without them the editor dropped the <img> and the mail went without
    let pictures = crate::attachments::inline_files(api, id, &list).await;
    let (draft, uploaded) = with_pictures(draft, list, pictures);
    let r = DraftRef {
        id: id.to_owned(),
        uploaded,
        opened_from: (id != asked).then(|| asked.to_owned()),
        ..DraftRef::default()
    };
    Ok((draft, r))
}

pub(super) fn post(path: String, body: Value) -> FetchRequest {
    FetchRequest {
        method: Method::Post,
        path,
        body: Some(body),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    }
}

pub(super) fn id_of(v: &Value) -> Option<String> {
    field(v, "Id").and_then(Value::as_str).map(str::to_owned)
}

fn html_of(v: &Value) -> String {
    let body = field(v, "Body");
    let is_html = body
        .and_then(|b| field(b, "ContentType"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("html"));
    let content = body
        .and_then(|b| field(b, "Content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if is_html {
        content.to_owned()
    } else {
        text_to_html(content)
    }
}

/// The patch for the draft: everything the user can set in the compose window.
pub(crate) fn patch_json(d: &Draft, r: &DraftRef) -> Result<Value> {
    let (to, cc) = final_recipients(d, r);
    let subject = if d.subject.trim().is_empty() && !r.server_subject.is_empty() {
        r.server_subject.clone()
    } else {
        d.subject.chars().take(MAX_SUBJECT).collect()
    };
    let mut props = vec![json!({
        "PropertyId": "Integer 0x0036",
        "Value": d.sensitivity.mapi().to_string(),
    })];
    if let Some(at) = d.send_at {
        props.push(json!({ "PropertyId": "SystemTime 0x3FEF", "Value": utc_iso(at)? }));
    }
    if let Some(mark) = d.outbox_id.as_deref().filter(|m| crate::valid_mark(m)) {
        props.push(json!({ "PropertyId": crate::OUTBOX_MARK_PROP, "Value": mark }));
    }
    let categories: Vec<&str> = d
        .categories
        .iter()
        .map(String::as_str)
        .take(MAX_CATEGORIES)
        .collect();
    let mut v = json!({
        "Subject": subject,
        "Body": body_json(d, &r.quoted_html)?,
        "ToRecipients": recipient_list(&to, "To")?,
        "CcRecipients": recipient_list(&cc, "Cc")?,
        "BccRecipients": recipient_list(&d.bcc, "Bcc")?,
        "ReplyTo": recipient_list(&d.reply_to, "Reply to")?,
        "Importance": d.importance.as_str(),
        "IsReadReceiptRequested": d.read_receipt,
        "IsDeliveryReceiptRequested": d.delivery_receipt,
        "Categories": categories,
        "SingleValueExtendedProperties": props,
    });
    // an alias or send as: the server says no when the account may not use it
    if let Some(f) = d.from.as_deref().filter(|f| !f.trim().is_empty()) {
        v["From"] = from_json(f)?;
    }
    Ok(v)
}

fn body_json(d: &Draft, quoted: &str) -> Result<Value> {
    let quoted = if d.own_quote { "" } else { quoted };
    if d.body.len() > MAX_BODY_BYTES {
        bail!("the text is too long");
    }
    let html = if d.html {
        // the body is html from the editor already
        crate::format::mail_font(&d.body)
    } else {
        text_to_html(&d.body)
    };
    Ok(if !quoted.is_empty() {
        json!({ "ContentType": "HTML", "Content": insert_before_quote(&html, quoted) })
    } else if d.html {
        json!({ "ContentType": "HTML", "Content": format!("<html><body>{html}</body></html>") })
    } else {
        json!({ "ContentType": "Text", "Content": d.body })
    })
}

fn utc_iso(ts: i64) -> Result<String> {
    let t = chrono::DateTime::from_timestamp(ts, 0).context("send time is out of range")?;
    Ok(t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Subject, body (html or text), To and Cc as the owa route sends them, the same rules
/// as the patch of the rest route.
fn owa_parts(d: &Draft, r: &DraftRef) -> Result<OwaFields> {
    let fields = patch_json(d, r)?;
    let (to, cc) = final_recipients(d, r);
    Ok(OwaFields {
        subject: fields["Subject"].as_str().unwrap_or_default().to_owned(),
        body: fields["Body"]["Content"].as_str().unwrap_or_default().to_owned(),
        html: fields["Body"]["ContentType"].as_str() == Some("HTML"),
        to,
        cc,
    })
}

/// The owa route takes no link attachments: the links go in the text in stead, before
/// they were left off with only a line in the log
pub(super) fn owa_draft(d: &Draft) -> std::borrow::Cow<'_, Draft> {
    if d.links.is_empty() {
        return std::borrow::Cow::Borrowed(d);
    }
    tracing::info!("owa: {} link(s) go in the text of the mail", d.links.len());
    let links: Vec<&LinkAttachment> = d.links.iter().collect();
    std::borrow::Cow::Owned(Draft {
        links: Vec::new(),
        ..with_link_list(d, &links)
    })
}

/// The pictures go in the draft as inline files. They stay listed as uploaded, with
/// their own byte size: a save matches on name and size, so they are not sent twice.
/// A image the text does not show stays a file on the server, also one marked inline:
/// as picture it has no chip and would go out without the user seeing it
pub(super) fn with_pictures(
    mut draft: Draft,
    list: Vec<crate::attachments::AttachmentInfo>,
    pictures: Vec<crate::attachments::InlineFile>,
) -> (Draft, Vec<UploadedAttachment>) {
    // with the spelling of the text, the editor looks it up like that
    let pictures: Vec<(String, crate::attachments::InlineFile)> = pictures
        .into_iter()
        .filter_map(|p| Some((img_cid(&draft.body, &p.cid)?, p)))
        .collect();
    // with the content key: a picture deleted in the text later is then known as ours
    let key = |p: &crate::attachments::InlineFile| {
        Attachment {
            name: p.name.clone(),
            content_type: p.content_type.clone(),
            bytes: p.bytes.clone(),
            inline_id: Some(p.cid.clone()),
        }
        .content_key()
    };
    let uploaded = list
        .into_iter()
        .map(|a| {
            let pic = pictures
                .iter()
                .map(|(_, p)| p)
                .find(|p| a.content_id.as_deref() == Some(p.cid.as_str()));
            UploadedAttachment {
                size: pic.map_or(a.size, |p| p.bytes.len() as u64),
                id: a.id,
                name: a.name,
                hash: pic.map(key),
                link: Some(a.link.is_some()),
            }
        })
        .collect();
    draft.attachments = pictures
        .into_iter()
        .map(|(cid, p)| Attachment {
            name: p.name,
            content_type: p.content_type,
            bytes: p.bytes,
            inline_id: Some(cid),
        })
        .collect();
    (draft, uploaded)
}

/// What `owa_parts` gives, owned, `parts()` lends it to the owa json.
struct OwaFields {
    subject: String,
    body: String,
    html: bool,
    to: Vec<String>,
    cc: Vec<String>,
}

impl OwaFields {
    fn parts(&self) -> crate::owa::Parts<'_> {
        crate::owa::Parts {
            subject: &self.subject,
            body: &self.body,
            body_html: self.html,
            to: &self.to,
            cc: &self.cc,
        }
    }
}
