// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! PGP keys in the app: my keys (one per account, see pgp_mine) and the public keys
//! of others (files in the data folder, shared by all accounts). The Settings > PGP page.

use lang::tr;
use std::path::PathBuf;

use gpui::{AppContext as _, Context, Div, ParentElement as _, Styled as _, Window, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use settings::{PgpContact, valid_fingerprint};

use crate::pgp_mine::short_fp;
use crate::state::Shell;
use crate::theme::Palette;

/// What was found on an opened PGP mail.
#[derive(Debug, Clone, Default)]
pub struct PgpView {
    pub id: String,
    pub encrypted: bool,
    pub signed: bool,
    pub signer: Option<pgpmail::KeyInfo>,
    /// the From address of the mail, lower case: a good signature from a key of an other
    /// address is no proof of who sent it (a signed mail of Carol sent on as Bob)
    pub from: String,
    /// when the signer signed it, seconds since 1970
    pub signed_at: Option<i64>,
    pub error: Option<String>,
}

/// a key file bigger than this is no key
const MAX_KEY_FILE: u64 = 512 * 1024;
const KEYSERVER: &str = "https://keys.openpgp.org/vks/v1/by-email/";

/// The addresses that have an other key now.
fn replaced_by(contacts: &[PgpContact], addrs: &[String], fingerprint: &str) -> Vec<String> {
    contacts
        .iter()
        .filter(|c| c.fingerprint != fingerprint && addrs.contains(&c.address))
        .map(|c| c.address.clone())
        .collect()
}

impl Shell {
    /// Next to the cache of the open account: older versions kept the keys here, and
    /// with an other account open that is its own folder.
    fn pgp_dir_open(&self) -> PathBuf {
        self.paths
            .database
            .parent()
            .map(|d| d.join("pgp"))
            .unwrap_or_else(|| PathBuf::from("pgp"))
    }

    /// The one folder for all public keys, whatever account is open.
    fn pgp_dir(&self) -> PathBuf {
        match settings::data_dir() {
            Ok(d) if !self.demo => d.join("pgp"),
            _ => self.pgp_dir_open(),
        }
    }

    /// The armored public key of a fingerprint, from the data folder.
    pub(crate) fn pgp_public(&self, fingerprint: &str) -> Option<String> {
        if !valid_fingerprint(fingerprint) {
            return None;
        }
        let file = format!("{fingerprint}.asc");
        std::fs::read_to_string(self.pgp_dir().join(&file))
            .or_else(|_| std::fs::read_to_string(self.pgp_dir_open().join(&file)))
            .ok()
    }

    /// The public key for an address, when there is one: of a contact, else my own key
    /// when it is the address of one of my accounts.
    pub(crate) fn pgp_key_of(&self, address: &str) -> Option<String> {
        let a = address.trim().to_ascii_lowercase();
        let pgp = &self.settings.pgp;
        if let Some(c) = pgp.contacts.iter().find(|c| c.address == a) {
            return self.pgp_public(&c.fingerprint);
        }
        let mine = pgp.keys.iter().flat_map(|(id, f)| {
            // a personal account can have a other address in its key then it sends with
            [self.pgp_identity(id).1, self.sender_identity(id).1].map(|own| (own, f.as_str()))
        });
        self.pgp_public(own_key(&a, mine)?)
    }

    /// Every public key known: mine (of all accounts) and the contacts', for
    /// checking signatures.
    pub(crate) fn pgp_known(&self) -> Vec<String> {
        let pgp = &self.settings.pgp;
        let mut fps: Vec<&String> = pgp.contacts.iter().map(|c| &c.fingerprint).collect();
        for f in pgp.keys.values() {
            if !fps.contains(&f) {
                fps.push(f);
            }
        }
        fps.into_iter().filter_map(|f| self.pgp_public(f)).collect()
    }

    /// The whole mail of a draft, signed or encrypted: built here (not by the server),
    /// so the protection covers the mime. Err says plainly what is missing.
    pub(crate) fn pgp_mime(
        &self,
        account: &str,
        draft: &mail::Draft,
        dref: Option<&mail::DraftRef>,
    ) -> Result<Vec<u8>, String> {
        let Some(mode) = draft.pgp else {
            return Err("not a PGP mail".into());
        };
        // the key of the account it goes out from, never the key of an other account:
        // that has an other address in it
        let (_, address) = self.sender_identity(account);
        let secret = self.pgp_secret_for(account).ok_or_else(|| {
            let who = if address.is_empty() {
                tr!("this account").to_owned()
            } else {
                address.clone()
            };
            tr!("Make or import a PGP key for {who} first (Settings > Encryption)", who = who)
        })?;
        let raw = self.plain_mime(account, draft, dref, "PGP")?;
        let keys = match mode {
            mail::PgpMode::Sign => Vec::new(),
            mail::PgpMode::Encrypt => {
                let mut keys = Vec::new();
                let mut missing = Vec::new();
                for r in draft.to.iter().chain(&draft.cc).chain(&draft.bcc) {
                    let addr = mail::bare_address(r).unwrap_or(r).to_ascii_lowercase();
                    match self.pgp_key_of(&addr) {
                        Some(k) => keys.push(k),
                        None => missing.push(addr),
                    }
                }
                if !missing.is_empty() {
                    return Err(tr!(
                        "No PGP key for {who}: import their key in Settings > Encryption, or send it signed only",
                        who = missing.join(", ")
                    ));
                }
                keys
            }
        };
        let how = match mode {
            mail::PgpMode::Sign => pgpmail::Protect::Sign,
            mail::PgpMode::Encrypt => pgpmail::Protect::Encrypt,
        };
        pgpmail::protect(&raw, how, &secret, &keys).map_err(|e| format!("PGP: {e:#}"))
    }

    /// After a mail opened: a PGP mail (by its text or its .asc parts) is opened with
    /// the key, once per mail.
    pub(crate) fn pgp_check(&mut self, id: &str, cx: &mut Context<Self>) {
        // S/MIME has its own parts, it looks at the same moments
        self.smime_check(id, cx);
        match &self.pgp_view {
            Some(v) if v.id == id => return,
            // an other mail: the old state goes, so coming back opens it again
            Some(_) => self.pgp_view = None,
            None => {}
        }
        let by_text = self.body.as_ref().filter(|b| b.id == id).is_some_and(|b| {
            let t = |s: &str| {
                s.contains("-----BEGIN PGP MESSAGE-----") || s.contains("OpenPGP/MIME encrypted")
            };
            t(&b.text) || b.html.as_deref().is_some_and(t)
        });
        let by_files = self.attachments.iter().any(|a| {
            let n = a.name.to_ascii_lowercase();
            n == "signature.asc"
                || n == "encrypted.asc"
                || a.content_type.to_ascii_lowercase().contains("pgp")
        });
        if by_text || by_files {
            self.pgp_open(id.to_owned(), cx);
        }
    }

    fn pgp_open(&mut self, id: String, cx: &mut Context<Self>) {
        self.pgp_view = Some(PgpView {
            id: id.clone(),
            ..PgpView::default()
        });
        let mid = id.clone();
        self.server(
            tr!("Opening the PGP mail"),
            move |h| async move { mail::folders::mime(&h, &mid).await },
            move |shell, raw: String, cx| {
                if shell.selected_message.as_deref() != Some(id.as_str()) {
                    return;
                }
                let order = shell.pgp_own_order();
                let secrets = order.iter().filter_map(|a| shell.pgp_secret_own(a));
                let known = shell.pgp_known();
                let from = shell
                    .selected()
                    .map(|m| m.from_address.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                match open_with(raw.as_bytes(), secrets, &known) {
                    Ok(Some(o)) => {
                        shell.pgp_view = Some(PgpView {
                            id: id.clone(),
                            encrypted: o.encrypted,
                            signed: o.signed,
                            signer: o.signer.clone(),
                            from,
                            signed_at: o.signed_at,
                            error: None,
                        });
                        // the opened mail shows like any other, only in memory: the
                        // plain text of an encrypted mail never goes in the cache
                        if let Some(v) = imapmail::message_json(&id, &o.mail) {
                            let body = mail::parse_body(&v, &id);
                            let seal = o.encrypted.then_some(crate::compose::Seal::Pgp);
                            shell.show_opened(&id, body, seal, cx);
                        }
                    }
                    Ok(None) => shell.pgp_view = None,
                    Err(e) => {
                        shell.pgp_view = Some(PgpView {
                            id: id.clone(),
                            error: Some(format!("{e:#}")),
                            ..PgpView::default()
                        })
                    }
                }
            },
            cx,
        );
    }

    /// The bar on top of a PGP mail: encrypted, signed by whom, checked or not.
    pub(crate) fn pgp_bar(&self, id: &str, p: &Palette) -> Option<Div> {
        let v = self.pgp_view.as_ref().filter(|v| v.id == id)?;
        let (icon, color, text) = if let Some(e) = &v.error {
            (
                gpui_kit::assets::IconName::TriangleAlert,
                p.danger,
                tr!("This PGP mail could not be opened: {e}", e = e),
            )
        } else if !v.encrypted && !v.signed {
            (
                gpui_kit::assets::IconName::Info,
                p.muted,
                tr!("Opening the PGP mail...").to_owned(),
            )
        } else {
            let mut parts = Vec::new();
            if v.encrypted {
                parts.push(tr!("Encrypted").to_owned());
            }
            let for_sender = v
                .signer
                .as_ref()
                .is_some_and(|k| !v.from.is_empty() && k.addresses.contains(&v.from));
            match (&v.signer, v.signed) {
                (Some(k), _) if for_sender => parts.push(tr!(
                    "signed by {who}{date} (checked)",
                    who = k.user_ids
                        .iter()
                        .find(|u| address_in(u).is_some_and(|a| a == v.from))
                        .or(k.user_ids.first())
                        .cloned()
                        .unwrap_or_else(|| short_fp(&k.fingerprint)),
                    // the date: an old signed mail sent again by someone else gives
                    // itself away by it
                    date = v.signed_at.map(signed_on).unwrap_or_default()
                )),
                // the signature is good, but the key is of someone else then the sender
                (Some(k), _) => parts.push(tr!(
                    "signed with the key of {who}, which is not the sender {sender}",
                    who = k.user_ids
                        .first()
                        .cloned()
                        .unwrap_or_else(|| short_fp(&k.fingerprint)),
                    sender = if v.from.is_empty() { tr!("(unknown)") } else { v.from.as_str() }
                )),
                (None, true) => parts.push(
                    tr!("signed, but the signature could not be checked (no or a wrong key)").to_owned(),
                ),
                (None, false) => parts.push(tr!("not signed").to_owned()),
            }
            let good = v.signer.is_some() && for_sender;
            (
                if good {
                    gpui_kit::assets::IconName::Check
                } else {
                    gpui_kit::assets::IconName::TriangleAlert
                },
                if good { p.accent } else { p.danger },
                parts.join(", "),
            )
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .border_1()
                .border_color(color)
                .rounded_md()
                .text_sm()
                .child(div().text_color(color).child(icon))
                .child(div().flex_1().min_w_0().child(text)),
        )
    }

    pub(crate) fn pgp_save_public(&self, fingerprint: &str, armored: &str) -> Result<(), String> {
        if !valid_fingerprint(fingerprint) {
            return Err(tr!("a strange fingerprint").into());
        }
        let dir = self.pgp_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(format!("{fingerprint}.asc")), armored).map_err(|e| e.to_string())
    }

    /// A file with a key: mine for an account (secret) or of someone else (public).
    pub(crate) fn pgp_pick_file(&mut self, mine_for: Option<String>, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import key").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let text = match std::fs::metadata(&path) {
                Ok(m) if m.len() <= MAX_KEY_FILE => std::fs::read_to_string(&path).ok(),
                _ => None,
            };
            let _ = this.update(cx, |s, cx| {
                match text {
                    None => s.notice = Some(tr!("That file is no key (too big or not text)").into()),
                    Some(t) => match &mine_for {
                        Some(a) => s.pgp_keep_mine(a, &t, cx),
                        None => s.pgp_add_contact_key(&t, None, cx),
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keep a public key of someone else, for every address in it (or only `only`).
    fn pgp_add_contact_key(&mut self, armored: &str, only: Option<&str>, cx: &mut Context<Self>) {
        let info = match pgpmail::info(armored) {
            Ok(i) => i,
            Err(e) => {
                self.notice = Some(tr!("That is no usable public key: {e}", e = format!("{:#}", e)));
                return;
            }
        };
        let addrs: Vec<String> = info
            .addresses
            .iter()
            .filter(|a| only.is_none_or(|o| o.eq_ignore_ascii_case(a)))
            .cloned()
            .collect();
        if addrs.is_empty() {
            self.notice = Some(match only {
                Some(o) => tr!("The key that was found is not for {o}", o = o),
                None => tr!("The key has no mail address in it").into(),
            });
            return;
        }
        // a file from a mail can have the address of somebody else in it too, the next
        // encrypted mail to that person was then for who made the file
        let other = replaced_by(&self.settings.pgp.contacts, &addrs, &info.fingerprint);
        if other.is_empty() {
            self.pgp_keep_contact(info.fingerprint, addrs, armored, cx);
            return;
        }
        let armored = armored.to_owned();
        self.ask(
            tr!("Replace the PGP key?"),
            format!(
                "{}\n\n{}\n{}",
                tr!(
                    "You have an other key already for {who}. Mail to them is encrypted for the new key after this. Only do it when they told you themselves that it changed.",
                    who = other.join(", ")
                ),
                tr!("New key: {key}", key = short_fp(&info.fingerprint)),
                tr!("It is for: {who}", who = addrs.join(", "))
            ),
            tr!("Replace"),
            true,
            move |s, cx| s.pgp_keep_contact(info.fingerprint, addrs, &armored, cx),
            cx,
        );
    }

    fn pgp_keep_contact(&mut self, fingerprint: String, addrs: Vec<String>, armored: &str, cx: &mut Context<Self>) {
        if let Err(e) = self.pgp_save_public(&fingerprint, armored) {
            self.notice = Some(tr!("The key could not be saved: {e}", e = e));
            return;
        }
        let f = fingerprint;
        let list = addrs.clone();
        self.update_settings(
            move |s| {
                s.pgp.contacts.retain(|c| !list.contains(&c.address));
                for a in list {
                    s.pgp.contacts.push(PgpContact {
                        address: a,
                        fingerprint: f.clone(),
                    });
                }
            },
            cx,
        );
        self.notice = Some(tr!("Key kept for {addrs}", addrs = addrs.join(", ")));
    }

    /// Ask keys.openpgp.org for the key of an address (only when the user clicks).
    fn pgp_lookup(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.pgp_lookup_input else {
            return;
        };
        let address = input.read(cx).value().trim().to_ascii_lowercase();
        if !address.contains('@')
            || address.len() > 254
            || address.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            self.notice = Some(tr!("Type a mail address to look up").into());
            cx.notify();
            return;
        }
        let url = format!("{KEYSERVER}{}", encode(&address));
        self.notice = Some(tr!("Looking up {address} on keys.openpgp.org...", address = address));
        let job = self.rt.spawn(async move {
            let client = netproxy::apply(reqwest::Client::builder())
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .map_err(|e| e.to_string())?;
            let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
            if resp.status().as_u16() == 404 {
                return Err(tr!("no key published for that address").to_string());
            }
            if !resp.status().is_success() {
                return Err(tr!("the key server said {status}", status = resp.status()));
            }
            let text = resp.text().await.map_err(|e| e.to_string())?;
            if text.len() as u64 > MAX_KEY_FILE {
                return Err(tr!("the answer is too big for a key").into());
            }
            Ok(text)
        });
        cx.spawn(async move |this, cx| {
            let out = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                match out {
                    Ok(armored) => s.pgp_add_contact_key(&armored, Some(&address), cx),
                    Err(e) => s.notice = Some(tr!("No key found: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_pgp_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pgp_lookup_input.is_none() {
            self.pgp_lookup_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("someone@example.com")));
        }
    }

    pub(crate) fn page_pgp(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let pgp = &self.settings.pgp;
        let mut page = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(crate::ui::section_title("PGP", p))
            .child(div().text_sm().text_color(p.muted).child(
                tr!("Sign and encrypt mail with OpenPGP, readable in Thunderbird, GnuPG, Proton and \
                 other PGP mail programs. Every account has its own key, the secret key stays \
                 in the system keyring."),
            ));
        page = page.child(self.pgp_own_section(p, cx));
        let mut others = div()
            .flex()
            .flex_col()
            .gap_1()
            // like "Certificates of others" on the S/MIME page: title left, import right
            .child(crate::ui::title_row(
                tr!("Keys of others ({n})", n = pgp.contacts.len()),
                Button::new("pgp-import-other")
                    .icon(IconName::Upload)
                    .label(tr!("Import key file..."))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.pgp_pick_file(None, cx))),
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .pb_1()
                    .children(self.pgp_lookup_input.as_ref().map(|i| div().flex_1().min_w_0().child(Input::new(i).small())))
                    .child(
                        Button::new("pgp-lookup")
                            .icon(IconName::Search)
                            .label(tr!("Find on keys.openpgp.org"))
                            .small()
                            .outline()
                            .tooltip(tr!("Asks keys.openpgp.org for the key of this address (the address goes to that server)"))
                            .on_click(cx.listener(|this, _, _, cx| this.pgp_lookup(cx))),
                    ),
            );
        for (i, c) in pgp.contacts.iter().enumerate() {
            let addr = c.address.clone();
            others = others.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().flex_1().truncate().child(c.address.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .font_family("monospace")
                            .child(short_fp(&c.fingerprint)),
                    )
                    .child(
                        // a row in a list: a quiet bin like the colour rules, not a red button per row
                        Button::new(("pgp-contact-remove", i))
                            .icon(IconName::Trash)
                            .ghost()
                            .xsmall()
                            .tooltip(tr!("Remove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let a = addr.clone();
                                this.update_settings(
                                    move |s| s.pgp.contacts.retain(|c| c.address != a),
                                    cx,
                                );
                            })),
                    ),
            );
        }
        page.child(others)
    }
}

/// Open a PGP mail with the first own key that fits (the open account's first),
/// the keyring is only asked for the keys that are tried. A mail that is only signed
/// needs no secret at all.
fn open_with(
    raw: &[u8],
    mut secrets: impl Iterator<Item = String>,
    known: &[String],
) -> anyhow::Result<Option<pgpmail::Opened>> {
    let Some(first) = secrets.next() else {
        return pgpmail::open(raw, None, known);
    };
    let out = pgpmail::open(raw, Some(&first), known);
    if out.is_ok() {
        return out;
    }
    // encrypted to an other account of mine: try those keys, else the first error
    secrets
        .map(|s| pgpmail::open(raw, Some(&s), known))
        .find(Result::is_ok)
        .unwrap_or(out)
}

/// An address for the path of a url.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// the address between < and > of a user id, lower case
fn address_in(uid: &str) -> Option<String> {
    let start = uid.rfind('<')? + 1;
    let end = uid[start..].find('>')? + start;
    Some(uid[start..end].trim().to_ascii_lowercase())
}

/// " on 4 Dec 2026" for a time in seconds since 1970, in local time
fn signed_on(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|d| tr!(" on {date}", date = d.with_timezone(&chrono::Local).format_localized(lang::date("%-d %b %Y"), lang::locale())))
        .unwrap_or_default()
}

/// The fingerprint of my own key for an address, out of (address of the account, key).
fn own_key<'a>(address: &str, mine: impl IntoIterator<Item = (String, &'a str)>) -> Option<&'a str> {
    let address = address.trim();
    mine.into_iter()
        .find(|(own, _)| !address.is_empty() && own.trim().eq_ignore_ascii_case(address))
        .map(|(_, f)| f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn my_own_address_has_my_own_key() {
        let mine = || [("Me@X.org".to_owned(), "AA"), (String::new(), "BB")];
        assert_eq!(super::own_key("me@x.org", mine()), Some("AA"));
        assert_eq!(super::own_key("you@x.org", mine()), None);
        // a account that is not signed in has no address yet
        assert_eq!(super::own_key("", mine()), None);
    }

    use super::*;

    #[test]
    fn a_key_for_somebody_known_is_asked() {
        let c = |a: &str, f: &str| PgpContact { address: a.into(), fingerprint: f.into() };
        let have = [c("boss@x.org", "AA"), c("ann@x.org", "BB")];
        let addrs = ["mallory@x.org".to_owned(), "boss@x.org".to_owned()];
        assert_eq!(replaced_by(&have, &addrs, "CC"), ["boss@x.org"]);
        assert!(replaced_by(&have, &addrs, "AA").is_empty(), "the same key again");
        assert!(replaced_by(&have, &addrs[..1], "CC").is_empty(), "nobody known");
    }

    #[test]
    fn addresses_are_encoded_for_the_url() {
        assert_eq!(encode("a+b@x.org"), "a%2Bb%40x.org");
    }
}
