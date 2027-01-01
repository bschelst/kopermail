// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Add another mail account": imap or pop3 for reading, smtp for sending, with the
//! servers of the big providers filled in from the address. The password goes to the
//! system keyring, never to the settings file. A gmail address can sign in with google
//! when the user has set an own google client.

use lang::tr;
use std::sync::{Arc, Mutex};

use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    Styled as _, Window, div,
};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use outlook_core::SessionState;
use session::TokenCache;
use settings::{AccountKind, ExtraAccount};

use crate::accounts::AccountRt;
use crate::state::Shell;
use crate::theme::Palette;

pub struct ImapForm {
    address: Entity<InputState>,
    name: Entity<InputState>,
    imap_host: Entity<InputState>,
    imap_port: Entity<InputState>,
    smtp_host: Entity<InputState>,
    smtp_port: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    pub error: Option<String>,
    /// pop3 in stead of imap
    pub pop: bool,
    pub leave: crate::pop_fields::LeaveFields,
    /// opened as "Gmail": the google sign-in is offered before an address is typed
    pub gmail: bool,
    /// the test sign-in runs, Add account waits for it
    pub checking: bool,
    /// the fields of a failed test: a second Add with the same fields adds it anyway
    /// (offline, captive portal, a server that limits the logins)
    pub failed_test: Option<u64>,
}

/// imap host, smtp host, smtp port for a known mail domain
fn preset(domain: &str) -> Option<(&'static str, &'static str, u16)> {
    Some(match domain {
        "gmail.com" | "googlemail.com" => ("imap.gmail.com", "smtp.gmail.com", 465),
        "icloud.com" | "me.com" | "mac.com" => ("imap.mail.me.com", "smtp.mail.me.com", 587),
        d if is_yahoo_domain(d) => ("imap.mail.yahoo.com", "smtp.mail.yahoo.com", 465),
        // aol runs on the systems of yahoo, but with servers of its own
        "aol.com" | "aim.com" => ("imap.aol.com", "smtp.aol.com", 465),
        "fastmail.com" | "fastmail.fm" => ("imap.fastmail.com", "smtp.fastmail.com", 465),
        "gmx.com" | "gmx.net" | "gmx.de" => ("imap.gmx.com", "mail.gmx.com", 587),
        "zoho.com" => ("imap.zoho.com", "smtp.zoho.com", 465),
        "proton.me" | "protonmail.com" => ("127.0.0.1", "127.0.0.1", 1025),
        _ => return None,
    })
}

/// yahoo.com, ymail, rocketmail and the country ones (yahoo.co.uk, yahoo.fr, ...).
/// Not yahoo.co.jp: that is a other company with other servers
fn is_yahoo_domain(domain: &str) -> bool {
    if matches!(domain, "ymail.com" | "rocketmail.com") {
        return true;
    }
    // yahoo.<tld>, yahoo.co.<cc> or yahoo.com.<cc>: only short parts, so no yahoo.evil.org
    let Some(rest) = domain.strip_prefix("yahoo.") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    domain != "yahoo.co.jp"
        && parts.len() <= 2
        && parts.iter().all(|p| (2..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_lowercase()))
}

/// the pop3 server of a known provider, from its imap server (icloud has none)
fn pop_host_of(imap: &str) -> Option<String> {
    if imap.ends_with("me.com") || imap == "127.0.0.1" {
        return None;
    }
    imap.strip_prefix("imap.").map(|rest| format!("pop.{rest}"))
}

/// A port as typed: 1 to 65535, else None.
pub(crate) fn parse_port(s: &str) -> Option<u16> {
    s.trim().parse::<u16>().ok().filter(|p| *p > 0)
}

fn domain_of(address: &str) -> Option<String> {
    address
        .trim()
        .rsplit_once('@')
        .map(|(_, d)| d.to_ascii_lowercase())
        .filter(|d| d.contains('.'))
}

impl Shell {
    pub fn open_imap_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_mail_form(false, window, cx);
    }

    /// The add form, for pop3 when `pop`.
    pub fn open_mail_form(&mut self, pop: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = |hint: &str, v: &str, window: &mut Window, cx: &mut Context<Self>| {
            let (hint, v) = (hint.to_owned(), v.to_owned());
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(v)
            })
        };
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Password (for Gmail, iCloud, Yahoo: an app password)"))
                .masked(true)
        });
        let address = field("you@example.com", "", window, cx);
        // ready to type, and Esc/Enter reach the form
        address.update(cx, |s, cx| s.focus(window, cx));
        self.imap_form = Some(ImapForm {
            address,
            name: field(tr!("Your name, shown to the people you mail"), "", window, cx),
            imap_host: field(if pop { "pop.example.com" } else { "imap.example.com" }, "", window, cx),
            imap_port: field(
                if pop { tr!("995 or 110") } else { tr!("993 or 143") },
                if pop { "995" } else { "993" },
                window,
                cx,
            ),
            smtp_host: field("smtp.example.com", "", window, cx),
            smtp_port: field(tr!("465 or 587"), "465", window, cx),
            username: field(tr!("User name, mostly the address"), "", window, cx),
            password,
            error: None,
            pop,
            leave: crate::pop_fields::LeaveFields::new(Default::default(), window, cx),
            gmail: false,
            checking: false,
            failed_test: None,
        });
        cx.notify();
    }

    /// The add form for gmail: imap with the gmail servers filled in.
    pub fn open_gmail_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_preset_form("gmail.com", window, cx);
    }

    /// The add form for yahoo, its servers filled in. It needs a app password.
    pub fn open_yahoo_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_preset_form("yahoo.com", window, cx);
    }

    /// The imap add form with the servers of a known `domain` already in.
    fn open_preset_form(&mut self, domain: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_mail_form(false, window, cx);
        let (Some(f), Some((imap, smtp, port))) = (self.imap_form.as_mut(), preset(domain)) else {
            return;
        };
        f.gmail = domain == "gmail.com";
        let fill = [
            (f.address.clone(), format!("@{domain}"), true),
            (f.imap_host.clone(), imap.to_owned(), false),
            (f.smtp_host.clone(), smtp.to_owned(), false),
            (f.smtp_port.clone(), port.to_string(), false),
        ];
        for (e, v, hint) in fill {
            if hint {
                e.update(cx, |s, cx| s.set_placeholder(format!("you{v}"), window, cx));
            } else {
                e.update(cx, |s, cx| s.set_value(v, window, cx));
            }
        }
        cx.notify();
    }

    /// IMAP or POP3: the port follows when it was the default of the other.
    fn mail_form_kind(&mut self, pop: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.imap_form.as_mut() else {
            return;
        };
        if f.pop == pop {
            return;
        }
        f.pop = pop;
        f.error = None;
        let (port, host) = (f.imap_port.clone(), f.imap_host.clone());
        let (from, to) = if pop { ("993", "995") } else { ("995", "993") };
        if port.read(cx).value().trim() == from {
            port.update(cx, |s, cx| s.set_value(to, window, cx));
        }
        let (host_hint, port_hint) = if pop {
            ("pop.example.com", tr!("995 or 110"))
        } else {
            ("imap.example.com", tr!("993 or 143"))
        };
        host.update(cx, |s, cx| s.set_placeholder(host_hint, window, cx));
        port.update(cx, |s, cx| s.set_placeholder(port_hint, window, cx));
        let h = host.read(cx).value().trim().to_ascii_lowercase();
        let other = if pop {
            pop_host_of(&h)
        } else {
            h.strip_prefix("pop.").map(|r| format!("imap.{r}"))
        };
        if let Some(o) = other {
            host.update(cx, |s, cx| s.set_value(o, window, cx));
        }
        cx.notify();
    }

    /// The servers of a known provider, from the domain of the address.
    fn imap_fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.imap_form else {
            return;
        };
        let address = f.address.read(cx).value().to_string();
        let Some((imap, smtp, port)) = domain_of(&address).as_deref().and_then(preset) else {
            if let Some(f) = self.imap_form.as_mut() {
                f.error = Some(tr!("No known servers for this address, fill them in yourself").into());
            }
            cx.notify();
            return;
        };
        let set =
            |e: &Entity<InputState>, v: String, window: &mut Window, cx: &mut Context<Self>| {
                e.update(cx, |s, cx| s.set_value(v, window, cx));
            };
        let pop = f.pop;
        let (ih, ip, sh, sp, un) = (
            f.imap_host.clone(),
            f.imap_port.clone(),
            f.smtp_host.clone(),
            f.smtp_port.clone(),
            f.username.clone(),
        );
        let host = if pop {
            pop_host_of(imap).unwrap_or_else(|| imap.to_owned())
        } else {
            imap.to_owned()
        };
        set(&ih, host, window, cx);
        set(&ip, if pop { "995" } else { "993" }.into(), window, cx);
        set(&sh, smtp.into(), window, cx);
        set(&sp, port.to_string(), window, cx);
        set(&un, address.trim().to_owned(), window, cx);
        cx.notify();
    }

    fn imap_save(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.imap_form else {
            return;
        };
        if f.checking {
            return;
        }
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        let (address, name, password) = (
            read(&f.address),
            read(&f.name),
            f.password.read(cx).value().to_string(),
        );
        let leave = if f.pop { Some(f.leave.read(cx)) } else { None };
        let fields = [&f.imap_host, &f.imap_port, &f.smtp_host, &f.smtp_port, &f.username].map(read);
        let kind = match leave.transpose() {
            Ok(pop) => crate::account_edit::check_server(&crate::account_edit::ServerInput {
                address: &address,
                imap_host: &fields[0],
                imap_port: &fields[1],
                smtp_host: &fields[2],
                smtp_port: &fields[3],
                username: &fields[4],
                pop,
            }),
            Err(e) => Err(e),
        };
        let problem = match &kind {
            Err(e) => Some((*e).to_owned()),
            Ok(_) if password.is_empty() => Some(tr!("The password is missing").to_owned()),
            Ok(_) if self.settings.accounts.len() + 1 >= settings::MAX_ACCOUNTS => Some(too_many()),
            Ok(_) => None,
        };
        let kind = match (problem, kind) {
            (None, Ok(k)) => k,
            (p, _) => {
                if let Some(f) = self.imap_form.as_mut() {
                    f.error = Some(p.unwrap_or_else(|| tr!("Check the fields of the form").to_owned()));
                }
                cx.notify();
                return;
            }
        };
        // first a sign in: a wrong password shows here in the form, not later as a
        // failed session in the status bar. The demo has no servers
        let test = match &kind {
            _ if self.demo => None,
            AccountKind::Imap { imap_host, imap_port, smtp_host, smtp_port, username, .. } => {
                Some((imap_host, *imap_port, smtp_host, *smtp_port, username, false))
            }
            AccountKind::Pop { pop_host, pop_port, smtp_host, smtp_port, username, .. } => {
                Some((pop_host, *pop_port, smtp_host, *smtp_port, username, true))
            }
            _ => None,
        };
        let Some((host, port, smtp_host, smtp_port, username, pop)) = test else {
            self.finish_imap_save(address, name, password, kind, cx);
            return;
        };
        let tried = test_key(&address, host, port, username, &password, pop);
        if self.imap_form.as_ref().and_then(|f| f.failed_test) == Some(tried) {
            self.finish_imap_save(address, name, password, kind, cx);
            return;
        }
        let account = imapmail::Account {
            address: address.clone(),
            name: name.clone(),
            imap_host: host.clone(),
            imap_port: port,
            smtp_host: smtp_host.clone(),
            smtp_port,
            username: username.clone(),
        };
        // the form this test belongs to: after Cancel and a new form the answer is old
        let Some(form) = self.imap_form.as_mut().map(|f| {
            f.checking = true;
            f.error = None;
            f.address.entity_id()
        }) else {
            return;
        };
        let pass = password.clone();
        let job = self.rt.spawn(async move { imapmail::check_login(&account, &pass, pop).await });
        cx.spawn(async move |this, cx| {
            let answer = match job.await {
                Ok(r) => r.map_err(|e| format!("{e:#}")),
                Err(e) => Err(tr!("the test stopped: {e}", e = e)),
            };
            let _ = this.update(cx, |s, cx| {
                // closed with Cancel in the mean time: nothing to save
                let Some(f) = s.imap_form.as_mut().filter(|f| f.address.entity_id() == form) else {
                    return;
                };
                f.checking = false;
                match answer {
                    Ok(()) => s.finish_imap_save(address, name, password, kind, cx),
                    Err(e) => {
                        tracing::info!("new mail account: test sign-in failed: {e}");
                        f.failed_test = Some(tried);
                        f.error = Some(tr!(
                            "Sign-in did not work: {e}. Fix the fields, or press Add account again to add it anyway",
                            e = e
                        ));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The password in the keyring and the account in the settings, after the test.
    fn finish_imap_save(
        &mut self,
        address: String,
        name: String,
        password: String,
        kind: AccountKind,
        cx: &mut Context<Self>,
    ) {
        let id = format!("a{}", chrono::Utc::now().timestamp_millis());
        if let Err(e) = vault::secret_set(&crate::accounts::imap_secret_name(&id), &password) {
            if let Some(f) = self.imap_form.as_mut() {
                f.error = Some(tr!("The password could not go into the keyring: {e}", e = e));
            }
            cx.notify();
            return;
        }
        match self.new_imap_account(id, address, name, kind, cx) {
            Ok(()) => self.imap_form = None,
            Err(e) => {
                if let Some(f) = self.imap_form.as_mut() {
                    f.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn new_imap_account(
        &mut self,
        id: String,
        address: String,
        name: String,
        kind: AccountKind,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (store, database, dir) = self
            .account_cache(&id)
            .map_err(|e| tr!("The account can not be made: {e}", e = format!("{e:#}")))?;
        tracing::info!("adding mail server account {id}");
        let entry = ExtraAccount {
            id: id.clone(),
            address: address.clone(),
            name: name.clone(),
            kind: kind.clone(),
        };
        self.update_settings(move |s| s.accounts.push(entry), cx);
        let mut rt = AccountRt {
            id,
            name,
            address,
            store: Arc::new(Mutex::new(store)),
            handle: None,
            tokens: TokenCache::default(),
            session: SessionState::Idle,
            profile: dir.join("browser-profile"),
            database,
            task: None,
            pump: None,
            syncing: false,
            last_full_tree: None,
            photo: None,
            unread_count: 0,
            kind,
            folders: Vec::new(),
            ranks: Default::default(),
        };
        self.start_imap(&mut rt, cx);
        let new_id = rt.id.clone();
        self.others.push(rt);
        self.refresh_mcp_accounts();
        self.open_if_first(&new_id, cx);
        self.notice = Some(tr!("Account added, it signs in now").into());
        Ok(())
    }

    /// The form under "Add account" on the Account page.
    pub(crate) fn imap_form_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.imap_form.as_ref()?;
        let row = |label: &'static str, e: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(crate::theme::spx(130.))
                        .text_sm()
                        .text_color(p.muted)
                        .child(label),
                )
                .child(div().flex_1().child(Input::new(e).small()))
        };
        let mut col = div()
            .flex()
            .flex_col()
            // Esc is Cancel (not the whole settings), Enter is Add account
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                match crate::modal::answer_for(&k.key, &k.modifiers, true) {
                    Some(crate::modal::Answer::Cancel) => {
                        cx.stop_propagation();
                        this.imap_form = None;
                        cx.notify();
                    }
                    Some(crate::modal::Answer::Default) => {
                        cx.stop_propagation();
                        this.imap_save(cx);
                    }
                    None => {}
                }
            }))
            .gap_2()
            .p_4()
            .mt_3()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Other mail account")))
                    .child(self.mail_kind_toggle(f.pop, cx)),
            )
            .child(div().text_sm().text_color(p.muted).child(if f.pop {
                tr!("POP3 takes the mails off the server into this computer. Use IMAP when you read \
                 your mail on more devices.")
            } else {
                tr!("Gmail, iCloud and Yahoo need an app password: make one on the security page of your \
                 account (two-step verification has to be on). The password stays in the keyring.")
            }))
            .child(
                div().flex().gap_2().items_end().child(div().flex_1().child(row(tr!("Email address"), &f.address))).child(
                    Button::new("imap-fill")
                        .outline()
                        .label(tr!("Fill in servers"))
                        .small()
                        .tooltip(tr!("The servers of Gmail, iCloud, Yahoo, Fastmail... from the address"))
                        .on_click(cx.listener(|this, _, window, cx| this.imap_fill(window, cx))),
                ),
            )
            .child(row(tr!("Your name"), &f.name))
            .children(self.gmail_offer(f, p, cx))
            .child(row(if f.pop { tr!("POP3 server") } else { tr!("IMAP server") }, &f.imap_host))
            .child(row(if f.pop { tr!("POP3 port") } else { tr!("IMAP port") }, &f.imap_port))
            .child(row(tr!("SMTP server"), &f.smtp_host))
            .child(row(tr!("SMTP port"), &f.smtp_port))
            .child(row(tr!("User name"), &f.username))
            .child(row(tr!("Password"), &f.password));
        if f.pop {
            col = col.child(crate::pop_fields::leave_view(
                &f.leave,
                ["add-pop-keep", "add-pop-deleted"],
                |sh| sh.imap_form.as_mut().map(|f| &mut f.leave),
                p,
                cx,
            ));
        }
        if let Some(e) = &f.error {
            col = col.child(div().text_sm().text_color(p.danger).child(e.clone()));
        }
        Some(
            col.child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(Button::new("imap-cancel").label(tr!("Cancel")).small().outline().on_click(
                        cx.listener(|this, _, _, cx| {
                            this.imap_form = None;
                            cx.notify();
                        }),
                    ))
                    .child(
                        Button::new("imap-save")
                            .label(if f.checking { tr!("Checking the sign-in...") } else { tr!("Add account") })
                            .loading(f.checking)
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.imap_save(cx))),
                    ),
            ),
        )
    }
}

impl Shell {
    /// IMAP | POP3, two buttons side by side
    fn mail_kind_toggle(&self, pop: bool, cx: &mut Context<Self>) -> Div {
        let pick = |id: &'static str, label: &'static str, on: bool, to_pop: bool, cx: &mut Context<Self>| {
            let b = Button::new(id).label(label).xsmall();
            let b = if on { b.primary() } else { b.outline() };
            b.on_click(cx.listener(move |this, _, window, cx| this.mail_form_kind(to_pop, window, cx)))
        };
        div()
            .flex()
            .gap_1()
            .child(pick("mail-kind-imap", "IMAP", !pop, false, cx))
            .child(pick("mail-kind-pop", "POP3", pop, true, cx))
    }

    /// For a gmail address over imap: "Sign in with Google" when a client is set, else
    /// a short word on how to get it (the app password works without).
    fn gmail_offer(&self, f: &ImapForm, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let address = f.address.read(cx).value().to_string();
        if f.pop || !(f.gmail || crate::google_signin::is_gmail_address(&address)) {
            return None;
        }
        let box_ = div()
            .flex()
            .items_center()
            .gap_3()
            .p_2()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .text_sm();
        if !self.google_ready() {
            return Some(box_.child(div().flex_1().min_w_0().text_color(p.muted).child(
                tr!("Sign in with Google needs your own Google client id (Settings > Accounts > \
                 Google sign-in). Without it Gmail works with an app password below."),
            )));
        }
        let waiting = self.google_wait.clone();
        Some(
            box_.child(
                Button::new("imap-google")
                    .label(tr!("Sign in with Google"))
                    .small()
                    .primary()
                    .disabled(waiting.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.gmail_add(cx))),
            )
            .child(div().flex_1().text_color(p.muted).child(
                waiting.unwrap_or_else(|| tr!("No password needed, the browser opens for the sign-in").into()),
            )),
        )
    }

    fn gmail_add(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.imap_form else {
            return;
        };
        let address = f.address.read(cx).value().trim().to_string();
        let good = address.len() <= 254
            && address.split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains('.'))
            && !address.chars().any(|c| c.is_control() || c.is_whitespace());
        if !good {
            if let Some(f) = self.imap_form.as_mut() {
                f.error = Some(tr!("Type your Gmail address first").into());
            }
            cx.notify();
            return;
        }
        let name: String = f
            .name
            .read(cx)
            .value()
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        if self.settings.accounts.len() + 1 >= settings::MAX_ACCOUNTS {
            if let Some(f) = self.imap_form.as_mut() {
                f.error = Some(too_many());
            }
            cx.notify();
            return;
        }
        self.start_google_sign_in(
            crate::google_signin::GoogleTarget::New {
                address,
                name: name.trim().to_owned(),
            },
            cx,
        );
    }
}

/// The first account and the ones next to it together, see settings::MAX_ACCOUNTS
fn too_many() -> String {
    tr!(
        "Kopermail holds at most {n} accounts in one window: remove one first in Settings > Accounts",
        n = settings::MAX_ACCOUNTS
    )
}

/// A fingerprint of the fields that were tested, the password not kept as text.
fn test_key(address: &str, host: &str, port: u16, username: &str, password: &str, pop: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (address, host, port, username, password, pop).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_domains_get_their_servers() {
        assert_eq!(domain_of(" Me@GMail.com ").as_deref(), Some("gmail.com"));
        assert_eq!(preset("gmail.com").map(|p| p.0), Some("imap.gmail.com"));
        assert_eq!(preset("example.org"), None);
        for d in ["yahoo.com", "yahoo.co.uk", "yahoo.fr", "ymail.com", "rocketmail.com"] {
            assert_eq!(preset(d).map(|p| p.0), Some("imap.mail.yahoo.com"), "{d}");
        }
        // yahoo japan is an other company
        assert_eq!(preset("yahoo.co.jp"), None);
        assert_eq!(preset("yahoo.evil.org"), None);
        assert_eq!(preset("yahoo.com.br").map(|p| p.0), Some("imap.mail.yahoo.com"));
        assert_eq!(preset("aol.com").map(|p| (p.0, p.1)), Some(("imap.aol.com", "smtp.aol.com")));
        assert_eq!(pop_host_of("imap.aol.com").as_deref(), Some("pop.aol.com"));
        assert_eq!(domain_of("nope"), None);
        assert_eq!(pop_host_of("imap.gmail.com").as_deref(), Some("pop.gmail.com"));
        assert_eq!(pop_host_of("imap.mail.me.com"), None);
    }
}
