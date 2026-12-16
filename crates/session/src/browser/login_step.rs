// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What a tab does when a login page shows up, and the parking after.

use super::*;

pub(super) fn on_login_page(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(is_login_host))
        .unwrap_or(false)
}

/// Outlook keeps the key of its token cache in a session cookie, that one dies with
/// the browser and then the next start has to sign in again. Before the browser stops
/// (and once outlook is ready) the cookie gets an expiry, so it stays in the profile next
/// to the cache it opens. Best effort, a failure only costs one more sign-in.
/// A token of outlook itself, not of a side service like loki.delve.
pub(super) fn outlook_has_token(tokens: &TokenCache) -> bool {
    tokens
        .hosts()
        .iter()
        .any(|h| h.starts_with("outlook.") && is_outlook_host(h))
}

/// True when a key cookie was found and got its expiry.
pub(super) async fn keep_msal_cache_key(cdp: &Cdp, session: &str) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let outcome = async {
        // a android WebView has no Storage cookies (no browser contexts), its page
        // has the same cookie jar over Network
        let (cookies, webview) = match cdp.call("Storage.getCookies", json!({}), None).await {
            Ok(c) => (c, false),
            Err(_) => (
                cdp.call("Network.getAllCookies", json!({}), Some(session))
                    .await?,
                true,
            ),
        };
        let Some(params) = crate::msal_key::persisted_key_cookies(&cookies, now) else {
            return anyhow::Ok(false);
        };
        if webview {
            cdp.call("Network.setCookies", params, Some(session))
                .await?;
        } else {
            cdp.call("Storage.setCookies", params, None).await?;
        }
        anyhow::Ok(true)
    }
    .await;
    match outcome {
        Ok(true) => {
            tracing::info!("outlook cache key kept for the next start");
            true
        }
        Ok(false) => false,
        Err(e) => {
            tracing::warn!("outlook cache key not kept: {e:#}");
            false
        }
    }
}

/// True when the sign-in page waits for a person, a hidden browser never gets past it.
pub(super) fn needs_person(step: &str, url: &str) -> bool {
    matches!(
        step,
        "password" | "code" | "approve in app" | "pick an account (more than one)" | "user name"
    ) || (step == "unknown" && on_passkey_page(url))
}

/// The page of microsoft that asks for a passkey or a security key.
fn on_passkey_page(url: &str) -> bool {
    on_login_page(url)
        && Url::parse(url).is_ok_and(|u| {
            u.path_segments()
                .is_some_and(|mut s| s.any(|p| p.eq_ignore_ascii_case("fido")))
        })
}

pub(super) async fn login_step(page: &PageCtx, hint: Option<&str>) -> &'static str {
    // the hint goes in as a json literal, it can not break out of the script
    let hint = json!(hint.map(str::to_ascii_lowercase)).to_string();
    let expression = format!("{LOGIN_STEP_JS}({hint})");
    let out = page
        .cdp
        .call(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
            Some(&page.session),
        )
        .await;
    let text = out
        .ok()
        .and_then(|v| v["result"]["value"].as_str().map(str::to_owned))
        .unwrap_or_default();
    // only fixed words leave the page, nothing it wrote itself
    match text.as_str() {
        "password" => "password",
        "code" => "code",
        "approve in app" => "approve in app",
        "stay signed in (yes clicked)" => "stay signed in (yes clicked)",
        "pick an account (clicked)" => "pick an account (clicked)",
        "pick an account (more than one)" => "pick an account (more than one)",
        "user name" => "user name",
        _ => "unknown",
    }
}

/// Minimize the browser window, used when it has to stay for the session.
pub(super) async fn minimize(page: &PageCtx) {
    let window = page
        .cdp
        .call("Browser.getWindowForTarget", json!({}), Some(&page.session))
        .await;
    if let Ok(w) = window
        && let Some(id) = w["windowId"].as_i64()
    {
        let _ = page
            .cdp
            .call(
                "Browser.setWindowBounds",
                json!({ "windowId": id, "bounds": { "windowState": "minimized" } }),
                None,
            )
            .await;
    }
}

/// Park the hidden tab when it was quiet long enough, on its own task so the watch
/// goes on. Only the app page itself, signed in with a token of outlook.
pub(super) fn maybe_park(page: &PageCtx, url_rx: &watch::Receiver<String>, signed_in: bool) {
    let kind = page_kind(&url_rx.borrow());
    // a tab that never parks held 550 MB on the gateway without a word in the log
    page.parker.tell_if_stuck(kind, signed_in);
    if kind != crate::park::PageKind::App {
        return;
    }
    let (cdp, session, parker, url_rx) = (
        page.cdp.clone(),
        page.session.clone(),
        page.parker.clone(),
        url_rx.clone(),
    );
    spawn_here(async move {
        parker.maybe_park(&cdp, &session, &url_rx, signed_in).await;
    });
}

/// Load the web app again: it renews its tokens (silently, with its refresh token) and
/// they are caught like always. When that sign-in is over too (sign-in frequency of the
/// tenant), the page goes to the login and the sign-in watch takes over.
/// At most once in a while: many requests fail together after the token ends.
pub(super) async fn renew_tokens(cdp: &Cdp, session: &str, parker: &Parker, url_rx: &watch::Receiver<String>) {
    // a parked tab gets its new tokens from the wake, it loads outlook anyway
    if parker.ensure_awake(cdp, session, url_rx).await {
        return;
    }
    if !parker.renew_due(RENEW_EVERY) {
        return;
    }
    tracing::info!("tokens are over: outlook in the session loads again for new ones");
    if let Err(e) = cdp.call("Page.reload", json!({}), Some(session)).await {
        tracing::warn!("reload for new tokens failed: {e:#}");
    }
}
