// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail back from the Outbox (or a saved draft): its pictures in the text can be on
//! the server draft only (an autosave sent them up). Those cids are asked from the
//! draft, else they stayed grey boxes.

use gpui::Context;
use mail::Attachment;

use super::{ComposeView, picture_of};

/// cids in the text that have no picture yet
pub(crate) fn missing(in_text: &[String], known: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = in_text.iter().filter(|c| !known(c)).cloned().collect();
    out.sort();
    out.dedup();
    out
}

impl ComposeView {
    pub(super) fn load_draft_pictures(&mut self, cx: &mut Context<Self>) {
        let missing = {
            let e = self.editor.read(cx);
            missing(&e.picture_ids(), &|c| e.pictures.contains_key(c))
        };
        if missing.is_empty() {
            return;
        }
        let (Some(h), Some(id), false) = (
            self.handle.clone(),
            self.dref.as_ref().map(|r| r.id.clone()),
            self.demo,
        ) else {
            tracing::info!("draft: {} picture(s) in the text without a file here", missing.len());
            return;
        };
        let job = self.rt.spawn(async move {
            let list = mail::attachments::list(&h, &id).await?;
            anyhow::Ok(mail::attachments::inline_files(&h, &id, &list).await)
        });
        cx.spawn(async move |this, cx| {
            let files = match job.await {
                Ok(Ok(f)) => f,
                Ok(Err(e)) => {
                    tracing::warn!("pictures of the draft not loaded: {e:#}");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update(cx, |v, cx| {
                for f in files.into_iter().filter(|f| missing.contains(&f.cid)) {
                    let att = Attachment {
                        name: f.name,
                        content_type: f.content_type,
                        bytes: f.bytes,
                        inline_id: Some(f.cid.clone()),
                    };
                    if let Some(pic) = picture_of(&att) {
                        v.editor.update(cx, |e, cx| {
                            e.add_picture(&f.cid, pic);
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_unknown_cids_once() {
        let text = vec!["b@x".to_owned(), "a@x".to_owned(), "b@x".to_owned()];
        assert_eq!(missing(&text, &|c| c == "a@x"), vec!["b@x".to_owned()]);
        assert!(missing(&text, &|_| true).is_empty());
    }
}
