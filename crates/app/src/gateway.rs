//! Which accounts run their session browser on kopermail-gateway, and with what.

use session::Secret;
use session::remote::GatewayTarget;

/// The gateway for this account, None when it runs its browser here. The password comes
/// from the keyring; missing, the session stops with a clear message to set it.
pub fn target_for(gw: &settings::Gateway, account: &str) -> Option<GatewayTarget> {
    if !gw.applies_to(account) {
        return None;
    }
    let password = vault::secret_get(settings::GATEWAY_SECRET).unwrap_or_default();
    Some(GatewayTarget {
        address: gw.address.trim().to_owned(),
        fingerprint: gw.fingerprint.trim().to_owned(),
        user: gw.user.trim().to_owned(),
        password: Secret::new(password),
    })
}
