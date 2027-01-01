// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only
//! An .eml file in Kopermail itself: from the file manager (kopermail file.eml, also
//! handed to a copy that runs already), from File > Open, or an attached mail. It
//! shows in a mail window, read only: the mail is on no server, so reply, move and
//! delete are off. Its files can be opened and saved, they come out of the .eml.

use lang::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::Context;
use mail::attachments::AttachmentInfo;

use crate::state::Shell;

/// the id of a mail from an .eml starts with this, no server id looks like it
pub(crate) const PREFIX: &str = "eml:";
/// a bigger .eml is not read, a mail with 25 MB files is about 35 MB as text
const MAX_EML: u64 = 60 * 1024 * 1024;
/// open .eml files kept for their attachments (a closed window lets go of its own),
/// the oldest goes when there are more
const MAX_KEPT: usize = 50;

pub(crate) fn is_eml(id: &str) -> bool {
    id.starts_with(PREFIX)
}

/// a path that may be an .eml to open: absolute, ends on .eml, a normal file
pub(crate) fn eml_path_ok(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("eml"))
        && std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// the .eml between the arguments: a path or a file:// uri (the desktop gives %u)
pub(crate) fn from_args(args: impl Iterator<Item = String>) -> Option<PathBuf> {
    args.skip(1).filter(|a| !a.starts_with('-')).find_map(|a| {
        let path = path_of_uri(&a).unwrap_or_else(|| PathBuf::from(a));
        let path = if path.is_absolute() {
            path
        } else {
            std::env::current_dir().ok()?.join(path)
        };
        eml_path_ok(&path).then_some(path)
    })
}

/// A file uri (from the desktop or from macOS) as a path. None: no file uri.
/// file:///home/a.eml, file://localhost/home/a.eml, on windows file:///C:/x/a.eml
pub(crate) fn path_of_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // a other host is a network share we can not read like this
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let path = percent_decoded(rest);
    // "/C:/x" is "C:/x" on windows, the slash before the drive letter goes
    let b = path.as_bytes();
    if cfg!(windows) && b.len() >= 3 && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return Some(PathBuf::from(path[1..].replace('/', "\\")));
    }
    Some(PathBuf::from(path))
}

/// %20 and the like in a file uri back to bytes; a bad escape stays as it is
fn percent_decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// the line over the socket to a running copy: "eml:" and the path
pub(crate) fn link_of(path: &Path) -> String {
    format!("{PREFIX}{}", path.display())
}

/// a link from the socket that is an .eml to open
pub(crate) fn path_of_link(link: &str) -> Option<PathBuf> {
    let p = PathBuf::from(link.strip_prefix(PREFIX)?);
    eml_path_ok(&p).then_some(p)
}

/// the pictures in the text of an .eml that are drawn at most, more are left out
const MAX_INLINE_BYTES: usize = 20 * 1024 * 1024;

/// what the mail window gets of an .eml
pub(crate) struct Preset {
    pub body: outlook_core::MessageBody,
    pub files: Vec<AttachmentInfo>,
    /// (cid, data url) of the pictures in the text
    pub inline: Vec<(String, String)>,
}

/// the pictures in the text as data urls, straight from the bytes of the .eml
fn inline_of(raw: &[u8], files: &[AttachmentInfo]) -> Vec<(String, String)> {
    let mut total = 0usize;
    let mut out = Vec::new();
    for f in files.iter().filter(|f| f.inline && f.content_type.starts_with("image/")) {
        let Some(cid) = f.content_id.clone() else { continue };
        let Some(v) = imapmail::eml_attachment(raw, &f.id) else { continue };
        let Some(b64) = v.get("ContentBytes").and_then(|b| b.as_str()) else { continue };
        total += b64.len();
        if total > MAX_INLINE_BYTES {
            break;
        }
        // only a picture type goes in the data url, nothing that could be html
        let ct: String = f.content_type.chars().filter(|c| c.is_ascii_alphanumeric() || "/+.-".contains(*c)).collect();
        out.push((cid, format!("data:{ct};base64,{b64}")));
    }
    out
}

/// the file, at most MAX_EML. Checked on the open handle (not the name, that can be
/// swapped meanwhile), non blocking so a pipe in its place does not hang a thread
fn read_capped(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    let f = opts.open(path).map_err(|e| e.to_string())?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(tr!("that is no file").into());
    }
    if meta.len() > MAX_EML {
        return Err(tr!("it is {size} MB, more than Kopermail opens", size = meta.len() / (1024 * 1024)));
    }
    let mut out = Vec::new();
    f.take(MAX_EML + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() as u64 > MAX_EML {
        return Err(tr!("it grew past what Kopermail opens").into());
    }
    Ok(out)
}

/// the parts the mail window needs, from the bytes; None when it is no mail
fn parse(id: &str, raw: &[u8]) -> Option<(outlook_core::MessageSummary, Preset)> {
    let (row, full, files) = imapmail::read_eml(id, raw)?;
    let mut msg = mail::parse_messages(&serde_json::json!({ "value": [row] }), "eml")
        .ok()?
        .into_iter()
        .next()?;
    msg.id = id.to_owned();
    let body = mail::parse_body(&full, id);
    let files = mail::attachments::parse_attachment_list(&files);
    let inline = inline_of(raw, &files);
    Some((msg, Preset { body, files, inline }))
}

impl Shell {
    /// File > Open: pick an .eml and show it
    pub(crate) fn pick_eml(&mut self, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Open a saved mail (.eml)").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |s, cx| s.open_eml_path(path, cx));
        })
        .detach();
    }

    /// read an .eml from disk (in the back) and show it
    pub(crate) fn open_eml_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // locked: no mail on the screen, it opens after the unlock (like an email link)
        if self.lock.locked {
            self.eml_waits = Some(path);
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "mail.eml".into());
        let read = self.rt.spawn_blocking(move || read_capped(&path));
        cx.spawn(async move |this, cx| {
            let out = read.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| match out {
                Ok(bytes) => s.open_eml_bytes(name, bytes, cx),
                Err(e) => {
                    s.notice = Some(tr!("{name} could not be opened: {e}", name = name, e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// show a mail from its MIME bytes in a mail window
    pub(crate) fn open_eml_bytes(&mut self, name: String, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.len() as u64 > MAX_EML {
            self.notice = Some(tr!("{name} is too big to open here", name = name));
            cx.notify();
            return;
        }
        self.eml_seq += 1;
        let id = format!("{PREFIX}{}", self.eml_seq);
        let raw = Arc::new(bytes);
        let (id2, raw2) = (id.clone(), raw.clone());
        // a big mail with files takes a moment to parse: not on the ui thread
        let parsed = self.rt.spawn_blocking(move || parse(&id2, &raw2));
        cx.spawn(async move |this, cx| {
            let parsed = parsed.await.ok().flatten();
            let _ = this.update(cx, |s, cx| {
                let Some((msg, preset)) = parsed else {
                    s.notice = Some(tr!("{name} is no mail Kopermail can read", name = name));
                    cx.notify();
                    return;
                };
                s.emls.push((id, raw));
                if s.emls.len() > MAX_KEPT {
                    s.emls.remove(0);
                }
                s.show_mail_window(msg, Some(preset), cx);
            });
        })
        .detach();
    }

    /// name and bytes of one file of an open .eml
    pub(crate) fn eml_part(&self, mid: &str, aid: &str) -> Result<(String, Vec<u8>), String> {
        use base64::Engine as _;
        let raw = self
            .emls
            .iter()
            .find(|(id, _)| id == mid)
            .map(|(_, r)| r.clone())
            .ok_or(tr!("the .eml is closed, open it again"))?;
        let v = imapmail::eml_attachment(&raw, aid).ok_or(tr!("that file is not in the .eml"))?;
        let name = v.get("Name").and_then(|n| n.as_str()).unwrap_or("file").to_owned();
        let b64 = v.get("ContentBytes").and_then(|b| b.as_str()).unwrap_or_default();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| e.to_string())?;
        Ok((name, bytes))
    }

    /// Open or save a file of an .eml. A mail in it opens in Kopermail too.
    pub(crate) fn eml_attachment(&mut self, mid: String, info: AttachmentInfo, open: bool, cx: &mut Context<Self>) {
        let (name, bytes) = match self.eml_part(&mid, &info.id) {
            Ok(x) => x,
            Err(e) => {
                self.notice = Some(tr!("{name} could not be opened: {e}", name = info.name, e = e));
                cx.notify();
                return;
            }
        };
        let is_mail = info.content_type.eq_ignore_ascii_case("message/rfc822")
            || name.to_ascii_lowercase().ends_with(".eml");
        if open && is_mail {
            self.open_eml_bytes(name, bytes, cx);
            return;
        }
        if let Some(msg) = mail::attachments::risky_notice(&name).filter(|_| open) {
            self.notice = Some(msg);
            cx.notify();
            return;
        }
        let dir = if open {
            match crate::open_files::dir() {
                Ok(d) => d,
                Err(e) => {
                    self.notice = Some(tr!("Cannot open: {e}", e = e));
                    cx.notify();
                    return;
                }
            }
        } else {
            self.download_dir()
        };
        let task = self
            .rt
            .spawn_blocking(move || mail::attachments::save_to(&dir, &name, &bytes));
        cx.spawn(async move |this, cx| {
            let out = task.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| format!("{e:#}")));
            let _ = this.update(cx, |s, cx| {
                match out {
                    Ok(path) if open => {
                        s.notice = None;
                        cx.open_with_system(&path);
                    }
                    Ok(path) => s.notice = Some(tr!("Saved to {path}", path = path.display())),
                    Err(e) => s.notice = Some(tr!("The file could not be saved: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &[u8] = b"From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Hello there\r\nDate: Tue, 15 Dec 2026 11:51:48 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=XX\r\n\r\n--XX\r\nContent-Type: text/plain\r\n\r\nHi Bob\r\n--XX\r\nContent-Type: text/plain; name=notes.txt\r\nContent-Disposition: attachment; filename=notes.txt\r\n\r\nsome notes\r\n--XX--\r\n";

    #[test]
    fn an_eml_reads_with_its_file() {
        let (msg, pre) = parse("eml:1", MAIL).expect("a mail");
        let (body, files) = (pre.body, pre.files);
        assert_eq!(msg.id, "eml:1");
        assert_eq!(msg.subject, "Hello there");
        let text = body.html.clone().unwrap_or(body.text.clone());
        assert!(text.contains("Hi Bob"), "{text}");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "notes.txt");
    }

    #[test]
    fn paths_and_links() {
        assert!(is_eml("eml:3"));
        assert!(!is_eml("AAMkAG"));
        assert_eq!(percent_decoded("/tmp/a%20b.eml"), "/tmp/a b.eml");
        assert_eq!(path_of_uri("file:///tmp/a%20b.eml"), Some(PathBuf::from("/tmp/a b.eml")));
        assert_eq!(path_of_uri("file://localhost/tmp/a.eml"), Some(PathBuf::from("/tmp/a.eml")));
        assert_eq!(path_of_uri("file://server/share/a.eml"), None);
        assert_eq!(path_of_uri("/tmp/a.eml"), None);
        #[cfg(windows)]
        assert_eq!(path_of_uri("file:///C:/Users/a%20b.eml"), Some(PathBuf::from("C:\\Users\\a b.eml")));
        assert_eq!(percent_decoded("/x%zz"), "/x%zz");
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("Mail one.EML");
        std::fs::write(&f, MAIL).unwrap();
        assert!(eml_path_ok(&f));
        assert!(!eml_path_ok(Path::new("relative.eml")));
        assert!(!eml_path_ok(&dir.path().join("missing.eml")));
        let shown = f.display().to_string().replace(' ', "%20");
        // windows: file:///C:/Users/..., the others file:///tmp/...
        let uri = if cfg!(windows) {
            format!("file:///{}", shown.replace('\\', "/"))
        } else {
            format!("file://{shown}")
        };
        assert_eq!(from_args(["kopermail".into(), "--demo".into(), uri].into_iter()), Some(f.clone()));
        assert_eq!(path_of_link(&link_of(&f)), Some(f));
        assert_eq!(path_of_link("mailto:x@example.com"), None);
    }
}
