// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Log to logs/gateway.log (kept small) and, when started from a terminal, to stderr.
//! No passwords and no mail data ever reach the log. Mail does pass through the relay
//! (the browser here fetches it), but the relay only forwards those bytes and never logs
//! them. The hello's Debug hides the password.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// one log file is at most this big, then it moves to gateway.log.1 and a new one starts
const MAX_LOG: u64 = 5 * 1024 * 1024;

/// files kept in total: gateway.log plus gateway.log.1 to .4, so never more then 25 MB
const KEEP: usize = 5;

/// A log file that rolls over while the gateway runs (it can run for weeks), not only
/// at start. gateway.log.1 is the newest old one, the oldest falls off.
struct Rolling {
    path: PathBuf,
    max: u64,
    keep: usize,
    file: File,
    size: u64,
}

impl Rolling {
    fn open(path: PathBuf, max: u64, keep: usize) -> std::io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut me = Self {
            path,
            max,
            keep,
            file,
            size,
        };
        if me.size >= me.max {
            me.roll()?;
        }
        Ok(me)
    }

    fn numbered(&self, n: usize) -> PathBuf {
        let mut s = self.path.clone().into_os_string();
        s.push(format!(".{n}"));
        PathBuf::from(s)
    }

    fn roll(&mut self) -> std::io::Result<()> {
        self.file.flush()?;
        let last = self.keep.saturating_sub(1);
        if last == 0 {
            // keep 1: just start the one file over
            self.file = File::create(&self.path)?;
            self.size = 0;
            return Ok(());
        }
        let _ = std::fs::remove_file(self.numbered(last));
        for n in (1..last).rev() {
            let _ = std::fs::rename(self.numbered(n), self.numbered(n + 1));
        }
        std::fs::rename(&self.path, self.numbered(1))?;
        // the logs dir is private already (private_dir in init), the new file sits in it
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = 0;
        Ok(())
    }
}

impl Write for Rolling {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.size > 0 && self.size + buf.len() as u64 > self.max {
            // a failed roll must not stop the logging, write on in the big file
            if let Err(e) = self.roll() {
                eprintln!("gateway log: could not roll over: {e}");
            }
        }
        let n = self.file.write(buf)?;
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// error text in the log is cut here, the tray keeps the whole one
const MAX_DETAIL: usize = 300;

/// A short stable name for a account id in the log ("acct-3f9a1c2e"): the log can
/// still say which account did what, without the id itself.
pub fn pseudo(id: &str) -> String {
    // fnv-1a: the same id gives the same name in every run and on every machine
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("acct-{:08x}", h >> 32)
}

/// Error text for the log: the account id swapped for its pseudonym, and cut short.
pub fn scrub(text: &str, id: &str) -> String {
    let swapped = if id.is_empty() {
        text.to_owned()
    } else {
        text.replace(id, &pseudo(id))
    };
    match swapped.char_indices().nth(MAX_DETAIL) {
        Some((cut, _)) => format!("{}...", swapped.get(..cut).unwrap_or_default()),
        None => swapped,
    }
}

pub fn init(logs: &Path, to_stderr: bool) -> Result<()> {
    crate::files::private_dir(logs)?;
    // the .old of earlier versions, the numbered files took its place
    let _ = std::fs::remove_file(logs.join("gateway.log.old"));
    let file = Rolling::open(logs.join("gateway.log"), MAX_LOG, KEEP)?;
    let filter =
        EnvFilter::try_from_env("KOPERMAIL_GATEWAY_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_target(false)
        .with_writer(Mutex::new(file));
    let stderr_layer = to_stderr.then(|| {
        tracing_subscriber::fmt::layer()
            .with_target(false)
            .with_writer(std::io::stderr)
    });
    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_ids_become_stable_pseudonyms() {
        let a = pseudo("a17f0c9e2b");
        assert_eq!(a, pseudo("a17f0c9e2b"), "same id, same name");
        assert_ne!(a, pseudo("primary"));
        assert!(a.starts_with("acct-") && a.len() == 13, "{a}");
        assert!(!a.contains("a17f0c9e2b"));
    }

    #[test]
    fn errors_lose_the_id_and_get_short() {
        let text = "still a other browser on /data/profiles/bart/a17f0c9e2b: close it";
        let out = scrub(text, "a17f0c9e2b");
        assert!(!out.contains("a17f0c9e2b"), "{out}");
        assert!(out.contains(&pseudo("a17f0c9e2b")), "{out}");
        let long = "é".repeat(1000);
        let cut = scrub(&long, "x");
        assert_eq!(cut.chars().count(), MAX_DETAIL + 3);
        assert_eq!(scrub("plain", ""), "plain");
    }

    #[test]
    fn the_log_rolls_over_and_keeps_five_files() {
        let dir = std::env::temp_dir().join(format!("gw-roll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gateway.log");
        let mut log = Rolling::open(path.clone(), 100, 5).unwrap();
        let line = [b'x'; 40];
        for _ in 0..40 {
            log.write_all(&line).unwrap();
        }
        log.flush().unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "gateway.log",
                "gateway.log.1",
                "gateway.log.2",
                "gateway.log.3",
                "gateway.log.4"
            ]
        );
        for n in &names {
            let len = std::fs::metadata(dir.join(n)).unwrap().len();
            assert!(len <= 100, "{n} is {len}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
