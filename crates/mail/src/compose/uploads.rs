// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Attachments that go up with a draft, also the big ones in parts.

use super::*;

/// Only the file name, no path, no control characters.
pub(crate) fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).take(255).collect();
    if cleaned.trim().is_empty() {
        "attachment".into()
    } else {
        cleaned
    }
}

/// a local file as it is matched: name, size and content key
type NameSizeKey = (String, u64, u64);
type Fits<'a> = &'a dyn Fn(&UploadedAttachment, &NameSizeKey) -> bool;

/// The names of the files that are only on the server draft: no local file or link of
/// `draft` is behind them. A mail made from the local files alone goes without these.
/// One local file counts for one entry, the entries on the remove list do not count.
/// Only files the server put there count (no `hash`): one that went up from here was a
/// local file, is it not in `draft` any more the user took it off (a picture deleted in
/// the text has no chip and stays in `uploaded`). A entry of size 0 is a cloud link
pub fn only_on_server(draft: &Draft, r: &DraftRef) -> Vec<String> {
    let items = ItemCopies::of(draft);
    let mut left: Vec<&UploadedAttachment> =
        r.uploaded.iter().filter(|u| !r.remove.contains(&u.id)).collect();
    let mut local: Vec<NameSizeKey> = draft
        .attachments
        .iter()
        .map(|a| (clean_file_name(&a.name), a.bytes.len() as u64, a.content_key()))
        .collect();
    // the sure pairs first, else a file takes the entry of a other one: by content, then
    // by name and size (own files before copies), a copy of a attached mail by its name last
    let sure = |u: &UploadedAttachment, (_, _, key): &NameSizeKey| u.hash == Some(*key);
    let own = |u: &UploadedAttachment, (name, size, key): &NameSizeKey| {
        !items.has(*key) && u.stands_for(name, *size, *key, false)
    };
    let same = |u: &UploadedAttachment, (name, size, key): &NameSizeKey| u.stands_for(name, *size, *key, false);
    let copy = |u: &UploadedAttachment, (name, size, key): &NameSizeKey| {
        u.stands_for(name, *size, *key, items.has(*key))
    };
    let rules: [Fits; 4] = [&sure, &own, &same, &copy];
    for fits in rules {
        local.retain(|l| match left.iter().position(|u| fits(u, l)) {
            Some(i) => {
                left.remove(i);
                false
            }
            None => true,
        });
    }
    left.retain(|u| u.hash.is_none() && u.size > 0);
    left.into_iter().map(|u| u.name.clone()).collect()
}

/// The files of `new` not on the server yet. A file is known by its content, a entry
/// without a key (put there by the server, or a old row) by name and size, and every
/// entry stands for one file only: two same files go both
pub(crate) fn not_uploaded<'a>(
    new: &'a [Attachment],
    uploaded: &[UploadedAttachment],
    items: ItemCopies<'_>,
) -> Vec<&'a Attachment> {
    let mut taken = vec![false; uploaded.len()];
    new.iter()
        .filter(|a| {
            let key = a.content_key();
            let name = clean_file_name(&a.name);
            let size = a.bytes.len() as u64;
            let hit = uploaded
                .iter()
                .enumerate()
                .position(|(i, u)| !taken[i] && u.stands_for(&name, size, key, items.has(key)));
            match hit {
                Some(i) => {
                    taken[i] = true;
                    false
                }
                None => true,
            }
        })
        .collect()
}

pub(super) fn check_attachments(
    new: &[Attachment],
    uploaded: &[UploadedAttachment],
    items: ItemCopies<'_>,
) -> Result<()> {
    // a file over MAX_ATTACHMENT_BYTES goes in pieces (upload session), only the total
    // of the mail has a limit
    // a file that is on the server already counts once, not also as its local copy
    let total = not_uploaded(new, uploaded, items)
        .iter()
        .map(|a| a.bytes.len() as u64)
        .sum::<u64>()
        + uploaded.iter().map(|a| a.size).sum::<u64>();
    if total > MAX_TOTAL_ATTACHMENT_BYTES as u64 {
        bail!(
            "attachments are {} KB together, the limit is {} KB",
            total / 1024,
            MAX_TOTAL_ATTACHMENT_BYTES / 1024
        );
    }
    Ok(())
}

pub(crate) fn file_json(a: &Attachment, html: bool) -> Value {
    let mut body = json!({
        "@odata.type": "#Microsoft.OutlookServices.FileAttachment",
        "Name": clean_file_name(&a.name),
        "ContentType": a.content_type,
        "ContentBytes": base64::engine::general_purpose::STANDARD.encode(&a.bytes),
    });
    // a plain text mail can not show a picture, then it is a normal attachment
    if let Some(cid) = a.inline_id.as_ref().filter(|_| html) {
        body["IsInline"] = json!(true);
        body["ContentId"] = json!(cid);
    }
    body
}

pub(super) async fn upload_link(
    api: &impl MailApi,
    draft_id: &str,
    l: &LinkAttachment,
) -> Result<UploadedAttachment> {
    let body = json!({
        "@odata.type": "#Microsoft.OutlookServices.ReferenceAttachment",
        "Name": l.name,
        "SourceUrl": l.url,
        "ProviderType": l.provider(),
        "Permission": "view",
        "IsFolder": false,
    });
    let path = format!("{}/attachments", message_path(draft_id));
    let answer = api.request(post(path, body)).await?;
    Ok(UploadedAttachment {
        id: answer.as_ref().and_then(id_of).unwrap_or_default(),
        name: l.name.clone(),
        size: 0,
        hash: None,
    })
}

/// When the server takes no link attachments the links go in the text instead.
pub(super) fn with_link_list(d: &Draft, links: &[&LinkAttachment]) -> Draft {
    let body = if d.html {
        // the urls passed LinkAttachment::new, https only and no quotes
        let items: String = links
            .iter()
            .map(|l| {
                format!(
                    "<li><a href=\"{}\">{}</a></li>",
                    l.url.replace('&', "&amp;"),
                    text_to_html(&l.name)
                )
            })
            .collect();
        format!(
            "{}<div><br></div><div><b>Shared files</b></div><ul>{items}</ul>",
            d.body
        )
    } else {
        let items: Vec<String> = links
            .iter()
            .map(|l| format!("- {}: {}", l.name, l.url))
            .collect();
        format!(
            "{}\n\nShared files\n{}",
            d.body.trim_end(),
            items.join("\n")
        )
    };
    Draft { body, ..d.clone() }
}

/// A file too big for one request: an upload session, then the file in pieces.
async fn upload_large(
    api: &impl MailApi,
    draft_id: &str,
    a: &Attachment,
    html: bool,
) -> Result<UploadedAttachment> {
    let name = clean_file_name(&a.name);
    let total = a.bytes.len();
    let mut item = json!({"AttachmentType": "File", "Name": name, "Size": total});
    if let Some(cid) = a.inline_id.as_ref().filter(|_| html) {
        item["IsInline"] = json!(true);
        item["ContentId"] = json!(cid);
    }
    let path = format!("{}/attachments/createUploadSession", message_path(draft_id));
    let answer = api
        .request(post(path, json!({ "AttachmentItem": item })))
        .await
        .with_context(|| format!("{name} is too big for one go and no upload session was given"))?
        .context("the upload session came back empty")?;
    let url = field(&answer, "UploadUrl")
        .and_then(Value::as_str)
        .context("the upload session has no address")?
        .to_owned();
    for (i, part) in a.bytes.chunks(UPLOAD_PIECE).enumerate() {
        let start = i * UPLOAD_PIECE;
        let end = start + part.len() - 1;
        let req = FetchRequest {
            method: Method::Put,
            path: url.clone(),
            body: None,
            prefer: None,
            binary: false,
            chunk: Some(session::Chunk {
                data: base64::engine::general_purpose::STANDARD.encode(part),
                range: format!("bytes {start}-{end}/{total}"),
            }),
            text_body: false,
            image: None,
            piece: None,
        };
        api.request(req)
            .await
            .with_context(|| format!("a piece of {name} did not arrive"))?;
        crate::upload_progress::report(&a.name, total as u64, (end + 1) as u64);
    }
    Ok(UploadedAttachment {
        id: String::new(),
        name,
        size: total as u64,
        hash: None,
    })
}

pub(super) async fn upload(
    api: &impl MailApi,
    draft_id: &str,
    a: &Attachment,
    html: bool,
) -> Result<UploadedAttachment> {
    let size = a.bytes.len() as u64;
    crate::upload_progress::report(&a.name, size, 0);
    let out = upload_one(api, draft_id, a, html).await;
    crate::upload_progress::finish(&a.name, size);
    // the content key: a next save knows this one, also between two same named files
    out.map(|u| UploadedAttachment { hash: Some(a.content_key()), ..u })
}

async fn upload_one(
    api: &impl MailApi,
    draft_id: &str,
    a: &Attachment,
    html: bool,
) -> Result<UploadedAttachment> {
    if a.bytes.len() > MAX_ATTACHMENT_BYTES {
        return upload_large(api, draft_id, a, html).await;
    }
    let name = clean_file_name(&a.name);
    let body = file_json(a, html);
    let path = format!("{}/attachments", message_path(draft_id));
    let answer = api.request(post(path, body)).await?;
    Ok(UploadedAttachment {
        id: answer.as_ref().and_then(id_of).unwrap_or_default(),
        name,
        size: a.bytes.len() as u64,
        hash: None,
    })
}
