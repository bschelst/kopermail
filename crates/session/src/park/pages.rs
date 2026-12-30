// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What kind of page is open, and go to a other one.

use super::*;

/// What the top page of the tab is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageKind {
    /// the outlook web app (any page of an outlook host but the park page)
    App,
    /// the park page of an outlook origin
    Parked,
    /// microsoft's sign-in pages
    Login,
    /// anything else (about:blank, a landing page)
    Other,
}

/// An outlook app host: outlook.office.com, outlook.live.com, outlook.cloud.microsoft,
/// also behind the cloud app proxy (outlook.office.com.mcas.ms). Not graph, not delve.
fn outlook_app_host(host: &str) -> bool {
    let real = behind_cloud_app_proxy(host).unwrap_or(host);
    real.starts_with("outlook.") && is_outlook_host(host)
}

pub(crate) fn page_kind(url: &str) -> PageKind {
    let Ok(u) = Url::parse(url) else {
        return PageKind::Other;
    };
    let Some(host) = u.host_str().map(str::to_ascii_lowercase) else {
        return PageKind::Other;
    };
    if is_login_host(&host) {
        return PageKind::Login;
    }
    if u.scheme() != "https" || !outlook_app_host(&host) {
        return PageKind::Other;
    }
    if PARK_PATHS.contains(&u.path()) {
        PageKind::Parked
    } else {
        PageKind::App
    }
}

/// "https://<host>" of an outlook page, None for anything else.
fn outlook_origin(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    (u.scheme() == "https" && u.port().is_none() && outlook_app_host(&host))
        .then(|| format!("https://{host}"))
}

/// The park page `path` on the same origin as the app page `url`.
pub(crate) fn park_url(url: &str, path: &str) -> Option<String> {
    (page_kind(url) == PageKind::App)
        .then(|| outlook_origin(url))
        .flatten()
        .map(|o| format!("{o}{path}"))
}

/// The app on the same origin as the parked page, so its cache is found again: the
/// start url when that is the same origin, else /mail/ of the origin.
pub(crate) fn wake_url(parked: &str, start: &str) -> Option<String> {
    let origin = outlook_origin(parked)?;
    if outlook_origin(start).as_deref() == Some(origin.as_str()) {
        return Some(start.to_owned());
    }
    Some(format!("{origin}/mail/"))
}

pub(super) async fn navigate(cdp: &Cdp, session: &str, url: &str) -> Result<()> {
    let out = cdp
        .call("Page.navigate", json!({ "url": url }), Some(session))
        .await?;
    // a download (a proxy that blocks the page) or a network error
    if out["isDownload"].as_bool() == Some(true) {
        bail!("{CAME_AS_DOWNLOAD}");
    }
    if let Some(err) = out["errorText"].as_str().filter(|e| !e.is_empty()) {
        bail!("navigation failed: {err}");
    }
    Ok(())
}

/// Load the page again and wait till the new one is there. The address stays the same, but
/// the browser says it again for every page that comes in the tab. That can also be a late
/// word about the page of before, so the birth time of the page has to be a other one too.
pub(super) async fn reload(
    cdp: &Cdp,
    session: &str,
    url_rx: &watch::Receiver<String>,
    limit: Duration,
) -> Result<()> {
    let load = async {
        // None: this page says nothing, then the word of the browser is all there is
        let old = born(cdp, session).await;
        let mut page = url_rx.clone();
        page.mark_unchanged();
        cdp.call("Page.reload", json!({}), Some(session)).await?;
        page.changed().await?;
        while old.is_some() && born(cdp, session).await.is_none_or(|t| Some(t) == old) {
            tokio::time::sleep(LOAD_POLL).await;
        }
        while !document_complete(cdp, session).await {
            tokio::time::sleep(LOAD_POLL).await;
        }
        Ok(())
    };
    // over all of it, one call alone to a page that hangs takes longer
    match tokio::time::timeout(limit, load).await {
        Ok(r) => r,
        Err(_) => bail!("page not back within {} s", limit.as_secs()),
    }
}

/// a page that hangs does not say when it was born, the reload may not wait long for that
const BORN_WAIT: Duration = Duration::from_secs(2);

/// When this page came in the tab, a other time for every load of the same address. The
/// loader id of the browser says the same, but a gateway does not let that question trough.
async fn born(cdp: &Cdp, session: &str) -> Option<f64> {
    let how = json!({ "expression": "performance.timeOrigin", "returnByValue": true });
    let said = cdp.call_with_timeout("Runtime.evaluate", how, Some(session), BORN_WAIT).await.ok()?;
    said["result"]["value"].as_f64()
}

/// the page may take this long to say it lives. Two times this is under FINISH_WAIT, else
/// the waiting requests are let in a dead page just before it goes
const ALIVE_WAIT: Duration = Duration::from_secs(4);

/// Done when waiting for the requests in the page makes no sense: it gives no sign of life
/// twice in a row.
pub(super) async fn no_sign_of_life(cdp: &Cdp, session: &str) {
    let mut silent = 0;
    while silent < 2 {
        if alive(cdp, session).await {
            silent = 0;
            tokio::time::sleep(FINISH_WAIT).await;
        } else {
            silent += 1;
            tokio::time::sleep(LOAD_POLL).await;
        }
    }
}

/// The page still works. With a timer: a frozen page answers a plain evaluate too, but its
/// requests stand still.
async fn alive(cdp: &Cdp, session: &str) -> bool {
    let how = json!({
        "expression": "new Promise(r => setTimeout(() => r(1), 0))",
        "awaitPromise": true,
        "returnByValue": true,
    });
    cdp.call_with_timeout("Runtime.evaluate", how, Some(session), ALIVE_WAIT)
        .await
        .is_ok_and(|v| v["result"]["value"] == 1)
}

/// Wait till the top page is of the wanted kind and done loading.
pub(super) async fn wait_for(
    cdp: &Cdp,
    session: &str,
    url_rx: &watch::Receiver<String>,
    limit: Duration,
    want: impl Fn(PageKind) -> bool,
) -> Result<()> {
    let start = Instant::now();
    loop {
        let kind = page_kind(&url_rx.borrow());
        if want(kind) && document_complete(cdp, session).await {
            return Ok(());
        }
        if start.elapsed() > limit {
            bail!("page not ready within {} s", limit.as_secs());
        }
        tokio::time::sleep(LOAD_POLL).await;
    }
}

async fn document_complete(cdp: &Cdp, session: &str) -> bool {
    cdp.call(
        "Runtime.evaluate",
        json!({ "expression": "document.readyState", "returnByValue": true }),
        Some(session),
    )
    .await
    .is_ok_and(|v| v["result"]["value"] == "complete")
}

/// The page is on screen now (the sign-in page on the phone). A evaluate works also
/// on a frozen page, so this answers there too. No answer counts as not on screen,
/// then the thaw goes like before
pub(super) async fn page_on_screen(cdp: &Cdp, session: &str) -> bool {
    cdp.call(
        "Runtime.evaluate",
        json!({ "expression": "document.visibilityState", "returnByValue": true }),
        Some(session),
    )
    .await
    .is_ok_and(|v| v["result"]["value"] == "visible")
}
