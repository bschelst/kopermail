// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The attachments of a new mail: add, remove and the row that shows them.

use super::*;

impl ComposeView {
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
        let local: Vec<(String, u64)> = self
            .attachments
            .iter()
            .map(|a| (a.name.clone(), a.bytes.len() as u64))
            .collect();
        self.dref
            .iter()
            .flat_map(|r| r.uploaded.iter())
            .filter(move |u| !local.iter().any(|(n, s)| n == &u.name && *s == u.size))
    }

    fn remove_local(&mut self, i: usize) {
        if i >= self.attachments.len() {
            return;
        }
        let a = self.attachments.remove(i);
        // already uploaded by an autosave: remove it on the server too
        if let Some(r) = self.dref.as_mut()
            && let Some(u) = r
                .uploaded
                .iter()
                .find(|u| u.name == a.name && u.size == a.bytes.len() as u64)
        {
            let id = u.id.clone();
            r.remove.push(id);
        }
    }

    fn remove_existing(&mut self, id: &str) {
        if let Some(r) = self.dref.as_mut() {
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
        let hover = p.selected;
        // a click opens the file. A long name is cut, two of them fit on a row then
        let chip = |id: (&'static str, usize), label: String| {
            h_flex()
                .id(id)
                .max_w(crate::theme::spx(FILE_CHIP_W))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .tooltip({
                    let tip = format!("Open {label}");
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .gap_1()
                .px_2()
                .py_0p5()
                .border_1()
                .border_color(p.border)
                .text_sm()
                .child(div().flex_none().child(IconName::Paperclip))
                .child(div().min_w_0().truncate().child(label))
        };
        let mut files = h_flex().gap_2().flex_wrap();
        // a picture in the text has no chip, like outlook: it is there in the text, and
        // deleting it there takes it out of the mail too
        for (i, a) in self
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, a)| a.inline_id.is_none())
        {
            files = files.child(
                chip(
                    ("open-att", i),
                    format!("{} ({})", a.name, uploads::size_label(a.bytes.len() as u64)),
                )
                .relative()
                .on_click(cx.listener(move |v, _, window, cx| v.open_local(i, window, cx)))
                .children(uploads::server_bar(&a.name, a.bytes.len() as u64, p))
                .child(
                    Button::new(("remove-att", i))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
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
                h_flex()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .border_1()
                    .border_color(p.accent)
                    .text_sm()
                    .child(IconName::Link)
                    .child(format!("{} (link)", l.name))
                    .child(
                        Button::new(("remove-link", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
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
                chip(("open-existing", i), format!("{name} ({} KB)", size.div_ceil(1024)))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.open_on_server(open.clone(), window, cx);
                    }))
                    .child(
                    Button::new(("remove-existing", i))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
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
