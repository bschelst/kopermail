// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Make, rename and delete a folder.

use lang::tr;
use super::*;

impl Shell {
    /// The arrow of a folder in the tree: open or closed, kept for the next start.
    pub(super) fn toggle_folder_open(&mut self, id: &str, cx: &mut Context<Self>) {
        self.update_settings(
            |s| {
                if !s.mail.open_folders.remove(id) {
                    s.mail.open_folders.insert(id.to_owned());
                }
            },
            cx,
        );
        cx.notify();
    }

    pub fn begin_folder_edit(
        &mut self,
        target: FolderEditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.needs_account(tr!("New folder"), cx) {
            return;
        }
        // the box for a new folder stands under its parent, so that one must be open
        if let FolderEditTarget::New { parent: Some(id) } = &target
            && !self.settings.mail.open_folders.contains(id)
        {
            self.toggle_folder_open(id, cx);
        }
        let value = match &target {
            FolderEditTarget::Rename { id } => self
                .real_folder_name(&self.active_id, id)
                .map(str::to_owned)
                .or_else(|| {
                    self.folders
                        .iter()
                        .find(|f| &f.id == id)
                        .map(|f| f.name.clone())
                })
                .unwrap_or_default(),
            FolderEditTarget::New { .. } => String::new(),
        };
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(tr!("Folder name, Enter to save"));
            s.set_value(value, window, cx);
            s
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.commit_folder_edit(cx);
            }
        });
        // the subscription lives as long as the edit, stored with the rest
        self.folder_edit_sub = Some(sub);
        self.folder_edit = Some(FolderEdit { target, input });
        cx.notify();
    }

    pub fn cancel_folder_edit(&mut self, cx: &mut Context<Self>) {
        self.folder_edit = None;
        self.folder_edit_sub = None;
        cx.notify();
    }

    pub fn commit_folder_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.folder_edit.take() else {
            return;
        };
        self.folder_edit_sub = None;
        let name = edit.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Demo mode: folders are not changed").into());
            cx.notify();
            return;
        }
        match edit.target {
            FolderEditTarget::New { parent } => {
                self.server(
                    tr!("Making the folder"),
                    move |h| async move {
                        mail::folders::create_folder(&h, parent.as_deref(), &name).await
                    },
                    |shell, _, cx| {
                        shell.notice = Some(tr!("Folder made").into());
                        shell.start_sync(std::time::Duration::ZERO, cx);
                    },
                    cx,
                )
            }
            FolderEditTarget::Rename { id } => {
                let local = (id.clone(), name.clone());
                self.server(
                    tr!("Renaming the folder"),
                    move |h| async move { mail::folders::rename_folder(&h, &id, &name).await },
                    move |shell, _, _| {
                        if let Ok(mut s) = shell.store.lock() {
                            let _ = s.rename_folder(&local.0, &local.1);
                        }
                        shell.reload_from_store();
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn delete_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let name = self
            .folders
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.ask(
            tr!("Delete the folder \"{name}\"?", name = name),
            tr!("The folder and its mail go to Deleted Items."),
            tr!("Delete"),
            true,
            move |s, cx| s.delete_folder_now(id, cx),
            cx,
        );
    }

    fn delete_folder_now(&mut self, id: String, cx: &mut Context<Self>) {
        self.server(
            tr!("Deleting the folder"),
            move |h| async move { mail::folders::delete_folder(&h, &id).await },
            |shell, _, cx| {
                shell.notice = Some(tr!("Folder moved to Deleted Items").into());
                shell.start_sync(std::time::Duration::ZERO, cx);
            },
            cx,
        );
    }
}
