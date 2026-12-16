// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Logging that keeps people's data out: the level can change while running, the file
//! log masks mail addresses and tokens, and the sent log only keeps counts and domains.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Registry, reload};

/// a log file bigger than this is packed (gzip) to .1.gz and a new one starts
const MAX_LOG: u64 = 5 * 1024 * 1024;
const MAX_SENT_LOG: u64 = 5 * 1024 * 1024;
/// packed old versions kept per log, the oldest goes
const KEEP_OLD: usize = 5;

/// name.log.N.gz
fn old_version(path: &Path, n: usize) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{n}.gz"));
    path.with_file_name(name)
}

/// Move the full log aside: .4.gz becomes .5.gz (the old .5 goes), and so on, the
/// current one is packed to .1.gz. The caller starts a new empty file after it.
fn rotate(path: &Path) -> std::io::Result<()> {
    let _ = fs::remove_file(old_version(path, KEEP_OLD));
    for n in (1..KEEP_OLD).rev() {
        let from = old_version(path, n);
        if from.exists() {
            fs::rename(&from, old_version(path, n + 1))?;
        }
    }
    let mut src = File::open(path)?;
    let out = open_private(&old_version(path, 1))?;
    let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
    std::io::copy(&mut src, &mut gz)?;
    gz.finish()?;
    // emptied, not removed: the open handle keeps writing to the same file
    OpenOptions::new().write(true).truncate(true).open(path)?;
    Ok(())
}

static FILTER: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();
static TO_FILE: AtomicBool = AtomicBool::new(false);
static FILE: OnceLock<Mutex<Option<(PathBuf, File)>>> = OnceLock::new();

pub fn log_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

/// Start logging. `RUST_LOG` wins over the setting when it is set.
pub fn init(level: &str, to_file: bool, dir: &Path) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| filter_for(level));
    let (filter, handle) = reload::Layer::new(filter);
    let _ = FILTER.set(handle);
    let _ = FILE.set(Mutex::new(None));
    set_file(to_file, dir);
    let _ = tracing_subscriber::registry()
        .with(filter)
        // no colour codes: both layers share the formatted span fields, and colour from the
        // terminal one ended up in the log file (session{acct=...} with escape codes)
        // the terminal only gets warnings and errors, the rest is in the log file (every
        // drawn mail on the terminal was too much). RUST_LOG set: all of it, for debugging
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(std::io::stderr)
                .with_filter(if std::env::var_os("RUST_LOG").is_some() {
                    tracing_subscriber::filter::LevelFilter::TRACE
                } else {
                    tracing_subscriber::filter::LevelFilter::WARN
                }),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(|| FileWriter),
        )
        .try_init();
}

fn filter_for(level: &str) -> EnvFilter {
    // the level is for our own code. The ui, graphics and d-bus libraries write a line
    // per frame on debug (a11y updates, frame timing), those stay at warn or info.
    let noisy = [
        "gpui",
        "gpui_kit",
        "gpui_component",
        "blade_graphics",
        "wgpu",
        "wgpu_core",
        "wgpu_hal",
        "naga",
        "ksni",
        "hyper",
        "reqwest",
        "rustls",
        "cosmic_text",
        "fontdb",
        "calloop",
        "smithay_client_toolkit",
        // the new drawing engine: thousands of lines per mail, with the links of that mail
        // in it, and the log was full in two minutes
        "style",
        "selectors",
        "stylo",
        "stylo_taffy",
        "taffy",
        "parley",
        "blitz_dom",
        "blitz_html",
        "blitz_paint",
    ];
    let cap = match level {
        "error" => "error",
        "warn" => "warn",
        _ => "warn",
    };
    let mut spec = level.to_owned();
    for crate_name in noisy {
        spec.push_str(&format!(",{crate_name}={cap}"));
    }
    // the d-bus side of the desktop portal (save dialog, notifications) warns about
    // things that are fine, like a request that closed before its properties were read
    // the html parser warns many lines per mail ("foster parenting not implemented"),
    // nothing we can act on, only its errors
    for crate_name in ["zbus", "ashpd", "html5ever", "markup5ever"] {
        spec.push_str(&format!(",{crate_name}=error"));
    }
    EnvFilter::new(spec)
}

pub fn set_level(level: &str) {
    if let Some(h) = FILTER.get() {
        let _ = h.reload(filter_for(level));
    }
}

pub fn set_file(on: bool, dir: &Path) {
    TO_FILE.store(on, Ordering::SeqCst);
    let Some(slot) = FILE.get() else {
        return;
    };
    let Ok(mut slot) = slot.lock() else {
        return;
    };
    if !on {
        *slot = None;
        return;
    }
    if slot.is_some() {
        return;
    }
    let path = dir.join("kopermail.log");
    if fs::create_dir_all(dir).is_ok()
        && let Ok(f) = open_private(&path)
    {
        *slot = Some((path, f));
    }
}

/// Append, and on unix only the user can read it.
fn open_private(path: &Path) -> std::io::Result<File> {
    let mut o = OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    o.open(path)
}

struct FileWriter;

impl std::io::Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !TO_FILE.load(Ordering::Relaxed) {
            return Ok(buf.len());
        }
        let Some(slot) = FILE.get() else {
            return Ok(buf.len());
        };
        let Ok(mut slot) = slot.lock() else {
            return Ok(buf.len());
        };
        if let Some((path, file)) = slot.as_mut() {
            let text = redact(&String::from_utf8_lossy(buf));
            let _ = file.write_all(text.as_bytes());
            if file.metadata().is_ok_and(|m| m.len() > MAX_LOG) {
                let _ = file.flush();
                if rotate(path).is_ok()
                    && let Ok(f) = open_private(path)
                {
                    *file = f;
                }
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Mask what points to people or opens their account: mail addresses keep only the
/// domain, long token-like words (jwt, bearer) go entirely.
pub fn redact(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut word = String::new();
    // the word after "Bearer" is a token whatever its length
    let mut after_bearer = false;
    let mut flush = |word: &mut String, out: &mut String| {
        if word.is_empty() {
            return;
        }
        if after_bearer {
            out.push_str("<token>");
            after_bearer = false;
        } else {
            out.push_str(&mask(word));
            after_bearer = word.eq_ignore_ascii_case("bearer");
        }
        word.clear();
    };
    for c in line.chars() {
        if c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '<' | '>' | ',' | ';' | '(' | ')' | '[' | ']'
            )
        {
            flush(&mut word, &mut out);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

fn mask(word: &str) -> String {
    if let Some((local, domain)) = word.split_once('@')
        && !local.is_empty()
        && domain.contains('.')
    {
        return format!("***@{domain}");
    }
    // a long host name (an mcas proxy host) is no token: lower case, digits, '-' and '.'
    let host = word.contains('.')
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'));
    let tokenish = !host
        && word.len() >= 40
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '=' | '+' | '/'));
    if tokenish {
        return "<token>".into();
    }
    word.to_owned()
}

/// One line in the sent log, nothing that is in the mail itself unless asked.
pub fn sent_line(
    when: i64,
    recipients: &[String],
    attachments: usize,
    subject: Option<&str>,
    result: &str,
) -> String {
    let mut domains: Vec<String> = recipients
        .iter()
        .filter_map(|r| mail::bare_address(r))
        .filter_map(|a| a.split_once('@').map(|(_, d)| d.to_ascii_lowercase()))
        .collect();
    domains.sort();
    domains.dedup();
    let time = chrono::DateTime::from_timestamp(when, 0)
        .map(|t| t.to_rfc3339())
        .unwrap_or_default();
    let mut v = serde_json::json!({
        "time": time,
        "recipients": recipients.len(),
        "domains": domains,
        "attachments": attachments,
        "result": result,
    });
    if let Some(s) = subject {
        v["subject"] = serde_json::json!(s.chars().take(200).collect::<String>());
    }
    v.to_string()
}

pub fn append_sent(dir: &Path, line: &str) {
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join("sent.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_SENT_LOG) {
        let _ = rotate(&path);
    }
    if let Ok(mut f) = open_private(&path) {
        let _ = writeln!(f, "{line}");
    }
}

/// The last `n` lines of the sent log, newest first.
pub fn read_sent(dir: &Path, n: usize) -> Vec<String> {
    let text = fs::read_to_string(dir.join("sent.log")).unwrap_or_default();
    text.lines().rev().take(n).map(str::to_owned).collect()
}

pub fn clear(dir: &Path) -> std::io::Result<()> {
    for base in ["kopermail.log", "sent.log"] {
        let path = dir.join(base);
        let mut all = vec![path.clone(), path.with_extension("log.1")];
        all.extend((1..=KEEP_OLD + 1).map(|n| old_version(&path, n)));
        for p in all {
            match fs::remove_file(p) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    // the open log file starts again
    if let Some(slot) = FILE.get()
        && let Ok(mut slot) = slot.lock()
        && let Some((path, file)) = slot.as_mut()
        && let Ok(f) = open_private(path)
    {
        *file = f;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_parser_only_logs_errors() {
        let spec = filter_for("debug").to_string();
        assert!(spec.contains("html5ever=error"), "{spec}");
        assert!(spec.contains("markup5ever=error"), "{spec}");
        // the own level stays as it was asked
        assert!(spec.split(',').any(|d| d == "debug"), "{spec}");
    }

    #[test]
    fn bearer_tokens_never_reach_the_log() {
        let line = r#"{"Authorization":"Bearer 9d025ee4abc"} Authorization: bearer short1"#;
        let out = redact(line);
        assert!(!out.contains("9d025ee4abc"), "{out}");
        assert!(!out.contains("short1"), "{out}");
        assert!(out.contains("Bearer <token>"));
    }

    #[test]
    fn rotation_packs_and_keeps_five() {
        use std::io::Read as _;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("x.log");
        for round in 0..8 {
            fs::write(&log, format!("round {round}\n")).unwrap();
            rotate(&log).unwrap();
            assert_eq!(
                fs::read_to_string(&log).unwrap(),
                "",
                "emptied after round {round}"
            );
        }
        // five packed versions, the newest is .1
        for n in 1..=KEEP_OLD {
            assert!(old_version(&log, n).exists(), "{n}");
        }
        assert!(!old_version(&log, KEEP_OLD + 1).exists());
        let mut text = String::new();
        flate2::read::GzDecoder::new(File::open(old_version(&log, 1)).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "round 7\n");
    }

    #[test]
    fn ui_libraries_stay_quiet_on_detailed() {
        let f = filter_for("debug").to_string();
        // the filter prints its parts in its own order
        assert!(f.split(',').any(|d| d == "debug"), "{f}");
        assert!(f.contains("gpui=warn"), "{f}");
        // these print the html of a mail, links and all
        assert!(f.contains("style=warn") && f.contains("selectors=warn"), "{f}");
    }

    #[test]
    fn a_long_host_is_no_token() {
        let line = "page is on contoso-onmicrosoft-com.access.mcas.ms";
        assert_eq!(redact(line), line);
    }

    #[test]
    fn addresses_and_tokens_are_masked() {
        let line = "sent to jan.peeters@contoso.com (Ann <ann@x.org>) Bearer eyJ0eXAiOiJKV1QiLCJhbGciOiJSUzI1NiIsImtpZCI6Im";
        let r = redact(line);
        assert!(!r.contains("peeters"));
        assert!(r.contains("***@contoso.com"));
        assert!(r.contains("<***@x.org>"));
        assert!(r.contains("Bearer <token>"));
        assert_eq!(redact("plain words stay"), "plain words stay");
    }

    #[test]
    fn sent_line_keeps_only_counts_and_domains() {
        let l = sent_line(
            0,
            &[
                "Ann <ann@x.org>".into(),
                "bob@X.org".into(),
                "c@y.be".into(),
            ],
            2,
            None,
            "sent",
        );
        assert!(l.contains("\"recipients\":3"));
        assert!(l.contains("\"domains\":[\"x.org\",\"y.be\"]"));
        assert!(!l.contains("ann"));
        assert!(!l.contains("subject"));
    }
}
