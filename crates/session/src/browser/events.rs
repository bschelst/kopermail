// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The network events of the page: tokens, counts and blocked requests.

use super::*;

#[derive(Default)]
pub(super) struct OtherRequests {
    pub(super) hosts: std::collections::BTreeMap<String, u32>,
    pub(super) since: Option<std::time::Instant>,
}

impl OtherRequests {
    pub(super) fn count(&mut self, host: impl Into<String>) {
        let since = *self.since.get_or_insert_with(std::time::Instant::now);
        if self.hosts.len() < OTHERS_MAX_HOSTS {
            *self.hosts.entry(host.into()).or_insert(0) += 1;
        }
        if since.elapsed() >= OTHERS_EVERY {
            self.flush();
        }
    }

    /// One line: "host x12, other x3", then start counting again.
    pub(super) fn flush(&mut self) {
        if self.hosts.is_empty() {
            return;
        }
        let list: Vec<String> = self
            .hosts
            .iter()
            .map(|(h, n)| format!("{h} x{n}"))
            .collect();
        tracing::debug!(
            "other requests in the last {} s: {}",
            OTHERS_EVERY.as_secs(),
            list.join(", ")
        );
        self.hosts.clear();
        self.since = None;
    }
}

/// A personal account is known before Ready goes out. What waits for Ready (drafts, outbox)
/// goes to the server right away, and took the route of a work account: http 403.
/// Only sets it: a token for a other host says nothing, the first request looks at the page
fn note_personal(personal: &std::sync::atomic::AtomicBool, token_host: &str, page: &str) {
    if crate::filter::is_personal_host(token_host) || crate::filter::is_personal_host(&host_of(page)) {
        personal.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn pump_events(
    cdp: Cdp,
    mut rx: UnboundedReceiver<CdpEvent>,
    main_target: String,
    tokens: TokenCache,
    events: UnboundedSender<SessionEvent>,
    url_tx: watch::Sender<String>,
    loki: LokiHost,
    personal: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    // the page loads its scripts and styles in bursts: counted per host and logged as
    // one line every few seconds, not a line per request
    let mut others = OtherRequests::default();
    // hosts that got a bearer token we do not use, logged once each
    let mut token_hosts: std::collections::HashSet<String> = std::collections::HashSet::new();
    // per outlook host the kind of Authorization it gets, logged once each
    let mut schemes: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Ready was sent in this session already
    let mut announced = false;
    let live = std::sync::Arc::new(std::sync::Mutex::new(super::live_watch::LiveWatch::default()));
    while let Some(ev) = rx.recv().await {
        tracing::trace!(session = ?ev.session_id, "cdp event {}", ev.method);
        watch_live(&cdp, &live, &ev);
        match ev.method.as_str() {
            "Network.requestWillBeSent" => {
                note_unused_token_host(&ev.params["request"], &mut token_hosts);
                note_auth_scheme(&ev.params["request"], &mut schemes);
                note_loki_host(&ev.params["request"], &loki);
                if let Some((ep, scope, token)) = observe_request(&ev.params["request"]) {
                    // put is only true for a host the cache did not know. The cache lives
                    // longer than this session (a restart of the account keeps it), so
                    // the first token of this session counts too, else it stayed on
                    // Starting for ever
                    if let Some(token) = token
                        && (tokens.put(&ep.host, &scope, Secret::new(token)) || !announced)
                    {
                        announced = true;
                        tracing::info!("token captured for {}", ep.host);
                        note_personal(&personal, &ep.host, &url_tx.borrow());
                        let hosts = tokens.hosts();
                        let _ = events.send(SessionEvent::State(SessionState::Ready { hosts }));
                    }
                    if events.send(SessionEvent::Endpoint(ep)).is_err() {
                        break;
                    }
                } else if let Some(url) = ev.params["request"]["url"].as_str() {
                    // host only, a path can hold mail data
                    others.count(host_of(url));
                }
            }
            "Page.frameNavigated" => {
                let frame = &ev.params["frame"];
                // top frame only, iframes have a parentId
                if frame.get("parentId").is_none()
                    && let Some(url) = frame["url"].as_str()
                {
                    tracing::info!("page is on {}", host_of(url));
                    url_tx.send_replace(url.to_owned());
                }
            }
            "Target.targetCreated" => {
                let info = &ev.params["targetInfo"];
                let kind = info["type"].as_str().unwrap_or("?");
                tracing::debug!("new {kind} target");
                // shared and service workers are no children of the page: its auto attach
                // never reaches them, and outlook can do its mail calls from one
                if matches!(kind, "page" | "shared_worker" | "service_worker")
                    && let Some(id) = info["targetId"].as_str()
                    && id != main_target
                {
                    let (cdp, id) = (cdp.clone(), id.to_owned());
                    spawn_here(async move {
                        if let Err(e) = attach_extra(&cdp, &id).await {
                            tracing::debug!("extra page: {e:#}");
                        }
                    });
                }
            }
            "Target.attachedToTarget" => {
                let kind = ev.params["targetInfo"]["type"].as_str().unwrap_or("?");
                tracing::debug!("attached to {kind} target");
                if let Some(session) = ev.params["sessionId"].as_str() {
                    let (cdp, session) = (cdp.clone(), session.to_owned());
                    spawn_here(async move {
                        // some targets have no network domain, that is fine
                        if let Err(e) = enable_network(&cdp, &session).await {
                            tracing::debug!("child target: {e:#}");
                        }
                    });
                }
            }
            _ => {}
        }
    }
}

/// The live channel of outlook, only looking: see `live_watch`.
fn watch_live(cdp: &Cdp, live: &std::sync::Arc<std::sync::Mutex<super::live_watch::LiveWatch>>, ev: &CdpEvent) {
    let tell = |line: Option<String>| {
        if let Some(line) = line {
            tracing::info!("live channel of outlook: {line}");
        }
    };
    let (line, read) = {
        let mut live = live.lock().unwrap_or_else(|e| e.into_inner());
        (live.see(&ev.method, &ev.params), live.stream_to_read(&ev.method, &ev.params))
    };
    tell(line);
    let Some(id) = read else { return };
    let (cdp, live, session) = (cdp.clone(), live.clone(), ev.session_id.clone());
    spawn_here(async move {
        let ask = json!({ "requestId": &id });
        match cdp.call("Network.streamResourceContent", ask, session.as_deref()).await {
            Ok(got) => {
                let before = got["bufferedData"].as_str().unwrap_or_default();
                tell(live.lock().unwrap_or_else(|e| e.into_inner()).text(&id, before));
            }
            // a older browser does not know it, then only the size is told
            Err(e) => tracing::debug!("live channel of outlook: no text of it: {e:#}"),
        }
    });
}

/// Which kind of Authorization an outlook host gets (Bearer, MSAuth1.0 or none), once
/// per host and kind: says why a session gets no token. Never the token itself.
fn note_auth_scheme(req: &Value, seen: &mut std::collections::HashSet<String>) {
    const MAX_NOTED: usize = 40;
    let Some(host) = req["url"]
        .as_str()
        .and_then(|u| Url::parse(u).ok())
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    else {
        return;
    };
    if !is_outlook_host(&host) || seen.len() >= MAX_NOTED {
        return;
    }
    let scheme = crate::filter::auth_scheme(&req["headers"]).unwrap_or_else(|| "none".into());
    if seen.insert(format!("{host} {scheme}")) {
        tracing::info!("outlook request to {host}: authorization {scheme}");
    }
}

/// A request with a bearer token to a host we do not take tokens from: the host goes to
/// the log once (never the token), so a mail api that moved shows up there.
fn note_unused_token_host(req: &Value, seen: &mut std::collections::HashSet<String>) {
    const MAX_NOTED: usize = 40;
    let Some(url) = req["url"].as_str().and_then(|u| Url::parse(u).ok()) else {
        return;
    };
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return;
    };
    if is_outlook_host(&host) || seen.len() >= MAX_NOTED || seen.contains(&host) {
        return;
    }
    if bearer_from_headers(&req["headers"]).is_some() {
        tracing::info!("bearer token seen for {host}, not one we use");
        seen.insert(host);
    }
}

/// The regional loki host the page asks presence at, kept for our own presence
/// requests. Only a host that passes the strict check is kept, the host is logged.
fn note_loki_host(req: &Value, loki: &LokiHost) {
    let Some(url) = req["url"].as_str().and_then(|u| Url::parse(u).ok()) else {
        return;
    };
    if url.scheme() != "https" {
        return;
    }
    if let Some(host) = url.host_str().map(str::to_ascii_lowercase)
        && loki.learn(&host)
    {
        tracing::info!("loki host for presence: {host}");
    }
}

/// Endpoint without secrets, its api scope, plus the bearer token when the request carries one.
pub(super) fn observe_request(req: &Value) -> Option<(ObservedEndpoint, String, Option<String>)> {
    let url = Url::parse(req["url"].as_str()?).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if url.scheme() != "https" || !is_outlook_host(&host) {
        return None;
    }
    let token = bearer_from_headers(&req["headers"]);
    let method = req["method"].as_str().unwrap_or("GET").to_owned();
    let scope = scope_of(url.path());
    let path = redact_path(url.path());
    Some((ObservedEndpoint { method, host, path }, scope, token))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    use super::note_personal;

    #[test]
    fn a_personal_account_is_known_at_ready() {
        let by_token = AtomicBool::new(false);
        note_personal(&by_token, "outlook.live.com", "");
        assert!(by_token.load(Relaxed));
        let by_page = AtomicBool::new(false);
        note_personal(&by_page, "outlook.office.com", "https://outlook.live.com/mail/0/");
        assert!(by_page.load(Relaxed));
        // a token for an other host later does not make it a work account
        note_personal(&by_page, "outlook.office.com", "");
        assert!(by_page.load(Relaxed));
        let work = AtomicBool::new(false);
        note_personal(&work, "outlook.office.com", "https://outlook.cloud.microsoft/mail/?x=outlook.live.com");
        assert!(!work.load(Relaxed));
    }
}
