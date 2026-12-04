// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pictures from the web in the quote of a reply or forward. Like outlook they come
//! along as inline pictures: each https picture gets a content id when the quote is
//! made, the file is fetched in the background and goes with the mail. Only when the
//! reader would show the pictures of that mail, else they stay out like before.

use std::collections::HashMap;

use gpui::Context;
use mail::Attachment;

use super::{ComposeView, picture_of};

/// at most this many web pictures of one quote are fetched
pub(super) const MAX_PICTURES: usize = 20;
/// one picture and all of them together, at most
const MAX_ONE: usize = 3 * 1024 * 1024;
const MAX_ALL: usize = 12 * 1024 * 1024;
/// all fetching of one quote together stops after this
const WAIT_ALL: std::time::Duration = std::time::Duration::from_secs(30);

/// (address, content id) for the web pictures of the quoted html, in their order.
pub(super) fn plan(html: &str, stamp: i64) -> Vec<(String, String)> {
    richtext::web_pictures(html, MAX_PICTURES)
        .into_iter()
        .enumerate()
        .map(|(i, url)| (url, format!("web{}.{stamp}@kopermail", i + 1)))
        .collect()
}

pub(super) fn ids(plan: &[(String, String)]) -> HashMap<String, String> {
    plan.iter().cloned().collect()
}

/// The type of a picture by its first bytes, the header of a server can lie. Only
/// what the editor can show.
fn sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else {
        None
    }
}

/// The file of one fetched picture, None when it is no picture the editor can show.
fn attachment(n: usize, cid: &str, bytes: Vec<u8>) -> Option<Attachment> {
    let (content_type, ext) = sniff(&bytes)?;
    Some(Attachment {
        name: format!("picture{n}.{ext}"),
        content_type: content_type.into(),
        bytes,
        inline_id: Some(cid.to_owned()),
    })
}

impl ComposeView {
    /// Fetch the web pictures of the quote off the ui thread. A picture that comes goes
    /// in the text and with the mail; one that fails goes out of the text again.
    pub(super) fn load_web_pictures(&mut self, plan: Vec<(String, String)>, cx: &mut Context<Self>) {
        if plan.is_empty() {
            return;
        }
        let urls: Vec<String> = plan.iter().map(|(u, _)| u.clone()).collect();
        let demo = self.demo;
        let job = self.rt.spawn(async move {
            if demo {
                // the demo never goes on the internet: a made-up picture for each
                return urls
                    .iter()
                    .map(|_| Some(("image/png".to_owned(), crate::demo::sample_picture())))
                    .collect();
            }
            let n = urls.len();
            let fetch = crate::mail_view::fetch_quote_pictures(urls, MAX_ONE, MAX_ALL);
            tokio::time::timeout(WAIT_ALL, fetch).await.unwrap_or_else(|_| {
                tracing::info!("quote pictures: not all came in time");
                vec![None; n]
            })
        });
        cx.spawn(async move |this, cx| {
            let got = job.await.unwrap_or_default();
            let _ = this.update(cx, |v, cx| v.web_pictures_came(&plan, got, cx));
        })
        .detach();
    }

    fn web_pictures_came(
        &mut self,
        plan: &[(String, String)],
        got: Vec<Option<(String, Vec<u8>)>>,
        cx: &mut Context<Self>,
    ) {
        let mut failed = Vec::new();
        let mut came = 0;
        let mut got = got.into_iter();
        for (i, (_, cid)) in plan.iter().enumerate() {
            let file = got
                .next()
                .flatten()
                .and_then(|(_, bytes)| attachment(i + 1, cid, bytes))
                .and_then(|att| picture_of(&att).map(|pic| (att, pic)));
            let Some((att, pic)) = file else {
                failed.push(cid.clone());
                continue;
            };
            self.editor.update(cx, |e, _| e.add_picture(cid, pic));
            if !self.attachments.iter().any(|a| a.inline_id.as_deref() == Some(cid)) {
                self.attachments.push(att);
            }
            came += 1;
        }
        tracing::debug!(came, failed = failed.len(), "quote web pictures");
        self.editor.update(cx, |e, cx| e.drop_pictures(&failed, cx));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_web_picture_gets_its_own_id() {
        let p = plan(
            "<img src='https://a.example/1.png'><img src='http://b.example/2.png'>\
             <img src='https://a.example/1.png'><img src='https://c.example/3.jpg'>",
            42,
        );
        assert_eq!(
            p,
            vec![
                ("https://a.example/1.png".to_owned(), "web1.42@kopermail".to_owned()),
                ("https://c.example/3.jpg".to_owned(), "web2.42@kopermail".to_owned()),
            ]
        );
        assert_eq!(ids(&p).get("https://c.example/3.jpg").map(String::as_str), Some("web2.42@kopermail"));
    }

    #[test]
    fn the_type_comes_from_the_bytes() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest").map(|t| t.0), Some("image/png"));
        assert_eq!(sniff(&[0xff, 0xd8, 0xff, 0xe0]).map(|t| t.0), Some("image/jpeg"));
        assert_eq!(sniff(b"GIF89a...").map(|t| t.0), Some("image/gif"));
        assert_eq!(sniff(b"<html>not a picture"), None);
        assert_eq!(sniff(b"RIFF....WEBP"), None);
        let a = attachment(2, "web2.1@kopermail", b"GIF89a..".to_vec()).unwrap();
        assert_eq!(a.name, "picture2.gif");
        assert_eq!(a.inline_id.as_deref(), Some("web2.1@kopermail"));
    }
}
