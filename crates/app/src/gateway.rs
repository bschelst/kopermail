// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which accounts run their session browser on kopermail-gateway, on which one, and
//! with what. Each gateway has its password in the keyring under its own id.

use session::Secret;
use session::remote::GatewayTarget;
use settings::{GATEWAY_SECRET, LEGACY_GATEWAY_ID, gateway_secret};

/// The gateway for this account, None when it runs its browser here. The password comes
/// from the keyring; missing, the session stops with a clear message to set it.
/// `name` is the account as kopermail shows it, the gateway shows it with the computer.
pub fn target_for(general: &settings::General, account: &str, name: &str) -> Option<GatewayTarget> {
    let gw = general.gateway_of(account)?;
    Some(GatewayTarget {
        address: gw.address.trim().to_owned(),
        fingerprint: gw.fingerprint.trim().to_owned(),
        user: gw.user.trim().to_owned(),
        password: Secret::new(password_of(&gw.id).unwrap_or_default()),
        client: session::remote::proto::clean_name(&general.computer_name()),
        account: session::remote::proto::clean_name(name),
    })
}

/// The saved password of this gateway. The one of the single gateway from before
/// moves to its own name the first time, and the old entry goes.
pub fn password_of(id: &str) -> Option<String> {
    if let Some(pw) = vault::secret_get(&gateway_secret(id)) {
        return Some(pw);
    }
    if id != LEGACY_GATEWAY_ID {
        return None;
    }
    let old = vault::secret_get(GATEWAY_SECRET)?;
    match vault::secret_set(&gateway_secret(id), &old) {
        Ok(()) => vault::secret_delete(GATEWAY_SECRET),
        // keep the old one, next time again
        Err(e) => tracing::warn!("gateway password not moved in the keyring: {e}"),
    }
    Some(old)
}

pub fn set_password(id: &str, password: &str) -> Result<(), String> {
    vault::secret_set(&gateway_secret(id), password)
}

/// The password of a removed gateway, and the old single one when it was that one.
pub fn delete_password(id: &str) {
    vault::secret_delete(&gateway_secret(id));
    if id == LEGACY_GATEWAY_ID {
        vault::secret_delete(GATEWAY_SECRET);
    }
}
