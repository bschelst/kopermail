// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Watch the outlook page until it is gone, answers the commands meanwhile.

use super::*;

pub(super) async fn watch_page(
    url_rx: &mut watch::Receiver<String>,
    headless: bool,
    // the window is only there for a sign-in: report when it is done
    sign_in_window: bool,
    tokens: &TokenCache,
    events: &UnboundedSender<SessionEvent>,
    commands: &mut mpsc::Receiver<Command>,
    page: &PageCtx,
) -> Result<Watch> {
    let mut login_since: Option<Instant> = None;
    let mut hidden_login_since: Option<Instant> = None;
    let mut person_since: Option<Instant> = None;
    // outlook is open but gives no token (a page of microsoft that is no sign-in page:
    // a question, an error): after a while that needs a window too
    let mut outlook_quiet_since: Option<Instant> = None;
    let mut outlook_ever_token = false;
    let mut last_step = "";
    // the cache key cookie gets its expiry once per browser, as soon as outlook works
    let mut key_kept = false;
    let mut key_tries = 0u32;
    let mut ready_polls = 0u32;
    let mut to_minimize = false;
    let opened = Instant::now();
    // the app knows that the window waits for the user
    let mut told = false;
    let mut commands_open = true;
    // the address went on the sign-in page once, never again (the user may change it)
    let mut hinted = false;
    let beat = Beat::new();
    let _dog = beat.watch();
    loop {
        beat.tick();
        tokio::select! {
            changed = url_rx.changed() => {
                // the pump ended, so the browser is gone
                if changed.is_err() {
                    return Ok(if events.is_closed() { Watch::Closed } else { Watch::Died });
                }
            }
            cmd = commands.recv(), if commands_open => match cmd {
                Some(cmd) => spawn_fetch(page, tokens.clone(), url_rx.clone(), cmd),
                None => commands_open = false,
            },
            _ = tokio::time::sleep(POLL) => {}
        }
        if events.is_closed() {
            return Ok(Watch::Closed);
        }
        let on_login = on_login_page(&url_rx.borrow_and_update());
        // the cache key cookie comes only once outlook itself loaded (outlook.com: after
        // the side services had tokens already), so ask again until it is really there.
        // Hidden too, else an account that never had a window keeps losing its sign-in
        if !on_login && !key_kept && key_tries < KEY_TRIES && outlook_has_token(tokens) {
            key_tries += 1;
            key_kept = keep_msal_cache_key(&page.cdp, &page.session).await;
        }
        if headless {
            if !on_login {
                hidden_login_since = None;
                person_since = None;
                // the cache keeps the tokens of the run before (the sign-in window), so a
                // token alone said nothing: the hidden restart stood on the access page of
                // the cloud app proxy for ever, without a window. Outlook must be the page too
                outlook_ever_token |= outlook_has_token(tokens)
                    && is_outlook_host(&host_of(&url_rx.borrow()));
                // also on other pages: a signed out outlook.com goes to the start page
                // of www.microsoft.com, no login page and no outlook, and before this
                // the account stayed on "Starting" for ever
                if outlook_ever_token {
                    outlook_quiet_since = None;
                    maybe_park(page, url_rx, outlook_has_token(tokens));
                    continue;
                }
                let quiet = *outlook_quiet_since.get_or_insert_with(Instant::now);
                if quiet.elapsed() > OUTLOOK_QUIET_GRACE {
                    tracing::info!(
                        "no outlook token in {} s (page on {}), a window is needed",
                        OUTLOOK_QUIET_GRACE.as_secs(),
                        host_of(&url_rx.borrow())
                    );
                    return Ok(Watch::NeedsWindow);
                }
                continue;
            }
            let since = *hidden_login_since.get_or_insert_with(Instant::now);
            // the pages that only want a click for the account that is signed in already
            let step = login_step(page, page.account_hint.as_deref()).await;
            if step != last_step {
                tracing::info!("hidden browser on the sign-in page: {step}");
                last_step = step;
            }
            if needs_person(step, &url_rx.borrow()) {
                person_since.get_or_insert_with(Instant::now);
            } else {
                person_since = None;
            }
            if since.elapsed() > HIDDEN_LOGIN_GRACE
                || person_since.is_some_and(|t| t.elapsed() > PERSON_GRACE)
            {
                tracing::info!("hidden sign-in did not finish ({step}), a window is needed");
                return Ok(Watch::NeedsWindow);
            }
            continue;
        }
        if !on_login {
            // the window is only for a sign-in: as soon as outlook works in it (a few
            // polls in a row) it goes hidden again. Also when
            // microsoft signed in by itself and no login page was seen in the window.
            // a token of outlook itself, not of a side service (loki.delve came first
            // and the window went away before outlook.live.com had its token)
            // and outlook is the page, a old token of the run before is no proof
            let outlook_ready =
                outlook_has_token(tokens) && is_outlook_host(&host_of(&url_rx.borrow()));
            if sign_in_window && outlook_ready {
                ready_polls += 1;
                if ready_polls >= READY_POLLS {
                    return Ok(Watch::SignedIn);
                }
                continue;
            }
            ready_polls = 0;
            if !told && !page.own_window && !outlook_ready && opened.elapsed() > WINDOW_QUIET {
                told = true;
                tracing::info!(
                    "the window shows no sign-in page and no outlook (page on {})",
                    host_of(&url_rx.borrow())
                );
                let _ = events.send(SessionEvent::State(SessionState::NeedsSignIn));
            }
            // back on outlook after a sign-in: the window stays, get it out of the way. The
            // tokens come a few polls after the page, so it waits for them. It did not wait
            // before and then the window stayed in the middle of the screen
            to_minimize |= login_since
                .take()
                .is_some_and(|t| !page.own_window || t.elapsed() > REAL_SIGN_IN);
            if to_minimize && outlook_ready {
                tracing::info!("the sign-in window stays for this session");
                let minimized = minimize(page).await;
                to_minimize = false;
                // a user that wants the window always knows it already
                if !page.own_window {
                    let _ = events.send(SessionEvent::WindowStays { minimized });
                }
            }
            continue;
        }
        to_minimize = false;
        if !hinted {
            hinted = true;
            let url = url_rx.borrow().clone();
            if let Some(to) =
                crate::sign_in_mark::with_login_hint(&url, page.account_hint.as_deref())
            {
                tracing::info!("sign-in page gets the known address as hint");
                let _ = page
                    .cdp
                    .call("Page.navigate", json!({ "url": to }), Some(&page.session))
                    .await;
            }
        }
        told = true;
        let since = *login_since.get_or_insert_with(|| {
            tokens.clear();
            let _ = events.send(SessionEvent::State(SessionState::NeedsSignIn));
            Instant::now()
        });
        if since.elapsed() > SIGN_IN_TIMEOUT {
            bail!("{SIGN_IN_TIMED_OUT} {} minutes", SIGN_IN_TIMEOUT.as_secs() / 60);
        }
    }
}
