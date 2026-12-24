// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The pictures of a mail: the ones from the web and from a quote.

use super::*;

/// The mail without its spy pixels when tracker protection is on, and what went out.
/// Every way a mail gets drawn (reader, drawing ahead, print, own window) goes over
/// this, else a pixel loads there after all.
pub(crate) fn tracker_free(
    body: outlook_core::MessageBody,
    on: bool,
) -> (outlook_core::MessageBody, mail::trackers::Blocked) {
    let Some(html) = body.html.as_deref().filter(|_| on) else {
        return (body, mail::trackers::Blocked::default());
    };
    let (clean, blocked) = mail::trackers::strip(html);
    if blocked.count == 0 {
        return (body, blocked);
    }
    (outlook_core::MessageBody { html: Some(clean), ..body }, blocked)
}

/// A mail ready to draw, and if the pictures in its text could be asked.
pub(crate) struct Page {
    pub(crate) html: String,
    /// false: there was no session (or no answer) for the pictures. Such a drawing has a
    /// gap where they are, it may not stay in the cache as if it was the mail
    pub(crate) whole: bool,
}

/// The page of one mail as the renderer gets it: inline pictures from the attachments.
pub(crate) async fn page_of(
    body: &outlook_core::MessageBody,
    handle: Option<&session::SessionHandle>,
    store: Option<&std::sync::Mutex<store::Store>>,
) -> Page {
    let html = body.html.as_deref();
    let mut inline = Vec::new();
    let mut whole = true;
    let has_cid = html.is_some_and(|h| h.to_ascii_lowercase().contains("cid:"));
    // an offline folder has the pictures in the cache, also without a session
    let (kept, kept_all) = store
        .filter(|_| has_cid)
        .and_then(|s| mail::offline::cached_inline(s, &body.id))
        .unwrap_or_default();
    // some are missing there: the server has them all, when there is a session
    if kept_all {
        inline = kept;
    } else if let (true, Some(api)) = (has_cid, handle) {
        // pictures in the text (cid:) come from the attachments of the mail
        let list = match mail::attachments::list(api, &body.id).await {
            Ok(l) => l,
            Err(e) => {
                tracing::debug!("pictures of the mail not listed: {e:#}");
                whole = false;
                Vec::new()
            }
        };
        let (files, all) = mail::attachments::inline_files_checked(api, &body.id, &list).await;
        whole &= all;
        // a reply on this mail takes them from here, no second slow trip
        let owner = store.and_then(|s| s.lock().ok()?.owner());
        if let (false, true, Some(owner)) = (list.is_empty(), all, owner) {
            mail::attachments::remember_pictures(&owner, &body.id, &list, &files);
        }
        inline = with_kept(mail::attachments::data_urls(&files), kept);
    } else if has_cid {
        (inline, whole) = (kept, false);
    }
    Page { html: mail::format::for_render(html, &body.text, &inline), whole }
}

/// The pictures the server gave, and the kept ones it did not give (no line, a timeout):
/// what is there stays in view.
fn with_kept(got: Vec<(String, String)>, kept: Vec<(String, String)>) -> Vec<(String, String)> {
    let more: Vec<_> =
        kept.into_iter().filter(|(cid, _)| !got.iter().any(|(g, _)| g == cid)).collect();
    got.into_iter().chain(more).collect()
}

/// The same way out for an other request of a mail (the one click unsubscribe):
/// public addresses only.
pub(crate) async fn public_proxy() -> anyhow::Result<&'static session::PictureProxy> {
    PICTURE_PROXY.get_or_try_init(session::PictureProxy::start).await
}

/// The mail with its internet pictures put in as data: urls. A picture that fails is
/// left out (it shows as a gap, like a blocked one).
pub(super) async fn with_web_pictures(html: &str) -> anyhow::Result<String> {
    let urls = htmldraw::picture_urls(html);
    if urls.is_empty() {
        return Ok(html.to_owned());
    }
    let proxy = PICTURE_PROXY
        .get_or_try_init(session::PictureProxy::start)
        .await?;
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(proxy.url())?)
        .timeout(PICTURE_WAIT)
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()?;
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(PICTURES_AT_ONCE));
    let mut jobs = tokio::task::JoinSet::new();
    for raw in urls {
        let (client, slots) = (client.clone(), slots.clone());
        jobs.spawn(async move {
            let _slot = slots.acquire().await.ok()?;
            // the address as html writes it has &amp; for &
            let url = raw.replace("&amp;", "&");
            fetch_picture(&client, &url).await.map(|(m, b)| (url, m, b))
        });
    }
    let mut fetched: Vec<Option<(String, String, Vec<u8>)>> = Vec::new();
    while let Some(done) = jobs.join_next().await {
        fetched.push(done.ok().flatten());
    }
    let mut total = 0usize;
    let pictures: Vec<_> = fetched
        .into_iter()
        .flatten()
        .filter(|(_, _, b)| {
            total += b.len();
            total <= PICTURES_MAX_BYTES
        })
        .collect();
    tracing::debug!("new engine: {} pictures fetched", pictures.len());
    Ok(htmldraw::with_pictures(html, &pictures))
}

/// The web pictures of a reply quote, in the order of `urls`, None for one that failed.
/// https only (also after a redirect), through the same checked way out as the reader
/// (public addresses only), each at most `max_one` bytes and all together `max_all`.
pub(crate) async fn fetch_quote_pictures(
    urls: Vec<String>,
    max_one: usize,
    max_all: usize,
) -> Vec<Option<(String, Vec<u8>)>> {
    let https = |u: &str| u.len() > 8 && u.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let none = |n: usize| vec![None; n];
    let proxy = match PICTURE_PROXY.get_or_try_init(session::PictureProxy::start).await {
        Ok(p) => p,
        Err(e) => {
            tracing::info!("quote pictures: no way out: {e:#}");
            return none(urls.len());
        }
    };
    let only_https = reqwest::redirect::Policy::custom(|a| {
        if a.previous().len() >= 3 || a.url().scheme() != "https" {
            a.stop()
        } else {
            a.follow()
        }
    });
    let client = match reqwest::Proxy::all(proxy.url()).and_then(|p| {
        reqwest::Client::builder()
            .proxy(p)
            .timeout(PICTURE_WAIT)
            .redirect(only_https)
            .build()
    }) {
        Ok(c) => c,
        Err(e) => {
            tracing::info!("quote pictures: no client: {e:#}");
            return none(urls.len());
        }
    };
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(PICTURES_AT_ONCE));
    let mut jobs = tokio::task::JoinSet::new();
    for (i, url) in urls.iter().enumerate() {
        if !https(url) {
            continue;
        }
        let (client, slots, url) = (client.clone(), slots.clone(), url.clone());
        jobs.spawn(async move {
            let _slot = slots.acquire().await.ok()?;
            let (mime, bytes) = fetch_picture(&client, &url).await?;
            (bytes.len() <= max_one).then_some((i, mime, bytes))
        });
    }
    let mut out = none(urls.len());
    while let Some(done) = jobs.join_next().await {
        if let Ok(Some((i, mime, bytes))) = done {
            out[i] = Some((mime, bytes));
        }
    }
    // the total in the order of the mail: the first ones stay
    let mut total = 0usize;
    for slot in &mut out {
        let len = slot.as_ref().map_or(0, |(_, b)| b.len());
        total += len;
        if len > 0 && total > max_all {
            *slot = None;
        }
    }
    out
}

/// One picture: only an image type, never more than PICTURE_MAX_BYTES.
async fn fetch_picture(client: &reqwest::Client, url: &str) -> Option<(String, Vec<u8>)> {
    let mut resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if !mime.starts_with("image/")
        || resp.content_length().unwrap_or(0) as usize > PICTURE_MAX_BYTES
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > PICTURE_MAX_BYTES {
            return None;
        }
    }
    Some((mime, bytes))
}

#[cfg(test)]
mod tests {
    use super::{page_of, with_kept};

    #[test]
    fn a_kept_picture_stays_when_the_server_gives_it_not() {
        let p = |cid: &str, url: &str| (cid.to_owned(), url.to_owned());
        let kept = vec![p("a", "old"), p("b", "kept")];
        assert_eq!(with_kept(vec![], kept.clone()), kept);
        // the server wins when both have it
        assert_eq!(with_kept(vec![p("a", "new")], kept), [p("a", "new"), p("b", "kept")]);
    }

    fn whole(html: &str) -> bool {
        let body = outlook_core::MessageBody { html: Some(html.into()), ..Default::default() };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(page_of(&body, None, None))
            .whole
    }

    #[test]
    fn without_a_session_a_mail_with_pictures_is_not_whole() {
        assert!(whole("<p>All i have.</p>"));
        assert!(!whole("<img src=\"CID:image001.png@01\"><p>All i have.</p>"));
    }
}
