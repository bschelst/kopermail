// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Opened Outlook data files (.pst): each one a read only store in the folder pane
//! ("PST: <name>"), its folders, mails and attachments read from the file when asked.
//! The copy into an account and the export to a new .pst are in `jobs`.

pub(crate) mod demo;
mod jobs;

use lang::tr;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::Context;
use outlook_core::{Folder, MessageSummary};
use pstmail::{Cancel, PstFolderInfo, PstId};

pub(crate) use jobs::{DialogKind, Job, PstDialog};

use crate::state::Shell;

/// most hits of a search in a .pst
const MAX_HITS: usize = 500;
/// files open at the same time
const MAX_FILES: usize = 16;

pub struct PstFile {
    pub path: PathBuf,
    pub name: String,
    pub folders: Vec<PstFolderInfo>,
    /// the same folders as the app knows them, for the tree of the pane
    pub tree: Vec<Folder>,
    pub expanded: HashSet<u32>,
    /// the node of the file in the pane is open
    pub open: bool,
}

#[derive(Default)]
pub struct PstState {
    /// slot = place in this list, a closed file leaves None (ids keep their slot)
    pub files: Vec<Option<PstFile>>,
    pub opening: bool,
    pub list_loading: bool,
    pub list_error: Option<String>,
    /// the folder has more mails than the list shows
    pub list_more: bool,
    list_cancel: Option<Arc<Cancel>>,
    pub dialog: Option<PstDialog>,
    pub job: Option<Job>,
    /// --demo-open: the first folder and mail are shown once the file is open
    pub demo_show: bool,
}

impl PstState {
    pub(crate) fn file(&self, slot: usize) -> Option<&PstFile> {
        self.files.get(slot).and_then(Option::as_ref)
    }

    pub(crate) fn path(&self, slot: usize) -> Option<PathBuf> {
        self.file(slot).map(|f| f.path.clone())
    }
}

fn tree_of(slot: usize, folders: &[PstFolderInfo]) -> Vec<Folder> {
    folders
        .iter()
        .map(|f| Folder {
            id: pstmail::folder_id(slot, f.nid),
            name: f.name.clone(),
            unread: f.unread,
            parent_id: f.parent.map(|p| pstmail::folder_id(slot, p)),
            total: f.total,
        })
        .collect()
}

/// The slot of a pst folder or mail id.
pub(crate) fn slot_of(id: &str) -> Option<(usize, u32)> {
    match pstmail::parse_id(id)? {
        PstId::Folder { slot, nid } | PstId::Mail { slot, nid } => Some((slot, nid)),
    }
}

impl Shell {
    /// The shown folder is one of an opened .pst.
    pub(crate) fn in_pst(&self) -> bool {
        self.selected_folder.as_deref().is_some_and(|f| f.starts_with(pstmail::FOLDER_PREFIX))
    }

    /// Run blocking file work off the ui thread, the answer comes back on it.
    pub(crate) fn pst_work<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, anyhow::Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let task = self.rt.spawn_blocking(work);
        cx.spawn(async move |this, cx| {
            let out = match task.await {
                Ok(r) => r,
                Err(e) => Err(anyhow::anyhow!("reading the data file crashed: {e}")),
            };
            let _ = this.update(cx, |s, cx| {
                then(s, out, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// File > Open Outlook data file: pick a .pst and show it in the folder pane.
    pub fn open_pst_dialog(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Open").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |s, cx| s.open_pst_path(path, cx));
        })
        .detach();
    }

    pub(crate) fn open_pst_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.pst.files.iter().flatten().any(|f| f.path == path) {
            self.notice = Some(tr!("That data file is open already").into());
            cx.notify();
            return;
        }
        if self.pst.files.iter().flatten().count() >= MAX_FILES {
            self.notice = Some(tr!("At most {max} data files can be open, close one first", max = MAX_FILES));
            cx.notify();
            return;
        }
        self.pst.opening = true;
        self.notice = Some(tr!("Opening {path}...", path = path.display()));
        let p = path.clone();
        self.pst_work(
            move || Ok((pstmail::open_info(&p)?, pstmail::folders(&p)?)),
            move |s, out, cx| {
                s.pst.opening = false;
                match out {
                    Ok((info, folders)) => {
                        let slot = s.pst.files.len();
                        tracing::info!("pst opened: {} folders", folders.len());
                        s.notice = Some(tr!("Opened {name} ({n} folders)", name = info.name, n = folders.len()));
                        s.pst.files.push(Some(PstFile {
                            path,
                            name: info.name,
                            tree: tree_of(slot, &folders),
                            folders,
                            expanded: HashSet::new(),
                            open: true,
                        }));
                        if s.pst.demo_show
                            && let Some(first) = s.pst.file(slot).and_then(|f| f.tree.iter().find(|t| t.name == "Inbox")).map(|f| f.id.clone())
                        {
                            s.open_pst_folder(first, cx);
                        }
                    }
                    Err(e) => s.notice = Some(tr!("Cannot open the data file: {e}", e = format!("{:#}", e))),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Close an opened file: out of the pane, its list gone when it was shown.
    pub fn close_pst(&mut self, slot: usize, cx: &mut Context<Self>) {
        if let Some(f) = self.pst.files.get_mut(slot) {
            *f = None;
        }
        let shown = self.selected_folder.as_deref().and_then(slot_of).is_some_and(|(s, _)| s == slot);
        if shown {
            self.selected_folder = None;
            self.selected_message = None;
            self.messages.clear();
            self.body = None;
            self.show_results(None);
        }
        if self.pst.dialog.as_ref().is_some_and(|d| d.kind == DialogKind::Import { slot }) {
            self.pst.dialog = None;
        }
        cx.notify();
    }

    pub fn toggle_pst_file(&mut self, slot: usize, cx: &mut Context<Self>) {
        if let Some(Some(f)) = self.pst.files.get_mut(slot) {
            f.open = !f.open;
        }
        cx.notify();
    }

    pub fn toggle_pst_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((slot, nid)) = slot_of(id) else { return };
        if let Some(Some(f)) = self.pst.files.get_mut(slot)
            && !f.expanded.remove(&nid)
        {
            f.expanded.insert(nid);
        }
        cx.notify();
    }

    /// Show the mails of a pst folder in the list.
    pub fn open_pst_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let Some((slot, nid)) = slot_of(&id) else { return };
        let Some(path) = self.pst.path(slot) else { return };
        if let Some(c) = self.pst.list_cancel.take() {
            c.cancel();
        }
        self.selected_folder = Some(id.clone());
        self.selected_message = None;
        self.selection.clear();
        self.body = None;
        self.drop_rich();
        self.attachments.clear();
        self.thread.clear();
        self.outside = None;
        self.show_results(None);
        self.server_search = false;
        self.folder_edit = None;
        self.messages.clear();
        self.thread_counts.clear();
        self.conv_children.clear();
        self.other_summary = None;
        self.empty_why = None;
        self.pst.list_loading = true;
        self.pst.list_error = None;
        self.pst.list_more = false;
        let cancel = Arc::new(Cancel::default());
        self.pst.list_cancel = Some(cancel.clone());
        self.pst_work(
            move || pstmail::list_messages(&path, slot, nid, &cancel),
            move |s, out, cx| {
                if s.selected_folder.as_deref() != Some(id.as_str()) {
                    return;
                }
                s.pst.list_loading = false;
                match out {
                    Ok((list, more)) => {
                        s.pst.list_more = more;
                        if more {
                            s.notice = Some(tr!("Only the newest {n} mails of this folder are shown", n = pstmail::MAX_LIST));
                        }
                        let first = list.first().map(|m| m.id.clone());
                        s.messages = list;
                        s.apply_list_view();
                        if std::mem::take(&mut s.pst.demo_show)
                            && let Some(first) = first
                        {
                            s.open_pst_message(first, cx);
                        }
                    }
                    Err(e) if pstmail::is_cancelled(&e) => {}
                    Err(e) => s.pst.list_error = Some(tr!("This folder could not be read: {e}", e = format!("{:#}", e))),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Open a mail of a .pst: its text, people and attachments, nothing changes in the file.
    pub(crate) fn open_pst_message(&mut self, id: String, cx: &mut Context<Self>) {
        let Some((slot, nid)) = slot_of(&id) else { return };
        let Some(path) = self.pst.path(slot) else { return };
        self.outside = None;
        self.selected_message = Some(id.clone());
        self.notice = None;
        self.body = None;
        self.body_loading = true;
        self.drop_rich();
        self.thread.clear();
        self.attachments.clear();
        self.mail_view.forget_current();
        self.header_expanded = false;
        self.attachments_all = false;
        self.pst_work(
            move || pstmail::open_mail(&path, slot, nid),
            move |s, out, cx| {
                if s.selected_message.as_deref() != Some(id.as_str()) {
                    return;
                }
                s.body_loading = false;
                match out {
                    Ok(opened) => {
                        s.attachments = opened
                            .attachments
                            .into_iter()
                            .map(|a| mail::attachments::AttachmentInfo {
                                id: a.id,
                                name: a.name,
                                content_type: a.content_type,
                                size: a.size,
                                inline: a.inline,
                                is_item: a.is_item,
                                content_id: a.content_id,
                                link: None,
                            })
                            .collect();
                        s.rich = opened.body.html.as_deref().map(mail::format::html_to_rich).unwrap_or_default();
                        s.body = Some(opened.body);
                        s.render_mail(false, cx);
                    }
                    Err(e) => s.notice = Some(tr!("This mail could not be read: {e}", e = format!("{:#}", e))),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Save (`open` false) or open an attachment of a pst mail.
    pub(crate) fn pst_attachment(&mut self, mid: String, att: String, open: bool, cx: &mut Context<Self>) {
        let Some((slot, nid)) = slot_of(&mid) else { return };
        let Some(path) = self.pst.path(slot) else { return };
        let dir = if open {
            match crate::open_files::dir() {
                Ok(d) => d,
                Err(e) => {
                    self.notice = Some(tr!("Cannot open: {e}", e = e));
                    return;
                }
            }
        } else {
            self.download_dir()
        };
        self.notice = Some(if open { tr!("Opening...").into() } else { tr!("Saving...").into() });
        self.pst_work(
            move || {
                let (name, bytes) = pstmail::attachment_bytes(&path, nid, &att)?;
                mail::attachments::save_to(&dir, &name, &bytes)
            },
            move |s, out, cx| match out {
                Ok(saved) if open => {
                    // the name in the pst can differ from the one in the list, so the saved one
                    let name = saved
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if let Some(msg) = mail::attachments::risky_notice(&name) {
                        s.notice = Some(msg);
                    } else {
                        s.notice = None;
                        cx.open_with_system(&saved);
                    }
                }
                Ok(saved) => s.notice = Some(tr!("Saved to {saved}", saved = saved.display())),
                Err(e) => s.notice = Some(tr!("The attachment could not be saved: {e}", e = format!("{:#}", e))),
            },
            cx,
        );
        cx.notify();
    }

    /// The search box while a pst folder is shown: subject, sender and To of the whole file.
    pub(crate) fn pst_search(&mut self, text: String, ticket: u64, cx: &mut Context<Self>) {
        let Some((slot, _)) = self.selected_folder.as_deref().and_then(slot_of) else { return };
        let Some(path) = self.pst.path(slot) else { return };
        let asked = text.clone();
        self.pst_work(
            move || pstmail::search(&path, slot, &text, MAX_HITS, &Cancel::default()),
            move |s, out: anyhow::Result<Vec<MessageSummary>>, cx| {
                let same = s.search.read(cx).value().trim() == asked;
                if !s.search_ticket.is_current(ticket) || !same {
                    return;
                }
                match out {
                    Ok(hits) => s.show_results(Some(hits)),
                    Err(e) => s.notice = Some(tr!("Search in the data file failed: {e}", e = format!("{:#}", e))),
                }
            },
            cx,
        );
    }

    /// The text of the list when a pst folder shows nothing, or shows not all.
    pub(crate) fn pst_hint(&self) -> Option<String> {
        if !self.in_pst() {
            return None;
        }
        Some(if self.pst.list_loading {
            tr!("Reading the folder from the data file...").into()
        } else if let Some(e) = &self.pst.list_error {
            e.clone()
        } else {
            tr!("This folder of the data file is empty.").into()
        })
    }
}
