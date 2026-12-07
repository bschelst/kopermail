// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The accounts of the settings, the same ones the window app uses, with their cache
//! and the gateway they go through.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use session::remote::GatewayTarget;
use session::{Secret, SessionConfig};
use settings::{AccountKind, LEGACY_GATEWAY_ID, Settings, gateway_secret};
use store::Store;

/// the id of the first account, same as in the window app
pub const PRIMARY: &str = "primary";

#[derive(Clone)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub address: String,
    pub kind: AccountKind,
    pub database: PathBuf,
    pub profile: PathBuf,
    /// read at the start, the keyring may not be asked from inside the runtime
    pub gateway: Option<GatewayTarget>,
}

impl Account {
    /// Imap and shared mailboxes come later, the tui speaks only to microsoft for now
    pub fn supported(&self) -> bool {
        matches!(self.kind, AccountKind::Microsoft | AccountKind::Personal)
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            AccountKind::Microsoft => "microsoft",
            AccountKind::Personal => "outlook.com",
            AccountKind::Imap { .. } => "imap",
            _ => "other",
        }
    }

    /// The session of this account. Never a sign-in window: on a server there is no
    /// screen, the first sign-in happens in the window app or on the gateway.
    pub fn session_config(&self, browser: Option<PathBuf>) -> SessionConfig {
        let personal =
            self.kind == AccountKind::Personal || session::is_personal_address(&self.address);
        SessionConfig {
            browser,
            profile_dir: self.profile.clone(),
            headless: true,
            account_hint: Some(self.address.clone()).filter(|a| !a.is_empty()),
            account_name: Some(self.label.clone()),
            start_url: personal.then(|| session::PERSONAL_START_URL.to_owned()),
            sign_in_window: false,
            label: self.id.clone(),
            gateway: self.gateway.clone(),
        }
    }
}

/// Folder names come from the settings file; a id with a slash or dots in it could
/// point outside the data folder, such one is skipped
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// All accounts: the first one, then the extra ones in the order of the settings.
pub fn list(s: &Settings, data: &Path) -> Vec<Account> {
    let first_address = s.general.account.clone().unwrap_or_default();
    let mut out = vec![Account {
        id: PRIMARY.to_owned(),
        label: if first_address.is_empty() {
            "first account".to_owned()
        } else {
            first_address.clone()
        },
        address: first_address,
        kind: AccountKind::Microsoft,
        database: data.join("mail.db"),
        profile: data.join("browser-profile"),
        gateway: gateway_for(s, PRIMARY),
    }];
    for e in &s.accounts {
        if !safe_id(&e.id) {
            tracing::warn!("account with a odd id skipped");
            continue;
        }
        let dir = data.join("accounts").join(&e.id);
        let label = [&e.name, &e.address]
            .into_iter()
            .find(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| e.id.clone());
        out.push(Account {
            id: e.id.clone(),
            label,
            address: e.address.clone(),
            kind: e.kind.clone(),
            database: dir.join("mail.db"),
            profile: dir.join("browser-profile"),
            gateway: gateway_for(s, &e.id),
        });
    }
    out
}

/// The one account of --demo: made up, no cache and no gateway.
pub fn demo() -> Account {
    Account {
        id: PRIMARY.to_owned(),
        label: "anna@example.com".to_owned(),
        address: "anna@example.com".to_owned(),
        kind: AccountKind::Microsoft,
        database: PathBuf::new(),
        profile: PathBuf::new(),
        gateway: None,
    }
}

/// Same as the window app: address and fingerprint from the settings, the password
/// from the keyring.
fn gateway_for(s: &Settings, account: &str) -> Option<GatewayTarget> {
    let gw = s.general.gateway_of(account)?;
    Some(GatewayTarget {
        address: gw.address.trim().to_owned(),
        fingerprint: gw.fingerprint.trim().to_owned(),
        user: gw.user.trim().to_owned(),
        password: Secret::new(password_of(&gw.id).unwrap_or_default()),
    })
}

/// only reads, moving a old secret is left to the window app
fn password_of(id: &str) -> Option<String> {
    vault::secret_get(&gateway_secret(id)).or_else(|| {
        (id == LEGACY_GATEWAY_ID)
            .then(|| vault::secret_get(settings::GATEWAY_SECRET))
            .flatten()
    })
}

/// Opens the encrypted cache of a account with the key of the whole app.
pub fn open_store(database: &Path, key_hex: &str) -> Result<Store> {
    if let Some(dir) = database.parent() {
        std::fs::create_dir_all(dir).context("cannot create the account folder")?;
    }
    let (store, _) =
        Store::open_encrypted(database, key_hex).context("cannot open the mail cache")?;
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_that_leave_the_folder_are_refused() {
        assert!(safe_id("acct-1_b"));
        assert!(!safe_id(""));
        assert!(!safe_id("../x"));
        assert!(!safe_id("a/b"));
        assert!(!safe_id(&"a".repeat(65)));
    }

    #[test]
    fn the_first_account_comes_first() {
        let s = Settings::default();
        let all = list(&s, Path::new("/data"));
        assert_eq!(all[0].id, PRIMARY);
        assert_eq!(all[0].database, Path::new("/data/mail.db"));
        assert!(all[0].supported());
    }
}
