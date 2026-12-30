// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Who may run in the hidden page. A page that goes away kills every request in it, so
//! before that the running ones finish and new ones wait for the new page. No browser here.

use super::*;

#[derive(Debug, Default)]
struct State {
    /// the requests in the page and when each one started
    running: std::collections::BTreeMap<u64, Instant>,
    next: u64,
    /// the page wants to go. A request older than this is a long one (a piece of a file)
    leaving: Option<Duration>,
    /// nobody comes in
    closed: bool,
}

impl State {
    /// The page wants to go and no long request runs: close. Done in the same step that
    /// ends a request, else the next piece of a slow upload is always just in time.
    fn settle(&mut self) {
        if let Some(long) = self.leaving
            && self.running.values().all(|t| t.elapsed() < long)
        {
            self.closed = true;
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Gate {
    state: Arc<watch::Sender<State>>,
    /// one that wants to go at a time
    turn: Arc<tokio::sync::Mutex<()>>,
}

/// A request that runs in the page, till this is dropped.
pub(crate) struct InPage {
    gate: Gate,
    id: u64,
}

impl Drop for InPage {
    fn drop(&mut self) {
        self.gate.state.send_modify(|s| {
            s.running.remove(&self.id);
            s.settle();
        });
    }
}

/// Opens the gate again, also when the one that wanted to go is cancelled.
struct Leaving<'a>(&'a Gate);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.0.state.send_modify(|s| {
            s.leaving = None;
            s.closed = false;
        });
    }
}

async fn until(rx: &mut watch::Receiver<State>, want: impl Fn(&State) -> bool) {
    // the sender lives in the gate, so no error comes here
    let _ = rx.wait_for(|s| want(s)).await;
}

impl Gate {
    pub(super) fn leaving(&self) -> bool {
        self.state.borrow().leaving.is_some()
    }

    /// Waits while the page goes away.
    pub(super) async fn enter(&self) -> InPage {
        let mut rx = self.state.subscribe();
        loop {
            let mut got = None;
            // nobody waits for a request to start, so no wake up for it
            self.state.send_if_modified(|s| {
                if !s.closed {
                    got = Some(s.next);
                    s.running.insert(s.next, Instant::now());
                    s.next += 1;
                }
                false
            });
            if let Some(id) = got {
                return InPage { gate: self.clone(), id };
            }
            until(&mut rx, |s| !s.closed).await;
        }
    }

    /// Run `nav`, that takes the page away, when no request runs. New ones wait then, but
    /// not longer than `long` before it goes: when a running one takes longer they go on,
    /// and it waits for the end of that one, but never longer than `longest`. The last `long`
    /// of that nobody comes in anymore, else a request that just started is cut off.
    /// `dead` ends all waiting. With `at_once` new ones wait from the start, for a page that
    /// looks dead.
    pub(super) async fn leave<T>(
        &self,
        long: Duration,
        longest: Duration,
        at_once: bool,
        dead: impl Future<Output = ()>,
        nav: impl Future<Output = T>,
    ) -> T {
        let _turn = self.turn.lock().await;
        let _leaving = Leaving(self);
        self.state.send_modify(|s| {
            s.leaving = Some(long);
            s.closed = at_once;
            s.settle();
        });
        let mut rx = self.state.subscribe();
        let end = tokio::time::Instant::now() + longest;
        let last_call = end - long.min(longest);
        let mut dead = std::pin::pin!(dead);
        loop {
            tokio::select! {
                biased;
                () = until(&mut rx, |s| s.closed) => {}
                () = &mut dead => break,
                () = tokio::time::sleep_until(last_call) => {
                    self.state.send_modify(|s| s.closed = true);
                }
            }
            let now = tokio::time::Instant::now();
            let by = if now < last_call { now + long } else { end };
            tokio::select! {
                biased;
                () = until(&mut rx, |s| s.running.is_empty()) => return nav.await,
                () = &mut dead => break,
                () = tokio::time::sleep_until(by) => {}
            }
            if by == end {
                break;
            }
            // to late to open it for the others, it stays closed till the end
            if tokio::time::Instant::now() >= last_call {
                continue;
            }
            tracing::info!("a long request runs in the hidden outlook tab, the page waits for it");
            self.state.send_modify(|s| {
                s.closed = false;
                s.settle();
            });
        }
        tracing::info!("the hidden outlook tab goes without waiting for its requests");
        self.state.send_modify(|s| s.closed = true);
        nav.await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::time::{sleep, timeout};

    const LONG: Duration = Duration::from_millis(1000);
    const LONGEST: Duration = Duration::from_millis(4000);
    const SOON: Duration = Duration::from_millis(60);
    const SURE: Duration = Duration::from_secs(10);

    /// a page that goes: `went` when the way out started, it ends with the sender
    fn go(
        gate: &Gate,
        at_once: bool,
        dead: impl Future<Output = ()> + Send + 'static,
    ) -> (Arc<AtomicBool>, tokio::sync::oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
        let (gate, went) = (gate.clone(), Arc::new(AtomicBool::new(false)));
        let (there, page) = tokio::sync::oneshot::channel::<()>();
        let w = went.clone();
        let task = tokio::spawn(async move {
            let nav = async move {
                w.store(true, Ordering::SeqCst);
                let _ = page.await;
            };
            gate.leave(LONG, LONGEST, at_once, dead, nav).await;
        });
        (went, there, task)
    }

    async fn gone(went: &AtomicBool) {
        timeout(SURE, async {
            while !went.load(Ordering::SeqCst) {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the page never went");
    }

    #[tokio::test]
    async fn the_page_waits_for_a_request_and_new_ones_for_the_page() {
        let gate = Gate::default();
        let running = gate.enter().await;
        let (went, there, task) = go(&gate, false, std::future::pending());
        sleep(SOON).await;
        assert!(!went.load(Ordering::SeqCst), "went over a running request");
        let g = gate.clone();
        let next = tokio::spawn(async move { drop(g.enter().await) });
        sleep(SOON).await;
        drop(running);
        gone(&went).await;
        sleep(SOON).await;
        assert!(!next.is_finished(), "started in the page that goes away");
        there.send(()).unwrap();
        task.await.unwrap();
        timeout(SURE, next).await.expect("still blocked").unwrap();
    }

    #[tokio::test]
    async fn a_long_request_is_not_cut_off_and_holds_nobody_up() {
        let gate = Gate::default();
        let long = gate.enter().await;
        let (went, there, task) = go(&gate, false, std::future::pending());
        sleep(LONG * 2).await;
        assert!(!went.load(Ordering::SeqCst), "the long one is cut off");
        // short ones go on in the mean time
        drop(timeout(SURE, gate.enter()).await.expect("held up by the long one"));
        // the next piece of that file comes right after this one, but the page is first
        drop(long);
        assert!(timeout(SOON, gate.enter()).await.is_err(), "the next piece was first");
        gone(&went).await;
        there.send(()).unwrap();
        task.await.unwrap();
        assert!(timeout(SURE, gate.enter()).await.is_ok());
    }

    #[tokio::test]
    async fn a_dead_page_goes_and_new_requests_stay_out() {
        // also when it only shows after the gate was open again for a long one
        for (at_once, dead) in [(false, LONG / 2), (true, LONG / 2), (true, LONG * 3 / 2)] {
            let gate = Gate::default();
            let _hangs = gate.enter().await;
            let (went, there, task) = go(&gate, at_once, sleep(dead));
            gone(&went).await;
            assert!(timeout(SOON, gate.enter()).await.is_err(), "started in a dead page");
            there.send(()).unwrap();
            task.await.unwrap();
            assert!(timeout(SURE, gate.enter()).await.is_ok());
        }
    }

    #[tokio::test]
    async fn a_short_request_just_before_the_limit_is_not_cut_off() {
        let gate = Gate::default();
        let start = Instant::now();
        let _never_ends = gate.enter().await;
        let (went, there, task) = go(&gate, false, std::future::pending());
        // open for the others next to the long one, till the last part
        sleep(LONGEST - LONG - SOON * 8).await;
        let short = timeout(SOON, gate.enter()).await.expect("held up to early");
        sleep(SOON * 12).await;
        assert!(timeout(SOON, gate.enter()).await.is_err(), "let in just before the page goes");
        assert!(!went.load(Ordering::SeqCst), "the short one is cut off");
        drop(short);
        // and the limit is still the limit
        gone(&went).await;
        let took = start.elapsed();
        assert!(took >= LONGEST && took < LONGEST + LONG / 2, "{took:?}");
        there.send(()).unwrap();
        task.await.unwrap();
        assert!(timeout(SURE, gate.enter()).await.is_ok());
    }

    #[tokio::test]
    async fn a_cancelled_one_opens_the_gate_again() {
        let gate = Gate::default();
        let _running = gate.enter().await;
        let (_went, _there, task) = go(&gate, true, std::future::pending());
        sleep(SOON).await;
        assert!(timeout(SOON, gate.enter()).await.is_err());
        task.abort();
        assert!(timeout(SURE, gate.enter()).await.is_ok());
    }
}
