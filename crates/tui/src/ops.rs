// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What can be done with mails besides writing: delete, archive, junk, move, read/unread
//! and the flag, on the marked mails (space) or else the one the user is on. The screen
//! and the cache change at once, the server in the background (engine::act). When the
//! server says no, the status shows it and a sync puts it back.

use mail::MoveTarget;
use outlook_core::MessageSummary;

use crate::app::{App, Overlay};
use crate::engine::Op;
use crate::text;

impl App {
    /// The mails the keys work on: the marked ones, else the current one.
    pub(crate) fn targets(&mut self) -> Vec<MessageSummary> {
        let marked: Vec<MessageSummary> =
            self.messages.iter().filter(|m| self.marked.contains(&m.id)).cloned().collect();
        if !marked.is_empty() {
            return marked;
        }
        match self.current_mail() {
            Some(m) => vec![m],
            None => {
                self.status = "select a mail first".into();
                Vec::new()
            }
        }
    }

    /// space: mark the mail and go to the next one
    pub fn toggle_mark(&mut self) {
        let Some(i) = self.msg_state.selected() else { return };
        let Some(id) = self.messages.get(i).map(|m| m.id.clone()) else { return };
        if !self.marked.remove(&id) {
            self.marked.insert(id);
        }
        if i + 1 < self.messages.len() {
            self.msg_state.select(Some(i + 1));
        }
        self.status = match self.marked.len() {
            0 => String::new(),
            n => format!("{n} marked, the keys work on all of them (esc unmarks)"),
        };
    }

    /// d: to Deleted Items. In Deleted Items itself it asks to delete for good.
    pub fn delete(&mut self) {
        let list = self.targets();
        if list.is_empty() {
            return;
        }
        if self.in_folder(&["deleteditems"], &["deleted items", "verwijderde items", "trash", "prullenbak"]) {
            return self.ask_forever(list);
        }
        self.gone(list, &Op::Delete { forever: false });
    }

    /// D: for good, after y.
    pub fn delete_forever(&mut self) {
        let list = self.targets();
        if !list.is_empty() {
            self.ask_forever(list);
        }
    }

    fn ask_forever(&mut self, list: Vec<MessageSummary>) {
        self.status = "y deletes for good, any other key keeps".into();
        let subject = match list.as_slice() {
            [one] => one.subject.clone(),
            many => format!("{} mails", many.len()),
        };
        let ids = list.into_iter().map(|m| m.id).collect();
        self.overlay = Some(Overlay::Forever { ids, subject });
    }

    /// y on the question of `ask_forever`.
    pub fn forever_confirmed(&mut self, ids: &[String]) {
        let list: Vec<MessageSummary> =
            self.messages.iter().filter(|m| ids.contains(&m.id)).cloned().collect();
        self.gone(list, &Op::Delete { forever: true });
    }

    pub fn archive(&mut self) {
        let list = self.targets();
        self.gone(list, &Op::Move(MoveTarget::Archive));
    }

    /// J: to Junk Email
    pub fn junk(&mut self) {
        let list = self.targets();
        self.gone(list, &Op::Move(MoveTarget::Junk));
    }

    /// v: the folder list to pick from, enter moves.
    pub fn ask_move(&mut self) {
        if self.targets().is_empty() {
            return;
        }
        let mut state = ratatui::widgets::ListState::default();
        state.select((!self.folders.is_empty()).then_some(0));
        self.status = "pick the folder, enter moves, esc stops".into();
        self.overlay = Some(Overlay::Move { state });
    }

    /// Enter in the folder list of `ask_move`.
    pub fn move_to_folder(&mut self, index: usize) {
        let Some((folder, _)) = self.folders.get(index).cloned() else { return };
        let list: Vec<MessageSummary> =
            self.targets().into_iter().filter(|m| m.folder_id != folder.id).collect();
        if list.is_empty() {
            self.status = "it is in that folder already".into();
            return;
        }
        self.gone(list, &Op::Move(MoveTarget::Folder(folder.id)));
    }

    /// u: read becomes unread and the other way, for all by the first one.
    pub fn toggle_read(&mut self) {
        let list = self.targets();
        let Some(first) = list.first() else { return };
        let read = !first.is_read;
        for m in list.iter().filter(|m| m.is_read != read) {
            if let Some(s) = &self.store
                && let Ok(mut s) = s.lock()
                && let Err(e) = s.set_read(&m.id, read)
            {
                tracing::warn!("read mark not cached: {e:#}");
            }
            if let Some(x) = self.messages.iter_mut().find(|x| x.id == m.id) {
                x.is_read = read;
            }
            self.count_unread(&m.folder_id, if read { -1 } else { 1 });
            self.server(&m.id, Op::Read(read));
        }
        self.marked.clear();
    }

    /// *: flag on or off, for all by the first one.
    pub fn toggle_flag(&mut self) {
        let list = self.targets();
        let Some(first) = list.first() else { return };
        let on = !first.flagged;
        for m in list.iter().filter(|m| m.flagged != on) {
            if let Some(s) = &self.store
                && let Ok(mut s) = s.lock()
                && let Err(e) = s.set_flagged(&m.id, on)
            {
                tracing::warn!("flag not cached: {e:#}");
            }
            if let Some(x) = self.messages.iter_mut().find(|x| x.id == m.id) {
                x.flagged = on;
            }
            self.server(&m.id, Op::Flag(on));
        }
        self.marked.clear();
    }

    /// The mails leave this list (delete, archive, junk, move): off the screen and out of
    /// the cache, the next one gets selected, then the server.
    pub(crate) fn gone(&mut self, list: Vec<MessageSummary>, op: &Op) {
        if list.is_empty() {
            return;
        }
        let first = self.messages.iter().position(|x| list.iter().any(|m| m.id == x.id));
        for m in &list {
            if let Some(s) = &self.store
                && let Ok(mut s) = s.lock()
                && let Err(e) = s.remove_message(&m.id)
            {
                tracing::warn!("mail not out of the cache: {e:#}");
            }
            if !m.is_read {
                self.count_unread(&m.folder_id, -1);
            }
            self.messages.retain(|x| x.id != m.id);
            self.marked.remove(&m.id);
            if self.reading.as_ref().is_some_and(|r| r.id == m.id) {
                self.reading = None;
                self.focus = crate::app::Focus::Messages;
            }
            // where it was, for z; forever has no way back
            if !matches!(op, Op::Delete { forever: true }) {
                self.undo_wait.insert(m.id.clone(), m.folder_id.clone());
            }
            self.server(&m.id, op.clone());
        }
        let next = first.unwrap_or(0).min(self.messages.len().saturating_sub(1));
        self.msg_state.select((!self.messages.is_empty()).then_some(next));
        if list.len() > 1 {
            self.status = if self.engine.is_some() {
                format!("{} mails {}…", list.len(), op.name())
            } else {
                format!("demo: {} mails {}, only here", list.len(), op.name())
            };
        }
    }

    fn server(&mut self, id: &str, op: Op) {
        let what = op.name();
        match &self.engine {
            Some(e) => {
                e.act(id.to_owned(), op);
                self.status = format!("{what}…");
            }
            None => {
                self.undo_wait.remove(id);
                self.status = format!("demo: {what}, only here");
            }
        }
    }

    /// The answer of the server on a read or flag change.
    pub fn done(&mut self, what: &str, result: Result<(), String>) {
        self.status = match result {
            Ok(()) => what.to_owned(),
            Err(e) => {
                // the cache is ahead of the server now: get how it really is
                self.sync();
                format!("not {what}: {}", text::one_line(&e))
            }
        };
    }

    pub(crate) fn count_unread(&mut self, folder: &str, delta: i32) {
        if let Some((f, _)) = self.folders.iter_mut().find(|(f, _)| f.id == folder) {
            f.unread = f.unread.saturating_add_signed(delta);
        }
    }

    /// The selected folder is one of the well known: by id, or by its name in english
    /// or dutch.
    pub(crate) fn in_folder(&self, ids: &[&str], names: &[&str]) -> bool {
        let Some((f, _)) = self.folder_state.selected().and_then(|i| self.folders.get(i)) else {
            return false;
        };
        let name = f.name.to_lowercase();
        ids.iter().any(|i| f.id.eq_ignore_ascii_case(i)) || names.contains(&name.as_str())
    }
}
