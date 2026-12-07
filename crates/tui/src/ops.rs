// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What can be done with one mail besides writing: delete, archive, move, read/unread
//! and the flag. The screen and the cache change at once, the server in the background
//! (engine::act). When the server says no, the status shows it and a sync puts it back.

use mail::MoveTarget;
use outlook_core::MessageSummary;

use crate::app::{App, Overlay};
use crate::engine::Op;
use crate::text;

impl App {
    /// The mail the keys work on, with a message when there is none.
    fn target(&mut self) -> Option<MessageSummary> {
        let m = self.current_mail();
        if m.is_none() {
            self.status = "select a mail first".into();
        }
        m
    }

    /// d: to Deleted Items. In Deleted Items itself it asks to delete for good.
    pub fn delete(&mut self) {
        let Some(m) = self.target() else { return };
        if self.in_deleted_items() {
            return self.ask_forever(m);
        }
        self.gone(&m, Op::Delete { forever: false });
    }

    /// D: for good, after y.
    pub fn delete_forever(&mut self) {
        if let Some(m) = self.target() {
            self.ask_forever(m);
        }
    }

    fn ask_forever(&mut self, m: MessageSummary) {
        self.status = "y deletes it for good, any other key keeps it".into();
        self.overlay = Some(Overlay::Forever { id: m.id, subject: m.subject });
    }

    /// y on the question of `ask_forever`.
    pub fn forever_confirmed(&mut self, id: &str) {
        if let Some(m) = self.messages.iter().find(|m| m.id == id).cloned() {
            self.gone(&m, Op::Delete { forever: true });
        }
    }

    pub fn archive(&mut self) {
        if let Some(m) = self.target() {
            self.gone(&m, Op::Move(MoveTarget::Archive));
        }
    }

    /// v: the folder list to pick from, enter moves.
    pub fn ask_move(&mut self) {
        if self.target().is_none() {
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
        let Some(m) = self.target() else { return };
        if folder.id == m.folder_id {
            self.status = "it is in that folder already".into();
            return;
        }
        self.gone(&m, Op::Move(MoveTarget::Folder(folder.id)));
        self.status = format!("moved to {}", text::one_line(&folder.name));
    }

    /// u: read becomes unread and the other way.
    pub fn toggle_read(&mut self) {
        let Some(m) = self.target() else { return };
        let read = !m.is_read;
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

    /// *: flag on or off.
    pub fn toggle_flag(&mut self) {
        let Some(m) = self.target() else { return };
        let on = !m.flagged;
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

    /// The mail leaves this list (delete, archive, move): off the screen and out of the
    /// cache, the next one gets selected, then the server.
    fn gone(&mut self, m: &MessageSummary, op: Op) {
        if let Some(s) = &self.store
            && let Ok(mut s) = s.lock()
            && let Err(e) = s.remove_message(&m.id)
        {
            tracing::warn!("mail not out of the cache: {e:#}");
        }
        if !m.is_read {
            self.count_unread(&m.folder_id, -1);
        }
        if let Some(i) = self.messages.iter().position(|x| x.id == m.id) {
            self.messages.remove(i);
            let next = i.min(self.messages.len().saturating_sub(1));
            self.msg_state.select((!self.messages.is_empty()).then_some(next));
        }
        if self.reading.as_ref().is_some_and(|r| r.id == m.id) {
            self.reading = None;
            self.focus = crate::app::Focus::Messages;
        }
        self.server(&m.id, op);
    }

    fn server(&mut self, id: &str, op: Op) {
        let what = op.name();
        match &self.engine {
            Some(e) => {
                e.act(id.to_owned(), op);
                self.status = format!("{what}…");
            }
            None => self.status = format!("demo: {what}, only here"),
        }
    }

    /// The answer of the server on `server`.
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

    fn count_unread(&mut self, folder: &str, delta: i32) {
        if let Some((f, _)) = self.folders.iter_mut().find(|(f, _)| f.id == folder) {
            f.unread = f.unread.saturating_add_signed(delta);
        }
    }

    /// The selected folder is Deleted Items: by its well known name, in english or dutch.
    fn in_deleted_items(&self) -> bool {
        let Some((f, _)) = self.folder_state.selected().and_then(|i| self.folders.get(i)) else {
            return false;
        };
        let name = f.name.to_lowercase();
        f.id.eq_ignore_ascii_case("deleteditems")
            || ["deleted items", "verwijderde items", "trash", "prullenbak"].contains(&name.as_str())
    }
}
