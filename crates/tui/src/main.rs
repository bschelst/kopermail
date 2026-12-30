// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! kopermail-tui: Kopermail in the terminal. Same accounts, cache and gateways as the
//! window app; made for a server or a ssh session, where the gateway does the sign-in.

mod accounts;
mod actions;
mod app;
mod assist;
mod attach;
mod cal;
mod cal_grid;
mod compose;
mod demo;
mod doc;
mod editor;
mod engine;
mod faces;
mod folder_admin;
mod form;
mod gateways;
mod jobs;
mod keys;
mod marks;
mod ops;
mod overlay;
mod people;
mod server;
mod setup;
mod tasks;
mod text;
mod ui;

use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::app::App;
use crate::engine::Msg;

/// how long the loop waits on a key before it looks at the background again
const POLL: Duration = Duration::from_millis(150);

const HELP: &str = "kopermail-tui: Kopermail in the terminal

usage: kopermail-tui [--account N] [--demo] [--no-mouse] [--gateways]

  --account N   start with account N (1 = the first one)
  --demo        made-up mail, no session, nothing on disk
  --no-mouse    start without the mouse, the terminal selects text then
                (m turns the mouse on and off)
  --gateways    set up the gateways with questions: pick one, add one, test
                it, give it accounts. In a pipe it only prints the list
  --help        this text
  --version     the version

Keys: j/k move, enter opens, r reply, R reply all, f forward, c new mail,
s sync, w gateways, m mouse, 1-9 account, q quit. A mail is written in
$VISUAL or $EDITOR (else nano).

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

struct Start {
    account: usize,
    demo: bool,
    mouse: bool,
    gateways: bool,
}

/// None when the program only had to print something (help, version).
fn args() -> Result<Option<Start>> {
    let mut start = Start {
        account: 0,
        demo: false,
        // on by default, the keys at the bottom can be clicked
        mouse: true,
        gateways: false,
    };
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
                start.account = n - 1;
            }
            "--demo" => start.demo = true,
            "--mouse" => start.mouse = true,
            "--no-mouse" => start.mouse = false,
            "--gateways" => start.gateways = true,
            other => bail!("unknown argument {other:?}, see --help"),
        }
    }
    Ok(Some(start))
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

fn run(start: Start) -> Result<()> {
    // the same move as the app, when the terminal version starts first after a update
    settings::migrate_old_dirs().map_err(anyhow::Error::msg)?;
    let dirs = settings::project_dirs()?;
    let data = &settings::data_dir()?;
    let settings_file = settings::default_path()?;
    let s = settings::load(&settings_file);
    if start.gateways {
        return setup::run(data, &settings_file);
    }
    std::fs::create_dir_all(data).context("cannot create the data folder")?;
    log_to(&data.join("tui.log"))?;
    let demo = start.demo;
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
    if start.account >= accounts.len() {
        bail!("there are only {} accounts", accounts.len());
    }
    // a browser profile in use is the one of the window app, never ended from here
    session::yield_profiles();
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
        data.to_path_buf(),
    );
    app.mouse = start.mouse;
    app.agents = s.agents.clone();
    app.switch(start.account);
    // init also puts a panic hook in place that gives the terminal back
    let terminal = ratatui::init();
    // not for a mail with odd html, that crash is caught and the screen stays
    let give_back = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !mail::format::is_drawing() {
            give_back(info);
        }
    }));
    // asked once, before the loop reads the keys: the answer comes on stdin
    app.faces.picker = faces::picker();
    // a paste comes as one piece, not as keys (a new line in it is no enter)
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let result = event_loop(terminal, &mut app, rx);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    if app.mouse {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
    }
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
    let mut mouse_on = false;
    loop {
        if app.mouse != mouse_on {
            mouse(app.mouse)?;
            mouse_on = app.mouse;
        }
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(POLL)? {
            match event::read()? {
                // windows also sends the release, only the press counts
                Event::Key(k) if k.kind == KeyEventKind::Press => keys::on_key(app, k),
                Event::Mouse(m) => keys::on_mouse(app, m),
                Event::Paste(s) => app.form_paste(&s),
                _ => {}
            }
        }
        while let Ok(m) = rx.try_recv() {
            app.on_msg(m);
        }
        if let Some(job) = app.edit.take() {
            let result = in_editor(&mut terminal, mouse_on, job.text());
            let _ = execute!(std::io::stdout(), EnableBracketedPaste);
            app.edited(job, result);
        }
        app.tick();
        if app.quit {
            return Ok(());
        }
    }
}

fn mouse(on: bool) -> Result<()> {
    if on {
        execute!(std::io::stdout(), EnableMouseCapture)?;
    } else {
        execute!(std::io::stdout(), DisableMouseCapture)?;
    }
    Ok(())
}

/// Gives the terminal to the editor and takes it back after, also when the editor
/// failed. The screen is drawn fresh then.
fn in_editor(terminal: &mut DefaultTerminal, mouse_on: bool, text: &str) -> Result<String> {
    let mut out = std::io::stdout();
    if mouse_on {
        let _ = execute!(out, DisableMouseCapture);
    }
    execute!(out, LeaveAlternateScreen)?;
    disable_raw_mode()?;
    let result = compose::edit(text);
    enable_raw_mode()?;
    execute!(out, EnterAlternateScreen)?;
    if mouse_on {
        execute!(out, EnableMouseCapture)?;
    }
    terminal.clear()?;
    result
}
