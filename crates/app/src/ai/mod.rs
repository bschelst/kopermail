// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The AI panel: summarize a mail, draft a reply, list what to do, or ask anything about
//! it. It uses the assistant chosen in Settings > Agents: a chat api (the key comes
//! from the keyring, only for that one call) or a command line agent. Nothing leaves
//! the machine before the user said yes once in this session.

mod busy;
mod settings_page;
mod view;

use std::collections::HashSet;

use agents::{AgentBackend, AgentProfile};
use gpui::{AppContext as _, Context, Entity, Window};
use gpui_kit::component::input::{InputEvent, InputState};

use crate::state::Shell;

/// the part of a mail that goes to the assistant, longer mails are cut
const MAX_MAIL_CHARS: usize = 20_000;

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
            Self::Summarize => "Summarize",
            Self::DraftReply => "Draft a reply",
            Self::Actions => "Action points",
            Self::Agenda => "Prepare an agenda",
            Self::Ask => "Ask",
            Self::Translate(_) => "Translate",
            Self::FreeSlot => "Find a free slot",
        }
    }

    /// The label on the calendar, where the text is a meeting.
    pub fn event_label(self) -> &'static str {
        match self {
            Self::Summarize => "Summarize meeting",
            Self::DraftReply => "Reply to organizer",
            other => other.label(),
        }
    }

    /// What is asked about an event (the calendar) in stead of a mail.
    fn event_instruction(self, question: &str) -> String {
        match self {
            Self::Summarize => "Summarize this meeting in a few short sentences: what it is \
                 about, when, who organizes it and what is expected of the attendees."
                .into(),
            Self::Agenda => "Propose a short agenda for this meeting as bullet points, with a \
                 rough time per point that fits the length of the meeting."
                .into(),
            Self::DraftReply => "Write a short, friendly mail to the organizer of this meeting, \
                 in the language of the invite. Only the text, no subject, no signature."
                .into(),
            Self::Ask => format!("Answer this question about the meeting: {question}"),
            Self::FreeSlot => "Below are my working hours, the date and time now and the times \
                 I am busy in the next 7 days. Suggest the three best free slots of 30 minutes \
                 and the three best of 60 minutes, inside the working hours and after now, the \
                 soonest first. Give each one with its day and time and a short reason."
                .into(),
            other => other.instruction(question),
        }
    }

    fn instruction(self, question: &str) -> String {
        match self {
            Self::Summarize => "Summarize this mail in a few short sentences. Mention deadlines, \
                 decisions and what is asked of the reader."
                .into(),
            Self::DraftReply => "Write a short, friendly reply to this mail, in the language of \
                 the mail. Only the text of the reply, no subject, no signature."
                .into(),
            Self::Actions => "List what the reader has to do because of this mail, as short \
                 bullet points with the deadline when there is one. Say so when nothing is asked."
                .into(),
            Self::Agenda => "Propose a short agenda for what this mail is about, as bullet \
                 points."
                .into(),
            Self::Ask => format!("Answer this question about the mail: {question}"),
            Self::Translate(i) => {
                let lang = crate::langs::LANGS
                    .get(i as usize)
                    .map_or("English", |l| l.name);
                format!(
                    "Translate this mail into {lang}. Keep the layout (paragraphs, lists). \
                     Only the translation, no remarks before or after it."
                )
            }
            // only on the calendar, but a mail with dates in it works too
            Self::FreeSlot => {
                "Suggest free moments for a meeting based on the dates in this mail.".into()
            }
        }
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
    /// the size of the page with the panel, a narrow one gets the panel under it
    pub area: crate::ui::SizeCell,
    pub busy: bool,
    /// when the question went out, for the seconds next to the spinner
    pub started: Option<std::time::Instant>,
    pub task: Option<AiTask>,
    pub answer: Option<String>,
    pub error: Option<String>,
    /// found mails of a search, a question goes about them in stead of the open mail
    pub results: Option<crate::search_ai::ResultsContext>,
    pub question: Option<Entity<InputState>>,
    /// the own instructions field on the settings page (made when the page opens)
    pub instructions: Option<Entity<gpui_kit::component::input::TextareaState>>,
    /// assistants the user said yes to for this session
    consent: HashSet<String>,
    /// a newer question drops the answer of an older one
    generation: u64,
    /// stops the running question
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// the settings form for an assistant
    pub form: Option<settings_page::ProfileForm>,
    /// result of Test per assistant id
    pub tested: std::collections::HashMap<String, Result<String, String>>,
    /// Copy was clicked at this moment: the button says "Copied" for a short while
    pub copied_at: Option<std::time::Instant>,
    /// the search field of "Translate into" on the settings page
    pub lang_search: Option<(Entity<InputState>, gpui::Subscription)>,
    /// "at most 5" under that list
    pub lang_note: Option<String>,
    /// the "Other language..." popup in the panel
    pub lang_pick: Option<(Entity<crate::langs::picker::LangPicker>, gpui::Subscription)>,
}

pub fn key_name(profile_id: &str) -> String {
    format!("ai-api-key:{profile_id}")
}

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
        "Meeting: {}\nWhen: {} until {}\nOrganiser: {}\nLocation: {}\nAttendees: {}\n\n{}",
        e.subject,
        when(e.start),
        when(e.end),
        e.organizer,
        e.location,
        people.join(", "),
        text
    )
}

/// What the assistant gets: who, what about, and the text of the mail.
pub fn mail_prompt(subject: &str, from: &str, text: &str) -> String {
    let text: String = text.chars().take(MAX_MAIL_CHARS).collect();
    format!("From: {from}\nSubject: {subject}\n\n{text}")
}

impl AiState {
    /// The user said yes for this assistant in this session.
    pub fn allowed(&self, id: &str) -> bool {
        self.consent.contains(id)
    }

    pub fn allow(&mut self, id: String) {
        self.consent.insert(id);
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

/// The fixed rules, then what the user wrote under Settings, Agents.
fn system_text(own: &str) -> String {
    if own.trim().is_empty() {
        SYSTEM.to_owned()
    } else {
        format!("{SYSTEM}\n\nThe user always wants this:\n{}", own.trim())
    }
}

/// a command line agent gets this long for one answer
const AGENT_LIMIT: std::time::Duration = std::time::Duration::from_secs(180);

const SYSTEM: &str = "You help someone with their mail. Be short and concrete. Never make up \
     facts that are not in the mail.";

/// Run one question with the chosen assistant.
/// Switches that make a command line agent answer one question fast. Without them
/// it starts the whole user setup first (hooks, plugins, mcp servers, skills) and a
/// simple question took minutes, with them it was 7 to 11 seconds. The login stays.
fn lean_args(profile: &AgentProfile) -> String {
    if profile.output == agents::OutputFormat::ClaudeStreamJson {
        // no tools and no skills: it only reads the text we give and answers
        return "--setting-sources project --strict-mcp-config --tools \"\" \
                --disable-slash-commands --effort low"
            .into();
    }
    match profile.command_program() {
        "codex" => "--ignore-user-config -c model_reasoning_effort=low".into(),
        _ => String::new(),
    }
}

async fn run(
    profile: AgentProfile,
    prompt: String,
    own: String,
    stop: tokio::sync::oneshot::Receiver<()>,
) -> Result<String, String> {
    if profile.is_command() {
        // our own action: no switches of one agent (--allowedTools is only for one of
        // them) and an empty folder to work in, there is nothing for it to read there
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let action = agents::AgentAction {
            working_dir: dir.path().display().to_string(),
            extra_args: lean_args(&profile),
        };
        let full = format!("{}\n\n{prompt}", system_text(&own));
        let plan = agents::build_invocation(&profile, &action, &full, &agents::new_session_id())
            .map_err(|e| e.to_string())?;
        prompt_fits_in_args(&plan)?;
        // only program and count of args: for the {prompt} agents one arg is the whole
        // mail. Note that such an arg is also visible for other users in ps on the
        // same machine, stdin agents dont have that
        tracing::debug!(
            "ai: start {} with {} args ({} chars asked, {})",
            plan.run.program,
            plan.run.args.len(),
            full.chars().count(),
            if plan.run.stdin.is_some() { "on stdin" } else { "as argument" }
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let t0 = std::time::Instant::now();
        // every step with its time, so a slow answer shows where the time goes. No text
        // of the mail or the answer goes in the log, only what kind of step and how long
        tokio::spawn(async move {
            let mut first = true;
            while let Some(u) = rx.recv().await {
                let ms = t0.elapsed().as_millis();
                match u {
                    agents::RunUpdate::Started(pid) => {
                        tracing::debug!("ai: +{ms} ms process {pid}")
                    }
                    // only the size: some agents (codex) write the answer, so the mail
                    // text, on stderr. That must never land in the log file
                    agents::RunUpdate::Stderr(line) => {
                        let kind = if line.trim_start().starts_with("hook:") {
                            "hook"
                        } else {
                            "line"
                        };
                        tracing::debug!("ai: +{ms} ms stderr {kind} ({} chars)", line.len());
                    }
                    agents::RunUpdate::Event(e) => {
                        let (kind, len) = match &e {
                            agents::RunEvent::Step(t) => ("step", t.len()),
                            agents::RunEvent::Text(t) => ("text", t.len()),
                            agents::RunEvent::Final(t) => ("final", t.len()),
                            agents::RunEvent::SessionId(_) => ("session", 0),
                            agents::RunEvent::Failed(t) => ("failed", t.len()),
                            agents::RunEvent::ApiRetry { .. } => ("api retry", 0),
                        };
                        if first && matches!(e, agents::RunEvent::Text(_)) {
                            first = false;
                            tracing::debug!("ai: +{ms} ms first text");
                        }
                        tracing::debug!("ai: +{ms} ms {kind} ({len} chars)");
                    }
                }
            }
        });
        let running = agents::run(plan, profile.output, tx, stop_rx);
        tokio::pin!(running);
        // a command line agent can hang (a login, a question): stopped after a while
        let out = tokio::select! {
            out = &mut running => out,
            _ = tokio::time::sleep(AGENT_LIMIT) => {
                let _ = stop_tx.send(());
                let _ = running.await;
                return Err(format!("no answer within {} seconds", AGENT_LIMIT.as_secs()));
            }
            _ = stop => {
                let _ = stop_tx.send(());
                let _ = running.await;
                return Err("stopped".into());
            }
        };
        drop(dir);
        tracing::debug!(
            "ai: done in {} ms, exit {:?}",
            t0.elapsed().as_millis(),
            out.exit_code
        );
        command_result(out.status)
    } else {
        let t0 = std::time::Instant::now();
        // stop works here too, the request is dropped then
        let system = system_text(&own);
        let out = tokio::select! {
            out = agents::complete_text(&profile, &system, &prompt) => out,
            _ = stop => return Err("stopped".into()),
        };
        tracing::debug!(
            "ai: api answer in {} ms, {}",
            t0.elapsed().as_millis(),
            if out.is_ok() { "ok" } else { "failed" }
        );
        out
    }
}

/// Linux takes at most 128 KiB in one argument (E2BIG), windows about 32 K for the
/// whole command line. Above that the start failed with a vague os error
#[cfg(windows)]
const MAX_PROMPT_ARG_BYTES: usize = 30_000;
#[cfg(not(windows))]
const MAX_PROMPT_ARG_BYTES: usize = 100_000;

/// the prompt as argument must fit, on stdin there is no limit
fn prompt_fits_in_args(plan: &agents::RunPlan) -> Result<(), String> {
    if plan.run.stdin.is_some() {
        return Ok(());
    }
    let total: usize = plan.run.args.iter().map(|a| a.len() + 1).sum();
    if total > MAX_PROMPT_ARG_BYTES {
        return Err(format!(
            "The mail is too long for this agent ({} KB, at most {} KB). Take an agent that \
             reads the question on stdin, or a chat API.",
            total / 1000,
            MAX_PROMPT_ARG_BYTES / 1000
        ));
    }
    Ok(())
}

/// what the user sees: the answer, or only the message of the failure (no debug dump)
fn command_result(status: agents::RunStatus) -> Result<String, String> {
    match status {
        agents::RunStatus::Completed { final_text } if final_text.trim().is_empty() => {
            Err("the agent gave an empty answer".into())
        }
        agents::RunStatus::Completed { final_text } => Ok(final_text),
        agents::RunStatus::Failed { message, .. } => Err(format!("the agent stopped: {message}")),
        agents::RunStatus::Stopped => Err("stopped".into()),
    }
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
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Ask something about it"));
        // Enter asks too, before it did nothing at all
        cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) && !this.ai.busy {
                this.ai_run(AiTask::Ask, cx);
            }
        })
        .detach();
        self.ai.question = Some(input);
    }

    /// the AI switch in Settings > Agents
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
            self.ai.error = Some("Pick an assistant first in Settings > Agents".into());
            cx.notify();
            return;
        };
        if !self.ai.consent.contains(&profile.id) {
            let where_to = if profile.is_command() {
                format!("the command line agent \"{}\"", profile.name)
            } else {
                format!("{} ({})", profile.name, profile.backend_label())
            };
            let id = profile.id.clone();
            let what = if task == AiTask::Ask && self.ai.results.is_some() {
                "The found mails (date, sender, subject and a short preview) go"
            } else {
                "The text of the open mail or event goes"
            };
            self.ask(
                "Send this to the assistant?",
                format!("{what} to {where_to}. It is asked once for this session."),
                "Send",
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
                    self.ai.error = Some("Open an event first".into());
                    cx.notify();
                    return;
                }
            }
        } else {
            let Some(m) = self.selected().cloned() else {
                self.ai.error = Some("Open a mail first".into());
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
            self.ai.error = Some("Type a question first".into());
            cx.notify();
            return;
        }
        let instruction = if about_results {
            format!(
                "Answer this question about the mails below, found with a search. Use only \
                 what is in the list: {question}"
            )
        } else if on_calendar && task == AiTask::Ask && calendar_wide {
            format!(
                "Answer this question about my calendar (busy times and working hours below): {question}"
            )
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
        self.ai.error = None;
        self.ai.generation += 1;
        let generation = self.ai.generation;
        let profile = with_key(profile);
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        self.ai.stop = Some(stop_tx);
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
                    Ok(Ok(text)) => s.ai.answer = Some(text.trim().to_owned()),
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
        "Thinking".to_owned()
    } else {
        format!("Thinking, {secs} s")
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
    let safe = text.replace("![", "[");
    gpui_kit::component::text::TextView::markdown(id, safe).selectable(true)
}

/// Stop for a running question: a real button, outlined, with a stop sign.
pub(crate) fn stop_button(id: &'static str) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Sizable as _;
    use gpui_kit::component::button::Button;
    Button::new(id)
        .icon(gpui_kit::assets::IconName::CircleStop)
        .label("Stop")
        .small()
        .outline()
        .tooltip("Stop the assistant")
}

impl Shell {
    /// The own instructions field, filled with what is saved.
    pub fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.settings.agents.instructions.clone();
        let area = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder(
                    "For example: answer in Dutch, sign with my first name, keep it short and friendly",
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
        self.notice = Some("Instructions saved".into());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_is_cut_and_has_the_headers() {
        let long = "x".repeat(MAX_MAIL_CHARS + 500);
        let p = mail_prompt("Hi", "Ann <a@x.org>", &long);
        assert!(p.starts_with("From: Ann <a@x.org>\nSubject: Hi\n\n"));
        assert!(p.len() < MAX_MAIL_CHARS + 100);
    }

    #[test]
    fn ask_puts_the_question_in() {
        assert!(AiTask::Ask.instruction("when?").contains("when?"));
    }

    fn plan_with(arg: &str, stdin: bool) -> agents::RunPlan {
        agents::RunPlan {
            run: agents::Invocation {
                program: "tool".into(),
                args: vec!["-p".into(), arg.into()],
                cwd: None,
                stdin: stdin.then(String::new),
            },
        }
    }

    #[test]
    fn a_too_long_prompt_as_argument_gives_a_clear_error() {
        let big = "x".repeat(MAX_PROMPT_ARG_BYTES + 10);
        let err = prompt_fits_in_args(&plan_with(&big, false)).unwrap_err();
        assert!(err.contains("too long"), "{err}");
        // on stdin any size goes
        assert!(prompt_fits_in_args(&plan_with(&big, true)).is_ok());
        assert!(prompt_fits_in_args(&plan_with("short", false)).is_ok());
    }

    #[test]
    fn the_user_sees_only_the_message_and_empty_is_an_error() {
        let failed = agents::RunStatus::Failed {
            message: "not logged in".into(),
            stderr_tail: vec!["secret tail".into()],
        };
        assert_eq!(command_result(failed), Err("the agent stopped: not logged in".into()));
        let empty = agents::RunStatus::Completed { final_text: " \n ".into() };
        assert!(command_result(empty).is_err());
        let ok = agents::RunStatus::Completed { final_text: "fine".into() };
        assert_eq!(command_result(ok), Ok("fine".into()));
        assert_eq!(command_result(agents::RunStatus::Stopped), Err("stopped".into()));
    }
}
