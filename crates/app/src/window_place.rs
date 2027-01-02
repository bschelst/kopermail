// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Size, position and state (normal, maximized, fullscreen) of the main window, and the
//! size of the mail and compose windows, kept between two starts and over the tray.
//!
//! In a own small file in the data folder, not in the settings: it belongs to the screens
//! of this computer, a backup must not take it to an other one. On wayland a program can
//! not say where its window comes, so there only size and state come back.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gpui::{App, Bounds, Context, DisplayId, Pixels, Size, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

const FILE: &str = "window.json";
/// Wait till the window stands still. Also needed on x11: there the new size comes in
/// before the word that the window is maximized.
const SETTLE: Duration = Duration::from_millis(400);
/// A number above this is no screen, but a broken file.
const LIMIT: f32 = 50_000.0;
/// So much may the top stick out above the screen: on x11 the shadow border of 20 counts
/// in the window, against the top edge it starts at -20.
const TOP_SLACK: f32 = 24.0;
const SMALL_MIN: (f32, f32) = (400.0, 300.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Normal,
    Maximized,
    Fullscreen,
}

/// The bounds are always the normal ones, also when the window is maximized: that is
/// where "restore" goes back to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Place {
    #[serde(default)]
    mode: Mode,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    /// the screen, x and y count from there on some systems
    #[serde(default)]
    screen: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Small {
    width: f32,
    height: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    main: Option<Place>,
    mail: Option<Small>,
    compose: Option<Small>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    Main,
    Mail,
    Compose,
}

struct Screen {
    id: DisplayId,
    name: Option<String>,
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
}

struct State {
    /// None: nothing is read or written (the demo)
    file: Option<PathBuf>,
    saved: Saved,
}

static STATE: Mutex<State> = Mutex::new(State {
    file: None,
    saved: Saved { main: None, mail: None, compose: None },
});
/// Held while the file is written, so an older state never lands over a newer one.
static WRITING: Mutex<()> = Mutex::new(());
/// The last change per window kind, an older wait does nothing anymore.
static ROUND: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read what was kept, before the first window opens. Not called in the demo.
pub(crate) fn load(data_dir: &Path) {
    let file = data_dir.join(FILE);
    let saved = match std::fs::read(&file) {
        Ok(bytes) => parse(&bytes),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("cannot read {FILE}: {e}");
            }
            Saved::default()
        }
    };
    *state() = State { file: Some(file), saved };
}

fn parse(bytes: &[u8]) -> Saved {
    serde_json::from_slice(bytes).unwrap_or_else(|e| {
        tracing::warn!("{FILE} is not valid, the windows open at the default size: {e}");
        Saved::default()
    })
}

fn write() {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let (file, saved) = {
        let s = state();
        let Some(file) = s.file.clone() else {
            return;
        };
        (file, s.saved.clone())
    };
    let done = serde_json::to_vec_pretty(&saved)
        .map_err(::settings::SettingsError::from)
        .and_then(|json| ::settings::write_atomic(&file, &json));
    if let Err(e) = done {
        tracing::warn!("cannot write {FILE}: {e}");
    }
}

/// A size we can use: real numbers, not smaller than the window may be.
fn usable(width: f32, height: f32, min: (f32, f32)) -> Option<Size<Pixels>> {
    let ok = |v: f32| v.is_finite() && v > 0.0 && v <= LIMIT;
    (ok(width) && ok(height)).then(|| size(px(width.max(min.0)), px(height.max(min.1))))
}

/// Where the window comes on its screen. In the middle of it when the old place is not
/// good to reach (an other resolution, the title bar above the screen).
fn on_screen(place: &Place, want: Size<Pixels>, screen: &Screen) -> Bounds<Pixels> {
    let want = want.min(&screen.visible.size);
    let old = Bounds::new(point(px(place.x), px(place.y)), want);
    let reachable = place.x.is_finite()
        && place.y.is_finite()
        && screen.bounds.contains(&old.center())
        // not the visible part: windows counts from under a taskbar at the top
        && old.top() >= screen.bounds.top() - px(TOP_SLACK);
    if reachable {
        old
    } else {
        Bounds::centered_at(screen.visible.center(), want)
    }
}

fn screens(cx: &App) -> Vec<Screen> {
    cx.displays()
        .into_iter()
        .map(|d| Screen {
            id: d.id(),
            name: d.uuid().ok().map(|u| u.to_string()),
            bounds: d.bounds(),
            visible: d.visible_bounds(),
        })
        .collect()
}

/// How the main window opens: like it was, else in the middle with the default size.
pub(crate) fn main_bounds(
    default: (f32, f32),
    min: (f32, f32),
    cx: &App,
) -> (WindowBounds, Option<DisplayId>) {
    let place = state().saved.main.clone();
    let want = place
        .as_ref()
        .and_then(|p| usable(p.width, p.height, min))
        .unwrap_or(size(px(default.0), px(default.1)));
    let all = screens(cx);
    let found = place.as_ref().and_then(|p| {
        let screen = all.iter().find(|s| p.screen.is_some() && s.name == p.screen)?;
        Some((on_screen(p, want, screen), screen.id))
    });
    let (bounds, display) = match found {
        Some((bounds, id)) => (bounds, Some(id)),
        // first start, or that screen is gone
        None => (Bounds::centered(None, want, cx), None),
    };
    let mode = place.as_ref().map(|p| p.mode).unwrap_or_default();
    // the normal size is known from the start, also when the first thing is a maximize
    state().saved.main = Some(Place {
        mode,
        screen: place.and_then(|p| p.screen),
        ..normal(bounds)
    });
    let bounds = match mode {
        Mode::Normal => WindowBounds::Windowed(bounds),
        Mode::Maximized => WindowBounds::Maximized(bounds),
        Mode::Fullscreen => WindowBounds::Fullscreen(bounds),
    };
    (bounds, display)
}

/// A mail or compose window: always in the middle, with the size of the last one.
pub(crate) fn small_bounds(which: Which, default: (f32, f32), cx: &App) -> WindowBounds {
    let kept = {
        let s = state();
        match which {
            Which::Mail => s.saved.mail,
            Which::Compose => s.saved.compose,
            Which::Main => None,
        }
    };
    let want = kept
        .and_then(|k| usable(k.width, k.height, SMALL_MIN))
        .unwrap_or(size(px(default.0), px(default.1)));
    WindowBounds::centered(want, cx)
}

fn normal(bounds: Bounds<Pixels>) -> Place {
    Place {
        mode: Mode::Normal,
        x: bounds.origin.x.as_f32(),
        y: bounds.origin.y.as_f32(),
        width: bounds.size.width.as_f32(),
        height: bounds.size.height.as_f32(),
        screen: None,
    }
}

/// The new place. Maximized and fullscreen keep the normal bounds of before: not every
/// system gives those back while the window is big.
fn next(old: Option<&Place>, mode: Mode, now: Bounds<Pixels>, screen: Option<String>) -> Place {
    let base = match (mode, old) {
        (Mode::Normal, _) | (_, None) => normal(now),
        (_, Some(old)) => old.clone(),
    };
    Place { mode, screen, ..base }
}

fn now_bounds(window: &Window) -> Bounds<Pixels> {
    let bounds = window.window_bounds().get_bounds();
    if cfg!(target_os = "macos") {
        // a window opens there with the size of its content, without the system title
        // bar. With the whole frame it grew a bit at every start
        return Bounds::new(bounds.origin, window.viewport_size());
    }
    bounds
}

/// Take over how the window stands now. True when something changed.
fn take(which: Which, window: &Window, cx: &App) -> bool {
    // minimized: some systems call it a normal window then
    if !window.visibility().is_visible() {
        return false;
    }
    let mode = if window.is_fullscreen() {
        Mode::Fullscreen
    } else if window.is_maximized() {
        Mode::Maximized
    } else {
        Mode::Normal
    };
    let now = now_bounds(window);
    let screen = window.display(cx).and_then(|d| d.uuid().ok()).map(|u| u.to_string());
    let mut s = state();
    let before = s.saved.clone();
    match which {
        Which::Main => s.saved.main = Some(next(before.main.as_ref(), mode, now, screen)),
        // only the size, and a maximized one is no size to keep
        Which::Mail | Which::Compose if mode != Mode::Normal => {}
        Which::Mail | Which::Compose => {
            let small = Some(Small {
                width: now.size.width.as_f32(),
                height: now.size.height.as_f32(),
            });
            if which == Which::Mail {
                s.saved.mail = small;
            } else {
                s.saved.compose = small;
            }
        }
    }
    s.saved != before
}

/// Windows only: a window that comes back on a screen with an other scale gets the size
/// for that scale, and then the system scales it once more. Without this it grew at every
/// start.
pub(crate) fn settle_size(window: &mut Window) {
    if !cfg!(windows) {
        return;
    }
    let Some(place) = state().saved.main.clone().filter(|p| p.mode == Mode::Normal) else {
        return;
    };
    let now = now_bounds(window).size;
    if (now.width.as_f32() - place.width).abs() > 1.0 || (now.height.as_f32() - place.height).abs() > 1.0 {
        window.resize(size(px(place.width), px(place.height)));
    }
}

/// Follow a window from now on.
pub(crate) fn follow<T: 'static>(which: Which, window: &mut Window, cx: &mut Context<T>) {
    cx.observe_window_bounds(window, move |_, window, cx| {
        let round = &ROUND[which as usize];
        let mine = round.fetch_add(1, Ordering::Relaxed) + 1;
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(SETTLE).await;
                if round.load(Ordering::Relaxed) != mine {
                    return;
                }
                let changed = cx.update(|window, cx| take(which, window, cx)).unwrap_or(false);
                if changed {
                    cx.background_executor().spawn(async { write() }).await;
                }
            })
            .detach();
    })
    .detach();
}

/// The main window closes: what changed in the last moment counts too.
pub(crate) fn closing(window: &Window, cx: &App) {
    if take(Which::Main, window, cx) {
        write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// 1920x1080 right of an other screen, with a bar of 40 at the top
    fn screen() -> Screen {
        Screen {
            id: DisplayId::new(1),
            name: Some("a".into()),
            bounds: rect(1920., 0., 1920., 1080.),
            visible: rect(1920., 40., 1920., 1040.),
        }
    }

    fn placed(b: Bounds<Pixels>) -> Bounds<Pixels> {
        on_screen(&normal(b), b.size, &screen())
    }

    #[test]
    fn a_good_place_stays_the_same() {
        let b = rect(2000., 100., 1200., 800.);
        assert_eq!(placed(b), b);
        // against the top edge on x11, with the shadow border above the screen
        let b = rect(2000., -20., 1200., 800.);
        assert_eq!(placed(b), b);
        // a bit over the edge is how the user left it
        let b = rect(1800., 30., 1200., 800.);
        assert_eq!(placed(b), b);
    }

    #[test]
    fn a_place_you_can_not_reach_goes_to_the_middle() {
        let middle = rect(2280., 160., 1200., 800.);
        assert_eq!(placed(rect(0., 100., 1200., 800.)), middle);
        assert_eq!(placed(rect(2000., -300., 1200., 800.)), middle);
        assert_eq!(placed(rect(f32::NAN, 100., 1200., 800.)), middle);
    }

    #[test]
    fn a_window_bigger_than_the_screen_gets_smaller() {
        let b = placed(rect(1920., 40., 3000., 2000.));
        assert_eq!(b, rect(1920., 40., 1920., 1040.));
    }

    #[test]
    fn a_broken_size_is_not_used() {
        let min = (900., 560.);
        for (w, h) in [(0., 800.), (-5., 800.), (f32::NAN, 800.), (1200., f32::INFINITY), (1e9, 800.)] {
            assert_eq!(usable(w, h, min), None, "{w} {h}");
        }
        assert_eq!(usable(100., 100., min), Some(size(px(900.), px(560.))));
        assert_eq!(usable(1200., 800., min), Some(size(px(1200.), px(800.))));
    }

    #[test]
    fn maximized_keeps_the_normal_bounds() {
        let small = next(None, Mode::Normal, rect(10., 20., 1000., 700.), Some("a".into()));
        let big = next(Some(&small), Mode::Maximized, rect(0., 0., 1920., 1080.), Some("b".into()));
        assert_eq!(big.mode, Mode::Maximized);
        assert_eq!((big.x, big.y, big.width, big.height), (10., 20., 1000., 700.));
        assert_eq!(big.screen.as_deref(), Some("b"));
        let full = next(Some(&big), Mode::Fullscreen, rect(0., 0., 1920., 1080.), None);
        assert_eq!((full.width, full.height), (1000., 700.));
        let back = next(Some(&full), Mode::Normal, rect(5., 6., 950., 650.), None);
        assert_eq!(back, normal(rect(5., 6., 950., 650.)));
    }

    #[test]
    fn the_file_reads_back_and_a_broken_one_is_the_default() {
        let saved = Saved {
            main: Some(Place { mode: Mode::Maximized, screen: Some("a".into()), ..normal(rect(1., 2., 1000., 700.)) }),
            mail: Some(Small { width: 800., height: 600. }),
            compose: None,
        };
        assert_eq!(parse(&serde_json::to_vec(&saved).unwrap()), saved);
        for bad in ["", "[]x", "{\"main\":{\"mode\":\"huge\"}}", "{\"main\":5}"] {
            assert_eq!(parse(bad.as_bytes()), Saved::default(), "{bad}");
        }
        assert_eq!(parse(b"{\"later\":1}"), Saved::default());
    }
}
