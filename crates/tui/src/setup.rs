// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! `kopermail-tui --gateways`: the gateways set up by questions on the command line.
//! Pick one to change, test or give accounts, or add a new one. Without a terminal
//! (a pipe) it only prints the list.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use settings::Gateway;

use crate::accounts::{self, Account};
use crate::gateways::{self, Screen};

/// a test that takes longer did not reach the gateway
const TEST_LIMIT: Duration = Duration::from_secs(20);

pub fn run(data: &Path, settings_file: &Path) -> Result<()> {
    let s = settings::load(settings_file);
    let known = accounts::list(&s, data);
    if !std::io::stdin().is_terminal() {
        print!("{}", gateways::report(&s, &known, settings_file));
        return Ok(());
    }
    println!("Kopermail gateways ({})", settings_file.display());
    println!("Close the Kopermail app first, else it can write its own list over this.");
    let mut screen = Screen::open(&s);
    loop {
        println!();
        list(&screen, &known);
        println!();
        let more = if screen.list.len() < settings::MAX_GATEWAYS { ", n = add one" } else { "" };
        let answer = ask(&format!("number = that gateway{more}, q = stop"))?;
        match answer.as_deref() {
            None | Some("q") => return Ok(()),
            Some("n") if !more.is_empty() => add(&mut screen, &known)?,
            Some(a) => match a.parse::<usize>().ok().filter(|n| (1..=screen.list.len()).contains(n)) {
                Some(n) => one(&mut screen, n - 1, &known)?,
                None => println!("? {a}"),
            },
        }
    }
}

fn list(screen: &Screen, known: &[Account]) {
    if screen.list.is_empty() {
        println!("No gateways yet: every account signs in with the browser on this machine.");
        return;
    }
    for (i, g) in screen.list.iter().enumerate() {
        let pw = if screen.has_password.get(&g.id).copied().unwrap_or(false) { "" } else { ", no password" };
        let ready = if g.is_set_up() { "" } else { ", not complete" };
        println!(
            "{}) {}  {}  user {}{pw}{ready}",
            i + 1,
            g.shown_name(),
            show(&g.address),
            show(&g.user)
        );
        println!("   accounts: {}", names(&g.accounts, known));
    }
}

fn show(v: &str) -> String {
    if v.trim().is_empty() { "-".into() } else { crate::text::one_line(v) }
}

fn names(ids: &[String], known: &[Account]) -> String {
    if ids.is_empty() {
        return "none".into();
    }
    ids.iter()
        .map(|id| match known.iter().find(|a| a.id == *id) {
            Some(a) => crate::text::one_line(&a.label),
            None => format!("{id} (unknown)"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A line from the user, trimmed. None at the end of the input (ctrl-d).
fn ask(prompt: &str) -> Result<Option<String>> {
    print!("{prompt}: ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        println!();
        return Ok(None);
    }
    Ok(Some(line.trim().to_owned()))
}

/// A field: enter keeps what it was, a single - empties it.
fn field(name: &str, now: &str) -> Result<Option<String>> {
    let shown = if now.is_empty() { String::new() } else { format!(" [{}]", crate::text::one_line(now)) };
    Ok(ask(&format!("{name}{shown}"))?.map(|a| match a.as_str() {
        "" => now.to_owned(),
        "-" => String::new(),
        _ => a,
    }))
}

/// The password, typed without it showing. None when esc or ctrl-c stopped it.
fn hidden(prompt: &str) -> Result<Option<String>> {
    print!("{prompt}: ");
    std::io::stdout().flush()?;
    enable_raw_mode().context("cannot read the password from the terminal")?;
    let mut pw = String::new();
    let result = loop {
        let Ok(Event::Key(k)) = event::read() else { continue };
        if k.kind != KeyEventKind::Press {
            continue;
        }
        match k.code {
            KeyCode::Enter => break Some(pw),
            KeyCode::Esc => break None,
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => break None,
            KeyCode::Backspace => {
                pw.pop();
            }
            KeyCode::Char(c) if pw.chars().count() < 256 => pw.push(c),
            _ => {}
        }
    };
    disable_raw_mode()?;
    println!();
    Ok(result)
}

/// where a field lives in the gateway
type FieldOf = fn(&mut Gateway) -> &mut String;

/// The fields one by one, each checked at once.
fn edit_fields(g: &mut Gateway, screen: &Screen, known: &[Account]) -> Result<bool> {
    println!("Enter keeps the value in [ ], a - makes it empty.");
    println!("The fingerprint: `kopermail-gateway fingerprint` on the gateway, or the phone app.");
    let steps: [(&str, FieldOf); 4] = [
        ("name", |g| &mut g.name),
        ("address (host:port)", |g| &mut g.address),
        ("fingerprint", |g| &mut g.fingerprint),
        ("user", |g| &mut g.user),
    ];
    for (name, at) in steps {
        loop {
            let now = at(g).clone();
            let Some(v) = field(name, &now)? else { return Ok(false) };
            let mut next = g.clone();
            *at(&mut next) = v;
            next.name = settings::clean_gateway_name(&next.name);
            match gateways::check(&next, &screen.list, known) {
                Ok(()) => {
                    *g = next;
                    break;
                }
                Err(e) => println!("  {e:#}"),
            }
        }
    }
    Ok(true)
}

fn add(screen: &mut Screen, known: &[Account]) -> Result<()> {
    let Some(mut g) = screen.added() else { return Ok(()) };
    println!("New gateway {}.", g.id);
    if !edit_fields(&mut g, screen, known)? {
        return Ok(());
    }
    let mut list = screen.list.clone();
    list.push(g.clone());
    screen.save(list)?;
    println!("Saved.");
    password(screen, &g.id)?;
    pick_accounts(screen, &g.id, known)?;
    test(screen, &g.id)
}

fn one(screen: &mut Screen, i: usize, known: &[Account]) -> Result<()> {
    loop {
        let Some(g) = screen.list.get(i).cloned() else { return Ok(()) };
        println!();
        println!("{}  {}", g.id, g.shown_name());
        println!("  address      {}", show(&g.address));
        println!("  user         {}", show(&g.user));
        println!("  fingerprint  {}", show(&g.fingerprint));
        let pw = screen.has_password.get(&g.id).copied().unwrap_or(false);
        println!("  password     {}", if pw { "in the keyring" } else { "missing" });
        println!("  accounts     {}", names(&g.accounts, known));
        let answer = ask("e = edit, p = password, a = accounts, t = test, d = delete, b = back")?;
        match answer.as_deref() {
            None | Some("b") | Some("") => return Ok(()),
            Some("e") => {
                let mut changed = g.clone();
                if edit_fields(&mut changed, screen, known)? {
                    let list = screen
                        .list
                        .iter()
                        .map(|x| if x.id == g.id { changed.clone() } else { x.clone() })
                        .collect();
                    screen.save(list)?;
                    println!("Saved.");
                }
            }
            Some("p") => password(screen, &g.id)?,
            Some("a") => pick_accounts(screen, &g.id, known)?,
            Some("t") => test(screen, &g.id)?,
            Some("d") => {
                if ask(&format!("delete {} and its password? y/n", g.shown_name()))?.as_deref() == Some("y") {
                    screen.delete(&g.id)?;
                    println!("Deleted.");
                    return Ok(());
                }
            }
            Some(a) => println!("? {a}"),
        }
    }
}

fn password(screen: &mut Screen, id: &str) -> Result<()> {
    match hidden("password (not shown, esc skips)")? {
        Some(pw) if !pw.is_empty() => match screen.set_password(id, &pw) {
            Ok(()) => println!("Password in the keyring."),
            Err(e) => println!("  {e:#}"),
        },
        _ => println!("Password not changed."),
    }
    Ok(())
}

/// The accounts with a mark: a number puts it on this gateway or takes it off.
fn pick_accounts(screen: &mut Screen, id: &str, known: &[Account]) -> Result<()> {
    loop {
        let Some(g) = screen.list.iter().find(|g| g.id == id).cloned() else { return Ok(()) };
        println!("Accounts that go through {}:", g.shown_name());
        for (i, a) in known.iter().enumerate() {
            let here = g.accounts.contains(&a.id);
            let elsewhere = screen
                .list
                .iter()
                .find(|x| x.id != g.id && x.accounts.contains(&a.id))
                .map(|x| format!("  (now on {})", x.shown_name()))
                .unwrap_or_default();
            let mark = if here { "x" } else { " " };
            println!("  {}) [{mark}] {}{elsewhere}", i + 1, crate::text::one_line(&a.label));
        }
        let answer = ask("number = on/off, enter = done")?;
        let Some(n) = answer.as_deref().filter(|a| !a.is_empty()) else { return Ok(()) };
        match n.parse::<usize>().ok().and_then(|n| known.get(n.wrapping_sub(1))) {
            Some(a) => {
                screen.toggle_account(id, &a.id)?;
            }
            None => println!("? {n}"),
        }
    }
}

/// Address, certificate and password, no browser starts.
fn test(screen: &Screen, id: &str) -> Result<()> {
    let Some(g) = screen.list.iter().find(|g| g.id == id) else { return Ok(()) };
    if ask("test the connection now? y/n")?.as_deref() != Some("y") {
        return Ok(());
    }
    let Some(target) = gateways::target_of(g) else {
        println!("Not complete: address, fingerprint and user are all needed.");
        return Ok(());
    };
    print!("Testing {}... ", g.shown_name());
    std::io::stdout().flush()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the runtime")?;
    let result = rt.block_on(async { tokio::time::timeout(TEST_LIMIT, session::remote::probe(&target)).await });
    match result {
        Ok(Ok(())) => println!("ok, address, certificate and password are right."),
        Ok(Err(e)) => println!("failed: {e}"),
        Err(_) => println!("no answer in {} seconds.", TEST_LIMIT.as_secs()),
    }
    Ok(())
}

