// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Path, PathBuf};

use crate::profile::AgentProfile;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliHit {
    pub profile: AgentProfile,
    pub binary: PathBuf,
}

struct Template {
    names: &'static [&'static str],
    build: fn() -> AgentProfile,
    cursor: bool,
}

pub fn scan_clis() -> Vec<CliHit> {
    let templates = [
        Template {
            names: &["claude"],
            build: AgentProfile::claude_host,
            cursor: false,
        },
        Template {
            names: &["copilot"],
            build: AgentProfile::copilot_host,
            cursor: false,
        },
        Template {
            names: &["codex"],
            build: AgentProfile::codex_host,
            cursor: false,
        },
        Template {
            names: &["cursor-agent", "agent"],
            build: AgentProfile::cursor_host,
            cursor: true,
        },
        Template {
            names: &["agy"],
            build: AgentProfile::agy_host,
            cursor: false,
        },
        Template {
            names: &["gemini"],
            build: AgentProfile::gemini_host,
            cursor: false,
        },
        Template {
            names: &["qwen"],
            build: AgentProfile::qwen_host,
            cursor: false,
        },
    ];
    templates
        .into_iter()
        .filter_map(|template| {
            let binary = find_binary(template.names, template.cursor)?;
            let program = binary
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(template.names[0]);
            let profile = with_program((template.build)(), program);
            Some(CliHit { profile, binary })
        })
        .collect()
}

/// A bare program name is looked up on `PATH` and in `~/.local/bin`.
/// A desktop session often omits the user bin directory, so `claude` and
/// `cursor-agent` exist for the shell but not for the app.
pub(crate) fn resolve_program(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.is_absolute() || program.contains('/') || program.contains('\\') {
        // from here on absolute: the child has its own folder, a relative path would be a
        // other file there
        return std::path::absolute(path).ok().filter(|p| is_runnable(p));
    }
    for directory in candidate_dirs() {
        if let Some(found) = executable(&directory, program) {
            // a PATH can have a relative folder too
            return std::path::absolute(found).ok();
        }
    }
    None
}

pub fn already_installed(existing: &[AgentProfile], hit: &AgentProfile) -> bool {
    let program = hit.command_program();
    existing
        .iter()
        .any(|agent| agent.is_command() && agent.command_program() == program)
}

fn with_program(mut profile: AgentProfile, program: &str) -> AgentProfile {
    let rest = profile.command.split_once(' ').map(|(_, rest)| rest);
    profile.command = match rest {
        Some(rest) => format!("{program} {rest}"),
        None => program.to_owned(),
    };
    profile
}

/// PATH first, then the places installers put these tools. The child gets this same
/// list as its PATH, so the lookup here and the one of the agent itself agree on the
/// order. A app started from Finder, the Dock or the start menu has a short PATH
/// (on the mac only /usr/bin:/bin:/usr/sbin:/sbin), without Homebrew or npm
pub(crate) fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    for dir in extra_dirs(home.as_deref()) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// the usual install places of node, bun and friends, only the ones that exist
fn extra_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = home {
        for rel in [".local/bin", ".npm-global/bin", ".bun/bin", ".deno/bin", ".volta/bin", ".cargo/bin"] {
            out.push(home.join(rel));
        }
        // nvm: the newest node version
        if let Some(bin) = newest_nvm_bin(&home.join(".nvm").join("versions").join("node")) {
            out.push(bin);
        }
    }
    // Homebrew on apple silicon and on intel macs
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/opt/homebrew/bin"));
        out.push(PathBuf::from("/usr/local/bin"));
    }
    // npm global shims on windows
    #[cfg(windows)]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(appdata).join("npm"));
    }
    out.retain(|d| d.is_dir());
    out
}

/// v20.11.0 and v22.1.0: the highest version, by its numbers not as text
fn newest_nvm_bin(dir: &Path) -> Option<PathBuf> {
    let version = |name: &str| -> Option<Vec<u64>> {
        name.strip_prefix('v')?.split('.').map(|p| p.parse().ok()).collect()
    };
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Some((version(&name)?, e.path().join("bin")))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, bin)| bin)
}

fn find_binary(names: &[&str], cursor: bool) -> Option<PathBuf> {
    for directory in candidate_dirs() {
        for name in names {
            if let Some(path) = executable(&directory, name) {
                if cursor && *name == "agent" && !looks_like_cursor(&path) {
                    continue;
                }
                return Some(path);
            }
        }
    }
    None
}

#[cfg(windows)]
const EXTENSIONS: [&str; 4] = [".exe", ".cmd", ".bat", ""];
#[cfg(not(windows))]
const EXTENSIONS: [&str; 1] = [""];

fn executable(directory: &Path, name: &str) -> Option<PathBuf> {
    EXTENSIONS.into_iter().find_map(|extension| {
        let path = directory.join(format!("{name}{extension}"));
        is_runnable(&path).then_some(path)
    })
}

/// a file, and on unix with an exec bit. A plain file with the same name (a readme,
/// a config) made the start fail with "permission denied" before
fn is_runnable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn looks_like_cursor(path: &Path) -> bool {
    let linked = std::fs::read_link(path).unwrap_or_else(|_| path.to_path_buf());
    let text = format!("{} {}", path.display(), linked.display());
    text.contains("cursor-agent")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_nvm_node_and_only_real_dirs() {
        let home = tempfile::tempdir().unwrap();
        let nvm = home.path().join(".nvm/versions/node");
        for v in ["v9.11.2", "v20.11.0", "v18.20.1", "junk"] {
            std::fs::create_dir_all(nvm.join(v).join("bin")).unwrap();
        }
        // 20 beats 9, also when the text sorts the other way
        assert_eq!(newest_nvm_bin(&nvm), Some(nvm.join("v20.11.0/bin")));
        std::fs::create_dir_all(home.path().join(".bun/bin")).unwrap();
        let dirs = extra_dirs(Some(home.path()));
        assert!(dirs.contains(&home.path().join(".bun/bin")));
        assert!(!dirs.contains(&home.path().join(".deno/bin")), "not there, not listed");
    }

    #[test]
    fn an_agent_with_the_same_program_is_already_there() {
        let host = AgentProfile::claude_host();
        assert!(already_installed(std::slice::from_ref(&host), &host));
        assert!(!already_installed(&[AgentProfile::codex_host()], &host));
        // a chat api is never the same as a command line agent
        assert!(!already_installed(&[AgentProfile::ollama()], &host));
    }

    #[test]
    fn an_absolute_program_is_used_and_a_missing_name_is_not() {
        let directory = std::env::temp_dir().join(format!("agents-resolve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let binary = directory.join("claude");
        std::fs::write(&binary, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // without exec bit it is no program
            assert!(resolve_program(binary.to_str().unwrap()).is_none());
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            resolve_program(binary.to_str().unwrap()).as_deref(),
            Some(binary.as_path())
        );
        assert!(resolve_program("definitely-not-a-real-program").is_none());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_program_token_is_replaced_and_the_rest_stays() {
        let profile = with_program(AgentProfile::cursor_host(), "cursor-agent");
        assert_eq!(
            profile.command,
            "cursor-agent -p --trust {prompt}"
        );
    }
}
