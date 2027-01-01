// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A whole account (or shared mailbox) "Available offline": every folder, also the
//! ones that come later. Stored as the account id, not as a copied folder list.

use lang::tr;
use std::path::Path;

use gpui::{Context, WeakEntity};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::PopupMenuItem;

use super::{GUESS_MAIL_BYTES, thousands};
use crate::settings::human_size;
use crate::state::Shell;

/// no more folders than this are looked at for the average, a guess is a guess
const MAX_FOLDERS_ASKED: usize = 500;

/// What a whole account will take on this computer, roughly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Estimate {
    pub bytes: u64,
    pub mails: u64,
    /// the size came from the server (the mailbox size), not from counts
    pub from_server: bool,
}

/// The server size when it is known, else per folder its count times its average
/// mail size (or a default average when the cache has none for it).
pub(crate) fn estimate(server_bytes: Option<u64>, folders: &[(u64, Option<u64>)]) -> Estimate {
    let mails = folders
        .iter()
        .fold(0u64, |sum, (total, _)| sum.saturating_add(*total));
    if let Some(bytes) = server_bytes.filter(|b| *b > 0) {
        return Estimate {
            bytes,
            mails,
            from_server: true,
        };
    }
    let bytes = folders.iter().fold(0u64, |sum, (total, avg)| {
        sum.saturating_add(total.saturating_mul(avg.unwrap_or(GUESS_MAIL_BYTES)))
    });
    Estimate {
        bytes,
        mails,
        from_server: false,
    }
}

/// More than the free disk: worth a warning. Unknown free space never warns.
pub(crate) fn too_big(est: &Estimate, free: Option<u64>) -> bool {
    free.is_some_and(|f| est.bytes > f)
}

/// The text of the question before a whole account goes offline.
pub(crate) fn confirm_text(name: &str, est: &Estimate, free: Option<u64>) -> String {
    let how = if est.from_server {
        tr!("the mailbox size the server gave").to_owned()
    } else {
        tr!(
            "{mails} mails times an average mail size",
            mails = thousands(est.mails)
        )
    };
    let free_text = match free {
        Some(f) => tr!("Free on this disk: {size}.", size = human_size(f)),
        None => tr!("The free space on this disk is not known.").to_owned(),
    };
    // no counts yet (folders not synced): say so, "about 0 B" reads like it is free
    let size = if est.bytes == 0 {
        tr!("Estimate: not known yet, the folders have no counts.").to_owned()
    } else {
        tr!("Estimate: about {size} ({how}).", size = human_size(est.bytes), how = how)
    };
    let mut text = tr!(
        "Every folder of \"{name}\" is kept whole on this computer, also folders that \
         come later. {size} {free}",
        name = name,
        size = size,
        free = free_text
    );
    if too_big(est, free) {
        text.push_str(
            tr!(" Warning: that is more than the free space, the disk can run full. \
             Make room first, or turn on single folders instead."),
        );
    } else {
        text.push_str(tr!(" It downloads in the background, reading and sending stay fast."));
    }
    text
}

/// Free bytes for this user on the disk of `path`. None when it can not be asked.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // the field types differ per unix
pub(crate) fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt as _;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: c is a valid nul terminated path and st is a buffer of the right type,
    // statvfs only writes into it
    let rc = unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: statvfs gave 0, so it filled st completly
    let st = unsafe { st.assume_init() };
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

/// windows: the bytes free for this user (quota counted) on the disk of the folder
#[cfg(windows)]
pub(crate) fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // a nul in the path would cut it off, then it asks a other folder
    if wide[..wide.len() - 1].contains(&0) {
        return None;
    }
    let mut free: u64 = 0;
    // SAFETY: wide is a nul ended utf-16 path, free a u64 it writes, the totals may be null
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn free_space(_path: &Path) -> Option<u64> {
    None
}

/// The "Available offline" item for the menu of an account.
pub(crate) fn account_offline_item(
    this: WeakEntity<Shell>,
    account: String,
    on: bool,
) -> PopupMenuItem {
    // like the folder item: the check only shows without an icon
    let item = PopupMenuItem::new(tr!("Available offline"));
    let item = if on { item } else { item.icon(IconName::CloudDownload) };
    item.checked(on).on_click(move |_, _, cx| {
        let _ = this.update(cx, |s, cx| {
            s.toggle_account_offline(account.clone(), cx);
            cx.notify();
        });
    })
}

impl Shell {
    pub(crate) fn account_offline(&self, account: &str) -> bool {
        self.settings.storage.account_offline(account)
    }

    /// The folders of an account as it has them now.
    fn folders_of_account(&self, account: &str) -> Vec<outlook_core::Folder> {
        if account == self.active_id {
            return self.folders.clone();
        }
        self.others
            .iter()
            .find(|o| o.id == account)
            .map(|o| o.folders.clone())
            .unwrap_or_default()
    }

    /// Every folder that is offline for an account: all of them for a whole account
    /// (also new ones), else the ones turned on one by one.
    pub(crate) fn offline_folder_ids(&self, account: &str) -> Vec<String> {
        let mut ids = self.settings.storage.offline_of(account);
        if self.account_offline(account) {
            for f in self.folders_of_account(account) {
                if !ids.contains(&f.id) {
                    ids.push(f.id);
                }
            }
        }
        ids
    }

    /// The disk estimate for a whole account.
    fn account_estimate(&self, account: &str) -> Estimate {
        let server = self
            .stats
            .sizes
            .get(account)
            .copied()
            .flatten()
            .map(|s| s.used);
        let folders = self.folders_of_account(account);
        let store = self.account_parts(account).map(|(st, _)| st);
        let rows: Vec<(u64, Option<u64>)> = folders
            .iter()
            .take(MAX_FOLDERS_ASKED)
            .map(|f| {
                let avg = store
                    .as_ref()
                    .and_then(|st| st.lock().ok()?.average_size(&f.id).ok().flatten());
                (u64::from(f.total), avg)
            })
            .collect();
        estimate(server, &rows)
    }

    /// The account menu and the edit form: on asks first (with the disk estimate),
    /// off asks too, the downloaded mail goes with it.
    pub(crate) fn toggle_account_offline(&mut self, account: String, cx: &mut Context<Self>) {
        if self.account_offline(&account) {
            let title = tr!("Stop keeping {name} offline?", name = self.account_name(&account));
            let text = self.offline_off_text();
            self.ask(
                title,
                text,
                tr!("Turn off"),
                false,
                move |s, cx| s.account_offline_off(account, cx),
                cx,
            );
            return;
        }
        let est = self.account_estimate(&account);
        let free = self
            .paths
            .database
            .parent()
            .and_then(free_space);
        let name = self.account_name(&account);
        let text = confirm_text(&name, &est, free);
        let danger = too_big(&est, free);
        self.ask(
            tr!("Make this account available offline?"),
            text,
            tr!("Download all"),
            danger,
            move |s, cx| s.account_offline_on(account, cx),
            cx,
        );
    }

    fn account_offline_on(&mut self, account: String, cx: &mut Context<Self>) {
        let a = account.clone();
        self.update_settings(move |st| st.storage.set_account_offline(&a, true), cx);
        tracing::info!("whole account available offline");
        self.notice = Some(tr!("Available offline: the account fills in the background").into());
        self.fill_offline_folders(&account, cx);
        cx.notify();
    }

    fn account_offline_off(&mut self, account: String, cx: &mut Context<Self>) {
        let a = account.clone();
        self.update_settings(move |st| st.storage.set_account_offline(&a, false), cx);
        // the user saw it go missing once, the log says now when it was turned off
        tracing::info!("whole account no longer available offline");
        // the folders turned on one by one stay, the rest goes back to normal
        let gone: Vec<String> = self
            .folders_of_account(&account)
            .into_iter()
            .map(|f| f.id)
            .filter(|f| !self.settings.storage.folder_offline(&account, f))
            .collect();
        let fills = gone.iter().filter_map(|f| self.stop_offline(&account, f)).collect();
        self.notice = Some(tr!("The account is no longer available offline").into());
        self.clean_after_offline(&account, gone, fills, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_size_wins_over_the_counts() {
        let e = estimate(Some(5_000), &[(10, Some(100)), (5, None)]);
        assert_eq!(e, Estimate { bytes: 5_000, mails: 15, from_server: true });
    }

    #[test]
    fn without_a_server_size_counts_times_an_average() {
        let e = estimate(None, &[(10, Some(100)), (2, None)]);
        assert_eq!(e.bytes, 1000 + 2 * GUESS_MAIL_BYTES);
        assert!(!e.from_server);
        // a zero from the server is no size
        assert!(!estimate(Some(0), &[(1, None)]).from_server);
        // no overflow on silly numbers
        assert_eq!(estimate(None, &[(u64::MAX, Some(9)), (5, None)]).bytes, u64::MAX);
    }

    #[test]
    fn warns_only_when_it_does_not_fit() {
        let e = estimate(Some(2_000_000), &[]);
        assert!(too_big(&e, Some(1_000)));
        assert!(!too_big(&e, Some(3_000_000)));
        assert!(!too_big(&e, None));
        let t = confirm_text("Work", &e, Some(1_000));
        assert!(t.contains("Warning"));
        assert!(t.contains("Estimate"));
        assert!(t.contains("Free on this disk"));
        let t = confirm_text("Work", &e, None);
        assert!(!t.contains("Warning"));
        assert!(t.contains("not known"));
    }

    #[test]
    fn counts_are_named_when_there_is_no_server_size() {
        let e = estimate(None, &[(1_500, None)]);
        assert!(confirm_text("Work", &e, Some(u64::MAX)).contains("1,500 mails"));
    }

    #[cfg(windows)]
    #[test]
    fn free_space_on_windows() {
        assert!(free_space(&std::env::temp_dir()).is_some_and(|n| n > 0));
        assert!(free_space(Path::new(r"Q:\no\such\folder\here")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn free_space_of_a_real_folder() {
        assert!(free_space(Path::new("/")).is_some());
        assert!(free_space(Path::new("/no/such/folder/here")).is_none());
    }
}
