// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Inside a Flatpak the host's browsers are neither visible nor startable from the sandbox,
//! so lookups and the start go to the host through `flatpak-spawn --host`.
//! The devtools pipe goes along with `--forward-fd`, so there is still
//! no network port; the profile under `~/.var/app` has the same path on both sides.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FLATPAK_INFO: &str = "/.flatpak-info";
const LIST_DIRECTORIES: &str = r#"for directory in "$@"; do for entry in "$directory"/*; do [ -f "$entry" ] && printf '%s\n' "$entry"; done; done"#;

pub(crate) fn in_flatpak() -> bool {
    static IN_FLATPAK: OnceLock<bool> = OnceLock::new();
    *IN_FLATPAK.get_or_init(|| Path::new(FLATPAK_INFO).exists())
}

/// `program` on the host: wrapped in `flatpak-spawn --host` inside a Flatpak.
fn std_command(program: &str) -> std::process::Command {
    if in_flatpak() {
        let mut command = std::process::Command::new("flatpak-spawn");
        command.arg("--host").arg(program);
        command
    } else {
        std::process::Command::new(program)
    }
}

/// The start of a browser: inside a Flatpak through the host, with the devtools pipe
/// (fds 3 and 4) forwarded and the browser stopped when the app goes (`--watch-bus`).
/// A browser that is a flatpak itself runs through `flatpak run`, with access to
/// `grants` (its profile: a flatpak has its own /tmp and home) and stopped with us.
pub(crate) fn browser_command(exe: &Path, pipe_fds: &[i32], grants: &[&Path]) -> tokio::process::Command {
    let (program, lead) = match crate::launch::flatpak_app(exe) {
        Some(app) => (PathBuf::from("flatpak"), flatpak_run_args(app, grants)),
        None => (exe.to_path_buf(), Vec::new()),
    };
    if !in_flatpak() {
        let mut command = tokio::process::Command::new(program);
        command.args(lead);
        return command;
    }
    let mut command = tokio::process::Command::new("flatpak-spawn");
    command.arg("--host").arg("--watch-bus");
    for fd in pipe_fds {
        command.arg(format!("--forward-fd={fd}"));
    }
    command.arg(program).args(lead);
    command
}

/// `run --die-with-parent --no-documents-portal --filesystem=<grant>.. <app>`. A grant with a ':' would be
/// read as a mode by flatpak, that one is left out (the browser then fails on it).
fn flatpak_run_args(app: &str, grants: &[&Path]) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["run".into(), "--die-with-parent".into()];
    // we never share a document with it, and when the mount of that portal is gone (an
    // other session took it down) flatpak refuses to start: no mail was drawn anymore
    args.push("--no-documents-portal".into());
    for g in grants {
        if g.as_os_str().to_string_lossy().contains(':') {
            continue;
        }
        let mut a = OsString::from("--filesystem=");
        a.push(g.as_os_str());
        args.push(a);
    }
    args.push(app.into());
    args
}

/// The host's `PATH`, read once inside a Flatpak.
fn path_variable() -> OsString {
    if !in_flatpak() {
        return std::env::var_os("PATH").unwrap_or_default();
    }
    static HOST_PATH: OnceLock<OsString> = OnceLock::new();
    HOST_PATH
        .get_or_init(|| {
            std_command("printenv")
                .arg("PATH")
                .output()
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().into())
                .unwrap_or_default()
        })
        .clone()
}

/// Whether `path` is a file on the host. Files in the host's `PATH` directories are listed
/// in one call, so probing every browser in every directory stays cheap.
pub(crate) fn is_file(path: &Path) -> bool {
    if !in_flatpak() {
        return path.is_file();
    }
    let (directories, files) = host_path_files();
    if path
        .parent()
        .is_some_and(|parent| directories.contains(parent))
    {
        return files.contains(path);
    }
    std_command("test")
        .arg("-f")
        .arg(path)
        .status()
        .is_ok_and(|status| status.success())
}

fn host_path_files() -> &'static (HashSet<PathBuf>, HashSet<PathBuf>) {
    static LISTING: OnceLock<(HashSet<PathBuf>, HashSet<PathBuf>)> = OnceLock::new();
    LISTING.get_or_init(|| {
        let directories: HashSet<PathBuf> = std::env::split_paths(&path_variable()).collect();
        let output = std_command("sh")
            .args(["-c", LIST_DIRECTORIES, "sh"])
            .args(&directories)
            .output();
        let files = output
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        (directories, files)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_a_flatpak_everything_is_direct() {
        // the test machine is no flatpak: a plain start, the plain file system
        if in_flatpak() {
            return;
        }
        let cmd = browser_command(Path::new("/usr/bin/chromium"), &[3, 4], &[]);
        assert_eq!(cmd.as_std().get_program(), "/usr/bin/chromium");
        assert!(cmd.as_std().get_args().next().is_none());
        assert!(!is_file(Path::new("/definitely/not/here")));
    }

    #[test]
    fn a_flatpak_browser_runs_through_flatpak_with_its_profile() {
        if in_flatpak() {
            return;
        }
        let exe = Path::new("/var/lib/flatpak/exports/bin/com.vivaldi.Vivaldi");
        let cmd = browser_command(exe, &[3, 4], &[Path::new("/home/u/.local/share/k/p")]);
        assert_eq!(cmd.as_std().get_program(), "flatpak");
        let args: Vec<_> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            ["run", "--die-with-parent", "--no-documents-portal", "--filesystem=/home/u/.local/share/k/p", "com.vivaldi.Vivaldi"]
        );
        // a ':' would be a mode for flatpak, that grant is skipped
        let odd = browser_command(exe, &[], &[Path::new("/tmp/a:b")]);
        assert!(!odd.as_std().get_args().any(|a| a.to_string_lossy().contains("a:b")));
        // an unknown app in the exports, or a plain path: no flatpak
        assert!(crate::launch::flatpak_app(Path::new("/var/lib/flatpak/exports/bin/org.gimp.GIMP")).is_none());
        assert!(crate::launch::flatpak_app(Path::new("/usr/bin/com.vivaldi.Vivaldi")).is_none());
    }
}
