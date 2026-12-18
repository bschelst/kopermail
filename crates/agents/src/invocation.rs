// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use crate::action::AgentAction;
use crate::profile::AgentProfile;
use crate::template::{UnknownPlaceholder, Values, has_placeholder, render, split_command};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub stdin: Option<String>,
}

/// the command to start
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPlan {
    pub run: Invocation,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvocationError {
    #[error("the command is empty")]
    EmptyCommand,
    #[error(transparent)]
    UnknownPlaceholder(#[from] UnknownPlaceholder),
}

fn expand_home(path: &str) -> String {
    let remainder = match path.strip_prefix('~') {
        Some(remainder) if remainder.is_empty() || remainder.starts_with(['/', '\\']) => remainder,
        _ => return path.to_string(),
    };
    match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        Ok(home) => format!("{home}{remainder}"),
        Err(_) => path.to_string(),
    }
}

/// The full command line for one run. The prompt goes in at `{prompt}` when the
/// command has that, else on stdin.
pub fn build_invocation(
    profile: &AgentProfile,
    action: &AgentAction,
    prompt: &str,
    session_id: &str,
) -> Result<RunPlan, InvocationError> {
    let working_dir = expand_home(&action.working_dir);
    let values = Values {
        session_id: session_id.to_string(),
        agent: profile.id.clone(),
        prompt: prompt.to_string(),
        cwd: working_dir.clone(),
    };
    let raw_tokens: Vec<String> = split_command(&profile.command)
        .into_iter()
        .chain(split_command(&action.extra_args))
        .collect();
    let uses_prompt_placeholder = raw_tokens
        .iter()
        .any(|token| has_placeholder(token, "prompt"));
    let mut tokens = raw_tokens
        .iter()
        .map(|token| render(token, &values))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    let program = tokens.next().ok_or(InvocationError::EmptyCommand)?;
    let args: Vec<String> = tokens.collect();
    Ok(RunPlan {
        run: Invocation {
            program,
            args,
            cwd: Some(PathBuf::from(working_dir)),
            stdin: (!uses_prompt_placeholder).then(|| prompt.to_string()),
        },
    })
}

/// `<program> --version`, to test if the agent is there and starts
pub fn version_check_invocation(profile: &AgentProfile) -> Invocation {
    Invocation {
        program: split_command(&profile.command)
            .into_iter()
            .next()
            .unwrap_or_default(),
        args: vec!["--version".to_string()],
        cwd: None,
        stdin: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(extra_args: &str) -> AgentAction {
        AgentAction {
            working_dir: "~".to_string(),
            extra_args: extra_args.to_string(),
        }
    }

    #[test]
    fn host_invocation_expands_home_and_sends_the_prompt_on_stdin() {
        let mut action = action("--permission-mode auto");
        action.working_dir = "~/work".to_string();
        let plan = build_invocation(
            &AgentProfile::claude_host(),
            &action,
            "p",
            "sid-3",
        )
        .unwrap();
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap();
        assert_eq!(plan.run.program, "claude");
        assert_eq!(plan.run.cwd, Some(PathBuf::from(format!("{home}/work"))));
        assert_eq!(plan.run.stdin.as_deref(), Some("p"));
        let expected: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--session-id",
            "sid-3",
            "--permission-mode",
            "auto",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(plan.run.args, expected);
    }

    #[test]
    fn prompt_placeholder_goes_in_args_without_stdin() {
        let plan = build_invocation(
            &AgentProfile::copilot_host(),
            &action(""),
            "a b\nc",
            "sid-2",
        )
        .unwrap();
        assert_eq!(plan.run.stdin, None);
        let prompt_position = plan.run.args.iter().position(|arg| arg == "-p").unwrap() + 1;
        assert_eq!(plan.run.args[prompt_position], "a b\nc");
    }

    // gemini and qwen get the mail text on stdin, never as argument, and qwen stays in
    // its read only plan mode
    #[test]
    fn gemini_and_qwen_read_the_prompt_from_stdin() {
        let gemini = build_invocation(&AgentProfile::gemini_host(), &action(""), "a\nb", "s").unwrap();
        assert_eq!(gemini.run.program, "gemini");
        assert_eq!(
            gemini.run.args,
            [
                "--approval-mode",
                "default",
                "-e",
                "none",
                "--allowed-mcp-server-names",
                "kopermail-none"
            ]
            .map(String::from)
        );
        assert_eq!(gemini.run.stdin.as_deref(), Some("a\nb"));
        let qwen = build_invocation(&AgentProfile::qwen_host(), &action(""), "a\nb", "s").unwrap();
        assert_eq!(qwen.run.program, "qwen");
        assert_eq!(
            qwen.run.args,
            ["--approval-mode", "plan", "--safe-mode"].map(String::from)
        );
        assert_eq!(qwen.run.stdin.as_deref(), Some("a\nb"));
    }

    // the placeholder inside a bigger token counts too, else the prompt went twice
    #[test]
    fn prompt_inside_a_token_also_skips_stdin() {
        let mut profile = AgentProfile::claude_host();
        profile.command = "tool --prompt={prompt} -q".to_string();
        let plan = build_invocation(&profile, &action(""), "hi there", "s").unwrap();
        assert_eq!(plan.run.stdin, None);
        assert_eq!(plan.run.args, ["--prompt=hi there", "-q"].map(String::from));
        // a lookalike without braces is no placeholder: then stdin
        profile.command = "tool --prompt=prompt".to_string();
        let plan = build_invocation(&profile, &action(""), "x", "s").unwrap();
        assert_eq!(plan.run.stdin.as_deref(), Some("x"));
    }

    #[test]
    fn agent_placeholder_renders_profile_id() {
        let mut profile = AgentProfile::claude_host();
        profile.command = "tool --agent {agent}".to_string();
        let plan = build_invocation(&profile, &action(""), "p", "s").unwrap();
        assert_eq!(plan.run.args, ["--agent", "claude-host"].map(String::from));
    }

    #[test]
    fn empty_command_is_an_error() {
        let mut profile = AgentProfile::claude_host();
        profile.command = String::new();
        assert_eq!(
            build_invocation(&profile, &action(""), "p", "s"),
            Err(InvocationError::EmptyCommand)
        );
    }

    #[test]
    fn an_unknown_placeholder_is_an_error() {
        let mut profile = AgentProfile::claude_host();
        profile.command = "tool {thread}".to_string();
        assert!(matches!(
            build_invocation(&profile, &action(""), "p", "s"),
            Err(InvocationError::UnknownPlaceholder(_))
        ));
    }

    #[test]
    fn version_check_runs_the_first_token() {
        let host = version_check_invocation(&AgentProfile::claude_host());
        assert_eq!(host.program, "claude");
        assert_eq!(host.args, ["--version"].map(String::from));
    }
}
