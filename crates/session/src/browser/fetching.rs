// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Run one request in the page and give the answer back.

use super::*;

/// The page did not answer at all: even its own abort in the fetch did not come.
/// Only the devtools timeout of Runtime.evaluate, not a server text with "timed out".
pub fn is_hang(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|c| c.to_string() == "Runtime.evaluate timed out")
}

/// a request slower than this says in the log where the time went
const SLOW_FETCH: Duration = Duration::from_secs(1);

const NO_GRAPH_TOKEN: &str = "no graph token in this session, outlook did not finish loading the parts that use graph";

/// The server said 401 to this token. A no of graph (the photo of a sender) says nothing
/// about the mail: a personal account has one token for both, so every photo took the one of
/// the mail away and the next mail waited up to 90 seconds for a new one.
fn forget_refused(tokens: &TokenCache, host: &str, bearer: &Secret, graph: bool) {
    if !graph {
        tokens.forget(host, bearer);
    }
}

/// The app takes this answer. If not, outlook loads again for a new token and the request
/// goes once more. A photo of a sender is not worth that, the initials show and the next
/// request that matters asks for the token.
fn is_final(status: u16, attempt: u32, req: &FetchRequest) -> bool {
    status != 401 || attempt > 0 || req.chunk.is_some() || crate::page::is_graph_photo(&req.path)
}

/// What a presence lookup without region does after its wait for the page.
#[derive(Debug, PartialEq)]
enum AfterWait {
    /// the region came in while it waited: once more, to that host
    OtherHost,
    /// ask the config. Without a fresh token with the one it had, that is good for some
    /// seconds more, and when not the config only says no
    AskRegion,
    Stop,
}

fn after_wait(on_outlook: bool, region_known: bool, can_ask: bool) -> AfterWait {
    match (on_outlook, region_known, can_ask) {
        // the second try wakes the tab and looks up host and token itself
        (true, true, _) => AfterWait::OtherHost,
        (true, false, true) => AfterWait::AskRegion,
        _ => AfterWait::Stop,
    }
}

pub(super) fn spawn_fetch(page: &PageCtx, tokens: TokenCache, url_rx: watch::Receiver<String>, cmd: Command) {
    let (cdp, session, parker) = (page.cdp.clone(), page.session.clone(), page.parker.clone());
    let loki_host = page.loki.clone();
    let asked = Instant::now();
    spawn_here(async move {
        // the tab may not navigate while this runs. With a fresh token of the cache
        // it goes in the parked tab too, only without one outlook must wake (below)
        let _light = parker.hold_light();
        let mut woke: Option<crate::park::Hold> = None;
        let result = async {
            // a piece of an upload goes to a whole url and without the token: any
            // api token of the page is fine to pass the wait below
            // the owa routes of outlook.live.com take the same ticket as its api
            let scope = if cmd.req.chunk.is_some() || crate::page::owa_action(&cmd.req.path).is_some() {
                "api".to_owned()
            } else {
                scope_of(&cmd.req.path)
            };
            let page_host = || {
                Url::parse(&url_rx.borrow())
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                    .filter(|h| is_outlook_host(h))
            };
            let graph = crate::page::graph_path(&cmd.req.path).is_some();
            // a broken presence query still only gets a loki token, fetch_in_page refuses it
            let loki = cmd.req.path.starts_with(crate::page::LOKI);
            let ready = || {
                let host = page_host()?;
                // graph: a token of the graph host, the request goes from the page there.
                // loki the same: only a token harvested from a loki host, never another
                let (bearer, loki_target) = if graph {
                    (tokens.get_any_fresh(&crate::page::graph_host(&host), unix_now())?, None)
                } else if loki {
                    let target = loki_host.for_page(&host)?;
                    let bearer = crate::page::loki_token_hosts(&target)
                        .iter()
                        .find_map(|h| tokens.get_any_fresh(h, unix_now()))?;
                    (bearer, Some(target))
                } else {
                    (tokens.get_fresh(&host, &scope, unix_now())?, None)
                };
                Some((host, bearer, loki_target))
            };
            // a 401: the token is over. Once more with a new one, the page gets it
            if graph && ready().is_none() && page_host().is_some() && parker.graph_missed_within(GRAPH_MISSED_FOR) {
                bail!(NO_GRAPH_TOKEN);
            }
            for attempt in 0..2u32 {
                // no fresh token, or it was refused (401): the outlook app must run for
                // a new one. That keeps it awake for the quiet period after
                // Behind the defender proxy the parked page (olkerror.html) can not
                // fetch: every request there hung till Runtime.evaluate timed out, and
                // drafts, archive and people search all failed. There it wakes always
                // the same when a request in this parked tab hung before (a gateway browser)
                let parked_behind_proxy = || {
                    page_kind(&url_rx.borrow()) == crate::park::PageKind::Parked
                        && (parker.parked_fetch_broken()
                            || page_host().is_some_and(|h| behind_cloud_app_proxy(&h).is_some()))
                };
                if woke.is_none() && (attempt > 0 || ready().is_none() || parked_behind_proxy()) {
                    woke = Some(parker.hold());
                    parker.ensure_awake(&cdp, &session, &url_rx).await;
                }
                // at start the page is still loading: wait for it instead of failing.
                // Only stale tokens there: the page loads again and makes new ones
                let start = Instant::now();
                let (in_page, (host, bearer, loki_target)) = loop {
                    if ready().is_some() {
                        // it can wait here for an other page, so look again after it
                        let in_page = parker.in_page().await;
                        if woke.is_none() && parked_behind_proxy() {
                            // the tab just parked on a page where this can not run
                            drop(in_page);
                            woke = Some(parker.hold());
                            parker.ensure_awake(&cdp, &session, &url_rx).await;
                            continue;
                        }
                        if let Some(found) = ready() {
                            break (in_page, found);
                        }
                    }
                    // presence waits for nothing: the page did not ask loki yet
                    if loki && page_host().is_some() {
                        bail!("presence not available yet");
                    }
                    // graph: the token only comes when the page itself calls graph, and that
                    // is only while outlook loads. The one of the start is over after an
                    // hour, then outlook must load again for a new one (wake or reload)
                    if graph && page_host().is_some() {
                        if !parker.loaded_within(GRAPH_AFTER_LOAD)
                            && parker.graph_renew_due(GRAPH_RENEW_EVERY)
                        {
                            renew_tokens(&cdp, &session, &parker, &url_rx).await;
                        }
                        // not 90 seconds: behind the defender proxy it comes sometimes never
                        if start.elapsed() > GRAPH_WAIT
                            && !parker.loaded_within(GRAPH_AFTER_LOAD)
                            && !parker.page_leaves()
                        {
                            parker.graph_missed();
                            bail!(NO_GRAPH_TOKEN);
                        }
                    }
                    // after a 401 also with no token left at all, nobody else asks for one
                    if !graph
                        && !loki
                        && page_host().is_some_and(|h| attempt > 0 || tokens.get_or_sibling(&h, &scope).is_some())
                    {
                        renew_tokens(&cdp, &session, &parker, &url_rx).await;
                    }
                    if start.elapsed() > READY_WAIT {
                        bail!(
                            "outlook did not finish loading in the session, no token for /{scope}"
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(400)).await;
                };
                cmd.personal.store(
                    crate::filter::is_personal_host(&host),
                    std::sync::atomic::Ordering::Relaxed,
                );
                parker.thaw_if_due(&cdp, &session).await;
                // waited to long for the page and the asker gave up: not anymore then, a
                // send that failed for the user must not go out later on its own
                if cmd.reply.is_closed() {
                    bail!("nobody waits for this request anymore");
                }
                let (ready_in, sent) = (asked.elapsed(), Instant::now());
                let answer = fetch_in_page(
                    &cdp,
                    &session,
                    &cmd.req,
                    bearer.expose(),
                    &host,
                    loki_target.as_deref(),
                )
                .await;
                // before the reload of a hung page: that one can wake the tab and would
                // wait for this request itself
                drop(in_page);
                let resp = match answer {
                    Ok(r) => r,
                    Err(e) => {
                        if is_hang(&e) {
                            parker.reload_hung(&cdp, &session, &url_rx, RENEW_EVERY, sent).await;
                        }
                        return Err(e);
                    }
                };
                if asked.elapsed() > SLOW_FETCH {
                    tracing::debug!(
                        "slow request: outlook ready after {} ms, answer after {} ms",
                        ready_in.as_millis(),
                        sent.elapsed().as_millis()
                    );
                }
                // presence on the host without region is refused: ask the config there
                // which region this tenant has, keep it, and once more to that host
                if let Some(target) = &loki_target
                    && attempt == 0
                    && resp.status == 403
                    && resp.body.contains(crate::page::LOKI_NEEDS_REGION)
                    && !crate::page::is_regional_loki(target)
                {
                    let conf = FetchRequest::get(crate::page::LOKI_CONFIG);
                    let got = {
                        let _in_page = parker.in_page().await;
                        // that can take a minute, so look again at all of it
                        let now_on = page_host();
                        let region_known = now_on
                            .as_deref()
                            .and_then(|h| loki_host.for_page(h))
                            .is_some_and(|h| crate::page::is_regional_loki(&h));
                        let can_run = woke.is_some() || !parked_behind_proxy();
                        let same_page = now_on.as_deref() == Some(host.as_str());
                        match after_wait(now_on.is_some(), region_known, same_page && can_run) {
                            AfterWait::OtherHost => continue,
                            AfterWait::AskRegion => {
                                // only one that goes with this same host
                                let fresh = ready().filter(|(_, _, t)| t.as_ref() == Some(target)).map(|(_, b, _)| b);
                                let token = fresh.as_ref().unwrap_or(&bearer);
                                fetch_in_page(&cdp, &session, &conf, token.expose(), &host, Some(target)).await
                            }
                            AfterWait::Stop => Err(anyhow::anyhow!("not asked, the page is gone")),
                        }
                    };
                    match got.map(|c| crate::page::regional_loki_in(&c.body, &host)) {
                        Ok(Some(regional)) if loki_host.learn(&regional) => {
                            tracing::info!("loki host for presence, from the config: {regional}");
                            continue;
                        }
                        Ok(Some(_)) => continue,
                        Ok(None) => tracing::info!("loki config named no regional host"),
                        Err(e) => tracing::info!("loki config: {e:#}"),
                    }
                }
                // a loki token that is over: away with it, no reload of the page for it
                if let Some(target) = &loki_target {
                    if resp.status == 401 {
                        for h in crate::page::loki_token_hosts(target) {
                            tokens.forget(&h, &bearer);
                        }
                    }
                    return Ok(resp);
                }
                if is_final(resp.status, attempt, &cmd.req) {
                    return Ok(resp);
                }
                tracing::info!("http 401 on /{scope}: the token is over, a new one is asked");
                forget_refused(&tokens, &host, &bearer, graph);
                renew_tokens(&cdp, &session, &parker, &url_rx).await;
            }
            bail!("no working token for /{scope}")
        }
        .await;
        let _ = cmd.reply.send(result);
    });
}

/// tokio::spawn in the span of the session, so its lines say which account they are.
pub(super) fn spawn_here<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(future.in_current_span())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_photo_does_not_load_outlook_again() {
        let get = |path: &str| FetchRequest::get(path);
        let photo = get("https://graph.microsoft.com/v1.0/users/a%40b.be/photos/96x96/$value");
        assert!(is_final(401, 0, &photo));
        // the rest gets a new token and one more try
        for path in ["https://graph.microsoft.com/v1.0/me/todo/lists", "/api/beta/me/messages/x"] {
            assert!(!is_final(401, 0, &get(path)), "{path}");
            assert!(is_final(401, 1, &get(path)), "{path}");
            assert!(is_final(200, 0, &get(path)), "{path}");
        }
    }

    #[test]
    fn after_the_wait_the_known_region_goes_first() {
        // on outlook, region known, can ask
        for (now, want) in [
            ((true, true, true), AfterWait::OtherHost),
            // parked or on an other host: the second try looks it all up again
            ((true, true, false), AfterWait::OtherHost),
            ((true, false, true), AfterWait::AskRegion),
            ((true, false, false), AfterWait::Stop),
            ((false, true, false), AfterWait::Stop),
            ((false, false, false), AfterWait::Stop),
        ] {
            assert_eq!(after_wait(now.0, now.1, now.2), want, "{now:?}");
        }
    }

    /// One presence lookup against a browser that wants a region. `meanwhile` runs before the
    /// first no is given back. Gives the status and what the page was asked, with which token.
    async fn presence_lookup(
        page_url: &str,
        meanwhile: impl Fn(&TokenCache, &LokiHost, &watch::Sender<String>) + Send + 'static,
    ) -> (Option<u16>, Vec<String>) {
        use std::io::{BufRead as _, Write as _};
        let (ours, mut to_app) = std::io::pipe().unwrap();
        let (from_app, theirs) = std::io::pipe().unwrap();
        let (cdp, _events) = Cdp::over_pipe(ours, theirs);
        let (tokens, loki) = (TokenCache::default(), LokiHost::default());
        let host = Url::parse(page_url).unwrap().host_str().unwrap().to_owned();
        let base = crate::page::loki_base_host(&host);
        tokens.put(&base, "api", Secret::new("token-one".into()));
        let (url_tx, url_rx) = watch::channel(page_url.to_owned());
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (log, now_tokens, now_loki) = (asked.clone(), tokens.clone(), loki.clone());
        std::thread::spawn(move || {
            for msg in std::io::BufReader::new(from_app).split(0) {
                let Ok(msg) = msg else { break };
                let msg: Value = serde_json::from_slice(&msg).unwrap();
                let code = msg["params"]["expression"].as_str().unwrap_or_default();
                let config = code.contains("livepersonacard");
                let value = if config || code.contains("/api/v2/presence") {
                    let regional = code.contains("gbr.loki.delve");
                    let token = if code.contains("token-two") { "two" } else { "one" };
                    let what = if config { "config" } else if regional { "region" } else { "base" };
                    log.lock().unwrap().push(format!("{what} {token}"));
                    if config {
                        // outlook has a new token by the time of the second try
                        now_tokens.put(&base, "api", Secret::new("token-two".into()));
                        json!({ "status": 200, "body": "https://gbr.loki.delve.office.com/" })
                    } else if regional {
                        json!({ "status": 200, "body": "{}" })
                    } else {
                        meanwhile(&now_tokens, &now_loki, &url_tx);
                        json!({ "status": 403, "body": crate::page::LOKI_NEEDS_REGION })
                    }
                } else {
                    json!("complete")
                };
                let answer = json!({ "id": msg["id"], "result": { "result": { "value": value } } });
                if to_app.write_all((answer.to_string() + "\0").as_bytes()).is_err() {
                    break;
                }
            }
        });
        let page = PageCtx {
            cdp,
            session: "s".into(),
            account_hint: None,
            own_window: false,
            parker: Parker::new(page_url),
            loki,
        };
        let (reply, answer) = oneshot::channel();
        let req = FetchRequest::get(format!("{}smtp=a%40b.be", crate::page::LOKI));
        spawn_fetch(&page, tokens, url_rx, Command { req, reply, personal: Default::default() });
        let status = tokio::time::timeout(Duration::from_secs(20), answer).await.unwrap().unwrap();
        let asked = asked.lock().unwrap().clone();
        (status.ok().map(|r| r.status), asked)
    }

    #[tokio::test]
    async fn presence_finds_its_region_whatever_changes_while_it_waits() {
        const MAIL: &str = "https://outlook.office.com/mail/";
        let new_token = || Secret::new("token-two".into());
        // nothing changed
        let got = presence_lookup(MAIL, |_, _, _| {}).await;
        assert_eq!(got, (Some(200), vec!["base one".into(), "config one".into(), "region two".into()]));
        // the token is almost over and no new one yet: the old one still asks the region
        let got = presence_lookup(MAIL, |t, _, _| t.clear()).await;
        assert_eq!(got, (Some(200), vec!["base one".into(), "config one".into(), "region two".into()]));
        // a new token came in: that one
        let got = presence_lookup(MAIL, move |t, _, _| {
            t.put("loki.delve.office.com", "api", new_token());
        })
        .await;
        assert_eq!(got, (Some(200), vec!["base one".into(), "config two".into(), "region two".into()]));
        // an other request found the region: no config anymore
        let got = presence_lookup(MAIL, |_, l, _| {
            l.learn("gbr.loki.delve.office.com");
        })
        .await;
        assert_eq!(got, (Some(200), vec!["base one".into(), "region one".into()]));
        // the tab went to the sign-in: nothing is sent from there
        let got = presence_lookup(MAIL, |_, _, url| {
            let _ = url.send("https://login.microsoftonline.com/".into());
        })
        .await;
        assert_eq!(got, (Some(403), vec!["base one".into()]));
        // to an other host of outlook: the token of the old one does not go there
        let got = presence_lookup(MAIL, |_, _, url| {
            let _ = url.send("https://outlook.cloud.microsoft/mail/".into());
        })
        .await;
        assert_eq!(got, (Some(403), vec!["base one".into()]));
        // parked behind the defender proxy, where every request hangs
        let got = presence_lookup("https://outlook.office.com.mcas.ms/mail/", |_, _, url| {
            let _ = url.send("https://outlook.office.com.mcas.ms/mail/olkerror.html".into());
        })
        .await;
        assert_eq!(got, (Some(403), vec!["base one".into()]));
    }

    #[test]
    fn a_no_of_graph_keeps_the_token_of_the_mail() {
        let (mail, graph) = ("outlook.live.com", "graph.microsoft.com");
        let tokens = TokenCache::default();
        let same = Secret::new("one-ticket-for-both".into());
        tokens.put(mail, "api", same.clone());
        tokens.put(graph, "v1.0", same.clone());
        forget_refused(&tokens, mail, &same, true);
        assert!(tokens.get(mail, "api").is_some(), "a photo that was refused took the mail token");
        // a no to the mail itself is a no
        forget_refused(&tokens, mail, &same, false);
        assert!(tokens.get(mail, "api").is_none());
    }
}
