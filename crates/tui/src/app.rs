// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The state of the screen: which account, folder and mail, and what the background
//! answered. Drawing is in `ui`, the keys in `keys`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mail::ComposeKind;
use outlook_core::{Folder, MessageSummary, SessionState};
use ratatui::layout::Rect;
use ratatui::widgets::ListState;
use settings::Gateway;
use store::Store;
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedSender;

use crate::accounts::{self, Account};
use crate::compose::{self, Written};
use crate::gateways;
use crate::engine::{Engine, Msg};
use crate::text;

/// how many mails of a folder the list shows, the cache holds what the sync fetched
const LIST_LIMIT: u32 = 500;
/// a ready session syncs again after this long
const AUTO_SYNC: Duration = Duration::from_secs(5 * 60);
/// folders deeper then this are shown on this level (and a loop in the parents ends)
const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Folders,
    Messages,
    Reader,
}

/// Where the panes were drawn the last time, for the mouse.
#[derive(Default, Clone)]
pub struct Areas {
    pub folders: Rect,
    pub list: Rect,
    pub reader: Rect,
    /// the list of the gateway screen, empty when it is not open
    pub gateways: Rect,
    /// the keys at the bottom that can be clicked, and the key each one presses
    pub hints: Vec<(Rect, ratatui::crossterm::event::KeyCode)>,
    /// the links on the screen now (reader or event), and where they go
    pub links: Vec<(Rect, String)>,
    /// the events in the calendar grid or list, by index in the events
    pub events: Vec<(Rect, usize)>,
    /// the keys in a open box (yes, no, the tasks of the AI box), clickable
    pub box_keys: Vec<(Rect, ratatui::crossterm::event::KeyCode)>,
    /// rows of the text in the mail form, for page up and down
    pub body_rows: u16,
}

/// Something for the editor of the user; the loop gives it the terminal.
pub enum EditJob {
    Mail(compose::Job),
    Gateway { gateway: Gateway, text: String },
    Event { job: crate::cal::EventJob, text: String },
    Contact { job: crate::people::ContactJob, text: String },
}

impl EditJob {
    pub fn text(&self) -> &str {
        match self {
            EditJob::Mail(j) => &j.text,
            EditJob::Gateway { text, .. } | EditJob::Event { text, .. } | EditJob::Contact { text, .. } => text,
        }
    }
}

/// A written mail that waits for y (send), e (edit again) or d (drop).
pub struct Confirm {
    pub kind: ComposeKind,
    /// what the editor gave back, to open it again
    pub text: String,
    /// none when the text has a mistake, then `problem` says which
    pub written: Option<Written>,
    pub problem: Option<String>,
    pub sending: bool,
}

/// A box over the panes that takes the keys while it is open.
pub enum Overlay {
    /// ?: all the keys
    Help,
    /// delete for good: waits for y
    Forever { ids: Vec<String>, subject: String },
    /// a other question with y: what happens then
    Ask { question: String, then: Then },
    /// a line to type: a folder name, a task
    Input { purpose: InputFor, text: String },
    /// A: the attachments of the open mail
    Files { state: ListState },
    /// v: the folder to move the mail to
    Move { state: ListState },
    /// b: people from the cache, filtered by what is typed. Enter picks, tab writes to them
    Book(crate::overlay::Book),
    /// i: the AI box over the open mail or event
    Ai,
    /// enter or a click: the selected event, read with its links
    Event { scroll: u16 },
}

/// What y on a `Overlay::Ask` does.
pub enum Then {
    DeleteFolder { id: String, name: String },
    DeleteEvent(crate::cal::Removal),
    DeleteContact(String),
    DeleteTask { list: String, id: String },
    /// esc on a written mail in the form
    DropForm,
    /// yes to sending the text to the assistant, once per session
    SendToAi(crate::assist::Task),
}

/// What the typed line of a `Overlay::Input` is for.
#[derive(Clone)]
pub enum InputFor {
    /// a new folder under this one, none for the top
    NewFolder(Option<String>),
    RenameFolder(String),
    NewTask,
    NewList,
    /// a free question for the assistant
    AiQuestion,
}

/// The screen: mail, or one of the other parts.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Mail,
    Calendar,
    People,
    Tasks,
}

/// /: what is searched. While `typing` the keys go to the query.
pub struct Search {
    pub query: String,
    pub typing: bool,
}

pub struct Reading {
    pub id: String,
    pub header: Vec<(&'static str, String)>,
    /// none while it loads
    pub text: Option<String>,
    /// the html of the mail as styled lines (bold, links, tables), none for a text mail
    pub rich: Option<Vec<mail::format::RichLine>>,
    /// the html itself, for O (in the browser)
    pub html: Option<String>,
}

impl Reading {
    /// The body came: the text, and the html as styled lines when it has html.
    pub fn fill(&mut self, b: &outlook_core::MessageBody) {
        self.text = Some(text::body_text(b));
        let html = b.html.as_ref().filter(|h| !h.trim().is_empty());
        self.rich = html.map(|h| mail::format::html_to_rich(h));
        self.html = html.cloned();
    }
}

pub struct App {
    pub accounts: Vec<Account>,
    pub active: usize,
    pub session: SessionState,
    pub status: String,
    pub syncing: bool,
    pub folders: Vec<(Folder, usize)>,
    pub folder_state: ListState,
    pub messages: Vec<MessageSummary>,
    pub msg_state: ListState,
    pub reading: Option<Reading>,
    pub scroll: u16,
    pub focus: Focus,
    pub quit: bool,
    /// made-up mail, no session
    pub demo: bool,
    pub(crate) store: Option<Arc<Mutex<Store>>>,
    pub(crate) engine: Option<Engine>,
    last_sync: Option<Instant>,
    pub(crate) rt: Handle,
    pub(crate) tx: UnboundedSender<Msg>,
    key: String,
    browser: Option<PathBuf>,
    /// the data folder, to read the accounts again after a gateway change
    pub(crate) data: PathBuf,
    /// for the loop: open the editor with this
    pub edit: Option<EditJob>,
    pub confirm: Option<Confirm>,
    pub gateways: Option<gateways::Screen>,
    /// the terminal sends clicks and the wheel; off, the terminal can select text
    pub mouse: bool,
    /// which part of the keys at the bottom is shown (. shows the next)
    pub hint_page: usize,
    /// F: the folders pane folded to a small strip, more room for the mail
    pub folders_small: bool,
    /// the view those keys belong to, a other view starts at the first part again
    pub hint_view: Option<View>,
    pub areas: Areas,
    /// the session is borrowed from the window app, it runs at the same time
    pub via_app: bool,
    pub overlay: Option<Overlay>,
    /// the list shows search results in place of the folder
    pub search: Option<Search>,
    /// space marked these mails: the keys work on all of them
    pub marked: HashSet<String>,
    /// a delete or move on its way: old id and the folder it came from
    pub undo_wait: HashMap<String, String>,
    /// done moves that z can put back: new id and the folder it came from
    pub undo: Vec<(String, String)>,
    /// t: conversations together
    pub threads: bool,
    /// the attachments of the open mail, when it has them
    pub files: Option<crate::attach::Files>,
    /// a draft that is in the editor: it is sent as that draft
    pub draft: Option<mail::DraftRef>,
    pub view: View,
    pub cal: crate::cal::Cal,
    pub people: crate::people::People,
    pub tasks: crate::tasks::Tasks,
    /// the AI box (i): what was asked and the answer
    pub ai: crate::assist::Ai,
    /// the assistants of Settings > AI assistants, read at the start
    pub agents: settings::Agents,
    /// a drafted text that goes on top of the reply to the mail with this id
    pub reply_text: Option<(String, String)>,
    /// the mail being written in the tui
    pub form: Option<Box<crate::form::Form>>,
    /// the form while its mail is in the confirm box: e goes back to it
    pub form_back: Option<Box<crate::form::Form>>,
    /// H: the plain text in stead of the html of a mail
    pub plain: bool,
    /// photos and presence of contacts
    pub faces: crate::faces::Faces,
}

impl App {
    pub fn new(
        accounts: Vec<Account>,
        key: String,
        browser: Option<PathBuf>,
        rt: Handle,
        tx: UnboundedSender<Msg>,
        demo: bool,
        data: PathBuf,
    ) -> Self {
        Self {
            demo,
            data,
            edit: None,
            confirm: None,
            gateways: None,
            mouse: false,
            hint_page: 0,
            folders_small: false,
            hint_view: None,
            areas: Areas::default(),
            via_app: false,
            overlay: None,
            search: None,
            marked: HashSet::new(),
            undo_wait: HashMap::new(),
            undo: Vec::new(),
            threads: false,
            files: None,
            draft: None,
            view: View::Mail,
            cal: Default::default(),
            people: Default::default(),
            tasks: Default::default(),
            ai: Default::default(),
            agents: Default::default(),
            reply_text: None,
            form: None,
            form_back: None,
            plain: false,
            faces: Default::default(),
            store: None,
            accounts,
            active: 0,
            session: SessionState::Idle,
            status: String::new(),
            syncing: false,
            folders: Vec::new(),
            folder_state: ListState::default(),
            messages: Vec::new(),
            msg_state: ListState::default(),
            reading: None,
            scroll: 0,
            focus: Focus::Folders,
            quit: false,
            engine: None,
            last_sync: None,
            rt,
            tx,
            key,
            browser,
        }
    }

    pub fn account(&self) -> Option<&Account> {
        self.accounts.get(self.active)
    }

    /// the open account is a imap or pop3 server (no browser, no outlook pages)
    pub fn mail_server(&self) -> bool {
        self.account().is_some_and(|a| a.kind.is_mail_server())
    }

    /// Can the open account do `f`? The demo has all.
    pub fn can(&self, f: accounts::Feature) -> bool {
        self.demo || self.account().is_none_or(|a| a.has(f))
    }

    /// [`App::can`], and when not the status line says why.
    pub fn allowed(&mut self, f: accounts::Feature) -> bool {
        if self.can(f) {
            return true;
        }
        self.status = f.needs().into();
        false
    }

    /// Goes to a other account: the old session stops, the new one starts, the list
    /// comes at once from its cache.
    pub fn switch(&mut self, index: usize) {
        let Some(acc) = self.accounts.get(index).cloned() else {
            return;
        };
        self.engine = None;
        self.store = None;
        self.via_app = false;
        // a mail being written belongs to the account it started in
        self.confirm = None;
        self.edit = None;
        self.overlay = None;
        self.search = None;
        self.marked.clear();
        self.undo_wait.clear();
        self.undo.clear();
        self.files = None;
        self.draft = None;
        self.view = View::Mail;
        self.cal = Default::default();
        self.people = Default::default();
        self.tasks = Default::default();
        self.ai.forget();
        // other account, other organization: its photos and presence
        self.faces.photos.clear();
        self.faces.presence.clear();
        self.active = index;
        self.session = SessionState::Idle;
        self.syncing = false;
        self.last_sync = None;
        self.reading = None;
        self.folders.clear();
        self.messages.clear();
        self.focus = Focus::Folders;
        if self.demo {
            match crate::demo::store(chrono::Utc::now().timestamp()) {
                Ok(s) => {
                    self.store = Some(Arc::new(Mutex::new(s)));
                    self.session = SessionState::Ready { hosts: Vec::new() };
                    self.status = "demo: made-up mail, no session".into();
                }
                Err(e) => self.status = format!("demo not made: {e:#}"),
            }
            self.reload_folders();
            return;
        }
        if !acc.supported() {
            self.status = format!("{} accounts are not in the terminal version yet", acc.kind_name());
            return;
        }
        let store = match accounts::open_store(&acc.database, &self.key) {
            Ok(s) => Arc::new(Mutex::new(s)),
            Err(e) => {
                self.status = format!("cache not opened: {e:#}");
                return;
            }
        };
        // the keyring is asked here, not on the runtime
        // a missing secret does not stop here: when the window app has this account
        // open its session is used, else the own one fails with the reason
        let own = crate::server::prepare(&acc, self.browser.clone(), &self.key)
            .unwrap_or_else(crate::server::Own::Missing);
        let engine = Engine::start(self.rt.clone(), &acc, own, store.clone(), self.tx.clone());
        self.store = Some(store);
        self.engine = Some(engine);
        self.status = "starting the session".into();
        self.reload_folders();
    }

    fn store_folders(&self) -> (Vec<Folder>, Vec<(String, u32)>) {
        let Some(store) = &self.store else {
            return Default::default();
        };
        let Ok(s) = store.lock() else {
            return Default::default();
        };
        (s.folders().unwrap_or_default(), s.folder_ranks().unwrap_or_default())
    }

    /// The folder tree from the cache, keeps the selected folder when it is still there.
    pub fn reload_folders(&mut self) {
        let keep = self.folder_id();
        let (all, ranks) = self.store_folders();
        self.folders = tree(all, &ranks.into_iter().collect());
        let at = keep
            .and_then(|id| self.folders.iter().position(|(f, _)| f.id == id))
            .or((!self.folders.is_empty()).then_some(0));
        self.folder_state.select(at);
        self.reload_messages();
    }

    pub fn folder_id(&self) -> Option<String> {
        let i = self.folder_state.selected()?;
        self.folders.get(i).map(|(f, _)| f.id.clone())
    }

    /// Goes to folder `i` of the list: its mails, and the reader is empty again (the open
    /// mail belonged to the folder that was left). A search ends.
    pub fn pick_folder(&mut self, i: usize) {
        if i >= self.folders.len() || (Some(i) == self.folder_state.selected() && self.search.is_none()) {
            return;
        }
        self.folder_state.select(Some(i));
        self.msg_state.select(None);
        self.search = None;
        self.reading = None;
        self.files = None;
        self.marked.clear();
        self.reload_messages();
        self.list_opened();
    }

    /// The newest mails of the open folder from the server, when the sync skips it.
    fn list_opened(&self) {
        if let (Some(e), Some(f)) = (&self.engine, self.folder_id()) {
            e.list_folder(f);
        }
    }

    pub fn reload_messages(&mut self) {
        let keep = self
            .msg_state
            .selected()
            .and_then(|i| self.messages.get(i))
            .map(|m| m.id.clone());
        let query = self.search.as_ref().filter(|s| !s.typing && !s.query.trim().is_empty());
        let list = match (&self.store, self.folder_id(), query) {
            // search: every folder of the cache
            (Some(store), _, Some(q)) => store
                .lock()
                .ok()
                .and_then(|s| s.search(q.query.trim(), LIST_LIMIT).ok())
                .unwrap_or_default(),
            (Some(store), Some(f), None) => store
                .lock()
                .ok()
                .and_then(|s| s.messages(&f, LIST_LIMIT).ok())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        self.messages = if self.threads { crate::marks::by_thread(list) } else { list };
        let at = keep
            .and_then(|id| self.messages.iter().position(|m| m.id == id))
            .or((!self.messages.is_empty()).then_some(0));
        self.msg_state.select(at);
    }

    pub fn sync(&mut self) {
        if self.demo {
            self.status = "demo: there is nothing to sync".into();
            return;
        }
        let ready = matches!(self.session, SessionState::Ready { .. });
        match &self.engine {
            Some(e) if ready && !self.syncing => {
                self.syncing = true;
                self.last_sync = Some(Instant::now());
                self.status = "syncing".into();
                e.sync();
            }
            Some(_) if !ready => self.status = "the session is not ready yet".into(),
            _ => {}
        }
    }

    /// Opens the selected mail in the reader.
    pub fn open(&mut self) {
        let Some(m) = self.msg_state.selected().and_then(|i| self.messages.get(i)).cloned() else {
            return;
        };
        let from = if m.from_address.is_empty() {
            text::one_line(&m.from)
        } else {
            format!("{} <{}>", text::one_line(&m.from), text::one_line(&m.from_address))
        };
        self.reading = Some(Reading {
            id: m.id.clone(),
            header: vec![
                ("From", from),
                ("Date", text::full_date(m.received)),
                ("Subject", text::one_line(&m.subject)),
            ],
            text: None,
            rich: None,
            html: None,
        });
        self.scroll = 0;
        self.focus = Focus::Reader;
        self.after_open(&m);
        match &self.engine {
            Some(e) => e.body(m.id.clone()),
            // the demo has every body in its cache
            None => self.body_from_cache(&m.id),
        }
        if !m.is_read {
            match (&self.engine, &self.store) {
                (Some(e), _) => e.mark_read(&m.id),
                (None, Some(s)) => {
                    if let Ok(mut s) = s.lock() {
                        let _ = s.set_read(&m.id, true);
                    }
                }
                (None, None) => {}
            }
            if let Some(x) = self.messages.iter_mut().find(|x| x.id == m.id) {
                x.is_read = true;
            }
            // the counter of the folder goes down too, the next sync sets the real one
            if let Some((f, _)) = self.folder_state.selected().and_then(|i| self.folders.get_mut(i)) {
                f.unread = f.unread.saturating_sub(1);
            }
        }
    }

    /// Without a session (the demo) the body comes straight from the cache.
    fn body_from_cache(&mut self, id: &str) {
        let body = self
            .store
            .as_ref()
            .and_then(|s| s.lock().ok()?.body(id).ok().flatten());
        let Some(r) = self.reading.as_mut().filter(|r| r.id == id) else {
            return;
        };
        match body {
            Some(b) => r.fill(&b),
            None => r.text = Some("[this mail is not in the cache]".into()),
        }
    }

    pub fn on_msg(&mut self, msg: Msg) {
        let Some(active) = self.account().map(|a| a.id.clone()) else {
            return;
        };
        match msg {
            Msg::Session { account, state } if account == active => self.on_session(state),
            Msg::Synced { account, result } if account == active => {
                self.syncing = false;
                self.status = match result {
                    Ok(()) => format!("synced {}", chrono::Local::now().format("%H:%M")),
                    Err(e) => format!("sync failed: {}", text::one_line(&e)),
                };
                self.reload_folders();
                self.list_opened();
            }
            Msg::Listed { account } if account == active => self.reload_messages(),
            Msg::Body { account, id, result } if account == active => {
                let Some(r) = self.reading.as_mut().filter(|r| r.id == id) else {
                    return;
                };
                match result {
                    Ok(b) => {
                        if !b.to.is_empty() {
                            r.header.insert(1, ("To", text::one_line(&b.to.join(", "))));
                        }
                        r.fill(&b);
                    }
                    Err(e) => r.text = Some(format!("[this mail could not be loaded: {}]", text::one_line(&e))),
                }
            }
            Msg::Prepared { account, kind, result } if account == active => {
                self.prepared(kind, result)
            }
            Msg::Sent { account, result } if account == active => self.sent(result),
            Msg::Done { account, what, result } if account == active => self.done(what, result),
            Msg::Job { account, out } if account == active => self.on_job(out),
            Msg::Ai { generation, result } => self.ai_answered(generation, result),
            Msg::Via { account, app } if account == active => {
                self.via_app = app;
                self.status = if app {
                    "the session of the Kopermail app is used, both can run".into()
                } else {
                    "the Kopermail app closed, an own session starts".into()
                };
            }
            Msg::Probed { gateway, result } => {
                if let Some(s) = self.gateways.as_mut() {
                    s.tested.insert(gateway, result);
                }
            }
            // a answer for a account that was left already
            _ => {}
        }
    }

    fn on_session(&mut self, state: SessionState) {
        self.status = match &state {
            SessionState::NeedsSignIn if self.mail_server() => {
                "sign in again: Edit the account in the Kopermail app".into()
            }
            SessionState::NeedsSignIn => {
                "sign in first: in the Kopermail app, or with Open page on the gateway".into()
            }
            SessionState::Failed(e) => format!("session failed: {}", text::one_line(e)),
            SessionState::Ready { .. } => "signed in".into(),
            SessionState::Starting => "starting the session".into(),
            SessionState::OpeningSignIn => "opening the sign-in window".into(),
            SessionState::Idle => String::new(),
        };
        let first_ready = matches!(state, SessionState::Ready { .. }) && self.last_sync.is_none();
        self.session = state;
        if first_ready {
            self.sync();
        }
    }

    /// Called every turn of the loop: the sync every few minutes.
    pub fn tick(&mut self) {
        let due = self.last_sync.is_some_and(|t| t.elapsed() >= AUTO_SYNC);
        if due && matches!(self.session, SessionState::Ready { .. }) {
            self.sync();
        }
    }
}

/// Folders as a tree: the roots by the rank of the app (inbox first), then by name,
/// each followed by its children. A folder whose parent is missing counts as a root.
fn tree(all: Vec<Folder>, ranks: &HashMap<String, u32>) -> Vec<(Folder, usize)> {
    let ids: HashSet<String> = all.iter().map(|f| f.id.clone()).collect();
    let mut kids: HashMap<Option<String>, Vec<Folder>> = HashMap::new();
    for f in all {
        let parent = f.parent_id.clone().filter(|p| ids.contains(p) && *p != f.id);
        kids.entry(parent).or_default().push(f);
    }
    for list in kids.values_mut() {
        list.sort_by(|a, b| {
            let ra = ranks.get(&a.id).copied().unwrap_or(u32::MAX);
            let rb = ranks.get(&b.id).copied().unwrap_or(u32::MAX);
            ra.cmp(&rb).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk(&mut kids, None, 0, &mut out, &mut seen);
    out
}

fn walk(
    kids: &mut HashMap<Option<String>, Vec<Folder>>,
    parent: Option<String>,
    depth: usize,
    out: &mut Vec<(Folder, usize)>,
    seen: &mut HashSet<String>,
) {
    let Some(list) = kids.remove(&parent) else {
        return;
    };
    for f in list {
        if !seen.insert(f.id.clone()) {
            continue;
        }
        let id = f.id.clone();
        out.push((f, depth.min(MAX_DEPTH)));
        walk(kids, Some(id), depth + 1, out, seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.into(),
            name: name.into(),
            unread: 0,
            parent_id: parent.map(str::to_owned),
            total: 0,
        }
    }

    #[test]
    fn children_follow_their_parent_and_ranks_go_first() {
        let all = vec![
            folder("a", "Archive", None),
            folder("x", "Projects", Some("a")),
            folder("i", "Inbox", None),
            folder("o", "Orphan", Some("gone")),
        ];
        let ranks = HashMap::from([("i".to_owned(), 0)]);
        let t: Vec<(String, usize)> = tree(all, &ranks)
            .into_iter()
            .map(|(f, d)| (f.id, d))
            .collect();
        let want = [("i", 0), ("a", 0), ("x", 1), ("o", 0)];
        let want: Vec<(String, usize)> = want.iter().map(|(i, d)| ((*i).to_owned(), *d)).collect();
        assert_eq!(t, want);
    }

    #[test]
    fn a_folder_that_is_its_own_parent_is_a_root() {
        let t = tree(vec![folder("s", "Self", Some("s"))], &HashMap::new());
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].1, 0);
    }
}
