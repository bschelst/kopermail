// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Template variables in the template editor of Settings: the "Insert variable"
//! button, the autocomplete on {{, the tokens in the text and the preview.

use lang::tr;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{Context, Div, ParentElement, SharedString, Styled, Window, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::v_flex;
use richtext::Pos;

use super::snippet_edit::SnippetKind;
use crate::state::Shell;
use crate::theme::Palette;
use crate::tvars::ui::{HasVars, VarUi};
use crate::tvars::{Ctx, Mode, Orig, Person, ctx::Want, expand};

impl HasVars for Shell {
    fn vars(&mut self) -> Option<&mut VarUi> {
        self.snippet_edit.as_mut().map(|e| &mut e.vars)
    }
}

impl Shell {
    /// The context of the preview: the open mail as the original when there is one,
    /// else a made-up one, so every variable shows something.
    pub(crate) fn sample_vars_ctx(&self, template: &str) -> Ctx {
        let orig_id = self.selected_message.clone();
        let account = self.active_id.clone();
        let mut ctx = self.tvars_ctx(Want {
            account: &account,
            orig_id: orig_id.as_deref(),
            orig_account: &account,
            to: "",
            cc: "",
            subject: "",
            reply: true,
            clipboard: String::new(),
            template,
        });
        if ctx.orig.is_none() {
            ctx.orig = Some(Orig {
                from: Person {
                    name: tr!("Smith, Ann").into(),
                    addr: "ann.smith@example.com".into(),
                },
                subject: "RE: Project plan".into(),
                received: Some(ctx.now - chrono::Duration::hours(26)),
                text: tr!("Hi,\nThe plan is attached.\nAnn").into(),
                attach_names: vec!["plan.pdf".into()],
                size: 48 * 1024,
            });
        }
        if ctx.to.is_empty()
            && let Some(o) = &ctx.orig
        {
            ctx.to = vec![o.from.clone()];
        }
        ctx
    }

    fn snippet_text(&self, cx: &gpui::App) -> String {
        self.snippet_edit
            .as_ref()
            .map(|e| e.editor.read(cx).html())
            .unwrap_or_default()
    }

    /// A variable into the template, as text (it is filled in when the template is
    /// used). In place of the typed {{ word when it came from the autocomplete.
    fn snippet_insert_var(
        &mut self,
        var: &str,
        token: Option<(Pos, Pos, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.snippet_edit.as_ref().map(|e| e.editor.clone()) else {
            return;
        };
        editor.update(cx, |e, cx| {
            let done = token.is_some_and(|(a, b, was)| e.replace_range(a, b, &was, var, cx));
            if !done {
                e.insert_text(var, cx);
            }
        });
    }

    pub(crate) fn open_snippet_vars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ctx = Rc::new(self.sample_vars_ctx(&self.snippet_text(cx)));
        let p = crate::theme::palette(cx);
        crate::tvars::ui::open_pick(self, ctx, p, Shell::snippet_insert_var, window, cx);
    }

    /// The text changed: follow a typed {{ word with the list.
    pub(crate) fn snippet_typed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self
            .snippet_edit
            .as_ref()
            .filter(|e| e.kind == SnippetKind::Template)
            .map(|e| e.editor.clone())
        else {
            return;
        };
        let p = crate::theme::palette(cx);
        crate::tvars::ui::follow_typing(
            &editor,
            |s: &mut Shell, cx| Rc::new(s.sample_vars_ctx(&s.snippet_text(cx))),
            p,
            Shell::snippet_insert_var,
            self,
            cx,
        );
    }

    pub(crate) fn snippet_var_button(&self, labeled: bool, cx: &mut Context<Self>) -> Button {
        Button::new("snip-vars")
            .icon(IconName::Braces)
            .when(labeled, |b| b.label(tr!("Insert variable")))
            .small()
            .ghost()
            .tooltip(tr!("Date, names, the quote... filled in when the template is used. Or type {{"))
            .on_click(cx.listener(|this, _, window, cx| this.open_snippet_vars(window, cx)))
    }

    /// The template filled in with the sample, as the mail would get it.
    pub(crate) fn snippet_preview(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let e = self.snippet_edit.as_ref()?;
        if e.kind != SnippetKind::Template {
            return None;
        }
        let html = e.editor.read(cx).html();
        if !crate::tvars::has_vars(&html) {
            return None;
        }
        let ctx = self.sample_vars_ctx(&html);
        let out = expand(&html, &ctx, Mode::Html);
        let text = preview_text(&out.text);
        Some(
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(p.muted).child(
                    tr!("Preview, with the open mail or an example (| is where the cursor goes)"),
                ))
                .child(
                    div()
                        .p_2()
                        .max_h(gpui::px(160.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(p.border)
                        .bg(p.raised)
                        .text_sm()
                        .whitespace_normal()
                        .child(SharedString::from(text)),
                ),
        )
    }
}

/// The filled in html as lines for the preview: one line per paragraph, an empty
/// paragraph stays an empty line (the old tag strip folded those away).
fn preview_text(html: &str) -> String {
    let doc = richtext::from_html(html);
    doc.blocks
        .iter()
        .map(|b| {
            b.text()
                .replace(richtext::IMAGE_CHAR, "[picture]")
                .replace(crate::tvars::CURSOR, "|")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn empty_lines_stay_in_the_preview() {
        let t =
            super::preview_text("<div>Hello,</div><div><br></div><div><br></div><div>rgds,</div>");
        assert_eq!(t, "Hello,\n\n\nrgds,");
    }
}
