// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The AI panel: summarize a mail, draft a reply, list what to do, or ask anything about
//! it. It uses the assistant chosen in Settings > AI assistants: a chat api (the key comes
//! from the keyring, only for that one call) or a command line agent. Nothing leaves
//! the machine before the user said yes once in this session.

mod busy;
mod found;
pub(crate) use found::FoundMail;
mod settings_page;
mod view;

use lang::tr;
use std::collections::HashSet;

use agents::{AgentBackend, AgentProfile};
use gpui::{AppContext as _, Context, Entity, Window};
use gpui_kit::component::input::{InputEvent, InputState};

use crate::state::Shell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiTask {
    Summarize,
    DraftReply,
    Actions,
    /// the calendar: an agenda for the open meeting
    Agenda,
    Ask,
    /// into a language, its place in crate::langs::LANGS
    Translate(u8),
    /// the calendar: free time in the coming week, no open event needed
    FreeSlot,
}

impl AiTask {
    pub fn label(self) -> &'static str {
        match self {
            Self::Summarize => tr!("Summarize"),
            Self::DraftReply => tr!("Draft a reply"),
            Self::Actions => tr!("Action points"),
            Self::Agenda => tr!("Prepare an agenda"),
            Self::Ask => tr!("Ask"),
            Self::Translate(_) => tr!("Translate"),
            Self::FreeSlot => tr!("Find a free slot"),
        }
    }

    /// The label on the calendar, where the text is a meeting.
    pub fn event_label(self) -> &'static str {
        match self {
            Self::Summarize => tr!("Summarize meeting"),
            Self::DraftReply => tr!("Reply to organizer"),
            other => other.label(),
        }
    }

    /// the shared task and the language for Translate
    fn shared(self) -> (agents::assist::Task, &'static str) {
        use agents::assist::Task;
        match self {
            Self::Summarize => (Task::Summarize, ""),
            Self::DraftReply => (Task::DraftReply, ""),
            Self::Actions => (Task::Actions, ""),
            Self::Agenda => (Task::Agenda, ""),
            Self::Ask => (Task::Ask, ""),
            Self::Translate(i) => {
                let lang = crate::langs::LANGS.get(i as usize).map_or("English", |l| l.asked());
                (Task::Translate, lang)
            }
            Self::FreeSlot => (Task::FreeSlot, ""),
        }
    }

    /// What is asked about an event (the calendar) in stead of a mail.
    fn event_instruction(self, question: &str) -> String {
        let (task, lang) = self.shared();
        agents::assist::event_instruction(task, question, lang)
    }

    fn instruction(self, question: &str) -> String {
        let (task, lang) = self.shared();
        agents::assist::mail_instruction(task, question, lang)
    }
}

#[derive(Default)]
pub struct AiState {
    pub open: bool,
    /// closed with its x: hidden also when the setting says "always", until the AI
    /// button is used again
    pub dismissed: bool,
    // made small: that is settings.agents.panel_small now, so it stays over a restart
    /// the floating card moved by hand: its distance to the right and bottom edge
    pub float_at: Option<(f32, f32)>,
    /// a drag of the floating card going on: where the mouse started, and the place
    /// of the card at that moment
    pub float_drag: Option<(gpui::Point<gpui::Pixels>, (f32, f32))>,
    /// the size of the page under the floating card, measured each frame: the card
    /// stays inside it, also when it is dragged or grows
    pub float_page: crate::ui::SizeCell,
    /// the size of the card (or the pill) itself
    pub float_card: crate::ui::SizeCell,
    /// a page with the floating card was drawn this frame, the card itself goes in a
    /// layer over the whole window so it can be dragged everywhere
    pub float_here: std::cell::Cell<bool>,
    /// what the card leaves free at its start
    pub float_free: view::FloatFree,
    /// the panel itself (not its small strip) was drawn this frame
    pub panel_here: std::cell::Cell<bool>,
    /// the size of the page with the panel, a narrow one gets the panel under it
    pub area: crate::ui::SizeCell,
    pub busy: bool,
    /// when the question went out, for the seconds next to the spinner
    pub started: Option<std::time::Instant>,
    pub task: Option<AiTask>,
    pub answer: Option<String>,
    /// the found mails the answer names, rows under it open them
    pub cited: Vec<FoundMail>,
    pub error: Option<String>,
    /// found mails of a search, a question goes about them in stead of the open mail
    pub results: Option<crate::search_ai::ResultsContext>,
    pub question: Option<Entity<InputState>>,
    /// the own instructions field on the settings page (made when the page opens)
    pub instructions: Option<Entity<gpui_kit::component::input::TextareaState>>,
    /// assistants the user said yes to for this session
    consent: HashSet<String>,
    /// only yes for the words of the search box, mail is asked apart
    consent_words: HashSet<String>,
    /// a newer question drops the answer of an older one
    generation: u64,
    /// stops the running question
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// the settings form for an assistant
    pub form: Option<settings_page::ProfileForm>,
    /// result of Test per assistant id
    pub tested: std::collections::HashMap<String, Result<String, String>>,
    /// assistants whose Test still runs: button grey and a turning gear
    pub testing: std::collections::HashSet<String>,
    /// Copy was clicked at this moment: the button says "Copied" for a short while
    pub copied_at: Option<std::time::Instant>,
    /// the search field of "Translate into" on the settings page
    pub lang_search: Option<(Entity<InputState>, gpui::Subscription)>,
    /// "at most 5" under that list
    pub lang_note: Option<String>,
    /// the "Other language..." popup in the panel
    pub lang_pick: Option<(Entity<crate::langs::picker::LangPicker>, gpui::Subscription)>,
    /// the body of the panel scrolls, for its bar
    pub scroll: gpui::ScrollHandle,
}

pub use agents::assist::{MAX_MAIL_CHARS, key_name, mail_prompt};

/// The profile with its api key from the keyring, only for the call.
pub(crate) fn with_key(mut p: AgentProfile) -> AgentProfile {
    if let AgentBackend::OpenAi { api_key, .. } | AgentBackend::Anthropic { api_key, .. } =
        &mut p.backend
        && let Some(k) = vault::secret_get(&key_name(&p.id))
    {
        *api_key = k;
    }
    p
}

/// What the assistant gets of a meeting: title, time, organiser, people, place, text.
pub fn event_prompt(e: &mail::calendar::Event) -> String {
    let when = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .map(|d| {
                d.with_timezone(&chrono::Local)
                    .format("%a %-d %b %Y %H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    };
    let people: Vec<String> = e
        .attendees
        .iter()
        .take(50)
        .map(|a| {
            if a.name.is_empty() {
                a.address.clone()
            } else {
                a.name.clone()
            }
        })
        .collect();
    let text: String = e.preview.chars().take(MAX_MAIL_CHARS).collect();
    format!(
        "Meeting: {subject}\nWhen: {start} until {end}\nOrganiser: {organizer}\nLocation: {location}\nAttendees: {people}\n\n{text}", subject = e.subject, start = when(e.start), end = when(e.end), organizer = e.organizer, location = e.location, people = people.join(", "), text = text)
}

impl AiState {
    /// The user said yes for this assistant in this session.
    pub fn allowed(&self, id: &str) -> bool {
        self.consent.contains(id)
    }

    pub fn allow(&mut self, id: String) {
        self.consent.insert(id);
    }

    /// Words the user typed in the search box may go: a yes for mail is enough too.
    pub fn words_allowed(&self, id: &str) -> bool {
        self.consent_words.contains(id) || self.allowed(id)
    }

    pub fn allow_words(&mut self, id: String) {
        self.consent_words.insert(id);
    }
}

/// One question to an assistant, with its key from the keyring. For the mail window too.
pub(crate) async fn ask(
    profile: AgentProfile,
    prompt: String,
    own: String,
    stop: tokio::sync::oneshot::Receiver<()>,
) -> Result<String, String> {
    run(with_key(profile), prompt, own, stop).await
}

/// Run one question with the chosen assistant (its key already in).
async fn run(
    profile: AgentProfile,
    prompt: String,
    own: String,
    stop: tokio::sync::oneshot::Receiver<()>,
) -> Result<String, String> {
    agents::assist::run(profile, prompt, own, stop).await
}

impl Shell {
    pub fn chosen_ai(&self) -> Option<AgentProfile> {
        let a = &self.settings.agents;
        let id = a.chosen.as_ref()?;
        a.profiles.iter().find(|p| &p.id == id).cloned()
    }

    /// The question field, made once (it needs the window).
    pub fn ensure_ai_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai.question.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Ask something about it")));
        // Enter asks too, before it did nothing at all
        cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) && !this.ai.busy {
                this.ai_run(AiTask::Ask, cx);
            }
        })
        .detach();
        self.ai.question = Some(input);
    }

    /// the AI switch in Settings > AI assistants
    pub fn ai_on(&self) -> bool {
        self.settings.agents.enabled
    }

    /// AI on and an assistant picked: then the AI buttons show
    pub fn ai_ready(&self) -> bool {
        self.ai_on() && self.chosen_ai().is_some()
    }

    pub fn toggle_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ai_on() {
            return;
        }
        if self.ai.dismissed || self.ai_small() {
            // back after its x or out of small, also in the "always" mode
            self.ai.dismissed = false;
            self.set_ai_small(false, cx);
            self.ai.open = true;
        } else {
            self.ai.open = !self.ai.open;
        }
        self.ensure_ai_input(window, cx);
        cx.notify();
    }

    /// From the AI menu of an open mail: the panel open (also out of small or after its
    /// x) and the task started right away, one click in stead of two.
    pub fn ai_run_shown(&mut self, task: AiTask, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ai_on() {
            return;
        }
        let hidden = self.ai.dismissed || self.ai_small() || !self.ai.open;
        if hidden {
            self.toggle_ai(window, cx);
        }
        self.ai_run(task, cx);
    }

    /// Ask once per session per assistant before mail text goes to it.
    pub fn ai_run(&mut self, task: AiTask, cx: &mut Context<Self>) {
        // switched off: never an assistant started, whatever asks
        if !self.ai_on() {
            return;
        }
        let Some(profile) = self.chosen_ai() else {
            self.ai.error = Some(tr!("Pick an assistant first in Settings > AI assistants").into());
            cx.notify();
            return;
        };
        if !self.ai.consent.contains(&profile.id) {
            let where_to = if profile.is_command() {
                tr!("the command line agent \"{name}\"", name = profile.name)
            } else {
                format!("{} ({})", profile.name, profile.backend_label())
            };
            let id = profile.id.clone();
            let what = if task == AiTask::Ask && self.ai.results.is_some() {
                tr!("The found mails (date, sender, subject and a short preview) go")
            } else {
                tr!("The text of the open mail or event goes")
            };
            self.ask(
                tr!("Send this to the assistant?"),
                tr!("{what} to {where_to}. It is asked once for this session.{risk_text}", what = what, where_to = where_to, risk_text = profile.risk_text()),
                tr!("Send"),
                false,
                move |s, cx| {
                    s.ai.consent.insert(id);
                    s.ai_run(task, cx);
                },
                cx,
            );
            return;
        }
        let on_calendar = self.view == crate::state::View::Calendar;
        // a free question on the calendar without an open event: about the calendar
        // itself (working hours and the busy times), like "find a free slot"
        let calendar_wide =
            task == AiTask::FreeSlot || (task == AiTask::Ask && self.cal.open_event().is_none());
        // a question about found mails (Ask AI about these results)
        let about_results = task == AiTask::Ask && !on_calendar && self.ai.results.is_some();
        let source = if let Some(r) = self.ai.results.as_ref().filter(|_| about_results) {
            r.text.clone()
        } else if on_calendar && calendar_wide {
            self.free_slot_prompt()
        } else if on_calendar {
            match self.cal.open_event() {
                Some(e) => event_prompt(e),
                None => {
                    self.ai.error = Some(tr!("Open an event first").into());
                    cx.notify();
                    return;
                }
            }
        } else {
            let Some(m) = self.selected().cloned() else {
                self.ai.error = Some(tr!("Open a mail first").into());
                cx.notify();
                return;
            };
            let text = self
                .body
                .as_ref()
                .map(|b| b.text.clone())
                .unwrap_or_else(|| m.preview.clone());
            mail_prompt(&m.subject, &m.from, &text)
        };
        let question = self
            .ai
            .question
            .as_ref()
            .map(|q| q.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if task == AiTask::Ask && question.is_empty() {
            self.ai.error = Some(tr!("Type a question first").into());
            cx.notify();
            return;
        }
        let instruction = if about_results {
            format!(
                "Answer this question about the mails below, found with a search. Use only \
                 what is in the list. {numbers} {question}", numbers = found::ASK_NUMBERS, question = question)
        } else if on_calendar && task == AiTask::Ask && calendar_wide {
            format!(
                "Answer this question about my calendar (busy times and working hours below): {question}", question = question)
        } else if on_calendar {
            task.event_instruction(&question)
        } else {
            task.instruction(&question)
        };
        let prompt = format!("{instruction}\n\n---\n{source}");
        self.ai.busy = true;
        self.ai.started = Some(std::time::Instant::now());
        self.ai.task = Some(task);
        self.ai.answer = None;
        self.ai.cited.clear();
        self.ai.error = None;
        self.ai.generation += 1;
        let generation = self.ai.generation;
        let profile = with_key(profile);
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        self.ai.stop = Some(stop_tx);
        // the list of this question, the search can be a other one when the answer comes
        let list = self.ai.results.as_ref().filter(|_| about_results).map(|r| r.mails.clone());
        let job = self.rt.spawn(run(
            profile,
            prompt,
            self.settings.agents.instructions.clone(),
            stop_rx,
        ));
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |s, cx| {
                if s.ai.generation != generation {
                    return;
                }
                s.ai.busy = false;
                s.ai.stop = None;
                match out {
                    Ok(Ok(text)) => match &list {
                        Some(l) => s.ai.show_found(&text, l),
                        None => s.ai.answer = Some(text.trim().to_owned()),
                    },
                    Ok(Err(e)) => s.ai.error = Some(e),
                    Err(e) => s.ai.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ai_stop(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.ai.stop.take() {
            let _ = s.send(());
        }
        cx.notify();
    }

    /// The drafted text as a reply to the open mail.
    pub fn ai_reply(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(text)) = (self.selected_message.clone(), self.ai.answer.clone()) else {
            return;
        };
        // the answer on top, then signature and the original mail like any reply
        let intro = format!("{}<div><br></div>", mail::format::text_to_html(&text));
        self.open_reply_with_text(mail::ComposeKind::Reply(id), intro, cx);
    }
}

/// Spinner and the seconds so far: a command line agent can take a minute, the user
/// must see it still works. The spinner animates, so the seconds move with it.
pub(crate) fn thinking(
    started: Option<std::time::Instant>,
    p: &crate::theme::Palette,
) -> gpui::Div {
    use gpui::{ParentElement as _, Styled as _, div};
    use gpui_kit::component::{Sizable as _, h_flex};
    let secs = started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
    let text = if secs < 2 {
        tr!("Thinking").to_owned()
    } else {
        tr!("Thinking, {secs} s", secs = secs)
    };
    h_flex()
        .gap_2()
        .items_center()
        .child(
            gpui_kit::component::spinner::Spinner::new()
                .color(p.accent)
                .small(),
        )
        .child(div().text_sm().text_color(p.muted).child(text))
}

/// The answer as markdown (bold, lists) that can be selected and copied. A picture in
/// the answer stays a plain link: a mail could make the assistant write a tracker image
/// and the view would fetch it.
pub(crate) fn answer_view(id: &'static str, text: &str) -> gpui_kit::component::text::TextView {
    let safe = without_pictures(text);
    gpui_kit::component::text::TextView::markdown(id, safe)
        .selectable(true)
        // a mail can make the assistant write a link: only what a mail link may be, never
        // file:// or a program of the system
        .on_link_click(|url, _, _, cx| match mail::format::safe_link(url) {
            Some(u) => cx.open_url(&u),
            None => tracing::info!("a link in an answer is no web or mail address, not opened"),
        })
}

/// No markdown picture and no html one either (the view reads html in markdown too, a
/// data: svg can be as big as it likes there). The tag shows as text.
fn without_pictures(text: &str) -> String {
    const TAGS: [&str; 6] = ["img", "image", "svg", "picture", "source", "video"];
    // every one: with only the last ! gone "!![" was a picture again
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '[' {
            plain.truncate(plain.trim_end_matches('!').len());
        }
        plain.push(c);
    }
    let mut out = String::with_capacity(plain.len());
    let mut rest = plain.as_str();
    while let Some(at) = rest.find('<') {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        let name = &tag[1..];
        let picture = TAGS
            .iter()
            .any(|t| name.get(..t.len()).is_some_and(|n| n.eq_ignore_ascii_case(t)));
        out.push_str(if picture { "&lt;" } else { "<" });
        rest = name;
    }
    out.push_str(rest);
    out
}

/// Stop for a running question: a real button, outlined, with a stop sign.
pub(crate) fn stop_button(id: &'static str) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Sizable as _;
    use gpui_kit::component::button::Button;
    Button::new(id)
        .icon(gpui_kit::assets::IconName::CircleStop)
        .label(tr!("Stop"))
        .small()
        .outline()
        .tooltip(tr!("Stop the assistant"))
}

impl Shell {
    /// The own instructions field, filled with what is saved.
    pub fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.settings.agents.instructions.clone();
        let area = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder(
                    tr!("For example: answer in Dutch, sign with my first name, keep it short and friendly"),
                )
        });
        area.update(cx, |st, cx| st.set_value(saved, window, cx));
        self.ai.instructions = Some(area);
        self.open_lang_settings(window, cx);
    }

    pub(crate) fn save_ai_instructions(&mut self, cx: &mut Context<Self>) {
        let Some(area) = &self.ai.instructions else {
            return;
        };
        let text = area.read(cx).value().to_string();
        self.update_settings(move |s| s.agents.instructions = text, cx);
        self.notice = Some(tr!("Instructions saved").into());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_picture_of_any_kind_in_a_answer() {
        assert_eq!(without_pictures("a ![x](http://y) b"), "a [x](http://y) b");
        assert_eq!(without_pictures("!![x](http://y) !!!!["), "[x](http://y) [");
        assert_eq!(without_pictures("<IMG src=x><svg/>"), "&lt;IMG src=x>&lt;svg/>");
        assert_eq!(without_pictures("a < b <b>é</b> <é"), "a < b <b>é</b> <é");
    }

    #[test]
    fn a_yes_for_search_words_is_no_yes_for_mail() {
        let mut s = AiState::default();
        s.allow_words("x".into());
        assert!(s.words_allowed("x") && !s.allowed("x"));
        s.allow("y".into());
        assert!(s.words_allowed("y") && s.allowed("y"));
    }

    #[test]
    fn ask_puts_the_question_in() {
        assert!(AiTask::Ask.instruction("when?").contains("when?"));
    }
}
