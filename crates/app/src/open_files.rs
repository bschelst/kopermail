// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The folder for attachments that open in an other program. They are plain files there,
//! outside the encrypted cache, so the folder is only for this user and does not keep
//! them for ever.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// counted from the last change: a document that is still worked on stays. Longer than the
/// dragged mails, people do type in a document they opened from a mail
const KEEP_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// a print page is read by the browser at once, after this it is not needed
const KEEP_PRINT: Duration = Duration::from_secs(10 * 60);

fn print_base() -> anyhow::Result<PathBuf> {
    Ok(settings::project_dirs()?.cache_dir().join("print"))
}

/// A page for the print dialog of the browser: readable for this user only.
pub(crate) fn write_print(name: &str, page: &str) -> anyhow::Result<PathBuf> {
    let dir = print_base()?;
    make_private(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, page)?;
    Ok(path)
}

/// The print pages go after a while, a mail that was encrypted can be in it.
pub(crate) async fn forget_print_later() {
    tokio::time::sleep(KEEP_PRINT + Duration::from_secs(5)).await;
    clean_print(KEEP_PRINT);
}

fn clean_print(keep: Duration) {
    match print_base() {
        Ok(dir) => forget_old(&dir, keep),
        Err(e) => tracing::debug!("old print pages not looked at: {e:#}"),
    }
}

fn base() -> anyhow::Result<PathBuf> {
    Ok(settings::project_dirs()?.cache_dir().join("attachments"))
}

/// The folder, made private, without the old files.
pub(crate) fn dir() -> anyhow::Result<PathBuf> {
    let dir = base()?;
    make_private(&dir)?;
    forget_old(&dir, KEEP_FOR);
    Ok(dir)
}

/// At the start: the old ones go, also when no attachment is opened any more after this.
pub(crate) fn clean() {
    clean_print(KEEP_PRINT);
    match base() {
        Ok(dir) => forget_old(&dir, KEEP_FOR),
        Err(e) => tracing::debug!("old opened attachments not looked at: {e:#}"),
    }
}

/// Everything out: the cache is cleared or an account is removed.
pub(crate) fn clear() {
    clean_print(Duration::ZERO);
    match base() {
        Ok(dir) => forget_old(&dir, Duration::ZERO),
        Err(e) => tracing::warn!("opened attachments not removed: {e:#}"),
    }
}

/// Only for this user, also when an older version made it for everybody.
pub(crate) fn make_private(dir: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        // a link in its place would open an other folder up or down
        anyhow::ensure!(!dir.symlink_metadata()?.is_symlink(), "{} is a link", dir.display());
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

fn forget_old(dir: &Path, keep: Duration) {
    // never through a link out of here
    if dir.symlink_metadata().map_or(true, |m| !m.is_dir()) {
        return;
    }
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for e in list.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let age = meta.modified().ok().and_then(|t| t.elapsed().ok());
        let old = keep.is_zero() || age.is_some_and(|a| a > keep);
        // the app only puts files here. On windows one that is open stays till next time
        if old
            && !meta.is_dir()
            && let Err(err) = std::fs::remove_file(e.path())
        {
            tracing::info!("an opened attachment could not be removed now: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_files_go_and_new_ones_stay_till_the_cache_is_cleared() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("attachments");
        make_private(&dir).unwrap();
        for name in ["old.pdf", "new.pdf"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let long_ago = std::time::SystemTime::now() - KEEP_FOR - Duration::from_secs(60);
        let f = std::fs::File::options().write(true).open(dir.join("old.pdf")).unwrap();
        f.set_modified(long_ago).unwrap();
        drop(f);
        forget_old(&dir, KEEP_FOR);
        assert!(!dir.join("old.pdf").exists() && dir.join("new.pdf").exists());
        forget_old(&dir, Duration::ZERO);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_is_only_for_this_user() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("attachments");
        // as an older version left it
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        make_private(&dir).unwrap();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    }
}
