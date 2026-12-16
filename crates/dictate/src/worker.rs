// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The helper process: microphone in, json lines out. It never writes sound or text to
//! the disk or to a log.

use std::io::{BufRead as _, Write as _};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};

use crate::cut::Cutter;
use crate::{Ask, Event};

const LEVEL_EVERY: Duration = Duration::from_millis(100);
/// parts of sound that may wait, about 6 s
const MIC_QUEUE: usize = 128;
/// nothing from the microphone this long: it hangs
const MIC_SILENT: Duration = Duration::from_secs(5);

/// No sound at all since the microphone opened: most likely it is muted
const MUTED_AFTER: Duration = Duration::from_secs(3);
/// It gave sound before. Some headsets send zeros while nobody speaks, so wait longer
const MUTED_LATER: Duration = Duration::from_secs(20);
/// quieter than the smallest step of a 16 bit sound card, so really nothing
const ZERO: f32 = 1e-5;

/// Sees that a microphone is open but gives only zeros. A muted one still "records".
struct Muted {
    since: Instant,
    heard: bool,
    told: bool,
}

impl Muted {
    fn new(now: Instant) -> Self {
        Self { since: now, heard: false, told: false }
    }

    /// Some when the app has to know it: true is silent, false is sound again.
    fn see(&mut self, part: &[f32], now: Instant) -> Option<bool> {
        if part.iter().any(|s| s.abs() > ZERO) {
            self.since = now;
            self.heard = true;
            return std::mem::take(&mut self.told).then_some(false);
        }
        let limit = if self.heard { MUTED_LATER } else { MUTED_AFTER };
        let tell = !self.told && now.duration_since(self.since) >= limit;
        self.told |= tell;
        tell.then_some(true)
    }
}

fn tell(ev: &Event) {
    let Ok(line) = serde_json::to_string(ev) else {
        return;
    };
    let mut out = std::io::stdout().lock();
    // the app is gone, then nobody needs this helper
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// `--dictate-worker <model> <language>`, gives the exit code.
pub fn run(args: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    let mut args = args.skip_while(|a| a != crate::WORKER_ARG).skip(1);
    let model = args.next().map(PathBuf::from);
    let language = args.next().and_then(|l| l.into_string().ok());
    let done = match (model, language) {
        (Some(m), Some(l)) => dictate(m, &l),
        _ => Err(anyhow::anyhow!("the model and the language are missing")),
    };
    match done {
        Ok(()) => {
            tell(&Event::Ended);
            0
        }
        Err(e) => {
            tell(&Event::Failed { message: format!("{e:#}") });
            1
        }
    }
}

fn known(language: &str) -> &'static str {
    crate::language(language).map_or("en", |l| l.0)
}

/// The questions of the app. A closed pipe is a stop.
fn listen_to_app() -> Result<Receiver<Ask>> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("ask".into()).spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Ok(ask) = serde_json::from_str(&line)
                && tx.send(ask).is_err()
            {
                return;
            }
        }
        let _ = tx.send(Ask::Stop);
    })?;
    Ok(rx)
}

#[cfg(speech)]
type Job = (Vec<f32>, &'static str);

/// The model on its own thread, so the microphone goes on while a sentence is worked out.
#[cfg(speech)]
fn start_engine(model: PathBuf) -> Result<(Sender<Job>, std::thread::JoinHandle<()>)> {
    let mut engine = crate::engine::Engine::load(&model)?;
    let (tx, rx) = channel::<Job>();
    let thread = std::thread::Builder::new().name("speech".into()).spawn(move || {
        for (sound, language) in rx {
            tell(&Event::Busy);
            match engine.text(&sound, language) {
                // also when it is empty: the app then stops showing that it is busy
                Ok(text) => tell(&Event::Text { text }),
                Err(_) => tell(&Event::Skipped),
            }
        }
    })?;
    Ok((tx, thread))
}

#[cfg(speech)]
fn dictate(model: PathBuf, language: &str) -> Result<()> {
    let asks = listen_to_app()?;
    let (jobs, thread) = start_engine(model)?;
    let done = hear(&asks, known(language), &jobs);
    // also after an error: what was said before it still gets written
    drop(jobs);
    let _ = thread.join();
    done
}

/// Microphone to sentences, until the app says stop.
#[cfg(speech)]
fn hear(asks: &Receiver<Ask>, mut language: &'static str, jobs: &Sender<Job>) -> Result<()> {
    // loading a model takes a moment. Stopped in that time: the microphone stays closed
    let early: Vec<Ask> = asks.try_iter().collect();
    if early.contains(&Ask::Stop) {
        return Ok(());
    }
    for ask in early {
        if let Ask::Language { code } = ask {
            language = known(&code);
        }
    }
    let mut mic = None;
    let (tx, mut sound) = sync_channel(MIC_QUEUE);
    mic.replace(crate::mic::open(tx)?);
    tell(&Event::Listening);
    let mut cutter = Cutter::default();
    let mut told = Instant::now();
    let mut last = Instant::now();
    let mut muted = Muted::new(last);
    'all: loop {
        for ask in asks.try_iter() {
            match ask {
                Ask::Stop => break 'all,
                // the microphone really closes, the light of the system goes off too
                Ask::Pause => {
                    mic = None;
                    // nobody reads the old one any more, its thread must not wait for that
                    sound = sync_channel(1).1;
                    cutter.finish().into_iter().for_each(|s| drop(jobs.send((s, language))));
                    tell(&Event::Level { value: 0.0 });
                }
                Ask::Resume if mic.is_none() => {
                    let (tx, rx) = sync_channel(MIC_QUEUE);
                    sound = rx;
                    mic = Some(crate::mic::open(tx)?);
                    last = Instant::now();
                    muted = Muted::new(last);
                    tell(&Event::Listening);
                }
                Ask::Resume => {}
                Ask::Language { code } => {
                    cutter.finish().into_iter().for_each(|s| drop(jobs.send((s, language))));
                    language = known(&code);
                }
            }
        }
        if mic.is_none() {
            std::thread::sleep(LEVEL_EVERY);
            continue;
        }
        match sound.recv_timeout(LEVEL_EVERY) {
            Ok(part) => {
                last = Instant::now();
                let part = part?;
                if let Some(on) = muted.see(&part, last) {
                    tell(&Event::Silence { on });
                }
                for sentence in cutter.push(&part) {
                    jobs.send((sentence, language)).context("the speech model stopped")?;
                }
            }
            Err(RecvTimeoutError::Timeout) if last.elapsed() < MIC_SILENT => {}
            Err(_) => anyhow::bail!("the microphone gives no sound"),
        }
        if told.elapsed() >= LEVEL_EVERY {
            told = Instant::now();
            tell(&Event::Level { value: cutter.level() });
        }
    }
    drop(mic);
    // the last words still get written
    cutter.finish().into_iter().for_each(|s| drop(jobs.send((s, language))));
    Ok(())
}

#[cfg(not(speech))]
fn dictate(_: PathBuf, _: &str) -> Result<()> {
    anyhow::bail!("this build of Kopermail has no speech part")
}

/// The text as it goes in the mail: one line, no control signs, and not the notes the
/// model makes itself, like [BLANK_AUDIO] or (music).
pub(crate) fn tidy(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let note = |open, close| line.starts_with(open) && line.ends_with(close);
    // what it makes of silence, learned from subtitles on the internet
    let credit = ["amara.org", "tv gelderland", "ondertiteling door", "sous-titres réalisés", "untertitel von", "untertitel der"];
    let low = line.to_lowercase();
    if credit.iter().any(|c| low.contains(c)) {
        return String::new();
    }
    if note('[', ']') || note('(', ')') || note('*', '*') || line.chars().all(|c| !c.is_alphanumeric()) {
        return String::new();
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_of_the_model_are_no_text() {
        assert_eq!(tidy(" [BLANK_AUDIO]"), "");
        assert_eq!(tidy("(muziek)"), "");
        assert_eq!(tidy(" ..."), "");
        assert_eq!(tidy("Ondertitels ingediend door de Amara.org gemeenschap"), "");
        assert_eq!(tidy(" Dag Jan,\n ik kom\tmorgen (denk ik)."), "Dag Jan, ik kom morgen (denk ik).");
    }

    #[test]
    fn a_muted_microphone_is_told_once() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut m = Muted::new(t);
        assert_eq!(m.see(&[0.0; 4], at(1)), None);
        assert_eq!(m.see(&[0.0; 4], at(4)), Some(true));
        assert_eq!(m.see(&[0.0; 4], at(5)), None);
        assert_eq!(m.see(&[0.0, 0.001], at(6)), Some(false));
        // a headset that sends zeros between two sentences is not muted
        assert_eq!(m.see(&[0.0; 4], at(12)), None);
        assert_eq!(m.see(&[0.0; 4], at(27)), Some(true));
    }

    #[test]
    fn a_strange_language_becomes_english() {
        assert_eq!(known("nl_BE"), "nl");
        assert_eq!(known("--x"), "en");
    }
}
