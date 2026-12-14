// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What `init` and `user add` do, without the printing: the cli and the setup wizard
//! both go through here, so there is one way the files are made.

use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::config::{Config, Paths};
use crate::users::Users;

/// The outcome of a init.
pub struct Inited {
    pub cfg: Config,
    /// a new certificate was made (else the old one stays)
    pub made: bool,
    pub fingerprint: String,
    /// connection.txt
    pub details: PathBuf,
}

/// Settings and certificate. `remote`: None is the cli rule (a network --listen turns
/// remote mode on), Some is the explicit choice of the wizard.
pub fn init(
    paths: &Paths,
    listen: Option<String>,
    mut names: Vec<String>,
    remote: Option<bool>,
) -> Result<Inited> {
    let mut cfg = Config::load(&paths.config())?;
    let explicit = listen.is_some();
    if let Some(l) = listen {
        cfg.listen = l;
    }
    cfg.validate()?;
    match remote {
        Some(on) => {
            cfg.allow_remote = Some(on);
            // the wizard must never write a setup that refuses to start
            cfg.check_bind(&paths.config())?;
        }
        // --listen with a network address is the explicit ask for remote mode
        None if explicit && !cfg.listen_addr()?.ip().is_loopback() => {
            cfg.allow_remote = Some(true);
        }
        None => {
            cfg.migrate_remote();
        }
    }
    // the listen ip goes in the certificate too, handy for other tools
    let ip = cfg.listen_addr()?.ip();
    if !ip.is_unspecified() {
        names.push(ip.to_string());
    }
    cfg.save(&paths.config())?;
    let made = crate::tls::ensure_cert(paths, &names)?;
    let fingerprint = crate::tls::fingerprint(paths)?;
    let details = crate::tls::write_details(paths, &cfg.listen)?;
    Ok(Inited {
        cfg,
        made,
        fingerprint,
        details,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserMode {
    /// a new user, a existing name is a error
    Add,
    /// a new password for a existing user
    Passwd,
    /// the wizard: add, or a new password when the name is there
    Either,
}

/// Is there a user with this name?
pub fn user_exists(paths: &Paths, name: &str) -> Result<bool> {
    Ok(Users::load(&paths.users())?
        .list
        .iter()
        .any(|u| u.name == name))
}

/// Add a user or set its password, only the hash is kept. True when it existed.
pub fn save_user(paths: &Paths, name: &str, pass: &str, mode: UserMode) -> Result<bool> {
    let mut users = Users::load(&paths.users())?;
    let exists = users.list.iter().any(|u| u.name == name);
    match mode {
        UserMode::Add if exists => bail!("{name} exists, use `user passwd {name}`"),
        UserMode::Passwd if !exists => bail!("no user {name}"),
        _ => {}
    }
    users.set(name, pass)?;
    users.save(&paths.users())?;
    Ok(exists)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PW: &str = "correct horse battery";

    fn paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(Some(dir.path().to_path_buf())).unwrap();
        (dir, paths)
    }

    #[test]
    fn explicit_remote_choice_is_kept_and_checked() {
        let (_d, paths) = paths();
        // a network ip without the opt in is refused, nothing is written
        let e = init(&paths, Some("100.64.1.2:9443".into()), vec![], Some(false));
        assert!(e.is_err());
        assert!(!paths.config().exists());
        let done = init(&paths, Some("100.64.1.2:9443".into()), vec![], Some(true)).unwrap();
        assert_eq!(done.cfg.allow_remote, Some(true));
        assert!(done.made && done.details.is_file());
        // back to loopback with remote off
        let done = init(&paths, Some("127.0.0.1:9555".into()), vec![], Some(false)).unwrap();
        assert_eq!(done.cfg.allow_remote, Some(false));
        assert!(!done.made, "the certificate stays");
        assert_eq!(
            Config::load(&paths.config()).unwrap().listen,
            "127.0.0.1:9555"
        );
    }

    #[test]
    fn user_modes() {
        let (_d, paths) = paths();
        assert!(!save_user(&paths, "bart", PW, UserMode::Add).unwrap());
        assert!(save_user(&paths, "bart", PW, UserMode::Add).is_err());
        assert!(save_user(&paths, "anna", PW, UserMode::Passwd).is_err());
        assert!(save_user(&paths, "bart", "another long one", UserMode::Either).unwrap());
        assert!(user_exists(&paths, "bart").unwrap());
        assert!(
            Users::load(&paths.users())
                .unwrap()
                .verify("bart", "another long one")
        );
        assert!(save_user(&paths, "x", "short", UserMode::Either).is_err());
    }
}
