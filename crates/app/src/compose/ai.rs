// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! AI in the mail window: make the text better, shorter, more formal, translate it or
//! write it out from bullet points. It uses the assistant chosen in Settings > AI assistants,
//! and only after "Allow for this session" (the same yes as the panel next to a mail).

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};

use super::ComposeView;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rewrite {
    Improve,
    Shorter,
    Formal,
    /// into a language, its place in crate::langs::LANGS
    Translate(u8),
    FromBullets,
    /// headings, lists and bold, the words stay; see `layout`
    Layout,
}

impl Rewrite {
    pub const ALL: [Rewrite; 5] = [
        Self::Improve,
        Self::Shorter,
        Self::Formal,
        Self::FromBullets,
        Self::Layout,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Improve => tr!("Improve"),
            Self::Shorter => tr!("Shorter"),
            Self::Formal => tr!("More formal"),
            Self::Translate(_) => tr!("Translate"),
            Self::FromBullets => tr!("From bullet points"),
            Self::Layout => tr!("Improve layout"),
        }
    }

    fn instruction(self) -> String {
        let fixed = match self {
            Self::Improve => {
                "Improve this mail text: clear, correct and friendly. Keep the meaning and the language."
            }
            Self::Shorter => {
                "Make this mail text shorter, keep everything that matters. Keep the language."
            }
            Self::Formal => {
                "Rewrite this mail text in a more formal, professional tone. Keep the language."
            }
            Self::Translate(i) => {
                let lang = crate::langs::LANGS
                    .get(i as usize)
                    .map_or("English", |l| l.asked());
                return format!("Translate this mail text to {lang}.");
            }
            Self::FromBullets => {
                "Write a complete, friendly mail from these notes or bullet points. Keep their language."
            }
            Self::Layout => super::layout::RULES,
        };
        fixed.to_owned()
    }
}

/// The AI puts a empty line between each paragraph, in the editor every one of them is
/// a empty paragraph: big holes in a text that had none. When the text it was for has no
/// empty line, the answer gets none either. A text with them keeps the ones of the answer
fn fit_spacing(answer: &str, was: &str) -> String {
    let blank = |t: &str| {
        let lines: Vec<&str> = t.trim().lines().collect();
        lines.iter().any(|l| l.trim().is_empty())
    };
    if blank(was) {
        return answer.to_owned();
    }
    answer
        .trim()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Default)]
pub struct ComposeAi {
    pub open: bool,
    pub busy: bool,
    /// when the question went out, for the seconds next to the spinner
    pub started: Option<std::time::Instant>,
    pub answer: Option<String>,
    pub error: Option<String>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// goes up with every question: an answer of an older one is dropped, `target` is not
    /// about that text any more
    round: u64,
    /// the selected part the answer is for (from, to, the text then), None: all text
    target: Option<(richtext::Pos, richtext::Pos, String)>,
    /// the target is the own text above the quote, not a selection (for the button text)
    target_own: bool,
    /// the layout task: what went out, then the answer read back
    pub layout: Option<LayoutJob>,
    /// the "Other language..." popup
    pub lang_pick: Option<(gpui::Entity<crate::langs::picker::LangPicker>, gpui::Subscription)>,
    /// the panel scrolls, for its bar
    scroll: gpui::ScrollHandle,
    /// a click in the panel puts the keys here, so PgUp and PgDn scroll the panel and
    /// not the mail. Made when the panel opens the first time
    focus: Option<gpui::FocusHandle>,
}

pub struct LayoutJob {
    /// the part it is for (from, to, the text then)
    target: (richtext::Pos, richtext::Pos, String),
    /// a selection, else the own text above the quote
    selection: bool,
    sent: super::layout::Outgoing,
    pub result: Option<super::layout::Layout>,
}

impl ComposeView {
    /// for the AI button of the status bar while this mail is the open tab
    pub(crate) fn ai_panel_open(&self) -> bool {
        self.ai.open
    }

    pub(crate) fn toggle_ai_panel(&mut self, cx: &mut Context<Self>) {
        self.ai.open = !self.ai.open;
        if self.ai.focus.is_none() {
            self.ai.focus = Some(cx.focus_handle());
        }
        cx.notify();
    }

    /// PgUp, PgDn, Home and End in the AI panel scroll the panel. True when the key was used
    fn ai_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let m = &ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift {
            return false;
        }
        crate::views::find::page_scroll(&self.ai.scroll, ev.keystroke.key.as_str(), cx)
    }

    /// the AI switch in Settings > AI assistants, off: no AI in the compose window at all
    pub(super) fn ai_on(&self, cx: &gpui::App) -> bool {
        self.shell
            .upgrade()
            .is_some_and(|s| s.read(cx).settings.agents.enabled)
    }

    pub(super) fn ai_profile(&self, cx: &gpui::App) -> Option<(agents::AgentProfile, bool)> {
        let shell = self.shell.upgrade()?;
        let s = shell.read(cx);
        if !s.settings.agents.enabled {
            return None;
        }
        let p = s.chosen_ai()?;
        let allowed = s.ai.allowed(&p.id);
        Some((p, allowed))
    }

    pub(super) fn ai_allow(&mut self, cx: &mut Context<Self>) {
        if let (Some((p, _)), Some(shell)) = (self.ai_profile(cx), self.shell.upgrade()) {
            shell.update(cx, |s, _| s.ai.allow(p.id));
        }
        cx.notify();
    }

    /// Translate with the languages of Settings > AI assistants, flags and all.
    fn translate_button(&self, busy: bool, cx: &mut Context<Self>) -> impl gpui::IntoElement + use<> {
        use gpui_kit::component::menu::DropdownMenu as _;
        let this = cx.entity().downgrade();
        let setting = self
            .shell
            .upgrade()
            .map(|s| s.read(cx).settings.agents.translate_into.clone())
            .unwrap_or_default();
        Button::new("cai-translate")
            .icon(IconName::Languages)
            .label(tr!("Translate"))
            .small()
            .outline()
            .disabled(busy)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let pick = std::rc::Rc::new(
                    move |idx: Option<u8>, window: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |v, cx| match idx {
                            Some(i) => v.ai_rewrite(Rewrite::Translate(i), cx),
                            None => v.open_lang_pick(window, cx),
                        });
                    },
                );
                crate::langs::picker::translate_menu(menu, &setting, pick)
            })
    }

    /// "Other language...": a search popup in the AI panel.
    pub(super) fn open_lang_pick(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let p = crate::theme::palette(cx);
        let picker = gpui::AppContext::new(cx, |cx| crate::langs::picker::LangPicker::new(p, window, cx));
        let sub = cx.subscribe(&picker, |v, _, ev: &crate::langs::picker::LangPicked, cx| {
            v.ai.lang_pick = None;
            if let Some(i) = ev.0 {
                v.ai_rewrite(Rewrite::Translate(i), cx);
            }
            cx.notify();
        });
        self.ai.lang_pick = Some((picker, sub));
        cx.notify();
    }

    fn ai_rewrite(&mut self, what: Rewrite, cx: &mut Context<Self>) {
        if !self.ai_on(cx) {
            return;
        }
        if what == Rewrite::Layout {
            self.ai_layout(cx);
            return;
        }
        let Some((profile, true)) = self.ai_profile(cx) else {
            return;
        };
        self.ai.layout = None;
        // a selection: only that part, Replace puts the answer back in its place
        let selected = self
            .editor
            .read(cx)
            .selected()
            .filter(|(_, _, t)| !t.trim().is_empty());
        // no selection: only the own text above the quoted mail. Before this the whole
        // mail went out and Replace swapped the quote too (the original of a reply gone)
        let own = selected.is_none();
        let target = selected.or_else(|| {
            let editor = self.editor.read(cx);
            let doc = editor.doc();
            super::layout::own_range(doc).map(|(a, b)| (a, b, doc.text_between(a, b)))
        });
        let text = target.as_ref().map(|(_, _, t)| t.clone()).unwrap_or_default();
        self.ai.target = target;
        self.ai.target_own = own;
        if text.trim().is_empty() {
            self.ai.error = Some(tr!("Write something first, the AI works on your text").into());
            cx.notify();
            return;
        }
        // only what the user wrote, the quoted mail below stays out
        let mine: String = text.chars().take(20_000).collect();
        let prompt = format!(
            "{}\nAnswer with the new text only, no explanation.\n\n---\n{mine}",
            what.instruction()
        );
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        self.ai.stop = Some(stop_tx);
        self.ai.busy = true;
        self.ai.round += 1;
        let round = self.ai.round;
        self.ai.started = Some(std::time::Instant::now());
        self.ai.answer = None;
        self.ai.error = None;
        let own = self
            .shell
            .upgrade()
            .map(|sh| sh.read(cx).settings.agents.instructions.clone())
            .unwrap_or_default();
        let job = self.rt.spawn(crate::ai::ask(profile, prompt, own, stop_rx));
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.ai.round != round {
                    return;
                }
                v.ai.busy = false;
                v.ai.stop = None;
                match out {
                    Ok(Ok(t)) => v.ai.answer = Some(t.trim().to_owned()),
                    Ok(Err(e)) => v.ai.error = Some(e),
                    Err(e) => v.ai.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// "Draft a reply": a reply to the quoted mail, the own text above the quote (if
    /// any) goes along as notes. The answer comes in the panel with Insert/Replace,
    /// for the own part, the quote below stays as it is.
    fn ai_draft_reply(&mut self, cx: &mut Context<Self>) {
        if !self.ai_on(cx) {
            return;
        }
        let Some((profile, true)) = self.ai_profile(cx) else {
            return;
        };
        let (quoted, notes, target) = {
            let doc = self.editor.read(cx).doc();
            let Some(quoted) = super::draft_reply::quoted_part(doc) else {
                return;
            };
            let target = super::layout::own_range(doc).map(|(a, b)| (a, b, doc.text_between(a, b)));
            let notes = target.as_ref().map(|t| t.2.clone()).unwrap_or_default();
            (quoted, notes, target)
        };
        self.ai.layout = None;
        // nothing written yet: the answer goes in at the very top
        self.ai.target = Some(target.unwrap_or((
            richtext::Pos::new(0, 0),
            richtext::Pos::new(0, 0),
            String::new(),
        )));
        self.ai.target_own = true;
        let prompt = super::draft_reply::prompt(&quoted, &notes);
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        self.ai.stop = Some(stop_tx);
        self.ai.busy = true;
        self.ai.round += 1;
        let round = self.ai.round;
        self.ai.started = Some(std::time::Instant::now());
        self.ai.answer = None;
        self.ai.error = None;
        let own = self
            .shell
            .upgrade()
            .map(|sh| sh.read(cx).settings.agents.instructions.clone())
            .unwrap_or_default();
        let job = self.rt.spawn(crate::ai::ask(profile, prompt, own, stop_rx));
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.ai.round != round {
                    return;
                }
                v.ai.busy = false;
                v.ai.stop = None;
                match out {
                    Ok(Ok(t)) => v.ai.answer = Some(t.trim().to_owned()),
                    Ok(Err(e)) => v.ai.error = Some(e),
                    Err(e) => v.ai.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Improve layout: the selection, else the own text above the quote, as simple html
    /// with a token per picture. The demo gets a fixed answer, no helper there.
    fn ai_layout(&mut self, cx: &mut Context<Self>) {
        if !self.ai_on(cx) {
            return;
        }
        let profile = if self.demo {
            None
        } else {
            match self.ai_profile(cx) {
                Some((p, true)) => Some(p),
                _ => return,
            }
        };
        self.ai.answer = None;
        self.ai.layout = None;
        self.ai.target = None;
        let ed = self.editor.read(cx);
        let doc = ed.doc();
        let selected = ed.selected().filter(|(_, _, t)| !t.trim().is_empty());
        let (a, b, selection) = match selected {
            Some((a, b, _)) => (a, b, true),
            None => match super::layout::own_range(doc) {
                Some((a, b)) => (a, b, false),
                None => {
                    self.ai.error = Some(tr!("Write something first, the AI works on your text").into());
                    cx.notify();
                    return;
                }
            },
        };
        let was = doc.text_between(a, b);
        let part = super::layout::slice(doc, a, b);
        let sent = super::layout::outgoing(&part, &|cid| ed.picture_pixels(cid));
        if sent.html.len() > super::layout::MAX_HTML {
            self.ai.error = Some(tr!("This text is too long for one go, select a part of it").into());
            cx.notify();
            return;
        }
        let prompt = super::layout::prompt(&sent.html);
        self.ai.layout = Some(LayoutJob {
            target: (a, b, was),
            selection,
            sent,
            result: None,
        });
        self.ai.busy = true;
        self.ai.round += 1;
        let round = self.ai.round;
        self.ai.started = Some(std::time::Instant::now());
        self.ai.error = None;
        let Some(profile) = profile else {
            // demo: a moment of thinking, then the answer that fits the demo text
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(800))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    if v.ai.round == round {
                        v.layout_done(Ok(super::layout::DEMO_ANSWER.to_owned()), cx);
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        };
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        self.ai.stop = Some(stop_tx);
        let own = self
            .shell
            .upgrade()
            .map(|sh| sh.read(cx).settings.agents.instructions.clone())
            .unwrap_or_default();
        let job = self.rt.spawn(crate::ai::ask(profile, prompt, own, stop_rx));
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |v, cx| {
                if v.ai.round == round {
                    v.layout_done(out, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn layout_done(&mut self, out: Result<String, String>, cx: &mut Context<Self>) {
        self.ai.busy = false;
        self.ai.stop = None;
        match (out, self.ai.layout.as_mut()) {
            (Ok(answer), Some(job)) => {
                let before = job.target.2.clone();
                job.result = Some(super::layout::read_answer(&answer, &job.sent, &before));
            }
            (Ok(_), None) => {}
            (Err(e), _) => {
                self.ai.layout = None;
                self.ai.error = Some(e);
            }
        }
        cx.notify();
    }

    /// The new layout in place of the part it was made for, one ctrl+z takes it back.
    fn ai_layout_replace(&mut self, cx: &mut Context<Self>) {
        let Some((a, b, was, doc)) = self.ai.layout.as_ref().and_then(|j| {
            let (a, b, was) = j.target.clone();
            Some((a, b, was, j.result.as_ref()?.doc.clone()))
        }) else {
            return;
        };
        let done = self
            .editor
            .update(cx, |e, cx| e.replace_range_doc(a, b, &was, &doc, cx));
        if !done {
            self.ai.error = Some(
                tr!("The text changed meanwhile, use Insert to put the new layout at the cursor")
                    .into(),
            );
            cx.notify();
            return;
        }
        self.ai.layout = None;
        self.ai.error = None;
        cx.notify();
    }

    fn ai_layout_insert(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self
            .ai
            .layout
            .as_ref()
            .and_then(|j| j.result.as_ref())
            .map(|r| r.doc.clone())
        else {
            return;
        };
        self.editor.update(cx, |e, cx| e.insert_doc(&doc, cx));
        self.ai.layout = None;
        self.ai.error = None;
        cx.notify();
    }

    /// The new layout as a formatted preview, a warning when words changed.
    fn layout_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let job = self.ai.layout.as_ref()?;
        let res = job.result.as_ref()?;
        let mut col = v_flex().gap_2();
        if res.text_changed {
            col = col.child(
                div()
                    .p_2()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.danger)
                    .border_1()
                    .border_color(p.danger)
                    .child(tr!("The text itself was changed, check before using it.")),
            );
        }
        if res.missing > 0 {
            col = col.child(div().text_xs().text_color(p.muted).child(tr!(
                "{missing} picture(s) were not in the answer, they are at the end now.", missing = res.missing)));
        }
        col = col
            .child(
                div()
                    .p_2()
                    .text_sm()
                    .bg(p.bg)
                    .border_1()
                    .border_color(p.border)
                    .child(crate::ai::answer_view("cai-layout", &res.preview)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cai-layout-insert")
                            .label(tr!("Insert"))
                            .small()
                            .outline()
                            .tooltip(tr!("Put it where the cursor is"))
                            .on_click(cx.listener(|v, _, _, cx| v.ai_layout_insert(cx))),
                    )
                    .child(
                        Button::new("cai-layout-replace")
                            .label(if job.selection {
                                tr!("Replace the selection")
                            } else {
                                tr!("Replace my text")
                            })
                            .small()
                            .primary()
                            .on_click(cx.listener(|v, _, _, cx| v.ai_layout_replace(cx))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("Only the layout should change. Ctrl+Z takes it back.")),
            );
        Some(col.into_any_element())
    }

    /// The answer in place of the text (its own part, not a quoted mail under it).
    fn ai_replace(&mut self, cx: &mut Context<Self>) {
        let Some(answer) = self.ai.answer.clone() else {
            return;
        };
        // only the part that was selected when asking, else the own text; ctrl+z undoes it
        if let Some((a, b, was)) = self.ai.target.clone() {
            let answer = fit_spacing(&answer, &was);
            let done = self
                .editor
                .update(cx, |e, cx| e.replace_range(a, b, &was, &answer, cx));
            if !done {
                self.ai.error = Some(
                    tr!("The selected text changed meanwhile, use Insert to put the answer at the cursor")
                        .into(),
                );
                cx.notify();
                return;
            }
        } else {
            // never all of the mail, the quoted one under it would go too
            self.ai.error = Some(tr!("The text changed meanwhile, use Insert to put the answer at the cursor").into());
            cx.notify();
            return;
        }
        self.ai.answer = None;
        self.ai.target = None;
        cx.notify();
    }

    fn ai_insert(&mut self, cx: &mut Context<Self>) {
        let Some(answer) = self.ai.answer.clone() else {
            return;
        };
        let answer = match &self.ai.target {
            Some((_, _, was)) => fit_spacing(&answer, was),
            None => answer,
        };
        self.editor.update(cx, |e, cx| e.insert_text(&answer, cx));
        self.ai.answer = None;
        cx.notify();
    }

    pub(super) fn ai_panel(
        &self,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.ai.open || !self.ai_on(cx) {
            return None;
        }
        let profile = self.ai_profile(cx);
        let who_name = profile
            .as_ref()
            .map(|(p, _)| p.name.clone())
            .unwrap_or_default();
        let busy = self.ai.busy;
        let focus = self.ai.focus.clone();
        let mut panel = v_flex()
            .id("compose-ai")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.ai.scroll)
            .when_some(focus, |d, f| {
                let f2 = f.clone();
                d.track_focus(&f)
                    // a field in the panel that took the click keeps it, else the panel
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        if !f2.contains_focused(window, cx) {
                            window.focus(&f2, cx);
                        }
                    })
            })
            .on_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, _, cx| {
                if v.ai_key(ev, cx) {
                    cx.stop_propagation();
                }
            }))
            .p_3()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(p.accent).child(IconName::Sparkles))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("AI")))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(SharedString::from(who_name.clone())),
                    )
                    .child(
                        Button::new("cai-close")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.ai.open = false;
                                cx.notify();
                            })),
                    ),
            );
        match profile {
            // the demo has no helper, the layout task runs on a fixed answer there
            _ if self.demo => {
                let mut grid = h_flex().flex_wrap().gap_2();
                for (i, w) in Rewrite::ALL.into_iter().enumerate() {
                    grid = grid.child(
                        Button::new(("cai", i))
                            .label(w.label())
                            .small()
                            .outline()
                            .disabled(busy || w != Rewrite::Layout)
                            .on_click(cx.listener(move |v, _, _, cx| v.ai_rewrite(w, cx))),
                    );
                }
                panel = panel.child(grid);
            }
            None => {
                panel = panel.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr!("Pick an assistant first in Settings > AI assistants.")),
                )
            }
            Some((prof, false)) => {
                panel = panel
                    .child(div().text_sm().child(tr!(
                        "Your text goes to {name}. That is asked once for this session.{risk}", name = prof.name, risk = prof.risk_text())))
                    .child(
                        Button::new("cai-allow")
                            .label(tr!("Allow for this session"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|v, _, _, cx| v.ai_allow(cx))),
                    )
            }
            Some((_, true)) => {
                // the name is in the head line already
                let mut grid = h_flex().flex_wrap().gap_2();
                // a reply: the answer written for you, like the panel next to a mail has
                if super::draft_reply::quoted_part(self.editor.read(cx).doc()).is_some() {
                    grid = grid.child(
                        Button::new("cai-draft-reply")
                            .icon(IconName::Reply)
                            .label(tr!("Draft a reply"))
                            .small()
                            .primary()
                            .disabled(busy)
                            .on_click(cx.listener(|v, _, _, cx| v.ai_draft_reply(cx))),
                    );
                }
                for (i, w) in Rewrite::ALL.into_iter().enumerate() {
                    grid = grid.child(
                        Button::new(("cai", i))
                            .label(w.label())
                            .small()
                            .outline()
                            .disabled(busy)
                            .on_click(cx.listener(move |v, _, _, cx| v.ai_rewrite(w, cx))),
                    );
                }
                grid = grid.child(self.translate_button(busy, cx));
                panel = panel.child(grid);
                if let Some((picker, _)) = &self.ai.lang_pick {
                    panel = panel.child(picker.clone());
                }
            }
        }
        if busy {
            panel = panel.child(
                h_flex()
                    .gap_2()
                    .child(crate::ai::thinking(self.ai.started, p))
                    .child(crate::ai::stop_button("cai-stop").on_click(cx.listener(
                        |v, _, _, cx| {
                            if let Some(s) = v.ai.stop.take() {
                                let _ = s.send(());
                            }
                            cx.notify();
                        },
                    ))),
            );
        }
        if let Some(e) = &self.ai.error {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(p.danger)
                    .child(SharedString::from(e.clone())),
            );
        }
        if let Some(view) = self.layout_view(p, cx) {
            panel = panel.child(view);
        }
        if let Some(a) = &self.ai.answer {
            panel = panel
                .child(
                    div()
                        .p_2()
                        .text_sm()
                        .bg(p.bg)
                        .border_1()
                        .border_color(p.border)
                        .child(crate::ai::answer_view("cai-answer", a)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("cai-insert")
                                .label(tr!("Insert"))
                                .small()
                                .outline()
                                .tooltip(tr!("Put it where the cursor is"))
                                .on_click(cx.listener(|v, _, _, cx| v.ai_insert(cx))),
                        )
                        .child(
                            Button::new("cai-replace")
                                .label(if self.ai.target.is_some() && !self.ai.target_own {
                                    tr!("Replace the selection")
                                } else {
                                    tr!("Replace my text")
                                })
                                .small()
                                .primary()
                                .on_click(cx.listener(|v, _, _, cx| v.ai_replace(cx))),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr!("Check the text before you send it.")),
                );
        }
        // the focus in the panel (also a field in it): the same edge as the text gets
        // when you type there, so you see where the keys go
        let edge = self
            .shell
            .upgrade()
            .is_some_and(|s| s.read(cx).settings.appearance.focus_edge);
        let focused = edge
            && self
                .ai
                .focus
                .as_ref()
                .is_some_and(|f| f.contains_focused(window, cx));
        // a long answer goes under the edge, the bar shows there is more
        Some(
            div()
                .relative()
                .w(crate::theme::spx(300.))
                .flex_none()
                .h_full()
                .bg(p.surface)
                .map(|d| {
                    if focused {
                        d.border_1().border_b_2().border_color(p.accent)
                    } else {
                        d.border_l_1().border_color(p.border)
                    }
                })
                .child(panel)
                .vertical_scrollbar(&self.ai.scroll)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fit_spacing;

    #[test]
    fn no_empty_lines_from_the_ai_when_the_text_had_none() {
        let was = "Bedankt Yitro.\nEven ter bevestiging.\nNog iets.";
        let answer = "Bedankt, Yitro.\n\nEven ter bevestiging.\n\n\nNog iets.\n";
        assert_eq!(fit_spacing(answer, was), "Bedankt, Yitro.\nEven ter bevestiging.\nNog iets.");
    }

    #[test]
    fn a_text_with_empty_lines_keeps_them() {
        let was = "Hi,\n\nfirst part.\n\nsecond part.";
        let answer = "Hello,\n\nthe first part.\n\nthe second.";
        assert_eq!(fit_spacing(answer, was), answer);
    }
}
