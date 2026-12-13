// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Files only the user of the gateway may read (key, password hashes), written so a
//! crash half way never leaves a broken one behind.

use std::io::Write as _;
use std::path::Path;

use anyhow::{Context, Result};

/// Make the folder, on unix only for this user (0700). A folder that is already there
/// is checked: others could read it -> 0700 with a warning, a other owner -> refused.
pub fn private_dir(dir: &Path) -> Result<()> {
    if dir.is_dir() {
        #[cfg(unix)]
        secure_existing(dir)?;
        return Ok(());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("cannot protect {}", dir.display()))?;
    }
    Ok(())
}

/// What to do with a folder that is already there.
#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
enum DirCheck {
    Fine,
    /// group or others have rights on it
    Tighten,
    /// owned by this uid, not by us
    Foreign(u32),
}

#[cfg(unix)]
fn dir_check(owner: u32, mode: u32, me: u32) -> DirCheck {
    // root can read every folder anyway, a other owner says nothing then
    if owner != me && me != 0 {
        return DirCheck::Foreign(owner);
    }
    if mode & 0o077 != 0 {
        DirCheck::Tighten
    } else {
        DirCheck::Fine
    }
}

#[cfg(unix)]
fn secure_existing(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let meta = std::fs::metadata(dir).with_context(|| format!("cannot read {}", dir.display()))?;
    // SAFETY: geteuid has no preconditions and can not fail
    let me = unsafe { libc::geteuid() };
    match dir_check(meta.uid(), meta.mode() & 0o777, me) {
        DirCheck::Fine => Ok(()),
        DirCheck::Tighten => {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("cannot protect {}", dir.display()))?;
            tracing::warn!(
                "{} could be read by other users, set to 0700 (only you)",
                dir.display()
            );
            Ok(())
        }
        DirCheck::Foreign(uid) => anyhow::bail!(
            "{} belongs to a other user (uid {uid}) and the gateway keeps its key and passwords there. \
             Use a folder of your own with --data-dir, or give it to this user: sudo chown -R $(id -un) {}",
            dir.display(),
            dir.display()
        ),
    }
}

/// Write to a temp file next to it (0600 on unix), then rename over the old one. On
/// windows the per-user data folder already keeps other users out.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().context("file without a folder")?;
    private_dir(dir)?;
    let (tmp, mut f) = new_temp(path)?;
    let written = f.write_all(data).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = written.map_err(anyhow::Error::from).and_then(|()| {
        std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
    }) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// A fresh temp file with a random name, made new (never an existing file) and on unix
/// without following a symlink, so nobody can point our write at a other file
fn new_temp(path: &Path) -> Result<(std::path::PathBuf, std::fs::File)> {
    use argon2::password_hash::rand_core::{OsRng, RngCore as _};
    let mut last = None;
    // a clash with a random 64 bit name is next to impossible, a few tries is plenty
    for _ in 0..4 {
        let tmp = path.with_extension(format!("{:016x}.tmp", OsRng.next_u64()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        match opts.open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e).with_context(|| format!("cannot write {}", tmp.display())),
        }
    }
    Err(last.map_or_else(|| anyhow::anyhow!("no temp file"), anyhow::Error::from))
        .with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/x.toml");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 1, "no temp file left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            let dmode = std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(dmode & 0o777, 0o700);
        }
    }

    #[test]
    fn temp_names_differ_and_are_new() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.toml");
        let (a, _fa) = new_temp(&path).unwrap();
        let (b, _fb) = new_temp(&path).unwrap();
        assert_ne!(a, b);
        assert!(a.to_string_lossy().ends_with(".tmp"));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_in_the_folder_is_not_followed() {
        // an old pid style name pointing elsewhere: the target stays as it was
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        let path = dir.path().join("data/x.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let link = path.with_extension(format!("{}.tmp", std::process::id()));
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn an_open_existing_folder_is_closed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        private_dir(dir.path()).unwrap();
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn folder_checks() {
        assert_eq!(dir_check(1000, 0o700, 1000), DirCheck::Fine);
        assert_eq!(dir_check(1000, 0o750, 1000), DirCheck::Tighten);
        assert_eq!(dir_check(1000, 0o701, 1000), DirCheck::Tighten);
        assert_eq!(dir_check(1001, 0o700, 1000), DirCheck::Foreign(1001));
        // root may use a folder of someone else
        assert_eq!(dir_check(1000, 0o700, 0), DirCheck::Fine);
    }
}
