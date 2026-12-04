//! Settings > Gateway: run the session browser of some accounts on a other machine
//! (kopermail-gateway), for a mail server that only lets a browser on that system in.
//! The password goes to the system keyring, never in settings.json.

use gpui::{
    AppContext as _, Context, Div, Entity, ParentElement, Styled as _, Window, div, prelude::*,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use session::remote::{GatewayTarget, parse_fingerprint, proto::valid_user};
use settings::{AccountKind, GATEWAY_SECRET, Gateway};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

pub struct GatewayForm {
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

/// The form differs from what is saved: a typed password counts always, it is never shown.
fn form_changed(saved: &Gateway, address: &str, fingerprint: &str, user: &str, password: &str) -> bool {
    !password.is_empty() || saved.address != address || saved.fingerprint != fingerprint || saved.user != user
}

/// host:port with a port 1..65535 and a host without spaces.
fn check_address(text: &str) -> Result<(), String> {
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let (h, p) = rest.split_once("]:").ok_or("Write a IPv6 address as [ip]:port")?;
            (h, p)
        }
        None => text.rsplit_once(':').ok_or("Give the address as host:port, like 192.168.122.10:9443")?,
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The host part of the address is not valid".into());
    }
    match port.parse::<u16>() {
        Ok(p) if p > 0 => Ok(()),
        _ => Err("The port must be a number from 1 to 65535".into()),
    }
}

/// The new gateway settings out of the typed values, or what is wrong.
fn parse_form(address: &str, fingerprint: &str, user: &str, keep: &[String]) -> Result<Gateway, String> {
    if address.is_empty() && fingerprint.is_empty() && user.is_empty() {
        return Ok(Gateway {
            accounts: keep.to_vec(),
            ..Gateway::default()
        });
    }
    check_address(address)?;
    if parse_fingerprint(fingerprint).is_none() {
        return Err(
            "The fingerprint is 64 hex characters (colons are fine), as `kopermail-gateway fingerprint` prints it"
                .into(),
        );
    }
    if !valid_user(user) {
        return Err("The user name is 1 to 32 of a-z, 0-9, dot, dash or underscore".into());
    }
    Ok(Gateway {
        address: address.to_owned(),
        fingerprint: fingerprint.to_owned(),
        user: user.to_owned(),
        accounts: keep.to_vec(),
    })
}

impl Shell {
    pub(super) fn open_gateway_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.settings.general.gateway.clone();
        let has_password = vault::secret_get(GATEWAY_SECRET).is_some();
        let mut typed = Vec::new();
        let mut field = |hint: &str, v: String| {
            let hint = hint.to_owned();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(v));
            typed.push(cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
            input
        };
        let (address, fingerprint, user) = (
            field("192.168.122.10:9443", g.address),
            field("AB:CD:... (kopermail-gateway fingerprint)", g.fingerprint),
            field("User on the gateway", g.user),
        );
        self.gateway_form = Some(GatewayForm {
            address,
            fingerprint,
            user,
            password: field(
                if has_password {
                    "A password is saved, leave empty to keep it"
                } else {
                    "Password of that user"
                },
                String::new(),
            ),
            error: None,
            ok: None,
            testing: false,
            _typed: typed,
        });
        self.start_gateway_stats(cx);
        cx.notify();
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

    fn save_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.gateway_form.as_ref() else {
            return;
        };
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
        let (address, fingerprint, user, password) =
            (read(&f.address), read(&f.fingerprint), read(&f.user), read(&f.password));
        let old = self.settings.general.gateway.clone();
        let result = parse_form(&address, &fingerprint, &user, &old.accounts).and_then(|new| {
            if !password.is_empty() {
                vault::secret_set(GATEWAY_SECRET, &password)
                    .map_err(|e| format!("The password could not go in the keyring: {e}"))?;
            } else if !new.address.is_empty() && vault::secret_get(GATEWAY_SECRET).is_none() {
                return Err("Fill in the password of the gateway user".into());
            }
            Ok(new)
        });
        match result {
            Ok(new) => {
                let password_changed = !password.is_empty();
                let moved = self.apply_gateway(old, new, password_changed, cx);
                let text = match moved {
                    0 => "Saved".to_owned(),
                    1 => "Saved, 1 account connects again".to_owned(),
                    n => format!("Saved, {n} accounts connect again"),
                };
                if let Some(f) = self.gateway_form.as_mut() {
                    f.error = None;
                    f.ok = Some(text);
                    // the password is in the keyring now, a empty field keeps it
                    if password_changed {
                        f.password.update(cx, |s, cx| {
                            s.set_value("", window, cx);
                            s.set_placeholder("A password is saved, leave empty to keep it", window, cx);
                        });
                    }
                }
                self.notice = Some("Gateway saved".into());
            }
            Err(e) => {
                if let Some(f) = self.gateway_form.as_mut() {
                    f.ok = None;
                    f.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    /// The typed values as a target, the typed password or else the saved one.
    fn gateway_target_of_form(&self, cx: &Context<Self>) -> Result<GatewayTarget, String> {
        let f = self.gateway_form.as_ref().ok_or("No form")?;
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
        let (address, fingerprint, user, typed) =
            (read(&f.address), read(&f.fingerprint), read(&f.user), read(&f.password));
        if address.is_empty() {
            return Err("Fill in the address of the gateway first".into());
        }
        let g = parse_form(&address, &fingerprint, &user, &[])?;
        let password = if typed.is_empty() {
            vault::secret_get(GATEWAY_SECRET).ok_or("Fill in the password of the gateway user")?
        } else {
            typed
        };
        Ok(GatewayTarget {
            address: g.address,
            fingerprint: g.fingerprint,
            user: g.user,
            password: session::Secret::new(password),
        })
    }

    /// Sign in on the gateway without starting a browser: address, certificate and
    /// password checked in one go, before any account moves there.
    fn test_gateway(&mut self, cx: &mut Context<Self>) {
        let target = self.gateway_target_of_form(cx);
        let Some(f) = self.gateway_form.as_mut() else {
            return;
        };
        f.ok = None;
        let target = match target {
            Ok(t) => t,
            Err(e) => {
                f.error = Some(e);
                cx.notify();
                return;
            }
        };
        f.error = None;
        f.testing = true;
        let task = self
            .rt
            .spawn(async move { session::remote::probe(&target).await });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |s, cx| {
                // closed in the mean time: nothing to show
                let Some(f) = s.gateway_form.as_mut() else {
                    return;
                };
                f.testing = false;
                match outcome {
                    Ok(Ok(())) => {
                        f.ok = Some("The gateway answers and the sign-in works".into());
                    }
                    Ok(Err(e)) => f.error = Some(e.to_string()),
                    Err(e) => f.error = Some(format!("The test stopped: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// "Add Microsoft 365 account": with a gateway set up, ask first where the sign-in
    /// runs. The switch under the buttons was easy to miss, the browser just opened.
    pub(crate) fn add_account_asking(&mut self, cx: &mut Context<Self>) {
        let host = self.settings.general.gateway.address.clone();
        if host.is_empty() || self.demo {
            self.add_account(cx);
            return;
        }
        self.ask_choice(
            "Where should this account sign in?",
            format!(
                "Through the gateway ({host}): its sign-in window and connection run on the gateway machine. \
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
    /// gateway when that was picked; before its session starts, that one reads the list.
    pub(crate) fn mark_for_gateway(&mut self, id: &str, cx: &mut Context<Self>) {
        let g = &self.settings.general.gateway;
        if !self.new_via_gateway || g.address.is_empty() || g.accounts.iter().any(|a| a == id) {
            return;
        }
        let id = id.to_owned();
        tracing::info!("account {id}: its browser runs on the gateway");
        self.update_settings(move |s| s.general.gateway.accounts.push(id), cx);
    }

    /// Under the add buttons and in the welcome popup: the choice to run a new
    /// microsoft account through the gateway, or the way to set one up first.
    pub(crate) fn new_account_gateway_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.settings.general.gateway.address.is_empty() {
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
        }
        let row = ui::toggle_row(
            "new-via-gateway",
            "Run new Microsoft accounts through the gateway",
            Some("Their sign-in window and connection run on the gateway machine. Not for Gmail, IMAP or POP3."),
            self.new_via_gateway,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.new_via_gateway = !this.new_via_gateway;
            cx.notify();
        }));
        div().child(row)
    }

    fn toggle_gateway_account(&mut self, id: String, cx: &mut Context<Self>) {
        let old = self.settings.general.gateway.clone();
        let mut new = old.clone();
        if let Some(i) = new.accounts.iter().position(|a| *a == id) {
            new.accounts.remove(i);
        } else {
            new.accounts.push(id);
        }
        self.apply_gateway(old, new, false, cx);
        cx.notify();
    }

    fn remove_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        vault::secret_delete(GATEWAY_SECRET);
        let old = self.settings.general.gateway.clone();
        let moved = self.apply_gateway(old, Gateway::default(), true, cx);
        // a empty form again, with the result on it, so it is clear what happend
        self.open_gateway_settings(window, cx);
        let text = match moved {
            0 => "Gateway removed".to_owned(),
            n => format!("Gateway removed, {n} account(s) connect from here again"),
        };
        if let Some(f) = self.gateway_form.as_mut() {
            f.ok = Some(text);
        }
        self.notice = Some("Gateway removed, the accounts connect from here again".into());
        cx.notify();
    }

    /// Save, and start the session again of every account whose browser moves.
    /// Gives how many accounts got a new session.
    fn apply_gateway(&mut self, old: Gateway, new: Gateway, password_changed: bool, cx: &mut Context<Self>) -> usize {
        let ids: Vec<String> = self
            .gateway_candidates()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                let (was, is) = (old.applies_to(id), new.applies_to(id));
                was != is || (is && (password_changed || old != new))
            })
            .collect();
        self.update_settings(move |s| s.general.gateway = new, cx);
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
        let g = &self.settings.general.gateway;
        let label = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        let mut page = v_flex()
            .child(ui::heading("Gateway", p))
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .pb_4()
                    .child(
                        "For a mail server that only lets a browser on a certain system in: \
                         kopermail-gateway runs on that system (a Windows vm, say) and the \
                         browser of the accounts below runs there. Start it with \
                         \"kopermail-gateway init\" and \"user add\", then fill this in.",
                    ),
            )
            .child(
                div().text_sm().text_color(p.muted).pb_4().child(
                    "Note: when an account must sign in again, its sign-in window opens on \
                     the gateway machine, not here. Sign in there (in the vm).",
                ),
            );
        if let Some(f) = &self.gateway_form {
            let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_owned();
            let changed = form_changed(g, &read(&f.address), &read(&f.fingerprint), &read(&f.user), &read(&f.password));
            // nothing to save: say it is saved when there is a gateway, else just grey
            let save_label = if changed || g.address.is_empty() { "Save" } else { "Saved ✓" };
            // the old result is stale as soon as someone types
            let ok = f.ok.clone().filter(|_| !changed);
            page = page.child(
                v_flex()
                    .gap_2()
                    .pb_4()
                    .child(label("Address (host:port)"))
                    .child(Input::new(&f.address).small())
                    .child(label("Certificate fingerprint"))
                    .child(Input::new(&f.fingerprint).small())
                    .child(label("User"))
                    .child(Input::new(&f.user).small())
                    .child(label("Password"))
                    .child(Input::new(&f.password).small().mask_toggle())
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_end()
                            // the result goes left of the buttons, where the eye is after a click
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .children(f.error.clone().map(|e| div().text_color(p.danger).child(e)))
                                    .children(
                                        ok.filter(|_| f.error.is_none())
                                            .map(|t| div().text_color(p.success).child(t)),
                                    ),
                            )
                            .child(
                                Button::new("gateway-test")
                                    .label(if f.testing { "Testing…" } else { "Test connection" })
                                    .small()
                                    .outline()
                                    .disabled(f.testing)
                                    .on_click(cx.listener(|this, _, _, cx| this.test_gateway(cx))),
                            )
                            .when(!g.address.is_empty(), |d| {
                                d.child(
                                    Button::new("gateway-remove")
                                        .label("Remove gateway")
                                        .small()
                                        .outline()
                                        .disabled(f.testing)
                                        .on_click(cx.listener(|this, _, window, cx| this.remove_gateway(window, cx))),
                                )
                            })
                            .child(
                                Button::new("gateway-save")
                                    .label(save_label)
                                    .small()
                                    .primary()
                                    .disabled(!changed || f.testing)
                                    .on_click(cx.listener(|this, _, window, cx| this.save_gateway(window, cx))),
                            ),
                    ),
            );
        }
        let configured = !g.address.is_empty();
        page = page.child(
            div()
                .pt_2()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("Accounts with their browser on the gateway"),
        );
        if !configured {
            page = page.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("Save a gateway first."),
            );
        }
        for (i, (id, name)) in self.gateway_candidates().into_iter().enumerate() {
            let on = g.accounts.contains(&id);
            let row = ui::toggle_row(("gateway-acc", i), &name, None, on && configured, p);
            page = page.child(if configured {
                row.on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_gateway_account(id.clone(), cx)
                }))
            } else {
                row.opacity(0.5)
            });
        }
        page.child(div().pt_4().child(self.gateway_connections(p, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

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
        let keep = vec!["primary".to_owned()];
        let g = parse_form("10.0.0.2:9443", FP, "bart", &keep).unwrap();
        assert_eq!(g.accounts, keep);
        assert!(g.applies_to("primary"));
        assert!(parse_form("10.0.0.2:9443", "AB:CD", "bart", &keep).is_err());
        assert!(parse_form("10.0.0.2:9443", FP, "Bart", &keep).is_err());
        // all empty: no gateway, the account picks stay
        let empty = parse_form("", "", "", &keep).unwrap();
        assert!(!empty.applies_to("primary"));
        assert_eq!(empty.accounts, keep);
    }
}
