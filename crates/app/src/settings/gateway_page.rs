// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Gateways: run the session browser of some accounts on a other machine
//! (kopermail-gateway), for a mail server that only lets a browser on that system in.
//! Up to five gateways, each one folds open. The passwords go to the system keyring,
//! never in settings.json.

mod form;
mod actions;
mod view;

use lang::tk;
use form::{PASSWORD_AGAIN, form_changed, new_section, parse_form, same_server, target_key, typed};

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

const PASSWORD_SAVED: &str = tk!("A password is saved, leave empty to keep it");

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
}

#[cfg(test)]
mod tests {
    use super::form::{Typed, check_address};
    #[test]
    fn address_check_refuses_odd_ports_and_url_parts() {
        assert!(check_address("192.168.122.10:9443").is_ok());
        assert!(check_address("[::1]:9443").is_ok());
        for bad in [
            "x:+9443", "x:09443", "::1:9443", "a/b:1", "u@h:1", "h:0", "h:65536", "h:",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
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
