// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The side of the app: start the helper, hear what it tells, ask it things.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

use anyhow::{Context as _, Result};

use crate::{Ask, Event, WORKER_ARG};

/// a line of the helper is never longer, a broken one may not fill the memory
const MAX_LINE: u64 = 64 * 1024;

/// One time dictating. Dropping it ends the helper at once.
pub struct Dictation {
    asks: Option<Sender<Ask>>,
    child: std::sync::Arc<std::sync::Mutex<Child>>,
    /// a normal stop: the helper may finish the last sentence
    stopping: bool,
}

impl Dictation {
    /// `heard` runs on a thread of its own for everything the helper tells. The last one
    /// is always Ended or Failed.
    pub fn start(program: &Path, model: &Path, language: &str, mut heard: impl FnMut(Event) + Send + 'static) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.arg(WORKER_ARG)
            .arg(model)
            .arg(language)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().context("the speech helper does not start")?;
        let mut stdin = child.stdin.take().context("no way to talk to the speech helper")?;
        let stdout = child.stdout.take().context("no way to hear the speech helper")?;
        let child = std::sync::Arc::new(std::sync::Mutex::new(child));
        let (asks, rx) = std::sync::mpsc::channel::<Ask>();
        std::thread::Builder::new().name("dictate-ask".into()).spawn(move || {
            for ask in rx {
                let Ok(line) = serde_json::to_string(&ask) else { continue };
                if writeln!(stdin, "{line}").and_then(|()| stdin.flush()).is_err() {
                    return;
                }
            }
        })?;
        let ended = child.clone();
        std::thread::Builder::new().name("dictate-hear".into()).spawn(move || {
            let mut from = BufReader::new(stdout);
            let mut last = false;
            let mut line = String::new();
            while !last {
                line.clear();
                match from.by_ref().take(MAX_LINE).read_line(&mut line) {
                    Ok(n) if n > 0 => {}
                    _ => break,
                }
                if let Ok(ev) = serde_json::from_str::<Event>(&line) {
                    last = matches!(ev, Event::Ended | Event::Failed { .. });
                    heard(ev);
                }
            }
            if let Ok(mut c) = ended.lock() {
                // after its last word there is nothing it still has to do
                let _ = c.kill();
                let _ = c.wait();
            }
            if !last {
                heard(Event::Failed { message: "the speech helper stopped by itself".into() });
            }
        })?;
        Ok(Self { asks: Some(asks), child, stopping: false })
    }

    pub fn ask(&self, ask: Ask) {
        if let Some(a) = &self.asks {
            let _ = a.send(ask);
        }
    }

    /// Close the microphone, the last sentence still comes and then Ended.
    pub fn stop(&mut self) {
        self.stopping = true;
        self.ask(Ask::Stop);
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.asks = None;
        // not waiting for the lock: the other thread has it only when it is ending already
        if let Ok(mut c) = self.child.try_lock() {
            let _ = c.kill();
        }
    }
}
