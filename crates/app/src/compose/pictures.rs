// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pictures in the text: the ones of a quote, new ones and the preview.

use lang::{tr, trn};
use super::*;

/// The whole original as a file when the quote has only the first part of it.
pub(super) fn big_original(
    original: Option<&(MessageSummary, Option<outlook_core::MessageBody>)>,
) -> Vec<Attachment> {
    let Some((_, Some(b))) = original else {
        return Vec::new();
    };
    let page = match &b.html {
        Some(html) if mail::format::trim_html(html, QUOTE_MAX).1 => html.clone(),
        None if b.text.len() > QUOTE_MAX => format!(
            "<html><body><div style=\"white-space:pre-wrap\">{}</div></body></html>",
            mail::format::text_to_html(&b.text)
        ),
        _ => return Vec::new(),
    };
    vec![Attachment {
        name: "original-mail.html".into(),
        content_type: "text/html".into(),
        bytes: page.into_bytes(),
        inline_id: None,
    }]
}

/// Size and pixels of a picture file, None when it is no picture we can read.
pub(crate) fn picture_of(a: &Attachment) -> Option<crate::editor::layout::Picture> {
    let format = match a.content_type.as_str() {
        "image/png" => gpui::ImageFormat::Png,
        "image/jpeg" => gpui::ImageFormat::Jpeg,
        "image/gif" => gpui::ImageFormat::Gif,
        _ => return None,
    };
    // the size after the exif turn, gpui draws it turned too
    let (w, h) = crate::editor::picfx::oriented_size(&a.bytes)?;
    // a drawn outlook signature is drawn at twice its size
    let div = if a.inline_id.as_deref().is_some_and(sig_exact::is_sig_cid) {
        sig_exact::SCALE
    } else {
        1.
    };
    Some(crate::editor::layout::Picture {
        image: Arc::new(gpui::Image::from_bytes(format, a.bytes.clone())),
        width: w as f32 / div,
        height: h as f32 / div,
    })
}

/// The draft with the baked pictures in, see `ComposeView::sent_draft`.
pub(super) fn with_baked(mut d: Draft, baked: crate::editor::BakedMail) -> Draft {
    if baked.files.is_empty() && d.body == baked.html {
        return d;
    }
    d.body = baked.html;
    let mut files: Vec<Attachment> = Vec::new();
    for (cid, from, b) in baked.files {
        let stem = d
            .attachments
            .iter()
            .find(|a| a.inline_id.as_deref() == Some(from.as_str()))
            .map(|a| {
                a.name
                    .rsplit_once('.')
                    .map_or(a.name.as_str(), |(s, _)| s)
                    .to_owned()
            })
            .unwrap_or_else(|| "picture".into());
        files.push(Attachment {
            name: format!("{stem}.{}", b.ext),
            content_type: b.content_type.into(),
            bytes: b.bytes,
            inline_id: Some(cid),
        });
    }
    let old = std::mem::take(&mut d.attachments);
    d.attachments = old
        .into_iter()
        .filter_map(|a| kept_or_file(a, |id| baked.used.iter().any(|u| u == id)))
        .collect();
    d.attachments.extend(files);
    d
}

/// A file with a cid the text does not show (any more). A picture the user took out
/// of the text goes, any other part stays as a plain file: before that was lost too
pub(super) fn kept_or_file(mut a: Attachment, used: impl Fn(&str) -> bool) -> Option<Attachment> {
    let Some(id) = a.inline_id.as_deref() else {
        return Some(a);
    };
    if used(id) {
        return Some(a);
    }
    if mail::attachments::image_type(&a.bytes).is_some() {
        return None;
    }
    a.inline_id = None;
    Some(a)
}

/// shown when a picture went without its effect
pub(super) fn no_effect_note(n: usize, sent: bool) -> String {
    if sent {
        trn!(
            n,
            "{n} picture effect could not be drawn, that picture went without it",
            "{n} picture effects could not be drawn, those pictures went without"
        )
    } else {
        trn!(
            n,
            "{n} picture effect could not be drawn, that picture shows without it",
            "{n} picture effects could not be drawn, those pictures show without"
        )
    }
}

pub(super) fn pictures_of(list: &[Attachment]) -> Vec<(String, crate::editor::layout::Picture)> {
    list.iter()
        .filter_map(|a| Some((a.inline_id.clone()?, picture_of(a)?)))
        .collect()
}

impl ComposeView {
    /// The pictures of the quoted mail: shown in the editor and, for a reply, sent along
    /// as pictures in the text (a forward gets the attachments of the original from the
    /// server already, there it would be twice).
    pub(super) fn load_quote_pictures(&mut self, original: String, cx: &mut Context<Self>) {
        let (Some(h), false) = (self.handle.clone(), self.demo) else {
            return;
        };
        let send_along = matches!(self.kind, ComposeKind::Reply(_) | ComposeKind::ReplyAll(_));
        let job = self.rt.spawn(async move {
            let list = mail::attachments::list(&h, &original).await?;
            anyhow::Ok(mail::attachments::inline_files(&h, &original, &list).await)
        });
        cx.spawn(async move |this, cx| {
            let files = match job.await {
                Ok(Ok(f)) => f,
                Ok(Err(e)) => {
                    tracing::warn!("pictures of the quoted mail not loaded: {e:#}");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update(cx, |v, cx| {
                for f in files {
                    let att = Attachment {
                        name: f.name,
                        content_type: f.content_type,
                        bytes: f.bytes,
                        inline_id: Some(f.cid.clone()),
                    };
                    let Some(pic) = picture_of(&att) else {
                        continue;
                    };
                    v.editor.update(cx, |e, cx| {
                        e.add_picture(&f.cid, pic);
                        cx.notify();
                    });
                    let known = v
                        .attachments
                        .iter()
                        .any(|a| a.inline_id.as_deref() == Some(f.cid.as_str()));
                    if send_along && !known {
                        v.attachments.push(att);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Pictures go in the text where the cursor is, sent as inline attachments.
    pub(super) fn insert_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.html {
            self.error = Some(tr!("Pictures in the text need HTML, turn HTML on").into());
            cx.notify();
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let already: u64 = self.attachments.iter().map(|a| a.bytes.len() as u64).sum();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let read = cx
                .background_executor()
                .spawn(async move { files::read_attachments(paths, already) })
                .await;
            let _ = this.update_in(cx, |v, _window, cx| {
                match read {
                    Ok(files) => {
                        for mut f in files {
                            if !f.content_type.starts_with("image/") {
                                v.error = Some(tr!("{name} is no picture, use Attach", name = f.name));
                                continue;
                            }
                            let n = v.attachments.len() + 1;
                            let cid = format!(
                                "img{n}.{}@kopermail",
                                chrono::Utc::now().timestamp_millis()
                            );
                            let Some(pic) = picture_of(&f) else {
                                v.error =
                                    Some(tr!("{name} could not be read as a picture", name = f.name));
                                continue;
                            };
                            v.editor.update(cx, |e, cx| e.insert_picture(&cid, pic, cx));
                            f.inline_id = Some(cid);
                            v.attachments.push(f);
                        }
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Draw the mail like the receiver will see it, through the render browser.
    pub(super) fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        let bake = self.sent_draft(self.draft(cx), cx);
        cx.spawn(async move |this, cx| {
            let (d, failed) = bake.await;
            let _ = this.update(cx, |v, cx| {
                if failed > 0 {
                    v.status = Some(no_effect_note(failed, false));
                }
                v.draw_preview(d, cx);
            });
        })
        .detach();
    }

    fn draw_preview(&mut self, d: Draft, cx: &mut Context<Self>) {
        let body = if d.html {
            mail::format::mail_font(&d.body)
        } else {
            mail::format::text_to_html(&d.body)
        };
        let inline: Vec<(String, String)> = d
            .attachments
            .iter()
            .filter_map(|a| {
                use base64::Engine as _;
                let cid = a.inline_id.clone()?;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&a.bytes);
                Some((cid, format!("data:{};base64,{b64}", a.content_type)))
            })
            .collect();
        let page = mail::format::for_render(Some(&body), "", &inline);
        let opts = session::RenderOptions {
            width: crate::mail_view::MAIL_WIDTH.min(720),
            scale: self.scale,
            allow_remote: false,
            dark: false,
            dark_bg: session::DARK_PAGE,
        };
        let (cell, browser) = (self.renderer.clone(), self.browser.clone());
        let task = self
            .rt
            .spawn(crate::mail_view::draw(cell, browser, page, opts));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |v, cx| {
                match outcome {
                    Ok(Ok(m)) => {
                        v.preview_size = (m.width as f32, m.height as f32);
                        v.preview = Some(Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            m.png,
                        )));
                    }
                    Ok(Err(e)) => v.error = Some(tr!("Preview: {e}", e = format!("{:#}", e))),
                    Err(e) => v.error = Some(tr!("Preview crashed: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn preview_panel(&self, p: &theme::Palette, _cx: &mut Context<Self>) -> gpui::Div {
        let mut col = v_flex().gap_2();
        if self.preview_on
            && let Some(img) = &self.preview
        {
            let (w, h) = self.preview_size;
            col = col.child(
                div()
                    .w(px(w))
                    .h(px(h))
                    .bg(gpui::white())
                    .border_1()
                    .border_color(p.border)
                    .child(gpui::img(img.clone()).size_full()),
            );
        }
        col
    }
}
