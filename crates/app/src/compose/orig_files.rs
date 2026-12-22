// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The files of the original in a reply or forward, like outlook: a forward shows the
//! attachments of the original as files of the new mail (you can take one off), and
//! the pictures in the quote (cid:) come in so they are no grey boxes. A reply only
//! takes the pictures, outlook leaves the attachments of a reply off too.
//! First from the offline cache, else from the server. Before a forward on the web
//! route went without its files and you saw nothing of them.

use gpui::Context;
use mail::Attachment;
use mail::attachments::AttachmentInfo;

/// a file over what a mail takes in total never goes along, no use fetching it
const MAX_ORIG_BYTES: u64 = mail::MAX_TOTAL_ATTACHMENT_BYTES as u64;

use super::ComposeView;

/// what a reply or forward takes of `a`
pub(crate) fn wanted(a: &AttachmentInfo, files_too: bool) -> bool {
    if a.is_item || a.link.is_some() || a.size > MAX_ORIG_BYTES {
        return false;
    }
    let in_text = a.inline && a.content_id.is_some();
    in_text || (files_too && !a.inline)
}

/// a too big one or a attached mail can not come along: the user hears it
pub(crate) fn left_out(list: &[AttachmentInfo]) -> Vec<String> {
    list.iter()
        .filter(|a| !a.inline && (a.is_item || a.size > MAX_ORIG_BYTES))
        .map(|a| a.name.clone())
        .collect()
}

fn as_attachment(a: &AttachmentInfo, bytes: Vec<u8>) -> Attachment {
    Attachment {
        name: a.name.clone(),
        content_type: a.content_type.to_ascii_lowercase(),
        bytes,
        inline_id: a.content_id.clone().filter(|_| a.inline),
    }
}

/// The files of the original that go along with a reply or forward, as (got, failed
/// names): the kept ones, what the reader had in memory, else the server. Err only
/// when the list of the server failed, then nothing is known. `who` is for the log.
/// Then the files left out on purpose (too big, a attached item), never fetched. The
/// last is the error of the first download that failed, without the file name, so the
/// outbox can tell a timeout from a "no"
pub(crate) async fn fetch_originals(
    store: &std::sync::Mutex<store::Store>,
    handle: Option<&session::SessionHandle>,
    mid: &str,
    files_too: bool,
    who: &str,
) -> anyhow::Result<(Vec<Attachment>, Vec<String>, Vec<String>, Option<String>)> {
    // the kept one, else the server. A empty kept list is no answer: it was kept
    // before the files were known, the forward came without any file and nothing
    // in the log said why
    let mut from = "cache";
    let mut list = mail::offline::cached_list(store, mid).unwrap_or_default();
    // what the reader fetched of this mail just before, in memory
    let recent = mail::attachments::recall_pictures(mid);
    if list.is_empty()
        && let Some((l, _)) = &recent
    {
        from = "reader";
        list = l.clone();
    }
    if list.is_empty()
        && let Some(h) = handle
    {
        from = "server";
        list = mail::attachments::list(h, mid).await?;
    }
    let take = list.iter().filter(|a| wanted(a, files_too)).count();
    tracing::info!("{who}: the original has {} file(s) ({from}), {take} go along", list.len());
    let mut got = Vec::new();
    let mut failed = Vec::new();
    let mut why = None;
    for a in list.iter().filter(|a| wanted(a, files_too)) {
        let seen = recent.as_ref().and_then(|(_, pics)| {
            let cid = a.content_id.as_deref()?;
            pics.iter().find(|(c, _)| c == cid).map(|(_, b)| b.clone())
        });
        let bytes = match mail::offline::cached_file(store, mid, &a.id).or(seen) {
            Some(b) => Ok(b),
            None => match handle {
                Some(h) => mail::attachments::download(h, mid, a)
                    .await
                    .map_err(|e| format!("{e:#}")),
                None => Err("offline".to_owned()),
            },
        };
        match bytes {
            Ok(b) if !b.is_empty() => got.push(as_attachment(a, b)),
            Ok(_) => failed.push(a.name.clone()),
            Err(e) => {
                tracing::warn!("{who}: {} of the original not fetched: {e}", a.name);
                failed.push(a.name.clone());
                why.get_or_insert(e);
            }
        }
    }
    let left = if files_too { left_out(&list) } else { Vec::new() };
    Ok((got, failed, left, why))
}

/// the start of every outbox error about the files of the original. Such a error comes
/// before the send, the mail did not go out, so no look in Sent Items after it
pub(crate) const ORIGINALS_NOT_IN: &str = "the files of the original are not in yet";

/// The outbox, right before a send that went before the files were in: they are put
/// in the draft now. A picture taken out of the text stays out, a file that is there
/// already comes not twice. Err when one is missing: the mail may not go without it
pub(crate) async fn add_originals(
    store: &std::sync::Mutex<store::Store>,
    handle: &session::SessionHandle,
    mut draft: mail::Draft,
) -> anyhow::Result<(mail::Draft, Vec<String>)> {
    let Some(o) = draft.originals.take() else {
        return Ok((draft, Vec::new()));
    };
    let (got, failed, left, why) =
        fetch_originals(store, Some(handle), &o.message_id, o.files_too, "outbox")
            .await
            .map_err(|e| anyhow::anyhow!("{ORIGINALS_NOT_IN}: {e:#}"))?;
    // like in compose: those never go along, the mail goes without them
    if !left.is_empty() {
        tracing::info!("outbox: left out of the original (too big or a item): {}", left.join(", "));
    }
    if !failed.is_empty() {
        // no file names in the text: classify reads it, a name with "timeout" in it
        // would make a retry of a "no"
        tracing::warn!("outbox: not taken from the original: {}", failed.join(", "));
        let why = why.unwrap_or_else(|| "left out or empty, open it to see which".into());
        anyhow::bail!("{ORIGINALS_NOT_IN}, {} file(s) missing: {why}", failed.len());
    }
    merge_originals(&mut draft, got);
    // the left out ones go back: the user hears the forward went without them
    Ok((draft, left))
}

/// puts the fetched files in the draft: not a picture the user took out of the text,
/// not a file that is in there already
fn merge_originals(draft: &mut mail::Draft, got: Vec<Attachment>) {
    for a in got {
        let gone = a
            .inline_id
            .as_ref()
            .is_some_and(|cid| !draft.body.contains(&format!("cid:{cid}")));
        let twice = draft.attachments.iter().any(|b| {
            b.name == a.name && b.bytes.len() == a.bytes.len() && b.inline_id == a.inline_id
        });
        if !gone && !twice {
            draft.attachments.push(a);
        }
    }
}

impl ComposeView {
    /// Start fetching: the whole list of the original from the cache, else the server.
    /// Not the list of the reader, that one leaves the pictures of the text out (outlook
    /// hides them there) and the quote kept its grey boxes.
    pub(super) fn fetch_original_files(
        &mut self,
        mid: String,
        files_too: bool,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            return;
        }
        let (store, handle) = (self.store.clone(), self.handle.clone());
        // a Send before they are in hands this to the outbox, that one gets them then
        self.originals_need = Some(mail::OriginalFiles { message_id: mid.clone(), files_too });
        // Send waits for these, see send_waits_for_uploads
        self.originals_coming(cx);
        let task = self.rt.spawn(async move {
            fetch_originals(&store, handle.as_ref(), &mid, files_too, "compose")
                .await
                .inspect_err(|e| {
                    tracing::warn!("compose: the files of the original are not listed: {e:#}")
                })
        });
        cx.spawn(async move |this, cx| {
            // a list that failed is no "nothing to take": the user hears it
            let Ok(Ok((got, mut failed, left, _))) = task.await else {
                let _ = this.update(cx, |v, cx| {
                    v.status = Some(
                        "The files of the original could not be fetched. Add them yourself if they must go along"
                            .into(),
                    );
                    v.originals_in(true, cx);
                });
                return;
            };
            failed.extend(left);
            let _ = this.update(cx, |v, cx| {
                v.take_original_files(got, failed, cx);
                // one fetch per view: after this a picture with that cid is the users
                v.originals_body = None;
            });
        })
        .detach();
    }

    fn take_original_files(
        &mut self,
        got: Vec<Attachment>,
        failed: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        for a in got {
            // the same file the user put on himself, or a second answer: once only
            let twice = self.attachments.iter().any(|b| {
                b.name == a.name && b.bytes.len() == a.bytes.len() && b.inline_id == a.inline_id
            });
            // back from the outbox: a picture the user took out of the text stays out
            let removed = self.originals_body.as_ref().is_some_and(|body| {
                a.inline_id.as_ref().is_some_and(|c| !body.contains(&format!("cid:{c}")))
            });
            if twice || removed {
                continue;
            }
            if let (Some(cid), Some(pic)) = (a.inline_id.clone(), super::picture_of(&a)) {
                self.editor.update(cx, |e, cx| {
                    e.add_picture(&cid, pic);
                    cx.notify();
                });
            }
            self.attachments.push(a);
        }
        if !failed.is_empty() {
            self.status = Some(format!(
                "Not taken from the original: {}. Add it yourself if it must go along",
                failed.join(", ")
            ));
        }
        // after the files are in the list: a waiting Send takes them with it
        let missing = !failed.is_empty();
        self.originals_in(missing, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(name: &str, inline: bool, cid: Option<&str>, size: u64) -> AttachmentInfo {
        AttachmentInfo {
            id: name.into(),
            name: name.into(),
            content_type: "image/png".into(),
            size,
            inline,
            is_item: false,
            content_id: cid.map(str::to_owned),
            link: None,
        }
    }

    #[test]
    fn a_forward_takes_files_and_pictures_a_reply_only_pictures() {
        let file = att("plan.docx", false, None, 10);
        let pic = att("logo.png", true, Some("logo1"), 10);
        let big = att("huge.zip", false, None, MAX_ORIG_BYTES + 1);
        assert!(wanted(&file, true) && wanted(&pic, true) && !wanted(&big, true));
        assert!(!wanted(&file, false) && wanted(&pic, false));
        assert_eq!(left_out(&[file, pic, big]), vec!["huge.zip".to_owned()]);
    }

    #[test]
    fn a_text_picture_keeps_its_cid_a_file_not() {
        let pic = as_attachment(&att("a.png", true, Some("c1"), 3), vec![1, 2, 3]);
        assert_eq!(pic.inline_id.as_deref(), Some("c1"));
        let file = as_attachment(&att("b.png", false, Some("c2"), 3), vec![1, 2, 3]);
        assert_eq!(file.inline_id, None);
    }
}

#[cfg(test)]
mod outbox_tests {
    use super::*;

    fn file(name: &str, cid: Option<&str>) -> Attachment {
        Attachment {
            name: name.into(),
            bytes: vec![1, 2, 3],
            inline_id: cid.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn originals_skip_pictures_taken_out_and_files_already_there() {
        let mut d = mail::Draft {
            body: r#"<p>hi</p><img src="cid:keep">"#.into(),
            attachments: vec![file("report.pdf", None)],
            ..Default::default()
        };
        merge_originals(
            &mut d,
            vec![
                file("a.png", Some("keep")),
                file("b.png", Some("removed")),
                file("report.pdf", None),
                file("other.pdf", None),
            ],
        );
        let names: Vec<_> = d.attachments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["report.pdf", "a.png", "other.pdf"]);
    }

    #[test]
    fn an_old_outbox_row_without_the_note_still_loads() {
        let old = serde_json::to_value(mail::Draft::default()).unwrap();
        let mut obj = old.as_object().unwrap().clone();
        obj.remove("originals");
        let d: mail::Draft = serde_json::from_value(obj.into()).unwrap();
        assert!(d.originals.is_none());
    }
}
