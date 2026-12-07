// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The work behind the screen for one account: its session (local browser or the
//! gateway), the sync and the loading of mails. All of it runs on the runtime, the
//! screen only gets a [`Msg`] back, so it never waits on the network.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mail::{ComposeKind, Draft, SyncLimits};
use outlook_core::{MessageBody, SessionState};
use session::{SessionEvent, SessionHandle, TokenCache};
use store::Store;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::task::JoinHandle;

use crate::accounts::Account;

/// What comes back from the background, always tagged with the account: a answer of a
/// account the user already left is dropped by the screen.
pub enum Msg {
    Session {
        account: String,
        state: SessionState,
    },
    Synced {
        account: String,
        result: Result<(), String>,
    },
    Body {
        account: String,
        id: String,
        result: Result<MessageBody, String>,
    },
    /// the people of a reply, as outlook would pick them
    Prepared {
        account: String,
        kind: ComposeKind,
        result: Result<(Vec<String>, Vec<String>), String>,
    },
    Sent {
        account: String,
        result: Result<(), String>,
    },
    /// the answer of Test on the gateway screen
    Probed {
        gateway: String,
        result: Result<(), String>,
    },
}

pub struct Engine {
    account: String,
    handle: SessionHandle,
    store: Arc<Mutex<Store>>,
    rt: Handle,
    tx: UnboundedSender<Msg>,
    /// the session and its event pump, stopped when the account is left
    tasks: Vec<JoinHandle<()>>,
}

fn text(e: &anyhow::Error) -> String {
    format!("{e:#}")
}

impl Engine {
    pub fn start(
        rt: Handle,
        acc: &Account,
        browser: Option<PathBuf>,
        store: Arc<Mutex<Store>>,
        tx: UnboundedSender<Msg>,
    ) -> Self {
        let cfg = acc.session_config(browser);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let (handle, commands) = session::handle();
        let account = acc.id.clone();

        let (run_tx, run_id) = (tx.clone(), account.clone());
        let run = rt.spawn(async move {
            if let Err(e) = session::run(cfg, TokenCache::default(), ev_tx, commands).await {
                tracing::warn!("session ended: {e:#}");
                let state = SessionState::Failed(text(&e));
                let _ = run_tx.send(Msg::Session {
                    account: run_id,
                    state,
                });
            }
        });

        let (pump_tx, pump_id) = (tx.clone(), account.clone());
        let pump = rt.spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                // the endpoints are for the window app (pictures), not needed here
                if let SessionEvent::State(state) = ev {
                    let msg = Msg::Session {
                        account: pump_id.clone(),
                        state,
                    };
                    if pump_tx.send(msg).is_err() {
                        break;
                    }
                }
            }
        });

        Self {
            account,
            handle,
            store,
            rt,
            tx,
            tasks: vec![run, pump],
        }
    }

    /// Folders and the newest mails into the cache; the screen reads them from there.
    pub fn sync(&self) {
        let (h, store, tx, account) = self.parts();
        self.rt.spawn(async move {
            let result = mail::sync(&h, &store, SyncLimits::default())
                .await
                .map(|_| ())
                .map_err(|e| text(&e));
            let _ = tx.send(Msg::Synced { account, result });
        });
    }

    /// The body of a mail: from the cache when it is there, else from the server (and
    /// then kept in the cache).
    pub fn body(&self, id: String) {
        let cached = self.store.lock().ok().and_then(|s| s.body(&id).ok().flatten());
        let (h, store, tx, account) = self.parts();
        if let Some(b) = cached {
            let _ = tx.send(Msg::Body {
                account,
                id,
                result: Ok(b),
            });
            return;
        }
        self.rt.spawn(async move {
            let result = match mail::fetch_body(&h, &id).await {
                Ok(b) => {
                    if let Ok(mut s) = store.lock()
                        && let Err(e) = s.put_body(&b)
                    {
                        tracing::warn!("body not cached: {e:#}");
                    }
                    Ok(b)
                }
                Err(e) => Err(text(&e)),
            };
            let _ = tx.send(Msg::Body {
                account,
                id,
                result,
            });
        });
    }

    /// Marks a mail as read: in the cache at once, on the server in the background.
    pub fn mark_read(&self, id: &str) {
        if let Ok(mut s) = self.store.lock()
            && let Err(e) = s.set_read(id, true)
        {
            tracing::warn!("read mark not cached: {e:#}");
        }
        let h = self.handle.clone();
        let id = id.to_owned();
        self.rt.spawn(async move {
            if let Err(e) = mail::set_read(&h, &id, true).await {
                // next sync puts it back as the server has it, nothing lost
                tracing::warn!("read mark not on the server: {e:#}");
            }
        });
    }

    /// Who a reply goes to: reply-to or the sender, for reply all also the others but
    /// never `me`.
    pub fn prepare(&self, kind: ComposeKind, me: String) {
        let (h, _, tx, account) = self.parts();
        self.rt.spawn(async move {
            let (id, all) = match &kind {
                ComposeKind::Reply(id) => (id.clone(), false),
                ComposeKind::ReplyAll(id) => (id.clone(), true),
                _ => {
                    let result = Ok((Vec::new(), Vec::new()));
                    let _ = tx.send(Msg::Prepared { account, kind, result });
                    return;
                }
            };
            let result = mail::reply_recipients(&h, &id, all, &me)
                .await
                .map_err(|e| text(&e));
            let _ = tx.send(Msg::Prepared { account, kind, result });
        });
    }

    /// Saves the draft on the server and sends it. When it fails it stays in Drafts.
    pub fn send(&self, kind: ComposeKind, draft: Draft) {
        let (h, _, tx, account) = self.parts();
        self.rt.spawn(async move {
            let result = mail::send(&h, &kind, &draft, None).await.map_err(|e| text(&e));
            let _ = tx.send(Msg::Sent { account, result });
        });
    }

    fn parts(&self) -> (SessionHandle, Arc<Mutex<Store>>, UnboundedSender<Msg>, String) {
        (
            self.handle.clone(),
            self.store.clone(),
            self.tx.clone(),
            self.account.clone(),
        )
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // same as the window app does when it stops a session
        for t in &self.tasks {
            t.abort();
        }
    }
}
