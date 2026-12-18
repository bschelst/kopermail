// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The render browsers, each started the first time a mail needs it: the offline one
//! for every mail (or a bit before, when the window comes in front), the online one only
//! after Show pictures. A browser no mail was opened with for IDLE_CLOSE is closed again
//! (it costs some 450 MB with its helpers), the next opened mail starts it again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use session::Renderer;

#[derive(Default)]
pub struct Renderers {
    offline: Slot,
    online: Slot,
    /// the last time the user opened (or printed) a mail, not drawing ahead
    used: std::sync::Mutex<Option<Instant>>,
    /// the app stops, nothing may start any more
    closed: std::sync::atomic::AtomicBool,
}

/// a render browser no mail was opened with this long is closed, it holds some 450 MB.
/// Not shorter: starting again takes 2 to 3 s on a busy laptop, with a minute here that
/// was the wait for almost every mail
pub(crate) const IDLE_CLOSE: Duration = Duration::from_secs(10 * 60);
/// how often the idle check looks
pub(crate) const IDLE_CHECK: Duration = Duration::from_secs(15);

/// Used by the user within `idle`. Drawing ahead does not count, else the sync that
/// draws the newest mails ahead would keep the browser up for ever.
fn fresh(last_used: Option<Instant>, now: Instant, idle: Duration) -> bool {
    last_used.is_some_and(|t| now.saturating_duration_since(t) < idle)
}

#[derive(Default)]
struct Slot {
    state: tokio::sync::Mutex<SlotState>,
}

#[derive(Default)]
struct SlotState {
    renderer: Option<Arc<Renderer>>,
    backoff: session::Backoff,
}

impl Slot {
    /// The running browser, or start it. After a failed start it is not tried again
    /// before the back-off wait is over, a broken setup does not cost a launch per click.
    async fn get(
        &self,
        browser: Option<&std::path::Path>,
        online: bool,
    ) -> anyhow::Result<Arc<Renderer>> {
        let mut st = self.state.lock().await;
        let now = Instant::now();
        if let Some(r) = &st.renderer {
            if !r.is_closed() {
                return Ok(r.clone());
            }
            // it crashed or was killed: before this each mail got the dead one and an
            // error, till the idle close
            tracing::warn!("the render browser is gone, a new one starts");
            let dead = st.renderer.take();
            // the drop waits on the process and removes its dir
            drop(tokio::task::spawn_blocking(move || drop(dead)));
        }
        if !st.backoff.ready(now) {
            anyhow::bail!(
                "the render browser did not start, next try in {} s",
                st.backoff.left(now).as_secs().max(1)
            );
        }
        let t = Instant::now();
        match Renderer::start(browser, online).await {
            Ok(r) => {
                st.backoff.reset();
                tracing::info!(
                    "render browser started in {} ms ({})",
                    t.elapsed().as_millis(),
                    if online { "online" } else { "offline" }
                );
                let r = Arc::new(r);
                st.renderer = Some(r.clone());
                Ok(r)
            }
            Err(e) => {
                let wait = st.backoff.failed(Instant::now());
                tracing::warn!("render browser not started, again after {wait:?}: {e:#}");
                Err(e)
            }
        }
    }

    /// The browser when it is not drawing right now.
    fn take_free(&self) -> Option<Arc<Renderer>> {
        let mut st = self.state.try_lock().ok()?;
        let free = st.renderer.as_ref().is_some_and(|r| Arc::strong_count(r) == 1);
        free.then(|| st.renderer.take()).flatten()
    }

    fn take(&self) -> Option<Arc<Renderer>> {
        self.state.try_lock().ok()?.renderer.take()
    }
}

impl Renderers {
    fn slot(&self, online: bool) -> &Slot {
        if online { &self.online } else { &self.offline }
    }

    /// The browser for a mail; `touch` for what the user opened, not for drawing ahead.
    pub(crate) async fn get(
        &self,
        browser: Option<&std::path::Path>,
        online: bool,
        touch: bool,
    ) -> anyhow::Result<Arc<Renderer>> {
        if touch {
            self.touch();
        }
        let closed = || self.closed.load(std::sync::atomic::Ordering::SeqCst);
        anyhow::ensure!(!closed(), "the app is closing");
        let slot = self.slot(online);
        let got = slot.get(browser, online).await?;
        // it started while the app was closing: shutdown could not see it yet
        if closed() {
            drop(got);
            drop(slot.state.lock().await.renderer.take());
            anyhow::bail!("the app is closing");
        }
        Ok(got)
    }

    /// The user opens a mail now, keeps the browsers from the idle close.
    pub(crate) fn touch(&self) {
        *self.used.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    /// The user opened a mail lately. Drawing ahead only runs then, it does not start
    /// a browser for nothing at app start or after each sync.
    pub(crate) fn recently_used(&self) -> bool {
        let used = *self.used.lock().unwrap_or_else(|e| e.into_inner());
        fresh(used, Instant::now(), IDLE_CLOSE)
    }

    /// Close the browsers now (app quit): kills them and removes their profile dirs.
    /// A browser that is drawing right now keeps going, its drop cleans up later.
    pub fn shutdown(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        for r in [self.offline.take(), self.online.take()].into_iter().flatten() {
            drop(r);
        }
    }

    /// Close the browsers that were not used for IDLE_CLOSE. Blocking a bit (kill + rm),
    /// run it off the ui thread.
    pub(crate) fn close_idle(&self) {
        if self.recently_used() {
            return;
        }
        for (name, slot) in [("offline", &self.offline), ("online", &self.online)] {
            if let Some(r) = slot.take_free() {
                drop(r);
                tracing::info!("{name} render browser closed, not used for a while");
            }
        }
    }
}

pub type SharedRenderer = Arc<Renderers>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_used_is_not_fresh() {
        assert!(!fresh(None, Instant::now(), IDLE_CLOSE));
    }

    #[test]
    fn fresh_until_the_idle_time() {
        let now = Instant::now();
        let idle = Duration::from_secs(300);
        assert!(fresh(Some(now), now, idle));
        assert!(fresh(Some(now), now + Duration::from_secs(299), idle));
        assert!(!fresh(Some(now), now + Duration::from_secs(300), idle));
    }

    #[test]
    fn a_clock_going_back_counts_as_fresh() {
        let now = Instant::now();
        let later = now + Duration::from_secs(10);
        assert!(fresh(Some(later), now, Duration::from_secs(60)));
    }

    #[test]
    fn new_pool_is_not_used_and_has_nothing_to_close() {
        let pool = Renderers::default();
        assert!(!pool.recently_used());
        pool.close_idle();
        pool.shutdown();
    }

    #[test]
    fn reading_a_long_mail_keeps_the_browser() {
        let now = Instant::now();
        assert!(fresh(Some(now), now + Duration::from_secs(9 * 60), IDLE_CLOSE));
        assert!(!fresh(Some(now), now + Duration::from_secs(11 * 60), IDLE_CLOSE));
        assert!(IDLE_CHECK < IDLE_CLOSE);
    }

    /// needs a real browser: cargo test -p app a_killed_browser -- --ignored
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn a_killed_browser_is_replaced() {
        let pool = Renderers::default();
        let first = pool.get(None, false, true).await.unwrap();
        // only the browser of this test, our pid is in its profile dir
        let mine = format!("kopermail-render-p{}-", std::process::id());
        std::process::Command::new("pkill").args(["-KILL", "-f", &mine]).status().unwrap();
        for _ in 0..100 {
            if first.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(first.is_closed());
        let second = pool.get(None, false, true).await.unwrap();
        assert!(!Arc::ptr_eq(&first, &second) && !second.is_closed());
        let opts = session::RenderOptions {
            width: 600,
            scale: 1.0,
            allow_remote: false,
            dark: false,
            dark_bg: session::DARK_PAGE,
        };
        assert!(second.render("<p>again</p>", opts).await.is_ok());
    }

    #[test]
    fn a_touch_makes_it_used() {
        let pool = Renderers::default();
        pool.touch();
        assert!(pool.recently_used());
    }
}
