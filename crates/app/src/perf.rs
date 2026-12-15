// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Timing of what the user sees: from the input (a key, a click, a page switch) to the
//! frame that shows it. Logged under the "perf" target, `RUST_LOG=perf=debug` shows all.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{IntoElement, Styled as _, canvas};

static START: OnceLock<Instant> = OnceLock::new();

/// marks older than this belong to nothing that was drawn, they are dropped
const STALE: Duration = Duration::from_secs(5);
/// slower than this goes on info, the rest on debug
const SLOW_MS: u128 = 100;

thread_local! {
    /// the input waiting for its frame: what it was and when
    static PENDING: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
    static FIRST_DONE: RefCell<bool> = const { RefCell::new(false) };
    /// the start steps that are logged already, each only the first time
    static ONCE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Called first thing in main, the start time of the first frame.
pub fn start() {
    let _ = START.set(Instant::now());
}

/// A step of the start, with the time since the start.
pub fn step(what: &str) {
    if let Some(s) = START.get() {
        tracing::info!(target: "perf", "start: {what} at {} ms", s.elapsed().as_millis());
    }
}

/// A step that comes every frame, logged only the first time (the first render).
pub fn once(what: &'static str) {
    let new = ONCE.with(|o| {
        let mut o = o.borrow_mut();
        let new = !o.contains(&what);
        if new {
            o.push(what);
        }
        new
    });
    if new {
        step(what);
    }
}

/// An input came in: the next frame is timed against it.
pub fn mark(label: &str) {
    PENDING.with(|p| *p.borrow_mut() = Some((label.to_owned(), Instant::now())));
}

/// Give the waiting input a better name (the page it opened), the time stays.
pub fn label(label: &str) {
    PENDING.with(|p| {
        if let Some((l, _)) = p.borrow_mut().as_mut() {
            label.clone_into(l);
        }
    });
}

/// What the frame closes: the first frame after start, and the waiting input.
fn frame_done(now: Instant) {
    let first = FIRST_DONE.with(|f| !std::mem::replace(&mut *f.borrow_mut(), true));
    if first && let Some(s) = START.get() {
        tracing::info!(target: "perf", "first frame {} ms after start", (now - *s).as_millis());
    }
    let Some((what, at)) = PENDING.with(|p| p.borrow_mut().take()) else {
        return;
    };
    let ms = now.saturating_duration_since(at);
    if ms > STALE {
        return;
    }
    log(&what, ms.as_millis());
}

fn log(what: &str, ms: u128) {
    if ms >= SLOW_MS {
        tracing::info!(target: "perf", "{what} on screen in {ms} ms");
    } else {
        tracing::debug!(target: "perf", "{what} on screen in {ms} ms");
    }
}

/// An empty element put last in a window: its paint is the end of the frame.
pub fn probe() -> impl IntoElement {
    canvas(|_, _, _| once("layout done"), |_, _, _, _| frame_done(Instant::now()))
        .absolute()
        .size_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_taken_once_and_keeps_its_time() {
        mark("key");
        label("page Mail");
        let got = PENDING.with(|p| p.borrow().clone());
        assert_eq!(got.as_ref().map(|(l, _)| l.as_str()), Some("page Mail"));
        frame_done(Instant::now());
        assert!(PENDING.with(|p| p.borrow().is_none()));
        // nothing waits: a rename does nothing
        label("other");
        assert!(PENDING.with(|p| p.borrow().is_none()));
    }
}
