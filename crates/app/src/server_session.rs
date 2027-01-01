// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The session of an account on an own mail server: imap (a password or "Sign in with
//! Google") or pop3. The engine answers the same requests the browser session does, so
//! the rest of the app works the same. Secrets come from the keyring.

use lang::tr;
use std::sync::Arc;

use gpui::Context;
use outlook_core::SessionState;
use settings::{AccountKind, MailAuth};

use crate::accounts::{AccountRt, imap_secret_name};
use crate::state::Shell;

/// keyring name of the google client secret (one for all accounts)
pub(crate) const GOOGLE_CLIENT_SECRET: &str = "google-client-secret";

/// Keyring name of the google refresh token of an account.
pub(crate) fn google_secret_name(id: &str) -> String {
    format!("google-refresh:{id}")
}

/// the local mailbox of a pop account, next to its cache
pub(crate) const POP_MAILBOX: &str = "pop.db";

impl Shell {
    /// What "Remove account" asks. A pop account has its only copy of the mails here.
    pub(crate) fn remove_account_question(&self, id: &str, cx: &gpui::App) -> String {
        let mut text = crate::outbox::remove_account_text(self.outbox_waiting(id), self.local_drafts_of(id));
        let writing = self
            .local
            .views
            .iter()
            .filter_map(|v| v.upgrade())
            .filter(|v| v.read(cx).account == id)
            .count();
        if writing > 0 {
            text.push_str(&tr!(
                " {n} mail(s) you are writing from this account can not be sent from it any more.",
                n = writing
            ));
        }
        if id == crate::accounts::PRIMARY {
            let shared = self.shared_of_first().len();
            if shared > 0 {
                text.push_str(&tr!(
                    " {n} shared mailbox(es) that open with this account go from Kopermail too.",
                    n = shared
                ));
            }
        }
        if matches!(self.kind_of(id), AccountKind::Pop { .. }) {
            tr!(
                "This is a POP3 account: its mails exist only on this computer and are \
                 deleted for good. {text}",
                text = text
            )
        } else {
            text
        }
    }

    /// Local drafts of `id`, in memory or only in its cache: the bigger one.
    fn local_drafts_of(&self, id: &str) -> usize {
        let in_memory = self.local.list.iter().filter(|d| d.account == id).count();
        let in_cache = self
            .store_for(id)
            .and_then(|s| s.lock().ok().and_then(|s| s.local_draft_count(id).ok()))
            .unwrap_or(0);
        in_memory.max(in_cache)
    }

    /// Is a google client id there (settings or env)? Without the keyring: this is
    /// asked while drawing.
    pub(crate) fn google_ready(&self) -> bool {
        imapmail::oauth::GoogleClient::find(&self.settings.google.client_id, None).is_some()
    }

    /// The google client from the settings (or the env), with its secret from the
    /// keyring. None: no google sign-in possible.
    pub(crate) fn google_client(&self) -> Option<imapmail::oauth::GoogleClient> {
        imapmail::oauth::GoogleClient::find(
            &self.settings.google.client_id,
            vault::secret_get(GOOGLE_CLIENT_SECRET),
        )
    }

    /// How an imap account logs in, or why it can not.
    fn imap_auth(&self, id: &str, auth: MailAuth) -> Result<imapmail::Auth, String> {
        match auth {
            MailAuth::Password => vault::secret_get(&imap_secret_name(id))
                .map(imapmail::Auth::Password)
                .ok_or_else(|| tr!("no password stored, remove and add the account again").to_owned()),
            MailAuth::Google => {
                let client = self.google_client().ok_or_else(|| {
                    tr!("no Google client id set: Settings > Accounts > Google sign-in").to_owned()
                })?;
                let refresh = vault::secret_get(&google_secret_name(id))
                    .ok_or_else(|| tr!("not signed in with Google, Edit the account and sign in").to_owned())?;
                let name = google_secret_name(id);
                // google can hand out a new refresh token, that one is kept then
                let on_rotate: imapmail::token::OnRotate = Box::new(move |t: &str| {
                    if let Err(e) = vault::secret_set(&name, t) {
                        tracing::warn!("the new google token could not go into the keyring: {e}");
                    }
                });
                Ok(imapmail::Auth::Google(Arc::new(imapmail::oauth::TokenSource::new(
                    client,
                    refresh,
                    Some(on_rotate),
                ))))
            }
        }
    }

    /// Start the imap or pop3 engine of an account, its events come back with its id.
    pub(crate) fn start_server_session(&mut self, rt: &mut AccountRt, cx: &mut Context<Self>) {
        // a old watcher stops first: now pop, a failed start or new login data. The
        // imap arm below starts it again
        self.push_forget(&rt.id);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (handle, commands) = session::handle();
        let task = match rt.kind.clone() {
            AccountKind::Imap {
                imap_host,
                imap_port,
                smtp_host,
                smtp_port,
                username,
                auth,
            } => {
                let auth = match self.imap_auth(&rt.id, auth) {
                    Ok(a) => a,
                    Err(e) => {
                        rt.session = SessionState::Failed(e);
                        return;
                    }
                };
                let account = imapmail::Account {
                    address: rt.address.clone(),
                    name: rt.name.clone(),
                    imap_host,
                    imap_port,
                    smtp_host,
                    smtp_port,
                    username,
                };
                tracing::info!("account {}: imap session", rt.id);
                self.push_register(&rt.id, account.clone(), auth.clone(), cx);
                self.rt.spawn(async move {
                    if let Err(e) = imapmail::run(account, auth, tx, commands).await {
                        tracing::warn!("imap session ended: {e:#}");
                    }
                })
            }
            AccountKind::Pop {
                pop_host,
                pop_port,
                smtp_host,
                smtp_port,
                username,
                leave,
            } => {
                let Some(password) = vault::secret_get(&imap_secret_name(&rt.id)) else {
                    rt.session = SessionState::Failed(
                        tr!("no password stored, Edit the account and type it again").into(),
                    );
                    return;
                };
                let key = match vault::cache_key(&self.paths.cache_key) {
                    Ok((k, _)) => k,
                    Err(e) => {
                        rt.session = SessionState::Failed(tr!("no key for the local mailbox: {e}", e = e));
                        return;
                    }
                };
                let Some(dir) = rt.database.parent() else {
                    rt.session = SessionState::Failed(tr!("no folder for the local mailbox").into());
                    return;
                };
                let cfg = imapmail::pop::PopConfig {
                    account: imapmail::Account {
                        address: rt.address.clone(),
                        name: rt.name.clone(),
                        imap_host: pop_host,
                        imap_port: pop_port,
                        smtp_host,
                        smtp_port,
                        username,
                    },
                    leave: imapmail::pop::Leave {
                        keep: leave.keep,
                        remove_after_days: leave.remove_after_days,
                        remove_when_deleted: leave.remove_when_deleted,
                    },
                    mailbox: dir.join(POP_MAILBOX),
                    key_hex: key.hex().to_owned(),
                };
                tracing::info!("account {}: pop3 session", rt.id);
                self.rt.spawn(async move {
                    let auth = imapmail::Auth::Password(password);
                    if let Err(e) = imapmail::pop::run(cfg, auth, tx, commands).await {
                        tracing::warn!("pop3 session ended: {e:#}");
                    }
                })
            }
            _ => return,
        };
        rt.handle = Some(handle);
        rt.task = Some(task);
        let id = rt.id.clone();
        let mut rx = rx;
        rt.pump = Some(cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let alive = this.update(cx, |shell, cx| {
                    shell.account_event(&id, ev, cx);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }
}
