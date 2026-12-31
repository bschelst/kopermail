// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The attachments of a new mail: add, remove and the row that shows them.

use lang::tr;
use super::*;
use mail::{CopyKind, LocalFile, MailApi as _, UploadedAttachment};

/// The server entries to delete when the local file `gone` goes, `staying` are the
/// local files after it. Stand more entries for it (two forwarded mails that both
/// became Budget.eml) it is not always known which one is this file:
/// - one entry no staying file stands for: that one is it
/// - a local file for every entry: all go, the staying files go up again by there content
/// - else deleting would lose a forwarded mail we have not here, so none go. They show
///   as server files (see `hides_a_copy`), the user can remove the right one
fn to_remove(
    uploaded: &[UploadedAttachment],
    gone: &LocalFile,
    staying: &[LocalFile],
) -> Vec<UploadedAttachment> {
    let hits: Vec<&UploadedAttachment> = uploaded.iter().filter(|u| u.stands_for(gone)).collect();
    let alone: Vec<&UploadedAttachment> = hits
        .iter()
        .copied()
        .filter(|u| !staying.iter().any(|l| u.stands_for(l)))
        .collect();
    // how many entries have a staying file of there own: each goes up again for one
    let cover = mail::pairs(&hits, staying).iter().flatten().count();
    let pick = match alone.len() {
        0 if hits.len() <= cover + 1 => hits,
        1 => alone,
        _ => {
            tracing::warn!(
                "compose: removed file {:?} has {} server copies and {} local files, none deleted",
                gone.name,
                hits.len(),
                cover + 1
            );
            Vec::new()
        }
    };
    pick.into_iter().cloned().collect()
}

/// No entry of `gone` could be deleted, and this staying file stands for one of them:
/// in the list it would hide that one, the mail then goes out with a file you do not see.
/// Only a copy of a attached mail, the server has that one for sure. A own file stays in
/// the list, it can be not on the server yet and would be lost
fn hides_a_copy(uploaded: &[UploadedAttachment], gone: &LocalFile, stays: &LocalFile) -> bool {
    stays.kind == CopyKind::Item && uploaded.iter().any(|u| u.stands_for(gone) && u.stands_for(stays))
}

/// The file goes, but the user can not see it leave the draft: said once, its chip stays
fn stays_note(name: &str) -> String {
    tr!("{name} is on the server draft already and can't be taken off there. Copy the text into a new mail to send it without this file.", name = name)
}

/// What `Draft::taken_off` keeps of a removed local file: only a copy of a file of the
/// original, the server never puts a own file back
fn note_taken(list: &mut Vec<LocalFile>, gone: LocalFile) {
    if gone.kind != CopyKind::Own && !list.contains(&gone) {
        list.push(gone);
    }
}

impl ComposeView {
    /// which local files are a copy of a file of the original
    fn copies(&self) -> mail::ItemCopies<'_> {
        mail::ItemCopies::new(&self.item_copies, self.file_copies.as_deref())
    }

    /// a personal outlook.com account has no way to delete a file of a saved draft
    fn server_keeps_files(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| h.personal())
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

    /// Files on the server draft that are not one of our local files. Each local file hides
    /// one entry, a second one with the same name has its own chip
    pub(super) fn existing_attachments(&self) -> Vec<&UploadedAttachment> {
        let Some(r) = &self.dref else {
            return Vec::new();
        };
        let there: Vec<&UploadedAttachment> = r
            .uploaded
            .iter()
            .filter(|u| !r.is_going(u))
            // a link of this mail has its chip already
            .filter(|u| !(u.is_link() && self.links.iter().any(|l| l.name == u.name)))
            .collect();
        let own = mail::pairs(&there, &self.local_files());
        there.into_iter().zip(own).filter(|(_, own)| own.is_none()).map(|(u, _)| u).collect()
    }

    fn local_files(&self) -> Vec<LocalFile> {
        LocalFile::all(&self.attachments, self.copies())
    }

    fn remove_local(&mut self, i: usize) {
        if i >= self.attachments.len() {
            return;
        }
        let gone = LocalFile::of(&self.attachments.remove(i), self.copies());
        let staying = self.local_files();
        let keeps = self.server_keeps_files();
        // already uploaded by an autosave: remove it on the server too
        let Some(r) = self.dref.as_mut() else {
            note_taken(&mut self.taken_off, gone);
            return;
        };
        // what is on the remove list already does not count again
        let there: Vec<UploadedAttachment> =
            r.uploaded.iter().filter(|u| !r.is_going(u)).cloned().collect();
        if !there.iter().any(|u| u.stands_for(&gone)) {
            // not up yet. One with only the same name has its own chip, that one stays
            if !there.iter().any(|u| u.name == gone.name) {
                note_taken(&mut self.taken_off, gone);
            }
            return;
        }
        let picked = to_remove(&there, &gone, &staying);
        if picked.is_empty() {
            // the server has these already, so they are sent the same. Now the list shows
            // every copy that goes out
            let hides: Vec<bool> = staying.iter().map(|l| hides_a_copy(&there, &gone, l)).collect();
            let mut hides = hides.into_iter();
            self.attachments.retain(|_| !hides.next().unwrap_or(false));
            return;
        }
        if keeps || picked.iter().any(|u| u.id.is_empty()) {
            // it goes out with the mail, now with the chip of a file on the server
            self.error = Some(stays_note(&gone.name));
            return;
        }
        for u in picked {
            r.remove.push(u.id.clone());
            r.removed.push(u);
        }
        note_taken(&mut self.taken_off, gone);
    }

    fn remove_existing(&mut self, id: &str) {
        let keeps = self.server_keeps_files();
        let Some(r) = self.dref.as_mut() else {
            return;
        };
        let Some(gone) = r.uploaded.iter().find(|u| u.id == id).cloned() else {
            return;
        };
        if keeps || id.is_empty() {
            self.error = Some(stays_note(&gone.name));
            return;
        }
        // name and size kept, to find it back when the server gave it a other id
        r.uploaded.retain(|u| u.id != id);
        r.remove.push(id.to_owned());
        r.removed.push(gone.clone());
        if gone.hash.is_some() {
            return;
        }
        // a copy here that can be this file as well as a other one on the server: what it
        // shows is maybe what was just removed, so the other one gets its own chip
        let known: Vec<u64> = r.uploaded.iter().filter_map(|u| u.hash).collect();
        let hides: Vec<bool> = self
            .local_files()
            .iter()
            .map(|l| gone.stands_for(l) && !known.contains(&l.key))
            .collect();
        let mut hides = hides.into_iter();
        self.attachments.retain(|_| !hides.next().unwrap_or(false));
        let taken = LocalFile {
            name: gone.name,
            size: gone.size,
            key: 0,
            kind: CopyKind::File,
        };
        // one for each chip, two files can have the same name and size
        self.taken_off.push(taken);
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
                    .child(tr!("Drop to attach")),
            )
    }

    pub(super) fn files_row(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        // cards like in the reading pane: tile in the colour of the program, name, size.
        // A click opens the file, the x takes it out of the mail
        let card = |id: (&'static str, usize), name: &str, content_type: &str, note: String| {
            let tip = tr!("Open {name}", name = name);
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
                            .tooltip(tr!("Remove"))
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
                crate::att_cards::plain_card(("link-att", i), &l.name, "", tr!("Cloud file, sent as a link").into(), p)
                    .border_color(p.accent)
                    .child(
                        Button::new(("remove-link", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip(tr!("Remove"))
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
            .into_iter()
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
                            .tooltip(tr!("Remove"))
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

#[cfg(test)]
mod tests {
    use super::{hides_a_copy, note_taken, to_remove};
    use mail::{CopyKind, LocalFile, UploadedAttachment};

    fn up(id: &str, name: &str, size: u64, hash: Option<u64>) -> UploadedAttachment {
        UploadedAttachment { id: id.into(), name: name.into(), size, hash, link: Some(false) }
    }

    fn local(name: &str, size: u64, key: u64, item: bool) -> LocalFile {
        let kind = if item { CopyKind::Item } else { CopyKind::File };
        LocalFile { name: name.into(), size, key, kind }
    }

    fn ids(v: Vec<UploadedAttachment>) -> Vec<String> {
        v.into_iter().map(|u| u.id).collect()
    }

    #[test]
    fn two_forwarded_mails_with_one_name_both_go_when_both_are_here() {
        let got = [up("a", "Budget", 9000, None), up("b", "Budget", 7000, None)];
        // which server copy is this Budget.eml can not be told: both go, the
        // staying one goes up again
        let staying = [local("Budget.eml", 200, 2, true)];
        assert_eq!(ids(to_remove(&got, &local("Budget.eml", 300, 1, true), &staying)), ["a", "b"]);
    }

    #[test]
    fn a_forwarded_mail_without_a_local_file_is_never_deleted() {
        let got = [up("a", "Budget", 9000, None), up("b", "Budget", 7000, None)];
        // the second mail did not come in here: deleting it would lose it for good
        assert!(to_remove(&got, &local("Budget.eml", 300, 1, true), &[]).is_empty());
        // only one entry: that one is it
        assert_eq!(ids(to_remove(&got[..1], &local("Budget.eml", 300, 1, true), &[])), ["a"]);
    }

    #[test]
    fn three_copies_and_two_local_files_delete_nothing() {
        let got = [
            up("a", "Budget", 9000, None),
            up("b", "Budget", 7000, None),
            up("c", "Budget", 5000, None),
        ];
        // one staying file stands for all three by name, but goes up only once
        let staying = [local("Budget.eml", 200, 2, true)];
        let gone = local("Budget.eml", 300, 1, true);
        assert!(to_remove(&got, &gone, &staying).is_empty());
        // the staying one would hide all three, other files stay in the list
        assert!(hides_a_copy(&got, &gone, &staying[0]));
        assert!(!hides_a_copy(&got, &gone, &local("plan.pdf", 9, 3, false)));
        assert!(!hides_a_copy(&[], &gone, &staying[0]));
    }

    #[test]
    fn two_files_for_the_same_entry_do_not_cover_a_other_one() {
        let got = [
            up("a", "Budget", 200, None),
            up("b", "Budget", 9000, None),
            up("c", "Budget", 7000, None),
            up("d", "Budget", 5000, None),
        ];
        // three files stay, but the two own ones both only stand for a
        let staying = [
            local("Budget.eml", 300, 2, true),
            local("Budget", 200, 3, false),
            local("Budget", 200, 4, false),
        ];
        let gone = local("Budget.eml", 400, 1, true);
        assert!(to_remove(&got, &gone, &staying).is_empty());
        // only the copy leaves the list, of the own ones one is not on the server yet
        let hides: Vec<bool> = staying.iter().map(|l| hides_a_copy(&got, &gone, l)).collect();
        assert_eq!(hides, [true, false, false]);
        // three entries: every one has its own file, also when the copy came first
        assert_eq!(ids(to_remove(&got[..3], &gone, &staying)), ["a", "b", "c"]);
    }

    #[test]
    fn a_file_on_the_remove_list_is_not_shown_again() {
        let a = up("a", "plan.pdf", 9, Some(1));
        let r = mail::DraftRef { remove: vec!["a".into(), String::new()], ..Default::default() };
        assert!(r.is_going(&a));
        assert!(!r.is_going(&up("b", "plan.pdf", 9, Some(1))));
        // no id on the owa route: the file stays on the draft, so it is shown
        assert!(!r.is_going(&up("", "plan.pdf", 9, Some(1))));
    }

    #[test]
    fn a_file_that_went_up_from_here_removes_only_itself() {
        let got = [up("a", "plan.pdf", 9, Some(1)), up("b", "plan.pdf", 9, Some(2))];
        let staying = [local("plan.pdf", 9, 1, false)];
        assert_eq!(ids(to_remove(&got, &local("plan.pdf", 9, 2, false), &staying)), ["b"]);
    }

    #[test]
    fn only_a_copy_of_the_original_is_noted_as_taken_off() {
        let mut list = Vec::new();
        note_taken(&mut list, local("plan.pdf", 9, 1, false));
        note_taken(&mut list, local("plan.pdf", 9, 1, false));
        note_taken(&mut list, LocalFile { kind: CopyKind::Own, ..local("own.pdf", 9, 2, false) });
        assert_eq!(list, [local("plan.pdf", 9, 1, false)]);
    }
}
