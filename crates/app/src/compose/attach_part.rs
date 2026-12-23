// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The attachments of a new mail: add, remove and the row that shows them.

use super::*;

/// `u` on the server is this local file, see `UploadedAttachment::stands_for`
fn is_upload_of(u: &mail::UploadedAttachment, name: &str, size: u64, key: u64, item_copy: bool) -> bool {
    u.stands_for(name, size, key, item_copy)
}

impl ComposeView {
    /// the local file with `key` is the copy made of a attached item of the original
    fn is_item_copy(&self, key: u64) -> bool {
        self.items_by_name || self.item_copies.contains(&key)
    }

    pub(super) fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |v, cx| v.add_files(paths, cx));
        })
        .detach();
    }

    /// Files from the picker or dropped from the file manager, read off the ui thread
    /// with the same size checks.
    pub(super) fn add_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        // a chip at once, read off the ui thread with a bar, see uploads.rs
        self.start_uploads(paths, cx);
    }

    /// Files made somewhere else (dragged mails as .eml), same checks as picked ones.
    pub(crate) fn attach_paths(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.add_files(paths, cx);
    }

    /// Mails dragged on this mail: the shell gets them and gives them back as files.
    pub(crate) fn drop_mails(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let me = cx.entity().downgrade();
        let ids = ids.to_vec();
        // later, never inside a update of this view (the shell may read it)
        cx.defer(move |cx| shell.update(cx, |s, cx| s.attach_mails(&ids, me, cx)));
    }

    /// Files on the server draft that are not one of our local files.
    pub(super) fn existing_attachments(&self) -> impl Iterator<Item = &mail::UploadedAttachment> {
        let local: Vec<(String, u64, u64, bool)> = self
            .attachments
            .iter()
            .map(|a| {
                let key = a.content_key();
                (a.name.clone(), a.bytes.len() as u64, key, self.is_item_copy(key))
            })
            .collect();
        self.dref
            .iter()
            .flat_map(|r| r.uploaded.iter())
            .filter(move |u| !local.iter().any(|(n, s, k, item)| is_upload_of(u, n, *s, *k, *item)))
    }

    fn remove_local(&mut self, i: usize) {
        if i >= self.attachments.len() {
            return;
        }
        let a = self.attachments.remove(i);
        let key = a.content_key();
        let item = self.is_item_copy(key);
        // already uploaded by an autosave: remove it on the server too
        if let Some(r) = self.dref.as_mut()
            && let Some(u) = r
                .uploaded
                .iter()
                .find(|u| is_upload_of(u, &a.name, a.bytes.len() as u64, key, item))
        {
            let gone = u.clone();
            r.remove.push(gone.id.clone());
            r.removed.push(gone);
        }
    }

    fn remove_existing(&mut self, id: &str) {
        if let Some(r) = self.dref.as_mut() {
            // name and size kept, to find it back when the server gave it a other id
            if let Some(gone) = r.uploaded.iter().find(|u| u.id == id).cloned() {
                r.removed.push(gone);
            }
            r.uploaded.retain(|u| u.id != id);
            r.remove.push(id.to_owned());
        }
    }

    /// Over the whole mail while files are dragged on it: the colour under the fields was
    /// hidden by them, you could not see that you can drop here.
    pub(super) fn drop_hint(p: &theme::Palette) -> gpui::Div {
        div()
            .absolute()
            .inset_0()
            .p_4()
            .invisible()
            .group_drag_over::<gpui::ExternalPaths>(DROP_GROUP, |s| s.visible())
            .group_drag_over::<crate::views::drag::DraggedMails>(DROP_GROUP, |s| s.visible())
            .child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded_lg()
                    .border_2()
                    .border_dashed()
                    .border_color(p.accent)
                    .bg(p.surface.opacity(0.9))
                    .text_color(p.accent)
                    .text_lg()
                    .child(IconName::Paperclip)
                    .child("Drop to attach"),
            )
    }

    pub(super) fn files_row(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        // cards like in the reading pane: tile in the colour of the program, name, size.
        // A click opens the file, the x takes it out of the mail
        let card = |id: (&'static str, usize), name: &str, content_type: &str, note: String| {
            let tip = format!("Open {name}");
            crate::att_cards::plain_card(id, name, content_type, note, p)
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
        };
        let mut files = h_flex().gap_2().flex_wrap();
        // a picture in the text has no card, like outlook: it is there in the text, and
        // deleting it there takes it out of the mail too
        for (i, a) in self
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, a)| a.inline_id.is_none())
        {
            let size = a.bytes.len() as u64;
            files = files.child(
                card(("open-att", i), &a.name, &a.content_type, uploads::size_label(size))
                    .relative()
                    .on_click(cx.listener(move |v, _, window, cx| v.open_local(i, window, cx)))
                    .children(uploads::server_bar(&a.name, size, p))
                    .child(
                        Button::new(("remove-att", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip("Remove")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.remove_local(i);
                                cx.notify();
                            })),
                    ),
            );
        }
        for (i, l) in self.links.iter().enumerate() {
            files = files.child(
                crate::att_cards::plain_card(("link-att", i), &l.name, "", "Cloud file, sent as a link".into(), p)
                    .border_color(p.accent)
                    .child(
                        Button::new(("remove-link", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip("Remove")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if i < v.links.len() {
                                    v.links.remove(i);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let existing: Vec<(String, String, u64)> = self
            .existing_attachments()
            .map(|u| (u.id.clone(), u.name.clone(), u.size))
            .collect();
        for (i, (id, name, size)) in existing.into_iter().enumerate() {
            let open = id.clone();
            files = files.child(
                card(("open-existing", i), &name, "", uploads::size_label(size.max(1)))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.open_on_server(open.clone(), window, cx);
                    }))
                    .child(
                        Button::new(("remove-existing", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip("Remove")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.remove_existing(&id);
                                cx.notify();
                            })),
                    ),
            );
        }
        files.children(self.upload_chips(p, cx))
    }
}
