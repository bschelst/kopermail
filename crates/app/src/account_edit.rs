// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Edit" on an account line of Settings > Account: its own name and colour for every
//! account, the servers and password of an imap account, the address and the owner
//! of a shared mailbox. Microsoft 365 and Outlook.com sign in in the browser, there
//! is nothing more to change. After a change of the connection the account starts
//! again with the new settings.

use lang::tr;
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use settings::AccountKind;

use crate::accounts::PRIMARY;
use crate::imap_form::parse_port;
use crate::state::Shell;
use crate::theme::Palette;
use crate::views::folders::ACCOUNT_PALETTE;

/// the owner list of a shared mailbox scrolls above this
const MENU_MAX_H: f32 = 320.;

/// The server fields of an imap account.
pub struct ServerFields {
    address: Entity<InputState>,
    sender: Entity<InputState>,
    imap_host: Entity<InputState>,
    imap_port: Entity<InputState>,
    smtp_host: Entity<InputState>,
    smtp_port: Entity<InputState>,
    username: Entity<InputState>,
    /// empty keeps the one in the keyring
    password: Entity<InputState>,
    /// a pop3 account: its leave-on-server options
    pub(crate) pop: Option<crate::pop_fields::LeaveFields>,
    /// how an imap account logs in (google: no password field)
    pub(crate) auth: settings::MailAuth,
}

impl ServerFields {
    pub(crate) fn imap_host_value(&self, cx: &Context<Shell>) -> String {
        self.imap_host.read(cx).value().trim().to_string()
    }
}

pub struct AccountEdit {
    pub(crate) id: String,
    label: Entity<InputState>,
    color: Option<u8>,
    pub(crate) server: Option<ServerFields>,
    /// shared mailbox: its address and the account whose session opens it
    shared: Option<(Entity<InputState>, String)>,
    /// microsoft 365 with Rusty Teams for meetings: its --account there
    teams: Option<Entity<InputState>>,
    error: Option<String>,
}

/// What the server fields say, checked. The error is for the form.
pub(crate) struct ServerInput<'a> {
    pub address: &'a str,
    pub imap_host: &'a str,
    pub imap_port: &'a str,
    pub smtp_host: &'a str,
    pub smtp_port: &'a str,
    pub username: &'a str,
    /// a pop3 account with these options, None: imap
    pub pop: Option<settings::PopLeave>,
}

pub(crate) fn check_server(i: &ServerInput) -> Result<AccountKind, &'static str> {
    let address = i.address.trim();
    if address.len() > 254
        || address.split_once('@').is_none_or(|(u, d)| u.is_empty() || !d.contains('.'))
        || address.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(tr!("The mail address looks wrong"));
    }
    let imap_port = parse_port(i.imap_port).ok_or(if i.pop.is_some() {
        tr!("The POP3 port is a number from 1 to 65535")
    } else {
        tr!("The IMAP port is a number from 1 to 65535")
    })?;
    let smtp_port = parse_port(i.smtp_port).ok_or(tr!("The SMTP port is a number from 1 to 65535"))?;
    let (host, smtp_host, username) = (
        i.imap_host.trim().to_ascii_lowercase(),
        i.smtp_host.trim().to_ascii_lowercase(),
        i.username.trim().to_owned(),
    );
    let kind = match i.pop {
        Some(leave) => AccountKind::Pop {
            pop_host: host,
            pop_port: imap_port,
            smtp_host,
            smtp_port,
            username,
            leave,
        },
        None => AccountKind::Imap {
            imap_host: host,
            imap_port,
            smtp_host,
            smtp_port,
            username,
            auth: settings::MailAuth::Password,
        },
    };
    if !settings::valid_host(i.imap_host.trim()) {
        return Err(if i.pop.is_some() {
            tr!("The POP3 server is no server name (like pop.example.com)")
        } else {
            tr!("The IMAP server is no server name (like imap.example.com)")
        });
    }
    if !settings::valid_host(i.smtp_host.trim()) {
        return Err(tr!("The SMTP server is no server name (like smtp.example.com)"));
    }
    if !kind.is_valid() {
        return Err(tr!("The user name is missing or too long"));
    }
    Ok(kind)
}

/// Two imap connections that open an other mailbox. Port and smtp server do not matter,
/// a server name has no capitals.
fn other_imap_mailbox(old: &AccountKind, new: &AccountKind) -> bool {
    match (old, new) {
        (
            AccountKind::Imap { imap_host: h1, username: u1, .. },
            AccountKind::Imap { imap_host: h2, username: u2, .. },
        ) => !h1.eq_ignore_ascii_case(h2) || u1 != u2,
        _ => false,
    }
}

fn forget_waiting(store: &std::sync::Mutex<store::Store>, account: &str) -> Result<usize, String> {
    let mut s = store.lock().map_err(|_| tr!("the cache is locked").to_owned())?;
    drop_waiting(&mut s, account)
}

fn drop_waiting(s: &mut store::Store, account: &str) -> Result<usize, String> {
    let gone = s.pending_clear(account).map_err(|e| e.to_string())?;
    if gone > 0 {
        tracing::warn!("account {account}: {gone} waiting change(s) of the old mailbox dropped");
    }
    Ok(gone)
}

/// The mails and what waits under one lock: a rules pass that still runs can put a new
/// change in the queue, but without its mail it finds nothing after this.
fn forget_old_mailbox(store: &std::sync::Mutex<store::Store>, account: &str) -> Result<(), String> {
    let mut s = store.lock().map_err(|_| tr!("the cache is locked").to_owned())?;
    drop_waiting(&mut s, account)?;
    s.clear().map_err(|e| e.to_string())
}

fn field(hint: &str, v: &str, window: &mut Window, cx: &mut Context<Shell>) -> Entity<InputState> {
    let (hint, v) = (hint.to_owned(), v.to_owned());
    cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(v))
}

impl Shell {
    /// The account as it is in the settings, None for the first one (it has no entry).
    pub(crate) fn extra_entry(&self, id: &str) -> Option<settings::ExtraAccount> {
        self.settings.accounts.iter().find(|a| a.id == id).cloned()
    }

    /// The Teams account field: only microsoft 365, and only when meetings go to Rusty
    /// Teams (for the app or the browser it means nothing).
    fn teams_field_shown(&self, kind: &AccountKind) -> bool {
        matches!(kind, AccountKind::Microsoft)
            && self.settings.general.teams_meetings == settings::TeamsOpen::RustyTeams
    }

    pub(crate) fn open_account_edit(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.extra_entry(&id);
        if entry.is_none() && id != PRIMARY {
            self.notice = Some(tr!("That account is not there anymore").into());
            cx.notify();
            return;
        }
        let label = self.custom_label(&id).unwrap_or_default();
        let label = field(tr!("A name of your own, empty: the address"), &label, window, cx);
        label.update(cx, |s, cx| s.focus(window, cx));
        let kind = entry.as_ref().map(|e| e.kind.clone()).unwrap_or_default();
        let server = match &kind {
            AccountKind::Imap {
                imap_host: host,
                imap_port: port,
                smtp_host,
                smtp_port,
                username,
                ..
            }
            | AccountKind::Pop {
                pop_host: host,
                pop_port: port,
                smtp_host,
                smtp_port,
                username,
                ..
            } => {
                let pop = match &kind {
                    AccountKind::Pop { leave, .. } => {
                        Some(crate::pop_fields::LeaveFields::new(*leave, window, cx))
                    }
                    _ => None,
                };
                let auth = match &kind {
                    AccountKind::Imap { auth, .. } => *auth,
                    _ => settings::MailAuth::Password,
                };
                let host_hint = if pop.is_some() { "pop.example.com" } else { "imap.example.com" };
                let port_hint = if pop.is_some() { tr!("995 or 110") } else { tr!("993 or 143") };
                let (address, sender) = entry
                    .as_ref()
                    .map(|e| (e.address.clone(), e.name.clone()))
                    .unwrap_or_default();
                Some(ServerFields {
                    address: field("you@example.com", &address, window, cx),
                    sender: field(tr!("Your name, shown to the people you mail"), &sender, window, cx),
                    imap_host: field(host_hint, host, window, cx),
                    imap_port: field(port_hint, &port.to_string(), window, cx),
                    smtp_host: field("smtp.example.com", smtp_host, window, cx),
                    smtp_port: field(tr!("465 or 587"), &smtp_port.to_string(), window, cx),
                    username: field(tr!("User name, mostly the address"), username, window, cx),
                    password: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(tr!("Empty: keep the saved password"))
                            .masked(true)
                    }),
                    pop,
                    auth,
                })
            }
            _ => None,
        };
        let shared = match &kind {
            AccountKind::Shared { owner, address } => {
                Some((field("shared@contoso.com", address, window, cx), owner.clone()))
            }
            _ => None,
        };
        let teams = self.teams_field_shown(&kind).then(|| {
            let now = settings::teams_account_of(&self.settings.general.teams_accounts, &id)
                .unwrap_or_default()
                .to_owned();
            field(tr!("Empty: Rusty Teams without --account"), &now, window, cx)
        });
        self.account_edit = Some(AccountEdit {
            color: self.account_color_index(&id),
            id,
            label,
            server,
            shared,
            teams,
            error: None,
        });
        cx.notify();
    }

    fn edit_error(&mut self, e: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(f) = self.account_edit.as_mut() {
            f.error = Some(e.into());
        }
        cx.notify();
    }

    /// The new kind, sender name and address from the form, or what is wrong.
    fn edited_connection(
        &self,
        f: &AccountEdit,
        old: &settings::ExtraAccount,
        cx: &Context<Self>,
    ) -> Result<(AccountKind, String, String), String> {
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        if let Some(s) = &f.server {
            let (address, imap_host, imap_port) = (read(&s.address), read(&s.imap_host), read(&s.imap_port));
            let (smtp_host, smtp_port, username) = (read(&s.smtp_host), read(&s.smtp_port), read(&s.username));
            let pop = match &s.pop {
                Some(l) => Some(l.read(cx)?),
                None => None,
            };
            let kind = match check_server(&ServerInput {
                address: &address,
                imap_host: &imap_host,
                imap_port: &imap_port,
                smtp_host: &smtp_host,
                smtp_port: &smtp_port,
                username: &username,
                pop,
            })? {
                // the way it logs in is not in the fields, it stays
                AccountKind::Imap {
                    imap_host,
                    imap_port,
                    smtp_host,
                    smtp_port,
                    username,
                    ..
                } => AccountKind::Imap {
                    imap_host,
                    imap_port,
                    smtp_host,
                    smtp_port,
                    username,
                    auth: s.auth,
                },
                k => k,
            };
            let sender: String = read(&s.sender).chars().filter(|c| !c.is_control()).take(200).collect();
            return Ok((kind, sender, address));
        }
        if let Some((addr, owner)) = &f.shared {
            let address = read(addr).to_ascii_lowercase();
            let kind = AccountKind::Shared {
                owner: owner.clone(),
                address: address.clone(),
            };
            if !kind.is_valid() {
                return Err(tr!("\"{address}\" is no mail address", address = address));
            }
            let twice = self.settings.accounts.iter().any(|a| a.id != f.id && a.kind == kind);
            if twice {
                return Err(tr!("{address} is open already through that account", address = address));
            }
            return Ok((kind, address.clone(), address));
        }
        Ok((old.kind.clone(), old.name.clone(), old.address.clone()))
    }

    fn account_edit_save(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.account_edit.take() else {
            return;
        };
        let old = self.extra_entry(&f.id);
        let changed = match &old {
            Some(old) => match self.edited_connection(&f, old, cx) {
                Ok(new) => (new.0 != old.kind || new.1 != old.name || new.2 != old.address).then_some(new),
                Err(e) => {
                    self.account_edit = Some(f);
                    self.edit_error(e, cx);
                    return;
                }
            },
            None => None,
        };
        // checked before anything is saved, a wrong name keeps the form open
        let teams = match &f.teams {
            Some(e) => match settings::parse_teams_account(&e.read(cx).value()) {
                Ok(name) => Some(name),
                Err(e) => {
                    self.account_edit = Some(f);
                    self.edit_error(e, cx);
                    return;
                }
            },
            None => None,
        };
        // a new password goes in first: when the keyring says no, nothing changed yet
        let password = f
            .server
            .as_ref()
            .filter(|s| s.auth == settings::MailAuth::Password)
            .map(|s| s.password.read(cx).value().to_string());
        let new_password = password.filter(|p| !p.is_empty());
        let old_password = new_password
            .as_ref()
            .and_then(|_| vault::secret_get(&crate::accounts::imap_secret_name(&f.id)));
        if let Some(pw) = &new_password
            && let Err(e) = vault::secret_set(&crate::accounts::imap_secret_name(&f.id), pw)
        {
            self.account_edit = Some(f);
            self.edit_error(tr!("The password could not go into the keyring: {e}", e = e), cx);
            return;
        }
        // the waiting changes of the old mailbox go before the new server is saved, after
        // all other checks: when that fails the form stays open and the account stays on its old server
        if let (Some(old), Some((kind, ..))) = (&old, &changed)
            && other_imap_mailbox(&old.kind, kind)
        {
            let store = self.store_for(&f.id);
            let dropped = store.map_or(Ok(0), |s| forget_waiting(&s, &f.id));
            self.refresh_pending();
            if let Err(e) = dropped {
                // the account stays on the old server, so its password has to come back
                if let Some(pw) = &old_password
                    && let Err(e) = vault::secret_set(&crate::accounts::imap_secret_name(&f.id), pw)
                {
                    tracing::warn!("the old password could not go back in the keyring: {e}");
                }
                self.account_edit = Some(f);
                self.edit_error(tr!("The changes that still wait could not be dropped: {e}", e = e), cx);
                return;
            }
        }
        let label = f.label.read(cx).value().to_string();
        self.set_account_label(f.id.clone(), Some(label), cx);
        if let Some(name) = teams {
            let id = f.id.clone();
            self.update_settings(
                move |st| {
                    let list = &st.general.teams_accounts;
                    st.general.teams_accounts = settings::with_teams_account(list, &id, name);
                },
                cx,
            );
        }
        self.set_account_color(f.id.clone(), f.color, cx);
        let restart = changed.is_some() || new_password.is_some();
        if let Some((kind, name, address)) = changed {
            let id = f.id.clone();
            self.update_settings(
                move |st| {
                    if let Some(a) = st.accounts.iter_mut().find(|a| a.id == id) {
                        a.kind = kind;
                        a.name = name;
                        a.address = address;
                    }
                },
                cx,
            );
        }
        if restart {
            self.reconnect_account(&f.id, old.as_ref().map(|o| o.kind.clone()), cx);
            self.notice = Some(tr!("Account saved, it connects again").into());
        } else {
            self.notice = Some(tr!("Account saved").into());
        }
        cx.notify();
    }

    /// The account starts again with what the settings now say. The open one goes to
    /// the background for a moment, that is where an account is (re)started.
    /// `before` is the server it had till now: the settings are saved already, so for the
    /// open account the switch below only finds the new one.
    pub(crate) fn reconnect_account(&mut self, id: &str, before: Option<AccountKind>, cx: &mut Context<Self>) {
        let Some(entry) = self.extra_entry(id) else {
            return;
        };
        let was_open = id == self.active_id;
        if was_open {
            self.switch_account(PRIMARY, cx);
        }
        if let Some(i) = self.others.iter().position(|o| o.id == id) {
            let mut rt = self.others.remove(i);
            if let Some(kind) = before {
                rt.kind = kind;
            }
            if let Some(t) = rt.task.take() {
                t.abort();
            }
            rt.pump = None;
            rt.handle = None;
            rt.session = outlook_core::SessionState::Idle;
            // an other shared mailbox is other mail: the cache of the old one goes
            let new_mailbox = matches!((&rt.kind, &entry.kind),
                (AccountKind::Shared { address: a, .. }, AccountKind::Shared { address: b, .. }) if a != b);
            if new_mailbox {
                rt.folders.clear();
                if let Ok(mut s) = rt.store.lock()
                    && let Err(e) = s.clear()
                {
                    tracing::warn!("cache of the old shared mailbox stayed: {e:#}");
                }
            }
            // so is an other login or server: a waiting delete or move of the old one
            // may never run in the new mailbox (ids there can be the same)
            if other_imap_mailbox(&rt.kind, &entry.kind) {
                rt.folders.clear();
                rt.ranks.clear();
                if let Err(e) = forget_old_mailbox(&rt.store, id) {
                    tracing::error!("account {id}: the old mailbox stayed in the cache: {e}");
                }
            }
            rt.kind = entry.kind.clone();
            rt.name = entry.name.clone();
            rt.address = entry.address.clone();
            tracing::info!("account {id}: settings changed, connects again");
            self.start_account_session(&mut rt, cx);
            self.others.insert(i, rt);
            if matches!(entry.kind, AccountKind::Shared { .. }) {
                self.sync_other(i, cx);
            }
            self.refresh_mcp_accounts();
        }
        if was_open {
            self.switch_account(id, cx);
        }
    }

    fn color_swatches(&self, f: &AccountEdit, p: &Palette, cx: &mut Context<Self>) -> Div {
        let chosen = f.color;
        let swatch = |k: usize, color: Option<u8>, tip: &'static str, cx: &mut Context<Self>| {
            let fill = color
                .and_then(|i| ACCOUNT_PALETTE.get(i as usize))
                .map(|(_, h, s, l)| gpui::hsla(*h, *s, *l, 1.));
            let on = chosen == color;
            div()
                .id(("acct-edit-color", k))
                .size(px(22.))
                .rounded_sm()
                .border_2()
                .cursor_pointer()
                .border_color(if on { p.accent } else { p.border })
                .when_some(fill, |d, c| d.bg(c))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(f) = this.account_edit.as_mut() {
                        f.color = color;
                    }
                    cx.notify();
                }))
        };
        let mut row = div().flex().flex_wrap().gap_2().child(swatch(0, None, tr!("No colour"), cx));
        for (i, (name, ..)) in ACCOUNT_PALETTE.iter().enumerate() {
            row = row.child(swatch(i + 1, Some(i as u8), lang::text(name), cx));
        }
        row
    }

    fn owner_pick(&self, owner: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let owners: Vec<(String, String)> = self
            .m365_accounts()
            .into_iter()
            .map(|(id, _)| {
                let name = self.account_name(&id);
                (id, name)
            })
            .collect();
        let now = owner.to_owned();
        let this = cx.entity().downgrade();
        Button::new("acct-edit-owner")
            .outline()
            .small()
            .max_w(crate::theme::spx(320.))
            .label(self.account_name(owner))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.max_h(px(MENU_MAX_H)).scrollable(true);
                for (id, name) in &owners {
                    let (t, id) = (this.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(id == now).on_click(
                        move |_, _, cx| {
                            let id = id.clone();
                            let _ = t.update(cx, |s, cx| {
                                if let Some((_, o)) = s.account_edit.as_mut().and_then(|f| f.shared.as_mut()) {
                                    *o = id;
                                }
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    /// The form under the account lines.
    pub(crate) fn account_edit_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.account_edit.as_ref()?;
        let row = |label: &'static str, e: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().w(crate::theme::spx(130.)).flex_none().text_sm().text_color(p.muted).child(label))
                .child(div().flex_1().min_w_0().child(e))
        };
        let input = |e: &Entity<InputState>| Input::new(e).small().into_any_element();
        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .mt_3()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            // Esc is Cancel, Enter is Save, like the add form
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                match crate::modal::answer_for(&k.key, &k.modifiers, true) {
                    Some(crate::modal::Answer::Cancel) => {
                        cx.stop_propagation();
                        this.account_edit = None;
                        cx.notify();
                    }
                    Some(crate::modal::Answer::Default) => {
                        cx.stop_propagation();
                        this.account_edit_save(cx);
                    }
                    None => {}
                }
            }))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("Edit {name}", name = self.account_name(&f.id))),
            )
            .child(row(tr!("Name"), input(&f.label)))
            .child(row(tr!("Color"), self.color_swatches(f, p, cx).into_any_element()));
        if let Some(s) = &f.server {
            let pop = s.pop.is_some();
            col = col
                .child(row(tr!("Email address"), input(&s.address)))
                .child(row(tr!("Your name"), input(&s.sender)))
                .child(row(if pop { tr!("POP3 server") } else { tr!("IMAP server") }, input(&s.imap_host)))
                .child(row(if pop { tr!("POP3 port") } else { tr!("IMAP port") }, input(&s.imap_port)))
                .child(row(tr!("SMTP server"), input(&s.smtp_host)))
                .child(row(tr!("SMTP port"), input(&s.smtp_port)))
                .child(row(tr!("User name"), input(&s.username)));
            col = if s.auth == settings::MailAuth::Google {
                col.child(row(tr!("Sign-in"), self.google_edit_row(&f.id, p, cx)))
            } else {
                col.child(row(tr!("Password"), input(&s.password)))
                    .children(self.google_switch_row(&f.id, s, p, cx).map(|e| row("", e)))
            };
            if let Some(l) = &s.pop {
                col = col.child(row(
                    tr!("On the server"),
                    crate::pop_fields::leave_view(
                        l,
                        ["edit-pop-keep", "edit-pop-deleted"],
                        |sh| sh.account_edit.as_mut()?.server.as_mut()?.pop.as_mut(),
                        p,
                        cx,
                    )
                    .into_any_element(),
                ));
            }
            col = col.child(div().text_xs().text_color(p.muted).child(if pop {
                tr!("Encryption follows the port: 995 and 465 are TLS from the start, \
                 110 and 587 STARTTLS.")
            } else {
                tr!("Encryption follows the port: 993 and 465 are TLS from the start, \
                 143 and 587 STARTTLS.")
            }));
        }
        if let Some((addr, owner)) = &f.shared {
            col = col
                .child(row(tr!("Mailbox address"), input(addr)))
                .child(row(tr!("Opened through"), self.owner_pick(owner, cx)));
        }
        if let Some(t) = &f.teams {
            col = col.child(row(tr!("Teams account"), input(t))).child(row(
                "",
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(
                        tr!("Meetings of this account join in the Rusty Teams that runs with \
                         --account and this name (like rxt). Empty: the Rusty Teams that \
                         runs without --account. Only a-z, 0-9, - and _, starting with a letter or digit."),
                    )
                    .into_any_element(),
            ));
        }
        if f.server.is_none() && f.shared.is_none() {
            col = col.child(div().text_xs().text_color(p.muted).child(
                tr!("This account signs in in the browser, there are no servers to set here."),
            ));
        }
        // right away, not on Save: turning it on asks first with the disk estimate
        let offline_id = f.id.clone();
        col = col.child(row(
            tr!("Offline"),
            gpui_kit::component::checkbox::Checkbox::new("acct-edit-offline")
                .label(tr!("Available offline: keep every folder on this computer"))
                .checked(self.account_offline(&f.id))
                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                    this.toggle_account_offline(offline_id.clone(), cx);
                    cx.notify();
                }))
                .into_any_element(),
        ));
        if let Some(e) = &f.error {
            col = col.child(div().text_sm().text_color(p.danger).child(e.clone()));
        }
        Some(
            col.child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(Button::new("acct-edit-cancel").label(tr!("Cancel")).small().outline().on_click(
                        cx.listener(|this, _, _, cx| {
                            this.account_edit = None;
                            cx.notify();
                        }),
                    ))
                    .child(
                        Button::new("acct-edit-save")
                            .label(tr!("Save"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.account_edit_save(cx))),
                    ),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(imap_port: &'a str, smtp_host: &'a str) -> ServerInput<'a> {
        ServerInput {
            address: "me@example.com",
            imap_host: "imap.example.com",
            imap_port,
            smtp_host,
            smtp_port: "587",
            username: "me@example.com",
            pop: None,
        }
    }

    #[test]
    fn an_other_login_or_server_is_an_other_mailbox() {
        let imap = |host: &str, user: &str, port: u16| AccountKind::Imap {
            imap_host: host.into(),
            imap_port: port,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: user.into(),
            auth: Default::default(),
        };
        let old = imap("imap.example.com", "pat", 993);
        assert!(!other_imap_mailbox(&old, &old));
        assert!(!other_imap_mailbox(&old, &imap("IMAP.example.com", "pat", 143)));
        assert!(other_imap_mailbox(&old, &imap("imap.example.org", "pat", 993)));
        assert!(other_imap_mailbox(&old, &imap("imap.example.com", "lee", 993)));
        assert!(!other_imap_mailbox(&old, &AccountKind::Microsoft));
    }

    #[test]
    fn good_servers_give_an_imap_kind() {
        let k = check_server(&input("993", "SMTP.example.com")).unwrap();
        assert!(matches!(k, AccountKind::Imap { imap_port: 993, smtp_port: 587, ref smtp_host, .. } if smtp_host == "smtp.example.com"));
    }

    #[test]
    fn bad_ports_hosts_and_addresses_are_refused() {
        for port in ["0", "65536", "-1", "abc", ""] {
            assert!(check_server(&input(port, "smtp.example.com")).is_err(), "port {port}");
        }
        assert!(check_server(&input("993", "http://evil/")).is_err());
        assert!(check_server(&input("993", "nodot")).is_err());
        let mut i = input("993", "smtp.example.com");
        i.address = "no address";
        assert!(check_server(&i).is_err());
        i.address = "me@example.com";
        i.username = "  ";
        assert!(check_server(&i).is_err());
        assert_eq!(parse_port(" 65535 "), Some(65535));
    }

    #[test]
    fn pop_options_give_a_pop_kind() {
        let mut i = input("995", "smtp.example.com");
        i.pop = Some(settings::PopLeave { keep: false, ..Default::default() });
        let k = check_server(&i).unwrap();
        assert!(matches!(k, AccountKind::Pop { pop_port: 995, leave: settings::PopLeave { keep: false, .. }, .. }));
        i.imap_host = "pop/x";
        assert_eq!(check_server(&i).err(), Some("The POP3 server is no server name (like pop.example.com)"));
    }
}
