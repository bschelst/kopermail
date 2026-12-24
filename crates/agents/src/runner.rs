// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use crate::capped::{CappedLines, Line, MAX_LINE, MAX_OUTPUT, MAX_PROBE, read_capped};
use crate::invocation::{Invocation, RunPlan};
use crate::parse::{OutputParser, RunEvent};
use crate::profile::OutputFormat;

const STDERR_TAIL_LINES: usize = 20;
/// a stderr line for the screen, longer ones are dropped
const MAX_STDERR_LINE: usize = 64 * 1024;
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
#[cfg(windows)]
const STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// after the agent itself ended, this long for the last lines. A helper that a hook
/// started in the background can keep the pipe open for ever, we do not wait on that
const DRAIN_AFTER_EXIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunUpdate {
    Event(RunEvent),
    Stderr(String),
    Started(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunStatus {
    Completed {
        final_text: String,
    },
    Failed {
        message: String,
        stderr_tail: Vec<String>,
    },
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOutcome {
    pub status: RunStatus,
    pub exit_code: Option<i32>,
}

fn resolved(invocation: &Invocation) -> PathBuf {
    let raw = &invocation.program;
    crate::catalog::resolve_program(raw).unwrap_or_else(|| {
        // not found: a path stays the one from here, not one in the folder of the child
        let is_path = raw.contains('/') || raw.contains('\\');
        let here = is_path.then(|| std::path::absolute(raw).ok()).flatten();
        here.unwrap_or_else(|| PathBuf::from(raw))
    })
}

fn command_for(invocation: &Invocation) -> Command {
    let mut command = Command::new(resolved(invocation));
    command.args(&invocation.args);
    if let Some(cwd) = &invocation.cwd {
        command.current_dir(cwd);
    }
    // same dirs in the same order as where we looked for the program self
    if let Ok(joined) = std::env::join_paths(crate::catalog::candidate_dirs()) {
        command.env("PATH", joined);
    }
    command.kill_on_drop(true);
    // its own process group, so a stop or timeout can take the helpers along (node
    // wrappers start a few). Kill_on_drop only gets the direct child
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

/// A .cmd/.bat shim (what npm installs on windows) goes through cmd.exe, and the std
/// lib refuses args it can not quote safe there (newlines, quotes in the prompt).
/// The prompt can not go on stdin in a general way: per agent the flag for that is
/// different (copilot -p needs a value). So we stop early with a clear message, the
/// user can point the command to the real .exe or `node <script>` in stead.
pub(crate) fn batch_shim_refusal(program: &std::path::Path, args: &[String]) -> Option<String> {
    let is_shim = program
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    let risky = args
        .iter()
        .any(|arg| arg.contains(['\n', '\r', '"', '%']) || arg.len() > 8 * 1024);
    (is_shim && risky).then(|| {
        format!(
            "{} is a .cmd shim and can not take this prompt as argument. Use the real \
             program (.exe, or node with the script) in the agent command",
            program.display()
        )
    })
}

#[cfg(windows)]
fn taskkill_tree(process_id: u32) -> Invocation {
    Invocation {
        program: "taskkill".to_string(),
        args: ["/PID", &process_id.to_string(), "/T", "/F"]
            .map(String::from)
            .to_vec(),
        cwd: None,
        stdin: None,
    }
}

fn failed(message: String, stderr_tail: Vec<String>, exit_code: Option<i32>) -> RunOutcome {
    RunOutcome {
        status: RunStatus::Failed {
            message,
            stderr_tail,
        },
        exit_code,
    }
}

/// runs a helper (taskkill) without output, killed when it takes too long
#[cfg(windows)]
async fn run_quietly(invocation: &Invocation) {
    let mut command = command_for(invocation);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = command.spawn()
        && tokio::time::timeout(STOP_TIMEOUT, child.wait())
            .await
            .is_err()
    {
        let _ = child.kill().await;
    }
}

fn snapshot(tail: &Mutex<VecDeque<String>>) -> Vec<String> {
    tail.lock()
        .map(|lines| lines.iter().cloned().collect())
        .unwrap_or_default()
}

pub async fn run(
    plan: RunPlan,
    format: OutputFormat,
    events: mpsc::UnboundedSender<RunUpdate>,
    mut stop: oneshot::Receiver<()>,
) -> RunOutcome {
    if let Some(message) = batch_shim_refusal(&resolved(&plan.run), &plan.run.args) {
        return failed(message, Vec::new(), None);
    }
    let mut command = command_for(&plan.run);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return failed(
                format!("cannot start {}: {error}", plan.run.program),
                Vec::new(),
                None,
            );
        }
    };
    if let Some(process_id) = child.id() {
        let _ = events.send(RunUpdate::Started(process_id));
    }
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return failed(
            "cannot attach to the process pipes".to_string(),
            Vec::new(),
            None,
        );
    };

    let prompt = plan.run.stdin.clone();
    let stdin_task = tokio::spawn(async move {
        let mut stdin = stdin;
        if let Some(prompt) = prompt {
            let _ = stdin.write_all(prompt.as_bytes()).await;
        }
        let _ = stdin.shutdown().await;
    });

    let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
    let mut stderr_task = {
        let stderr_tail = Arc::clone(&stderr_tail);
        let events = events.clone();
        tokio::spawn(async move {
            let mut lines = CappedLines::new(BufReader::new(stderr), MAX_STDERR_LINE, MAX_OUTPUT);
            while let Ok(Some(line)) = lines.next_line().await {
                // past the limit we still read (else the agent blocks), but show no more
                let Line::Text(line) = line else { continue };
                if lines.total > MAX_OUTPUT {
                    continue;
                }
                if let Ok(mut tail) = stderr_tail.lock() {
                    if tail.len() == STDERR_TAIL_LINES {
                        tail.pop_front();
                    }
                    tail.push_back(line.clone());
                }
                let _ = events.send(RunUpdate::Stderr(line));
            }
        })
    };

    let mut parser = OutputParser::new(format);
    let mut final_text: Option<String> = None;
    let mut failure_message: Option<String> = None;
    let mut stdout_lines = CappedLines::new(BufReader::new(stdout), MAX_LINE, MAX_OUTPUT);
    let mut stop_armed = true;
    // Some(code) once the agent process is gone, then a short drain and done
    let mut exited: Option<Option<i32>> = None;
    let mut drain_until: Option<tokio::time::Instant> = None;

    let mut handle_events = |parsed: Vec<RunEvent>| {
        for event in parsed {
            match &event {
                RunEvent::Final(text) => final_text = Some(text.clone()),
                RunEvent::Failed(message) => failure_message = Some(message.clone()),
                _ => {}
            }
            let _ = events.send(RunUpdate::Event(event));
        }
    };

    loop {
        tokio::select! {
            stop_result = &mut stop, if stop_armed => {
                if stop_result.is_ok() {
                    if let Some(process_id) = child.id() {
                        kill_tree(process_id).await;
                    }
                    let _ = child.kill().await;
                    stdin_task.abort();
                    stderr_task.abort();
                    return RunOutcome { status: RunStatus::Stopped, exit_code: None };
                }
                stop_armed = false;
            }
            status = child.wait(), if exited.is_none() => {
                exited = Some(status.ok().and_then(|status| status.code()));
                drain_until = Some(tokio::time::Instant::now() + DRAIN_AFTER_EXIT);
            }
            _ = tokio::time::sleep_until(drain_until.unwrap_or_else(tokio::time::Instant::now)),
                if drain_until.is_some() => break,
            line = stdout_lines.next_line() => match line {
                Ok(Some(_)) if stdout_lines.total > MAX_OUTPUT => {
                    // a agent that does not stop talking: stop it, like the stop button
                    tracing::warn!("agent output over {MAX_OUTPUT} bytes, stopped");
                    if let Some(process_id) = child.id() {
                        kill_tree(process_id).await;
                    }
                    let _ = child.kill().await;
                    stdin_task.abort();
                    stderr_task.abort();
                    return failed(
                        format!("stopped, the agent wrote more as {} MB", MAX_OUTPUT >> 20),
                        snapshot(&stderr_tail),
                        None,
                    );
                }
                Ok(Some(Line::Text(line))) => handle_events(parser.feed(&line)),
                Ok(Some(Line::Skipped)) => {
                    tracing::warn!("agent line too long or no utf-8, skipped");
                }
                _ => break,
            }
        }
    }
    handle_events(parser.finish());

    let exit_code = match exited {
        Some(code) => code,
        None => child.wait().await.ok().and_then(|status| status.code()),
    };
    let _ = stdin_task.await;
    // same story for stderr: a pipe held open by a helper must not keep us here
    if tokio::time::timeout(DRAIN_AFTER_EXIT, &mut stderr_task)
        .await
        .is_err()
    {
        stderr_task.abort();
    }
    let tail = snapshot(&stderr_tail);

    match (exit_code, final_text) {
        (Some(0), Some(final_text)) => RunOutcome {
            status: RunStatus::Completed { final_text },
            exit_code,
        },
        _ => {
            let message = failure_message
                .or_else(|| tail.last().cloned())
                .unwrap_or_else(|| match exit_code {
                    Some(code) => format!("exited with code {code}"),
                    None => "exited without a result".to_string(),
                });
            failed(message, tail, exit_code)
        }
    }
}

fn first_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// what a probe gave, its output cut to MAX_PROBE
struct Probed {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

pub async fn probe(invocation: &Invocation) -> Result<String, String> {
    probe_within(invocation, PROBE_TIMEOUT).await
}

/// Kill a probe and everything it started: on unix its own process group, on windows
/// the process tree. Dropping the child alone left its helpers running.
async fn kill_tree(process_id: u32) {
    #[cfg(unix)]
    {
        let group = format!("-{process_id}");
        let killed = Command::new("kill")
            .args(["-KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        // a probe that is not killed keeps its helpers running, that must show up
        match killed {
            Ok(st) if st.success() => {}
            Ok(st) => tracing::warn!("kill of probe group {process_id} gave {st}"),
            Err(e) => tracing::warn!("kill of probe group {process_id} failed: {e}"),
        }
    }
    #[cfg(windows)]
    run_quietly(&taskkill_tree(process_id)).await;
}

/// The whole output of a short command (a model list), at most `max` bytes of it.
/// Same start, pipes and kill as a probe
pub async fn probe_output(
    invocation: &Invocation,
    limit: std::time::Duration,
    max: usize,
) -> Result<String, String> {
    let output = run_probe(invocation, limit, max).await?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(first_line(&output.stderr)
        .or_else(|| first_line(&output.stdout))
        .unwrap_or_else(|| "the list command failed".to_string()))
}

async fn probe_within(
    invocation: &Invocation,
    limit: std::time::Duration,
) -> Result<String, String> {
    let output = run_probe(invocation, limit, MAX_PROBE).await?;
    if output.status.success() {
        return Ok(first_line(&output.stdout)
            .or_else(|| first_line(&output.stderr))
            .unwrap_or_default());
    }
    Err(first_line(&output.stderr)
        .or_else(|| first_line(&output.stdout))
        .unwrap_or_else(|| match output.status.code() {
            Some(code) => format!("exited with code {code}"),
            None => "exited without a result".to_string(),
        }))
}

async fn run_probe(
    invocation: &Invocation,
    limit: std::time::Duration,
    max: usize,
) -> Result<Probed, String> {
    let mut command = command_for(invocation);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", invocation.program))?;
    let process_id = child.id();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        if let Some(id) = process_id {
            kill_tree(id).await;
        }
        return Err("cannot attach to the process pipes".to_string());
    };
    // only the start of the output is kept, a probe that floods its pipes stays small
    let collect = async {
        let (out, err, status) = tokio::join!(
            read_capped(stdout, max),
            read_capped(stderr, MAX_PROBE),
            child.wait()
        );
        status.map(|status| Probed {
            status,
            stdout: out,
            stderr: err,
        })
    };
    let output = match tokio::time::timeout(limit, collect).await {
        Ok(out) => out.map_err(|error| error.to_string())?,
        Err(_) => {
            if let Some(id) = process_id {
                kill_tree(id).await;
            }
            return Err(format!("no answer within {} seconds", limit.as_secs()));
        }
    };
    Ok(output)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    // a probe that writes a lot after its version line: only the start is kept
    #[tokio::test]
    async fn a_probe_that_floods_its_output_still_gives_the_first_line() {
        let probe_inv = Invocation {
            program: "sh".into(),
            args: vec![
                "-c".into(),
                "printf 'v1.2\\n'; head -c 20000000 /dev/zero".into(),
            ],
            cwd: None,
            stdin: None,
        };
        let out = probe_within(&probe_inv, std::time::Duration::from_secs(10)).await;
        assert_eq!(out.as_deref(), Ok("v1.2"));
    }

    // like a hook that leaves a helper behind: the agent is done, the pipe stays open
    #[tokio::test]
    async fn a_probe_that_hangs_is_killed_with_its_helpers() {
        let probe_inv = Invocation {
            program: "sh".into(),
            args: vec!["-c".into(), "sleep 41.37 & sleep 41.37".into()],
            cwd: None,
            stdin: None,
        };
        let out = probe_within(&probe_inv, std::time::Duration::from_secs(1)).await;
        assert!(out.is_err());
        // a killed process takes a moment to be cleaned up
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let left = std::process::Command::new("pgrep")
            .args(["-f", "sleep 41.37"])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false);
        assert!(!left, "a helper of the probe is still running");
    }

    fn still_running(marker: &str) -> bool {
        std::process::Command::new("pgrep")
            .args(["-f", marker])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    }

    // stop must take the helper too, not only the direct child
    #[tokio::test]
    async fn stop_kills_the_helpers_that_hold_the_pipe() {
        let plan = RunPlan {
            run: Invocation {
                program: "sh".into(),
                args: vec!["-c".into(), "sleep 42.71 & sleep 42.71".into()],
                cwd: None,
                stdin: None,
            },
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = oneshot::channel();
        let handle = tokio::spawn(run(plan, OutputFormat::Text, tx, stop_rx));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(still_running("sleep 42.71"));
        let started = std::time::Instant::now();
        let _ = stop_tx.send(());
        let out = handle.await.expect("run task");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(out.status, RunStatus::Stopped);
        assert_eq!(out.exit_code, None);
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        assert!(
            !still_running("sleep 42.71"),
            "a helper of the run is still there"
        );
    }

    #[test]
    fn a_cmd_shim_with_a_multiline_prompt_is_refused_clearly() {
        let shim = std::path::Path::new("C:/npm/codex.CMD");
        let prompt = vec!["exec".to_string(), "line one\nline two".to_string()];
        let message = batch_shim_refusal(shim, &prompt).expect("refused");
        assert!(message.contains(".cmd shim"), "{message}");
        // a plain flag is fine, and a real exe never is refused
        assert!(batch_shim_refusal(shim, &["--version".to_string()]).is_none());
        let exe = std::path::Path::new("C:/bin/codex.exe");
        assert!(batch_shim_refusal(exe, &prompt).is_none());
    }

    #[tokio::test]
    async fn a_helper_holding_the_pipe_does_not_hang_the_run() {
        let plan = RunPlan {
            run: Invocation {
                program: "sh".into(),
                args: vec!["-c".into(), "echo done; sleep 30 & exit 0".into()],
                cwd: None,
                stdin: None,
            },
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let (_stop_tx, stop_rx) = oneshot::channel();
        let started = std::time::Instant::now();
        let out = run(plan, OutputFormat::Text, tx, stop_rx).await;
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert_eq!(out.exit_code, Some(0));
        assert!(
            matches!(out.status, RunStatus::Completed { .. }),
            "{:?}",
            out.status
        );
    }
}
