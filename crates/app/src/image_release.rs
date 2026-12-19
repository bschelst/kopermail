// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! gpui keeps every picture it ever drew: the decoded pixels in its asset cache and a
//! texture in the atlas of each window, also after our own caches dropped the picture.
//! A drawn mail of 820 x 12000 px is 39 MB like that. The pictures of the drawn mails,
//! the list thumbnails and the sender photos are watched here: once nothing but this
//! list holds one for a while, it goes out of gpui too.
//!
//! A picture is only freed when no other watched picture with the same bytes is still
//! held (gpui keys a picture on its bytes, the two share one entry), and only after it
//! was alone for SETTLE: a frame still on screen holds its pictures, so alone means
//! not drawn anymore.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Context, Image};

use crate::state::Shell;

/// how long a picture is alone before it is freed
const SETTLE: Duration = Duration::from_secs(5);
/// how often the list is looked at, cheap: a walk over a few thousand pointers
const SWEEP_EVERY: Duration = Duration::from_secs(10);
/// watched at most, the oldest are let go (not freed) past this
const MAX_WATCHED: usize = 8000;
/// past the cap these are kept longest, a drawn mail is often tens of MB
const BIG_BYTES: usize = 256 * 1024;

struct Watched {
    img: Arc<Image>,
    /// since when nothing else holds it
    alone_since: Option<Instant>,
}

#[derive(Default)]
struct Janitor {
    watched: Vec<Watched>,
    /// the addresses of the watched pictures, so a watch is no walk over 8000 of them
    /// for every picture of a mail. The list holds each Arc, so a address is not reused
    seen: HashSet<usize>,
}

fn addr(img: &Arc<Image>) -> usize {
    Arc::as_ptr(img) as usize
}

impl Janitor {
    fn watch(&mut self, img: &Arc<Image>) {
        // an empty picture is never drawn, the same Arc twice would hold itself for ever
        if img.bytes.is_empty() || self.seen.contains(&addr(img)) {
            return;
        }
        if self.watched.len() >= MAX_WATCHED {
            // let go of a small one first: a big drawn mail let go stays in gpui for ever
            let at = self
                .watched
                .iter()
                .position(|w| w.img.bytes.len() < BIG_BYTES)
                .unwrap_or(0);
            let gone = self.watched.remove(at);
            self.seen.remove(&addr(&gone.img));
        }
        self.seen.insert(addr(img));
        self.watched.push(Watched {
            img: img.clone(),
            alone_since: None,
        });
    }

    /// The pictures to free now; they leave the list.
    fn sweep(&mut self, now: Instant) -> Vec<Arc<Image>> {
        // still held somewhere: their gpui entry is in use, also for the same bytes
        let live: HashSet<u64> = self
            .watched
            .iter()
            .filter(|w| Arc::strong_count(&w.img) > 1)
            .map(|w| w.img.id)
            .collect();
        let mut free = Vec::new();
        let seen = &mut self.seen;
        self.watched.retain_mut(|w| {
            let keep = keep_watching(w, &live, now, &mut free);
            if !keep {
                seen.remove(&addr(&w.img));
            }
            keep
        });
        free
    }
}

/// Still watched? A picture to free now goes in `free`.
fn keep_watching(w: &mut Watched, live: &HashSet<u64>, now: Instant, free: &mut Vec<Arc<Image>>) -> bool {
    if Arc::strong_count(&w.img) > 1 {
        w.alone_since = None;
        return true;
    }
    if live.contains(&w.img.id) {
        // an other one with the same bytes is shown: let go, not freed
        return false;
    }
    match w.alone_since {
        None => {
            w.alone_since = Some(now);
            true
        }
        Some(t) if now.saturating_duration_since(t) < SETTLE => true,
        Some(_) => {
            free.push(w.img.clone());
            false
        }
    }
}

static JANITOR: Mutex<Option<Janitor>> = Mutex::new(None);

/// Watch a picture we made, so it leaves gpui once we drop it.
pub fn watch(img: &Arc<Image>) {
    let mut j = JANITOR.lock().unwrap_or_else(|e| e.into_inner());
    j.get_or_insert_with(Janitor::default).watch(img);
}

fn take_free(now: Instant) -> Vec<Arc<Image>> {
    let mut j = JANITOR.lock().unwrap_or_else(|e| e.into_inner());
    j.as_mut().map(|j| j.sweep(now)).unwrap_or_default()
}

impl Shell {
    /// The sweep, as long as the main window lives. From a task of its own: no window
    /// is being updated then, so `drop_image` reaches the atlas of every window.
    pub(crate) fn start_image_sweep(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SWEEP_EVERY).await;
                let alive = this.update(cx, |_, cx| {
                    let free = take_free(Instant::now());
                    if !free.is_empty() {
                        tracing::debug!("{} pictures freed in gpui", free.len());
                    }
                    for img in free {
                        img.release(None, cx);
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::ImageFormat;

    fn pic(bytes: &[u8]) -> Arc<Image> {
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    }

    #[test]
    fn a_held_picture_is_never_freed() {
        let mut j = Janitor::default();
        let a = pic(b"a");
        j.watch(&a);
        let t = Instant::now();
        assert!(j.sweep(t).is_empty());
        assert!(j.sweep(t + SETTLE * 10).is_empty());
        assert_eq!(j.watched.len(), 1);
    }

    #[test]
    fn a_dropped_picture_is_freed_after_the_settle_time() {
        let mut j = Janitor::default();
        let a = pic(b"a");
        j.watch(&a);
        drop(a);
        let t = Instant::now();
        // first seen alone: it waits
        assert!(j.sweep(t).is_empty());
        assert!(j.sweep(t + SETTLE / 2).is_empty());
        assert_eq!(j.sweep(t + SETTLE).len(), 1);
        assert!(j.watched.is_empty());
        assert!(j.seen.is_empty(), "the addresses go with the list");
    }

    #[test]
    fn held_again_starts_the_wait_over() {
        let mut j = Janitor::default();
        let a = pic(b"a");
        j.watch(&a);
        let keep = j.watched[0].img.clone();
        drop(a);
        let t = Instant::now();
        drop(keep);
        assert!(j.sweep(t).is_empty());
        let back = j.watched[0].img.clone();
        assert!(j.sweep(t + SETTLE).is_empty());
        drop(back);
        assert!(j.sweep(t + SETTLE * 2).is_empty());
        assert_eq!(j.sweep(t + SETTLE * 3).len(), 1);
    }

    #[test]
    fn the_same_bytes_still_shown_are_not_freed() {
        let mut j = Janitor::default();
        let old = pic(b"logo");
        let shown = pic(b"logo");
        j.watch(&old);
        j.watch(&shown);
        drop(old);
        let t = Instant::now();
        // the old one is let go without freeing, the shown one stays watched
        assert!(j.sweep(t).is_empty());
        assert!(j.sweep(t + SETTLE * 2).is_empty());
        assert_eq!(j.watched.len(), 1);
    }

    #[test]
    fn empty_and_double_are_not_watched() {
        let mut j = Janitor::default();
        j.watch(&pic(b""));
        let a = pic(b"a");
        j.watch(&a);
        j.watch(&a);
        assert_eq!(j.watched.len(), 1);
    }

    #[test]
    fn the_list_stays_bounded() {
        let mut j = Janitor::default();
        let all: Vec<Arc<Image>> = (0..MAX_WATCHED + 3)
            .map(|i| pic(&i.to_le_bytes()))
            .collect();
        for a in &all {
            j.watch(a);
        }
        assert_eq!(j.watched.len(), MAX_WATCHED);
        assert_eq!(j.seen.len(), MAX_WATCHED);
    }
}
