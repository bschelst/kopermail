// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A browser left on a profile (windows starts apps again after a reboot, edge runs a
//! update and starts itself again, or a old gateway crashed) takes over every new
//! start on that profile, and then our start quits at once. Those get ended here,
//! found by their --user-data-dir. Kopermail and the gateway both use it.

use std::path::Path;

use anyhow::Result;

/// The argument the browser has, as session::launch writes it.
fn profile_arg(profile: &Path) -> String {
    format!("--user-data-dir={}", profile.display())
}

/// `--user-data-dir=C:\x` as `--user-data-dir="C:\x"`, how edge writes it for the
/// processes it starts itself.
#[cfg_attr(not(windows), allow(dead_code))]
fn quoted_arg(arg: &str) -> String {
    match arg.split_once('=') {
        Some((name, value)) => format!("{name}=\"{value}\""),
        None => arg.to_string(),
    }
}

/// End every process that runs on `profile`. Gives how many were ended.
pub async fn end_browsers_on(profile: &Path) -> Result<usize> {
    let arg = profile_arg(profile);
    tokio::task::spawn_blocking(move || end_with_arg(&arg)).await?
}

#[cfg(target_os = "linux")]
fn end_with_arg(arg: &str) -> Result<usize> {
    let me = std::process::id();
    let mut ended = 0;
    for entry in std::fs::read_dir("/proc")?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        if pid as u32 == me {
            continue;
        }
        // other users their processes are not readable, that is fine
        let Ok(raw) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if raw.split(|b| *b == 0).any(|a| a == arg.as_bytes()) {
            // SAFETY: kill with a pid from /proc, worst case it is gone already
            if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
                ended += 1;
            }
        }
    }
    Ok(ended)
}

#[cfg(windows)]
fn end_with_arg(arg: &str) -> Result<usize> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // the argument goes by env, so no quoting of the path in the script; Contains is
    // a plain substring check, no wildcards. Edge gives its own helpers and a copy it
    // starts the path in quotes (--user-data-dir="C:\..."), those hold the profile too
    // the bare form must end there (space, quote or end): ...\primary may not hit ...\primary2
    let script = "$a=[regex]::Escape($env:KM_PROFILE_ARG) + '(?=\\s|\"|$)'; $q=$env:KM_PROFILE_ARG_QUOTED; $n=0; \
        Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -and (($_.CommandLine -match $a) -or $_.CommandLine.Contains($q)) -and $_.ProcessId -ne $PID } | \
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue; $n++ }; $n";
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("KM_PROFILE_ARG", arg)
        .env("KM_PROFILE_ARG_QUOTED", quoted_arg(arg))
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !out.status.success() {
        anyhow::bail!("powershell: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0))
}

/// macos has no /proc: ps gives every process with its whole command line
#[cfg(target_os = "macos")]
fn end_with_arg(arg: &str) -> Result<usize> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("ps: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let me = std::process::id() as i32;
    let mut ended = 0;
    for pid in pids_with_arg(&String::from_utf8_lossy(&out.stdout), arg, me) {
        // SAFETY: kill with a pid from ps, worst case it is gone already
        if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
            ended += 1;
        }
    }
    Ok(ended)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn end_with_arg(_arg: &str) -> Result<usize> {
    Ok(0)
}

/// The pids in `ps -o pid=,command=` output that run with `arg`. ps joins the args
/// with spaces and the mac profile path has one ("Application Support"), so the
/// arg must be followed by a space or the end: .../primary may not hit .../primary2
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn pids_with_arg(ps: &str, arg: &str, me: i32) -> Vec<i32> {
    // a empty arg is in every line, that would kill all
    if arg.trim().is_empty() {
        return Vec::new();
    }
    ps.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (pid, command) = line.split_once(' ')?;
            let pid: i32 = pid.parse().ok()?;
            let hit = command.match_indices(arg).any(|(at, _)| {
                // the arg starts a word too, not in the middle of an other one
                let before_ok = at == 0 || command[..at].ends_with(' ');
                let after = &command[at + arg.len()..];
                before_ok && (after.is_empty() || after.starts_with(' '))
            });
            (hit && pid != me && pid > 0).then_some(pid)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arg_is_as_launch_writes_it() {
        assert_eq!(profile_arg(Path::new("/d/profiles/bart/primary")), "--user-data-dir=/d/profiles/bart/primary");
    }

    #[test]
    fn edge_its_quoted_form_is_matched_too() {
        assert_eq!(
            quoted_arg(r"--user-data-dir=C:\Users\b\kopermail\browser-profile"),
            r#"--user-data-dir="C:\Users\b\kopermail\browser-profile""#
        );
        // a = in the path stays in the value
        assert_eq!(quoted_arg("--user-data-dir=/a=b"), "--user-data-dir=\"/a=b\"");
    }

    #[test]
    fn ps_lines_are_matched_on_the_whole_arg() {
        let arg = "--user-data-dir=/Users/b/Library/Application Support/kopermail/primary";
        let ps = "  101 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=/Users/b/Library/Application Support/kopermail/primary --remote-debugging-port=0\n\
                    102 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=/Users/b/Library/Application Support/kopermail/primary2\n\
                    103 helper --type=renderer --user-data-dir=/Users/b/Library/Application Support/kopermail/primary\n\
                    104 /bin/zsh\n\
                    105 grep x--user-data-dir=/Users/b/Library/Application Support/kopermail/primary\n\
                    garbage line\n\
                    106 kopermail --user-data-dir=/Users/b/Library/Application Support/kopermail/primary";
        assert_eq!(pids_with_arg(ps, arg, 106), vec![101, 103]);
        assert!(pids_with_arg(ps, "", 106).is_empty());
        assert!(pids_with_arg(ps, " ", 106).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_profile_nobody_uses_ends_nothing() {
        assert_eq!(end_with_arg("--user-data-dir=/no/such/profile/xyz").unwrap(), 0);
    }
}
