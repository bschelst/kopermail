// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Drag and drop: mails onto a folder move them there, a folder onto another folder
//! moves it under that one. Like outlook.

use lang::tr;
use std::rc::Rc;

use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};

use crate::state::Shell;

/// mails being dragged, the ids are the picked ones or the one under the mouse
#[derive(Clone)]
pub struct DraggedMails {
    /// shared by all rows of one frame, a clone is cheap
    pub ids: Rc<[String]>,
    pub label: String,
}

#[derive(Clone)]
pub struct DraggedFolder {
    pub id: String,
    pub name: String,
}

/// The small label that follows the mouse.
pub struct DragLabel(pub String);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        div()
            .px_3()
            .py_1()
            .bg(p.accent)
            .text_color(p.on_accent)
            .text_sm()
            .rounded_md()
            .shadow_md()
            .max_w(px(320.))
            .truncate()
            .child(self.0.clone())
    }
}

impl Shell {
    /// The picked mails when the dragged one is among them, else only that one.
    /// The list makes the picked ones once per frame (`drag_cache`), every row shares it.
    pub fn drag_ids(&self, id: &str) -> Rc<[String]> {
        if self.selection.len() > 1 && self.selection.contains(id) {
            if let Some(all) = self.drag_cache.borrow().as_ref()
                && all.len() == self.selection.len()
            {
                return all.clone();
            }
            self.selection.iter().cloned().collect()
        } else {
            Rc::from([id.to_owned()])
        }
    }

    pub fn drop_mails(&mut self, mails: &DraggedMails, folder: String, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        if self.selected_folder.as_deref() == Some(folder.as_str()) {
            return;
        }
        let target = mail::MoveTarget::Folder(folder);
        if !self.fits_folder(&mails.ids, &target) {
            cx.notify();
            return;
        }
        if mails.ids.len() > 1 {
            // the picked mails are what the bulk move works on
            self.selection = mails.ids.iter().cloned().collect();
            self.move_targets(target, cx);
        } else if let Some(id) = mails.ids.first() {
            self.selection.clear();
            self.selected_message = Some(id.clone());
            self.move_selected(target, cx);
        }
    }

    pub fn drop_folder(&mut self, dragged: &DraggedFolder, onto: String, cx: &mut Context<Self>) {
        if dragged.id == onto || self.folder_is_below(&onto, &dragged.id) {
            self.notice = Some(tr!("A folder can not go into itself").into());
            cx.notify();
            return;
        }
        let name = dragged.name.clone();
        let target = self
            .folders
            .iter()
            .find(|f| f.id == onto)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let id = dragged.id.clone();
        self.ask(
            tr!("Move \"{name}\"?", name = name),
            tr!("The folder and everything in it go under \"{target}\".", target = target),
            tr!("Move"),
            false,
            move |s, cx| {
                s.server(
                    tr!("Moving the folder"),
                    move |h| async move { mail::folders::move_folder(&h, &id, &onto).await },
                    |shell, _, cx| {
                        shell.notice = Some(tr!("Folder moved").into());
                        shell.start_sync(std::time::Duration::ZERO, cx);
                    },
                    cx,
                );
            },
            cx,
        );
    }

    /// Is `folder` somewhere below `ancestor` in the tree?
    fn folder_is_below(&self, folder: &str, ancestor: &str) -> bool {
        let mut cur = folder.to_owned();
        // the depth is bounded by the folder count, a broken loop in the cache can not hang
        for _ in 0..self.folders.len() {
            let Some(parent) = self
                .folders
                .iter()
                .find(|f| f.id == cur)
                .and_then(|f| f.parent_id.clone())
            else {
                return false;
            };
            if parent == ancestor {
                return true;
            }
            cur = parent;
        }
        false
    }
}
