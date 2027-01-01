// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Storage > Disk usage: "Export backup..." and "Restore from backup...".
//! Export asks if passwords go in (then a passphrase, twice). Restore checks the file,
//! asks the passphrase when it has passwords, shows what changes and asks before it
//! does anything. Keyring work and argon2 run off the ui thread.

use lang::tr;
use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use gpui::{Context, Div, ParentElement as _, Styled as _, div};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex};
use settings::Settings;
use zeroize::{Zeroize as _, Zeroizing};

use super::{Backup, EXT, MAX_FILE, Secret, crypt};
use crate::state::Shell;

/// the local calendar and contacts of a backup, by collection url
type LocalDav = std::collections::BTreeMap<String, dav::CollState>;
use crate::theme::Palette;
use crate::ui;

/// one secret value bigger then this is no password or token
const MAX_SECRET: usize = 16 * 1024;

/// The file only for the user, it may hold locked passwords. First a new temp file in
/// the same folder (0600 on unix, also when the target was there already with other
/// rights), then renamed over the target: never a half written backup.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other(tr!("no file name")))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.tmp", rand::random::<u32>()));
    let tmp = dir.join(tmp_name);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    let done = std::io::Write::write_all(&mut f, bytes)
        .and_then(|()| f.sync_all())
        .and_then(|()| {
            drop(f);
            std::fs::rename(&tmp, path)
        });
    if done.is_err() {
        // the temp file away, the error of the write is the one that counts
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Read the secrets from the keyring, lock them, write the file. Runs on a blocking thread.
fn build_and_write(
    settings: &Settings,
    pass: Option<Zeroizing<String>>,
    local_dav: std::collections::BTreeMap<String, dav::CollState>,
    path: &Path,
) -> Result<String, String> {
    let date = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let (sealed, kept) = match pass {
        Some(pass) => {
            let list: Vec<Secret> = super::secret_names(settings)
                .into_iter()
                .filter_map(|name| {
                    vault::secret_get(&name).map(|value| Secret {
                        name,
                        value: Zeroizing::new(value),
                    })
                })
                .collect();
            let plain = Zeroizing::new(serde_json::to_vec(&list).map_err(|e| e.to_string())?);
            (Some(crypt::seal(&plain, &pass)?), list.len())
        }
        None => (None, 0),
    };
    let mut backup = super::make(settings, &date, sealed);
    let items: usize = local_dav.values().map(|c| c.items.len()).sum();
    backup.local_dav = local_dav;
    let mut bytes = super::to_bytes(&backup)?;
    // too big to read back: then the settings alone, and the user hears it
    let mut too_big = false;
    if bytes.len() as u64 > MAX_FILE && !backup.local_dav.is_empty() {
        backup.local_dav.clear();
        bytes = super::to_bytes(&backup)?;
        too_big = true;
    }
    write_private(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = tr!(
        "Backup saved to {path} ({n} accounts", path = path.display(), n = settings.accounts.len());
    if kept > 0 {
        text.push_str(&tr!(", {kept} passwords locked with the passphrase", kept = kept));
    }
    if items > 0 && !too_big {
        text.push_str(&tr!(", {n} events and contacts on this computer", n = items));
    }
    text.push(')');
    if too_big {
        text.push_str(&tr!(". The calendar and contacts on this computer are bigger than {size} MB and are not in it", size = MAX_FILE >> 20));
    }
    Ok(text)
}

fn read_backup(path: &Path) -> Result<Backup, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE {
        return Err(tr!("the file is bigger than {size} MB, no backup of Kopermail", size = MAX_FILE >> 20));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    super::parse(&bytes)
}

/// the locked secrets back, only the names a backup may hold
fn unlock(sealed: &super::Sealed, pass: &str) -> Result<Vec<Secret>, String> {
    let plain = crypt::open(sealed, pass)?;
    let list: Vec<Secret> = serde_json::from_slice(&plain)
        .map_err(|_| tr!("the passwords in the backup are broken").to_string())?;
    Ok(list
        .into_iter()
        .filter(|s| {
            super::allowed_secret(&s.name) && !s.value.is_empty() && s.value.len() <= MAX_SECRET
        })
        .take(256)
        .collect())
}

/// the id after "kind:" of a keyring name
fn secret_id(name: &str) -> &str {
    name.split_once(':').map(|(_, id)| id).unwrap_or("")
}

impl Shell {
    /// The two rows on the Storage page.
    pub(crate) fn backup_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let buttons = h_flex()
            .gap_2()
            .child(
                Button::new("backup-export")
                    .label(tr!("Export backup..."))
                    .small()
                    .outline()
                    .on_click(cx.listener(|s, _, _, cx| s.export_backup(cx))),
            )
            .child(
                Button::new("backup-restore")
                    .label(tr!("Restore from backup..."))
                    .small()
                    .outline()
                    .on_click(cx.listener(|s, _, _, cx| s.restore_backup(cx))),
            );
        div().child(ui::row(
            tr!("Backup of settings and accounts"),
            Some(tr!("One file with the settings, accounts, rules, signatures and templates. No mail. Passwords only when you lock them with a passphrase.")),
            buttons,
            p,
        ))
    }

    /// a password dialog, opened after this update (the dialog needs the window)
    fn ask_secret_later(
        &mut self,
        title: String,
        text: String,
        yes: &'static str,
        f: impl FnOnce(&mut Shell, String, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let window = self.main_window;
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |s, cx| s.ask_secret(title, text, yes, f, window, cx));
            });
        })
        .detach();
    }

    pub fn export_backup(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some(tr!("Demo mode: no backup is made").into());
            cx.notify();
            return;
        }
        self.ask_choice(
            tr!("Export settings and accounts"),
            tr!("The backup has the settings and the accounts, no mail. Without passwords you type them again after a restore. With passwords they are locked with a passphrase you choose."),
            tr!("Without passwords"),
            tr!("With passwords..."),
            false,
            |s, with, cx| if with { s.ask_backup_passphrase(cx) } else { s.save_backup(None, cx) },
            cx,
        );
    }

    fn ask_backup_passphrase(&mut self, cx: &mut Context<Self>) {
        let text = tr!(
            "At least {n} characters. Keep it well: without it the passwords in the backup can not be read.",
            n = crypt::MIN_PASSPHRASE
        );
        self.ask_secret_later(
            tr!("Passphrase for the passwords").into(),
            text,
            tr!("Next"),
            |s, first, cx| {
                if first.chars().count() < crypt::MIN_PASSPHRASE {
                    s.notice = Some(tr!(
                        "The passphrase needs at least {min} characters, no backup made", min = crypt::MIN_PASSPHRASE));
                    return;
                }
                let first = Zeroizing::new(first);
                s.ask_secret_later(
                    tr!("Type the passphrase again").into(),
                    String::new(),
                    tr!("Export"),
                    move |s, mut second, cx| {
                        let same = *first == second;
                        second.zeroize();
                        if same {
                            s.save_backup(Some(first), cx);
                        } else {
                            s.notice =
                                Some(tr!("The two passphrases are not the same, no backup made").into());
                        }
                    },
                    cx,
                );
            },
            cx,
        );
    }

    fn save_backup(&mut self, pass: Option<Zeroizing<String>>, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let local_dav = self.dav_local_copies();
        let name = format!(
            "kopermail-backup-{}.{EXT}",
            chrono::Local::now().format("%Y-%m-%d")
        );
        let target = cx.prompt_for_new_path(&self.download_dir(), Some(&name));
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let out = rt
                .spawn_blocking(move || build_and_write(&settings, pass, local_dav, &path))
                .await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match out {
                    Ok(Ok(text)) => text,
                    Ok(Err(e)) => tr!("No backup made: {e}", e = e),
                    Err(e) => tr!("The backup crashed: {e}", e = e),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restore_backup(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some(tr!("Demo mode: nothing is restored").into());
            cx.notify();
            return;
        }
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Restore").into()),
        });
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path): Option<PathBuf> = paths.into_iter().next() else {
                return;
            };
            let read = rt
                .spawn_blocking(move || read_backup(&path))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            let _ = this.update(cx, |s, cx| match read {
                Ok(b) => s.restore_loaded(b, cx),
                Err(e) => {
                    s.notice = Some(tr!("Not restored: {e}", e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn restore_loaded(&mut self, b: Backup, cx: &mut Context<Self>) {
        if b.secrets.is_none() {
            return self.confirm_restore(b.settings, b.local_dav, Vec::new(), cx);
        }
        self.ask_choice(
            tr!("This backup has passwords"),
            tr!("They are locked with a passphrase. Type it to put them back in the system keyring, or go on without them."),
            tr!("Without passwords"),
            tr!("Type passphrase..."),
            false,
            move |s, with, cx| {
                let b = b.clone();
                if with {
                    s.ask_secret_later(tr!("Passphrase of the backup").into(), String::new(), tr!("Open"), move |s, pass, cx| s.unlock_then_confirm(b, pass, cx), cx);
                } else {
                    s.confirm_restore(b.settings, b.local_dav, Vec::new(), cx);
                }
            },
            cx,
        );
    }

    fn unlock_then_confirm(&mut self, b: Backup, pass: String, cx: &mut Context<Self>) {
        let Some(sealed) = b.secrets.clone() else {
            return;
        };
        let pass = Zeroizing::new(pass);
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let got = rt
                .spawn_blocking(move || unlock(&sealed, &pass))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            let _ = this.update(cx, |s, cx| match got {
                Ok(secrets) => s.confirm_restore(b.settings, b.local_dav, secrets, cx),
                Err(e) => {
                    s.notice = Some(tr!("Not restored: {e}", e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// first look which keyring names of incoming gateways, assistants, accounts and
    /// servers are taken here (off the ui thread), those never come in
    fn confirm_restore(&mut self, from: Settings, local: LocalDav, secrets: Vec<Secret>, cx: &mut Context<Self>) {
        let names = super::guarded_names(&self.settings, &from);
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let taken = rt
                .spawn_blocking(move || {
                    names
                        .into_iter()
                        .filter(|n| vault::secret_get(n).map(Zeroizing::new).is_some())
                        .collect::<HashSet<String>>()
                })
                .await;
            let _ = this.update(cx, |s, cx| match taken {
                Ok(taken) => s.confirm_with(from, local, secrets, taken, cx),
                // without the look in the keyring no restore, else a gateway could come in
                Err(e) => {
                    s.notice = Some(tr!("Not restored: {e}", e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn confirm_with(
        &mut self,
        from: Settings,
        local: LocalDav,
        secrets: Vec<Secret>,
        taken: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        let (_, plan) = super::merge(&self.settings, &from, &taken);
        // only for accounts that come in, a password of here is never written over
        let new_ids: HashSet<&str> = plan.new.iter().map(|(id, _)| id.as_str()).collect();
        // from the plan: a server left out (old password here) gets no secret either
        let new_dav: HashSet<&str> = plan.new_dav.iter().map(|(id, _)| id.as_str()).collect();
        let secrets: Vec<Secret> = secrets
            .into_iter()
            .filter(|s| {
                if s.name.starts_with("dav-password:") {
                    new_dav.contains(secret_id(&s.name))
                } else {
                    new_ids.contains(secret_id(&s.name))
                }
            })
            .collect();
        let text = super::plan_text(&plan, !secrets.is_empty());
        self.ask(
            tr!("Restore this backup?"),
            text,
            tr!("Restore"),
            false,
            move |s, cx| s.apply_restore(from, local, secrets, taken, cx),
            cx,
        );
    }

    fn apply_restore(
        &mut self,
        from: Settings,
        local: LocalDav,
        secrets: Vec<Secret>,
        taken: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let stored = rt
                .spawn_blocking(move || {
                    let mut ok = HashSet::new();
                    for s in secrets {
                        match vault::secret_set(&s.name, &s.value) {
                            Ok(()) => {
                                ok.insert(s.name.clone());
                            }
                            Err(e) => tracing::warn!("restore: {} not in the keyring: {e}", s.name),
                        }
                    }
                    ok
                })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |s, cx| {
                // the settings of now in a copy first: the restore takes rules,
                // signatures and templates of the backup, the ones of now are gone else
                let kept = ::settings::keep_copy(&s.paths.settings, "before-restore");
                if let Err(e) = &kept {
                    tracing::warn!("restore: the settings of now are not copied: {e}");
                }
                // merged in the change self: update_settings takes a settings.json that
                // was changed outside the app first, that one is the "here" then
                let mut done = None;
                s.update_settings(
                    |st| {
                        let (merged, plan) = super::merge(st, &from, &taken);
                        let targets = super::local_targets(&merged, &from);
                        *st = merged;
                        done = Some((plan, targets));
                    },
                    cx,
                );
                let Some((plan, targets)) = done else {
                    return;
                };
                // after the settings: the backup can have an other language
                let need = super::still_needed(&s.settings, &plan, &stored);
                // the events and contacts on this computer, into the local account here
                let added = s.dav_restore_local(&targets, &local, cx);
                let mut text = tr!("Backup restored, {n} new account(s)", n = plan.new.len());
                if added > 0 {
                    text.push_str(&tr!(", {n} events and contacts on this computer", n = added));
                }
                if let Ok(copy) = &kept {
                    text.push_str(&tr!(". Your settings before it are in {path}", path = copy.display()));
                }
                if !plan.new.is_empty() {
                    text.push_str(tr!(", restart Kopermail to open them"));
                }
                if !need.is_empty() {
                    text.push_str(&tr!(". Still needed: {what}", what = need.join("; ")));
                }
                s.notice = Some(text);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::write_private;

    #[test]
    fn write_private_replaces_the_file_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.kmbackup");
        std::fs::write(&path, b"old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "also a file that was there gets 0600");
        }
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 1, "no temp file left");
    }

    #[test]
    fn write_private_cleans_up_on_error() {
        let dir = tempfile::tempdir().unwrap();
        // a folder is in the way: the rename fails, the temp file must go
        let path = dir.path().join("in-the-way");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("x"), b"x").unwrap();
        assert!(write_private(&path, b"new").is_err());
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 1, "only the folder, no temp file");
        assert!(write_private(&dir.path().join("no/such/dir/b"), b"x").is_err());
    }
}
