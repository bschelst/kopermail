// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Dictate, like in outlook: a small bar over the text with the microphone, what is said
//! goes in at the cursor. Listening itself is in the crate `dictate`.

use lang::{tk, tr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dictate::{Ask, Dictation, Event};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, SharedString, Subscription, Window, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _, h_flex, v_flex};

use super::ComposeView;
use super::focus_field::Field;
use crate::langs::picker::{LangPicked, LangPicker};
use crate::speech_get::size_of;
use crate::theme::{Palette, spx};

/// the glow has this many sizes, a smaller change is not drawn
const GLOW_STEPS: f32 = 8.;
const MIC_SIZE: f32 = 36.;
const GLOW_SIZE: f32 = 52.;
static TURN: AtomicU64 = AtomicU64::new(0);
const WAIT: Duration = Duration::from_millis(300);
/// where to look when a microphone gives nothing, the place is not the same everywhere
const MUTED_HINT: &str = if cfg!(target_os = "macos") {
    tk!("Allow Kopermail in System Settings > Privacy & Security > Microphone, and check that the microphone is not muted.")
} else if cfg!(windows) {
    tk!("Check in Settings > Privacy & security > Microphone that desktop apps may use it, and that it is not muted.")
} else {
    tk!("It looks muted. Check the mute button of your headset and the sound settings of your system.")
};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Phase {
    /// no speech model yet, with the percent when it comes in
    NeedModel(Option<u64>),
    Starting,
    Listening,
    Paused,
    Failed(String),
}

pub(super) struct Bar {
    phase: Phase,
    language: &'static (&'static str, &'static str),
    glow: u8,
    /// the microphone is open but gives only zeros
    silent: bool,
    /// the list to pick another language, while open
    languages: Option<(Entity<LangPicker>, Subscription)>,
    list_closed: Option<Instant>,
    /// a sentence is being worked out
    busy: bool,
    /// nothing is written yet, the balloon stays until then
    fresh: bool,
    help: bool,
    /// the x was clicked, only the last sentence still comes
    closing: bool,
    /// and Dictate was clicked again in that time: start when it is done
    again: bool,
    session: Option<Dictation>,
    turn: u64,
}

/// Why the bar can not be seen now.
#[derive(Clone, Copy)]
enum Hidden {
    Locked,
    OtherTab,
}

/// What a said line does in the mail.
#[derive(Debug, PartialEq)]
enum Said {
    Nothing,
    NewLine,
    Words(String),
}

/// "New line" alone in a sentence, in the languages most used here.
fn said(text: &str) -> Said {
    let plain = text.trim().trim_end_matches(['.', '!', ',', '…', '。', '，', '！']).to_lowercase();
    match plain.as_str() {
        "" => Said::Nothing,
        "new line" | "nieuwe regel" | "nieuwe lijn" | "nouvelle ligne" | "à la ligne" | "neue zeile" | "nueva línea"
        | "nova linha" | "nuova riga" | "a capo" | "nowa linia" | "nowy wiersz" | "новая строка" | "换行" | "新行"
        | "новий рядок" | "nový řádek" | "ny rad" | "ny linje" | "yeni satır" | "改行" | "新しい行" => Said::NewLine,
        _ => Said::Words(text.trim().to_owned()),
    }
}

/// Chinese and japanese signs and their punctuation, those go without spaces.
fn no_spaces(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')
}

/// A space in front, unless the text starts a line or there is one already.
fn spaced(before: &str, words: &str) -> String {
    match before.chars().last() {
        Some(c) if no_spaces(c) && words.chars().next().is_some_and(no_spaces) => words.to_owned(),
        Some(c) if !c.is_whitespace() && !matches!(c, '(' | '[' | '"' | '“' | '\'') => format!(" {words}"),
        _ => words.to_owned(),
    }
}

fn glow_of(level: f32) -> u8 {
    if level.is_finite() { (level.clamp(0., 1.) * GLOW_STEPS).round() as u8 } else { 0 }
}

impl ComposeView {
    /// The Dictate button of the ribbon.
    pub(super) fn dictate_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.dictate.as_ref().is_some_and(|b| !b.closing || b.again);
        crate::ribbon::sized("rb-dictate", IconName::Mic, tr!("Dictate"), true)
            .selected(on)
            .on_click(cx.listener(|v, _, window, cx| v.toggle_dictate(window, cx)))
            .into_any_element()
    }

    pub(super) fn toggle_dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictate.as_ref().is_some_and(|b| !b.closing) {
            self.close_dictate(cx);
            return;
        }
        if let Some(b) = self.dictate.as_mut() {
            b.again = !b.again;
            cx.notify();
            return;
        }
        if self.focus_memo.last != Field::Subject {
            self.editor.read(cx).focus.clone().focus(window, cx);
        }
        // the click can come while the main window is being drawn or changed, so later
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |v, cx| v.start_dictate(cx));
        })
        .detach();
    }

    /// Language: the one that was picked, then the spelling one of this mail, then the
    /// system. Picked goes first, else it was away again with the next start.
    fn dictate_language(&self, cx: &Context<Self>) -> &'static (&'static str, &'static str) {
        let asked = self.shell.upgrade().map(|s| s.read(cx).settings.mail.speech_language.clone()).unwrap_or_default();
        dictate::language(&asked)
            .or_else(|| self.editor.read(cx).spell_lang.as_deref().and_then(dictate::language))
            .unwrap_or_else(|| crate::speech_ui::speech_language(""))
    }

    fn start_dictate(&mut self, cx: &mut Context<Self>) {
        // never the number of an earlier one, its last word can still be on the way
        let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
        let language = self.dictate.as_ref().filter(|b| !b.closing).map_or_else(|| self.dictate_language(cx), |b| b.language);
        let mut bar = Bar {
            phase: Phase::Starting,
            language,
            glow: 0,
            silent: false,
            languages: None,
            list_closed: None,
            busy: false,
            fresh: true,
            help: false,
            closing: false,
            again: false,
            session: None,
            turn,
        };
        self.fix_fresh();
        let model = self.shell.upgrade().and_then(|s| s.read(cx).speech_model());
        let file = model.and_then(|m| crate::speech_get::speech_dir().map(|d| m.path(&d)));
        match file {
            None => {
                bar.phase = Phase::NeedModel(None);
                self.wait_for_model(turn, cx);
            }
            Some(file) => match self.open_microphone(&file, language.0, turn, cx) {
                Ok(s) => bar.session = Some(s),
                Err(e) => bar.phase = Phase::Failed(format!("{e:#}")),
            },
        }
        self.dictate = Some(bar);
        cx.notify();
    }

    fn open_microphone(&self, model: &std::path::Path, language: &str, turn: u64, cx: &mut Context<Self>) -> anyhow::Result<Dictation> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let session = Dictation::start(&own_program()?, model, language, move |ev| {
            let _ = tx.send(ev);
        })?;
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                if !this.update(cx, |v, cx| v.dictate_event(turn, ev, cx)).unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        Ok(session)
    }

    /// False: this one is over, nobody listens any more.
    fn dictate_event(&mut self, turn: u64, ev: Event, cx: &mut Context<Self>) -> bool {
        let hidden = matches!(ev, Event::Level { .. }).then(|| self.out_of_sight(cx)).flatten();
        let Some(bar) = self.dictate.as_mut().filter(|b| b.turn == turn) else {
            return false;
        };
        // never a open microphone behind a lock or another tab
        match (hidden, &bar.session) {
            (Some(Hidden::Locked), _) => {
                self.dictate = None;
                return false;
            }
            (Some(Hidden::OtherTab), Some(s)) if bar.phase == Phase::Listening => {
                s.ask(Ask::Pause);
                bar.glow = 0;
                bar.phase = Phase::Paused;
                cx.notify();
                return true;
            }
            _ => {}
        }
        match ev {
            Event::Listening => {
                bar.silent = false;
                bar.phase = Phase::Listening;
            }
            Event::Silence { on } => {
                tracing::info!("dictate: the microphone gives only silence: {on}");
                bar.silent = on;
            }
            Event::Level { value } => {
                let glow = glow_of(value);
                if glow == bar.glow {
                    return true;
                }
                bar.glow = glow;
            }
            Event::Busy => bar.busy = true,
            Event::Text { text } => {
                bar.busy = false;
                let said = said(&text);
                bar.fresh &= said == Said::Nothing;
                self.write_said(said, cx);
            }
            Event::Skipped => {
                tracing::warn!("dictate: a sentence could not be read");
                bar.busy = false;
            }
            Event::Ended => {
                self.dictate_over(cx);
                return false;
            }
            Event::Failed { message } => {
                tracing::warn!("dictate: {message}");
                bar.session = None;
                bar.busy = false;
                if bar.closing {
                    self.dictate_over(cx);
                } else {
                    bar.phase = Phase::Failed(message);
                }
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }

    fn out_of_sight(&self, cx: &Context<Self>) -> Option<Hidden> {
        let shell = self.shell.upgrade()?;
        let s = shell.read(cx);
        if s.lock.locked {
            return Some(Hidden::Locked);
        }
        let shown = s.compose_active.and_then(|i| s.compose_tabs.get(i)).is_some_and(|v| v.entity_id() == cx.entity_id());
        (self.embedded && !shown).then_some(Hidden::OtherTab)
    }

    fn dictate_over(&mut self, cx: &mut Context<Self>) {
        let again = self.dictate.take().is_some_and(|b| b.again);
        // nothing comes any more, no need to wait for the silence
        self.fix_now(cx);
        self.forget_problem(cx);
        if again {
            self.start_dictate(cx);
        }
        cx.notify();
    }

    /// In the subject when the cursor is there, else in the text. Names in To are never
    /// spelled right by a speech model.
    fn write_said(&mut self, said: Said, cx: &mut Context<Self>) {
        let subject = self.focus_memo.last == Field::Subject;
        match said {
            Said::Nothing => {}
            Said::NewLine if subject => {}
            Said::NewLine => self.editor.update(cx, |e, cx| e.insert_text("\n", cx)),
            Said::Words(w) if subject => {
                let now = self.subject.read(cx).value().to_string();
                let w = spaced(&now, w.trim_end_matches('.'));
                self.insert_at_focus(&w, None, cx);
            }
            Said::Words(w) => {
                let (from, w) = self.editor.update(cx, |e, cx| {
                    let w = spaced(&e.text_before(), &w);
                    let from = e.doc().to_flat(e.selection().0);
                    e.insert_text(&w, cx);
                    (from, w)
                });
                self.fix_later(from, &w, cx);
            }
        }
    }

    /// No model yet: start by itself as soon as it is in.
    fn wait_for_model(&self, turn: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WAIT).await;
                let go_on = this.update(cx, |v, cx| {
                    let Some(shell) = v.shell.upgrade() else { return false };
                    let (there, percent) = {
                        let s = shell.read(cx);
                        (s.speech_model().is_some(), s.speech_get.as_ref().map(|g| g.percent()))
                    };
                    let Some(bar) = v.dictate.as_mut().filter(|b| b.turn == turn) else {
                        return false;
                    };
                    if there {
                        v.start_dictate(cx);
                        return false;
                    }
                    if bar.phase != Phase::NeedModel(percent) {
                        bar.phase = Phase::NeedModel(percent);
                        cx.notify();
                    }
                    true
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The x: the microphone closes, the last words still get written.
    pub(super) fn close_dictate(&mut self, cx: &mut Context<Self>) {
        match self.dictate.as_mut() {
            Some(Bar { session: Some(s), closing, .. }) => {
                s.stop();
                *closing = true;
            }
            _ => {
                self.dictate = None;
                self.forget_problem(cx);
            }
        }
        cx.notify();
    }

    /// The microphone in the bar.
    fn dictate_mic(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = self.dictate.as_mut() else { return };
        match (&bar.phase, &bar.session) {
            (Phase::Listening, Some(s)) => {
                s.ask(Ask::Pause);
                bar.glow = 0;
                bar.phase = Phase::Paused;
            }
            (Phase::Paused, Some(s)) => {
                s.ask(Ask::Resume);
                bar.phase = Phase::Starting;
            }
            (Phase::Failed(_), _) => self.start_dictate(cx),
            _ => {}
        }
        cx.notify();
    }

    fn dictate_to(&mut self, language: &'static (&'static str, &'static str), cx: &mut Context<Self>) {
        let Some(bar) = self.dictate.as_mut() else { return };
        bar.language = language;
        if let Some(s) = &bar.session {
            s.ask(Ask::Language { code: language.0.into() });
        }
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |s, cx| s.update_settings(|st| st.mail.speech_language = language.0.into(), cx));
        }
        cx.notify();
    }

    fn language_link(&self, bar: &Bar, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Button::new("dictate-language")
            .ghost()
            .small()
            .tooltip(tr!("Pick another language"))
            .child(h_flex().gap_2().child(crate::speech_ui::speech_flag(bar.language.0)).child(bar.language.1))
            .dropdown_caret(true)
            .on_click(cx.listener(|v, _, window, cx| v.open_dictate_languages(window, cx)))
    }

    fn open_dictate_languages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.dictate.as_mut() else { return };
        // the press of this same click closed the list already, do not open it again
        if bar.list_closed.take().is_some_and(|t| t.elapsed() < crate::speech_ui::SAME_CLICK) {
            return;
        }
        let now = bar.language.0;
        let picker = crate::speech_ui::speech_picker(now, window, cx);
        let sub = cx.subscribe_in(&picker, window, |v, _, ev: &LangPicked, window, cx| {
            if let Some(b) = v.dictate.as_mut() {
                b.languages = None;
            }
            if let Some(l) = crate::speech_ui::picked(ev) {
                v.dictate_to(l, cx);
            }
            // back to the text, the search field had the keyboard
            if v.focus_memo.last == Field::Subject {
                v.subject.update(cx, |s, cx| s.focus(window, cx));
            } else {
                v.editor.read(cx).focus.clone().focus(window, cx);
            }
            cx.notify();
        });
        if let Some(b) = self.dictate.as_mut() {
            b.languages = Some((picker, sub));
        }
        cx.notify();
    }

    /// The search list hangs above the bar, also out of a low window part.
    fn language_list(&self, bar: &Bar, cx: &mut Context<Self>) -> Option<Div> {
        let (picker, _) = bar.languages.as_ref()?;
        let out = cx.listener(|v, _: &gpui::MouseDownEvent, _, cx| {
            if let Some(b) = v.dictate.as_mut() {
                b.languages = None;
                b.list_closed = Some(Instant::now());
            }
            cx.notify();
        });
        // no place of its own, else the bar jumps
        Some(div().absolute().top_0().child(crate::speech_ui::floating(picker, gpui::Anchor::BottomCenter, out)))
    }

    /// The small card above the bar, when there is something to tell.
    fn dictate_balloon(&self, bar: &Bar, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let line = |t: &str| div().child(SharedString::from(t.to_owned()));
        let body = v_flex().gap_1().items_center();
        let body = match &bar.phase {
            _ if bar.help => body
                .items_start()
                .child(line(tr!("Speak in normal sentences, with a short pause after each one.")))
                .child(line(tr!("Commas and points come by themselves.")))
                .child(line(tr!("Say \"new line\" on its own for a new line.")))
                .child(line(tr!("Click the microphone to pause. The sound stays on this computer.")))
                .when(self.ai_profile(cx).is_some(), |d| d.child(line(tr!("The button with the stars lets your assistant correct the text."))))
                .child(h_flex().gap_1().child(line(tr!("Listening for"))).child(self.language_link(bar, cx))),
            Phase::NeedModel(None) => body
                .child(line(tr!("Dictate needs a speech model on this computer, one time.")))
                .child(div().text_color(p.muted).child(tr!("The sound is never sent anywhere.")))
                .child(self.get_model_button(cx)),
            Phase::NeedModel(Some(percent)) => body
                .child(line(&tr!("Downloading the speech model, {percent}%", percent = percent)))
                .child(div().text_color(p.muted).child(tr!("Dictate starts when it is in."))),
            Phase::Starting => body.child(line(tr!("Getting ready..."))),
            Phase::Listening | Phase::Paused if self.fix_question(cx).is_some() => body.children(self.fix_question(cx).map(|who| self.fix_ask(&who, p, cx))),
            Phase::Listening if bar.silent => body
                .child(line(tr!("No sound from your microphone")))
                .child(div().text_color(p.muted).text_center().child(lang::text(MUTED_HINT))),
            Phase::Listening if bar.fresh && !bar.busy => {
                body.child(line(tr!("Listening for"))).child(self.language_link(bar, cx))
            }
            Phase::Listening if bar.busy => body.child(line(tr!("Writing..."))),
            Phase::Listening | Phase::Paused if self.fixes.problem.is_some() => body.children(self.fix_problem(p)),
            Phase::Listening if self.fixes.busy() => body.child(line(tr!("Correcting..."))),
            Phase::Listening => return None,
            Phase::Paused => body.child(line(tr!("Paused, click the microphone to go on"))),
            Phase::Failed(why) => body
                .child(line(tr!("Dictate stopped")))
                .child(div().text_color(p.muted).child(SharedString::from(why.clone())))
                .child(div().text_color(p.muted).child(tr!("Click the microphone to try again"))),
        };
        Some(
            div()
                .max_w(spx(380.))
                .px_4()
                .py_2()
                .rounded_lg()
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .shadow_md()
                .text_sm()
                .text_color(p.text)
                .occlude()
                .child(body),
        )
    }

    /// The name of the assistant, when it still has to be asked if the text may go there.
    fn fix_question(&self, cx: &Context<Self>) -> Option<String> {
        if !self.fix_wanted(cx) || self.fixes.not_now {
            return None;
        }
        self.ai_profile(cx).filter(|(_, allowed)| !allowed).map(|(p, _)| p.name)
    }

    fn fix_ask(&self, who: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .items_center()
            .child(div().text_center().child(tr!("To correct it, the text you dictate goes to {who}.", who = who)))
            .child(div().text_color(p.muted).child(tr!("That is asked once for this session.")))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("dictate-fix-allow")
                            .primary()
                            .small()
                            .label(tr!("Allow"))
                            .on_click(cx.listener(|v, _, _, cx| v.fix_allow(cx))),
                    )
                    .child(
                        Button::new("dictate-fix-no")
                            .outline()
                            .small()
                            .label(tr!("Not now"))
                            .on_click(cx.listener(|v, _, _, cx| v.fix_not_now(cx))),
                    ),
            )
    }

    fn fix_problem(&self, p: &Palette) -> Option<Div> {
        let why = self.fixes.problem.clone()?;
        Some(
            v_flex()
                .gap_1()
                .items_center()
                .child(tr!("Your text is not corrected"))
                .child(div().text_color(p.muted).text_center().child(SharedString::from(why))),
        )
    }

    /// On or off, only there when an assistant is chosen.
    fn fix_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let (who, _) = self.ai_profile(cx)?;
        let on = self.fix_wanted(cx) && !self.fixes.not_now;
        let tip = if on { tr!("{name} corrects what you dictate", name = who.name) } else { tr!("Let {name} correct what you dictate", name = who.name) };
        Some(
            Button::new("dictate-fix")
                .ghost()
                .small()
                .icon(IconName::Sparkles)
                .tooltip(tip)
                .selected(on)
                .on_click(cx.listener(|v, _, _, cx| v.toggle_fix(cx))),
        )
    }

    /// The bar is closed and the last words are still being corrected: say so, else the
    /// text changes by itself.
    fn fix_pill(&self, p: &Palette) -> Option<AnyElement> {
        let text = match &self.fixes.problem {
            Some(why) => tr!("Your text is not corrected: {why}", why = why),
            None if self.fixes.busy() => tr!("Correcting...").to_owned(),
            None => return None,
        };
        Some(
            h_flex()
                .absolute()
                .left_0()
                .right_0()
                .bottom(spx(24.))
                .justify_center()
                .child(
                    div()
                        .max_w(spx(380.))
                        .px_4()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(p.border)
                        .bg(p.surface)
                        .shadow_md()
                        .text_sm()
                        .text_color(p.text)
                        .child(text),
                )
                .into_any_element(),
        )
    }

    fn get_model_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let m = dictate::models::by_id("");
        Button::new("dictate-get")
            .primary()
            .small()
            .label(tr!("Download ({m})", m = size_of(m)))
            .on_click(cx.listener(move |v, _, _, cx| {
                if let Some(shell) = v.shell.upgrade() {
                    shell.update(cx, |s, cx| s.get_speech_model(m, cx));
                }
            }))
    }

    fn mic_button(&self, bar: &Bar, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = matches!(bar.phase, Phase::Listening) && !bar.silent;
        let ready = !matches!(bar.phase, Phase::NeedModel(_) | Phase::Starting);
        let glow = MIC_SIZE + (GLOW_SIZE - MIC_SIZE) * f32::from(bar.glow) / GLOW_STEPS;
        let tip = match bar.phase {
            Phase::Listening => tr!("Pause"),
            Phase::Paused => tr!("Go on"),
            Phase::Failed(_) => tr!("Try again"),
            _ => tr!("Dictate"),
        };
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(spx(GLOW_SIZE))
            .when(on, |d| {
                // the louder you talk, the wider
                let edge = (GLOW_SIZE - glow) / 2.;
                d.child(
                    div()
                        .absolute()
                        .left(spx(edge))
                        .top(spx(edge))
                        .size(spx(glow))
                        .rounded_full()
                        .bg(p.accent.opacity(0.25)),
                )
            })
            .child(
                div()
                    .id("dictate-mic")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(spx(MIC_SIZE))
                    .rounded_full()
                    .map(|d| if on { d.bg(p.accent).text_color(p.on_accent) } else { d.bg(p.raised).text_color(p.text) })
                    .when(ready, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(|v, _, _, cx| v.dictate_mic(cx)))
                    })
                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx))
                    .child(Icon::new(if on { IconName::Mic } else { IconName::MicOff }).size(px(18.))),
            )
    }

    /// Over the bottom of the text page.
    pub(super) fn dictate_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(bar) = self.dictate.as_ref().filter(|b| !b.closing) else {
            return self.fix_pill(p);
        };
        let buttons = h_flex()
            .gap_1()
            .pl_1()
            .pr_2()
            .rounded_full()
            .border_1()
            .border_color(p.border)
            .bg(p.surface)
            .shadow_md()
            .occlude()
            .child(self.mic_button(bar, p, cx))
            .children(self.fix_button(cx))
            .child(
                Button::new("dictate-settings")
                    .ghost()
                    .small()
                    .icon(IconName::Settings)
                    .tooltip(tr!("Dictate settings"))
                    .on_click(|_, _, cx| {
                        cx.defer(|cx| crate::app_menu::open_page(crate::settings::Section::Compose, cx));
                    }),
            )
            .child(
                Button::new("dictate-help")
                    .ghost()
                    .small()
                    .icon(IconName::CircleQuestionMark)
                    .tooltip(tr!("How to dictate"))
                    .selected(bar.help)
                    .on_click(cx.listener(|v, _, _, cx| {
                        if let Some(b) = v.dictate.as_mut() {
                            b.help = !b.help;
                        }
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(spx(24.)).mx_1().bg(p.border))
            .child(
                Button::new("dictate-close")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(tr!("Stop dictating"))
                    .on_click(cx.listener(|v, _, _, cx| v.close_dictate(cx))),
            );
        Some(
            v_flex()
                .absolute()
                .left_0()
                .right_0()
                .bottom(spx(24.))
                .px_4()
                .gap_2()
                .items_center()
                .children(self.language_list(bar, cx))
                .children(self.dictate_balloon(bar, p, cx))
                .child(buttons)
                .into_any_element(),
        )
    }

    /// The demo screens: the bar as it is while somebody talks.
    pub(crate) fn demo_dictate(&mut self, how: &str, cx: &mut Context<Self>) {
        let phase = match how {
            "paused" => Phase::Paused,
            "failed" => Phase::Failed(tr!("the microphone gives no sound").into()),
            "model" => Phase::NeedModel(None),
            "getting" => Phase::NeedModel(Some(42)),
            _ => Phase::Listening,
        };
        self.dictate = Some(Bar {
            phase,
            language: self.dictate_language(cx),
            glow: 5,
            silent: how == "silent",
            languages: None,
            list_closed: None,
            busy: how == "busy",
            fresh: !matches!(how, "fixing" | "nofix"),
            help: how == "help",
            closing: false,
            again: false,
            session: None,
            turn: 0,
        });
        self.demo_fix(how);
        cx.notify();
    }
}

/// The program itself, it is the helper too. On linux the link of the kernel: after an
/// update the old path has "(deleted)" behind it.
fn own_program() -> anyhow::Result<std::path::PathBuf> {
    let link = std::path::Path::new("/proc/self/exe");
    if cfg!(target_os = "linux") && link.exists() {
        return Ok(link.to_owned());
    }
    Ok(std::env::current_exe()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_get_their_space() {
        assert_eq!(spaced("", "Dag"), "Dag");
        assert_eq!(spaced("Dag Jan,", "hoe"), " hoe");
        assert_eq!(spaced("Dag ", "Jan"), "Jan");
        assert_eq!(spaced("(", "zo"), "zo");
        assert_eq!(spaced("你好。", "谢谢"), "谢谢");
        assert_eq!(spaced("你好", "Jan"), " Jan");
    }

    #[test]
    fn a_new_line_only_when_said_alone() {
        assert_eq!(said(" New line."), Said::NewLine);
        assert_eq!(said("Nieuwe regel"), Said::NewLine);
        assert_eq!([said("Nueva línea."), said("Nova linha"), said("换行。")], [Said::NewLine, Said::NewLine, Said::NewLine]);
        for line in ["Новий рядок.", "Nový řádek", "Ny rad.", "Ny linje", "Yeni satır.", "改行。", "新しい行"] {
            assert_eq!(said(line), Said::NewLine, "{line}");
        }
        assert_eq!([said("Nuova riga."), said("Nowa linia"), said("Новая строка.")], [Said::NewLine, Said::NewLine, Said::NewLine]);
        assert_eq!(said("Een nieuwe regel is beter."), Said::Words("Een nieuwe regel is beter.".into()));
        assert_eq!(said("  "), Said::Nothing);
    }

    #[test]
    fn a_strange_level_is_no_glow() {
        assert_eq!(glow_of(f32::NAN), 0);
        assert_eq!(glow_of(9.), 8);
        assert_eq!(glow_of(-1.), 0);
    }
}
