// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The commands of kopermail-gateway. Small hand made parsing, no extra crate.

use std::io::BufRead as _;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::sync::watch;

use crate::config::{BrowserChoice, Config, DEFAULT_LISTEN, Paths};
use crate::server::Shared;
use crate::setup::apply::UserMode;
use crate::users::Users;

const HELP: &str = "\
kopermail-gateway: runs the kopermail session browser on this machine for a kopermail
on a other one (a mail server that only lets a browser on this system in).

usage: kopermail-gateway [--data-dir DIR] <command>

first time:
  setup                                      step by step: address, port, user, browser
  or by hand:
  init [--listen IP:PORT] [--name NAME]...  settings and certificate, shows the fingerprint
  user add NAME [--password-stdin]           a user kopermail signs in with

commands:
  serve [--listen IP:PORT] [--browser B] [--no-tray] [--background]
                                             run (the default without a command)
  fingerprint                                the certificate fingerprint for kopermail
  user add|passwd|remove NAME, user list     manage users
  autostart install|remove|status            start at login (no admin needed)
  config                                     show the settings and their file
  help, version

--browser B: auto, edge, chrome, chromium, or the full path of a browser.
Settings live in gateway.toml in the data folder; the tray menu changes them too.
allow_remote = true in it lets kopermail on other machines connect; `init --listen`
with a network ip sets it, without it only 127.0.0.1 works.
";

struct Args {
    items: Vec<String>,
}

impl Args {
    /// Take `--flag VALUE` out of the list.
    fn value(&mut self, flag: &str) -> Result<Option<String>> {
        let Some(i) = self.items.iter().position(|a| a == flag) else {
            return Ok(None);
        };
        if i + 1 >= self.items.len() {
            bail!("{flag} needs a value");
        }
        let v = self.items.remove(i + 1);
        self.items.remove(i);
        Ok(Some(v))
    }

    fn values(&mut self, flag: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        while let Some(v) = self.value(flag)? {
            out.push(v);
        }
        Ok(out)
    }

    /// Take a `--switch` out of the list.
    fn flag(&mut self, flag: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|a| a != flag);
        self.items.len() != before
    }

    fn next(&mut self) -> Option<String> {
        (!self.items.is_empty()).then(|| self.items.remove(0))
    }

    fn done(&self) -> Result<()> {
        if let Some(extra) = self.items.first() {
            bail!("unknown argument \"{extra}\", see `kopermail-gateway help`");
        }
        Ok(())
    }
}

pub fn run(items: Vec<String>) -> Result<()> {
    let mut args = Args { items };
    let data_dir = args.value("--data-dir")?.map(PathBuf::from);
    let paths = Paths::new(data_dir)?;
    let command = match args.next() {
        Some(c) => c,
        // a double click before the setup: say what to do in stead of a error
        None if !is_set_up(&paths) => {
            // first run: the wizard, and when it finished the gateway starts
            if !first_run_wizard(&paths)? {
                first_steps(&paths);
                return Ok(());
            }
            "serve".into()
        }
        None => "serve".into(),
    };
    match command.as_str() {
        "init" => init(&paths, args),
        "setup" => {
            args.done()?;
            setup(&paths)
        }
        "serve" => serve(paths, args),
        "fingerprint" => {
            args.done()?;
            println!(
                "{}",
                crate::tls::fingerprint(&paths).context("run `init` first")?
            );
            Ok(())
        }
        "user" => user(&paths, args),
        "autostart" => autostart(&paths, args),
        "config" => {
            args.done()?;
            let cfg = Config::load(&paths.config())?;
            println!(
                "# {}\n{}",
                paths.config().display(),
                toml::to_string_pretty(&cfg)?
            );
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("kopermail-gateway {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => bail!("unknown command \"{other}\", see `kopermail-gateway help`"),
    }
}

fn is_set_up(paths: &Paths) -> bool {
    paths.cert().is_file() && Users::load(&paths.users()).is_ok_and(|u| !u.list.is_empty())
}

/// The wizard of the first start: a window on windows, the terminal one elsewhere
/// when there is a terminal. True when the setup is done now.
fn first_run_wizard(paths: &Paths) -> Result<bool> {
    #[cfg(windows)]
    {
        crate::tray::setup_window_blocking(paths);
        return Ok(is_set_up(paths));
    }
    #[cfg(not(windows))]
    {
        use std::io::IsTerminal as _;
        if !std::io::stdin().is_terminal() {
            return Ok(false);
        }
        setup(paths)?;
        Ok(is_set_up(paths))
    }
}

fn setup(paths: &Paths) -> Result<()> {
    let mut password = |q: &str| Ok(rpassword::prompt_password(q)?);
    crate::setup::text::run(
        paths,
        &mut std::io::stdin().lock(),
        &mut std::io::stdout(),
        &mut password,
    )
}

fn first_steps(paths: &Paths) {
    println!("kopermail-gateway is not set up yet. In a terminal, run once:\n");
    println!("  kopermail-gateway setup                (step by step)\n\nor by hand:\n");
    println!("  kopermail-gateway init --listen <ip of this machine>:9443");
    println!("  kopermail-gateway user add <name>");
    println!("  kopermail-gateway autostart install    (optional: start at login)");
    println!("  kopermail-gateway                      (runs it, with a tray icon)");
    println!("\ndata folder: {}", paths.root.display());
    println!("more: kopermail-gateway help");
    if cfg!(windows) {
        // started from explorer the window would close before anyone read it
        println!("\nPress Enter to close.");
        let _ = std::io::stdin().lock().read_line(&mut String::new());
    }
}

fn init(paths: &Paths, mut args: Args) -> Result<()> {
    let listen = args.value("--listen")?;
    let names = args.values("--name")?;
    args.done()?;
    let done = crate::setup::apply::init(paths, listen, names, None)?;
    let (cfg, made) = (done.cfg, done.made);
    let fp = done.fingerprint;
    println!("data folder:  {}", paths.root.display());
    println!("listens on:   {}", cfg.listen);
    println!("{}", remote_line(cfg.remote_allowed()));
    println!(
        "certificate:  {}",
        if made {
            "made now"
        } else {
            "kept the existing one"
        }
    );
    println!("fingerprint:  {fp}");
    println!(
        "both also in: {} (tray: Show connection details)",
        done.details.display()
    );
    if cfg.listen == DEFAULT_LISTEN {
        println!("\nNote: 127.0.0.1 is only this machine. For a vm use its host-only ip:");
        println!("  kopermail-gateway init --listen 192.168.122.10:9443");
    } else if cfg!(windows) {
        let port = cfg.listen_addr()?.port();
        println!(
            "\nThe windows firewall blocks the port at first. Allow it once, in a admin PowerShell:"
        );
        println!(
            "  New-NetFirewallRule -DisplayName kopermail-gateway -Direction Inbound -Protocol TCP -LocalPort {port} -Action Allow"
        );
    }
    if Users::load(&paths.users())?.list.is_empty() {
        println!("\nNext: add a user, then start it:");
        println!("  kopermail-gateway user add <name>");
        println!("  kopermail-gateway serve");
    }
    println!("\nIn kopermail: Settings > Gateway, fill in the address, the fingerprint,");
    println!("the user and the password, and pick the accounts.");
    Ok(())
}

/// One line for init about remote mode and how to change it.
fn remote_line(on: bool) -> &'static str {
    if on {
        "remote mode:  on (allow_remote = true), kopermail on other machines may connect"
    } else {
        "remote mode:  off, only this machine. `init --listen IP:PORT` with a network ip turns it on"
    }
}

/// gateway.toml of a older version gets allow_remote written in, so the choice is
/// visible and stays when `listen` is changed later.
fn migrate_config(paths: &Paths, cfg: &mut Config) {
    let Some(on) = cfg.migrate_remote() else {
        return;
    };
    if !paths.config().is_file() {
        return;
    }
    match cfg.save(&paths.config()) {
        Ok(()) => tracing::info!(
            "gateway.toml: added allow_remote = {on} ({})",
            if on {
                "it listened on the network already"
            } else {
                "only this machine"
            }
        ),
        Err(e) => tracing::warn!("could not add allow_remote to gateway.toml: {e:#}"),
    }
}

fn read_password(from_stdin: bool) -> Result<String> {
    if from_stdin {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_owned());
    }
    let first = rpassword::prompt_password("Password: ")?;
    crate::users::check_new_password(&first)?;
    let again = rpassword::prompt_password("Password again: ")?;
    if first != again {
        bail!("the passwords are not the same");
    }
    Ok(first)
}

fn user(paths: &Paths, mut args: Args) -> Result<()> {
    let action = args
        .next()
        .context("user add|passwd|remove NAME, or user list")?;
    let mut users = Users::load(&paths.users())?;
    match action.as_str() {
        "list" => {
            args.done()?;
            if users.list.is_empty() {
                println!("no users yet: kopermail-gateway user add <name>");
            }
            for u in &users.list {
                println!("{}", u.name);
            }
            return Ok(());
        }
        "add" | "passwd" => {
            let stdin = args.flag("--password-stdin");
            let name = args.next().context("which user?")?;
            args.done()?;
            let exists = users.list.iter().any(|u| u.name == name);
            if action == "add" && exists {
                bail!("{name} exists, use `user passwd {name}`");
            }
            if action == "passwd" && !exists {
                bail!("no user {name}");
            }
            let pass = read_password(stdin)?;
            let mode = if action == "add" {
                UserMode::Add
            } else {
                UserMode::Passwd
            };
            crate::setup::apply::save_user(paths, &name, &pass, mode)?;
            println!("{name}: password saved (only a hash is kept)");
            return Ok(());
        }
        "remove" => {
            let name = args.next().context("which user?")?;
            args.done()?;
            if !users.remove(&name) {
                bail!("no user {name}");
            }
            println!(
                "{name} removed; its browser profiles stay in {}",
                paths.profiles().display()
            );
        }
        other => bail!("unknown user command \"{other}\""),
    }
    users.save(&paths.users())
}

fn autostart(paths: &Paths, mut args: Args) -> Result<()> {
    let action = args.next().unwrap_or_else(|| "status".into());
    args.done()?;
    match action.as_str() {
        "install" => {
            crate::autostart::install(paths)?;
            println!("starts at login: {}", crate::autostart::describe());
            println!("(after a move of this program, run install again)");
        }
        "remove" => {
            crate::autostart::remove()?;
            println!("does not start at login any more");
        }
        "status" => println!("start at login: {}", crate::autostart::describe()),
        other => bail!("autostart install|remove|status, not \"{other}\""),
    }
    Ok(())
}

/// Started at login: no console window on windows.
fn detach_console() {
    #[cfg(windows)]
    // SAFETY: plain win32 call, only drops this process from its console.
    unsafe {
        windows_sys::Win32::System::Console::FreeConsole();
    }
}

fn serve(paths: Paths, mut args: Args) -> Result<()> {
    let listen = args.value("--listen")?;
    let browser = args.value("--browser")?;
    let no_tray = args.flag("--no-tray");
    let background = args.flag("--background");
    args.done()?;
    if background {
        detach_console();
    }
    crate::logging::init(&paths.logs(), !background)?;

    let mut cfg = Config::load(&paths.config())?;
    let was_old = cfg.allow_remote.is_none();
    migrate_config(&paths, &mut cfg);
    // flags count for this run only, the file stays as it is
    if let Some(l) = listen {
        cfg.listen = l;
        // a old setup that gave the network ip as flag keeps working; a file that
        // says allow_remote = false still wins
        if was_old {
            cfg.allow_remote = Some(
                cfg.remote_allowed() || cfg.listen_addr().is_ok_and(|a| !a.ip().is_loopback()),
            );
        }
    }
    if let Some(b) = browser {
        BrowserChoice::parse(&b).resolve()?;
        cfg.browser = b;
    }
    cfg.validate()?;
    cfg.check_bind(&paths.config())?;
    if cfg.updates {
        crate::self_update::apply_pending(cfg.listen_addr()?);
    }
    let users = Users::load(&paths.users())?;
    if users.list.is_empty() {
        bail!("no users yet, add one first: kopermail-gateway user add <name>");
    }
    if !paths.cert().is_file() {
        bail!("no certificate yet, run `kopermail-gateway init` first");
    }
    if let Err(e) = cfg.browser_choice().resolve() {
        tracing::warn!("{e:#} (kopermail gets this error until a browser is set)");
    }
    if let Err(e) = crate::tls::write_details(&paths, &cfg.listen) {
        tracing::warn!("cannot write the connection details: {e:#}");
    }
    let tray = cfg.tray && !no_tray;
    if cfg.updates {
        crate::self_update::start();
    }
    let shared = Shared::new(paths, cfg, users);

    // two worker threads are plenty: the work is copying bytes and a few handshakes
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("gateway")
        .enable_all()
        .build()?;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut server = rt.spawn(crate::server::serve(shared.clone(), shutdown_rx));
    {
        let tx = shutdown_tx.clone();
        rt.spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                tracing::info!("stopping");
                let _ = tx.send(true);
            }
        });
    }

    let ctx = crate::tray::Ctx::new(shared.clone(), shutdown_tx.clone(), rt.handle().clone());
    let shown = tray && crate::tray::run(ctx);
    // no tray: wait for ctrl-c, or for the server to stop by itself (a bind error)
    let ended_early = if shown {
        None
    } else {
        rt.block_on(async {
            let mut rx = shutdown_tx.subscribe();
            tokio::select! {
                _ = rx.wait_for(|s| *s) => None,
                r = &mut server => Some(r),
            }
        })
    };
    let _ = shutdown_tx.send(true);
    let result = match ended_early {
        // a finished JoinHandle must not be awaited again
        Some(r) => r.context("server task").and_then(|r| r),
        None => rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(12), server)
                .await
                .context("the browsers did not close in time")?
                .context("server task")?
        }),
    };
    rt.shutdown_timeout(Duration::from_secs(2));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Args {
        Args {
            items: list.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn values_and_flags() {
        let mut a = args(&["--name", "a", "x", "--name", "b", "--no-tray"]);
        assert_eq!(a.values("--name").unwrap(), vec!["a", "b"]);
        assert!(a.flag("--no-tray"));
        assert!(!a.flag("--no-tray"));
        assert_eq!(a.next().as_deref(), Some("x"));
        a.done().unwrap();
    }

    #[test]
    fn missing_values_and_extras_are_errors() {
        assert!(args(&["--listen"]).value("--listen").is_err());
        assert!(args(&["extra"]).done().is_err());
    }

    #[test]
    fn init_with_a_network_ip_turns_remote_mode_on() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().display().to_string();
        let paths = Paths::new(Some(dir.path().to_path_buf())).unwrap();
        // the vm setup: init with its network ip, then serve must accept it
        run(vec![
            "--data-dir".into(),
            d.clone(),
            "init".into(),
            "--listen".into(),
            "100.64.1.2:9443".into(),
        ])
        .unwrap();
        let cfg = Config::load(&paths.config()).unwrap();
        assert_eq!(cfg.allow_remote, Some(true));
        cfg.check_bind(&paths.config()).unwrap();
        // a plain init again keeps it
        run(vec!["--data-dir".into(), d, "init".into()]).unwrap();
        assert_eq!(
            Config::load(&paths.config()).unwrap().allow_remote,
            Some(true)
        );
    }

    #[test]
    fn a_old_config_is_migrated_once() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(Some(dir.path().to_path_buf())).unwrap();
        std::fs::write(paths.config(), "listen = \"192.168.122.10:9443\"\n").unwrap();
        let mut cfg = Config::load(&paths.config()).unwrap();
        migrate_config(&paths, &mut cfg);
        let saved = Config::load(&paths.config()).unwrap();
        assert_eq!(saved.allow_remote, Some(true));
        saved.check_bind(&paths.config()).unwrap();
        // no file: nothing is written
        let empty = tempfile::tempdir().unwrap();
        let paths = Paths::new(Some(empty.path().join("new"))).unwrap();
        let mut cfg = Config::default();
        migrate_config(&paths, &mut cfg);
        assert!(!paths.config().exists());
    }

    #[test]
    fn unknown_command_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().display().to_string();
        assert!(run(vec!["--data-dir".into(), d.clone(), "frobnicate".into()]).is_err());
        assert!(run(vec!["--data-dir".into(), d, "help".into()]).is_ok());
    }
}
