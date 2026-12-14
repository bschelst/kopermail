// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! `kopermail-gateway setup`: the wizard in a terminal, for machines without the
//! window (linux, mac) or over ssh. Same steps and checks as the window.

use std::io::{BufRead, Write};

use anyhow::{Result, bail};

use super::{REMOTE_WARNING, Step, WELCOME, Wizard, browser_lines, summary};
use crate::config::{Config, Paths};

/// Ask one line; empty keeps `current`. End of input stops the wizard.
fn ask<R: BufRead, W: Write>(r: &mut R, w: &mut W, q: &str, current: &str) -> Result<String> {
    if current.is_empty() {
        write!(w, "{q}: ")?;
    } else {
        write!(w, "{q} [{current}]: ")?;
    }
    w.flush()?;
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        bail!("setup stopped, nothing was changed");
    }
    let line = line.trim();
    Ok(if line.is_empty() {
        current.to_owned()
    } else {
        line.to_owned()
    })
}

fn yes<R: BufRead, W: Write>(r: &mut R, w: &mut W, q: &str, current: bool) -> Result<bool> {
    let a = ask(r, w, &format!("{q} (y/n)"), if current { "y" } else { "n" })?;
    Ok(a.eq_ignore_ascii_case("y") || a.eq_ignore_ascii_case("yes"))
}

/// Fill in the answers of one step.
fn step<R: BufRead, W: Write>(
    wiz: &mut Wizard,
    r: &mut R,
    w: &mut W,
    password: &mut dyn FnMut(&str) -> Result<String>,
    paths: &Paths,
) -> Result<()> {
    match wiz.step {
        Step::Welcome => {
            writeln!(w, "{WELCOME}\n")?;
            ask(r, w, "Press Enter to start", "")?;
        }
        Step::Address => {
            wiz.network = yes(
                r,
                w,
                "Let Kopermail on another machine connect",
                wiz.network,
            )?;
            if wiz.network {
                writeln!(w, "{REMOTE_WARNING}")?;
                wiz.ip = ask(r, w, "IP address of this machine to listen on", &wiz.ip)?;
                wiz.allow_remote =
                    yes(r, w, "Allow connections from the network", wiz.allow_remote)?;
            }
        }
        Step::Port => wiz.port = ask(r, w, "Port", &wiz.port)?,
        Step::User => {
            wiz.user = ask(r, w, "User name for Kopermail", &wiz.user)?;
            if super::apply::user_exists(paths, &wiz.user)? {
                writeln!(
                    w,
                    "{} exists, leave the password empty to keep it.",
                    wiz.user
                )?;
            }
            wiz.password = password("Password (12 characters or more): ")?;
            wiz.again = password("Password again: ")?;
        }
        Step::Browser => {
            let cfg = Config::load(&paths.config()).unwrap_or_default();
            for line in browser_lines(&cfg) {
                writeln!(w, "{line}")?;
            }
            ask(r, w, "\nPress Enter to save the setup", "")?;
        }
        Step::Summary => {}
    }
    Ok(())
}

/// Run all steps; a wrong answer asks that step again.
pub fn run<R: BufRead, W: Write>(
    paths: &Paths,
    r: &mut R,
    w: &mut W,
    password: &mut dyn FnMut(&str) -> Result<String>,
) -> Result<()> {
    let mut wiz = Wizard::new(paths, None);
    while wiz.step != Step::Summary {
        writeln!(
            w,
            "\n== {} ({}/{}) ==",
            wiz.step.title(),
            wiz.step.index() + 1,
            Step::ALL.len()
        )?;
        step(&mut wiz, r, w, password, paths)?;
        if let Err(e) = wiz.next(paths) {
            writeln!(w, "\n{e}")?;
        }
    }
    if let Some(done) = &wiz.done {
        writeln!(w, "\n== {} ==\n{}", Step::Summary.title(), summary(done))?;
        writeln!(w, "\nStart it with: kopermail-gateway")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_run_with_one_wrong_answer() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(Some(dir.path().to_path_buf())).unwrap();
        // welcome, network yes, ip, opt in, port (wrong, then right), user, browser
        let input = "\ny\n10.0.0.5\ny\n99999\n\n9500\nbart\n\n";
        let mut out = Vec::new();
        let mut pw = |_: &str| Ok("correct horse battery".to_owned());
        run(&paths, &mut input.as_bytes(), &mut out, &mut pw).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("The port is a number"), "{text}");
        assert!(text.contains("10.0.0.5:9500"), "{text}");
        let cfg = Config::load(&paths.config()).unwrap();
        assert_eq!(cfg.listen, "10.0.0.5:9500");
        assert_eq!(cfg.allow_remote, Some(true));
    }

    #[test]
    fn end_of_input_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(Some(dir.path().to_path_buf())).unwrap();
        let mut pw = |_: &str| Ok(String::new());
        assert!(run(&paths, &mut "\nn\n".as_bytes(), &mut Vec::new(), &mut pw).is_err());
        assert!(!paths.config().exists());
    }
}
