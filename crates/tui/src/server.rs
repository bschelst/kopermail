// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the own session of a account is: the browser (or gateway) for microsoft, the
//! imap or pop3 engine for a own mail server. The engines answer the same requests as
//! the browser session, so the rest of the tui does not see the difference. The
//! secrets come from the keyring here, before the runtime: it may not be asked from
//! inside it.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use session::{CommandReceiver, SessionConfig, SessionEvent, TokenCache};
use settings::secret_names::{GOOGLE_CLIENT_SECRET, POP_MAILBOX, google_secret_name, imap_secret_name};
use settings::{AccountKind, MailAuth, PopLeave};
use tokio::sync::mpsc::UnboundedSender;

use crate::accounts::Account;

#[derive(Clone)]
pub enum Own {
    Browser(SessionConfig),
    Imap {
        account: imapmail::Account,
        auth: imapmail::Auth,
    },
    Pop {
        account: imapmail::Account,
        leave: PopLeave,
        /// the encrypted local mailbox, next to the cache
        mailbox: PathBuf,
        key_hex: String,
        password: String,
    },
    /// no password or sign-in kept: our own session can only fail with this text, but
    /// the session of the window app may still be borrowed
    Missing(String),
}

impl Own {
    /// a session through a gateway never borrows the one of the window app
    pub fn via_gateway(&self) -> bool {
        matches!(self, Own::Browser(cfg) if cfg.gateway.is_some())
    }

    /// Runs until the session ends or the task is stopped.
    pub async fn run(self, events: UnboundedSender<SessionEvent>, commands: CommandReceiver) -> Result<()> {
        match self {
            Own::Browser(cfg) => session::run(cfg, TokenCache::default(), events, commands).await,
            Own::Imap { account, auth } => imapmail::run(account, auth, events, commands).await,
            Own::Missing(why) => Err(anyhow::anyhow!(why)),
            Own::Pop {
                account,
                leave,
                mailbox,
                key_hex,
                password,
            } => {
                let cfg = imapmail::pop::PopConfig {
                    account,
                    leave: imapmail::pop::Leave {
                        keep: leave.keep,
                        remove_after_days: leave.remove_after_days,
                        remove_when_deleted: leave.remove_when_deleted,
                    },
                    mailbox,
                    key_hex,
                };
                imapmail::pop::run(cfg, imapmail::Auth::Password(password), events, commands).await
            }
        }
    }
}

/// The own session of `acc`, or the text why it can not start (no password...).
pub fn prepare(acc: &Account, browser: Option<PathBuf>, key_hex: &str) -> Result<Own, String> {
    prepare_with(acc, browser, key_hex, vault::secret_get)
}

/// Same as [`prepare`], the keyring is `secret` (a other one in the tests).
fn prepare_with(
    acc: &Account,
    browser: Option<PathBuf>,
    key_hex: &str,
    secret: impl Fn(&str) -> Option<String>,
) -> Result<Own, String> {
    match acc.kind.clone() {
        AccountKind::Microsoft | AccountKind::Personal => Ok(Own::Browser(acc.session_config(browser))),
        AccountKind::Imap {
            imap_host,
            imap_port,
            smtp_host,
            smtp_port,
            username,
            auth,
        } => {
            let auth = imap_auth(acc, auth, &secret)?;
            let account = server_account(acc, imap_host, imap_port, smtp_host, smtp_port, username);
            Ok(Own::Imap { account, auth })
        }
        AccountKind::Pop {
            pop_host,
            pop_port,
            smtp_host,
            smtp_port,
            username,
            leave,
        } => {
            let password = secret(&imap_secret_name(&acc.id))
                .filter(|p| !p.is_empty())
                .ok_or_else(|| "no password stored for this pop3 account: Edit the account in the Kopermail app and type it again".to_owned())?;
            let dir = acc.database.parent().filter(|d| !d.as_os_str().is_empty());
            let Some(dir) = dir else {
                return Err("no folder for the local mailbox".into());
            };
            if key_hex.is_empty() {
                return Err("no key for the local mailbox".into());
            }
            Ok(Own::Pop {
                account: server_account(acc, pop_host, pop_port, smtp_host, smtp_port, username),
                leave,
                mailbox: dir.join(POP_MAILBOX),
                key_hex: key_hex.to_owned(),
                password,
            })
        }
        AccountKind::Shared { .. } => Err("shared mailboxes are not in the terminal version yet".into()),
    }
}

fn server_account(
    acc: &Account,
    host: String,
    port: u16,
    smtp_host: String,
    smtp_port: u16,
    username: String,
) -> imapmail::Account {
    imapmail::Account {
        address: acc.address.clone(),
        name: acc.label.clone(),
        imap_host: host,
        imap_port: port,
        smtp_host,
        smtp_port,
        username,
    }
}

/// How a imap account logs in, same as the window app, or why it can not.
fn imap_auth(
    acc: &Account,
    auth: MailAuth,
    secret: &impl Fn(&str) -> Option<String>,
) -> Result<imapmail::Auth, String> {
    match auth {
        MailAuth::Password => secret(&imap_secret_name(&acc.id))
            .filter(|p| !p.is_empty())
            .map(imapmail::Auth::Password)
            .ok_or_else(|| {
                "no password stored for this imap account: Edit the account in the Kopermail app and type it again"
                    .to_owned()
            }),
        MailAuth::Google => {
            let client = imapmail::oauth::GoogleClient::find(&acc.google_client, secret(GOOGLE_CLIENT_SECRET))
                .ok_or_else(|| "no Google client id set: Settings > Account > Google sign-in in the Kopermail app".to_owned())?;
            let name = google_secret_name(&acc.id);
            let refresh = secret(&name).filter(|t| !t.is_empty()).ok_or_else(|| {
                "not signed in with Google: Edit the account in the Kopermail app and sign in".to_owned()
            })?;
            // google can give a new refresh token, that one is kept then. On a own thread:
            // this runs inside the runtime, the keyring may not be asked from there
            let on_rotate: imapmail::token::OnRotate = Box::new(move |t: &str| {
                let (name, t) = (name.clone(), t.to_owned());
                std::thread::spawn(move || {
                    if let Err(e) = vault::secret_set(&name, &t) {
                        tracing::warn!("the new google token could not go into the keyring: {e}");
                    }
                });
            });
            Ok(imapmail::Auth::Google(Arc::new(imapmail::oauth::TokenSource::new(
                client,
                refresh,
                Some(on_rotate),
            ))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn account(kind: AccountKind) -> Account {
        Account {
            id: "a1".into(),
            database: PathBuf::from("/data/accounts/a1/mail.db"),
            kind,
            ..crate::accounts::demo()
        }
    }

    fn imap(auth: MailAuth) -> AccountKind {
        AccountKind::Imap {
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: "anna".into(),
            auth,
        }
    }

    fn pop() -> AccountKind {
        AccountKind::Pop {
            pop_host: "pop.example.com".into(),
            pop_port: 995,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: "anna".into(),
            leave: PopLeave::default(),
        }
    }

    fn keyring(name: &str) -> Option<String> {
        (name == "imap-password:a1").then(|| "secret".to_owned())
    }

    fn empty(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn microsoft_gets_the_browser() {
        let own = prepare_with(&account(AccountKind::Microsoft), None, "k", empty).expect("browser");
        assert!(matches!(own, Own::Browser(_)));
        assert!(!own.via_gateway());
    }

    #[test]
    fn imap_with_a_password_starts() {
        let own = prepare_with(&account(imap(MailAuth::Password)), None, "k", keyring).expect("imap");
        let Own::Imap { account, .. } = own else { panic!("not imap") };
        assert_eq!(account.imap_host, "imap.example.com");
        assert_eq!(account.username, "anna");
    }

    #[test]
    fn imap_without_password_says_so() {
        let e = prepare_with(&account(imap(MailAuth::Password)), None, "k", empty).err().expect("an error");
        assert!(e.contains("no password"), "{e}");
        // a empty one counts as none
        let blank = |_: &str| Some(String::new());
        assert!(prepare_with(&account(imap(MailAuth::Password)), None, "k", blank).is_err());
    }

    #[test]
    fn google_without_refresh_token_says_so() {
        let mut a = account(imap(MailAuth::Google));
        a.google_client = "123-abc.apps.googleusercontent.com".into();
        let e = prepare_with(&a, None, "k", empty).err().expect("an error");
        assert!(e.contains("Google"), "{e}");
    }

    #[test]
    fn pop_mailbox_is_next_to_the_cache() {
        let own = prepare_with(&account(pop()), None, "abcd", keyring).expect("pop");
        let Own::Pop { mailbox, key_hex, account, .. } = own else { panic!("not pop") };
        assert_eq!(mailbox, Path::new("/data/accounts/a1/pop.db"));
        assert_eq!(key_hex, "abcd");
        assert_eq!(account.imap_host, "pop.example.com");
    }

    #[test]
    fn pop_without_password_or_folder_says_so() {
        assert!(prepare_with(&account(pop()), None, "k", empty).err().expect("err").contains("no password"));
        let mut a = account(pop());
        a.database = PathBuf::from("mail.db");
        assert!(prepare_with(&a, None, "k", keyring).is_err());
        assert!(prepare_with(&account(pop()), None, "", keyring).is_err());
    }

    #[test]
    fn shared_is_refused() {
        let shared = AccountKind::Shared { owner: "primary".into(), address: "team@example.com".into() };
        assert!(prepare_with(&account(shared), None, "k", keyring).is_err());
    }
}
