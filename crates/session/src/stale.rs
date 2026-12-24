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

/// What came of ending the browsers on a profile.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Swept {
    pub ended: usize,
    /// still there, we may not end them. On windows also the ones of the same browser that
    /// dont show us their command line (started as administrator): maybe on the profile
    pub left: usize,
}

/// End every process that runs on `profile`. Gives how many were ended.
pub async fn end_browsers_on(profile: &Path) -> Result<usize> {
    Ok(sweep(profile, None).await?.ended)
}

/// Same, and also how many could not be ended. `exe` is the browser we start.
pub(crate) async fn sweep(profile: &Path, exe: Option<&Path>) -> Result<Swept> {
    let arg = profile_arg(profile);
    let exe = exe
        .and_then(|e| e.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let swept = tokio::task::spawn_blocking(move || end_with_arg(&arg, &exe)).await??;
    if swept.left > 0 {
        tracing::warn!("{} browser process(es) can not be ended or looked at", swept.left);
    }
    Ok(swept)
}

/// The answer of the windows script, "ended left".
#[cfg_attr(not(windows), allow(dead_code))]
fn swept_from(out: &str) -> Swept {
    let mut n = out.split_whitespace().map(|w| w.parse().unwrap_or(0));
    Swept {
        ended: n.next().unwrap_or(0),
        left: n.next().unwrap_or(0),
    }
}

#[cfg(target_os = "linux")]
fn end_with_arg(arg: &str, _exe: &str) -> Result<Swept> {
    let me = std::process::id();
    let mut swept = Swept::default();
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
                swept.ended += 1;
            } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
                swept.left += 1;
            }
        }
    }
    Ok(swept)
}

#[cfg(windows)]
fn end_with_arg(arg: &str, exe: &str) -> Result<Swept> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // the argument goes by env, so no quoting of the path in the script; Contains is
    // a plain substring check, no wildcards. Edge gives its own helpers and a copy it
    // starts the path in quotes (--user-data-dir="C:\..."), those hold the profile too
    // the bare form must end there (space, quote or end): ...\primary may not hit ...\primary2
    // a process that is gone by itself counts as ended, one that stays as left. A browser
    // of our own desktop session without a command line runs as administrator, maybe on
    // this profile, we can not see that. In a catch $_ is the error, not the process
    let script = "$a=[regex]::Escape($env:KM_PROFILE_ARG) + '(?=\\s|\"|$)'; $q=$env:KM_PROFILE_ARG_QUOTED; $n=0; $l=0; \
        $s=(Get-Process -Id $PID).SessionId; $b=$env:KM_BROWSER_EXE; \
        Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID } | ForEach-Object { $i=$_.ProcessId; \
        if ($_.CommandLine) { if (($_.CommandLine -match $a) -or $_.CommandLine.Contains($q)) { \
        try { Stop-Process -Id $i -Force -ErrorAction Stop; $n++ } \
        catch { if (Get-Process -Id $i -ErrorAction SilentlyContinue) { $l++ } else { $n++ } } } } \
        elseif ($b -and ($_.Name -eq $b) -and ($_.SessionId -eq $s)) { $l++ } }; \"$n $l\"";
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("KM_PROFILE_ARG", arg)
        .env("KM_BROWSER_EXE", exe)
        .env("KM_PROFILE_ARG_QUOTED", quoted_arg(arg))
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !out.status.success() {
        anyhow::bail!("powershell: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(swept_from(&String::from_utf8_lossy(&out.stdout)))
}

/// macos has no /proc: ps gives every process with its whole command line
#[cfg(target_os = "macos")]
fn end_with_arg(arg: &str, _exe: &str) -> Result<Swept> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("ps: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let me = std::process::id() as i32;
    let mut swept = Swept::default();
    for pid in pids_with_arg(&String::from_utf8_lossy(&out.stdout), arg, me) {
        // SAFETY: kill with a pid from ps, worst case it is gone already
        if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
            swept.ended += 1;
        } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
            swept.left += 1;
        }
    }
    Ok(swept)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn end_with_arg(_arg: &str, _exe: &str) -> Result<Swept> {
    Ok(Swept::default())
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
    fn the_answer_of_the_script_is_read() {
        assert_eq!(swept_from("3 1\r\n"), Swept { ended: 3, left: 1 });
        assert_eq!(swept_from("2"), Swept { ended: 2, left: 0 });
        assert_eq!(swept_from(""), Swept::default());
        assert_eq!(swept_from("what is this"), Swept::default());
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
        assert_eq!(end_with_arg("--user-data-dir=/no/such/profile/xyz", "").unwrap(), Swept::default());
    }
}
