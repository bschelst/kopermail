// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Open a file of the mail you are writing: a click on its chip shows a picture or a
//! document in the viewer, a mail in a mail window, the rest with its own program.

use lang::tr;
use std::sync::Arc;

use gpui::{AnyElement, AppContext as _, Context, Entity, Window};
use mail::attachments::AttachmentInfo;

use super::ComposeView;
use crate::docviewer::DocViewer;
use crate::picviewer::{PicSource, PictureViewer, ViewerPic};
use crate::state::Shell;

/// the bytes of this many opened files are kept, the viewer asks them by id
const MAX_HELD: usize = 4;
const PREFIX: &str = "compose-file:";

/// The viewers over a mail in its own window. In a tab the main window has them.
#[derive(Default)]
pub(super) struct Viewers {
    picture: Option<Entity<PictureViewer>>,
    doc: Option<Entity<DocViewer>>,
}

/// Files of mails being written that are open now.
#[derive(Default)]
pub(crate) struct HeldFiles {
    next: u64,
    list: Vec<(String, Arc<Vec<u8>>)>,
}

/// Is this the id of a file that is kept here, and not of a mail.
pub(crate) fn is_held(mid: &str) -> bool {
    mid.starts_with(PREFIX)
}

impl HeldFiles {
    /// keep the bytes, the id they are found with comes back
    fn hold(&mut self, bytes: Arc<Vec<u8>>) -> String {
        self.next += 1;
        let id = format!("{PREFIX}{}", self.next);
        self.list.push((id.clone(), bytes));
        if self.list.len() > MAX_HELD {
            self.list.remove(0);
        }
        id
    }

    /// None: no file of a mail being written. An error: it was, but it is gone.
    pub(crate) fn get(&self, mid: &str) -> Option<Result<Vec<u8>, String>> {
        is_held(mid).then(|| {
            self.list
                .iter()
                .find(|(id, _)| id == mid)
                .map(|(_, b)| b.to_vec())
                .ok_or_else(|| tr!("the file is closed, open it again").to_owned())
        })
    }
}

fn is_mail(info: &AttachmentInfo) -> bool {
    info.content_type.eq_ignore_ascii_case("message/rfc822") || info.name.to_ascii_lowercase().ends_with(".eml")
}

impl ComposeView {
    /// A click on the chip of a file that is in the mail here.
    pub(super) fn open_local(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.attachments.get(i) else { return };
        let (name, kind, bytes) = (a.name.clone(), a.content_type.clone(), a.bytes.clone());
        self.open_bytes(name, kind, bytes, window, cx);
    }

    /// A click on the chip of a file that is only on the server draft: fetched first.
    pub(super) fn open_on_server(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((mid, u)) = self.dref.as_ref().and_then(|r| {
            let u = r.uploaded.iter().find(|u| u.id == id)?;
            Some((r.id.clone(), u.clone()))
        }) else {
            return;
        };
        let Some(h) = self.handle.clone().filter(|_| !self.demo) else {
            self.error = Some(tr!("Sign in first, the file is not on this computer").into());
            cx.notify();
            return;
        };
        let info = AttachmentInfo {
            id: u.id,
            name: u.name.clone(),
            content_type: String::new(),
            size: u.size,
            inline: false,
            is_item: false,
            content_id: None,
            link: None,
        };
        self.status = Some(tr!("Opening {name}...", name = u.name));
        cx.notify();
        let task = self.rt.spawn(async move { mail::attachments::download(&h, &mid, &info).await });
        cx.spawn_in(window, async move |this, cx| {
            let got = task.await;
            let _ = this.update_in(cx, |v, window, cx| {
                v.status = None;
                match got {
                    Ok(Ok(b)) => v.open_bytes(u.name, String::new(), b, window, cx),
                    Ok(Err(e)) => v.error = Some(tr!("{name} could not be opened: {e}", name = u.name, e = format!("{:#}", e))),
                    Err(e) => v.error = Some(tr!("{name} could not be opened: {e}", name = u.name, e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_bytes(&mut self, name: String, content_type: String, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        // said here and not in the main window, that one can be behind this one
        if let Some(msg) = mail::attachments::risky_notice(&name) {
            self.error = Some(msg);
            cx.notify();
            return;
        }
        self.error = None;
        let info = AttachmentInfo {
            id: "0".into(),
            name,
            content_type,
            size: bytes.len() as u64,
            inline: false,
            is_item: false,
            content_id: None,
            link: None,
        };
        let (shell, embedded) = (self.shell.clone(), self.embedded);
        let me = cx.entity().downgrade();
        // later: the shell can read this mail, not possible inside its own update
        window.defer(cx, move |window, cx| {
            let bytes = Arc::new(bytes);
            if is_mail(&info) {
                let _ = shell.update(cx, |s, cx| s.open_eml_bytes(info.name, bytes.to_vec(), cx));
                return;
            }
            if embedded {
                let _ = shell.update(cx, |s, cx| {
                    let mid = s.held_files.hold(bytes);
                    let all = [info.clone()];
                    s.preview_attachment(mid, info, &all, window, cx);
                });
                return;
            }
            let _ = me.update(cx, |v, cx| v.show_here(info, bytes, window, cx));
        });
    }

    /// The viewer over this window, for a mail that is not in a tab.
    fn show_here(&mut self, info: AttachmentInfo, bytes: Arc<Vec<u8>>, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        if crate::picviewer::is_picture_name(&info.name) {
            let pic = ViewerPic { name: info.name, source: PicSource::Bytes(bytes) };
            let v = cx.new(|cx| PictureViewer::new(vec![pic], 0, String::new(), shell, cx));
            let f = v.read(cx).focus_handle().clone();
            window.defer(cx, move |window, cx| window.focus(&f, cx));
            self.viewers.picture = Some(v);
        } else {
            let Ok(mid) = shell.update(cx, |s, _| s.held_files.hold(bytes)) else { return };
            if crate::docviewer::can_preview(&info) {
                let v = DocViewer::open(mid, info, String::new(), shell, cx);
                let f = v.read(cx).focus_handle().clone();
                window.defer(cx, move |window, cx| window.focus(&f, cx));
                self.viewers.doc = Some(v);
            } else {
                let _ = shell.update(cx, |s, cx| s.open_attachment_of("", mid, info, cx));
            }
        }
        cx.notify();
    }

    /// the open viewers over the window
    pub(super) fn viewer_layers(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        [
            crate::picviewer::layer(&mut self.viewers.picture, cx),
            crate::docviewer::layer(&mut self.viewers.doc, cx),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

impl Shell {
    /// Write a file of a mail being written to the cache and open it with its program.
    pub(crate) fn open_held_file(&mut self, name: String, bytes: Result<Vec<u8>, String>, cx: &mut Context<Self>) {
        match (bytes, crate::open_files::dir()) {
            (Ok(b), Ok(d)) => self.save_kept(d, name, b, None, cx),
            (Err(e), _) => self.notice = Some(tr!("{name} could not be opened: {e}", name = name, e = e)),
            (_, Err(e)) => self.notice = Some(tr!("Cannot open: {e}", e = e)),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_files_are_found_until_they_are_too_many() {
        let mut h = HeldFiles::default();
        let first = h.hold(Arc::new(vec![1]));
        assert_eq!(h.get(&first), Some(Ok(vec![1])));
        // an id of a real mail is not ours
        assert_eq!(h.get("AAMk123"), None);
        for n in 0..MAX_HELD {
            h.hold(Arc::new(vec![n as u8]));
        }
        assert!(matches!(h.get(&first), Some(Err(_))));
    }
}
