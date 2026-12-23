// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The queue of a session, the lanes with their slots and the pause after a 429.

use super::*;

/// requests of one session out at the same time in the fast lane (reading, sync,
/// sending), the rest wait their turn
pub(super) const FAST_SLOTS: usize = 3;
/// and in the bulk lane: a bulk action on a thousand mails is a slow queue of its own,
/// not a thousand requests at once and not in the way of the rest
pub(super) const BULK_SLOTS: usize = 2;
/// a second click does not wait for the first one
pub(super) const CLICK_SLOTS: usize = 2;
pub(super) const GRAPH_SLOTS: usize = 2;
/// all lanes together on the mailbox itself: with more at once exchange says 429 sooner.
/// Graph is a other server and does not count
pub(super) const MAILBOX_SLOTS: usize = FAST_SLOTS + BULK_SLOTS;
/// waiting longer then this for a slot gets a line in the log
pub(super) const SLOT_SLOW: Duration = Duration::from_secs(1);
/// so long a read in the background waits in total for a mail the user clicked. Not longer:
/// a click that hangs may not stop the sync
pub(super) const CLICK_HOLD: Duration = Duration::from_secs(3);
/// the longest a throttled session pauses at once
pub(super) const MAX_PAUSE: Duration = Duration::from_secs(60);

/// The queue of a session: a few requests out at once, and when microsoft says "too
/// many" (429/503) the whole session pauses, not only the request that heard it.
#[derive(Clone)]
pub(super) struct Throttle {
    fast: Arc<tokio::sync::Semaphore>,
    bulk: Arc<tokio::sync::Semaphore>,
    click: Arc<tokio::sync::Semaphore>,
    graph: Arc<tokio::sync::Semaphore>,
    /// taken after the slot of the lane, so only a few wait here and a click is soon next
    pub(super) mailbox: Arc<tokio::sync::Semaphore>,
    until: Arc<std::sync::Mutex<Option<tokio::time::Instant>>>,
    /// when a request last came back, the queue moves as long as this changes
    last_done: Arc<std::sync::Mutex<tokio::time::Instant>>,
    /// requests of the click lane that are not back yet
    clicks: Arc<watch::Sender<usize>>,
    /// what was asked, for the log
    pub(super) asked: Arc<our_requests::OurRequests>,
}

impl Throttle {
    pub(super) fn new() -> Self {
        Self {
            fast: Arc::new(tokio::sync::Semaphore::new(FAST_SLOTS)),
            bulk: Arc::new(tokio::sync::Semaphore::new(BULK_SLOTS)),
            click: Arc::new(tokio::sync::Semaphore::new(CLICK_SLOTS)),
            graph: Arc::new(tokio::sync::Semaphore::new(GRAPH_SLOTS)),
            mailbox: Arc::new(tokio::sync::Semaphore::new(MAILBOX_SLOTS)),
            until: Arc::new(std::sync::Mutex::new(None)),
            last_done: Arc::new(std::sync::Mutex::new(tokio::time::Instant::now())),
            clicks: Arc::new(watch::Sender::new(0)),
            asked: Arc::new(our_requests::OurRequests::new()),
        }
    }

    /// Counts a click till the guard is dropped, also when the asker went away.
    pub(super) fn clicked(&self) -> ClickGuard {
        self.clicks.send_modify(|n| *n += 1);
        ClickGuard(self.clicks.clone())
    }

    /// A slot of the lane for a read in the background. Such one starts not while the user
    /// waits for a mail, outlook is slower for everything when a lot runs at once.
    pub(super) async fn slot_after_clicks<'a>(
        &self,
        queue: &'a tokio::sync::Semaphore,
    ) -> Result<tokio::sync::SemaphorePermit<'a>> {
        let mut left = CLICK_HOLD;
        loop {
            let since = tokio::time::Instant::now();
            let mut clicks = self.clicks.subscribe();
            let _ = tokio::time::timeout(left, clicks.wait_for(|n| *n == 0)).await;
            left = left.saturating_sub(since.elapsed());
            let slot = self.slot(queue).await?;
            // a click came while it was in the queue: give the slot back
            if left.is_zero() || *self.clicks.borrow() == 0 {
                return Ok(slot);
            }
        }
    }

    pub(super) fn queue(&self, lane: Lane) -> &tokio::sync::Semaphore {
        match lane {
            Lane::Fast => &self.fast,
            Lane::Bulk => &self.bulk,
            Lane::Click => &self.click,
            Lane::Graph => &self.graph,
        }
    }

    pub(super) fn done(&self) {
        *self.last_done.lock().unwrap_or_else(|e| e.into_inner()) = tokio::time::Instant::now();
    }

    /// A slot of the lane. A long queue may wait long, but no request back in
    /// SLOT_WAIT means the ones in the slots hang: then it fails in stead of waiting
    /// for ever without a word in the log.
    pub(super) async fn slot<'a>(
        &self,
        queue: &'a tokio::sync::Semaphore,
    ) -> Result<tokio::sync::SemaphorePermit<'a>> {
        loop {
            match tokio::time::timeout(SLOT_WAIT, queue.acquire()).await {
                Ok(slot) => return slot.map_err(|_| anyhow!("the session is not running")),
                Err(_) => {
                    let idle = self
                        .last_done
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .elapsed();
                    if idle >= SLOT_WAIT {
                        tracing::warn!(
                            "no request came back in {} s, the session does not answer",
                            idle.as_secs()
                        );
                        bail!("the session does not answer, use Sign in to start it again");
                    }
                }
            }
        }
    }

    /// Wait while the session is paused.
    pub(super) async fn wait(&self) {
        loop {
            let until = *self.until.lock().unwrap_or_else(|e| e.into_inner());
            match until {
                Some(t) if t > tokio::time::Instant::now() => tokio::time::sleep_until(t).await,
                _ => return,
            }
        }
    }

    /// Pause every request of the session for `wait`, a longer pause already set stays.
    pub(super) fn pause(&self, wait: Duration) {
        let t = tokio::time::Instant::now() + wait.min(MAX_PAUSE);
        let mut until = self.until.lock().unwrap_or_else(|e| e.into_inner());
        if until.is_none_or(|u| u < t) {
            *until = Some(t);
        }
    }
}

/// One click that is not answered yet.
pub(super) struct ClickGuard(Arc<watch::Sender<usize>>);

impl Drop for ClickGuard {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n = n.saturating_sub(1));
    }
}
