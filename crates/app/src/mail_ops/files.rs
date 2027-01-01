// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Attachments and mails to disk, and links out of a mail.

use lang::tr;
use super::*;

/// The key of one attachment of one mail in the saved list. With the account in it: two
/// accounts can have the same mail id, and a save can be ready after a switch.
pub(crate) fn saved_key(account: &str, message_id: &str, attachment_id: &str) -> String {
    format!("{account}\u{1f}{message_id}:{attachment_id}")
}

/// The Save button of an attachment, it shows what happened: saving, then saved with
/// a click that opens the file.
pub(crate) fn save_state(
    shell: &Shell,
    account: &str,
    message_id: &str,
    attachment_id: &str,
) -> (Option<PathBuf>, bool) {
    let key = saved_key(account, message_id, attachment_id);
    (
        shell.saved_files.get(&key).cloned(),
        shell.saving_files.contains(&key),
    )
}

impl Shell {
    pub fn download_dir(&self) -> PathBuf {
        self.settings
            .mail
            .download_dir
            .clone()
            .or_else(|| directories::UserDirs::new().and_then(|d| d.download_dir().map(Into::into)))
            .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()))
            .unwrap_or_else(std::env::temp_dir)
    }

    /// Save an attachment of any message, a mail window uses this for its own mail.
    pub fn save_attachment_of(
        &mut self,
        account: &str,
        mid: String,
        info: AttachmentInfo,
        cx: &mut Context<Self>,
    ) {
        if mid.starts_with(pstmail::FOLDER_PREFIX) {
            self.pst_attachment(mid, info.id, false, cx);
            return;
        }
        if crate::eml_open::is_eml(&mid) {
            self.eml_attachment(mid, info, false, cx);
            return;
        }
        let Some((store, handle)) = self.file_parts(account, &mid) else {
            return self.file_not_ours(cx);
        };
        let dir = self.download_dir();
        let name = info.name.clone();
        let key = saved_key(account, &mid, &info.id);
        self.saving_files.insert(key.clone());
        self.notice = Some(tr!("Saving {name}...", name = name));
        cx.notify();
        if let Some(bytes) = mail::offline::cached_file(&store, &mid, &info.id) {
            self.save_kept(dir, info.name.clone(), bytes, Some(key), cx);
            return;
        }
        let Some(handle) = handle.filter(|_| !self.demo) else {
            self.saving_files.remove(&key);
            self.notice = Some(tr!("Could not save {name}: sign in to the account of this mail first", name = name));
            return;
        };
        let failed = key.clone();
        self.server_via_or(
            handle,
            tr!("Saving the attachment"),
            move |h| async move {
                let bytes = mail::attachments::download(&h, &mid, &info).await?;
                tokio::task::spawn_blocking(move || {
                    mail::attachments::save_to(&dir, &info.name, &bytes)
                })
                .await?
            },
            move |shell, path: PathBuf, cx| {
                shell.notice = Some(tr!("Saved to {path}", path = path.display()));
                shell.saving_files.remove(&key);
                shell.saved_files.insert(key, path);
                cx.notify();
            },
            // else the card stays on "saving" for ever
            move |shell, _| {
                shell.saving_files.remove(&failed);
            },
            cx,
        );
    }

    /// Open an attachment with the program of the system, like outlook: downloaded
    /// into the cache of the app (not Downloads), then opened. Files that can run code
    /// never open this way, those can only be saved.
    pub fn open_attachment_of(
        &mut self,
        account: &str,
        mid: String,
        info: AttachmentInfo,
        cx: &mut Context<Self>,
    ) {
        if crate::eml_open::is_eml(&mid) {
            self.eml_attachment(mid, info, true, cx);
            return;
        }
        // an attached mail has no file name with an extension, it is no program:
        // it is fetched as a .eml and opened like that
        if info.is_item && !mid.starts_with(pstmail::FOLDER_PREFIX) {
            self.open_attached_item(account, mid, info, cx);
            return;
        }
        if mid.starts_with(pstmail::FOLDER_PREFIX) && !is_risky_file(&info.name) {
            self.pst_attachment(mid, info.id, true, cx);
            return;
        }
        if let Some(msg) = mail::attachments::risky_notice(&info.name) {
            self.notice = Some(msg);
            cx.notify();
            return;
        }
        if let Some(bytes) = self.held_files.get(&mid) {
            self.open_held_file(info.name, bytes, cx);
            return;
        }
        let Some((store, handle)) = self.file_parts(account, &mid) else {
            return self.file_not_ours(cx);
        };
        let dir = match crate::open_files::dir() {
            Ok(d) => d,
            Err(e) => {
                self.notice = Some(tr!("Cannot open: {e}", e = e));
                return;
            }
        };
        self.notice = Some(tr!("Opening {name}...", name = info.name));
        cx.notify();
        if let Some(bytes) = mail::offline::cached_file(&store, &mid, &info.id) {
            self.save_kept(dir, info.name.clone(), bytes, None, cx);
            return;
        }
        self.server_of(
            handle,
            tr!("Opening the attachment"),
            move |h| async move {
                let bytes = mail::attachments::download(&h, &mid, &info).await?;
                tokio::task::spawn_blocking(move || {
                    mail::attachments::save_to(&dir, &info.name, &bytes)
                })
                .await?
            },
            |shell, path: PathBuf, cx| {
                shell.notice = None;
                cx.open_with_system(&path);
            },
            cx,
        );
    }

    fn file_not_ours(&mut self, cx: &mut Context<Self>) {
        self.notice = Some(lang::text(crate::row_owner::ACCOUNT_GONE).into());
        cx.notify();
    }

    /// An attached mail: its MIME from the server, shown in a mail window of Kopermail
    /// (no outside program needed, there was none for .eml on some systems).
    fn open_attached_item(&mut self, account: &str, mid: String, info: AttachmentInfo, cx: &mut Context<Self>) {
        let Some((_, handle)) = self.file_parts(account, &mid) else {
            return self.file_not_ours(cx);
        };
        self.notice = Some(tr!("Opening {name}...", name = info.name));
        cx.notify();
        let name = crate::compose::eml_file_name(&info.name);
        self.server_of(
            handle,
            tr!("Opening the attached mail"),
            move |h| async move { mail::attachments::item_mime(&h, &mid, &info).await },
            move |shell, mime: String, cx| {
                shell.notice = None;
                shell.open_eml_bytes(name, mime.into_bytes(), cx);
            },
            cx,
        );
    }

    /// An attachment of an offline folder, from the cache: saved (`key` set) or
    /// written to the cache folder and opened.
    pub(crate) fn save_kept(
        &mut self,
        dir: PathBuf,
        name: String,
        bytes: Vec<u8>,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let task = self
            .rt
            .spawn_blocking(move || mail::attachments::save_to(&dir, &name, &bytes));
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                if let Some(key) = &key {
                    shell.saving_files.remove(key);
                }
                match out {
                    Ok(Ok(path)) => match key {
                        Some(key) => {
                            shell.notice = Some(tr!("Saved to {path}", path = path.display()));
                            shell.saved_files.insert(key, path);
                        }
                        None => {
                            shell.notice = None;
                            cx.open_with_system(&path);
                        }
                    },
                    Ok(Err(e)) => shell.notice = Some(tr!("Saving failed: {e}", e = format!("{:#}", e))),
                    Err(e) => {
                        tracing::error!("saving crashed: {e}");
                        shell.notice = Some(tr!("Saving stopped on an error in the app").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_as_eml(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            return;
        };
        let dir = self.download_dir();
        let name = format!(
            "{}.eml",
            if m.subject.trim().is_empty() {
                "mail"
            } else {
                m.subject.trim()
            }
        );
        self.server(
            tr!("Saving as .eml"),
            move |h| async move {
                let text = mail::folders::mime(&h, &m.id).await?;
                tokio::task::spawn_blocking(move || {
                    mail::attachments::save_to(&dir, &name, text.as_bytes())
                })
                .await?
            },
            |shell, path: PathBuf, _| shell.notice = Some(tr!("Saved to {path}", path = path.display())),
            cx,
        );
    }

    /// Only links that passed format::safe_link get here. A meeting is of the open
    /// account.
    pub fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        let account = self.active_id.clone();
        self.open_link_of(url, &account, cx);
    }

    /// The same, for a link of an other account (a meeting in the combined calendar):
    /// Rusty Teams gets the Teams account of that one.
    pub fn open_link_of(&mut self, url: &str, account: &str, cx: &mut Context<Self>) {
        // tracker protection: utm_ and click ids out before the browser sees it
        let url = if self.settings.privacy.clean_links {
            mail::trackers::clean_link(url)
        } else {
            url.to_owned()
        };
        let Some(u) = mail::format::safe_link(&url) else {
            self.notice = Some(tr!("That link was blocked").into());
            cx.notify();
            return;
        };
        // a teams meeting goes where the setting says
        let teams = settings::teams_account_of(&self.settings.general.teams_accounts, account)
            .map(str::to_owned);
        let how = self.settings.general.teams_meetings;
        let program = self.settings.general.teams_program.as_deref();
        if let Some(line) = crate::teams_app::open(&u, how, program, teams.as_deref(), cx) {
            self.notice = Some(line);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::saved_key;

    #[test]
    fn a_saved_file_belongs_to_one_account() {
        let key = |account| saved_key(account, "m.cG9w.1.5", "1");
        assert_ne!(key("acc1"), key("acc2"));
    }
}
