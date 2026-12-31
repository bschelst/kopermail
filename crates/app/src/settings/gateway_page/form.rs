// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The form of one gateway and the checks on what was typed.

use lang::{tk, tr};
use super::*;

/// What is typed in one section, trimmed (the password not: spaces in it count).
pub(super) struct Typed {
    pub(super) name: String,
    pub(super) address: String,
    pub(super) fingerprint: String,
    pub(super) user: String,
    pub(super) password: String,
}

pub(super) fn typed(s: &GatewaySection, cx: &gpui::App) -> Typed {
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
pub(super) fn form_changed(saved: &Gateway, t: &Typed) -> bool {
    !t.password.is_empty()
        || saved.name != t.name
        || saved.address != t.address
        || saved.fingerprint != t.fingerprint
        || saved.user != t.user
}

/// host:port with a port 1..65535. The host is a name or ipv4 (letters, digits, . - _)
/// or a ipv6 in [brackets], nothing that looks like a url.
pub(super) fn check_address(text: &str) -> Result<(), String> {
    let (host, port, v6) = match text.strip_prefix('[') {
        Some(rest) => {
            let (h, p) = rest
                .split_once("]:")
                .ok_or(tr!("Write a IPv6 address as [ip]:port"))?;
            (h, p, true)
        }
        None => {
            let (h, p) = text
                .rsplit_once(':')
                .ok_or(tr!("Give the address as host:port, like 192.168.122.10:9443"))?;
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
        return Err(tr!("The host part of the address is not valid").into());
    }
    // only digits: "+9443" or "09443" would look like an other address than 9443
    let digits = !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
    match port.parse::<u16>() {
        Ok(p) if digits && p > 0 && !port.starts_with('0') => Ok(()),
        _ => Err(tr!("The port must be a number from 1 to 65535").into()),
    }
}

pub(super) const PASSWORD_AGAIN: &str = tk!("An other address or fingerprint needs the password again");

/// The kept password may go to this server: it is the one it was typed for.
pub(super) fn same_server(new: &Gateway, saved: &Gateway) -> bool {
    settings::same_address(&new.address, &saved.address) && new.fingerprint == saved.fingerprint
}

/// The new settings of gateway `saved` out of the typed values, or what is wrong. `all`
/// is every gateway, its address may not be the one of a other.
pub(super) fn parse_form(t: &Typed, saved: &Gateway, all: &[Gateway]) -> Result<Gateway, String> {
    if t.name.chars().count() > MAX_GATEWAY_NAME {
        return Err(tr!("The name is at most {n} characters", n = MAX_GATEWAY_NAME));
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
        return Err(tr!(
            "Gateway \"{name}\" has this address already",
            name = other.shown_name()
        ));
    }
    if parse_fingerprint(&t.fingerprint).is_none() {
        return Err(
            tr!("The fingerprint is 64 hex characters (colons are fine), as `kopermail-gateway fingerprint` prints it")
                .into(),
        );
    }
    if !valid_user(&t.user) {
        return Err(tr!("The user name is 1 to 32 of a-z, 0-9, dot, dash or underscore").into());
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
pub(super) fn new_section(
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
    let name = field(tr!("Like: Work VM"), g.name.clone());
    let address = field("192.168.122.10:9443", g.address.clone());
    let fingerprint = field(
        tr!("AB:CD:... (kopermail-gateway fingerprint)"),
        g.fingerprint.clone(),
    );
    let user = field(tr!("User on the gateway"), g.user.clone());
    let password = field(
        if has_password {
            lang::text(PASSWORD_SAVED)
        } else {
            tr!("Password of that user")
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
pub(super) fn target_key(g: Option<&Gateway>) -> Option<(&str, &str, &str, &str)> {
    g.map(|g| {
        (
            g.id.as_str(),
            g.address.as_str(),
            g.fingerprint.as_str(),
            g.user.as_str(),
        )
    })
}

#[cfg(test)]
mod password_tests {
    use super::*;

    #[test]
    fn the_password_stays_with_its_server() {
        let at = |address: &str, fingerprint: &str| Gateway {
            address: address.into(),
            fingerprint: fingerprint.into(),
            ..Gateway::default()
        };
        let saved = at("10.0.0.5:8443", "aa");
        assert!(same_server(&at("10.0.0.5:8443", "aa"), &saved));
        assert!(!same_server(&at("10.0.0.6:8443", "aa"), &saved));
        assert!(!same_server(&at("10.0.0.5:8443", "bb"), &saved));
    }
}
