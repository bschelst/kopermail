// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The users that may connect: a name and a Argon2id hash per user in users.toml. The
//! password itself is never stored.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier as _, SaltString};
use serde::{Deserialize, Serialize};
use session::remote::proto::{MAX_PASSWORD, MIN_PASSWORD, valid_user};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub name: String,
    /// PHC string, $argon2id$...
    pub hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Users {
    #[serde(rename = "user")]
    pub list: Vec<User>,
}

pub fn check_new_password(pass: &str) -> Result<()> {
    let n = pass.chars().count();
    if n < MIN_PASSWORD {
        bail!("the password needs at least {MIN_PASSWORD} characters");
    }
    if pass.len() > MAX_PASSWORD {
        bail!("the password is too long");
    }
    Ok(())
}

pub fn hash_password(pass: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(pass.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("cannot hash the password: {e}"))?;
    Ok(hash.to_string())
}

fn verify_hash(pass: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(pass.as_bytes(), &h)
            .is_ok()
    })
}

/// A hash of a random password, checked for a user that does not exist: a unknown name
/// then takes as long as a wrong password, the time does not tell which names exist.
fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        let random = SaltString::generate(&mut OsRng);
        hash_password(random.as_str()).unwrap_or_default()
    })
}

impl Users {
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        let users: Self =
            toml::from_str(&text).with_context(|| format!("{} is not valid", path.display()))?;
        for u in &users.list {
            if !valid_user(&u.name) || PasswordHash::new(&u.hash).is_err() {
                bail!("{}: user \"{}\" is not valid", path.display(), u.name);
            }
        }
        Ok(users)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = format!(
            "# kopermail-gateway users, change with `kopermail-gateway user ...`\n{}",
            toml::to_string_pretty(self)?
        );
        crate::files::write_private(path, text.as_bytes())
    }

    /// Add a user or give a existing one a new password.
    pub fn set(&mut self, name: &str, pass: &str) -> Result<()> {
        if !valid_user(name) {
            bail!("a user name is 1 to 32 of a-z, 0-9, dot, dash or underscore");
        }
        check_new_password(pass)?;
        let hash = hash_password(pass)?;
        match self.list.iter_mut().find(|u| u.name == name) {
            Some(u) => u.hash = hash,
            None => self.list.push(User {
                name: name.to_owned(),
                hash,
            }),
        }
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|u| u.name != name);
        self.list.len() != before
    }

    /// To see later if the password is still the one that was checked.
    pub fn hash_of(&self, name: &str) -> Option<&str> {
        self.list.iter().find(|u| u.name == name).map(|u| u.hash.as_str())
    }

    /// The password check. Slow on purpose (argon2), run it off the async threads.
    pub fn verify(&self, name: &str, pass: &str) -> bool {
        match self.list.iter().find(|u| u.name == name) {
            Some(u) => verify_hash(pass, &u.hash),
            None => {
                verify_hash(pass, dummy_hash());
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PW: &str = "correct horse battery";

    #[test]
    fn set_verify_remove() {
        let mut users = Users::default();
        users.set("bart", PW).unwrap();
        assert!(users.verify("bart", PW));
        assert!(!users.verify("bart", "wrong password!!"));
        assert!(!users.verify("nobody", PW));
        users.set("bart", "another long password").unwrap();
        assert!(!users.verify("bart", PW));
        assert_eq!(users.list.len(), 1);
        assert!(users.remove("bart"));
        assert!(!users.remove("bart"));
        assert!(!users.verify("bart", "another long password"));
    }

    #[test]
    fn hash_is_argon2id_and_salted() {
        let a = hash_password(PW).unwrap();
        let b = hash_password(PW).unwrap();
        assert!(a.starts_with("$argon2id$"));
        assert_ne!(a, b);
        assert!(!a.contains(PW));
    }

    #[test]
    fn weak_input_is_refused() {
        let mut users = Users::default();
        assert!(users.set("bart", "short").is_err());
        assert!(users.set("Bart", PW).is_err());
        assert!(users.set("../etc", PW).is_err());
        assert!(users.set("bart", &"x".repeat(MAX_PASSWORD + 1)).is_err());
    }

    #[test]
    fn file_round_trip_and_bad_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("users.toml");
        assert_eq!(Users::load(&path).unwrap(), Users::default());
        let mut users = Users::default();
        users.set("bart", PW).unwrap();
        users.save(&path).unwrap();
        let back = Users::load(&path).unwrap();
        assert!(back.verify("bart", PW));

        std::fs::write(&path, "[[user]]\nname = \"bart\"\nhash = \"plain\"\n").unwrap();
        assert!(Users::load(&path).is_err());
        std::fs::write(&path, "[[user]]\nname = \"../x\"\nhash = \"$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaA\"\n").unwrap();
        assert!(Users::load(&path).is_err());
    }
}
