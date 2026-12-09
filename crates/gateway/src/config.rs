// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! gateway.toml and where the gateway keeps its files.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use session::BrowserKind;

pub const DEFAULT_LISTEN: &str = "127.0.0.1:9443";
const MAX_CONNECTIONS: usize = 64;

/// The data folder and the files in it.
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// --data-dir, else the per-user data folder of the system
    /// (%LOCALAPPDATA%, ~/.local/share, ~/Library/Application Support).
    pub fn new(data_dir: Option<PathBuf>) -> Result<Self> {
        let root = match data_dir {
            Some(d) => d,
            None => directories::ProjectDirs::from("", "", "kopermail-gateway")
                .context("no home folder found, use --data-dir")?
                .data_local_dir()
                .to_path_buf(),
        };
        Ok(Self { root })
    }
    pub fn config(&self) -> PathBuf {
        self.root.join("gateway.toml")
    }
    pub fn users(&self) -> PathBuf {
        self.root.join("users.toml")
    }
    pub fn cert(&self) -> PathBuf {
        self.root.join("cert.pem")
    }
    pub fn key(&self) -> PathBuf {
        self.root.join("key.pem")
    }
    pub fn profiles(&self) -> PathBuf {
        self.root.join("profiles")
    }
    /// sign-in locks that survive a restart
    pub fn lockout(&self) -> PathBuf {
        self.root.join("lockout.json")
    }
    /// the daily traffic totals, so the 30 days survive a restart
    pub fn traffic(&self) -> PathBuf {
        self.root.join("traffic.json")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    /// address and fingerprint to copy into kopermail
    pub fn details(&self) -> PathBuf {
        self.root.join("connection.txt")
    }
}

/// Which browser the gateway starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserChoice {
    /// the first one found: Edge, Chrome, Chromium
    Auto,
    Kind(BrowserKind),
    Path(PathBuf),
}

impl BrowserChoice {
    pub fn parse(text: &str) -> Self {
        let t = text.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("auto") {
            return Self::Auto;
        }
        BrowserKind::parse(t).map_or_else(|| Self::Path(PathBuf::from(t)), Self::Kind)
    }

    // only the round trip test reads it back, the tray saves the kind itself
    #[cfg(test)]
    pub fn to_setting(&self) -> String {
        match self {
            Self::Auto => "auto".into(),
            Self::Kind(k) => k.name().into(),
            Self::Path(p) => p.display().to_string(),
        }
    }

    /// The program to start, or why there is none.
    pub fn resolve(&self) -> Result<PathBuf> {
        match self {
            Self::Auto => session::find_browser(None).context(
                "no Edge, Chrome or Chromium found: install Edge or Chrome on the gateway, or pick one in its tray menu",
            ),
            Self::Kind(k) => session::find_browser_kind(*k).with_context(|| {
                format!(
                    "{} is not installed on the gateway: install it, or pick a other browser in its tray menu",
                    k.display()
                )
            }),
            Self::Path(p) => {
                if p.is_absolute() && p.is_file() {
                    Ok(p.clone())
                } else {
                    bail!("browser {} is not a program (give a full path)", p.display())
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// ip:port to listen on. Use the host-only ip of the vm, not 0.0.0.0.
    pub listen: String,
    /// "auto", "edge", "chrome", "chromium" or the full path of a browser
    pub browser: String,
    /// a sign-in window opens minimized in the taskbar in stead of in front
    pub start_minimized: bool,
    /// the browser starts with --disable-extensions. Switch off only when the sign-in
    /// needs a extension (chrome with the microsoft sso one for device sign-in)
    pub disable_extensions: bool,
    /// the icon in the system tray
    pub tray: bool,
    /// browsers at the same time, each one is a kopermail account
    pub max_connections: usize,
    /// kopermail on other machines may connect. Off: only 127.0.0.1 / ::1 is accepted
    /// as `listen`. Not in the file (made by a older version): on when `listen` is not
    /// loopback, so a gateway that already served a vm keeps working.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_remote: Option<bool>,
    /// a copy of the windows installer downloads a new version once a day, it goes in
    /// at the next start. Only in the file when off, so a older gateway still reads it
    #[serde(skip_serializing_if = "is_true")]
    pub updates: bool,
}

fn is_true(b: &bool) -> bool {
    *b
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: DEFAULT_LISTEN.into(),
            browser: "auto".into(),
            start_minimized: false,
            disable_extensions: true,
            tray: true,
            max_connections: 8,
            allow_remote: None,
            updates: true,
        }
    }
}

impl Config {
    /// A missing file is the default; a broken one is a error, never a silent default.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        let cfg: Self =
            toml::from_str(&text).with_context(|| format!("{} is not valid", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let text = format!(
            "# kopermail-gateway settings, see `kopermail-gateway help`\n{}",
            toml::to_string_pretty(self)?
        );
        crate::files::write_private(path, text.as_bytes())
    }

    pub fn validate(&self) -> Result<()> {
        self.listen_addr()?;
        if !(1..=MAX_CONNECTIONS).contains(&self.max_connections) {
            bail!("max_connections must be 1 to {MAX_CONNECTIONS}");
        }
        Ok(())
    }

    pub fn listen_addr(&self) -> Result<SocketAddr> {
        self.listen
            .trim()
            .parse()
            .with_context(|| format!("listen = \"{}\" is not a ip:port", self.listen))
    }

    pub fn browser_choice(&self) -> BrowserChoice {
        BrowserChoice::parse(&self.browser)
    }

    /// Remote mode as it counts: what the file says, else what the old file did.
    pub fn remote_allowed(&self) -> bool {
        self.allow_remote
            .unwrap_or_else(|| self.listen_addr().is_ok_and(|a| !a.ip().is_loopback()))
    }

    /// Fill in allow_remote for a file of a older version, true when that one
    /// already listened on the network. Some(value) when it was missing.
    pub fn migrate_remote(&mut self) -> Option<bool> {
        if self.allow_remote.is_some() {
            return None;
        }
        let v = self.remote_allowed();
        self.allow_remote = Some(v);
        Some(v)
    }

    /// May the gateway listen on this address? Loopback always, the rest only in
    /// remote mode. The error says the one setting to change.
    pub fn check_bind(&self, config_file: &Path) -> Result<()> {
        let addr = self.listen_addr()?;
        if addr.ip().is_loopback() || self.remote_allowed() {
            return Ok(());
        }
        bail!(
            "listen = \"{addr}\" is reachable from other machines, but remote mode is off. \
             To let kopermail on a other machine connect, set `allow_remote = true` in {} \
             (or run `kopermail-gateway init --listen {addr}`). Else use 127.0.0.1",
            config_file.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load(&dir.path().join("nope.toml")).unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.toml");
        let cfg = Config {
            listen: "192.168.122.10:9443".into(),
            browser: "edge".into(),
            start_minimized: true,
            disable_extensions: false,
            tray: false,
            max_connections: 3,
            allow_remote: Some(true),
            updates: false,
        };
        cfg.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), cfg);
    }

    #[test]
    fn updates_on_is_not_written_so_a_older_gateway_reads_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.toml");
        Config::default().save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("updates"), "{text}");
        assert!(Config::load(&path).unwrap().updates);
    }

    #[test]
    fn broken_files_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.toml");
        for text in [
            "listen = 5",
            "listen = \"not an address\"",
            "max_connections = 0",
            "max_connections = 1000",
            "unknown_key = true",
        ] {
            std::fs::write(&path, text).unwrap();
            assert!(Config::load(&path).is_err(), "{text} loaded");
        }
    }

    #[test]
    fn remote_mode_must_be_explicit() {
        let file = Path::new("/x/gateway.toml");
        let vm = |allow| Config {
            listen: "100.64.1.2:9443".into(),
            allow_remote: allow,
            ..Config::default()
        };
        // explicit off: a network address is refused, with the setting in the error
        let err = vm(Some(false)).check_bind(file).unwrap_err().to_string();
        assert!(err.contains("allow_remote = true"), "{err}");
        assert!(err.contains("/x/gateway.toml"), "{err}");
        vm(Some(true)).check_bind(file).unwrap();
        // loopback is always fine
        Config::default().check_bind(file).unwrap();
        let local = Config {
            listen: "[::1]:9443".into(),
            allow_remote: Some(false),
            ..Config::default()
        };
        local.check_bind(file).unwrap();
    }

    #[test]
    fn old_files_keep_working() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.toml");
        // a file of a older version: no allow_remote, listens on the vm network
        std::fs::write(&path, "listen = \"100.64.1.2:9443\"\nbrowser = \"edge\"\n").unwrap();
        let mut cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.allow_remote, None);
        cfg.check_bind(&path).unwrap();
        assert_eq!(cfg.migrate_remote(), Some(true));
        assert_eq!(cfg.migrate_remote(), None, "only once");
        cfg.save(&path).unwrap();
        let again = Config::load(&path).unwrap();
        assert_eq!(again.allow_remote, Some(true));
        again.check_bind(&path).unwrap();
        // a old loopback one becomes explicit off
        std::fs::write(&path, "listen = \"127.0.0.1:9443\"\n").unwrap();
        let mut cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.migrate_remote(), Some(false));
    }

    #[test]
    fn browser_choices() {
        assert_eq!(BrowserChoice::parse(""), BrowserChoice::Auto);
        assert_eq!(BrowserChoice::parse("AUTO"), BrowserChoice::Auto);
        assert_eq!(
            BrowserChoice::parse("Edge"),
            BrowserChoice::Kind(BrowserKind::Edge)
        );
        assert_eq!(
            BrowserChoice::parse("chromium"),
            BrowserChoice::Kind(BrowserKind::Chromium)
        );
        let p = BrowserChoice::parse("/opt/x/chrome");
        assert_eq!(p, BrowserChoice::Path("/opt/x/chrome".into()));
        assert_eq!(p.to_setting(), "/opt/x/chrome");
        // a relative path is never started
        assert!(BrowserChoice::parse("chrome.exe").resolve().is_err());
    }
}
