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
    // a plain substring check, no wildcards
    let script = "$a=$env:KM_PROFILE_ARG; $n=0; \
        Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($a) -and $_.ProcessId -ne $PID } | \
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue; $n++ }; $n";
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("KM_PROFILE_ARG", arg)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !out.status.success() {
        anyhow::bail!("powershell: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn end_with_arg(_arg: &str) -> Result<usize> {
    // macos: no left-over browsers seen there yet
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arg_is_as_launch_writes_it() {
        assert_eq!(profile_arg(Path::new("/d/profiles/bart/primary")), "--user-data-dir=/d/profiles/bart/primary");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_profile_nobody_uses_ends_nothing() {
        assert_eq!(end_with_arg("--user-data-dir=/no/such/profile/xyz").unwrap(), 0);
    }
}
