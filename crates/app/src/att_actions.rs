// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The menu of an attachment card: Preview, Quick print, Save as, Save all, Copy.
//! The bytes come from the offline cache first, else from the server.

use lang::{tr, trn};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Context, Window};
use mail::attachments::AttachmentInfo;

use crate::picviewer::{PicSource, ViewerPic, is_picture_name};
use crate::state::Shell;

/// can this attachment be fetched as a file at all
pub(crate) fn has_bytes(a: &AttachmentInfo) -> bool {
    !a.is_item && a.link.is_none() && a.size <= mail::attachments::MAX_DOWNLOAD_BYTES
}

/// the picture viewer decodes it whole, a giant picture is only saved
const MAX_PICTURE_BYTES: u64 = 32 * 1024 * 1024;

/// a picture attachment the viewer shows
pub(crate) fn viewer_picture(a: &AttachmentInfo) -> bool {
    has_bytes(a) && a.size <= MAX_PICTURE_BYTES && is_picture_name(&a.name)
}

/// the picture attachments of a mail for the viewer, and where `pick` is in them
pub(crate) fn picture_row(
    mid: &str,
    list: &[AttachmentInfo],
    pick: &str,
) -> (Vec<ViewerPic>, usize) {
    let pics: Vec<&AttachmentInfo> = list
        .iter()
        .filter(|a| viewer_picture(a))
        .collect();
    let ix = pics.iter().position(|a| a.id == pick).unwrap_or(0);
    let row = pics
        .into_iter()
        .map(|a| ViewerPic {
            name: a.name.clone(),
            source: PicSource::Attachment {
                mid: mid.to_owned(),
                info: a.clone(),
            },
        })
        .collect();
    (row, ix)
}

impl Shell {
    /// The bytes of an attachment of a mail of `account`, `done` gets them or why not.
    pub(crate) fn attachment_bytes(
        &mut self,
        account: &str,
        mid: String,
        info: AttachmentInfo,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<Vec<u8>, String>, &mut App) + 'static,
    ) {
        if let Some(r) = self.held_files.get(&mid) {
            cx.defer(move |cx| done(r, cx));
            return;
        }
        let Some((store, handle)) = self.file_parts(account, &mid) else {
            cx.defer(|cx| done(Err(lang::text(crate::row_owner::ACCOUNT_GONE).into()), cx));
            return;
        };
        if let Some(b) = mail::offline::cached_file(&store, &mid, &info.id) {
            cx.defer(move |cx| done(Ok(b), cx));
            return;
        }
        if mid.starts_with(pstmail::FOLDER_PREFIX) {
            cx.defer(|cx| done(Err(tr!("Open this file from the .pst with Open").into()), cx));
            return;
        }
        // a file of an .eml comes out of the .eml itself
        if crate::eml_open::is_eml(&mid) {
            let r = self.eml_part(&mid, &info.id).map(|(_, b)| b);
            cx.defer(move |cx| done(r, cx));
            return;
        }
        let Some(h) = handle.filter(|_| !self.demo) else {
            cx.defer(|cx| done(Err(tr!("Sign in first, the file is not on this computer").into()), cx));
            return;
        };
        let task = self
            .rt
            .spawn(async move { mail::attachments::download(&h, &mid, &info).await });
        cx.spawn(async move |_, cx| {
            let r = match task.await {
                Ok(Ok(b)) => Ok(b),
                Ok(Err(e)) => Err(format!("{e:#}")),
                Err(e) => Err(e.to_string()),
            };
            cx.update(|cx| done(r, cx));
        })
        .detach();
    }

    /// Ask where, then write the bytes there.
    pub(crate) fn save_bytes_as(&mut self, name: String, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let target = cx.prompt_for_new_path(&self.download_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let to = path.clone();
            let written = cx
                .background_executor()
                .spawn(async move {
                    std::fs::write(&to, bytes)?;
                    // from a mail: marked as from the internet on windows
                    mail::attachments::mark_from_internet(&to);
                    Ok::<(), std::io::Error>(())
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match written {
                    Ok(()) => tr!("Saved to {path}", path = path.display()),
                    Err(e) => tr!("Could not save {path}: {e}", path = path.display(), e = e),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// "Save as...": fetch, then ask where.
    pub(crate) fn save_attachment_as(&mut self, account: &str, mid: String, info: AttachmentInfo, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let name = info.name.clone();
        self.attachment_bytes(account, mid, info, cx, move |r, cx| {
            let _ = me.update(cx, |s, cx| match r {
                Ok(b) => s.save_bytes_as(name, b, cx),
                Err(e) => {
                    s.notice = Some(tr!("Could not save {name}: {e}", name = name, e = e));
                    cx.notify();
                }
            });
        });
    }

    /// "Save all attachments...": one folder for all files of the mail.
    pub(crate) fn save_all_attachments(&mut self, account: String, mid: String, list: Vec<AttachmentInfo>, cx: &mut Context<Self>) {
        let list: Vec<AttachmentInfo> = list.into_iter().filter(has_bytes).collect();
        if list.is_empty() {
            self.notice = Some(tr!("No files to save").into());
            cx.notify();
            return;
        }
        let pick = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Save the attachments here").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dirs))) = pick.await else {
                return;
            };
            let Some(dir) = dirs.into_iter().next() else { return };
            let _ = this.update(cx, |s, cx| {
                let n = list.len();
                s.notice = Some(trn!(n, "Saving {n} file to {dir}...", "Saving {n} files to {dir}...", dir = dir.display()));
                s.save_one_by_one(account, mid, dir, list, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The files of save all, one after the other: a few big ones at once would sit
    /// all in memory, in the page and here
    fn save_one_by_one(
        &mut self,
        account: String,
        mid: String,
        dir: PathBuf,
        mut rest: Vec<AttachmentInfo>,
        cx: &mut Context<Self>,
    ) {
        if rest.is_empty() {
            return;
        }
        let info = rest.remove(0);
        let (me, name) = (cx.entity().downgrade(), info.name.clone());
        let (acc, m) = (account.clone(), mid.clone());
        self.attachment_bytes(&account, mid, info, cx, move |r, cx| {
            let out = r.and_then(|b| mail::attachments::save_to(&dir, &name, &b).map_err(|e| format!("{e:#}")));
            let _ = me.update(cx, |s, cx| {
                s.notice = Some(match out {
                    Ok(p) => tr!("Saved to {path}", path = p.display()),
                    Err(e) => tr!("Could not save {name}: {e}", name = name, e = e),
                });
                cx.notify();
                s.save_one_by_one(acc, m, dir, rest, cx);
            });
        });
    }

    /// Copy: a picture as picture, another file as its path in the cache.
    pub(crate) fn copy_attachment(&mut self, account: &str, mid: String, info: AttachmentInfo, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let name = info.name.clone();
        self.attachment_bytes(account, mid, info, cx, move |r, cx| {
            let _ = me.update(cx, |s, cx| {
                let b = match r {
                    Ok(b) => b,
                    Err(e) => {
                        s.notice = Some(tr!("Could not copy {name}: {e}", name = name, e = e));
                        cx.notify();
                        return;
                    }
                };
                if let Some(f) = picture_format(&b) {
                    let img = gpui::Image::from_bytes(f, b);
                    s.copy_mail_picture(Arc::new(img), cx);
                    return;
                }
                match crate::open_files::dir().and_then(|d| mail::attachments::save_to(&d, &name, &b)) {
                    Ok(p) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(p.display().to_string()));
                        s.notice = Some(tr!("Copied the path of {name}", name = name));
                    }
                    Err(e) => s.notice = Some(tr!("Could not copy {name}: {e}", name = name, e = format!("{:#}", e))),
                }
                cx.notify();
            });
        });
    }

    /// Quick print: to the printer with lp, without a question. No lp: it opens.
    pub(crate) fn quick_print_attachment(&mut self, account: &str, mid: String, info: AttachmentInfo, cx: &mut Context<Self>) {
        if let Some(msg) = mail::attachments::risky_notice(&info.name) {
            self.notice = Some(msg);
            cx.notify();
            return;
        }
        let me = cx.entity().downgrade();
        let name = info.name.clone();
        self.attachment_bytes(account, mid, info, cx, move |r, cx| {
            let path = r.and_then(|b| {
                crate::open_files::dir()
                    .and_then(|d| mail::attachments::save_to(&d, &name, &b))
                    .map_err(|e| format!("{e:#}"))
            });
            let path = match path {
                Ok(p) => p,
                Err(e) => {
                    let _ = me.update(cx, |s, cx| {
                        s.notice = Some(tr!("Could not print {name}: {e}", name = name, e = e));
                        cx.notify();
                    });
                    return;
                }
            };
            // lp waits on cups, a stuck one may not freeze the window
            let job = cx.background_executor().spawn({
                let p = path.clone();
                async move { print_file(&p) }
            });
            cx.spawn(async move |cx| {
                let printed = job.await;
                let _ = me.update(cx, |s, cx| {
                    s.notice = Some(match printed {
                        Ok(()) => tr!("{name} sent to the printer", name = name),
                        Err(e) => {
                            cx.open_with_system(&path);
                            tr!("No quick print ({e}), {name} opened instead", e = e, name = name)
                        }
                    });
                    cx.notify();
                });
            })
            .detach();
        });
    }

    /// Preview: a picture in the viewer, a PDF or text file in the preview, another file
    /// opens with its program.
    pub(crate) fn preview_attachment(
        &mut self,
        mid: String,
        info: AttachmentInfo,
        all: &[AttachmentInfo],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if viewer_picture(&info) {
            let (row, ix) = picture_row(&mid, all, &info.id);
            self.open_viewer(row, ix, window, cx);
        } else if crate::docviewer::can_preview(&info) {
            self.open_doc_viewer(mid, info, window, cx);
        } else {
            let account = self.active_id.clone();
            self.open_attachment_of(&account, mid, info, cx);
        }
    }
}

fn picture_format(b: &[u8]) -> Option<gpui::ImageFormat> {
    Some(match image::guess_format(b).ok()? {
        image::ImageFormat::Png => gpui::ImageFormat::Png,
        image::ImageFormat::Jpeg => gpui::ImageFormat::Jpeg,
        image::ImageFormat::Gif => gpui::ImageFormat::Gif,
        image::ImageFormat::WebP => gpui::ImageFormat::Webp,
        image::ImageFormat::Bmp => gpui::ImageFormat::Bmp,
        _ => return None,
    })
}

/// Windows has no lp: the "print" verb of the program that opens this kind of file.
#[cfg(windows)]
fn print_file(p: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let verb = wide(std::ffi::OsStr::new("print"));
    let file = wide(p.as_os_str());
    // SAFETY: both strings are nul ended utf-16 that live over the call, the other
    // pointers may be null for ShellExecuteW
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_HIDE,
        )
    };
    // more than 32 is ok, else it is a error code (no program that prints this kind)
    let code = r as isize;
    if code > 32 { Ok(()) } else { Err(tr!("no program prints this kind of file (code {code})", code = code)) }
}

/// the file to the default printer. The path goes as one argument, no shell
#[cfg(not(windows))]
fn print_file(p: &std::path::Path) -> Result<(), String> {
    let status = std::process::Command::new("lp")
        .arg("--")
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("lp: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(tr!("lp gave {status}", status = status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(id: &str, name: &str) -> AttachmentInfo {
        AttachmentInfo {
            id: id.into(),
            name: name.into(),
            content_type: String::new(),
            size: 1000,
            inline: false,
            is_item: false,
            content_id: None,
            link: None,
        }
    }

    #[test]
    fn the_row_has_only_pictures_and_finds_the_pick() {
        let list = vec![att("1", "a.pdf"), att("2", "b.png"), att("3", "c.jpg"), att("4", "d.docx")];
        let (row, ix) = picture_row("m", &list, "3");
        assert_eq!(row.len(), 2);
        assert_eq!(ix, 1);
        assert_eq!(row[0].name, "b.png");
        // not a picture: the first one
        assert_eq!(picture_row("m", &list, "1").1, 0);
    }

    #[test]
    fn links_items_and_big_files_have_no_bytes() {
        let mut a = att("1", "x.png");
        assert!(has_bytes(&a));
        a.link = Some("https://example.com/x".into());
        assert!(!has_bytes(&a));
        let mut b = att("2", "y.png");
        b.size = mail::attachments::MAX_DOWNLOAD_BYTES + 1;
        assert!(!has_bytes(&b));
        let mut c = att("3", "z.eml");
        c.is_item = true;
        assert!(!has_bytes(&c));
    }
}
