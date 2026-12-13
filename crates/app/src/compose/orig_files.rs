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
use mail::attachments::{AttachmentInfo, MAX_DOWNLOAD_BYTES};

use super::ComposeView;

/// what a reply or forward takes of `a`
pub(crate) fn wanted(a: &AttachmentInfo, files_too: bool) -> bool {
    if a.is_item || a.link.is_some() || a.size > MAX_DOWNLOAD_BYTES {
        return false;
    }
    let in_text = a.inline && a.content_id.is_some();
    in_text || (files_too && !a.inline)
}

/// a too big one or a attached mail can not come along: the user hears it
pub(crate) fn left_out(list: &[AttachmentInfo]) -> Vec<String> {
    list.iter()
        .filter(|a| !a.inline && (a.is_item || a.size > MAX_DOWNLOAD_BYTES))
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
        // Send waits for these, see send_waits_for_uploads
        self.originals_coming(cx);
        let task = self.rt.spawn(async move {
            // the kept one, else the server. A empty kept list is no answer: it was kept
            // before the files were known, the forward came without any file and nothing
            // in the log said why
            let mut from = "cache";
            let mut list = mail::offline::cached_list(&store, &mid).unwrap_or_default();
            if list.is_empty()
                && let Some(h) = &handle
            {
                from = "server";
                list = mail::attachments::list(h, &mid).await.unwrap_or_else(|e| {
                    tracing::warn!("compose: the files of the original are not listed: {e:#}");
                    Vec::new()
                });
            }
            let take = list.iter().filter(|a| wanted(a, files_too)).count();
            tracing::info!(
                "compose: the original has {} file(s) ({from}), {take} go along",
                list.len()
            );
            let mut got = Vec::new();
            let mut failed = Vec::new();
            for a in list.iter().filter(|a| wanted(a, files_too)) {
                let bytes = match mail::offline::cached_file(&store, &mid, &a.id) {
                    Some(b) => Ok(b),
                    None => match &handle {
                        Some(h) => mail::attachments::download(h, &mid, a)
                            .await
                            .map_err(|e| format!("{e:#}")),
                        None => Err("offline".to_owned()),
                    },
                };
                match bytes {
                    Ok(b) if !b.is_empty() => got.push(as_attachment(a, b)),
                    Ok(_) => failed.push(a.name.clone()),
                    Err(e) => {
                        tracing::warn!("compose: {} of the original not fetched: {e}", a.name);
                        failed.push(a.name.clone());
                    }
                }
            }
            if files_too {
                failed.extend(left_out(&list));
            }
            (got, failed)
        });
        cx.spawn(async move |this, cx| {
            let Ok((got, failed)) = task.await else {
                let _ = this.update(cx, |v, cx| {
                    v.status = Some(
                        "The files of the original could not be fetched. Add them yourself if they must go along"
                            .into(),
                    );
                    v.originals_in(true, cx);
                });
                return;
            };
            let _ = this.update(cx, |v, cx| v.take_original_files(got, failed, cx));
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
            if twice {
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
        let big = att("huge.zip", false, None, MAX_DOWNLOAD_BYTES + 1);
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
