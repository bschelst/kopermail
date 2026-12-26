// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The attachments of the open mail (A: save one, or open it with the app of the
//! system) and drafts (e on a mail in Drafts: on in the editor, then sent as that draft).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mail::ComposeKind;
use mail::attachments::AttachmentInfo;
use outlook_core::MessageSummary;
use ratatui::widgets::ListState;

use crate::app::{App, Overlay};
use crate::compose::{self, Job};
use crate::jobs::{Out, shown};
use crate::text;

/// The files of one mail, without the pictures that are in its text.
pub struct Files {
    pub mail: String,
    pub list: Vec<AttachmentInfo>,
}

impl App {
    /// A mail was opened: its attachments come too, when it says it has them.
    pub fn after_open(&mut self, m: &MessageSummary) {
        self.files = None;
        if !m.has_attachments {
            return;
        }
        let id = m.id.clone();
        let Some(e) = self.engine.as_ref().filter(|_| !self.demo) else { return };
        e.job(move |api| async move {
            let result = shown(mail::attachments::list(&api, &id).await);
            Out::Attachments { mail: id, result }
        });
    }

    pub fn got_attachments(&mut self, mail: &str, result: Result<Vec<AttachmentInfo>, String>) {
        if self.reading.as_ref().is_none_or(|r| r.id != mail) {
            return;
        }
        match result {
            Ok(list) => {
                let list: Vec<AttachmentInfo> = list.into_iter().filter(|a| !a.inline).collect();
                self.files = (!list.is_empty()).then(|| Files { mail: mail.to_owned(), list });
            }
            Err(e) => self.status = format!("no attachments: {}", text::one_line(&e)),
        }
    }

    /// A: the list of the files to pick from.
    pub fn open_files(&mut self) {
        let n = self.files.as_ref().map_or(0, |f| f.list.len());
        if n == 0 {
            self.status = if self.reading.is_none() {
                "open a mail first".into()
            } else if self.demo {
                "demo: the made-up mails have no files".into()
            } else {
                "this mail has no attachments".into()
            };
            return;
        }
        let mut state = ListState::default();
        state.select(Some(0));
        self.status = "enter saves in Downloads, o opens it, esc closes".into();
        self.overlay = Some(Overlay::Files { state });
    }

    /// Enter (save) or o (open) on file `i` of the list.
    pub fn take_file(&mut self, i: usize, open: bool) {
        let Some(f) = &self.files else { return };
        let Some(info) = f.list.get(i).cloned() else { return };
        let mail_id = f.mail.clone();
        if let Some(link) = &info.link {
            // a cloud file: its page in the browser, only https
            if open && link.starts_with("https://") {
                self.status = format!("opening {}", text::one_line(&info.name));
                launch(Path::new(link));
            } else {
                self.status = "a file in the cloud: o opens it in the browser".into();
            }
            return;
        }
        if info.is_item {
            self.status = "an attached mail or meeting, open it in the window app".into();
            return;
        }
        // a program or script from a mail is only saved, never started from here
        let open = open && !mail::attachments::is_risky_file(&info.name);
        let dir = if open {
            match scratch() {
                Ok(d) => d,
                Err(e) => {
                    self.status = format!("no private folder to open it from: {e}");
                    return;
                }
            }
        } else {
            downloads()
        };
        let name = text::one_line(&info.name);
        let started = self.run(move |api| async move {
            let result = async {
                let bytes = mail::attachments::download(&api, &mail_id, &info).await?;
                std::fs::create_dir_all(&dir)?;
                mail::attachments::save_to(&dir, &info.name, &bytes)
            }
            .await;
            Out::Saved { result: shown(result), open }
        });
        if started {
            self.status = format!("getting {name}");
        }
    }

    pub fn saved(&mut self, result: Result<PathBuf, String>, open: bool) {
        match result {
            Ok(path) => {
                self.status = format!("saved as {}", path.display());
                if open {
                    launch(&path);
                } else if mail::attachments::is_risky_file(&path.to_string_lossy()) {
                    self.status = format!(
                        "saved as {}, not opened: it can run a program, open it only when you trust it",
                        path.display()
                    );
                }
            }
            Err(e) => self.status = format!("not saved: {}", text::one_line(&e)),
        }
    }

    /// e: a mail in Drafts goes on in the editor.
    pub fn edit_draft(&mut self) {
        if !self.in_folder(&["drafts"], &["drafts", "concepten"]) {
            self.status = "e edits a mail in Drafts".into();
            return;
        }
        let Some(m) = self.current_mail() else { return };
        if self.demo {
            self.status = "demo: drafts are not on a server".into();
            return;
        }
        if self.run(move |api| async move { Out::Draft { result: shown(mail::load_draft(&api, &m.id).await.map(Box::new)) } }) {
            self.status = "getting the draft".into();
        }
    }

    pub fn got_draft(&mut self, result: Result<Box<(mail::Draft, mail::DraftRef)>, String>) {
        let (d, r) = match result {
            Ok(x) => *x,
            Err(e) => {
                self.status = format!("draft not loaded: {}", text::one_line(&e));
                return;
            }
        };
        if self.writing() {
            self.status = "draft not opened, finish this mail first".into();
            return;
        }
        let body = if d.html || d.body.trim_start().starts_with('<') {
            mail::format::html_to_text(&d.body)
        } else {
            d.body.clone()
        };
        let mut t = compose::template(&d.to, &d.cc, &d.subject, None);
        if !d.bcc.is_empty() {
            t = t.replacen("Bcc: \n", &format!("Bcc: {}\n", compose::join_people(&d.bcc)), 1);
        }
        t.push_str(&body);
        self.start_compose(Job { kind: ComposeKind::New, text: t });
        self.draft = Some(r);
    }
}

/// Opens a file or https link with the app of the system, without waiting for it.
pub(crate) fn launch(what: &Path) {
    // windows: explorer gets the path as one argument, no cmd in between that reads
    // & or | in a file name as a command
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let started = Command::new(opener)
        .arg(what)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(e) = started {
        tracing::warn!("{opener} did not start: {e}");
    }
}

/// The home folder. On windows that is USERPROFILE: a HOME there is of git bash or so
/// and can look like /c/Users/x.
pub(crate) fn home() -> Option<PathBuf> {
    let names = if cfg!(windows) { ["USERPROFILE", "HOME"] } else { ["HOME", "USERPROFILE"] };
    names
        .iter()
        .find_map(|v| std::env::var_os(v).filter(|h| !h.is_empty()))
        .map(PathBuf::from)
}

fn downloads() -> PathBuf {
    home().unwrap_or_else(std::env::temp_dir).join("Downloads")
}

/// To open a file: a folder only the user reads. The runtime dir when there is one,
/// else the cache in home; never the shared temp dir where others can be first.
pub(crate) fn scratch() -> std::io::Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| std::io::Error::other("no home folder"))?;
    let dir = base.join("kopermail-open");
    private_dir(&dir)?;
    Ok(dir)
}

/// Makes `dir` with only the user on it, and checks a one that was already there.
#[cfg(unix)]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    // SAFETY: getuid takes nothing and always works
    let me = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != me {
        return Err(std::io::Error::other(format!("{} is not ours", dir.display())));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    // windows: LOCALAPPDATA is already only for the user
    std::fs::create_dir_all(dir)
}

impl App {
    /// H: the html of the mail or its plain text.
    pub fn toggle_plain(&mut self) {
        self.plain = !self.plain;
        let has_html = self.reading.as_ref().is_some_and(|r| r.rich.is_some());
        self.status = match (self.plain, has_html) {
            (_, false) => "this mail is plain text".into(),
            (true, _) => "plain text (H shows the html again)".into(),
            (false, _) => "html (H shows the plain text)".into(),
        };
    }

    /// O: the html of the open mail in the browser. Scripts and pictures from outside
    /// are blocked by a policy on top, so no tracker sees it was opened.
    pub fn open_in_browser(&mut self) {
        let Some(html) = self.reading.as_ref().and_then(|r| r.html.clone()) else {
            self.status = "open a html mail first".into();
            return;
        };
        let result = scratch().and_then(|dir| {
            let path = dir.join(format!("mail-{}.html", std::process::id()));
            let page = format!("{BLOCK_ALL}\n{}", without_meta(&html));
            std::fs::write(&path, page)?;
            mail::attachments::mark_from_internet(&path);
            Ok(path)
        });
        match result {
            Ok(path) => {
                self.status = "opening the mail in the browser".into();
                launch(&path);
            }
            Err(e) => self.status = format!("not opened: {e}"),
        }
    }
}

/// The mail without its <meta> and <base> tags: a meta refresh sends the browser to a
/// other site and the policy on top does not stop that, a base moves every link
fn without_meta(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut from = 0;
    let mut at = 0;
    while let Some(i) = lower[at..].find('<').map(|i| at + i) {
        let rest = &lower[i + 1..];
        let tag = ["meta", "base"].into_iter().find(|t| {
            rest.starts_with(t)
                && rest[t.len()..].chars().next().is_none_or(|c| c.is_ascii_whitespace() || c == '/' || c == '>')
        });
        match tag {
            Some(_) => {
                // till the end of the tag, a tag without end takes the rest
                let end = lower[i..].find('>').map_or(html.len(), |e| i + e + 1);
                // a space in the hole: `<me<meta>ta ...` may not grow together to a new meta
                out.push_str(&html[from..i]);
                out.push(' ');
                from = end;
                at = end;
            }
            None => at = i + 1,
        }
    }
    out.push_str(&html[from..]);
    out
}

/// no script, no frame, no picture or font from the net: only what is in the page. The
/// charset too: the one of the mail went out with its meta tags and the file is utf-8
const BLOCK_ALL: &str = "<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
     img-src data: cid:; style-src 'unsafe-inline'; form-action 'none'\">";

#[cfg(test)]
mod tests {
    use super::without_meta;

    #[test]
    fn meta_and_base_go_out_the_rest_stays() {
        let html = "<HEAD><Meta http-equiv=refresh content=\"0;url=https://x.example\"><base href=x>\
                    <metadata>k</metadata></head><p>é <b>hi</b></p><meta";
        assert_eq!(without_meta(html), "<HEAD>  <metadata>k</metadata></head><p>é <b>hi</b></p> ");
    }

    #[test]
    fn a_cut_meta_does_not_grow_back_together() {
        for html in ["<me<meta>ta http-equiv=refresh>", "<ba<meta>se href=x>", "<<meta>meta http-equiv=refresh>"] {
            let out = without_meta(html).to_ascii_lowercase();
            assert!(!out.contains("<meta") && !out.contains("<base"), "{html} gave {out}");
        }
    }
}
