// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a import left in `<data dir>/import-tmp` (the app was killed or crashed in the
//! middle) goes away at the start. Only that folder, and only when it is a real folder:
//! a symlink there is left alone, never followed.

use std::path::{Path, PathBuf};

/// the folder the imports unpack in, under the data dir
pub(crate) const TMP_DIR: &str = "import-tmp";
/// the one of the last run, moved here at the start and wiped on a own thread
const OLD_DIR: &str = "import-tmp-old";

/// a folder, not a symlink to one (symlink_metadata does not follow it)
fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir())
}

/// Move import-tmp aside right now (one rename, fast), so a import started just after
/// this gets a empty folder, then wipe it on a background thread.
pub(crate) fn wipe_at_start(data: &Path) {
    let tmp = data.join(TMP_DIR);
    let old = data.join(OLD_DIR);
    if real_dir(&tmp)
        && !real_dir(&old)
        && let Err(e) = std::fs::rename(&tmp, &old)
    {
        tracing::warn!("import-tmp not moved aside: {e}");
    }
    let started = std::thread::Builder::new()
        .name("import-tmp-wipe".into())
        .spawn(move || wipe(old));
    if let Err(e) = started {
        tracing::warn!("no thread to wipe the old import-tmp: {e}");
    }
}

fn wipe(dir: PathBuf) {
    // checked again on this thread, just before
    if !real_dir(&dir) {
        return;
    }
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => tracing::info!("old import files wiped"),
        Err(e) => tracing::warn!("old import files not wiped: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wipes_the_real_folder() {
        let data = tempfile::tempdir().unwrap();
        let tmp = data.path().join(TMP_DIR);
        std::fs::create_dir_all(tmp.join("job/a")).unwrap();
        std::fs::write(tmp.join("job/a/x.eml"), b"x").unwrap();
        std::fs::write(data.path().join("mail.db"), b"db").unwrap();
        wipe_at_start(data.path());
        assert!(!tmp.exists(), "import-tmp moved away at once");
        // the thread wipes the old one, give it a moment
        let old = data.path().join(OLD_DIR);
        for _ in 0..200 {
            if !old.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!old.exists());
        assert!(data.path().join("mail.db").exists(), "nothing else touched");
    }

    #[cfg(unix)]
    #[test]
    fn leaves_a_symlink_and_its_target_alone() {
        let data = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("keep.txt"), b"keep").unwrap();
        let tmp = data.path().join(TMP_DIR);
        std::os::unix::fs::symlink(elsewhere.path(), &tmp).unwrap();
        wipe_at_start(data.path());
        wipe(tmp.clone());
        assert!(std::fs::symlink_metadata(&tmp).is_ok(), "the link stays");
        assert!(
            elsewhere.path().join("keep.txt").exists(),
            "the target stays"
        );
    }
}
