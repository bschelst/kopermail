// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Folders on the server, from the folder pane: n a new folder under the selected one,
//! N one at the top, e rename, x delete (asks y). And the typed line these use, which
//! the task list uses too.

use crate::accounts::Feature;
use crate::app::{App, InputFor, Overlay, Then};
use crate::jobs::{Out, Reload, shown};

/// The folders every mailbox has: the server refuses to delete or rename them.
fn fixed(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "inbox", "drafts", "sent items", "deleted items", "junk email", "archive", "outbox",
        "conversation history", "postvak in", "concepten", "verzonden items", "verwijderde items",
        "ongewenste e-mail", "archief", "postvak uit",
    ];
    NAMES.contains(&name.trim().to_lowercase().as_str())
}

/// the longest folder name or task typed
pub const MAX_NAME: usize = 200;

impl App {
    fn ask_line(&mut self, purpose: InputFor, start: String, what: &str) {
        self.status = format!("{what}, enter keeps it, esc stops");
        self.overlay = Some(Overlay::Input { purpose, text: start });
    }

    fn selected_folder(&self) -> Option<outlook_core::Folder> {
        self.folder_state.selected().and_then(|i| self.folders.get(i)).map(|(f, _)| f.clone())
    }

    /// n (under the selected folder) or N (at the top)
    pub fn new_folder(&mut self, top: bool) {
        if !self.allowed(Feature::NewFolder) {
            return;
        }
        let parent = if top { None } else { self.selected_folder().map(|f| f.id) };
        self.ask_line(InputFor::NewFolder(parent), String::new(), "name of the new folder");
    }

    pub fn rename_folder(&mut self) {
        if !self.allowed(Feature::EditFolders) {
            return;
        }
        let Some(f) = self.selected_folder() else { return };
        if fixed(&f.name) {
            self.status = format!("{} is a folder of the server, it keeps its name", f.name);
            return;
        }
        self.ask_line(InputFor::RenameFolder(f.id), f.name, "new name");
    }

    pub fn ask_delete_folder(&mut self) {
        if !self.allowed(Feature::EditFolders) {
            return;
        }
        let Some(f) = self.selected_folder() else { return };
        if fixed(&f.name) {
            self.status = format!("{} is a folder of the server, it cannot go", f.name);
            return;
        }
        let question = format!("Delete the folder \"{}\" with all its mail?", crate::text::one_line(&f.name));
        self.overlay = Some(Overlay::Ask { question, then: Then::DeleteFolder { id: f.id, name: f.name } });
    }

    /// Enter on the typed line.
    pub fn input_done(&mut self, purpose: InputFor, text: &str) {
        let name: String = text.trim().chars().take(MAX_NAME).collect();
        if name.is_empty() {
            self.status = "nothing typed".into();
            return;
        }
        match purpose {
            InputFor::NewTask => return self.add_task(name),
            InputFor::NewList => return self.add_list(name),
            InputFor::AiQuestion => return self.ai_run(crate::assist::Task::Ask, name),
            InputFor::NewFolder(_) | InputFor::RenameFolder(_) => {}
        }
        let Some(e) = self.engine_ready() else {
            if self.demo {
                self.status = "demo: folders are not on a server".into();
            }
            return;
        };
        // only the two folder tasks get here, an other one does nothing instead of a panic
        let folder_task = match purpose {
            InputFor::NewFolder(parent) => Ok(parent),
            InputFor::RenameFolder(id) => Err(id),
            _ => return,
        };
        e.job(move |api| async move {
            let (what, result) = match folder_task {
                Ok(parent) => (
                    format!("folder {name} made"),
                    mail::folders::create_folder(&api, parent.as_deref(), &name).await.map(|_| ()),
                ),
                Err(id) => {
                    (format!("renamed to {name}"), mail::folders::rename_folder(&api, &id, &name).await)
                }
            };
            Out::Done { what, result: shown(result), reload: Reload::Sync }
        });
    }

    /// y on a `Overlay::Ask`.
    pub fn delete_confirmed(&mut self, then: Then) {
        match then {
            Then::DeleteFolder { id, name } => {
                let Some(e) = self.engine_ready() else { return };
                e.job(move |api| async move {
                    let result = shown(mail::folders::delete_folder(&api, &id).await);
                    Out::Done { what: format!("folder {name} deleted"), result, reload: Reload::Sync }
                });
            }
            Then::DeleteEvent(id) => self.delete_event(id),
            Then::DeleteContact(id) => self.delete_contact(id),
            Then::DeleteTask { list, id } => self.delete_task(list, id),
            Then::SendToAi(task) => self.ai_consented(task),
            Then::DropForm => {
                self.form = None;
                self.draft = None;
                self.status = "mail dropped".into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_folders_of_the_server_stay() {
        assert!(super::fixed("Inbox"));
        assert!(super::fixed("Verwijderde items"));
        assert!(!super::fixed("Projects"));
    }
}
