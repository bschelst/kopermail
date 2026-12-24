// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Draw the next mails ahead, so they open at once.

use super::*;

/// the window draws itself first. With 6 seconds the first mail was clicked before it and
/// waited for the browser
const WARM_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// Which render browsers to have ready, offline (false) first. With pictures from the
/// internet on, almost every mail is drawn again in the online one, and its cold start
/// was 2 to 3 s on the first click. Off, it only starts after Show pictures.
fn warm_kinds(remote_pictures: bool) -> Vec<bool> {
    if remote_pictures { vec![false, true] } else { vec![false] }
}

impl Shell {
    /// The engine setting to the drawing side. A switch empties the drawn mails, so the
    /// next look shows the other engine.
    pub(crate) fn sync_drawing_engine(&mut self) {
        use std::sync::atomic::Ordering;
        let on = self.settings.mail.new_drawing;
        if NEW_DRAWING.swap(on, Ordering::Relaxed) != on {
            self.mail_view.cache.clear();
            self.mail_view.drawn = None;
            self.mail_view.key = None;
        }
    }

    /// After the window is up: old render profiles of dead copies away, and the idle
    /// check that closes an unused browser. The browser itself starts a bit later, see
    /// warm_renderer_soon.
    pub(crate) fn start_renderer_upkeep(&mut self) {
        let weak = Arc::downgrade(&self.renderer);
        self.rt.spawn(async move {
            // let the window draw its first frames first
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            crate::mem_log::log_memory("start");
            let swept = tokio::task::spawn_blocking(session::sweep_render_profiles).await;
            tracing::debug!("render profile sweep: {swept:?}");
            loop {
                tokio::time::sleep(IDLE_CHECK).await;
                let Some(cell) = weak.upgrade() else {
                    return;
                };
                let _ = tokio::task::spawn_blocking(move || cell.close_idle()).await;
            }
        });
    }

    /// A mail is being opened: start the render browser now, beside the fetch of the
    /// mail, so the drawing does not wait for the start too.
    pub(crate) fn warm_renderer(&mut self) {
        // right away, drawing ahead (started just before) checks it
        self.renderer.touch();
        if self.settings.mail.new_drawing {
            return;
        }
        let cell = self.renderer.clone();
        let browser = self.settings.general.browser.clone();
        // the online one too: after 10 min without a mail both were closed, and a mail
        // with pictures waited for its cold start after the text was drawn
        let kinds = warm_kinds(self.settings.mail.load_remote_images);
        self.rt.spawn(async move {
            for online in kinds {
                if let Err(e) = cell.get(browser.as_deref(), online, true).await {
                    tracing::debug!("render browser not started early: {e:#}");
                }
            }
        });
    }

    /// The window is in front, so a mail is opened soon: have the browser ready. Not in the
    /// first seconds of the app, the window needs the processor then. Also when the app is
    /// locked: the browser is empty, and the first click comes right after the pin.
    pub(crate) fn warm_renderer_soon(&mut self) {
        if self.demo || self.settings.mail.new_drawing {
            return;
        }
        let cell = self.renderer.clone();
        let browser = self.settings.general.browser.clone();
        let wait = WARM_AFTER.saturating_sub(self.created.elapsed());
        let kinds = warm_kinds(self.settings.mail.load_remote_images);
        self.rt.spawn(async move {
            tokio::time::sleep(wait).await;
            // one after the other, two browser starts at once slowed the laptop down
            for online in kinds {
                if let Err(e) = cell.get(browser.as_deref(), online, true).await {
                    tracing::debug!("render browser not started early: {e:#}");
                }
            }
        });
    }

    /// Draw the newest mails of the list before they are clicked, one by one in the
    /// background. A click on one of them shows it at once then.
    pub(crate) fn predraw_recent(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .visible_messages()
            .iter()
            .take(PREDRAW)
            .map(|m| m.id.clone())
            .collect();
        self.predraw(ids, false, cx);
    }

    /// A mail was opened: the next ones in the list (and the one above) get drawn first,
    /// that is where a reader goes with the arrow keys.
    pub(crate) fn predraw_around(&mut self, id: &str, cx: &mut Context<Self>) {
        let list = self.visible_messages();
        let Some(at) = list.iter().position(|m| m.id == id) else {
            return;
        };
        let ids: Vec<String> = list
            .iter()
            .skip(at + 1)
            .take(AHEAD)
            .chain(at.checked_sub(1).and_then(|i| list.get(i)))
            .map(|m| m.id.clone())
            .collect();
        self.predraw(ids, true, cx);
    }

    /// The width a click would draw at: the pane less what it takes off. Before the pane
    /// was measured the last width of a mail.
    fn predraw_width(&self) -> u32 {
        let pane = self.reader_pane_w.get();
        if pane > 0. {
            width_for(pane - self.reader_inset.get())
        } else {
            width_for(self.reader_width.get())
        }
    }

    fn body_cached(&self, id: &str) -> bool {
        self.store
            .lock()
            .ok()
            .and_then(|s| s.body(id).ok().flatten())
            .is_some()
    }

    fn is_drawn(&self, id: &str, allow: bool, width: u32) -> bool {
        self.mail_view.cache.iter().any(|d| {
            d.key.0 == id && d.key.1 == allow && d.asked.abs_diff(width) <= WIDTH_SLACK
        })
    }

    /// Put mails in the queue (`first`: before what waits) and start the worker when it
    /// does not run. One mail at a time, its text over the bulk lane of the session so a
    /// click on another mail does not wait behind it.
    fn predraw(&mut self, ids: Vec<String>, first: bool, cx: &mut Context<Self>) {
        self.sync_drawing_engine();
        if self.demo || self.mail_view.text_only {
            return;
        }
        let q = &mut self.mail_view.predraw_queue;
        q.retain(|i| !ids.contains(i));
        if first {
            for id in ids.into_iter().rev() {
                q.push_front(id);
            }
        } else {
            q.extend(ids);
        }
        // never more than the cache keeps, the rest would push out what was drawn
        q.truncate(CACHE / 2);
        if self.mail_view.predrawing || q.is_empty() {
            return;
        }
        self.mail_view.predrawing = true;
        cx.spawn(async move |this, cx| {
            // at start the pane is not measured yet: wait for the first paint (3 s at the
            // most, a hidden reading pane never gets measured)
            for _ in 0..10 {
                let measured = this
                    .update(cx, |s, _| s.reader_pane_w.get() > 0.)
                    .unwrap_or(true);
                if measured {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
            }
            loop {
                // the next mail and what the work needs, fresh each time (the width or
                // the session may have changed in between)
                let next = this.update(cx, |s, _| {
                    // the browser engine: only while the user reads mail, no browser
                    // start for drawing ahead alone
                    if !s.settings.mail.new_drawing && !s.renderer.recently_used() {
                        s.mail_view.predraw_queue.clear();
                        return None;
                    }
                    let width = s.predraw_width();
                    while let Some(id) = s.mail_view.predraw_queue.pop_front() {
                        // the same rule as the reader: drawing ahead in junk fetched the
                        // remote pictures of spam, so its tracking pixels saw you
                        let allow = (s.settings.mail.load_remote_images && !s.maybe_junk(&id))
                            || s.sender_trusted(&id);
                        let fold = s.may_fold(&id) && !s.mail_view.unfolded.contains(&id);
                        if s.is_drawn(&id, allow, width)
                            || s.selected_message.as_deref() == Some(id.as_str())
                        {
                            continue;
                        }
                        // All inboxes: a mail of an other account is not in this mailbox
                        if s.other_owner(&id).is_some() {
                            continue;
                        }
                        // no session yet: only what is in the cache, the rest comes when
                        // the session is there (after the first sync)
                        // also not when only opened mails may be fetched for this account
                        let ahead = s.fetches_ahead(&s.active_id);
                        let h = s.handle.as_ref().filter(|_| ahead).map(|h| h.bulk());
                        if h.is_none() && !s.body_cached(&id) {
                            continue;
                        }
                        return Some((
                            id,
                            allow,
                            width,
                            s.store.clone(),
                            h,
                            s.renderer.clone(),
                            s.settings.general.browser.clone(),
                            s.scale,
                            s.rt.clone(),
                            (s.settings.privacy.block_trackers, s.mail_view.era, fold, s.mail_zoom(), s.mail_view.dark),
                        ));
                    }
                    None
                });
                let Ok(Some((id, allow, width, store, handle, cell, browser, scale, rt, (no_trackers, era, fold, zoom, dark)))) = next
                else {
                    break;
                };
                let job = rt.spawn(async move {
                    let cached = store.lock().ok().and_then(|s| s.body(&id).ok().flatten());
                    let body = match cached {
                        Some(b) => b,
                        None => {
                            let h = handle.as_ref().ok_or_else(|| anyhow::anyhow!("no session"))?;
                            let b = mail::fetch_body(h, &id).await?;
                            if let Ok(mut s) = store.lock() {
                                let _ = s.put_body(&b);
                            }
                            b
                        }
                    };
                    let (shown, _) = tracker_free(body.clone(), no_trackers);
                    let shown = fold.then(|| fold_body(&shown)).flatten().unwrap_or(shown);
                    let page = page_of(&shown, handle.as_ref(), Some(&*store)).await;
                    // it was kept without its pictures, and a click showed that one for good
                    anyhow::ensure!(page.whole, "its pictures can only come when it is opened");
                    let opts = RenderOptions {
                        width,
                        scale,
                        allow_remote: allow,
                        dark,
                        dark_bg: super::dark_bg(),
                    };
                    let mail = draw_zoomed(cell, browser, page.html, opts, zoom, false, false).await?;
                    anyhow::Ok((body.id, mail))
                });
                let mail = match job.await {
                    Ok(Ok(m)) => m,
                    Ok(Err(e)) => {
                        tracing::debug!("drawing ahead skipped a mail: {e:#}");
                        continue;
                    }
                    Err(_) => continue,
                };
                let (id, mail) = mail;
                let alive = this.update(cx, |s, _| {
                    if s.mail_view.era != era {
                        return;
                    }
                    let key = (id, allow);
                    super::keep_in_cache(&mut s.mail_view.cache, Drawn::new(key, mail, width, zoom));
                });
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |s, _| {
                s.mail_view.predrawing = false;
                tracing::info!(
                    "drawing ahead done, {} mails ready (width {})",
                    s.mail_view.cache.len(),
                    s.predraw_width()
                );
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::warm_kinds;

    #[test]
    fn the_online_browser_only_warms_with_pictures_on() {
        assert_eq!(warm_kinds(false), [false]);
        // offline first, that one draws every mail
        assert_eq!(warm_kinds(true), [false, true]);
    }
}
