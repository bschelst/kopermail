// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The attachments of a new mail: add, remove and the row that shows them.

use super::*;

/// `u` on the server is this local file, see `UploadedAttachment::stands_for`
fn is_upload_of(u: &mail::UploadedAttachment, name: &str, size: u64, key: u64, item_copy: bool) -> bool {
    u.stands_for(name, size, key, item_copy)
}

/// A local file as the server entries are matched: name, size, content key and if it
/// is a copy made of a attached item.
type Local = (String, u64, u64, bool);

fn stands_for_local(u: &mail::UploadedAttachment, (n, s, k, item): &Local) -> bool {
    is_upload_of(u, n, *s, *k, *item)
}

/// The server entries to delete when the local file `gone` goes, `staying` are the
/// local files after it. Stand more entries for it (two forwarded mails that both
/// became Budget.eml) it is not always known which one is this file:
/// - one entry no staying file stands for: that one is it
/// - a local file for every entry: all go, the staying files go up again by there content
/// - else deleting would lose a forwarded mail we have not here, so none go. They show
///   as server files (see `hides_a_copy`), the user can remove the right one
fn to_remove(
    uploaded: &[mail::UploadedAttachment],
    gone: &Local,
    staying: &[Local],
) -> Vec<mail::UploadedAttachment> {
    let hits: Vec<&mail::UploadedAttachment> = uploaded.iter().filter(|u| stands_for_local(u, gone)).collect();
    let alone: Vec<&mail::UploadedAttachment> = hits
        .iter()
        .copied()
        .filter(|u| !staying.iter().any(|l| stands_for_local(u, l)))
        .collect();
    // how many entries have a staying file of there own: each goes up again for one
    let cover = own_files(&hits, staying);
    let pick = match alone.len() {
        0 if hits.len() <= cover + 1 => hits,
        1 => alone,
        _ => {
            tracing::warn!(
                "compose: removed file {:?} has {} server copies and {} local files, none deleted",
                gone.0,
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
fn hides_a_copy(uploaded: &[mail::UploadedAttachment], gone: &Local, stays: &Local) -> bool {
    stays.3 && uploaded.iter().any(|u| stands_for_local(u, gone) && stands_for_local(u, stays))
}

/// How many of `entries` can get a local file each, no file used for two. Counting the
/// files is not enough: two of them can stand for the same one entry
fn own_files(entries: &[&mail::UploadedAttachment], files: &[Local]) -> usize {
    // gives file `f` a entry, a file that has it already moves to a other one if it can
    fn place(
        f: usize,
        entries: &[&mail::UploadedAttachment],
        files: &[Local],
        seen: &mut [bool],
        owner: &mut [Option<usize>],
    ) -> bool {
        for (e, u) in entries.iter().enumerate() {
            if seen[e] || !stands_for_local(u, &files[f]) {
                continue;
            }
            seen[e] = true;
            if owner[e].is_none_or(|o| place(o, entries, files, seen, owner)) {
                owner[e] = Some(f);
                return true;
            }
        }
        false
    }
    let mut owner = vec![None; entries.len()];
    (0..files.len())
        .filter(|&f| place(f, entries, files, &mut vec![false; entries.len()], &mut owner))
        .count()
}

/// On the remove list, it goes at the next save. The owa route has no ids (empty), there
/// the file stays on the draft, so it stays in the list too
fn is_going(r: &mail::DraftRef, u: &mail::UploadedAttachment) -> bool {
    !u.id.is_empty() && r.remove.contains(&u.id)
}

impl ComposeView {
    /// the local file with `key` is the copy made of a attached item of the original
    fn is_item_copy(&self, key: u64) -> bool {
        self.item_copies.contains(&key)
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
        let local = self.local_files();
        self.dref
            .iter()
            .flat_map(|r| r.uploaded.iter().filter(|u| !is_going(r, u)))
            .filter(move |u| !local.iter().any(|l| stands_for_local(u, l)))
    }

    fn local_file(&self, a: &mail::Attachment) -> Local {
        let key = a.content_key();
        (a.name.clone(), a.bytes.len() as u64, key, self.is_item_copy(key))
    }

    fn local_files(&self) -> Vec<Local> {
        self.attachments.iter().map(|a| self.local_file(a)).collect()
    }

    fn remove_local(&mut self, i: usize) {
        if i >= self.attachments.len() {
            return;
        }
        let a = self.attachments.remove(i);
        let gone = self.local_file(&a);
        let staying = self.local_files();
        // already uploaded by an autosave: remove it on the server too
        let Some(r) = self.dref.as_mut() else {
            return;
        };
        // what is on the remove list already does not count again
        let there: Vec<mail::UploadedAttachment> =
            r.uploaded.iter().filter(|u| !is_going(r, u)).cloned().collect();
        let picked = to_remove(&there, &gone, &staying);
        if picked.is_empty() {
            // the server has these already, so they are sent the same. Now the list shows
            // every copy that goes out
            let hides: Vec<bool> = staying.iter().map(|l| hides_a_copy(&there, &gone, l)).collect();
            let mut hides = hides.into_iter();
            self.attachments.retain(|_| !hides.next().unwrap_or(false));
            return;
        }
        for gone in picked {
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

#[cfg(test)]
mod tests {
    use super::{hides_a_copy, is_going, to_remove};
    use mail::UploadedAttachment;

    fn up(id: &str, name: &str, size: u64, hash: Option<u64>) -> UploadedAttachment {
        UploadedAttachment { id: id.into(), name: name.into(), size, hash }
    }

    fn local(name: &str, size: u64, key: u64, item: bool) -> super::Local {
        (name.into(), size, key, item)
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
        assert!(is_going(&r, &a));
        assert!(!is_going(&r, &up("b", "plan.pdf", 9, Some(1))));
        // no id on the owa route: the file stays on the draft, so it is shown
        assert!(!is_going(&r, &up("", "plan.pdf", 9, Some(1))));
    }

    #[test]
    fn a_file_that_went_up_from_here_removes_only_itself() {
        let got = [up("a", "plan.pdf", 9, Some(1)), up("b", "plan.pdf", 9, Some(2))];
        let staying = [local("plan.pdf", 9, 1, false)];
        assert_eq!(ids(to_remove(&got, &local("plan.pdf", 9, 2, false), &staying)), ["b"]);
    }
}
