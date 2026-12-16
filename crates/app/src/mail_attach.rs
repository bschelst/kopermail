// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mails dragged from the list onto a mail that is being written: each one comes in
//! as a .eml attachment, like outlook does it with a dragged mail.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{Context, WeakEntity};

use crate::compose::ComposeView;
use crate::state::Shell;

/// more at once is likely a mistake, the bar of the mail gets to full anyway
const MAX_DRAGGED: usize = 20;
/// the files only live till the upload read them, after a day they can go
const KEEP_FOR: Duration = Duration::from_secs(24 * 60 * 60);

impl Shell {
    /// Fetch the mime of each mail and give it as file to the mail being written.
    pub(crate) fn attach_mails(
        &mut self,
        ids: &[String],
        to: WeakEntity<ComposeView>,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        if ids.len() > MAX_DRAGGED {
            self.notice = Some(format!("Attach at most {MAX_DRAGGED} mails at once"));
            cx.notify();
            return;
        }
        let Some(dir) = drop_dir() else {
            self.notice = Some("Attaching mails: no place to keep them".into());
            cx.notify();
            return;
        };
        for (n, id) in ids.iter().enumerate() {
            if self.demo {
                self.attach_demo_mail(id, dir.join(n.to_string()), to.clone(), cx);
                continue;
            }
            // in All inboxes the mail can be from a other account, its own session then
            let handle = match self.other_owner(id) {
                Some(owner) => self.handle_for(&owner),
                None => self.handle.clone(),
            };
            let Some(handle) = handle else {
                self.notice = Some("Attaching mails: sign in first".into());
                continue;
            };
            // search results are not in messages, look in what the list shows first
            let subject = self
                .visible_messages()
                .iter()
                .chain(self.messages.iter())
                .find(|m| &m.id == id)
                .map(|m| m.subject.clone())
                .unwrap_or_default();
            let name = crate::compose::eml_file_name(&subject);
            // a folder per mail: two with the same subject fetched at once cannot
            // pick the same free name
            let (id, dir, to) = (crate::row_owner::real_id(id).to_owned(), dir.join(n.to_string()), to.clone());
            self.server_via(
                handle,
                "Attaching mail",
                move |h| async move {
                    let text = mail::folders::mime(&h, &id).await?;
                    if text.len() > mail::MAX_TOTAL_ATTACHMENT_BYTES {
                        anyhow::bail!("the mail is too big to attach");
                    }
                    tokio::task::spawn_blocking(move || {
                        make_private(&dir)?;
                        mail::attachments::save_to(&dir, &name, text.as_bytes())
                    })
                    .await?
                },
                move |_, path: PathBuf, cx| Self::give_mail(path, to, cx),
                cx,
            );
        }
        cx.notify();
    }

    /// The .eml goes in the mail being written, and the main window says so: in the list
    /// you do not see that mail, the same one was dropped three times.
    fn give_mail(path: PathBuf, to: WeakEntity<ComposeView>, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        // not inside this update of the shell, the mail may read the shell
        cx.defer(move |cx| {
            // closed meanwhile: the file stays behind till forget_old
            let title = to.update(cx, |v, cx| {
                v.attach_paths(vec![path], cx);
                v.tab_title(cx)
            });
            let _ = me.update(cx, |s, cx| {
                s.notice = Some(match title {
                    Ok(t) => format!("Attached to the new mail: {t}"),
                    Err(_) => "Not attached, that mail is closed".to_owned(),
                });
                cx.notify();
            });
        });
    }

    /// The demo has no server: a small .eml made of what it shows.
    fn attach_demo_mail(&mut self, id: &str, dir: PathBuf, to: WeakEntity<ComposeView>, cx: &mut Context<Self>) {
        let Some(m) = self.visible_messages().iter().find(|m| m.id == id).cloned() else { return };
        let text = crate::demo::body_for(&m).text;
        let raw = format!("From: {}\r\nSubject: {}\r\n\r\n{text}", m.from, m.subject);
        let name = crate::compose::eml_file_name(&m.subject);
        let saved = make_private(&dir).and_then(|()| mail::attachments::save_to(&dir, &name, raw.as_bytes()));
        match saved {
            Ok(path) => Self::give_mail(path, to, cx),
            Err(e) => self.notice = Some(format!("Attaching mail: {e:#}")),
        }
    }
}

/// A fresh folder for this drop, so the file keeps the subject as its name (two
/// drops of the same mail do not become "x (2).eml"). Old drops are cleaned here.
fn drop_dir() -> Option<PathBuf> {
    let base = settings::project_dirs().ok()?.cache_dir().join("dragged-mails");
    forget_old(&base);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    Some(base.join(format!("{}-{}", now.as_millis(), std::process::id())))
}

/// Only for this user: mails sit here as plain files for a while.
fn make_private(dir: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

fn forget_old(base: &Path) {
    let Ok(list) = std::fs::read_dir(base) else {
        return;
    };
    for e in list.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > KEEP_FOR);
        // only our own folders, never follow a link out of here
        if old && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}
