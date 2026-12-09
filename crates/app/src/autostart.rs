// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Start Kopermail when you sign in": per user, nothing needs admin rights.
//! Linux: a XDG autostart entry. Mac: a LaunchAgent. Windows: the Run key of the user.
//! In a flatpak the Background portal makes the entry, we never write in the
//! ~/.config/autostart of the user from the sandbox.
//! The same way as the gateway does it (crates/gateway/src/autostart.rs), a copy in
//! stead of a shared crate because the gateway has its own command line.
//! The switch in the settings shows what is on disk, not a saved setting.

use std::path::Path;
#[cfg(any(not(windows), test))]
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

#[cfg(all(unix, not(target_os = "macos")))]
const FILE_NAME: &str = "kopermail.desktop";
#[cfg(target_os = "macos")]
const AGENT_LABEL: &str = "io.github.bschelst.kopermail";
#[cfg(windows)]
const RUN_NAME: &str = "Kopermail";

/// A flatpak id is a dotted name, only that goes in the command.
fn flatpak_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id.contains('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// True inside a flatpak with a good id: then only the portal may do it.
pub fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && std::env::var("FLATPAK_ID").is_ok_and(|id| flatpak_id_ok(&id))
}

/// Why this program can not be the one that starts at sign in, None when it is fine.
/// A build in the source tree or a program that was replaced on disk would be gone or
/// wrong the next time.
fn exe_refusal(path: &str, is_file: bool) -> Option<&'static str> {
    let unified = path.replace('\\', "/");
    if unified.contains("/target/debug/") || unified.contains("/target/release/") {
        return Some("this is a build from the source folder, install Kopermail first");
    }
    if path.ends_with(" (deleted)") {
        return Some("the program was updated or removed, start Kopermail again first");
    }
    if !is_file {
        return Some("the Kopermail program can not be found on disk");
    }
    None
}

/// Windows gives sometimes `\\?\C:\...`, the Run key wants a normal path. Only for a
/// drive letter, a `\\?\UNC\` path stays like it is.
#[cfg(any(windows, test))]
fn without_verbatim(s: &str) -> &str {
    match s.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 3
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && &rest.as_bytes()[1..3] == b":\\" =>
        {
            rest
        }
        _ => s,
    }
}

/// The command that starts this app again: the AppImage file itself (the running exe
/// is in a mount that is gone after), else the program that runs now. Not resolved:
/// a link like ~/.local/bin/kopermail stays the link, so a update is picked up.
fn command() -> Result<Vec<String>> {
    let appimage = std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file());
    let exe = match appimage {
        Some(p) => p,
        None => std::env::current_exe().context("cannot find the Kopermail program")?,
    };
    let text = path_text(&exe)?;
    #[cfg(windows)]
    let text = without_verbatim(&text).to_owned();
    if let Some(why) = exe_refusal(&text, exe.is_file()) {
        bail!("{why} ({text})");
    }
    Ok(vec![text])
}

fn path_text(p: &Path) -> Result<String> {
    let s = p
        .to_str()
        .with_context(|| format!("{} is not valid text", p.display()))?;
    if s.chars().any(char::is_control) || s.contains('"') {
        bail!(
            "{} has characters that can not go in a start command",
            p.display()
        );
    }
    Ok(s.to_owned())
}

/// The command line of a .desktop file: every argument quoted, the specials escaped,
/// then every backslash doubled once more (the spec unescapes the value first).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn desktop_command_line(args: &[String]) -> String {
    let quoted = args
        .iter()
        .map(|a| {
            let mut q = String::from("\"");
            for c in a.chars() {
                match c {
                    '"' | '`' | '$' | '\\' => {
                        q.push('\\');
                        q.push(c);
                    }
                    '%' => q.push_str("%%"),
                    _ => q.push(c),
                }
            }
            q.push('"');
            q
        })
        .collect::<Vec<_>>()
        .join(" ");
    quoted.replace('\\', "\\\\")
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn desktop_entry(args: &[String]) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Kopermail\n\
         Comment=Mail client\nExec={}\nIcon=kopermail\nTerminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        desktop_command_line(args)
    )
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(any(target_os = "macos", test))]
fn launch_agent(label: &str, args: &[String]) -> String {
    let args: String = args
        .iter()
        .map(|a| format!("    <string>{}</string>\n", xml_escape(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
  <key>Label</key>\n  <string>{label}</string>\n\
  <key>ProgramArguments</key>\n  <array>\n{args}  </array>\n\
  <key>RunAtLoad</key>\n  <true/>\n\
  <key>ProcessType</key>\n  <string>Interactive</string>\n\
</dict>\n</plist>\n"
    )
}

/// One argument in double quotes the way CommandLineToArgvW reads it back.
#[cfg(any(windows, test))]
fn windows_quote(a: &str) -> String {
    let mut q = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        let n = if c == '"' { slashes * 2 + 1 } else { slashes };
        q.extend(std::iter::repeat_n('\\', n));
        q.push(c);
        slashes = 0;
    }
    q.extend(std::iter::repeat_n('\\', slashes * 2));
    q.push('"');
    q
}

#[cfg(not(windows))]
fn home() -> Result<PathBuf> {
    directories::BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .context("no home folder")
}

/// The autostart folder: $XDG_CONFIG_HOME/autostart, ~/.config/autostart without it.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn autostart_dir(xdg_config: Option<PathBuf>, home: &Path) -> PathBuf {
    let config = match xdg_config {
        Some(p) if p.is_absolute() => p,
        _ => home.join(".config"),
    };
    config.join("autostart")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn file() -> Result<PathBuf> {
    // the sandbox has no access there, and should not have (the portal does it)
    if in_flatpak() {
        bail!("in a flatpak the start at sign in goes over the portal");
    }
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    Ok(autostart_dir(xdg, &home()?).join(FILE_NAME))
}

#[cfg(target_os = "macos")]
fn file() -> Result<PathBuf> {
    Ok(home()?
        .join("Library/LaunchAgents")
        .join(format!("{AGENT_LABEL}.plist")))
}

#[cfg(not(windows))]
pub fn is_on() -> bool {
    if in_flatpak() {
        return portal::remembered();
    }
    file().is_ok_and(|f| f.is_file())
}

/// Start at sign in from a flatpak. The portal can ask the user, so this is async and
/// the answer is what the portal really did. We can not look in ~/.config/autostart
/// from the sandbox, so the answer is kept in our own config folder.
#[cfg(target_os = "linux")]
pub mod portal {
    use anyhow::{Context, Result};
    use ashpd::desktop::background::Background;

    /// the program inside the sandbox (command: in the flatpak manifest), the portal
    /// makes `flatpak run --command=kopermail <id>` of it
    const COMMAND: &str = "kopermail";
    const MARK: &str = "autostart-portal";

    fn mark() -> Option<std::path::PathBuf> {
        settings::project_dirs()
            .ok()
            .map(|d| d.config_dir().join(MARK))
    }

    pub fn remembered() -> bool {
        mark().is_some_and(|m| m.is_file())
    }

    /// Ask the portal, the result back: on or off now.
    pub async fn set(on: bool) -> Result<bool> {
        let answer = Background::request()
            .reason("Start Kopermail when you sign in")
            .auto_start(on)
            .command([COMMAND])
            .dbus_activatable(false)
            .send()
            .await
            .context("the Background portal did not answer")?
            .response()
            .context("the Background portal refused it")?;
        let now = answer.auto_start();
        let m = mark().context("no config folder")?;
        if now {
            if let Some(dir) = m.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("cannot create {}", dir.display()))?;
            }
            std::fs::write(&m, b"on\n").with_context(|| format!("cannot write {}", m.display()))?;
        } else {
            match std::fs::remove_file(&m) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("cannot remove {}", m.display())),
            }
        }
        tracing::info!("start at sign in over the portal: {now}");
        Ok(now)
    }
}

#[cfg(all(not(target_os = "linux"), not(windows)))]
mod portal {
    pub fn remembered() -> bool {
        false
    }
}

#[cfg(not(windows))]
pub fn set(on: bool) -> Result<()> {
    // file() refuses in a flatpak, so nothing gets written from the sandbox
    let path = file()?;
    if !on {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("cannot remove {}", path.display())),
        };
    }
    let args = command()?;
    #[cfg(target_os = "macos")]
    let text = launch_agent(AGENT_LABEL, &args);
    #[cfg(not(target_os = "macos"))]
    let text = desktop_entry(&args);
    let dir = path.parent().context("no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    tracing::info!("kopermail starts at sign in now: {}", path.display());
    Ok(())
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

    pub fn exists(name: &str) -> bool {
        let (key, value) = (wide(RUN), wide(name));
        let mut bytes = 0u32;
        // SAFETY: valid nul ended strings, no buffer: only asks the size.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        rc == ERROR_SUCCESS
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
pub fn is_on() -> bool {
    win::exists(RUN_NAME)
}

#[cfg(windows)]
pub fn set(on: bool) -> Result<()> {
    if !on {
        win::delete(RUN_NAME);
        return Ok(());
    }
    let line = command()?
        .iter()
        .map(|a| windows_quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    win::set(RUN_NAME, &line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_quotes_the_program() {
        let text = desktop_entry(&["/opt/my apps/kopermail".into()]);
        assert!(text.starts_with("[Desktop Entry]\n"));
        let line = text.lines().find(|l| l.starts_with("Exec=")).unwrap();
        assert_eq!(line, "Exec=\"/opt/my apps/kopermail\"");
        let odd = desktop_command_line(&["/a\\b/100%$x".into()]);
        assert_eq!(odd, "\"/a\\\\\\\\b/100%%\\\\$x\"");
    }

    #[test]
    fn flatpak_id_check() {
        assert!(flatpak_id_ok("io.github.bschelst.Kopermail"));
        assert!(!flatpak_id_ok("noDots"));
        assert!(!flatpak_id_ok("a.b; rm -rf"));
        assert!(!flatpak_id_ok(""));
    }

    // xdg is only linux, on windows is "/cfg" not absolute (no drive) so skip there
    #[cfg(unix)]
    #[test]
    fn autostart_dir_follows_xdg() {
        let home = Path::new("/home/u");
        let xdg = Some(PathBuf::from("/cfg"));
        assert_eq!(autostart_dir(xdg, home), PathBuf::from("/cfg/autostart"));
        assert_eq!(
            autostart_dir(Some(PathBuf::from("rel")), home),
            PathBuf::from("/home/u/.config/autostart")
        );
        assert_eq!(
            autostart_dir(None, home),
            PathBuf::from("/home/u/.config/autostart")
        );
    }

    #[test]
    fn plist_and_windows_quoting() {
        let text = launch_agent("io.example.k", &["/Apps/<K>&.app/k".into()]);
        assert!(text.contains("<string>/Apps/&lt;K&gt;&amp;.app/k</string>"));
        assert!(text.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert_eq!(
            windows_quote("C:\\Program Files\\k.exe"),
            "\"C:\\Program Files\\k.exe\""
        );
        assert_eq!(windows_quote("C:\\k dir\\"), "\"C:\\k dir\\\\\"");
    }

    #[test]
    fn dev_builds_and_gone_programs_are_refused() {
        assert!(exe_refusal("/home/u/src/k/target/debug/kopermail", true).is_some());
        assert!(exe_refusal("/home/u/src/k/target/release/kopermail", true).is_some());
        assert!(exe_refusal("C:\\src\\k\\target\\release\\kopermail.exe", true).is_some());
        assert!(exe_refusal("/usr/bin/kopermail (deleted)", true).is_some());
        assert!(exe_refusal("/usr/bin/kopermail", false).is_some());
        assert_eq!(exe_refusal("/home/u/.local/bin/kopermail", true), None);
        assert_eq!(exe_refusal("/opt/target/kopermail", true), None);
        assert_eq!(
            exe_refusal("C:\\Program Files\\Kopermail\\kopermail.exe", true),
            None
        );
    }

    #[test]
    fn verbatim_prefix_goes_only_for_a_drive() {
        assert_eq!(without_verbatim(r"\\?\C:\Apps\k.exe"), r"C:\Apps\k.exe");
        assert_eq!(without_verbatim(r"C:\Apps\k.exe"), r"C:\Apps\k.exe");
        assert_eq!(
            without_verbatim(r"\\?\UNC\srv\s\k.exe"),
            r"\\?\UNC\srv\s\k.exe"
        );
        assert_eq!(without_verbatim(r"\\?\"), r"\\?\");
    }

    #[test]
    fn bad_paths_are_refused() {
        assert!(path_text(Path::new("/a\nb")).is_err());
        assert!(path_text(Path::new("/a\"b")).is_err());
        assert!(path_text(Path::new("/ok/path")).is_ok());
    }
}
