// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! My own PGP key, one per account: a key belongs to an address, so signing mail of
//! one account with the key of an other makes the receiver warn. The secret is in the
//! system keyring under a name per account, the settings keep id -> fingerprint.

use lang::tr;
use gpui::{Context, Div, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};

use crate::accounts::PRIMARY;
use crate::state::Shell;
use crate::theme::Palette;

/// keyring name of the one key from before the keys per account. Only read (and
/// deleted on "Remove" when no account uses it anymore), never written
const LEGACY_SECRET: &str = "pgp-secret";

/// Keyring name of the secret key of an account, None for a strange id.
fn secret_name(account: &str) -> Option<String> {
    settings::ExtraAccount::valid_id(account).then(|| format!("pgp-secret:{account}"))
}

impl Shell {
    /// The owner of a shared mailbox, None for every other kind.
    fn pgp_shared_owner(&self, id: &str) -> Option<String> {
        match self.kind_of(id) {
            settings::AccountKind::Shared { owner, .. } => Some(owner),
            _ => None,
        }
    }

    /// The key an account signs with: (the account it belongs to, fingerprint). A
    /// shared mailbox without its own key uses the one of its owner, no other fallback.
    pub(crate) fn pgp_key_account(&self, id: &str) -> Option<(String, String)> {
        let owner = self.pgp_shared_owner(id);
        self.settings
            .pgp
            .key_for(id, owner.as_deref())
            .map(|(a, f)| (a.to_owned(), f.to_owned()))
    }

    /// The secret key of exactly this account (its own, no owner), from the keyring.
    pub(crate) fn pgp_secret_own(&self, id: &str) -> Option<String> {
        let pgp = &self.settings.pgp;
        let fp = pgp.key_of(id)?;
        vault::secret_get(&secret_name(id)?).or_else(|| {
            // the key from before the keys per account is still under the old name
            if pgp.legacy_secret.as_deref() == Some(fp) {
                vault::secret_get(LEGACY_SECRET)
            } else {
                None
            }
        })
    }

    /// The secret key an account signs with (see `pgp_key_account`).
    pub(crate) fn pgp_secret_for(&self, id: &str) -> Option<String> {
        let (owner, _) = self.pgp_key_account(id)?;
        self.pgp_secret_own(&owner)
    }

    /// The accounts with an own key, for opening a mail: the open one (or its
    /// owner) first.
    pub(crate) fn pgp_own_order(&self) -> Vec<String> {
        let first = self.pgp_key_account(&self.active_id).map(|(a, _)| a);
        let rest = self
            .settings
            .pgp
            .keys
            .keys()
            .filter(|a| Some(*a) != first.as_ref())
            .cloned()
            .collect::<Vec<_>>();
        first.into_iter().chain(rest).collect()
    }

    /// Name and address of an account, for a new key and the From of a mail.
    pub(crate) fn pgp_identity(&self, id: &str) -> (String, String) {
        if id == self.active_id
            && let Some((n, a)) = &self.account
            && !a.is_empty()
        {
            return (n.clone(), a.clone());
        }
        if let Some(o) = self.others.iter().find(|o| o.id == id)
            && !o.address.is_empty()
        {
            return (o.name.clone(), o.address.clone());
        }
        self.settings
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| match &a.kind {
                settings::AccountKind::Shared { address, .. } => (a.name.clone(), address.clone()),
                _ => (a.name.clone(), a.address.clone()),
            })
            .unwrap_or_default()
    }

    /// The account the PGP page shows: the picked one while it still exists, else
    /// the open one.
    fn pgp_page_account(&self) -> String {
        let all = self.ordered_accounts();
        self.pgp_account
            .clone()
            .filter(|a| all.contains(a))
            .unwrap_or_else(|| self.active_id.clone())
    }

    /// Once: the single key of older versions goes to the account of its address,
    /// else to the first account. The secret stays under its old keyring name.
    pub(crate) fn pgp_migrate(&mut self, cx: &mut Context<Self>) {
        let Some(old) = self.settings.pgp.my_key.clone() else {
            return;
        };
        let addresses = self
            .pgp_public(&old)
            .and_then(|k| pgpmail::info(&k).ok())
            .map(|i| i.addresses)
            .unwrap_or_default();
        let accounts: Vec<(String, String)> = std::iter::once(PRIMARY.to_owned())
            .chain(self.settings.accounts.iter().map(|a| a.id.clone()))
            .map(|id| {
                let addr = self.pgp_identity(&id).1;
                (id, addr)
            })
            .collect();
        let moved = self.settings.pgp.clone().migrated(&addresses, &accounts);
        if let Some((id, _)) = moved.keys.iter().find(|(_, f)| **f == old) {
            tracing::info!("pgp: the old key now belongs to account {id}");
        }
        self.update_settings(move |s| s.pgp = moved, cx);
    }

    /// Keep a secret key as the key of an account.
    pub(crate) fn pgp_keep_mine(&mut self, account: &str, secret: &str, cx: &mut Context<Self>) {
        let Some(name) = secret_name(account) else {
            self.notice = Some(tr!("That account can not have a key").into());
            return;
        };
        let (public, info) = match pgpmail::public_of(secret) {
            Ok(x) => x,
            Err(e) => {
                self.notice = Some(tr!("That key can not be used: {e}", e = format!("{:#}", e)));
                return;
            }
        };
        if !settings::valid_fingerprint(&info.fingerprint) {
            self.notice = Some(tr!("That key has a strange fingerprint").into());
            return;
        }
        if let Err(e) = vault::secret_set(&name, secret) {
            self.notice = Some(tr!("The key could not go into the keyring: {e}", e = e));
            return;
        }
        if let Err(e) = self.pgp_save_public(&info.fingerprint, &public) {
            self.notice = Some(tr!("The public key could not be saved: {e}", e = e));
            return;
        }
        let (a, f) = (account.to_owned(), info.fingerprint.clone());
        self.update_settings(
            move |s| {
                s.pgp.set_key(&a, &f);
            },
            cx,
        );
        let (_, addr) = self.pgp_identity(account);
        // a key for an other address works, but the receiver will warn about it
        let fits = addr.is_empty()
            || info
                .addresses
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&addr));
        self.notice = Some(if fits {
            tr!("Your PGP key {fingerprint} is ready", fingerprint = short_fp(&info.fingerprint))
        } else {
            tr!(
                "Key {fingerprint} kept, but it is not made for {addr}: receivers may warn about that", fingerprint = short_fp(&info.fingerprint), addr = addr)
        });
    }

    /// A new key for the address of an account.
    pub(crate) fn pgp_generate(&mut self, account: &str, cx: &mut Context<Self>) {
        let (name, address) = self.pgp_identity(account);
        if address.is_empty() {
            self.notice = Some(tr!("Sign in to this account first, the key is made for its address").into());
            cx.notify();
            return;
        }
        match pgpmail::generate(&name, &address) {
            Ok((secret, _, _)) => self.pgp_keep_mine(account, &secret, cx),
            Err(e) => self.notice = Some(tr!("The key could not be made: {e}", e = format!("{:#}", e))),
        }
        cx.notify();
    }

    fn pgp_export(&mut self, account: &str, cx: &mut Context<Self>) {
        let Some(public) = self
            .settings
            .pgp
            .key_of(account)
            .and_then(|f| self.pgp_public(f))
        else {
            return;
        };
        let (_, addr) = self.pgp_identity(account);
        let file = if addr.is_empty() {
            "my-public-pgp-key.asc".to_owned()
        } else {
            format!("{}-public-pgp-key.asc", file_safe(&addr))
        };
        let dir = self.download_dir();
        let path = dir.join(file);
        self.notice = Some(
            match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, public)) {
                Ok(()) => tr!("Saved {path} (give this file to others)", path = path.display()),
                Err(e) => tr!("Saving failed: {e}", e = e),
            },
        );
        cx.notify();
    }

    fn pgp_remove_mine(&mut self, account: String, cx: &mut Context<Self>) {
        let who = self.account_name(&account);
        self.ask(
            tr!("Remove the PGP key of {who}?", who = who),
            tr!("The secret key goes out of the keyring. Mail encrypted to it can not be read anymore, unless you import the key again from a backup."),
            tr!("Remove"),
            true,
            move |s, cx| {
                if let Some(name) = secret_name(&account) {
                    vault::secret_delete(&name);
                }
                let mut pgp = s.settings.pgp.clone();
                if pgp.remove_key(&account) {
                    // no account uses the key of before the keys per account anymore
                    vault::secret_delete(LEGACY_SECRET);
                }
                s.update_settings(move |st| st.pgp = pgp, cx);
                s.notice = Some(tr!("The PGP key is removed").into());
            },
            cx,
        );
    }

    /// Top of the PGP page: the account, its key and "sign new mail".
    pub(crate) fn pgp_own_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let id = self.pgp_page_account();
        let ids = self.ordered_accounts();
        // the account on its own line at the left, one button with a list
        let pick: crate::account_menu::OnPick = std::rc::Rc::new(|this, id, cx| {
            this.pgp_account = Some(id);
            cx.notify();
        });
        let out = div()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.account_menu("pgp-account", &ids, &id, pick, p, cx).map(|b| div().flex().child(b)));
        if self.no_account() {
            return out.child(crate::ui::caption(tr!("Add an account first, a key belongs to an account."), p));
        }
        let own = self.settings.pgp.key_of(&id).map(str::to_owned);
        let via_owner = self
            .pgp_key_account(&id)
            .filter(|(a, _)| *a != id)
            .map(|(a, _)| self.account_name(&a));
        let mine = div()
            .flex()
            .flex_col()
            .gap_1()
            // air under the intro, like "Your certificate" on the S/MIME page
            .mt_3()
            .pb_2()
            .border_b_1()
            .border_color(p.border);
        // title left, buttons right, like the rows of the S/MIME page
        let mine = match own {
            Some(f) => mine
                .child(crate::ui::title_row(tr!("Your key"), self.pgp_key_buttons(&id, p, cx)))
                .child(div().text_sm().font_family("monospace").child(spaced_fp(&f))),
            None => mine.child(crate::ui::title_row(
                match &via_owner {
                    Some(o) => tr!("This shared mailbox uses the key of {o}", o = o),
                    None => tr!("This account has no PGP key yet").to_owned(),
                },
                self.pgp_new_buttons(&id, cx),
            )),
        };
        let signs = self.settings.pgp.signs(&id);
        let flip = id.clone();
        out.child(mine).child(
            crate::ui::toggle_row(
                "pgp-sign-default",
                tr!("Sign new mail"),
                Some(tr!("Every new mail of this account is signed, turn it off per mail under Options")),
                signs,
                p,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let a = flip.clone();
                this.update_settings(move |s| s.pgp.set_signs(&a, !signs), cx);
            })),
        )
    }

    fn pgp_key_buttons(&self, id: &str, _p: &Palette, cx: &mut Context<Self>) -> Div {
        let (e, r) = (id.to_owned(), id.to_owned());
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("pgp-export")
                    .icon(IconName::Download)
                    .label(tr!("Save my public key"))
                    .small()
                    .outline()
                    .tooltip(tr!("A file to give to the people who want to send you encrypted mail"))
                    .on_click(cx.listener(move |this, _, _, cx| this.pgp_export(&e, cx))),
            )
            .child(
                Button::new("pgp-remove")
                    .icon(IconName::Trash)
                    .label(tr!("Remove"))
                    .small()
                    .danger().outline()
                    .on_click(cx.listener(move |this, _, _, cx| this.pgp_remove_mine(r.clone(), cx))),
            )
    }

    fn pgp_new_buttons(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let (g, i) = (id.to_owned(), id.to_owned());
        let addr = self.pgp_identity(id).1;
        let tip = if addr.is_empty() {
            tr!("A new key for the address of this account (ed25519)").to_owned()
        } else {
            tr!("A new key for {addr} (ed25519)", addr = addr)
        };
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("pgp-new")
                    .label(tr!("Make a key"))
                    .small()
                    .primary()
                    .tooltip(tip)
                    .on_click(cx.listener(move |this, _, _, cx| this.pgp_generate(&g, cx))),
            )
            .child(
                Button::new("pgp-import-mine")
                    .icon(IconName::Upload)
                    .label(tr!("Import my secret key..."))
                    .small()
                    .outline()
                    .tooltip(tr!("An armored secret key (.asc) from GnuPG or Thunderbird, without a password"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.pgp_pick_file(Some(i.clone()), cx)),
                    ),
            )
    }
}

pub(crate) fn spaced_fp(f: &str) -> String {
    f.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn short_fp(f: &str) -> String {
    let n = f.len();
    spaced_fp(f.get(n.saturating_sub(16)..).unwrap_or(f))
}

/// An address as part of a file name: letters, digits, dot, dash, the rest `_`.
fn file_safe(s: &str) -> String {
    s.chars()
        .take(100)
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' => c,
            _ => '_',
        })
        .collect::<String>()
        .trim_start_matches('.')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_names_only_for_clean_ids() {
        assert_eq!(secret_name("primary").as_deref(), Some("pgp-secret:primary"));
        assert_eq!(secret_name("acc2").as_deref(), Some("pgp-secret:acc2"));
        assert_eq!(secret_name("../x"), None);
        assert_eq!(secret_name(""), None);
        assert_eq!(secret_name("a:b"), None);
    }

    #[test]
    fn export_file_names_are_safe() {
        assert_eq!(file_safe("me@x.org"), "me_x.org");
        assert_eq!(file_safe("../a/b"), "_a_b");
        assert_eq!(short_fp("0123456789ABCDEF0123456789ABCDEF01234567"), "89AB CDEF 0123 4567");
    }
}
