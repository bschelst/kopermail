// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Template variables in the mail window: a template is filled in when it is used,
//! and "Insert variable" (or typing {{) puts the value of one in the text.

use lang::tr;
use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement as _, Window};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use mail::{ComposeKind, Importance};
use richtext::Pos;

use super::ComposeView;
use super::format::snippet_doc;
use crate::tvars::ui::{HasVars, VarUi};
use crate::tvars::{CURSOR, Ctx, Mode, Priority, ctx::Want, expand};

impl HasVars for ComposeView {
    fn vars(&mut self) -> Option<&mut VarUi> {
        Some(&mut self.vars)
    }
}

impl ComposeView {
    /// The mail this one answers or forwards.
    fn original_id(&self) -> Option<&str> {
        match self.started_as() {
            ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) | ComposeKind::Forward(id) => {
                Some(id)
            }
            ComposeKind::New => None,
        }
    }

    /// What the variables are filled with, from this mail and the app.
    pub(super) fn vars_ctx(&self, template: &str, cx: &gpui::App) -> Ctx {
        let clipboard = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .unwrap_or_default();
        let (to, cc, subject) = (
            self.field_text(super::AddressField::To, cx),
            self.field_text(super::AddressField::Cc, cx),
            self.subject.read(cx).value().to_string(),
        );
        let Some(shell) = self.shell.upgrade() else {
            return Ctx::default();
        };
        let reply = !matches!(self.started_as(), ComposeKind::New);
        shell.read(cx).tvars_ctx(Want {
            account: &self.account,
            orig_id: self.original_id(),
            orig_account: self.home.as_ref().map_or(&self.account, |(account, _)| account),
            to: &to,
            cc: &cc,
            subject: &subject,
            reply,
            clipboard,
            template,
        })
    }

    /// {{KM_Priority}} asked an importance.
    pub(super) fn take_priority(&mut self, p: Option<Priority>) {
        if let Some(p) = p {
            self.importance = match p {
                Priority::High => Importance::High,
                Priority::Normal => Importance::Normal,
                Priority::Low => Importance::Low,
            };
        }
    }

    /// The cursor where {{KM_Cursor}} was.
    fn cursor_to_mark(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            e.take_marker(CURSOR, cx);
        });
    }

    /// The value of one variable at the cursor (or in place of the typed {{ word).
    fn insert_var(
        &mut self,
        var: &str,
        token: Option<(Pos, Pos, String)>,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.vars_ctx("", cx);
        // picked from the button while the subject or a To line had the cursor: plain there
        if token.is_none() {
            let plain = expand(var, &ctx, Mode::Plain).text.replace(CURSOR, "");
            if self.insert_at_focus(&plain, None, cx) {
                return;
            }
        }
        let out = expand(var, &ctx, Mode::Html);
        self.take_priority(out.priority);
        let doc = snippet_doc(&format!("<span>{}</span>", out.text));
        self.editor.update(cx, |e, cx| {
            let done = token.is_some_and(|(a, b, was)| e.replace_range_doc(a, b, &was, &doc, cx));
            if !done {
                e.insert_doc(&doc, cx);
            }
        });
        if out.cursor {
            self.cursor_to_mark(cx);
        }
    }

    fn open_vars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ctx = Rc::new(self.vars_ctx("", cx));
        let p = crate::theme::palette(cx);
        crate::tvars::ui::open_pick(self, ctx, p, ComposeView::insert_var, window, cx);
    }

    /// The text changed: a typed {{ word opens the list.
    pub(super) fn follow_vars(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor.clone();
        let p = crate::theme::palette(cx);
        crate::tvars::ui::follow_typing(
            &editor,
            |v: &mut ComposeView, cx| Rc::new(v.vars_ctx("", cx)),
            p,
            ComposeView::insert_var,
            self,
            cx,
        );
    }

    /// "Insert variable" in the ribbon.
    pub(super) fn var_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("compose-vars")
            .icon(IconName::Braces)
            .label(tr!("Insert variable"))
            .small()
            .ghost()
            .tooltip(tr!("A date, a name, the quote... at the cursor. Or type {{"))
            .on_click(cx.listener(|v, _, window, cx| v.open_vars(window, cx)))
            .into_any_element()
    }
}
