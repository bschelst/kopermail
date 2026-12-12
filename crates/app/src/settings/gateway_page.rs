// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Gateways: run the session browser of some accounts on a other machine
//! (kopermail-gateway), for a mail server that only lets a browser on that system in.
//! Up to five gateways, each one folds open. The passwords go to the system keyring,
//! never in settings.json.

use gpui::{
    AppContext as _, Context, Div, Entity, ParentElement, Styled as _, Window, div, prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use session::remote::{GatewayTarget, parse_fingerprint, proto::valid_user};
use settings::{AccountKind, Gateway, MAX_GATEWAY_NAME, MAX_GATEWAYS};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

const PASSWORD_SAVED: &str = "A password is saved, leave empty to keep it";

pub struct GatewayForm {
    /// one per saved gateway, in the order of the settings
    sections: Vec<GatewaySection>,
    /// what went wrong on the page itself (Add at the limit)
    error: Option<String>,
}

/// The fields of one gateway, folded open or not.
struct GatewaySection {
    id: String,
    open: bool,
    name: Entity<InputState>,
    address: Entity<InputState>,
    fingerprint: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    error: Option<String>,
    /// the result of Test connection or Save when it worked
    ok: Option<String>,
    testing: bool,
    /// typing redraws the page, so Save knows there is something to save
    _typed: Vec<gpui::Subscription>,
}

/// What is typed in one section, trimmed (the password not: spaces in it count).
struct Typed {
    name: String,
    address: String,
    fingerprint: String,
    user: String,
    password: String,
}

fn typed(s: &GatewaySection, cx: &gpui::App) -> Typed {
    let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
    Typed {
        name: read(&s.name),
        address: read(&s.address),
        fingerprint: read(&s.fingerprint),
        user: read(&s.user),
        password: s.password.read(cx).value().to_string(),
    }
}

/// The form differs from what is saved: a typed password counts always, it is never shown.
fn form_changed(saved: &Gateway, t: &Typed) -> bool {
    !t.password.is_empty()
        || saved.name != t.name
        || saved.address != t.address
        || saved.fingerprint != t.fingerprint
        || saved.user != t.user
}

/// host:port with a port 1..65535. The host is a name or ipv4 (letters, digits, . - _)
/// or a ipv6 in [brackets], nothing that looks like a url.
fn check_address(text: &str) -> Result<(), String> {
    let (host, port, v6) = match text.strip_prefix('[') {
        Some(rest) => {
            let (h, p) = rest
                .split_once("]:")
                .ok_or("Write a IPv6 address as [ip]:port")?;
            (h, p, true)
        }
        None => {
            let (h, p) = text
                .rsplit_once(':')
                .ok_or("Give the address as host:port, like 192.168.122.10:9443")?;
            (h, p, false)
        }
    };
    let host_ok = if v6 {
        host.parse::<std::net::Ipv6Addr>().is_ok()
    } else {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    };
    if !host_ok {
        return Err("The host part of the address is not valid".into());
    }
    // only digits: "+9443" or "09443" would look like an other address than 9443
    let digits = !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
    match port.parse::<u16>() {
        Ok(p) if digits && p > 0 && !port.starts_with('0') => Ok(()),
        _ => Err("The port must be a number from 1 to 65535".into()),
    }
}

/// The new settings of gateway `saved` out of the typed values, or what is wrong. `all`
/// is every gateway, its address may not be the one of a other.
fn parse_form(t: &Typed, saved: &Gateway, all: &[Gateway]) -> Result<Gateway, String> {
    if t.name.chars().count() > MAX_GATEWAY_NAME {
        return Err(format!("The name is at most {MAX_GATEWAY_NAME} characters"));
    }
    let name = settings::clean_gateway_name(&t.name);
    if t.address.is_empty() && t.fingerprint.is_empty() && t.user.is_empty() {
        return Ok(Gateway {
            id: saved.id.clone(),
            name,
            accounts: saved.accounts.clone(),
            ..Gateway::default()
        });
    }
    check_address(&t.address)?;
    if let Some(other) = all
        .iter()
        .find(|g| g.id != saved.id && settings::same_address(&g.address, &t.address))
    {
        return Err(format!(
            "Gateway \"{}\" has this address already",
            other.shown_name()
        ));
    }
    if parse_fingerprint(&t.fingerprint).is_none() {
        return Err(
            "The fingerprint is 64 hex characters (colons are fine), as `kopermail-gateway fingerprint` prints it"
                .into(),
        );
    }
    if !valid_user(&t.user) {
        return Err("The user name is 1 to 32 of a-z, 0-9, dot, dash or underscore".into());
    }
    Ok(Gateway {
        id: saved.id.clone(),
        name,
        address: t.address.clone(),
        fingerprint: t.fingerprint.clone(),
        user: t.user.clone(),
        accounts: saved.accounts.clone(),
    })
}

/// The fields of a gateway, filled with what is saved.
fn new_section(
    g: &Gateway,
    open: bool,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> GatewaySection {
    let has_password = crate::gateway::password_of(&g.id).is_some();
    let mut typed = Vec::new();
    let mut field = |hint: &str, v: String| {
        let hint = hint.to_owned();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(v)
        });
        typed.push(cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        input
    };
    let name = field("Like: Work VM", g.name.clone());
    let address = field("192.168.122.10:9443", g.address.clone());
    let fingerprint = field(
        "AB:CD:... (kopermail-gateway fingerprint)",
        g.fingerprint.clone(),
    );
    let user = field("User on the gateway", g.user.clone());
    let password = field(
        if has_password {
            PASSWORD_SAVED
        } else {
            "Password of that user"
        },
        String::new(),
    );
    // hidden from the start, the eye in the field shows it on request
    password.update(cx, |s, cx| s.set_masked(true, window, cx));
    GatewaySection {
        id: g.id.clone(),
        open,
        name,
        address,
        fingerprint,
        user,
        password,
        error: None,
        ok: None,
        testing: false,
        _typed: typed,
    }
}

/// identity of where a account's browser runs, to see if it moved
fn target_key(g: Option<&Gateway>) -> Option<(&str, &str, &str, &str)> {
    g.map(|g| {
        (
            g.id.as_str(),
            g.address.as_str(),
            g.fingerprint.as_str(),
            g.user.as_str(),
        )
    })
}

impl Shell {
    pub(super) fn open_gateway_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.settings.general.gateways.clone();
        let default = self.settings.general.default_gateway.clone();
        let sections = list
            .iter()
            .map(|g| {
                // the default one opens, the others stay folded
                let open = list.len() == 1 || default.as_deref() == Some(g.id.as_str());
                new_section(g, open, window, cx)
            })
            .collect();
        self.gateway_form = Some(GatewayForm {
            sections,
            error: None,
        });
        self.gateway_stats.gateway_id = None;
        self.start_gateway_stats(cx);
        cx.notify();
    }

    fn gateway_section(&self, id: &str) -> Option<&GatewaySection> {
        self.gateway_form
            .as_ref()?
            .sections
            .iter()
            .find(|s| s.id == id)
    }

    fn gateway_section_mut(&mut self, id: &str) -> Option<&mut GatewaySection> {
        self.gateway_form
            .as_mut()?
            .sections
            .iter_mut()
            .find(|s| s.id == id)
    }

    /// The Microsoft accounts (a gateway only runs Outlook web sessions): id and name.
    fn gateway_candidates(&self) -> Vec<(String, String)> {
        let mut list = vec![(
            crate::accounts::PRIMARY.to_owned(),
            self.account_name(crate::accounts::PRIMARY),
        )];
        list.extend(
            self.settings
                .accounts
                .iter()
                .filter(|a| matches!(a.kind, AccountKind::Microsoft | AccountKind::Personal))
                .map(|a| (a.id.clone(), self.account_name(&a.id))),
        );
        list
    }

    /// The Connections section shows this gateway from now on.
    fn focus_gateway_stats(&mut self, id: String, cx: &mut Context<Self>) {
        self.gateway_stats.gateway_id = Some(id);
        self.start_gateway_stats(cx);
        cx.notify();
    }

    fn toggle_gateway_open(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.gateway_section_mut(id) else {
            return;
        };
        s.open = !s.open;
        if s.open {
            self.focus_gateway_stats(id.to_owned(), cx);
        }
        cx.notify();
    }

    fn add_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = settings::new_gateway(&self.settings.general.gateways) else {
            if let Some(f) = self.gateway_form.as_mut() {
                f.error = Some(format!("That is the most, {MAX_GATEWAYS} gateways"));
            }
            cx.notify();
            return;
        };
        // a id can come back after a remove or a reset, no old password with it
        crate::gateway::delete_password(&g.id);
        let section = new_section(&g, true, window, cx);
        let id = g.id.clone();
        self.update_settings(move |s| s.general.gateways.push(g), cx);
        if let Some(f) = self.gateway_form.as_mut() {
            f.error = None;
            f.sections.push(section);
        }
        self.focus_gateway_stats(id, cx);
    }

    fn save_gateway(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sec) = self.gateway_section(id) else {
            return;
        };
        let t = typed(sec, cx);
        let list = self.settings.general.gateways.clone();
        let Some(saved) = list.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let result = parse_form(&t, &saved, &list).and_then(|new| {
            if new.address.is_empty() {
                // all fields cleared: no gateway here anymore, its password goes too
                crate::gateway::delete_password(id);
            } else if t.password.is_empty()
                && (!settings::same_address(&new.address, &saved.address)
                    || new.fingerprint != saved.fingerprint)
                && !saved.address.is_empty()
            {
                // the kept password may not go to an other server without asking
                return Err("An other address or fingerprint needs the password again".into());
            } else if !t.password.is_empty() {
                crate::gateway::set_password(id, &t.password)
                    .map_err(|e| format!("The password could not go in the keyring: {e}"))?;
            } else if !new.address.is_empty() && crate::gateway::password_of(id).is_none() {
                return Err("Fill in the password of the gateway user".into());
            }
            Ok(new)
        });
        match result {
            Ok(new) => {
                let password_changed = !t.password.is_empty() && !new.address.is_empty();
                let new_list: Vec<Gateway> = list
                    .iter()
                    .map(|g| if g.id == id { new.clone() } else { g.clone() })
                    .collect();
                let moved =
                    self.apply_gateways(&list, new_list, password_changed.then_some(id), cx);
                let text = match moved {
                    0 => "Saved".to_owned(),
                    1 => "Saved, 1 account connects again".to_owned(),
                    n => format!("Saved, {n} accounts connect again"),
                };
                if let Some(s) = self.gateway_section_mut(id) {
                    s.error = None;
                    s.ok = Some(text);
                    // the password is in the keyring now, a empty field keeps it
                    if password_changed {
                        s.password.update(cx, |st, cx| {
                            st.set_value("", window, cx);
                            st.set_placeholder(PASSWORD_SAVED, window, cx);
                        });
                    }
                }
                self.notice = Some("Gateway saved".into());
                // the address can be new, ask the right machine for the numbers
                self.focus_gateway_stats(id.to_owned(), cx);
            }
            Err(e) => {
                if let Some(s) = self.gateway_section_mut(id) {
                    s.ok = None;
                    s.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    /// The typed values as a target, the typed password or else the saved one.
    fn gateway_target_of_form(
        &self,
        id: &str,
        cx: &Context<Self>,
    ) -> Result<GatewayTarget, String> {
        let sec = self.gateway_section(id).ok_or("No form")?;
        let t = typed(sec, cx);
        if t.address.is_empty() {
            return Err("Fill in the address of the gateway first".into());
        }
        let all = &self.settings.general.gateways;
        let saved = all
            .iter()
            .find(|g| g.id == id)
            .cloned()
            .unwrap_or_else(|| Gateway {
                id: id.to_owned(),
                ..Gateway::default()
            });
        let g = parse_form(&t, &saved, all)?;
        let password = if t.password.is_empty() {
            crate::gateway::password_of(id).ok_or("Fill in the password of the gateway user")?
        } else {
            t.password
        };
        Ok(GatewayTarget {
            address: g.address,
            fingerprint: g.fingerprint,
            user: g.user,
            password: session::Secret::new(password),
            client: String::new(),
            account: String::new(),
        })
    }

    /// Sign in on the gateway without starting a browser: address, certificate and
    /// password checked in one go, before any account moves there.
    fn test_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let target = self.gateway_target_of_form(id, cx);
        let Some(s) = self.gateway_section_mut(id) else {
            return;
        };
        s.ok = None;
        let target = match target {
            Ok(t) => t,
            Err(e) => {
                s.error = Some(e);
                cx.notify();
                return;
            }
        };
        s.error = None;
        s.testing = true;
        let task = self
            .rt
            .spawn(async move { session::remote::probe(&target).await });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |sh, cx| {
                // closed or removed in the mean time: nothing to show
                let Some(s) = sh.gateway_section_mut(&id) else {
                    return;
                };
                s.testing = false;
                match outcome {
                    Ok(Ok(())) => {
                        s.ok = Some("The gateway answers and the sign-in works".into());
                    }
                    Ok(Err(e)) => s.error = Some(e.to_string()),
                    Err(e) => s.error = Some(format!("The test stopped: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let was_default = self.settings.general.default_gateway.as_deref() == Some(id);
        let old = self.settings.general.gateways.clone();
        let new: Vec<Gateway> = old.iter().filter(|g| g.id != id).cloned().collect();
        let moved = self.apply_gateways(&old, new, None, cx);
        // the password only after the settings are changed, a failed save keeps both
        crate::gateway::delete_password(id);
        if let Some(f) = self.gateway_form.as_mut() {
            f.sections.retain(|s| s.id != id);
            f.error = None;
        }
        if self.gateway_stats.gateway_id.as_deref() == Some(id) {
            self.gateway_stats.gateway_id = None;
        }
        self.start_gateway_stats(cx);
        let mut text = match moved {
            0 => "Gateway removed".to_owned(),
            n => format!("Gateway removed, {n} account(s) connect from here again"),
        };
        if was_default {
            text.push_str(match self.settings.general.default_gateway.as_deref() {
                Some(_) => ". Pick the default gateway for new accounts again",
                None => ". New accounts connect from here",
            });
        }
        self.notice = Some(text);
        cx.notify();
    }

    fn set_default_gateway(&mut self, id: String, cx: &mut Context<Self>) {
        self.update_settings(move |s| s.general.default_gateway = Some(id), cx);
        cx.notify();
    }

    /// Put a account on gateway `to`, or None: its browser runs here.
    fn set_account_gateway(&mut self, account: String, to: Option<String>, cx: &mut Context<Self>) {
        let old = self.settings.general.gateways.clone();
        let new = settings::with_account_on(&old, &account, to.as_deref());
        self.apply_gateways(&old, new, None, cx);
        cx.notify();
    }

    /// "Add Microsoft 365 account": with a default gateway set up, ask first where the
    /// sign-in runs. The switch under the buttons was easy to miss, the browser just opened.
    pub(crate) fn add_account_asking(&mut self, cx: &mut Context<Self>) {
        let target = self
            .settings
            .general
            .default_gateway()
            .filter(|g| !g.address.is_empty())
            .map(|g| (g.shown_name(), g.address.clone()));
        let Some((name, host)) = target.filter(|_| !self.demo) else {
            self.add_account(cx);
            return;
        };
        let which = if name == host {
            host
        } else {
            format!("{name}, {host}")
        };
        self.ask_choice(
            "Where should this account sign in?",
            format!(
                "Through the gateway ({which}): its sign-in window and connection run on the gateway machine. \
                 For a tenant that only lets in a managed device or the company network.\n\n\
                 On this computer: the connection runs here, like your other accounts."
            ),
            "On this computer",
            "Through the gateway",
            false,
            |s, via_gateway, cx| {
                s.new_via_gateway = via_gateway;
                s.add_account(cx);
                cx.notify();
            },
            cx,
        );
    }

    /// A new account (added, or the first one from the welcome popup) goes on the
    /// default gateway when that was picked; before its session starts, that one reads
    /// the list.
    pub(crate) fn mark_for_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let g = &self.settings.general;
        let Some(target) = g
            .default_gateway()
            .filter(|d| !d.address.is_empty())
            .map(|d| d.id.clone())
        else {
            return;
        };
        if !self.new_via_gateway
            || g.gateways
                .iter()
                .any(|x| x.accounts.iter().any(|a| a == id))
        {
            return;
        }
        let id = id.to_owned();
        tracing::info!("account {id}: its browser runs on gateway {target}");
        self.update_settings(
            move |s| {
                s.general.gateways =
                    settings::with_account_on(&s.general.gateways, &id, Some(target.as_str()))
            },
            cx,
        );
    }

    /// Under the add buttons and in the welcome popup: the choice to run a new
    /// microsoft account through the default gateway, or the way to set one up first.
    pub(crate) fn new_account_gateway_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let default = self
            .settings
            .general
            .default_gateway()
            .filter(|g| !g.address.is_empty());
        let Some(gw) = default else {
            return h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Mail server only lets a certain system in (a Windows VM)?"),
                )
                .child(
                    Button::new("new-gateway-setup")
                        .label("Set up a gateway")
                        .xsmall()
                        // a link in a line of text, the ghost button read as plain bold text
                        .link()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.onboarding = false;
                            this.open_section(super::Section::Gateway, window, cx);
                            cx.notify();
                        })),
                );
        };
        let desc = format!(
            "On {}: their sign-in window and connection run on that machine. Not for Gmail, IMAP or POP3.",
            gw.shown_name()
        );
        let row = ui::toggle_row(
            "new-via-gateway",
            "Run new Microsoft accounts through the default gateway",
            Some(&desc),
            self.new_via_gateway,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.new_via_gateway = !this.new_via_gateway;
            cx.notify();
        }));
        div().child(row)
    }

    /// Save, and start the session again of every account whose browser moves.
    /// `new_password_on`: the gateway that got a new password, its accounts sign in
    /// again too. Gives how many accounts got a new session.
    fn apply_gateways(
        &mut self,
        old: &[Gateway],
        new: Vec<Gateway>,
        new_password_on: Option<&str>,
        cx: &mut Context<Self>,
    ) -> usize {
        let ids: Vec<String> = self
            .gateway_candidates()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|acc| {
                let (was, is) = (
                    settings::gateway_for(old, acc),
                    settings::gateway_for(&new, acc),
                );
                target_key(was) != target_key(is)
                    || is.is_some_and(|g| new_password_on == Some(g.id.as_str()))
            })
            .collect();
        self.update_settings(move |s| s.general.gateways = new, cx);
        let moved = ids.len();
        for id in ids {
            self.restart_session_of(&id, cx);
        }
        moved
    }

    /// A account's session again with the current settings, its address kept.
    fn restart_session_of(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_id {
            self.start_session(cx);
            return;
        }
        let Some(i) = self.others.iter().position(|o| o.id == id) else {
            return;
        };
        let mut rt = self.others.remove(i);
        if let Some(t) = rt.task.take() {
            t.abort();
        }
        rt.pump = None;
        tracing::info!("account {id}: session again for the gateway setting");
        self.start_account_session(&mut rt, cx);
        self.others.insert(i, rt);
    }

    pub(super) fn page_gateway(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let general = &self.settings.general;
        let mut page = v_flex()
            .child(ui::heading("Gateways", p))
            .child(div().text_sm().text_color(p.muted).pb_4().child(
                "For a mail server that only lets a browser on a certain system in: \
                         kopermail-gateway runs on that system (a Windows vm, say) and the \
                         browser of the accounts below runs there. Start it with \
                         \"kopermail-gateway init\" and \"user add\", then fill this in. \
                         You can have up to five gateways, each account picks one.",
            ))
            .child(div().text_sm().text_color(p.muted).pb_4().child(
                "Note: when an account must sign in again, its sign-in window opens on \
                     the gateway machine, not here. Sign in there (in the vm).",
            ));
        if let Some(f) = &self.gateway_form {
            for (i, sec) in f.sections.iter().enumerate() {
                if let Some(g) = general.gateways.iter().find(|g| g.id == sec.id) {
                    page = page.child(self.gateway_section_view(i, sec, g, p, cx));
                }
            }
            let count = general.gateways.len();
            let full = count >= MAX_GATEWAYS;
            page = page.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .pt_1()
                    .pb_4()
                    .child(
                        Button::new("gateway-add")
                            .label("Add gateway")
                            .small()
                            .outline()
                            .disabled(full)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_gateway(window, cx)),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(if full {
                        format!("That is the most, {MAX_GATEWAYS} gateways")
                    } else {
                        format!("{count} of {MAX_GATEWAYS}")
                    }))
                    .children(
                        f.error
                            .clone()
                            .map(|e| div().text_sm().text_color(p.danger).child(e)),
                    ),
            );
        }
        page.child(self.client_name_row(p, cx))
            .child(self.gateway_accounts(p, cx))
            .child(div().pt_4().child(self.gateway_connections(p, cx)))
    }

    /// One gateway: a header line that folds it open, under it the fields and buttons.
    fn gateway_section_view(
        &self,
        i: usize,
        sec: &GatewaySection,
        g: &Gateway,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_default = self.settings.general.default_gateway.as_deref() == Some(g.id.as_str());
        let summary = if g.address.is_empty() {
            "Not set up yet".to_owned()
        } else {
            match g.accounts.len() {
                1 => format!("{}, 1 account", g.address),
                n => format!("{}, {n} accounts", g.address),
            }
        };
        let head_id = sec.id.clone();
        let head = h_flex()
            .id(("gateway-head", i))
            .gap_2()
            .items_center()
            .py_2()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_gateway_open(&head_id, cx)))
            .child(div().text_color(p.muted).child(if sec.open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(g.shown_name()),
            )
            .when(is_default, |d| {
                d.child(
                    div()
                        .text_xs()
                        .px_2()
                        .border_1()
                        .border_color(p.accent)
                        .text_color(p.accent)
                        .rounded_sm()
                        .child("Default"),
                )
            })
            .child(div().text_xs().text_color(p.muted).child(summary));
        let mut out = v_flex()
            .mb_3()
            .px_3()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .child(head);
        if sec.open {
            out = out.child(self.gateway_fields(i, sec, g, is_default, p, cx));
        }
        out
    }

    fn gateway_fields(
        &self,
        i: usize,
        sec: &GatewaySection,
        g: &Gateway,
        is_default: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = typed(sec, cx);
        let changed = form_changed(g, &t);
        // nothing to save: say it is saved when it is filled in, else just grey
        let save_label = if changed || g.address.is_empty() {
            "Save"
        } else {
            "Saved ✓"
        };
        // the old result is stale as soon as someone types
        let ok = sec.ok.clone().filter(|_| !changed);
        let muted = p.muted;
        let label = move |text: &'static str| div().text_xs().text_color(muted).child(text);
        let (test_id, remove_id, save_id, default_id) = (
            sec.id.clone(),
            sec.id.clone(),
            sec.id.clone(),
            sec.id.clone(),
        );
        v_flex()
            .gap_2()
            .pb_3()
            .child(label("Name"))
            .child(Input::new(&sec.name).small())
            .child(label("Address (host:port)"))
            .child(Input::new(&sec.address).small())
            .child(label("Certificate fingerprint"))
            .child(Input::new(&sec.fingerprint).small())
            .child(label("User"))
            .child(Input::new(&sec.user).small())
            .child(label("Password"))
            .child(Input::new(&sec.password).small().mask_toggle())
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    // the result goes left of the buttons, where the eye is after a click
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .children(
                                sec.error
                                    .clone()
                                    .map(|e| div().text_color(p.danger).child(e)),
                            )
                            .children(
                                ok.filter(|_| sec.error.is_none())
                                    .map(|t| div().text_color(p.success).child(t)),
                            ),
                    )
                    .when(!is_default && !g.address.is_empty(), |d| {
                        d.child(
                            Button::new(("gateway-default", i))
                                .label("Make default")
                                .small()
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_default_gateway(default_id.clone(), cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(("gateway-test", i))
                            .label(if sec.testing {
                                "Testing…"
                            } else {
                                "Test connection"
                            })
                            .small()
                            .outline()
                            .disabled(sec.testing)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.test_gateway(&test_id, cx)),
                            ),
                    )
                    .child(
                        Button::new(("gateway-remove", i))
                            .label("Remove gateway")
                            .small()
                            .outline()
                            .disabled(sec.testing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_gateway(&remove_id, cx)
                            })),
                    )
                    .child(
                        Button::new(("gateway-save", i))
                            .label(save_label)
                            .small()
                            .primary()
                            .disabled(!changed || sec.testing)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.save_gateway(&save_id, window, cx)
                            })),
                    ),
            )
    }

    /// Every Microsoft account with a pick of the gateway it runs on, or this computer.
    fn gateway_accounts(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let general = &self.settings.general;
        let ready: Vec<(String, String)> = general
            .gateways
            .iter()
            .filter(|g| g.is_set_up())
            .map(|g| (g.id.clone(), g.shown_name()))
            .collect();
        let mut out = v_flex().child(ui::section_title("Accounts and their gateway", p));
        if ready.is_empty() {
            return out.child(div().pt_2().text_sm().text_color(p.muted).child(
                "Save a gateway first, then pick here which accounts run their browser on it.",
            ));
        }
        for (i, (acc, name)) in self.gateway_candidates().into_iter().enumerate() {
            let current = general
                .gateway_of(&acc)
                .map(|g| g.shown_name())
                .unwrap_or_else(|| "On this computer".to_owned());
            let this = cx.entity().downgrade();
            let choices = ready.clone();
            let pick = Button::new(("gateway-acc", i))
                .label(current)
                .small()
                .outline()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let (t, a) = (this.clone(), acc.clone());
                    let menu = menu.item(PopupMenuItem::new("On this computer").on_click(
                        move |_, _, cx| {
                            let a = a.clone();
                            let _ = t.update(cx, |s, cx| s.set_account_gateway(a, None, cx));
                        },
                    ));
                    choices.iter().fold(menu, |menu, (gid, gname)| {
                        let (t, a, gid) = (this.clone(), acc.clone(), gid.clone());
                        menu.item(PopupMenuItem::new(gname.clone()).on_click(move |_, _, cx| {
                            let (a, gid) = (a.clone(), gid.clone());
                            let _ = t.update(cx, |s, cx| s.set_account_gateway(a, Some(gid), cx));
                        }))
                    })
                });
            out = out.child(ui::row(name, None, pick, p));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn address_check_refuses_odd_ports_and_url_parts() {
        assert!(super::check_address("192.168.122.10:9443").is_ok());
        assert!(super::check_address("[::1]:9443").is_ok());
        for bad in [
            "x:+9443", "x:09443", "::1:9443", "a/b:1", "u@h:1", "h:0", "h:65536", "h:",
        ] {
            assert!(super::check_address(bad).is_err(), "{bad}");
        }
    }

    use super::*;

    const FP: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

    fn typed_of(name: &str, address: &str, fingerprint: &str, user: &str) -> Typed {
        Typed {
            name: name.into(),
            address: address.into(),
            fingerprint: fingerprint.into(),
            user: user.into(),
            password: String::new(),
        }
    }

    fn saved(id: &str, address: &str) -> Gateway {
        Gateway {
            id: id.into(),
            address: address.into(),
            accounts: vec!["primary".to_owned()],
            ..Gateway::default()
        }
    }

    #[test]
    fn addresses() {
        assert!(check_address("192.168.122.10:9443").is_ok());
        assert!(check_address("vm.local:1").is_ok());
        assert!(check_address("[fe80::1]:9443").is_ok());
        assert!(check_address("192.168.122.10").is_err());
        assert!(check_address("host:0").is_err());
        assert!(check_address("host:70000").is_err());
        assert!(check_address(":9443").is_err());
        assert!(check_address("a b:9443").is_err());
    }

    #[test]
    fn form_values() {
        let own = saved("gw1", "");
        let all = vec![own.clone()];
        let g = parse_form(&typed_of("VM", "10.0.0.2:9443", FP, "bart"), &own, &all).unwrap();
        assert_eq!(g.accounts, own.accounts);
        assert_eq!(g.id, "gw1");
        assert!(g.applies_to("primary"));
        assert!(parse_form(&typed_of("", "10.0.0.2:9443", "AB:CD", "bart"), &own, &all).is_err());
        assert!(parse_form(&typed_of("", "10.0.0.2:9443", FP, "Bart"), &own, &all).is_err());
        let long = "x".repeat(MAX_GATEWAY_NAME + 1);
        assert!(parse_form(&typed_of(&long, "10.0.0.2:9443", FP, "bart"), &own, &all).is_err());
        // all empty: not set up, the account picks stay
        let empty = parse_form(&typed_of("", "", "", ""), &own, &all).unwrap();
        assert!(!empty.applies_to("primary"));
        assert_eq!(empty.accounts, own.accounts);
    }

    #[test]
    fn a_address_of_a_other_gateway_is_refused() {
        let all = vec![saved("gw1", "10.0.0.2:9443"), saved("gw2", "")];
        let t = typed_of("", "10.0.0.2:9443", FP, "bart");
        assert!(parse_form(&t, &all[1], &all).is_err());
        // its own address again is fine
        assert!(parse_form(&t, &all[0], &all).is_ok());
    }
}
