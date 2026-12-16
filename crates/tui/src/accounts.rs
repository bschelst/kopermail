// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The accounts of the settings, the same ones the window app uses, with their cache
//! and the gateway they go through.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use session::remote::GatewayTarget;
use session::{Secret, SessionConfig};
use settings::{AccountKind, Settings};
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
    /// the google client id of the settings, for a imap account with google sign-in
    pub google_client: String,
    /// more may be fetched then what is opened (a setting, for work accounts)
    pub ahead: bool,
}

/// Parts of the tui that need a microsoft account: a imap or pop server does not
/// have them, there the key only says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    Calendar,
    Contacts,
    Tasks,
    /// photos and teams presence of people
    Faces,
    /// B: a server rule that sends a sender to junk
    BlockSender,
    /// n/N: a new folder on the server
    NewFolder,
    /// e/x on a folder: rename and delete
    EditFolders,
}

impl Feature {
    /// what the status line says when the account does not have it
    pub fn needs(self) -> &'static str {
        match self {
            Feature::Calendar => "the calendar needs a Microsoft 365 or Outlook.com account",
            Feature::Contacts => "contacts need a Microsoft 365 or Outlook.com account",
            Feature::Tasks => "tasks (To Do) need a Microsoft 365 or Outlook.com account",
            Feature::Faces => "photos and presence need a Microsoft 365 account",
            Feature::BlockSender => "blocking a sender needs a Microsoft 365 or Outlook.com account",
            Feature::NewFolder => "a pop3 account has no folders on the server",
            Feature::EditFolders => "folders of a imap or pop3 account can not be renamed or deleted here",
        }
    }
}

impl Account {
    /// Shared mailboxes come later; microsoft, imap and pop work.
    pub fn supported(&self) -> bool {
        matches!(
            self.kind,
            AccountKind::Microsoft | AccountKind::Personal | AccountKind::Imap { .. } | AccountKind::Pop { .. }
        )
    }

    /// Has this account `f`? Same split as the window app: the outlook pages only for
    /// microsoft, a mail server has mail and nothing more.
    pub fn has(&self, f: Feature) -> bool {
        has(&self.kind, f)
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            AccountKind::Microsoft => "microsoft",
            AccountKind::Personal => "outlook.com",
            AccountKind::Imap { .. } => "imap",
            AccountKind::Pop { .. } => "pop3",
            AccountKind::Shared { .. } => "shared mailbox",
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

fn has(kind: &AccountKind, f: Feature) -> bool {
    match kind {
        AccountKind::Microsoft | AccountKind::Personal => true,
        // imapmail makes folders, but rename and delete it does not know
        AccountKind::Imap { .. } => f == Feature::NewFolder,
        AccountKind::Pop { .. } | AccountKind::Shared { .. } => false,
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
    let label_first = if first_address.is_empty() {
        "first account".to_owned()
    } else {
        first_address.clone()
    };
    let mut out = vec![Account {
        id: PRIMARY.to_owned(),
        gateway: gateway_for(s, PRIMARY, &label_first),
        label: label_first,
        address: first_address,
        kind: AccountKind::Microsoft,
        database: data.join("mail.db"),
        profile: data.join("browser-profile"),
        google_client: String::new(),
        ahead: s.fetches_ahead(&AccountKind::Microsoft),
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
            gateway: gateway_for(s, &e.id, &label),
            label,
            address: e.address.clone(),
            kind: e.kind.clone(),
            database: dir.join("mail.db"),
            profile: dir.join("browser-profile"),
            google_client: s.google.client_id.clone(),
            ahead: s.fetches_ahead(&e.kind),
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
        google_client: String::new(),
        ahead: true,
    }
}

/// Same as the window app: address and fingerprint from the settings, the password
/// from the keyring.
fn gateway_for(s: &Settings, account: &str, name: &str) -> Option<GatewayTarget> {
    let gw = s.general.gateway_of(account)?;
    Some(GatewayTarget {
        address: gw.address.trim().to_owned(),
        fingerprint: gw.fingerprint.trim().to_owned(),
        user: gw.user.trim().to_owned(),
        // only reads, moving a old secret is left to the window app
        password: Secret::new(crate::gateways::password_of(&gw.id).unwrap_or_default()),
        client: session::remote::proto::clean_name(&s.general.computer_name()),
        account: session::remote::proto::clean_name(name),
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

    fn imap() -> AccountKind {
        AccountKind::Imap {
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: "anna".into(),
            auth: settings::MailAuth::Password,
        }
    }

    fn pop() -> AccountKind {
        AccountKind::Pop {
            pop_host: "pop.example.com".into(),
            pop_port: 995,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: "anna".into(),
            leave: settings::PopLeave::default(),
        }
    }

    fn with(kind: AccountKind) -> Account {
        Account { kind, ..demo() }
    }

    const ALL: [Feature; 7] = [
        Feature::Calendar,
        Feature::Contacts,
        Feature::Tasks,
        Feature::Faces,
        Feature::BlockSender,
        Feature::NewFolder,
        Feature::EditFolders,
    ];

    #[test]
    fn mail_servers_are_supported_shared_not_yet() {
        assert!(with(AccountKind::Microsoft).supported());
        assert!(with(AccountKind::Personal).supported());
        assert!(with(imap()).supported());
        assert!(with(pop()).supported());
        let shared = AccountKind::Shared { owner: "primary".into(), address: "team@example.com".into() };
        assert!(!with(shared).supported());
    }

    #[test]
    fn microsoft_has_everything() {
        for kind in [AccountKind::Microsoft, AccountKind::Personal] {
            let a = with(kind);
            assert!(ALL.iter().all(|f| a.has(*f)), "{}", a.kind_name());
        }
    }

    #[test]
    fn imap_has_only_mail_and_new_folders() {
        let a = with(imap());
        assert!(a.has(Feature::NewFolder));
        for f in ALL.iter().filter(|f| **f != Feature::NewFolder) {
            assert!(!a.has(*f), "imap should not have {f:?}");
        }
        assert_eq!(a.kind_name(), "imap");
    }

    #[test]
    fn pop_has_only_mail() {
        let a = with(pop());
        assert!(ALL.iter().all(|f| !a.has(*f)));
        assert_eq!(a.kind_name(), "pop3");
    }

    #[test]
    fn every_missing_feature_says_why() {
        assert!(ALL.iter().all(|f| !f.needs().is_empty()));
    }

    #[test]
    fn extra_accounts_get_the_google_client_of_the_settings() {
        let mut s = Settings::default();
        s.google.client_id = "1-x.apps.googleusercontent.com".into();
        s.accounts.push(settings::ExtraAccount {
            id: "gm".into(),
            address: "anna@gmail.com".into(),
            name: String::new(),
            kind: imap(),
        });
        let all = list(&s, Path::new("/data"));
        let gm = all.iter().find(|a| a.id == "gm").expect("the imap account");
        assert_eq!(gm.google_client, "1-x.apps.googleusercontent.com");
        assert_eq!(gm.database, Path::new("/data/accounts/gm/mail.db"));
    }
}
