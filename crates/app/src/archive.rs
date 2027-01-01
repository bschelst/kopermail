// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The in-place archive of a microsoft 365 account: found once per account (kept in
//! memory), its folders loaded when opened, the mails only read. No move, delete or flag.

use lang::tr;
use std::collections::{HashMap, HashSet};
use std::future::Future;

use gpui::Context;
use mail::archive::{self, FOLDER_PREFIX};
use outlook_core::{Folder, MessageBody, MessageSummary};
use session::SessionHandle;

use crate::state::Shell;

/// the key of the top of the archive in `loaded` and `loading`
const ROOT: &str = "";

#[derive(Default)]
pub struct ArchiveTree {
    pub folders: Vec<Folder>,
    /// child folder count by folder id, for the arrow
    pub kids: HashMap<String, u32>,
    /// parents whose children came already (ROOT for the top)
    pub loaded: HashSet<String>,
    pub loading: HashSet<String>,
    /// folders opened in the pane
    pub expanded: HashSet<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct ArchiveState {
    /// per account the archive mailbox id; None: no archive or not reachable
    pub ids: HashMap<String, Option<String>>,
    pub probing: HashSet<String>,
    /// the "In-Place Archive" node is open
    pub open: bool,
    pub trees: HashMap<String, ArchiveTree>,
    pub list_loading: bool,
    /// why the shown archive folder has no list (refused, failed)
    pub list_error: Option<String>,
}

/// A clear line for a failed archive call.
fn error_text(e: &anyhow::Error) -> String {
    match archive::refused_status(e) {
        Some(401 | 403) => tr!("The In-Place Archive is not open for this app: the server refused \
                            the permission. Use Outlook on the web for the archive.")
            .into(),
        Some(404) => tr!("This archive folder was not found on the server.").into(),
        Some(308) => tr!("The archive moved this folder and the redirect could not be followed.").into(),
        Some(s) => tr!("The archive API refused the request (http {status}).", status = s),
        None => tr!("The archive could not be read: {e}", e = format!("{:#}", e)),
    }
}

impl Shell {
    /// The shown folder is one of the archive.
    pub(crate) fn in_archive(&self) -> bool {
        self.selected_folder
            .as_deref()
            .is_some_and(|f| f.starts_with(FOLDER_PREFIX))
    }

    /// In the archive nothing changes: say so. True when the action must stop.
    pub(crate) fn archive_read_only(&mut self) -> bool {
        // an opened .pst is read only too, its mails are copied with "Import into account"
        let pst_mail = self.selected_message.as_deref().is_some_and(|m| m.starts_with(pstmail::FOLDER_PREFIX));
        if self.in_pst() || pst_mail {
            self.notice = Some(tr!("An opened .pst file is read only here").into());
            return true;
        }
        if self.in_archive() {
            self.notice = Some(tr!("The In-Place Archive is read only here").into());
            return true;
        }
        // its rows are no server mails: open one to change, send or delete it
        if self.in_local_box() {
            self.notice = Some(tr!("Open the mail to change it, send it or delete it").into());
            return true;
        }
        false
    }

    /// The archive id of the open account, when it has one.
    pub(crate) fn archive_id(&self) -> Option<String> {
        self.archive.ids.get(&self.active_id).cloned().flatten()
    }

    /// Run a call on the session of the open account; the answer comes back only when that
    /// account is still the open one.
    fn archive_call<T, Fut>(
        &mut self,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, anyhow::Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        let Some(h) = self.handle.clone() else {
            then(self, Err(anyhow::anyhow!("sign in first")), cx);
            return;
        };
        let acct = self.active_id.clone();
        let task = self.rt.spawn(make(h));
        cx.spawn(async move |this, cx| {
            let out = match task.await {
                Ok(r) => r,
                Err(e) => Err(anyhow::anyhow!("the archive call crashed: {e}")),
            };
            let _ = this.update(cx, |s, cx| {
                if s.active_id == acct {
                    then(s, out, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Ask once per account if there is an in-place archive. Not for outlook.com.
    pub(crate) fn probe_archive(&mut self, cx: &mut Context<Self>) {
        let acct = self.active_id.clone();
        if self.demo
            || self.kind_of(&acct) == settings::AccountKind::Personal
            || self.archive.ids.contains_key(&acct)
            || !self.archive.probing.insert(acct.clone())
        {
            return;
        }
        self.archive_call(
            |h| async move { archive::mailbox_id(&h).await },
            move |s, out, _| {
                s.archive.probing.remove(&acct);
                let id = match out {
                    Ok(Some(id)) => {
                        tracing::info!("in-place archive: found");
                        Some(id)
                    }
                    Ok(None) => {
                        tracing::info!("in-place archive: this account has none");
                        None
                    }
                    Err(e) => {
                        tracing::info!("in-place archive: not reachable: {e:#}");
                        None
                    }
                };
                s.archive.ids.insert(acct, id);
            },
            cx,
        );
    }

    /// Open or close the archive node; the first open loads the top folders.
    pub fn toggle_archive(&mut self, cx: &mut Context<Self>) {
        self.archive.open = !self.archive.open;
        if self.archive.open {
            let tree = self
                .archive
                .trees
                .entry(self.active_id.clone())
                .or_default();
            // after an error a new open tries again
            if !tree.loaded.contains(ROOT) {
                tree.error = None;
                self.load_archive_folders(None, cx);
            }
        }
        cx.notify();
    }

    /// Fold an archive folder open or shut, its children load the first time.
    pub fn toggle_archive_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let tree = self
            .archive
            .trees
            .entry(self.active_id.clone())
            .or_default();
        if !tree.expanded.remove(&id) {
            tree.expanded.insert(id.clone());
            if !tree.loaded.contains(&id) {
                self.load_archive_folders(Some(id), cx);
            }
        }
        cx.notify();
    }

    fn load_archive_folders(&mut self, parent: Option<String>, cx: &mut Context<Self>) {
        let Some(arch) = self.archive_id() else {
            return;
        };
        let key = parent.clone().unwrap_or_else(|| ROOT.to_owned());
        let tree = self
            .archive
            .trees
            .entry(self.active_id.clone())
            .or_default();
        if !tree.loading.insert(key.clone()) {
            return;
        }
        let acct = self.active_id.clone();
        self.archive_call(
            move |h| async move { archive::folders(&h, &arch, parent.as_deref()).await },
            move |s, out, _| {
                let tree = s.archive.trees.entry(acct).or_default();
                tree.loading.remove(&key);
                match out {
                    Ok(list) => {
                        tree.error = None;
                        tree.loaded.insert(key);
                        for (f, n) in list {
                            tree.kids.insert(f.id.clone(), n);
                            if !tree.folders.iter().any(|o| o.id == f.id) {
                                tree.folders.push(f);
                            }
                        }
                    }
                    Err(e) => tree.error = Some(error_text(&e)),
                }
            },
            cx,
        );
    }

    /// Show the mails of an archive folder in the list (from the server, not cached).
    pub fn open_archive_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(arch) = self.archive_id() else {
            return;
        };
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
        self.archive.list_loading = true;
        self.archive.list_error = None;
        let folder = id.clone();
        self.archive_call(
            move |h| async move { archive::messages(&h, &arch, &folder).await },
            move |s, out: anyhow::Result<Vec<MessageSummary>>, _| {
                // an other folder was opened meanwhile
                if s.selected_folder.as_deref() != Some(id.as_str()) {
                    return;
                }
                s.archive.list_loading = false;
                match out {
                    Ok(list) => {
                        s.messages = list;
                        s.apply_list_view();
                    }
                    Err(e) => s.archive.list_error = Some(error_text(&e)),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Open an archive mail: only its text, no attachments, thread or read mark.
    pub(crate) fn open_archive_message(&mut self, id: String, cx: &mut Context<Self>) {
        let (Some(arch), Some(folder)) = (self.archive_id(), self.selected_folder.clone()) else {
            return;
        };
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
        let mid = id.clone();
        self.archive_call(
            move |h| async move { archive::body(&h, &arch, &folder, &mid).await },
            move |s, out: anyhow::Result<MessageBody>, cx| {
                if s.selected_message.as_deref() != Some(id.as_str()) {
                    return;
                }
                s.body_loading = false;
                match out {
                    Ok(body) => {
                        s.rich = body
                            .html
                            .as_deref()
                            .map(mail::format::html_to_rich)
                            .unwrap_or_default();
                        s.body = Some(body);
                        s.render_mail(false, cx);
                    }
                    Err(e) => s.notice = Some(error_text(&e)),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// The text of the list when an archive folder shows nothing.
    pub(crate) fn archive_hint(&self) -> Option<String> {
        if !self.in_archive() {
            return None;
        }
        Some(if self.archive.list_loading {
            tr!("Loading the archive folder...").into()
        } else if let Some(e) = &self.archive.list_error {
            e.clone()
        } else {
            tr!("This archive folder is empty.").into()
        })
    }
}
