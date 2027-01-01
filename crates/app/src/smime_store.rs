// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! S/MIME in the app: my identity per account (key + cert in the system keyring), the
//! certs of others (.pem files in the data folder, the settings say which address uses
//! which), and building the protected mail for sending. Next to PGP, they never mix.

use lang::tr;
use std::collections::HashMap;
use std::path::PathBuf;

use gpui::Context;
pub(crate) use outlook_core::clock::unix_now as now_secs;

use crate::state::Shell;

/// a cert file of an other is never bigger than this
const MAX_CERT_FILE: u64 = smimemail::MAX_CERT_FILE as u64;

/// What the app keeps about S/MIME while it runs.
#[derive(Default)]
pub struct SmimeState {
    /// the account the S/MIME page shows, None: the open one
    pub account: Option<String>,
    /// the S/MIME state of the open mail
    pub view: Option<crate::smime_ui::SmimeView>,
    /// demo mode only: made up identities, the keyring is never touched
    pub demo_ids: HashMap<String, smimemail::Identity>,
}

/// Keyring name of the identity of an account, None for a strange id.
fn secret_name(account: &str) -> Option<String> {
    settings::ExtraAccount::valid_id(account).then(|| format!("smime-identity:{account}"))
}

impl Shell {
    /// Name and address an account sends with.
    pub(crate) fn sender_identity(&self, account: &str) -> (String, String) {
        if account == self.active_id {
            self.account.clone().unwrap_or_default()
        } else {
            self.others
                .iter()
                .find(|o| o.id == account)
                .map(|o| (o.name.clone(), o.address.clone()))
                .unwrap_or_default()
        }
    }

    /// The plain mime of a draft, for PGP or S/MIME to protect. `what` names it in
    /// the errors.
    pub(crate) fn plain_mime(
        &self,
        account: &str,
        draft: &mail::Draft,
        dref: Option<&mail::DraftRef>,
        what: &str,
    ) -> Result<Vec<u8>, String> {
        if draft.send_at.is_some() {
            return Err(tr!("A {what} mail can not be sent later, send it now", what = what));
        }
        if !draft.links.is_empty() {
            return Err(tr!("Cloud links can not go in a {what} mail, attach the files themselves", what = what));
        }
        // this mail is made here from the local files, a file only on the server draft
        // would stay behind and the draft is removed after the send
        let on_server = dref.map(|r| mail::only_on_server(draft, r)).unwrap_or_default();
        if !on_server.is_empty() {
            return Err(tr!(
                "These files are only in the draft on the server and can not go in a {what} mail: {on_server}. Remove all files with that name and add the right ones again", what = what, on_server = on_server.join(", ")));
        }
        let (name, address) = self.sender_identity(account);
        if address.is_empty() {
            return Err(tr!("Sign in first").into());
        }
        let empty = mail::DraftRef::default();
        let fields =
            mail::draft_fields(draft, dref.unwrap_or(&empty)).map_err(|e| format!("{e:#}"))?;
        let files = draft
            .attachments
            .iter()
            .map(|a| {
                (
                    a.name.clone(),
                    a.content_type.clone(),
                    a.bytes.clone(),
                    a.inline_id.clone(),
                )
            })
            .collect();
        imapmail::mime_from_fields(&name, &address, &fields, files).map_err(|e| format!("{e:#}"))
    }

    /// The mime of a protected draft (PGP or S/MIME), None for a plain one.
    pub(crate) fn protected_mime(
        &self,
        account: &str,
        draft: &mail::Draft,
        dref: Option<&mail::DraftRef>,
    ) -> Option<Result<Vec<u8>, String>> {
        if draft.pgp.is_some() && draft.smime.is_some() {
            return Some(Err(tr!("A mail is PGP or S/MIME, not both").into()));
        }
        if draft.pgp.is_some() {
            return Some(self.pgp_mime(account, draft, dref));
        }
        draft.smime.and_then(|m| m.some())?;
        Some(self.smime_mime(account, draft, dref))
    }

    /// Next to the cache of the open account (the demo) or the data folder.
    pub(crate) fn smime_dir(&self) -> PathBuf {
        match settings::data_dir() {
            Ok(d) if !self.demo => d.join("smime"),
            _ => self
                .paths
                .database
                .parent()
                .map(|d| d.join("smime"))
                .unwrap_or_else(|| PathBuf::from("smime")),
        }
    }

    /// A kept cert (DER) by its fingerprint.
    pub(crate) fn smime_cert(&self, fingerprint: &str) -> Option<Vec<u8>> {
        if !settings::valid_cert_fingerprint(fingerprint) {
            return None;
        }
        let path = self.smime_dir().join(format!("{fingerprint}.pem"));
        match std::fs::metadata(&path) {
            Ok(m) if m.len() <= MAX_CERT_FILE => {}
            _ => return None,
        }
        let bytes = std::fs::read(path).ok()?;
        smimemail::read_certs(&bytes)
            .ok()?
            .into_iter()
            .next()
            .filter(|d| smimemail::fingerprint(d) == fingerprint)
    }

    /// Keep a cert as a file, its fingerprint back.
    pub(crate) fn smime_save_cert(&self, der: &[u8]) -> Result<String, String> {
        let fp = smimemail::fingerprint(der);
        let pem = smimemail::to_pem(der).map_err(|e| format!("{e:#}"))?;
        let dir = self.smime_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(format!("{fp}.pem")), pem).map_err(|e| e.to_string())?;
        Ok(fp)
    }

    /// The account whose identity a mail of this account uses: its own, or for a
    /// shared mailbox the one of its owner.
    pub(crate) fn smime_key_account(&self, id: &str) -> Option<String> {
        if self.settings.smime.key_of(id).is_some() {
            return Some(id.to_owned());
        }
        match self.kind_of(id) {
            settings::AccountKind::Shared { owner, .. } if owner != id => {
                self.settings.smime.key_of(&owner).map(|_| owner)
            }
            _ => None,
        }
    }

    /// My identity of exactly this account, from the keyring (the demo: from memory).
    pub(crate) fn smime_identity_own(&self, id: &str) -> Option<smimemail::Identity> {
        let fp = self.settings.smime.key_of(id)?;
        let found = if self.demo {
            self.smime.demo_ids.get(id).cloned()
        } else {
            let text = zeroize::Zeroizing::new(vault::secret_get(&secret_name(id)?)?);
            match smimemail::Identity::from_secret(&text) {
                Ok(i) => Some(i),
                Err(e) => {
                    tracing::warn!("smime: the kept identity of {id} does not load: {e:#}");
                    None
                }
            }
        };
        found.filter(|i| smimemail::fingerprint(&i.cert) == fp)
    }

    /// Info of my cert of an account, from the public file (no keyring needed).
    pub(crate) fn smime_own_info(&self, id: &str) -> Option<smimemail::CertInfo> {
        let fp = self.settings.smime.key_of(id)?;
        self.smime_cert(fp).and_then(|d| smimemail::cert_info(&d).ok())
    }

    /// Keep an identity as the one of an account.
    pub(crate) fn smime_keep_identity(
        &mut self,
        account: &str,
        id: smimemail::Identity,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = secret_name(account) else {
            self.notice = Some(tr!("That account can not have a certificate").into());
            return;
        };
        let info = match id.info() {
            Ok(i) => i,
            Err(e) => {
                self.notice = Some(tr!("That certificate can not be used: {e}", e = format!("{:#}", e)));
                return;
            }
        };
        if !info.can_sign && !info.can_encrypt {
            self.notice = Some(tr!("That certificate is not made for mail").into());
            return;
        }
        if self.demo {
            self.smime.demo_ids.insert(account.to_owned(), id.clone());
        } else {
            let secret = match id.to_secret() {
                Ok(s) => s,
                Err(e) => {
                    self.notice = Some(tr!("The key could not be kept: {e}", e = format!("{:#}", e)));
                    return;
                }
            };
            if let Err(e) = vault::secret_set(&name, &secret) {
                self.notice = Some(tr!("The key could not go into the keyring: {e}", e = e));
                return;
            }
        }
        if let Err(e) = self.smime_save_cert(&id.cert) {
            self.notice = Some(tr!("The certificate could not be saved: {e}", e = e));
            return;
        }
        let (a, f) = (account.to_owned(), info.fingerprint.clone());
        self.update_settings(
            move |s| {
                s.smime.set_key(&a, &f);
            },
            cx,
        );
        let (_, addr) = self.sender_identity(account);
        let fits = addr.is_empty() || info.has_email(&addr);
        self.notice = Some(if fits {
            tr!("Your S/MIME certificate for {subject} is ready", subject = info.subject)
        } else {
            tr!(
                "Certificate kept, but it is not made for {addr}: receivers may warn about that", addr = addr)
        });
    }

    /// Read a .p12 the user picked, with the password asked in a dialog.
    pub(crate) fn smime_import_p12(&mut self, account: String, data: Vec<u8>, password: String, cx: &mut Context<Self>) {
        match smimemail::import_p12(&data, &password) {
            Ok(id) => self.smime_keep_identity(&account, id, cx),
            Err(smimemail::ImportError::WrongPassword) => {
                self.notice = Some(tr!("Wrong password for that file, try again").into());
            }
            Err(e) => self.notice = Some(tr!("That file can not be used: {e}", e = e)),
        }
        cx.notify();
    }

    /// The cert of someone else for an address, when we have one.
    pub(crate) fn smime_cert_of(&self, address: &str) -> Option<Vec<u8>> {
        let c = self.settings.smime.contact(address)?;
        self.smime_cert(&c.fingerprint)
    }

    /// A cert of someone else, kept for every mail address in it. `learned`: it came
    /// with a signed mail (then only for `only`, the sender, and only when it is the
    /// newest valid one). True when something changed.
    pub(crate) fn smime_add_contact_cert(
        &mut self,
        der: &[u8],
        only: Option<&str>,
        learned: bool,
        cx: &mut Context<Self>,
    ) -> Result<Vec<String>, String> {
        let info = smimemail::cert_info(der).map_err(|e| format!("{e:#}"))?;
        if !info.can_encrypt {
            return Err(tr!("that certificate can not be used to encrypt mail (no RSA key for mail)").into());
        }
        let now = now_secs();
        let addrs: Vec<String> = info
            .emails
            .iter()
            .filter(|a| only.is_none_or(|o| o.eq_ignore_ascii_case(a)))
            .cloned()
            .collect();
        if addrs.is_empty() {
            return Err(match only {
                Some(o) => tr!("the certificate is not for {address}", address = o),
                None => tr!("the certificate has no mail address in it").into(),
            });
        }
        let mut next = self.settings.smime.clone();
        let changed: Vec<String> = addrs
            .iter()
            .filter(|a| next.remember(a, &info.fingerprint, info.not_after, learned, now))
            .cloned()
            .collect();
        if changed.is_empty() {
            return Ok(changed);
        }
        self.smime_save_cert(der)?;
        self.update_settings(move |s| s.smime = next, cx);
        Ok(changed)
    }

    /// A .cer/.pem file of someone else, picked by the user.
    pub(crate) fn smime_pick_cert_file(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import certificate").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let bytes = match std::fs::metadata(&path) {
                Ok(m) if m.len() <= MAX_CERT_FILE => std::fs::read(&path).ok(),
                _ => None,
            };
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match bytes.map(|b| smimemail::read_certs(&b)) {
                    None => tr!("That file is no certificate (too big or unreadable)").into(),
                    Some(Err(e)) => tr!("That is no certificate: {e}", e = format!("{:#}", e)),
                    // the first is the person, the rest is the chain above it
                    Some(Ok(certs)) => match certs.first().map(|d| s.smime_add_contact_cert(d, None, false, cx)) {
                        Some(Ok(list)) if !list.is_empty() => tr!("Certificate kept for {list}", list = list.join(", ")),
                        Some(Ok(_)) => tr!("That certificate was kept already").into(),
                        Some(Err(e)) => tr!("Not kept: {e}", e = e),
                        None => tr!("No certificate in the file").into(),
                    },
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// A .p12/.pfx for my own account: pick the file, then the password.
    pub(crate) fn smime_pick_p12(&mut self, account: String, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import my certificate").into()),
        });
        let window = self.main_window;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let data = match std::fs::metadata(&path) {
                Ok(m) if m.len() <= smimemail::MAX_P12_FILE as u64 => std::fs::read(&path).ok(),
                _ => None,
            };
            let file = path
                .file_name()
                .map(|n| n.to_string_lossy().chars().take(80).collect::<String>())
                .unwrap_or_default();
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |s, cx| {
                    let Some(data) = data else {
                        s.notice = Some(tr!("That file is no key file (too big or unreadable)").into());
                        cx.notify();
                        return;
                    };
                    s.ask_secret(
                        tr!("Password of the certificate file"),
                        tr!("{file} is locked with a password. It is only used to open the file, the key then goes into the system keyring.", file = file),
                        tr!("Import"),
                        move |s, pw, cx| s.smime_import_p12(account, data, pw, cx),
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    pub(crate) fn smime_remove_mine(&mut self, account: String, cx: &mut Context<Self>) {
        let who = self.account_name(&account);
        self.ask(
            tr!("Remove the S/MIME certificate of {who}?", who = who),
            tr!("The private key goes out of the keyring. Mail encrypted to it can not be read anymore, unless you import the .p12 file again."),
            tr!("Remove"),
            true,
            move |s, cx| {
                if s.demo {
                    s.smime.demo_ids.remove(&account);
                } else if let Some(name) = secret_name(&account) {
                    vault::secret_delete(&name);
                }
                let a = account.clone();
                s.update_settings(move |st| st.smime.remove_key(&a), cx);
                s.notice = Some(tr!("The S/MIME certificate is removed").into());
            },
            cx,
        );
    }

    /// The whole S/MIME mail of a draft. Err says plainly what is missing.
    pub(crate) fn smime_mime(
        &self,
        account: &str,
        draft: &mail::Draft,
        dref: Option<&mail::DraftRef>,
    ) -> Result<Vec<u8>, String> {
        let Some(mode) = draft.smime.and_then(|m| m.some()) else {
            return Err(tr!("not an S/MIME mail").into());
        };
        let (_, address) = self.sender_identity(account);
        let me = self
            .smime_key_account(account)
            .and_then(|a| self.smime_identity_own(&a))
            .ok_or_else(|| {
                let who = if address.is_empty() { tr!("this account").to_owned() } else { address.clone() };
                tr!("Import an S/MIME certificate (.p12) for {who} first (Settings > Encryption)", who = who)
            })?;
        let raw = self.plain_mime(account, draft, dref, "S/MIME")?;
        let mut certs = Vec::new();
        if mode.encrypt {
            let mut missing = Vec::new();
            let now = now_secs();
            for r in draft.to.iter().chain(&draft.cc).chain(&draft.bcc) {
                let addr = mail::bare_address(r).unwrap_or(r).to_ascii_lowercase();
                let cert = self.smime_cert_of(&addr).filter(|d| {
                    smimemail::cert_info(d).is_ok_and(|i| {
                        smimemail::recipient_state(Some(&i), now) == smimemail::RecipientState::Ready
                    })
                });
                match cert {
                    Some(c) => certs.push(c),
                    None => missing.push(addr),
                }
            }
            if !missing.is_empty() {
                return Err(tr!(
                    "No valid S/MIME certificate for {missing}: they need to send you a signed mail first, or send it without encryption", missing = missing.join(", ")));
            }
        }
        let how = match (mode.sign, mode.encrypt) {
            (true, true) => smimemail::Protect::SignEncrypt,
            (false, true) => smimemail::Protect::Encrypt,
            _ => smimemail::Protect::Sign,
        };
        smimemail::protect(&raw, how, &me, &certs).map_err(|e| format!("S/MIME: {e:#}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyring_names_only_for_clean_ids() {
        assert_eq!(secret_name("primary").as_deref(), Some("smime-identity:primary"));
        assert_eq!(secret_name("../x"), None);
        assert_eq!(secret_name(""), None);
    }
}
