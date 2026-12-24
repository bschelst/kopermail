// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Start the browser, clean what a old one left and attach to its page.

use super::*;

/// End what is still running on our profile after our browser quit.
pub(super) async fn end_leftovers(profile: &std::path::Path) {
    match crate::stale::end_browsers_on(profile).await {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!("ended {n} browser helper(s) left on the profile");
            // the os needs a moment to let go of the profile lock
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(e) => tracing::warn!("could not end the browser helpers on the profile: {e:#}"),
    }
}

/// The browser never saves a file: the app gets attachments itself over fetch. A
/// company proxy (defender for cloud apps) blocked a robots.txt every 15 s and the
/// browser put each "Blocked_....txt" notice in Downloads, over a thousand a day.
/// A android WebView (kopermail-gateway on a phone) has no browser contexts, there the
/// page itself gets it.
pub(crate) async fn deny_downloads(cdp: &Cdp, session: &str) {
    let deny = json!({ "behavior": "deny" });
    if cdp
        .call("Browser.setDownloadBehavior", deny.clone(), None)
        .await
        .is_ok()
    {
        return;
    }
    if let Err(e) = cdp
        .call("Page.setDownloadBehavior", deny, Some(session))
        .await
    {
        tracing::warn!("downloads of the browser not turned off: {e:#}");
    }
}

/// Headless edge says "HeadlessEdg" in its user agent. Sign-in policies can treat that
/// as an unknown browser, so the hidden one uses the user agent of the same edge
/// with a window.
pub(super) async fn plain_user_agent(cdp: &Cdp, session: &str) {
    let ua = match cdp.call("Browser.getVersion", json!({}), None).await {
        Ok(v) => v["userAgent"].as_str().unwrap_or_default().to_owned(),
        Err(e) => {
            tracing::debug!("no browser version: {e:#}");
            return;
        }
    };
    if !ua.contains("Headless") {
        return;
    }
    let plain = ua
        .replace("HeadlessChrome", "Chrome")
        .replace("Headless", "");
    if let Err(e) = cdp
        .call(
            "Network.setUserAgentOverride",
            json!({ "userAgent": plain }),
            Some(session),
        )
        .await
    {
        tracing::debug!("user agent not set: {e:#}");
    }
}

/// A browser whose devtools pipe closed before the first answer. On a slow windows
/// edge hands over to a old edge on the profile later as launch looks (300ms), then
/// the first call finds the pipe closed: "connection closed during Target.getTargets"
pub(super) fn closed_at_start(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("browser connection closed")
}

/// Start the browser and attach to its page. When the browser is gone at once, the
/// old browsers on our profile are ended and it starts again, a few times.
pub(super) async fn start_attached(
    cfg: &SessionConfig,
    exe: Option<&std::path::Path>,
    headless: bool,
    start_url: &str,
) -> Result<Started> {
    let mut tries = 0u32;
    loop {
        let (launched, cdp, cdp_events) = Browser::start(cfg, exe, headless, start_url).await?;
        let e = match attach_page(&cdp).await {
            Ok((session, target)) => return Ok((launched, cdp, cdp_events, session, target)),
            Err(e) => e,
        };
        let local = cfg.gateway.is_none();
        if !local || tries >= START_RETRIES || !closed_at_start(&e) || crate::launch::yields_profiles() {
            // on a slow windows the browser goes away after `launch` looked, same reason
            return Err(if local && closed_at_start(&e) && crate::is_elevated() {
                e.context(crate::launch::AS_ADMINISTRATOR)
            } else {
                e
            });
        }
        tries += 1;
        // ours is gone anyway, drop it before the old ones are ended
        drop(cdp);
        drop(launched);
        let n = crate::stale::end_browsers_on(&cfg.profile_dir)
            .await
            .unwrap_or_else(|err| {
                tracing::warn!("could not end the old browser on the profile: {err:#}");
                0
            });
        tracing::warn!("browser went away at the start ({e:#}), ended {n} old one(s), try {tries}");
        tokio::time::sleep(Duration::from_secs(2 * u64::from(tries))).await;
    }
}

pub(super) async fn attach_page(cdp: &Cdp) -> Result<(String, String)> {
    let targets = cdp
        .call_with_timeout("Target.getTargets", json!({}), None, FIRST_ANSWER_TIMEOUT)
        .await?;
    let target_id = targets["targetInfos"]
        .as_array()
        // "app" too: the sign-in window is started as an app window
        .and_then(|all| {
            all.iter()
                .find(|t| t["type"] == "page" || t["type"] == "app")
        })
        .and_then(|t| t["targetId"].as_str())
        .context("the browser has no page")?
        .to_owned();
    let attached = cdp
        .call(
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
            None,
        )
        .await?;
    let session = attached["sessionId"]
        .as_str()
        .context("attach gave no session")?
        .to_owned();
    cdp.call("Page.enable", json!({}), Some(&session)).await?;
    deny_downloads(cdp, &session).await;
    enable_network(cdp, &session).await?;
    // popups and new tabs are their own targets, discovery tells us about them
    cdp.call(
        "Target.setDiscoverTargets",
        json!({ "discover": true }),
        None,
    )
    .await?;
    Ok((session, target_id))
}

/// Popup or new tab: attach and listen there too.
pub(super) async fn attach_extra(cdp: &Cdp, target_id: &str) -> Result<()> {
    let attached = cdp
        .call(
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
            None,
        )
        .await?;
    let session = attached["sessionId"]
        .as_str()
        .context("attach gave no session")?;
    enable_network(cdp, session).await
}

/// Also auto attach to workers and frames, mail api calls can come from a worker.
pub(super) async fn enable_network(cdp: &Cdp, session: &str) -> Result<()> {
    cdp.call("Network.enable", json!({}), Some(session)).await?;
    cdp.call(
        "Target.setAutoAttach",
        json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true }),
        Some(session),
    )
    .await?;
    Ok(())
}
