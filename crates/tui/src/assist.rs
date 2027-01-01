// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The AI box (i): the open mail or the selected event to the assistant of Settings >
//! Agents, the same tasks and prompts as the window app. Nothing goes out before the
//! user said yes once in this session for that assistant.

use std::collections::HashSet;
use std::time::Instant;

use agents::AgentProfile;
pub use agents::assist::Task;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph, Wrap};

use crate::actions::Write;
use crate::app::{App, InputFor, Overlay, Then, View};
use crate::engine::Msg;
use crate::text;
use crate::ui::{ACCENT, Hint, STRONG, centered, pane};

/// what the box is about
#[derive(Clone)]
enum Source {
    Mail { id: String, prompt: String },
    Event { prompt: String },
}

#[derive(Default)]
pub struct Ai {
    source: Option<Source>,
    pub busy: bool,
    started: Option<Instant>,
    task: Option<Task>,
    pub answer: Option<String>,
    pub error: Option<String>,
    scroll: u16,
    /// assistants the user said yes to in this session
    consent: HashSet<String>,
    /// a newer question drops the answer of a older one
    generation: u64,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// a typed question that waits on the yes
    waiting: String,
}

impl Ai {
    /// Other account: the open question stops, the yes stays only for this one.
    pub fn forget(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        *self = Self { generation: self.generation + 1, ..Self::default() };
    }
}

fn label(task: Task, event: bool) -> &'static str {
    match (task, event) {
        (Task::Summarize, false) => "summary",
        (Task::Summarize, true) => "summary of the meeting",
        (Task::DraftReply, false) => "draft reply",
        (Task::DraftReply, true) => "mail to the organizer",
        (Task::Actions, _) => "action points",
        (Task::Agenda, _) => "agenda",
        (Task::Ask, _) => "answer",
        (Task::Translate, _) => "translation",
        (Task::FreeSlot, _) => "free slots",
    }
}

/// The first language of "Translate into" in the settings, as a name the assistant
/// knows. Empty: english.
fn translate_into(codes: &[String]) -> String {
    let code = codes.first().map(String::as_str).unwrap_or("en");
    if let Some(name) = lang::asked(code) {
        return name.to_owned();
    }
    let name = match code.split(['-', '_']).next().unwrap_or("") {
        "en" => "English",
        "nl" => "Dutch",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "pl" => "Polish",
        "sv" => "Swedish",
        "da" => "Danish",
        "no" | "nb" => "Norwegian",
        "fi" => "Finnish",
        "cs" => "Czech",
        "tr" => "Turkish",
        "ja" => "Japanese",
        "zh" => "Chinese",
        _ => return format!("the language with code {code}"),
    };
    name.to_owned()
}

/// The profile with its api key from the keyring, only for the call.
fn with_key(mut p: AgentProfile) -> AgentProfile {
    if let agents::AgentBackend::OpenAi { api_key, .. } | agents::AgentBackend::Anthropic { api_key, .. } =
        &mut p.backend
        && let Some(k) = vault::secret_get(&agents::assist::key_name(&p.id))
    {
        *api_key = k;
    }
    p
}

impl App {
    fn chosen_ai(&self) -> Option<AgentProfile> {
        let id = self.agents.chosen.as_ref()?;
        self.agents.profiles.iter().find(|p| &p.id == id).cloned()
    }

    /// i: the box for the open mail, or the selected event on the calendar.
    pub fn open_ai(&mut self) {
        if !self.agents.enabled {
            self.status = "AI is off in Settings > AI assistants of the window app".into();
            return;
        }
        if self.chosen_ai().is_none() && !self.demo {
            self.status = "pick an assistant first in Settings > AI assistants of the window app".into();
            return;
        }
        let source = match self.view {
            View::Calendar => match self.selected_event() {
                Some(e) => Source::Event { prompt: event_prompt(e) },
                None => {
                    self.status = "select a event first".into();
                    return;
                }
            },
            _ => {
                let Some(m) = self.current_mail() else {
                    self.status = "select a mail first".into();
                    return;
                };
                // the text of the open mail, else what the list knows of it
                let body = self
                    .reading
                    .as_ref()
                    .filter(|r| r.id == m.id)
                    .and_then(|r| r.text.clone())
                    .unwrap_or_else(|| m.preview.clone());
                Source::Mail { prompt: agents::assist::mail_prompt(&m.subject, &m.from, &body), id: m.id }
            }
        };
        let same = matches!((&self.ai.source, &source),
            (Some(Source::Mail { id: a, .. }), Source::Mail { id: b, .. }) if a == b);
        if !same && !self.ai.busy {
            self.ai.answer = None;
            self.ai.error = None;
            self.ai.task = None;
        }
        self.ai.source = Some(source);
        self.overlay = Some(Overlay::Ai);
    }

    /// Keys in the AI box.
    pub fn ai_key(&mut self, code: KeyCode) -> bool {
        let event = matches!(self.ai.source, Some(Source::Event { .. }));
        if self.ai.busy {
            if matches!(code, KeyCode::Esc | KeyCode::Char('x')) {
                if let Some(s) = self.ai.stop.take() {
                    let _ = s.send(());
                }
                self.status = "stopping".into();
            }
            self.overlay = Some(Overlay::Ai);
            return true;
        }
        let task = match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.overlay = None;
                return true;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.ai.scroll = self.ai.scroll.saturating_add(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.ai.scroll = self.ai.scroll.saturating_sub(1);
                None
            }
            KeyCode::Enter if self.ai.task == Some(Task::DraftReply) && !event => {
                self.reply_with_answer();
                return true;
            }
            KeyCode::Char('s') => Some(Task::Summarize),
            KeyCode::Char('r') => Some(Task::DraftReply),
            KeyCode::Char('a') if !event => Some(Task::Actions),
            KeyCode::Char('g') if event => Some(Task::Agenda),
            KeyCode::Char('t') if !event => Some(Task::Translate),
            KeyCode::Char('?') | KeyCode::Char('/') => {
                self.status = "your question, enter asks it, esc stops".into();
                self.overlay = Some(Overlay::Input { purpose: InputFor::AiQuestion, text: String::new() });
                return true;
            }
            _ => None,
        };
        self.overlay = Some(Overlay::Ai);
        if let Some(t) = task {
            self.ai_run(t, String::new());
        }
        true
    }

    /// Asks the yes first when this assistant did not get one in this session.
    pub fn ai_run(&mut self, task: Task, question: String) {
        self.overlay = Some(Overlay::Ai);
        let profile = self.chosen_ai();
        let id = profile.as_ref().map_or_else(|| "demo".to_owned(), |p| p.id.clone());
        if !self.ai.consent.contains(&id) {
            let to = profile.as_ref().map_or("the demo assistant".to_owned(), |p| {
                if p.is_command() {
                    format!("the command line agent \"{}\"", p.name)
                } else {
                    format!("{} ({})", p.name, p.backend_label())
                }
            });
            // the question waits in the box until the yes
            self.ai.error = None;
            self.ai.task = Some(task);
            self.ai.waiting = question;
            let question = format!("The text of this mail or event goes to {to}. Send it? (asked once for this session)");
            self.overlay = Some(Overlay::Ask { question, then: Then::SendToAi(task) });
            return;
        }
        self.ai_start(task, question);
    }

    /// The yes: from now on this assistant gets questions without asking.
    pub fn ai_consented(&mut self, task: Task) {
        let id = self.chosen_ai().map_or_else(|| "demo".to_owned(), |p| p.id);
        self.ai.consent.insert(id);
        let question = std::mem::take(&mut self.ai.waiting);
        self.ai_start(task, question);
    }

    fn ai_start(&mut self, task: Task, question: String) {
        self.overlay = Some(Overlay::Ai);
        let Some(source) = self.ai.source.clone() else { return };
        let lang = translate_into(&self.agents.translate_into);
        let (instruction, text) = match &source {
            Source::Mail { prompt, .. } => (agents::assist::mail_instruction(task, &question, &lang), prompt),
            Source::Event { prompt } => (agents::assist::event_instruction(task, &question, &lang), prompt),
        };
        let prompt = format!("{instruction}\n\n---\n{text}");
        self.ai.generation += 1;
        self.ai.busy = true;
        self.ai.started = Some(Instant::now());
        self.ai.task = Some(task);
        self.ai.answer = None;
        self.ai.error = None;
        self.ai.scroll = 0;
        let generation = self.ai.generation;
        let tx = self.tx.clone();
        let Some(profile) = self.chosen_ai().filter(|_| !self.demo) else {
            // the demo has no assistant: a made-up answer, clearly one
            let answer = demo_answer(task);
            let _ = tx.send(Msg::Ai { generation, result: Ok(answer) });
            return;
        };
        // the key from the keyring here, outside the runtime (it blocks)
        let profile = with_key(profile);
        let own = self.agents.instructions.clone();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        self.ai.stop = Some(stop_tx);
        self.rt.spawn(async move {
            let result = agents::assist::run(profile, prompt, own, stop_rx).await;
            let _ = tx.send(Msg::Ai { generation, result });
        });
    }

    pub fn ai_answered(&mut self, generation: u64, result: Result<String, String>) {
        if generation != self.ai.generation {
            return;
        }
        self.ai.busy = false;
        self.ai.stop = None;
        match result {
            Ok(t) => self.ai.answer = Some(t.trim().to_owned()),
            Err(e) => self.ai.error = Some(text::one_line(&e)),
        }
    }

    /// Enter on a drafted reply: the reply in the editor with that text on top.
    fn reply_with_answer(&mut self) {
        let (Some(Source::Mail { id, .. }), Some(answer)) = (self.ai.source.clone(), self.ai.answer.clone()) else {
            return;
        };
        if self.current_mail().is_none_or(|m| m.id != id) {
            self.status = "select that mail again to reply".into();
            return;
        }
        self.overlay = None;
        self.reply_text = Some((id, answer));
        self.write(Write::Reply);
    }
}

/// What the assistant gets of a meeting: title, time, organiser, people, place, text.
fn event_prompt(e: &mail::calendar::Event) -> String {
    let when = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%a %-d %b %Y %H:%M").to_string())
            .unwrap_or_default()
    };
    let people: Vec<String> = e
        .attendees
        .iter()
        .take(50)
        .map(|a| if a.name.is_empty() { a.address.clone() } else { a.name.clone() })
        .collect();
    let text: String = e.preview.chars().take(agents::assist::MAX_MAIL_CHARS).collect();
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

fn demo_answer(task: Task) -> String {
    let body = match task {
        Task::Summarize => "Lena sends the final Q1 budget. The travel line went down a bit, the rest \
             is as agreed on Thursday. She asks you to check it before Wednesday.",
        Task::DraftReply => "Hi Lena,\n\nThanks for the final numbers. I will go through the sheet \
             and come back to you before Wednesday.\n\nAnna",
        Task::Actions => "- Check the Q1 budget sheet (before Wednesday)\n- Tell Lena if the travel line is ok",
        _ => "This is where the answer of your assistant comes.",
    };
    format!("{body}\n\n(demo: a made-up answer, no assistant was asked)")
}

/// The AI box over `area`.
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let ai = &app.ai;
    let event = matches!(ai.source, Some(Source::Event { .. }));
    let w = area.width.saturating_sub(8).min(90);
    let h = area.height.saturating_sub(4).min(26);
    let r = centered(area, w, h);
    f.render_widget(Clear, r);
    let who = app.chosen_ai().map_or_else(|| "demo".to_owned(), |p| p.name);
    let title = match ai.task {
        Some(t) => format!("AI · {} · {who}", label(t, event)),
        None => format!("AI · {who}"),
    };
    let mut lines: Vec<Line> = Vec::new();
    if ai.busy {
        let secs = ai.started.map_or(0, |s| s.elapsed().as_secs());
        let spin = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][(secs as usize * 3) % 10];
        lines.push(Line::styled(format!("{spin} the assistant is thinking… {secs} s"), Style::default().fg(ACCENT)));

    } else if let Some(e) = &ai.error {
        lines.push(Line::styled(format!("no answer: {e}"), Style::default().fg(ACCENT)));
    } else if let Some(a) = &ai.answer {
        lines.extend(a.lines().map(|l| Line::styled(l.to_owned(), Style::default().fg(STRONG))));
    } else {
        lines.push(Line::styled(
            if event { "What about this meeting?" } else { "What about this mail?" },
            Style::default().fg(STRONG).add_modifier(Modifier::BOLD),
        ));
    }
    // the tasks at the bottom, always, clickable
    let c = |k| Some(KeyCode::Char(k));
    let mut bar: Vec<Hint> = Vec::new();
    if !ai.busy {
        bar.push(("s", "summarize", c('s')));
        bar.push(("r", if event { "mail organizer" } else { "draft reply" }, c('r')));
        if event {
            bar.push(("g", "agenda", c('g')));
        } else {
            bar.push(("a", "actions", c('a')));
            bar.push(("t", "translate", c('t')));
        }
        bar.push(("?", "ask", c('?')));
        if ai.task == Some(Task::DraftReply) && ai.answer.is_some() && !event {
            bar.push(("enter", "reply with it", Some(KeyCode::Enter)));
        }
        bar.push(("esc", "close", Some(KeyCode::Esc)));
    } else {
        bar.push(("esc", "stop it", Some(KeyCode::Esc)));
    }
    let inner_h = r.height.saturating_sub(3);
    let body = Paragraph::new(lines).wrap(Wrap { trim: false });
    let rows = u16::try_from(body.line_count(r.width.saturating_sub(2))).unwrap_or(u16::MAX);
    let scroll = ai.scroll.min(rows.saturating_sub(inner_h));
    f.render_widget(pane(&title, true), r);
    let text_area = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), inner_h);
    f.render_widget(body.scroll((scroll, 0)), text_area);
    let bar_area = Rect::new(r.x + 1, r.y + r.height.saturating_sub(2), r.width.saturating_sub(2), 1);
    app.areas.box_keys = crate::ui::keys(f, bar_area, &bar, 0).0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_comes_from_the_settings() {
        assert_eq!(translate_into(&[]), "English");
        assert_eq!(translate_into(&["nl-NL".into()]), "Dutch");
        assert!(translate_into(&["nl-be".into()]).starts_with("Flemish"));
        assert!(translate_into(&["vls".into()]).starts_with("West Flemish"));
        assert_eq!(translate_into(&["xx".into()]), "the language with code xx");
    }
}
