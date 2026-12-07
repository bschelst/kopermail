// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! kopermail-tui: Kopermail in the terminal. Same accounts, cache and gateways as the
//! window app; made for a server or a ssh session, where the gateway does the sign-in.

mod accounts;
mod app;
mod demo;
mod engine;
mod keys;
mod text;
mod ui;

use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::app::App;
use crate::engine::Msg;

/// how long the loop waits on a key before it looks at the background again
const POLL: Duration = Duration::from_millis(150);

const HELP: &str = "kopermail-tui: Kopermail in the terminal

usage: kopermail-tui [--account N] [--demo]

  --account N   start with account N (1 = the first one)
  --demo        made-up mail, no session, nothing on disk
  --help        this text
  --version     the version

The accounts, the mail cache and the gateways are the ones of the Kopermail app.
A account that was never signed in, signs in through its gateway (Open page in
the phone app) or once in the Kopermail app.";

fn main() -> ExitCode {
    match args().and_then(|start| start.map(run).transpose()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kopermail-tui: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// None when the program only had to print something (help, version).
fn args() -> Result<Option<(usize, bool)>> {
    let mut start = 0;
    let mut demo = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(None);
            }
            "--version" | "-V" => {
                println!("kopermail-tui {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--account" => {
                let n: usize = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| (1..=99).contains(n))
                    .context("--account wants a number from 1")?;
                start = n - 1;
            }
            "--demo" => demo = true,
            other => bail!("unknown argument {other:?}, see --help"),
        }
    }
    Ok(Some((start, demo)))
}

/// The log goes to a file: the terminal is the screen. Only for the user, it can hold
/// mail adresses.
fn log_to(path: &std::path::Path) -> Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let file = o.open(path).context("cannot open the log file")?;
    let filter = tracing_subscriber::EnvFilter::try_from_env("KOPERMAIL_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .init();
    Ok(())
}

fn run((start, demo): (usize, bool)) -> Result<()> {
    let dirs = settings::project_dirs()?;
    let data = dirs.data_dir();
    std::fs::create_dir_all(data).context("cannot create the data folder")?;
    log_to(&data.join("tui.log"))?;
    let s = settings::load(&settings::default_path()?);
    // the demo shows no real account and does not touch the keyring
    let (accounts, key) = if demo {
        (vec![accounts::demo()], String::new())
    } else {
        // the keyring before the runtime: inside it the keyring backend blocks
        let accounts = accounts::list(&s, data);
        let (key, _) = vault::cache_key(&dirs.config_dir().join("cache.key"))
            .context("cannot get the key of the mail cache")?;
        (accounts, key.hex().to_owned())
    };
    if start >= accounts.len() {
        bail!("there are only {} accounts", accounts.len());
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("cannot start the runtime")?;
    let (tx, rx) = unbounded_channel();
    let mut app = App::new(
        accounts,
        key,
        s.general.browser.clone(),
        rt.handle().clone(),
        tx,
        demo,
    );
    app.switch(start);
    // init also puts a panic hook in place that gives the terminal back
    let terminal = ratatui::init();
    let result = event_loop(terminal, &mut app, rx);
    ratatui::restore();
    drop(app);
    rt.shutdown_timeout(Duration::from_secs(2));
    result
}

fn event_loop(
    mut terminal: DefaultTerminal,
    app: &mut App,
    mut rx: UnboundedReceiver<Msg>,
) -> Result<()> {
    loop {
        terminal.draw(|f| ui::draw(f, app))?;
        // windows also sends the release, only the press counts
        if event::poll(POLL)?
            && let Event::Key(k) = event::read()?
            && k.kind == KeyEventKind::Press
        {
            keys::on_key(app, k);
        }
        while let Ok(m) = rx.try_recv() {
            app.on_msg(m);
        }
        app.tick();
        if app.quit {
            return Ok(());
        }
    }
}
