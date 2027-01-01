// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The big preview of a template in Settings: subject and body filled in with the open
//! mail (or the example one), with its signature, drawn like the mail window draws it.

use lang::tr;
use std::sync::Arc;

use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use settings::{Template, TemplateKind};

use super::snippet_edit::SnippetKind;
use crate::state::Shell;
use crate::theme::Palette;

/// how wide the mail is drawn in the preview
const PREVIEW_W: u32 = 720;

#[derive(Default)]
pub(crate) struct BigPreview {
    pub subject: String,
    pub to: String,
    pub image: Option<Arc<gpui::Image>>,
    pub size: (f32, f32),
    pub busy: bool,
    pub error: Option<String>,
}

impl Shell {
    /// Fill the template in like a mail would start with it and draw it.
    pub(crate) fn open_template_preview(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.snippet_edit.as_ref() else {
            return;
        };
        if e.kind != SnippetKind::Template {
            return;
        }
        let t = Template {
            name: String::new(),
            subject: e.subject.read(cx).value().trim().to_owned(),
            body: e.editor.read(cx).html(),
            accounts: e.accounts.clone(),
            kind: e.tkind,
            signature: e.tsig.clone(),
        };
        let account = self.active_id.clone();
        let m = &self.settings.mail;
        // like a real mail: the signature of the template, else the one of the account
        let sig = m
            .template_signature(&t, &account)
            .or_else(|| m.default_signature(&account, t.kind != TemplateKind::New))
            .map(|s| s.text.clone());
        let mut ctx = self.sample_vars_ctx(&t.body);
        let built = crate::compose::build_template(&t, &mut ctx, sig.as_deref());
        let subject = built.subject.clone().unwrap_or_else(|| match t.kind {
            TemplateKind::New => String::new(),
            TemplateKind::Reply => format!("RE: {}", strip_re(&ctx)),
            TemplateKind::Forward => format!("FW: {}", strip_re(&ctx)),
        });
        let to = ctx
            .to
            .iter()
            .map(|p| {
                if p.name.is_empty() {
                    p.addr.clone()
                } else {
                    p.name.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let html = built.html.replace(crate::tvars::CURSOR, "");
        let page = mail::format::for_render(Some(&mail::format::mail_font(&html)), "", &[]);
        let opts = session::RenderOptions {
            width: PREVIEW_W,
            scale: self.scale,
            allow_remote: false,
            dark: false,
            dark_bg: session::DARK_PAGE,
        };
        if let Some(e) = self.snippet_edit.as_mut() {
            e.big = Some(BigPreview {
                subject,
                to,
                busy: true,
                ..BigPreview::default()
            });
        }
        let (cell, browser) = (self.renderer.clone(), self.settings.general.browser.clone());
        let task = self
            .rt
            .spawn(crate::mail_view::draw(cell, browser, page, opts));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |s, cx| {
                // closed in the mean time: nothing to do
                let Some(big) = s.snippet_edit.as_mut().and_then(|e| e.big.as_mut()) else {
                    return;
                };
                big.busy = false;
                match outcome {
                    Ok(Ok(m)) => {
                        big.size = (m.width as f32, m.height as f32);
                        big.image = Some(Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            m.png,
                        )));
                    }
                    Ok(Err(e)) => {
                        tracing::warn!("template preview not drawn: {e:#}");
                        big.error = Some(tr!("The preview could not be drawn.").into());
                    }
                    Err(e) => {
                        tracing::warn!("template preview task: {e}");
                        big.error = Some(tr!("The preview could not be drawn.").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Close the big preview, true when it was open (for Esc).
    pub(crate) fn close_template_preview(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self
            .snippet_edit
            .as_mut()
            .and_then(|e| e.big.take())
            .is_some();
        if was {
            cx.notify();
        }
        was
    }

    /// The dim layer with the preview over the whole window.
    pub(crate) fn template_preview_layer(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let big = self.snippet_edit.as_ref()?.big.as_ref()?;
        let line = |label: &'static str, value: String| {
            h_flex()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .w(crate::theme::spx(80.))
                        .flex_none()
                        .text_color(p.muted)
                        .child(label),
                )
                .child(div().min_w_0().truncate().child(SharedString::from(value)))
        };
        let head = v_flex()
            .px_5()
            .py_3()
            .gap_1()
            .text_sm()
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .pb_1()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("Preview")),
            )
            .child(line(tr!("To"), big.to.clone()))
            .child(line(
                tr!("Subject"),
                if big.subject.is_empty() {
                    tr!("(no subject)").to_owned()
                } else {
                    big.subject.clone()
                },
            ));
        let body = match (&big.image, &big.error) {
            (Some(img), _) => div()
                .w(px(big.size.0))
                .h(px(big.size.1))
                .flex_none()
                .bg(gpui::white())
                .child(gpui::img(img.clone()).size_full()),
            (None, Some(err)) => div().p_4().text_color(p.danger).child(err.clone()),
            (None, None) => div().p_4().text_color(p.muted).child(tr!("Loading...")),
        };
        let scroll = div()
            .id("tpl-preview-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .bg(gpui::white())
            .child(body);
        let footer = h_flex()
            .px_5()
            .py_3()
            .gap_2()
            .justify_between()
            .bg(p.raised)
            .border_t_1()
            .border_color(p.border)
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("Filled in with the open mail, or an example when none is open.")),
            )
            .child(
                Button::new("tpl-preview-close")
                    .label(tr!("Close"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_template_preview(cx);
                    })),
            );
        let card = v_flex()
            .id("tpl-preview-card")
            .w(px(PREVIEW_W as f32 + 2.))
            .max_w(gpui::relative(0.95))
            .h(gpui::relative(0.85))
            .overflow_hidden()
            .bg(p.surface)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            // the same frame as the other dialogs
            .rounded_lg()
            .shadow_xl()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(head)
            .child(scroll)
            .child(footer)
            .focus_trap("tpl-preview-trap", &self.modal.preview);
        Some(
            div()
                .id("tpl-preview-layer")
                .absolute()
                .inset_0()
                .bg(gpui::hsla(0., 0., 0., 0.35))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_template_preview(cx);
                }))
                .child(card)
                .into_any_element(),
        )
    }
}

/// The subject of the original without RE:/FW:, for a reply or forward without own subject.
fn strip_re(ctx: &crate::tvars::Ctx) -> String {
    crate::tvars::strip_subject(ctx.orig.as_ref().map_or("", |o| o.subject.as_str()))
}
