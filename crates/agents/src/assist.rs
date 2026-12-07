// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One question about a mail or a meeting to the assistant the user picked: the fixed
//! instructions per task, the prompt, and the run itself (a chat api or a command line
//! agent). The window app and the terminal app both use this, so both ask the same.

use std::time::{Duration, Instant};

use crate::{AgentAction, AgentProfile, OutputFormat, RunEvent, RunPlan, RunStatus, RunUpdate};

/// the part of a mail that goes to the assistant, longer mails are cut
pub const MAX_MAIL_CHARS: usize = 20_000;

/// a command line agent gets this long for one answer
const AGENT_LIMIT: Duration = Duration::from_secs(180);

const SYSTEM: &str = "You help someone with their mail. Be short and concrete. Never make up \
     facts that are not in the mail.";

/// What is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Summarize,
    DraftReply,
    Actions,
    Agenda,
    Ask,
    Translate,
    FreeSlot,
}

/// The name of the api key of a assistant in the keyring.
pub fn key_name(profile_id: &str) -> String {
    format!("ai-api-key:{profile_id}")
}

/// What the assistant gets: who, what about, and the text of the mail.
pub fn mail_prompt(subject: &str, from: &str, text: &str) -> String {
    let text: String = text.chars().take(MAX_MAIL_CHARS).collect();
    format!("From: {from}\nSubject: {subject}\n\n{text}")
}

/// What is asked about a mail. `lang` is only for Translate.
pub fn mail_instruction(task: Task, question: &str, lang: &str) -> String {
    match task {
        Task::Summarize => "Summarize this mail in a few short sentences. Mention deadlines, \
             decisions and what is asked of the reader."
            .into(),
        Task::DraftReply => "Write a short, friendly reply to this mail, in the language of \
             the mail. Only the text of the reply, no subject, no signature."
            .into(),
        Task::Actions => "List what the reader has to do because of this mail, as short \
             bullet points with the deadline when there is one. Say so when nothing is asked."
            .into(),
        Task::Agenda => "Propose a short agenda for what this mail is about, as bullet points.".into(),
        Task::Ask => format!("Answer this question about the mail: {question}"),
        Task::Translate => format!(
            "Translate this mail into {lang}. Keep the layout (paragraphs, lists). \
             Only the translation, no remarks before or after it."
        ),
        // only on the calendar, but a mail with dates in it works too
        Task::FreeSlot => "Suggest free moments for a meeting based on the dates in this mail.".into(),
    }
}

/// What is asked about a meeting in stead of a mail.
pub fn event_instruction(task: Task, question: &str, lang: &str) -> String {
    match task {
        Task::Summarize => "Summarize this meeting in a few short sentences: what it is \
             about, when, who organizes it and what is expected of the attendees."
            .into(),
        Task::Agenda => "Propose a short agenda for this meeting as bullet points, with a \
             rough time per point that fits the length of the meeting."
            .into(),
        Task::DraftReply => "Write a short, friendly mail to the organizer of this meeting, \
             in the language of the invite. Only the text, no subject, no signature."
            .into(),
        Task::Ask => format!("Answer this question about the meeting: {question}"),
        Task::FreeSlot => "Below are my working hours, the date and time now and the times \
             I am busy in the next 7 days. Suggest the three best free slots of 30 minutes \
             and the three best of 60 minutes, inside the working hours and after now, the \
             soonest first. Give each one with its day and time and a short reason."
            .into(),
        other => mail_instruction(other, question, lang),
    }
}

/// The fixed rules, then what the user wrote under Settings, Agents.
pub fn system_text(own: &str) -> String {
    if own.trim().is_empty() {
        SYSTEM.to_owned()
    } else {
        format!("{SYSTEM}\n\nThe user always wants this:\n{}", own.trim())
    }
}

/// Switches that make a command line agent answer one question fast. Without them
/// it starts the whole user setup first (hooks, plugins, mcp servers, skills) and a
/// simple question took minutes, with them it was 7 to 11 seconds. The login stays.
fn lean_args(profile: &AgentProfile) -> String {
    if profile.output == OutputFormat::ClaudeStreamJson {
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

/// Run one question with `profile` (its api key already filled in). `own` are the own
/// instructions of the user, `stop` ends it early.
pub async fn run(
    profile: AgentProfile,
    prompt: String,
    own: String,
    stop: tokio::sync::oneshot::Receiver<()>,
) -> Result<String, String> {
    if profile.is_command() {
        run_command(profile, prompt, own, stop).await
    } else {
        let t0 = Instant::now();
        // stop works here too, the request is dropped then
        let system = system_text(&own);
        let out = tokio::select! {
            out = crate::complete_text(&profile, &system, &prompt) => out,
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

async fn run_command(
    profile: AgentProfile,
    prompt: String,
    own: String,
    stop: tokio::sync::oneshot::Receiver<()>,
) -> Result<String, String> {
    // our own action: no switches of one agent (--allowedTools is only for one of
    // them) and an empty folder to work in, there is nothing for it to read there
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let action = AgentAction {
        working_dir: dir.path().display().to_string(),
        extra_args: lean_args(&profile),
    };
    let full = format!("{}\n\n{prompt}", system_text(&own));
    let plan = crate::build_invocation(&profile, &action, &full, &crate::new_session_id())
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
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let t0 = Instant::now();
    tokio::spawn(log_steps(rx, t0));
    let running = crate::run(plan, profile.output, tx, stop_rx);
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
    tracing::debug!("ai: done in {} ms, exit {:?}", t0.elapsed().as_millis(), out.exit_code);
    command_result(out.status)
}

/// Every step with its time, so a slow answer shows where the time goes. No text of
/// the mail or the answer goes in the log, only what kind of step and how long.
async fn log_steps(mut rx: tokio::sync::mpsc::UnboundedReceiver<RunUpdate>, t0: Instant) {
    let mut first = true;
    while let Some(u) = rx.recv().await {
        let ms = t0.elapsed().as_millis();
        match u {
            RunUpdate::Started(pid) => tracing::debug!("ai: +{ms} ms process {pid}"),
            // only the size: some agents (codex) write the answer, so the mail
            // text, on stderr. That must never land in the log file
            RunUpdate::Stderr(line) => {
                let kind = if line.trim_start().starts_with("hook:") { "hook" } else { "line" };
                tracing::debug!("ai: +{ms} ms stderr {kind} ({} chars)", line.len());
            }
            RunUpdate::Event(e) => {
                let (kind, len) = match &e {
                    RunEvent::Step(t) => ("step", t.len()),
                    RunEvent::Text(t) => ("text", t.len()),
                    RunEvent::Final(t) => ("final", t.len()),
                    RunEvent::SessionId(_) => ("session", 0),
                    RunEvent::Failed(t) => ("failed", t.len()),
                    RunEvent::ApiRetry { .. } => ("api retry", 0),
                };
                if first && matches!(e, RunEvent::Text(_)) {
                    first = false;
                    tracing::debug!("ai: +{ms} ms first text");
                }
                tracing::debug!("ai: +{ms} ms {kind} ({len} chars)");
            }
        }
    }
}

/// Linux takes at most 128 KiB in one argument (E2BIG), windows about 32 K for the
/// whole command line. Above that the start failed with a vague os error
#[cfg(windows)]
const MAX_PROMPT_ARG_BYTES: usize = 30_000;
#[cfg(not(windows))]
const MAX_PROMPT_ARG_BYTES: usize = 100_000;

/// the prompt as argument must fit, on stdin there is no limit
fn prompt_fits_in_args(plan: &RunPlan) -> Result<(), String> {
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
fn command_result(status: RunStatus) -> Result<String, String> {
    match status {
        RunStatus::Completed { final_text } if final_text.trim().is_empty() => {
            Err("the agent gave an empty answer".into())
        }
        RunStatus::Completed { final_text } => Ok(final_text),
        RunStatus::Failed { message, .. } => Err(format!("the agent stopped: {message}")),
        RunStatus::Stopped => Err("stopped".into()),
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
        assert!(mail_instruction(Task::Ask, "when?", "").contains("when?"));
        assert!(mail_instruction(Task::Translate, "", "Dutch").contains("Dutch"));
        assert!(event_instruction(Task::Agenda, "", "").contains("meeting"));
    }

    fn plan_with(arg: &str, stdin: bool) -> RunPlan {
        RunPlan {
            run: crate::Invocation {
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
        let failed = RunStatus::Failed { message: "not logged in".into(), stderr_tail: vec!["secret tail".into()] };
        assert_eq!(command_result(failed), Err("the agent stopped: not logged in".into()));
        let empty = RunStatus::Completed { final_text: " \n ".into() };
        assert!(command_result(empty).is_err());
        let ok = RunStatus::Completed { final_text: "fine".into() };
        assert_eq!(command_result(ok), Ok("fine".into()));
        assert_eq!(command_result(RunStatus::Stopped), Err("stopped".into()));
    }
}
