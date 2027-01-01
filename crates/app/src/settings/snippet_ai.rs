// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The AI writing help of the signature and template editor: a small box with what the
//! user wants and Write it, Improve, Shorter, More formal. Html goes out and comes back
//! through the same path as "Improve layout" of the mail window, the answer goes in
//! place of the selection or all text as one undo step.

use lang::tr;
use gpui::{
    AppContext as _, Context, Div, Entity, ParentElement, SharedString, Styled, Window, div,
    prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use richtext::Pos;
use settings::TemplateKind;

use super::SnippetKind;
use crate::compose::layout;
use crate::state::Shell;
use crate::theme::Palette;
use crate::tvars::assist::{self, Ask};

#[derive(Default)]
pub(crate) struct SnippetAi {
    pub open: bool,
    input: Option<Entity<InputState>>,
    _enter: Option<gpui::Subscription>,
    pub busy: bool,
    /// when it went out, also the mark of this job (a stopped one that answers late is dropped)
    started: Option<std::time::Instant>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    pub error: Option<String>,
    /// variables in the answer that do not exist
    pub warning: Option<String>,
    job: Option<Job>,
}

struct Job {
    /// the selected part (from, to, text then), None: all text
    target: Option<(Pos, Pos, String)>,
    /// all the text when it went out, to see it was not changed meanwhile
    before: String,
    sent: layout::Outgoing,
    kind: Option<TemplateKind>,
}

/// the demo has no assistant, this comes back there after a moment
const DEMO_ANSWER: &str = "<p>Hello {{KM_ToFName}},</p><p>Thank you for your mail. I will come \
     back to you by <b>Friday</b>.</p><p>{{KM_Cursor}}</p><p>Kind regards,<br>{{KM_MyFName}} \
     ({{KM_FName}})</p><p>{{KM_Signature}}</p><p>{{KM_Quotes}}</p>";

impl Shell {
    /// "AI" in the toolbar of the editor: the box open or closed.
    pub(crate) fn toggle_snippet_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.snippet_edit.as_mut() else {
            return;
        };
        e.ai.open = !e.ai.open;
        if e.ai.input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr!("What do you want? e.g. a friendly reply that thanks them"))
            });
            // Enter writes it
            let sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.snippet_ai_run(Ask::Write, cx);
                }
            });
            e.ai.input = Some(input);
            e.ai._enter = Some(sub);
        }
        if e.ai.open
            && let Some(i) = e.ai.input.clone()
        {
            i.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// The assistant to use: None when AI is off, none is picked or it is not allowed yet.
    fn snippet_ai_profile(&self) -> Option<agents::AgentProfile> {
        if !self.ai_on() {
            return None;
        }
        self.chosen_ai()
            .filter(|p| self.demo || self.ai.allowed(&p.id))
    }

    fn snippet_ai_fail(&mut self, msg: &str, cx: &mut Context<Self>) {
        if let Some(e) = self.snippet_edit.as_mut() {
            e.ai.error = Some(msg.to_owned());
        }
        cx.notify();
    }

    pub(crate) fn snippet_ai_run(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let Some(profile) = self.snippet_ai_profile() else {
            return;
        };
        let own = self.settings.agents.instructions.clone();
        let Some(e) = self.snippet_edit.as_mut() else {
            return;
        };
        if e.ai.busy {
            return;
        }
        let kind = (e.kind == SnippetKind::Template).then_some(e.tkind);
        let wish =
            e.ai.input
                .as_ref()
                .map(|i| i.read(cx).value().trim().to_owned())
                .unwrap_or_default();
        let ed = e.editor.read(cx);
        let doc = ed.doc();
        let before = doc.flat_text();
        if ask == Ask::Write && wish.is_empty() {
            return self.snippet_ai_fail(tr!("Say first what you want, in the field"), cx);
        }
        if ask != Ask::Write && before.trim().is_empty() {
            return self.snippet_ai_fail(tr!("Write something first, or use Write it"), cx);
        }
        let target = ed.selected().filter(|(_, _, t)| !t.trim().is_empty());
        let part = match &target {
            Some((a, b, _)) => layout::slice(doc, *a, *b),
            None => doc.clone(),
        };
        let sent = layout::outgoing(&part, &|cid| ed.picture_pixels(cid));
        if sent.html.len() > layout::MAX_HTML {
            return self
                .snippet_ai_fail(tr!("This text is too long for one go, select a part of it"), cx);
        }
        let prompt = assist::prompt(ask, &wish, kind, target.is_some(), &sent.html);
        let started = std::time::Instant::now();
        e.ai.job = Some(Job {
            target,
            before,
            sent,
            kind,
        });
        e.ai.busy = true;
        e.ai.started = Some(started);
        e.ai.error = None;
        e.ai.warning = None;
        if self.demo {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(800))
                    .await;
                let _ = this.update(cx, |s, cx| {
                    s.snippet_ai_done(started, Ok(DEMO_ANSWER.into()), cx)
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        e.ai.stop = Some(stop_tx);
        let job = self.rt.spawn(crate::ai::ask(profile, prompt, own, stop_rx));
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| s.snippet_ai_done(started, out, cx));
        })
        .detach();
        cx.notify();
    }

    /// The answer in the editor, in place of what went out. One ctrl+z takes it back.
    fn snippet_ai_done(
        &mut self,
        started: std::time::Instant,
        out: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        // the editor closed, or stopped and asked again: not for this one anymore
        let Some(e) = self
            .snippet_edit
            .as_mut()
            .filter(|e| e.ai.started == Some(started) && e.ai.busy)
        else {
            return;
        };
        e.ai.busy = false;
        e.ai.stop = None;
        let Some(job) = e.ai.job.take() else {
            return;
        };
        let answer = match out {
            Ok(a) if !a.trim().is_empty() => a,
            Ok(_) => {
                e.ai.error = Some(tr!("The assistant gave an empty answer").into());
                cx.notify();
                return;
            }
            Err(msg) => {
                e.ai.error = Some(msg);
                cx.notify();
                return;
            }
        };
        let got = layout::read_answer(&answer, &job.sent, "");
        let done = e.editor.update(cx, |ed, cx| {
            if ed.doc().flat_text() != job.before {
                return false;
            }
            match &job.target {
                Some((a, b, was)) => ed.replace_range_doc(*a, *b, was, &got.doc, cx),
                None => {
                    ed.replace_doc(got.doc.clone(), cx);
                    true
                }
            }
        });
        if !done {
            e.ai.error = Some(tr!("The text changed meanwhile, ask again").into());
            cx.notify();
            return;
        }
        // a made up variable stays as text in the mail: say so, do not hide it
        let unknown = assist::unknown_vars(&got.doc.flat_text(), job.kind);
        if !unknown.is_empty() {
            e.ai.warning = Some(tr!(
                "Not a known variable, it stays as plain text: {names}. Change or remove it.",
                names = unknown.join(", ")
            ));
        }
        cx.notify();
    }

    fn snippet_ai_stop(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.snippet_edit.as_mut() {
            if let Some(s) = e.ai.stop.take() {
                let _ = s.send(());
            }
            e.ai.busy = false;
            e.ai.job = None;
            e.ai.started = None;
        }
        cx.notify();
    }

    /// The "AI" button of the toolbar, grey with a tooltip without an assistant.
    pub(super) fn snippet_ai_button(&self, labeled: bool, cx: &mut Context<Self>) -> Button {
        let open = self.snippet_edit.as_ref().is_some_and(|e| e.ai.open);
        let why = if !self.ai_on() {
            Some(tr!("AI is off, turn it on in Settings > AI assistants"))
        } else if self.chosen_ai().is_none() {
            Some(tr!("Pick an assistant first in Settings > AI assistants"))
        } else {
            None
        };
        Button::new("snip-ai")
            .icon(IconName::Sparkles)
            .when(labeled, |b| b.label(tr!("AI")))
            .small()
            .ghost()
            .selected(open)
            .disabled(why.is_some())
            .tooltip(why.unwrap_or(tr!("Let the assistant write or improve this text")))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_snippet_ai(window, cx)))
    }

    /// The box under the toolbar while it is open.
    pub(super) fn snippet_ai_box(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let e = self.snippet_edit.as_ref()?;
        if !e.ai.open {
            return None;
        }
        let prof = self.chosen_ai().filter(|_| self.ai_on());
        let mut col = v_flex()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(p.accent)
            .bg(p.surface)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_color(p.accent).child(IconName::Sparkles))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("AI")))
                    .child(div().flex_1())
                    .children(prof.as_ref().map(|pr| {
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(SharedString::from(pr.name.clone()))
                    }))
                    .child(
                        Button::new("snip-ai-close")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_snippet_ai(window, cx)
                            })),
                    ),
            );
        let Some(prof) = prof else {
            return Some(
                col.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr!("Pick an assistant first in Settings > AI assistants.")),
                ),
            );
        };
        if !self.demo && !self.ai.allowed(&prof.id) {
            let id = prof.id.clone();
            return Some(
                col.child(div().text_sm().child(tr!(
                    "This text goes to {assistant}. That is asked once for this session.",
                    assistant = prof.name
                )))
                .child(
                    h_flex().child(
                        Button::new("snip-ai-allow")
                            .label(tr!("Allow for this session"))
                            .small()
                            .primary()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ai.allow(id.clone());
                                cx.notify();
                            })),
                    ),
                ),
            );
        }
        let busy = e.ai.busy;
        if let Some(i) = &e.ai.input {
            col = col.child(Input::new(i).small().disabled(busy));
        }
        let mut row = h_flex().gap_2().flex_wrap().items_center();
        for (i, ask) in Ask::ALL.into_iter().enumerate() {
            let b = Button::new(("snip-ai-ask", i))
                .label(ask.label())
                .small()
                .disabled(busy);
            let b = if ask == Ask::Write {
                b.primary()
            } else {
                b.outline()
            };
            row = row
                .child(b.on_click(cx.listener(move |this, _, _, cx| this.snippet_ai_run(ask, cx))));
        }
        col = col.child(row);
        if busy {
            col = col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(crate::ai::thinking(e.ai.started, p))
                    .child(
                        crate::ai::stop_button("snip-ai-stop")
                            .on_click(cx.listener(|this, _, _, cx| this.snippet_ai_stop(cx))),
                    ),
            );
        }
        let msg = |text: &String| {
            div()
                .p_2()
                .text_sm()
                .text_color(p.danger)
                .border_1()
                .border_color(p.danger)
                .child(SharedString::from(text.clone()))
        };
        col = col
            .children(e.ai.error.as_ref().map(msg))
            .children(e.ai.warning.as_ref().map(msg))
            .child(div().text_xs().text_color(p.muted).child(
                tr!("It replaces the selection, or all text when nothing is selected. Ctrl+Z takes it back."),
            ))
            .when(e.kind == SnippetKind::Template, |c| {
                c.child(div().text_xs().text_color(p.muted).child(
                    tr!("It knows the variables of Insert variable and uses them where they fit."),
                ))
            });
        Some(col)
    }
}
