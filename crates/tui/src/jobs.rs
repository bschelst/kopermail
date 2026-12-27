// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Work on the server for the newer parts (attachments, drafts, folders, calendar,
//! contacts, tasks): one way to run it in the background and one answer type. The
//! screen gets a [`Out`] back in `Msg::Job` and hands it to the part it belongs to.

use std::future::Future;
use std::path::PathBuf;

use mail::attachments::AttachmentInfo;
use mail::calendar::Event;
use mail::contacts::Contact;
use mail::todo::{Route, Task, TaskList};
use mail::{Draft, DraftRef};

use crate::app::App;
use crate::engine::{Api, Engine, Msg};

/// What came back, each tagged with what it is for.
pub enum Out {
    /// the files of mail `mail`
    Attachments { mail: String, result: Result<Vec<AttachmentInfo>, String> },
    /// a attachment on disk; `open`: show it with the app of the system too
    Saved { result: Result<PathBuf, String>, open: bool },
    /// a draft to go on with in the editor
    Draft { result: Result<Box<(Draft, DraftRef)>, String> },
    /// a delete or move: `new_id` is the id it got in its new folder, for undo
    Moved { what: &'static str, old_id: String, result: Result<Option<String>, String> },
    /// something done that only needs a word in the status line, and maybe a reload
    Done { what: String, result: Result<(), String>, reload: Reload },
    /// the whole description of an event that opens in the editor
    EventText { turn: u64, ev: Box<Event>, result: Result<String, String> },
    /// the events from `start` on
    Events { start: i64, all: bool, result: Result<Vec<Event>, String> },
    Contacts(Result<Vec<Contact>, String>),
    Lists(Result<(Vec<TaskList>, Route), String>),
    Tasks { list: String, result: Result<Vec<Task>, String> },
    /// the photo of `addr`, none when there is none
    Photo { addr: String, result: Result<Option<Vec<u8>>, String> },
    /// the teams presence of `addr`, none for a outsider
    Presence { addr: String, result: Result<Option<mail::presence::Presence>, String> },
}

/// What to fetch again after a `Done`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reload {
    Nothing,
    /// the folders changed: a sync brings them
    Sync,
    Calendar,
    Contacts,
    Tasks,
}

fn text(e: &anyhow::Error) -> String {
    format!("{e:#}")
}

/// anyhow to the text the screen shows
pub fn shown<T>(r: anyhow::Result<T>) -> Result<T, String> {
    r.map_err(|e| text(&e))
}

impl Engine {
    /// Runs `work` with the session in the background, its answer comes as `Msg::Job`.
    pub fn job<F, Fut>(&self, work: F)
    where
        F: FnOnce(Api) -> Fut + Send + 'static,
        Fut: Future<Output = Out> + Send + 'static,
    {
        let (api, tx, account) = self.handles();
        self.runtime().spawn(async move {
            let out = work(api).await;
            let _ = tx.send(Msg::Job { account, out });
        });
    }
}

impl App {
    /// The session for a job, or why there is none (the demo, or not signed in yet).
    pub fn engine_ready(&mut self) -> Option<&Engine> {
        if self.demo {
            return None;
        }
        if !matches!(self.session, outlook_core::SessionState::Ready { .. }) {
            self.status = "the session is not ready yet".into();
            return None;
        }
        self.engine.as_ref()
    }

    /// Starts `work` when the session is ready. False when it did not start.
    pub fn run<F, Fut>(&mut self, work: F) -> bool
    where
        F: FnOnce(Api) -> Fut + Send + 'static,
        Fut: Future<Output = Out> + Send + 'static,
    {
        match self.engine_ready() {
            Some(e) => {
                e.job(work);
                true
            }
            None => false,
        }
    }

    /// Hands an answer to the part it is for.
    pub fn on_job(&mut self, out: Out) {
        match out {
            Out::Attachments { mail, result } => self.got_attachments(&mail, result),
            Out::Saved { result, open } => self.saved(result, open),
            Out::Draft { result } => self.got_draft(result),
            Out::Moved { what, old_id, result } => self.moved(what, &old_id, result),
            Out::Done { what, result, reload } => self.job_done(&what, result, reload),
            Out::EventText { turn, ev, result } => self.got_event_text(turn, *ev, result),
            Out::Events { start, all, result } => self.got_events(start, all, result),
            Out::Contacts(result) => self.got_contacts(result),
            Out::Lists(result) => self.got_lists(result),
            Out::Tasks { list, result } => self.got_tasks(&list, result),
            Out::Photo { addr, result } => self.got_photo(addr, result),
            Out::Presence { addr, result } => self.got_presence(addr, result),
        }
    }

    fn job_done(&mut self, what: &str, result: Result<(), String>, reload: Reload) {
        match result {
            Ok(()) => {
                self.status = what.to_owned();
                match reload {
                    Reload::Nothing => {}
                    Reload::Sync => self.sync(),
                    Reload::Calendar => self.load_calendar(),
                    Reload::Contacts => self.load_contacts(),
                    Reload::Tasks => self.load_tasks(),
                }
            }
            Err(e) => self.status = format!("not {what}: {}", crate::text::one_line(&e)),
        }
    }
}
