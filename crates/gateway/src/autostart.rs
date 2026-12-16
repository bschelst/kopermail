// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Start the gateway at login, per user, in the desktop session: the sign-in window and
//! the tray need a desktop, so no system service (windows services run without one).
//! Linux: a XDG autostart entry. Mac: a LaunchAgent. Windows: the Run key of the user.
//! Nothing needs admin rights; `remove` takes it all away again.

use std::path::Path;
// only the unix side keeps a home dir path, windows warned it was unused
#[cfg(not(windows))]
use std::path::PathBuf;

use anyhow::{Context, Result};
use outlook_core::start_command;

use crate::config::Paths;

const NAME: &str = "kopermail-gateway";
#[cfg(target_os = "macos")]
const AGENT_LABEL: &str = "io.github.bschelst.kopermail-gateway";

/// The command line: this binary, `serve --background`, and the data folder.
fn command(paths: &Paths) -> Result<Vec<String>> {
    let exe = std::env::current_exe().context("cannot find the gateway program")?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    Ok(vec![
        start_command::path_text(&exe).map_err(anyhow::Error::msg)?,
        "serve".into(),
        "--background".into(),
        "--data-dir".into(),
        start_command::path_text(&paths.root).map_err(anyhow::Error::msg)?,
    ])
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub fn desktop_entry(args: &[String]) -> String {
    let key = "Exec";
    format!(
        "[Desktop Entry]\nType=Application\nName=kopermail-gateway\n\
         Comment=Runs the kopermail session browser for a other machine\n\
         {key}={}\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
        start_command::desktop_command_line(args)
    )
}

// only the mac uses these, the tests run them everywhere
#[cfg(any(target_os = "macos", test))]
pub fn launch_agent(label: &str, args: &[String], log: &Path) -> String {
    let args: String = args
        .iter()
        .map(|a| format!("    <string>{}</string>\n", start_command::xml_escape(a)))
        .collect();
    let log = start_command::xml_escape(&log.display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
  <key>Label</key>\n  <string>{label}</string>\n\
  <key>ProgramArguments</key>\n  <array>\n{args}  </array>\n\
  <key>RunAtLoad</key>\n  <true/>\n\
  <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n\
  <key>ProcessType</key>\n  <string>Interactive</string>\n\
  <key>StandardErrorPath</key>\n  <string>{log}</string>\n\
</dict>\n</plist>\n"
    )
}

/// One windows command line: every argument in double quotes.
#[cfg(any(windows, test))]
pub fn windows_command(args: &[String]) -> String {
    args.iter()
        .map(|a| start_command::windows_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(not(windows))]
fn home() -> Result<PathBuf> {
    directories::BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .context("no home folder")
}

/// Where the autostart file is (on windows it is a registry value).
#[cfg(target_os = "macos")]
fn file() -> Result<PathBuf> {
    Ok(home()?
        .join("Library/LaunchAgents")
        .join(format!("{AGENT_LABEL}.plist")))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn file() -> Result<PathBuf> {
    let config = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => home()?.join(".config"),
    };
    Ok(config.join("autostart").join(format!("{NAME}.desktop")))
}

#[cfg(not(windows))]
pub fn is_installed() -> bool {
    file().is_ok_and(|f| f.is_file())
}

#[cfg(not(windows))]
pub fn install(paths: &Paths) -> Result<()> {
    let args = command(paths)?;
    let path = file()?;
    // launchd does not make the folder of the log, without it the log is lost
    #[cfg(target_os = "macos")]
    crate::files::private_dir(&paths.logs())?;
    #[cfg(target_os = "macos")]
    let text = launch_agent(AGENT_LABEL, &args, &paths.logs().join("launchd.log"));
    #[cfg(not(target_os = "macos"))]
    let text = desktop_entry(&args);
    let dir = path.parent().context("no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    tracing::info!("starts at login now: {}", path.display());
    Ok(())
}

#[cfg(not(windows))]
pub fn remove() -> Result<()> {
    let path = file()?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("cannot remove {}", path.display())),
    }
}

#[cfg(not(windows))]
pub fn describe() -> String {
    match file() {
        Ok(f) if f.is_file() => format!("on ({})", f.display()),
        Ok(f) => format!("off (would be {})", f.display()),
        Err(e) => format!("unknown: {e:#}"),
    }
}

#[cfg(windows)]
mod win {
    use anyhow::{Result, bail};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };

    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn get(name: &str) -> Option<String> {
        let (key, value) = (wide(RUN), wide(name));
        let mut buf = vec![0u16; 2048];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: valid nul ended strings, a buffer with its size in bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        buf.truncate((bytes as usize / 2).saturating_sub(1));
        Some(String::from_utf16_lossy(&buf))
    }

    pub fn set(name: &str, data: &str) -> Result<()> {
        let (key, value, data) = (wide(RUN), wide(name), wide(data));
        // SAFETY: valid nul ended strings, the data size in bytes includes the nul.
        let rc = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        if rc != ERROR_SUCCESS {
            bail!("cannot write the Run key (error {rc})");
        }
        Ok(())
    }

    pub fn delete(name: &str) {
        let (key, value) = (wide(RUN), wide(name));
        // SAFETY: valid nul ended strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
    }
}

#[cfg(windows)]
pub fn is_installed() -> bool {
    win::get(NAME).is_some()
}

#[cfg(windows)]
pub fn install(paths: &Paths) -> Result<()> {
    win::set(NAME, &windows_command(&command(paths)?))?;
    tracing::info!("starts at login now (HKCU Run key)");
    Ok(())
}

#[cfg(windows)]
pub fn remove() -> Result<()> {
    win::delete(NAME);
    Ok(())
}

#[cfg(windows)]
pub fn describe() -> String {
    match win::get(NAME) {
        Some(cmd) => format!("on (HKCU\\...\\Run: {cmd})"),
        None => "off".into(),
    }
}

/// Show a folder in the file manager of the system. Arguments go to the program as is,
/// no shell in between.
pub fn open_folder(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    open_path(dir)
}

/// Open a file or folder the way a double click does.
pub fn open_path(path: &Path) -> Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("cannot start {program}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> Vec<String> {
        vec![
            "/opt/my apps/kopermail-gateway".into(),
            "serve".into(),
            "--background".into(),
            "--data-dir".into(),
            "/home/u/100%$x".into(),
        ]
    }

    #[test]
    fn desktop_entry_quotes_and_escapes() {
        let text = desktop_entry(&args());
        assert!(text.starts_with("[Desktop Entry]\n"));
        let want = "\"/opt/my apps/kopermail-gateway\" \"serve\" \"--background\" \"--data-dir\" \"/home/u/100%%\\\\$x\"";
        let line = text.lines().find(|l| l.starts_with("Exec=")).unwrap();
        assert_eq!(&line[5..], want);
    }

    #[test]
    fn launch_agent_is_escaped_xml() {
        let mut a = args();
        a[0] = "/Apps/<x>&'y'/gw".into();
        let text = launch_agent("io.example.gw", &a, Path::new("/tmp/log"));
        assert!(text.contains("<string>/Apps/&lt;x&gt;&amp;&apos;y&apos;/gw</string>"));
        assert!(text.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(text.contains("<string>serve</string>"));
    }

    #[test]
    fn windows_command_quotes_every_arg() {
        let cmd = windows_command(&["C:\\Program Files\\gw.exe".into(), "serve".into()]);
        assert_eq!(cmd, "\"C:\\Program Files\\gw.exe\" \"serve\"");
        // a trailing backslash is doubled, else it escapes the closing quote
        assert_eq!(start_command::windows_quote("C:\\gw data\\"), "\"C:\\gw data\\\\\"");
        assert_eq!(start_command::windows_quote("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    #[test]
    fn desktop_backslash_is_doubled_twice() {
        let line = start_command::desktop_command_line(&["/a\\b".into()]);
        assert_eq!(line, "\"/a\\\\\\\\b\"");
    }

}
