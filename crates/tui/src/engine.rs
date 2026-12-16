// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The work behind the screen for one account: its session, the sync and the loading
//! of mails. When the window app runs and has the account open, its session is used
//! (one session per account: a second browser or gateway connection does not work);
//! else the tui starts its own, local browser or gateway. All of it runs on the
//! runtime, the screen only gets a [`Msg`] back, so it never waits on the network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use anyhow::Result;
use mail::link::{AppState, LinkApi};
use mail::{ComposeKind, Draft, MailApi, SyncLimits};
use outlook_core::{MessageBody, SessionState};
use serde_json::Value;
use session::{FetchRequest, SessionEvent, SessionHandle};
use store::Store;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::task::JoinHandle;

use crate::accounts::Account;
use crate::server::Own;

/// the whole folder tree is a request per folder with subfolders, so not each sync
const TREE_EVERY: std::time::Duration = std::time::Duration::from_secs(12 * 60 * 60);
/// a opened folder is listed when you stay on it this long
const LIST_AFTER: std::time::Duration = std::time::Duration::from_millis(400);
/// and not again within this time
const LIST_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// What comes back from the background, always tagged with the account: a answer of a
/// account the user already left is dropped by the screen.
pub enum Msg {
    /// the answer of the assistant to question `generation`
    Ai {
        generation: u64,
        result: Result<String, String>,
    },
    Session {
        account: String,
        state: SessionState,
    },
    /// the newest page of a opened folder is in the cache
    Listed { account: String },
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
    /// the session is the one of the window app (true), or our own
    Via {
        account: String,
        app: bool,
    },
    /// a delete, move, read or flag on the server is done (or not)
    Done {
        account: String,
        what: &'static str,
        result: Result<(), String>,
    },
    /// the answer of a job (jobs.rs)
    Job {
        account: String,
        out: crate::jobs::Out,
    },
    /// the answer of Test on the gateway screen
    Probed {
        gateway: String,
        result: Result<(), String>,
    },
}

/// What can happen to one mail on the server.
#[derive(Clone)]
pub enum Op {
    /// to Deleted Items, or for good
    Delete { forever: bool },
    Move(mail::MoveTarget),
    Read(bool),
    Flag(bool),
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Op::Delete { forever: true } => "deleted for good",
            Op::Delete { forever: false } => "deleted",
            Op::Move(mail::MoveTarget::Archive) => "archived",
            Op::Move(_) => "moved",
            Op::Read(true) => "marked read",
            Op::Read(false) => "marked unread",
            Op::Flag(true) => "flagged",
            Op::Flag(false) => "flag removed",
        }
    }
}

/// how often the state of the app is asked while its session is used
const APP_POLL: Duration = Duration::from_secs(10);
/// how often is looked if the app is back: faster, the app waits a few seconds on the
/// browser profile before it ends the browser of the tui
const APP_BACK_POLL: Duration = Duration::from_secs(2);

/// The session the requests go to: our own, or the one of the app.
#[derive(Clone)]
pub enum Api {
    Own(SessionHandle),
    App(LinkApi),
}

// same shape as the trait, an async fn would hide the Send bound
#[allow(clippy::manual_async_fn)]
impl MailApi for Api {
    fn get_json(&self, path: &str) -> impl Future<Output = Result<Value>> + Send {
        async move {
            match self {
                Api::Own(h) => MailApi::get_json(h, path).await,
                Api::App(l) => l.get_json(path).await,
            }
        }
    }

    fn request(&self, req: FetchRequest) -> impl Future<Output = Result<Option<Value>>> + Send {
        async move {
            match self {
                Api::Own(h) => MailApi::request(h, req).await,
                Api::App(l) => l.request(req).await,
            }
        }
    }

    fn personal(&self) -> bool {
        match self {
            Api::Own(h) => MailApi::personal(h),
            Api::App(l) => l.personal(),
        }
    }

    fn fetch_status(&self, req: FetchRequest) -> impl Future<Output = Result<(u16, String)>> + Send {
        async move {
            match self {
                Api::Own(h) => MailApi::fetch_status(h, req).await,
                Api::App(l) => l.fetch_status(req).await,
            }
        }
    }

    fn raw(&self, req: FetchRequest) -> impl Future<Output = Result<String>> + Send {
        async move {
            match self {
                Api::Own(h) => MailApi::raw(h, req).await,
                Api::App(l) => l.raw(req).await,
            }
        }
    }
}

fn app_state(s: &AppState) -> SessionState {
    if s.ready {
        SessionState::Ready { hosts: Vec::new() }
    } else {
        // the app signs in, or waits on the user: it is its job, here we wait
        SessionState::Starting
    }
}

pub struct Engine {
    account: String,
    api: Arc<RwLock<Api>>,
    store: Arc<Mutex<Store>>,
    rt: Handle,
    tx: UnboundedSender<Msg>,
    /// more may be fetched then what is opened
    ahead: bool,
    /// was the whole folder tree read in this run
    tree_read: Mutex<Option<std::time::Instant>>,
    /// the folder that was opened last, and when each one got its newest page
    opened: Arc<Mutex<(String, HashMap<String, std::time::Instant>)>>,
    /// the session and its event pump, stopped when the account is left
    tasks: Vec<JoinHandle<()>>,
}

fn text(e: &anyhow::Error) -> String {
    format!("{e:#}")
}

impl Engine {
    /// `cfg` is the session started when the window app does not have the account:
    /// browser, gateway, imap or pop3 (server.rs).
    pub fn start(
        rt: Handle,
        acc: &Account,
        cfg: Own,
        store: Arc<Mutex<Store>>,
        tx: UnboundedSender<Msg>,
    ) -> Self {
        let (handle, commands) = session::handle();
        let account = acc.id.clone();
        let api = Arc::new(RwLock::new(Api::Own(handle.clone())));

        let (task_api, task_tx, id) = (api.clone(), tx.clone(), account.clone());
        // a account with a gateway always goes through its gateway, never through the
        // window app: only a local browser profile can not be used by both at once
        let may_use_app = !cfg.via_gateway();
        let task = rt.spawn(async move {
            let send = |m: Msg| task_tx.send(m).is_ok();
            if !may_use_app {
                own_session(cfg, commands, &id, &task_tx).await;
                return;
            }
            // the first own session gets the handle the screen has already
            let mut own = Some((handle, commands));
            loop {
                if let Some((link, first)) = LinkApi::find(&id).await {
                    tracing::info!("the session of the window app is used");
                    *task_api.write().unwrap_or_else(|e| e.into_inner()) = Api::App(link.clone());
                    send(Msg::Via { account: id.clone(), app: true });
                    send(Msg::Session { account: id.clone(), state: app_state(&first) });
                    follow_app(&link, first.ready, &id, &send).await;
                    tracing::info!("the window app is gone, the own session starts");
                }
                let (h, commands) = own.take().unwrap_or_else(session::handle);
                *task_api.write().unwrap_or_else(|e| e.into_inner()) = Api::Own(h);
                send(Msg::Via { account: id.clone(), app: false });
                // the app came back: our browser stops so the app has the profile alone,
                // two on one profile broke the sign-in of the app
                tokio::select! {
                    () = async {
                        own_session(cfg.clone(), commands, &id, &task_tx).await;
                        app_back(&id).await;
                    } => {}
                    () = app_back(&id) => {}
                }
                tracing::info!("the window app is back, its session is used again");
            }
        });

        Self {
            account,
            api,
            store,
            rt,
            tx,
            ahead: acc.ahead,
            tree_read: Default::default(),
            opened: Default::default(),
            tasks: vec![task],
        }
    }

    /// Folders and the newest mails into the cache; the screen reads them from there.
    pub fn sync(&self) {
        let (h, store, tx, account) = self.parts();
        let full_tree = {
            let mut last = self.tree_read.lock().unwrap_or_else(|e| e.into_inner());
            let due = last.is_none_or(|t| t.elapsed() > TREE_EVERY);
            if due {
                *last = Some(std::time::Instant::now());
            }
            due
        };
        let limits = if self.ahead {
            SyncLimits::default()
        } else {
            SyncLimits { full_tree, ..SyncLimits::only_opened() }
        };
        self.rt.spawn(async move {
            let result = mail::sync(&h, &store, limits)
                .await
                .map(|_| ())
                .map_err(|e| text(&e));
            let _ = tx.send(Msg::Synced { account, result });
        });
    }

    /// A folder is opened: its newest page, when the sync only does the inbox.
    pub fn list_folder(&self, folder: String) {
        if self.ahead {
            return;
        }
        let (h, store, tx, account) = self.parts();
        let opened = self.opened.clone();
        opened.lock().unwrap_or_else(|e| e.into_inner()).0 = folder.clone();
        // the sync does the inbox already
        let inbox = store.lock().ok().and_then(|s| s.folder_ranks().ok());
        if inbox.is_some_and(|r| r.iter().any(|(id, n)| *n == 0 && *id == folder)) {
            return;
        }
        self.rt.spawn(async move {
            // walking over the folders with the arrow keys asks nothing
            tokio::time::sleep(LIST_AFTER).await;
            {
                let mut o = opened.lock().unwrap_or_else(|e| e.into_inner());
                if o.0 != folder || o.1.get(&folder).is_some_and(|t| t.elapsed() < LIST_AGAIN) {
                    return;
                }
                o.1.insert(folder.clone(), std::time::Instant::now());
            }
            match mail::fetch_older(&h, &store, &folder, 0, 50).await {
                Ok(_) => {
                    let _ = tx.send(Msg::Listed { account });
                }
                Err(e) => tracing::warn!("folder not refreshed: {e:#}"),
            }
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
        let h = self.api();
        let id = id.to_owned();
        self.rt.spawn(async move {
            if let Err(e) = mail::set_read(&h, &id, true).await {
                // next sync puts it back as the server has it, nothing lost
                tracing::warn!("read mark not on the server: {e:#}");
            }
        });
    }

    /// Does `op` on the server. The cache and the screen changed already: on a error the
    /// screen says so and the next sync puts back how the server has it.
    pub fn act(&self, id: String, op: Op) {
        let (h, _, tx, account) = self.parts();
        // a move (also a delete to Deleted Items) gives the new id: that one can go back
        let target = match &op {
            Op::Delete { forever: false } => Some(mail::MoveTarget::DeletedItems),
            Op::Move(t) => Some(t.clone()),
            _ => None,
        };
        if let Some(target) = target {
            let what = op.name();
            self.rt.spawn(async move {
                let result = mail::move_to(&h, &id, &target).await.map_err(|e| text(&e));
                let out = crate::jobs::Out::Moved { what, old_id: id, result };
                let _ = tx.send(Msg::Job { account, out });
            });
            return;
        }
        self.rt.spawn(async move {
            let done = match &op {
                Op::Delete { forever } => mail::delete(&h, &id, *forever).await,
                Op::Move(target) => mail::move_to(&h, &id, target).await.map(|_| ()),
                Op::Read(read) => mail::set_read(&h, &id, *read).await,
                Op::Flag(on) => {
                    let state = if *on { mail::FlagState::Flagged } else { mail::FlagState::NotFlagged };
                    mail::set_flag(&h, &id, state).await
                }
            };
            let result = done.map_err(|e| text(&e));
            let _ = tx.send(Msg::Done { account, what: op.name(), result });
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
    pub fn send(&self, kind: ComposeKind, draft: Draft, existing: Option<mail::DraftRef>) {
        let (h, _, tx, account) = self.parts();
        self.rt.spawn(async move {
            let result = mail::send(&h, &kind, &draft, existing).await.map_err(|e| text(&e));
            let _ = tx.send(Msg::Sent { account, result });
        });
    }

    /// what a job needs: the session, the way back to the screen and the account
    pub(crate) fn handles(&self) -> (Api, UnboundedSender<Msg>, String) {
        (self.api(), self.tx.clone(), self.account.clone())
    }

    pub(crate) fn runtime(&self) -> &Handle {
        &self.rt
    }

    fn api(&self) -> Api {
        self.api.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn parts(&self) -> (Api, Arc<Mutex<Store>>, UnboundedSender<Msg>, String) {
        (
            self.api(),
            self.store.clone(),
            self.tx.clone(),
            self.account.clone(),
        )
    }
}

/// The state of the session of the app to the screen, as long as the app has it.
async fn follow_app(link: &LinkApi, ready: bool, id: &str, send: &impl Fn(Msg) -> bool) {
    let mut last = ready;
    loop {
        tokio::time::sleep(APP_POLL).await;
        match link.state().await {
            Ok(Some((s, _))) => {
                if s.ready != last {
                    last = s.ready;
                    send(Msg::Session { account: id.to_owned(), state: app_state(&s) });
                }
            }
            // the app closed or left the account: from here on our own
            _ => return,
        }
    }
}

/// Returns when the window app runs (again) and has this account.
async fn app_back(id: &str) {
    loop {
        tokio::time::sleep(APP_BACK_POLL).await;
        if LinkApi::find(id).await.is_some() {
            return;
        }
    }
}

/// Our own session (local browser, gateway, imap or pop3) with its events to the
/// screen, until it ends or the account is left (the task is stopped then).
async fn own_session(
    cfg: Own,
    commands: session::CommandReceiver,
    id: &str,
    tx: &UnboundedSender<Msg>,
) {
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let pump = async {
        while let Some(ev) = ev_rx.recv().await {
            // the endpoints are for the window app (pictures), not needed here
            if let SessionEvent::State(state) = ev {
                let msg = Msg::Session {
                    account: id.to_owned(),
                    state,
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
        }
    };
    let run = async {
        if let Err(e) = cfg.run(ev_tx, commands).await {
            tracing::warn!("session ended: {e:#}");
            let _ = tx.send(Msg::Session {
                account: id.to_owned(),
                state: SessionState::Failed(text(&e)),
            });
        }
    };
    tokio::join!(run, pump);
}

impl Drop for Engine {
    fn drop(&mut self) {
        // same as the window app does when it stops a session
        for t in &self.tasks {
            t.abort();
        }
    }
}
