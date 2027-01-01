// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail encrypted with Microsoft Purview: the open mail is only its wrapper, the
//! text comes from owa (see mail::protected). Shown, never put in the cache.

use lang::tr;
use gpui::Context;

use crate::state::Shell;

impl Shell {
    /// The open mail is a protected wrapper: ask the real text. Quietly when it fails,
    /// the wrapper with its "Read the message" button stays then.
    pub(crate) fn open_protected(&mut self, id: &str, cx: &mut Context<Self>) {
        let wrapped = self
            .body
            .as_ref()
            .filter(|b| b.id == id)
            .and_then(|b| b.html.as_deref())
            .is_some_and(mail::protected::is_wrapper);
        // a imap account has no handle, its mails come never from purview this way
        if !wrapped || self.demo {
            return;
        }
        let Some(h) = self.handle.clone() else {
            return;
        };
        let (mid, generation) = (id.to_owned(), self.account_gen);
        let ask = mid.clone();
        let job = self.rt.spawn(async move {
            match mail::protected::open(&h.click(), &ask).await {
                Ok(found) => Some(found),
                Err(e) => {
                    tracing::info!("protected mail not opened through owa: {e:#}");
                    None
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let Some((content, is_html)) = job.await.ok().flatten() else {
                return;
            };
            // up to 4 MB of html: the text and the styled lines off the ui thread, like
            // after_open does for a big mail
            let made = cx
                .background_executor()
                .spawn(async move {
                    if is_html {
                        let text = mail::format::html_to_text(&content);
                        let rich = mail::format::html_to_rich(&content);
                        Opened { text, html: Some(content), rich }
                    } else {
                        Opened { text: content, html: None, rich: Vec::new() }
                    }
                })
                .await;
            let _ = this.update(cx, |s, cx| s.protected_arrives(&mid, generation, made, cx));
        })
        .detach();
    }

    fn protected_arrives(&mut self, id: &str, generation: u64, made: Opened, cx: &mut Context<Self>) {
        // a other mail or account opened in the mean time
        if self.account_gen != generation || self.selected_message.as_deref() != Some(id) {
            return;
        }
        let Some(body) = self.body.as_mut().filter(|b| b.id == id) else {
            return;
        };
        body.text = made.text;
        body.html = made.html;
        self.rich = made.rich;
        self.render_mail(false, cx);
        self.notice = Some(tr!("Protected mail opened. Its text is not kept on this computer").into());
        cx.notify();
    }
}

/// The opened mail, made ready in the background.
struct Opened {
    text: String,
    html: Option<String>,
    rich: Vec<mail::format::RichLine>,
}
