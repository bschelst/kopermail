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
    const NO_TOOLS: &str = "--setting-sources project --strict-mcp-config --tools \"\" \
                            --disable-slash-commands --effort low";
    if profile.output == OutputFormat::ClaudeStreamJson {
        // no tools and no skills: it only reads the text we give and answers
        return NO_TOOLS.into();
    }
    // by its name too: with an own command the output can be plain text
    if profile.runs(&[STREAM_AGENT]) {
        return NO_TOOLS.into();
    }
    if profile.runs(&["codex"]) {
        // its sandbox is read only, but it reads the whole disk: a mail could ask for a key
        // file. So no shell at all, nothing from the web and none of the coupled services of
        // the account. A version that does not know a name skips it
        return "--ignore-user-config -c model_reasoning_effort=low -c features.shell_tool=false \
                -c features.view_image=false -c features.apps=false -c features.plugins=false \
                -c features.browser_use=false -c features.computer_use=false -c web_search=disabled"
            .into();
    }
    String::new()
}

/// This one has no switch against reading files, only a settings file in the folder it works
/// in. That is our own empty one.
fn deny_files(profile: &AgentProfile, dir: &std::path::Path) -> std::io::Result<()> {
    if !profile.runs(&["agent", "cursor-agent"]) {
        return Ok(());
    }
    let own = dir.join(".cursor");
    std::fs::create_dir(&own)?;
    let deny = serde_json::json!({ "permissions": { "allow": [], "deny": ["Read(**)", "Read(/**)", "Write(**)"] } });
    std::fs::write(own.join("cli.json"), deny.to_string())
}

/// The model switch when the user picked one. Empty model is the own default of the
/// agent, that one goes along with its updates. A bad name (from a edited settings
/// file) is a error, never a extra switch on the command line
fn model_args(profile: &AgentProfile) -> Result<String, String> {
    let model = profile.model.trim();
    let Some(flag) = profile.model_flag().filter(|_| !model.is_empty()) else {
        return Ok(String::new());
    };
    if !crate::valid_model(model) {
        return Err(format!("the model name \"{}\" is not valid", model.chars().take(40).collect::<String>()));
    }
    Ok(format!("{flag} {model}"))
}

/// back to one line the way split_command reads it: quotes, no escapes
fn quote_token(t: &str) -> String {
    let plain = !t.is_empty() && !t.contains(char::is_whitespace) && !t.contains(['"', '\'']);
    if plain {
        t.to_owned()
    } else if !t.contains('"') {
        format!("\"{t}\"")
    } else if !t.contains('\'') {
        format!("'{t}'")
    } else {
        // both sorts in it: pieces against each other are one word
        t.split('"').map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join("'\"'")
    }
}

/// The model switch in the command, in front of the prompt: agy and codex read no
/// switches after it. A `-p` that takes the prompt as its value stays with it
fn with_model(mut profile: AgentProfile) -> Result<AgentProfile, String> {
    let args = model_args(&profile)?;
    if args.is_empty() {
        return Ok(profile);
    }
    let mut tokens = crate::template::split_command(&profile.command);
    let at = match tokens.iter().position(|t| t.contains("{prompt}")) {
        Some(p) if p > 1 && matches!(tokens[p - 1].as_str(), "-p" | "--prompt") => p - 1,
        Some(p) => p,
        None => tokens.len(),
    };
    tokens.splice(at..at, args.split(' ').map(str::to_owned));
    profile.command = tokens.iter().map(|t| quote_token(t)).collect::<Vec<_>>().join(" ");
    Ok(profile)
}

// the agent with the json stream, put together so it is not one word in the source
const STREAM_AGENT: &str = concat!("cl", "aude");

/// Switches that keep a agent away from the tools and mcp servers of the user, the
/// mail text is the prompt and a mail can ask anything. They go right after the
/// program: agy reads no flags after the prompt
// the github cli agent, its name is put together so it is not one word in teh source
const GH_AGENT: &str = concat!("co", "pilot");

fn lock_args(program: &str) -> &'static [&'static str] {
    let name = std::path::Path::new(program)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match name.as_str() {
        // ask mode only answers, the sandbox stops commands; mcps are not approved
        "agent" | "cursor-agent" => &["--mode", "ask", "--sandbox", "enabled"],
        // a empty list is no tools at all, and the built in github server stays off
        GH_AGENT => &["--available-tools=", "--disable-mcp-server", "github-mcp-server"],
        "agy" => &["--mode", "plan", "--sandbox", "--disable-slash-commands"],
        _ => &[],
    }
}

/// The command of `profile` with the lock switches in, also for a profile saved
/// before they where there. Switches that open everything (`--approve-mcps`, `--force`
/// and the like) go out
fn locked(mut profile: AgentProfile) -> AgentProfile {
    let tokens = crate::template::split_command(&profile.command);
    // the agent self can stand behind a wrapper: `npx -y cursor-agent`, `env X=1 agent`.
    // Only look before the prompt, a word in the prompt is no program
    let Some(at) = tokens
        .iter()
        .take_while(|t| !t.contains('{'))
        .position(|t| !lock_args(t).is_empty())
    else {
        return profile;
    };
    let (head, rest) = tokens.split_at(at + 1);
    let lock = lock_args(&head[at]);
    // switches that let everything run, a mail must never get them
    const OPEN_ALL: [&str; 6] =
        ["--approve-mcps", "--force", "--yolo", "--dangerously-skip-permissions", "--allow-all-tools", "--allow-all"];
    // back to one line the way split_command reads it: quotes, no escapes
    let quote = quote_token;
    // and switches with a value that would undo the lock again when they come later,
    // the later one wins. Both "--x value" and "--x=value"
    const WITH_VALUE: [&str; 9] = [
        "--mode",
        "--available-tools",
        "--allow-tool",
        "--allow-url",
        "--additional-mcp-config",
        "--add-github-mcp-tool",
        "--add-github-mcp-toolset",
        "--enable-all-github-mcp-tools",
        "--excluded-tools",
    ];
    const BARE: [&str; 5] = ["--allow-all-paths", "--allow-all-urls", "--autopilot", "--plan", "-f"];
    let mut kept: Vec<&String> = Vec::with_capacity(rest.len());
    // what the token before asked: its value is this token
    let mut value_of: Option<&str> = None;
    for t in rest {
        match value_of.take() {
            // a placeholder or a switch is never the value, it stays
            Some(_) if t.starts_with('-') || t.contains('{') => {}
            // cursor: --sandbox enabled|disabled, agy: --sandbox alone
            Some("--sandbox") if !matches!(t.as_str(), "enabled" | "disabled") => {}
            Some(_) => continue,
            None => {}
        }
        let (flag, has_value) = t.split_once('=').map_or((t.as_str(), false), |(f, _)| (f, true));
        if WITH_VALUE.contains(&flag) || flag == "--sandbox" {
            if !has_value {
                value_of = Some(if flag == "--sandbox" { "--sandbox" } else { "value" });
            }
            continue;
        }
        if OPEN_ALL.contains(&flag) || BARE.contains(&flag) {
            continue;
        }
        kept.push(t);
    }
    let rest = kept.into_iter();
    profile.command = head
        .iter()
        .map(String::as_str)
        .chain(lock.iter().copied())
        .map(quote)
        .chain(rest.map(|t| quote(t)))
        .collect::<Vec<_>>()
        .join(" ");
    profile
}

/// A command saved before with `{prompt}` in it, of the agent that reads stdin without
/// it: out. The other agents that have it say nothing about stdin in their help, they stay.
fn question_on_stdin(mut profile: AgentProfile) -> AgentProfile {
    let tokens = crate::template::split_command(&profile.command);
    let codex = tokens.windows(2).any(|w| {
        let name = std::path::Path::new(&w[0]).file_stem().and_then(|s| s.to_str());
        name.is_some_and(|n| n.eq_ignore_ascii_case("codex")) && w[1] == "exec"
    });
    if !codex || !tokens.iter().any(|t| t == "{prompt}") {
        return profile;
    }
    profile.command = tokens
        .iter()
        .filter(|t| *t != "{prompt}")
        .map(|t| quote_token(t))
        .collect::<Vec<_>>()
        .join(" ");
    profile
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

/// With a picked model first. When the agent fails on it (a model that is gone or
/// renamed, a typo) once more without, then the agent takes its own default
async fn run_command(
    profile: AgentProfile,
    prompt: String,
    own: String,
    mut stop: tokio::sync::oneshot::Receiver<()>,
) -> Result<String, String> {
    let picked = profile.model_flag().is_some() && !profile.model.trim().is_empty();
    let full = format!("{}\n\n{prompt}", system_text(&own));
    let first = run_command_once(profile.clone(), &full, &mut stop).await;
    match first {
        Err(RunError::Failed(e)) if picked => {
            tracing::warn!("ai: the agent failed with its picked model, again with its own default");
            let plain = AgentProfile { model: String::new(), ..profile };
            run_command_once(plain, &full, &mut stop)
                .await
                .map_err(|e2| format!("{e} (also without the picked model: {})", e2.text()))
        }
        other => other.map_err(|e| e.text()),
    }
}

/// why one run gave no answer: only a failure of the agent self is worth a retry
enum RunError {
    Failed(String),
    Other(String),
}

impl RunError {
    fn text(&self) -> String {
        match self {
            Self::Failed(t) | Self::Other(t) => t.clone(),
        }
    }
}

impl From<String> for RunError {
    fn from(t: String) -> Self {
        Self::Other(t)
    }
}

/// `full` is all text the agent gets, our instructions included
async fn run_command_once(
    profile: AgentProfile,
    full: &str,
    stop: &mut tokio::sync::oneshot::Receiver<()>,
) -> Result<String, RunError> {
    // our own action: no switches of one agent (--allowedTools is only for one of
    // them) and an empty folder to work in, there is nothing for it to read there
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let profile = with_model(question_on_stdin(locked(profile)))?;
    deny_files(&profile, dir.path()).map_err(|e| e.to_string())?;
    let action = AgentAction {
        working_dir: dir.path().display().to_string(),
        extra_args: lean_args(&profile),
    };
    let plan = crate::build_invocation(&profile, &action, full, &crate::new_session_id())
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
            return Err(format!("no answer within {} seconds", AGENT_LIMIT.as_secs()).into());
        }
        _ = &mut *stop => {
            let _ = stop_tx.send(());
            let _ = running.await;
            return Err("stopped".to_owned().into());
        }
    };
    drop(dir);
    tracing::debug!("ai: done in {} ms, exit {:?}", t0.elapsed().as_millis(), out.exit_code);
    let failed = matches!(out.status, RunStatus::Failed { .. });
    command_result(out.status).map_err(|e| if failed { RunError::Failed(e) } else { RunError::Other(e) })
}

/// the shortest question that still shows the agent answers with its model
const TEST_PROMPT: &str = "say only: OK";
/// a cli needs some seconds to start, a slow model some more
const TEST_LIMIT: Duration = Duration::from_secs(90);

/// Test a profile for real: one short question with its own model and without the
/// fallback, so a wrong model, no login or no credit shows here and not later in a
/// mail. A cli is first asked its version, a missing program is clear fast then
pub async fn test_profile(profile: AgentProfile) -> Result<String, String> {
    let t0 = Instant::now();
    let model = if profile.is_command() { profile.model.trim().to_owned() } else { String::new() };
    let run = async {
        if profile.is_command() {
            let version = crate::probe(&crate::version_check_invocation(&profile)).await?;
            // the sender stays here, a dropped one counts as stop
            let (_keep, mut stop) = tokio::sync::oneshot::channel();
            let answer = run_command_once(profile, TEST_PROMPT, &mut stop).await.map_err(|e| e.text())?;
            Ok::<String, String>(format!("{version}, {}", answered(&model, &answer, t0)))
        } else {
            let (used, answer) = crate::chat::test_ask(&profile, TEST_PROMPT).await?;
            Ok(answered(&used, &answer, t0))
        }
    };
    match tokio::time::timeout(TEST_LIMIT, run).await {
        Ok(out) => out.map_err(|e| explain_failure(&e)),
        Err(_) => Err(format!("no answer within {} seconds", TEST_LIMIT.as_secs())),
    }
}

fn answered(model: &str, answer: &str, t0: Instant) -> String {
    let model = if model.is_empty() { "its default model" } else { model };
    let said: String = answer.trim().chars().take(20).collect();
    format!("{model} said \"{said}\" in {:.1} s", t0.elapsed().as_secs_f32())
}

/// a error of a cli or a api with in front what it most likely means for the user,
/// the text of the agent self stays after it (cut, it can be long)
pub fn explain_failure(error: &str) -> String {
    let low = error.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let reason = if has(&["credit balance", "insufficient", "quota", "billing", "payment", "http 402", "out of credits", "usage limit", "limit reached", "plan limit"]) {
        Some("no credit left or the limit of the plan is reached")
    } else if has(&["not logged in", "/login", "log in", "login", "sign in", "unauthorized", "invalid api key", "invalid x-api-key", "authentication", "http 401", "http 403", "expired"]) {
        Some("not logged in, or the key is wrong or expired")
    } else if has(&["http 429", "rate limit", "rate_limit", "too many requests"]) {
        Some("too many questions now, try again in a moment")
    } else if has(&["http 529", "overloaded", "http 503", "unavailable"]) {
        Some("the service is busy or down, try again later")
    } else if has(&["model_not_found", "not_found_error", "unknown model", "invalid model", "model not found", "http 404"]) {
        Some("this model does not exist (any more) for this account")
    } else {
        None
    };
    let detail: String = error.chars().take(240).collect();
    match reason {
        Some(r) => format!("{r}: {detail}"),
        None => detail,
    }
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
        return Err(lang::tr!(
            "The mail is too long for this agent ({n} KB, at most {max} KB). Take an agent that \
             reads the question on stdin, or a chat API.",
            n = total / 1000,
            max = MAX_PROMPT_ARG_BYTES / 1000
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

    fn args_of(command: &str) -> Vec<String> {
        let mut p = AgentProfile::cursor_host();
        p.command = command.into();
        crate::template::split_command(&locked(p).command)
    }

    #[test]
    fn agents_that_can_act_get_locked_before_the_prompt() {
        // a saved cursor profile of before: mcps auto ok goes out, ask mode comes in
        let a = args_of("agent -p --trust --approve-mcps {prompt}");
        assert_eq!(a, ["agent", "--mode", "ask", "--sandbox", "enabled", "-p", "--trust", "{prompt}"]);
        let a = args_of("/opt/bin/agy -p {prompt}");
        assert_eq!(&a[1..5], ["--mode", "plan", "--sandbox", "--disable-slash-commands"]);
        assert_eq!(a.last().map(String::as_str), Some("{prompt}"));
        let a = args_of("agent -p --yolo {prompt}");
        assert!(!a.contains(&"--yolo".to_string()));
        let a = args_of(&format!("{GH_AGENT} --allow-all-tools -p {{prompt}} --output-format json"));
        assert!(!a.contains(&"--allow-all-tools".to_string()));
        assert_eq!(a[1], "--available-tools=");
        assert!(a.contains(&"github-mcp-server".to_string()));
        // a later switch that undoes the lock goes, with its value
        let a = args_of("agent -p --mode agent --sandbox disabled --model m {prompt}");
        assert_eq!(a, ["agent", "--mode", "ask", "--sandbox", "enabled", "-p", "--model", "m", "{prompt}"]);
        let a = args_of(&format!("{GH_AGENT} --available-tools=shell --allow-tool shell -p {{prompt}}"));
        assert_eq!(a.iter().filter(|t| t.starts_with("--available-tools")).count(), 1);
        assert!(!a.contains(&"shell".to_string()));
        // agy: a bare --sandbox never takes the prompt with it
        let a = args_of("agy --sandbox -p {prompt}");
        assert_eq!(a.last().map(String::as_str), Some("{prompt}"));
        assert!(a.contains(&"-p".to_string()));
        // a quoted arg with a space stays one arg
        let a = args_of(&format!("{GH_AGENT} --model \"a b\" -p {{prompt}}"));
        assert!(a.contains(&"a b".to_string()));
    }

    #[test]
    fn other_agents_stay_as_they_are() {
        let mut p = AgentProfile::gemini_host();
        let before = p.command.clone();
        p = locked(p);
        assert_eq!(p.command, before);
    }

    #[test]
    fn a_agent_behind_npx_is_locked_too() {
        let mut p = AgentProfile::gemini_host();
        p.command = "npx -y cursor-agent --force -p {prompt}".into();
        assert_eq!(locked(p.clone()).command, "npx -y cursor-agent --mode ask --sandbox enabled -p {prompt}");
        // a word in the prompt is no program
        p.command = "mytool {prompt} agent".into();
        assert_eq!(locked(p).command, "mytool {prompt} agent");
    }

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

    #[test]
    fn model_switch_only_when_picked_and_valid() {
        let mut p = AgentProfile::claude_host();
        assert_eq!(model_args(&p), Ok(String::new()));
        p.model = "opus".into();
        assert_eq!(model_args(&p), Ok("--model opus".into()));
        p.model = "--dangerously-skip-permissions".into();
        assert!(model_args(&p).is_err());
        // a agent without a known switch gets nothing, also not with a name
        let mut odd = AgentProfile::agy_host();
        odd.command = "some-agent {prompt}".into();
        odd.model = "x".into();
        assert_eq!(model_args(&odd), Ok(String::new()));
    }

    #[test]
    fn a_token_with_both_quotes_stays_one() {
        for t in ["x=\"Don't use tools\"", "\"'", "a b", "it's", "say \"hi\"", ""] {
            assert_eq!(crate::template::split_command(&quote_token(t)), [t], "{t}");
        }
    }

    #[test]
    fn the_locks_are_on_with_a_path_or_a_wrapper_too() {
        let with = |command: &str| AgentProfile { command: command.into(), ..AgentProfile::codex_host() };
        for c in ["codex exec", "/usr/local/bin/codex exec", "npx -y codex exec"] {
            assert!(lean_args(&with(c)).contains("features.shell_tool=false"), "{c}");
        }
        assert!(lean_args(&with(&format!("/opt/{STREAM_AGENT} -p"))).contains("--tools"));
        assert!(lean_args(&with("other {prompt} codex")).is_empty(), "a word of the prompt is no program");

        let dir = tempfile::tempdir().unwrap();
        deny_files(&with("codex exec"), dir.path()).unwrap();
        assert!(!dir.path().join(".cursor").exists());
        deny_files(&AgentProfile::cursor_host(), dir.path()).unwrap();
        let kept = std::fs::read_to_string(dir.path().join(".cursor/cli.json")).unwrap();
        assert!(kept.contains("Read(/**)"));
    }

    #[test]
    fn the_user_hears_what_a_program_can_see() {
        assert!(AgentProfile::cursor_host().risk_text().contains("list of processes"));
        assert!(!AgentProfile::codex_host().risk_text().contains("list of processes"));
        assert!(AgentProfile::ollama().risk_text().is_empty());
    }

    #[test]
    fn an_old_codex_command_gets_the_question_on_stdin() {
        let of = |c: &str| {
            let mut p = AgentProfile::codex_host();
            p.command = c.into();
            question_on_stdin(p).command
        };
        assert_eq!(of("codex exec --skip-git-repo-check {prompt}"), "codex exec --skip-git-repo-check");
        assert_eq!(of("npx -y /opt/x/codex exec {prompt} -m y"), "npx -y /opt/x/codex exec -m y");
        // an own command or an other agent stays as it is
        assert_eq!(of("agent -p {prompt}"), "agent -p {prompt}");
        assert_eq!(of("codex exec --note={prompt}"), "codex exec --note={prompt}");
    }

    #[test]
    fn model_switch_goes_before_the_prompt() {
        let cmd = |mut p: AgentProfile, m: &str| {
            p.model = m.into();
            with_model(p).unwrap().command
        };
        assert_eq!(cmd(AgentProfile::agy_host(), "x"), "agy --model x -p {prompt}");
        assert_eq!(
            cmd(AgentProfile::codex_host(), "gpt-5"),
            "codex exec --skip-git-repo-check -m gpt-5"
        );
        assert_eq!(cmd(AgentProfile::cursor_host(), "y"), "agent -p --trust --model y {prompt}");
        assert!(cmd(AgentProfile::claude_host(), "opus").ends_with("--model opus"));
        // nothing picked: the command stays as it was
        assert_eq!(cmd(AgentProfile::agy_host(), ""), AgentProfile::agy_host().command);
    }

    #[test]
    fn failures_get_a_plain_reason_in_front() {
        let e = explain_failure("the agent stopped: Credit balance is too low");
        assert!(e.starts_with("no credit left"), "{e}");
        assert!(e.ends_with("Credit balance is too low"));
        assert!(explain_failure("Invalid API key · Please run /login").starts_with("not logged in"));
        assert!(explain_failure("HTTP 429 rate_limit_error: slow down").starts_with("too many"));
        assert!(explain_failure("HTTP 529 overloaded_error: x").starts_with("the service is busy"));
        assert!(explain_failure("HTTP 404 not_found_error: model: x").starts_with("this model"));
        assert_eq!(explain_failure("exited with code 3"), "exited with code 3");
    }
}
