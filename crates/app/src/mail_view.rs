// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The opened mail as outlook shows it: drawn by the render browser (session::Renderer),
//! shown as a picture with the links on top. Pictures from the internet stay blocked
//! until the user clicks Show pictures, or turned that on in the settings.

use std::sync::Arc;

use gpui::{Context, Image, ImageFormat};
use session::{RenderOptions, RenderedMail};

use crate::state::Shell;

/// css width of the drawn mail before the pane was measured
pub const MAIL_WIDTH: u32 = 820;
/// a pane resize smaller than this does not draw the mail again
const WIDTH_SLACK: u32 = 24;

/// a narrower pane still gets the mail at its width, not cut off at the right
const MIN_DRAW_WIDTH: u32 = 240;

/// The width to draw at for a measured pane width.
/// the widest the mail is drawn, the renderer itself stops at 4000
pub(crate) const MAX_DRAW_WIDTH: u32 = 2880;

pub fn width_for(pane: f32) -> u32 {
    if pane.is_finite() && pane > 0. {
        // wide enough for a maximized window on a big screen, else an empty strip
        // stayed at the right of the mail (it stopped at 1600)
        (pane.floor() as u32).clamp(MIN_DRAW_WIDTH, MAX_DRAW_WIDTH)
    } else {
        MAIL_WIDTH
    }
}
const CACHE: usize = 30;
/// mails at the top of the list that are drawn before they are clicked
const PREDRAW: usize = 15;
/// the reading pane less the mail in it, a guess until a mail was shown once
pub(crate) const READER_INSET: f32 = 90.;
/// after a mail is opened: so many below it (and one above) are drawn ahead, the arrow
/// keys go there next
const AHEAD: usize = 3;

pub use crate::render_pool::SharedRenderer;
use crate::render_pool::IDLE_CHECK;

pub struct Drawn {
    pub key: (String, bool),
    /// the drawn mail; its `png` and `text` are moved out to `image` and `texts`
    pub mail: RenderedMail,
    /// the text pieces, shared with the selection layer each frame without a copy
    pub texts: Arc<Vec<session::TextBox>>,
    /// the width it was drawn for; `mail.width` can be more (a wide table), comparing
    /// with that drew a wide mail again and again, it flashed
    pub asked: u32,
    /// the size of the text it was drawn with, 1.0 is normal (mail_zoom.rs)
    pub zoom: f32,
    pub image: Arc<Image>,
    /// the mail as own elements (new engine), then `image` is empty
    pub native: Option<Native>,
    /// where the pictures are when the browser drew it (mail_pictures.rs)
    pub side: crate::views::mail_pictures::SideLayout,
}

impl Drawn {
    fn new(key: (String, bool), mut d: Drawing, asked: u32, zoom: f32) -> Arc<Self> {
        // the png bytes go into the image, not kept twice (up to 30 mails in the cache)
        let png = std::mem::take(&mut d.mail.png);
        let png = if d.native.is_some() { Vec::new() } else { png };
        let texts = Arc::new(std::mem::take(&mut d.mail.text));
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png));
        // out of gpui again once this mail left the cache and the screen
        crate::image_release::watch(&image);
        for p in d.native.iter().flat_map(|n| &n.pictures) {
            crate::image_release::watch(p);
        }
        Arc::new(Self {
            key,
            asked,
            zoom,
            texts,
            image,
            mail: d.mail,
            native: d.native,
            side: crate::views::mail_pictures::SideLayout::new(d.page),
        })
    }
}

/// What the new engine gives to draw with gpui elements, in css px like `mail`.
pub struct Native {
    pub items: Vec<htmldraw::Item>,
    /// the pictures of the mail, `Item::Image` points in here
    pub pictures: Vec<Arc<Image>>,
}

/// A drawn mail: the picture (and boxes), or the things to draw it native.
pub struct Drawing {
    pub mail: RenderedMail,
    pub native: Option<Native>,
    /// the html a picture was made of, kept when it has pictures in it
    pub page: Option<Arc<String>>,
}

/// The old mail under a reply.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quote {
    /// there is none, or we are not sure where it starts
    #[default]
    None,
    Folded,
    Open,
}

/// The mail up to the old mail under it, None when there is nothing to fold.
pub(crate) fn fold_body(body: &outlook_core::MessageBody) -> Option<outlook_core::MessageBody> {
    let body = match &body.html {
        Some(h) => outlook_core::MessageBody {
            html: Some(mail::quotes::fold_html(h)?.to_owned()),
            ..body.clone()
        },
        None => outlook_core::MessageBody {
            text: mail::quotes::fold_text(&body.text)?.to_owned(),
            ..body.clone()
        },
    };
    Some(body)
}

#[derive(Default)]
pub struct MailView {
    /// message id and remote pictures on/off of what is shown or being drawn
    pub key: Option<(String, bool)>,
    pub drawn: Option<Arc<Drawn>>,
    pub busy: bool,
    pub error: Option<String>,
    /// the mail has pictures from the internet that are blocked now
    pub blocked: bool,
    /// the spy pixels taken out of the shown mail (tracker protection)
    pub trackers: mail::trackers::Blocked,
    /// the old mail under the shown one: folded away, or open after a click
    pub quote: Quote,
    /// mails where the old mail was opened, they stay open
    unfolded: std::collections::HashSet<String>,
    /// show the simple text view instead
    pub text_only: bool,
    cache: Vec<Arc<Drawn>>,
    /// up by one when the drawn mails are forgotten, a drawing from before goes not
    /// in the cache then
    era: u64,
    /// the newest mails are being drawn ahead
    predrawing: bool,
    /// what still waits to be drawn ahead, the first goes first
    predraw_queue: std::collections::VecDeque<String>,
    /// when the open mail was clicked, for the "on screen after" log line
    pub opened: Option<std::time::Instant>,
    /// the subject text view of the reader, kept so we know if it got clamped
    pub subject: std::cell::RefCell<Option<crate::views::reader_subject::SubjectView>>,
}

impl MailView {
    pub fn current(&self) -> Option<&Arc<Drawn>> {
        self.drawn
            .as_ref()
            .filter(|d| Some(&d.key) == self.key.as_ref())
    }

    pub fn forget_current(&mut self) {
        self.key = None;
        self.drawn = None;
        self.busy = false;
        self.error = None;
        self.blocked = false;
        self.trackers = mail::trackers::Blocked::default();
        self.quote = Quote::None;
    }

    /// The drawn mail is too wide or too narrow for the pane now.
    pub fn needs_redraw(&self, pane: f32) -> bool {
        let want = width_for(pane);
        !self.busy
            && self
                .current()
                .is_some_and(|d| d.asked.abs_diff(want) > WIDTH_SLACK)
    }
}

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

/// The page of one mail as the renderer gets it: inline pictures from the attachments.
pub(crate) async fn page_of(
    body: &outlook_core::MessageBody,
    handle: Option<&session::SessionHandle>,
    store: Option<&std::sync::Mutex<store::Store>>,
) -> String {
    let html = body.html.as_deref();
    let mut inline = Vec::new();
    let has_cid = html.is_some_and(|h| h.to_ascii_lowercase().contains("cid:"));
    // an offline folder has the pictures in the cache, also without a session
    let kept = store
        .filter(|_| has_cid)
        .and_then(|s| mail::offline::cached_inline(s, &body.id));
    if let Some(kept) = kept {
        inline = kept;
    } else if let (true, Some(api)) = (has_cid, handle) {
        // pictures in the text (cid:) come from the attachments of the mail
        let list = mail::attachments::list(api, &body.id)
            .await
            .unwrap_or_default();
        let files = mail::attachments::inline_files(api, &body.id, &list).await;
        // a reply on this mail takes them from here, no second slow trip
        if !list.is_empty() {
            mail::attachments::remember_pictures(&body.id, &list, &files);
        }
        inline = mail::attachments::data_urls(&files);
    }
    mail::format::for_render(html, &body.text, &inline)
}

/// Pictures of one mail together, and one picture, at most (bytes).
const PICTURES_MAX_BYTES: usize = 25 * 1024 * 1024;
const PICTURE_MAX_BYTES: usize = 5 * 1024 * 1024;
const PICTURE_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// pictures fetched at the same time
const PICTURES_AT_ONCE: usize = 6;

/// The way out for the pictures, made once.
static PICTURE_PROXY: tokio::sync::OnceCell<session::PictureProxy> =
    tokio::sync::OnceCell::const_new();

/// The same way out for an other request of a mail (the one click unsubscribe):
/// public addresses only.
pub(crate) async fn public_proxy() -> anyhow::Result<&'static session::PictureProxy> {
    PICTURE_PROXY.get_or_try_init(session::PictureProxy::start).await
}

/// The mail with its internet pictures put in as data: urls. A picture that fails is
/// left out (it shows as a gap, like a blocked one).
async fn with_web_pictures(html: &str) -> anyhow::Result<String> {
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
    let https = |u: &str| u.len() > 8 && u[..8].eq_ignore_ascii_case("https://");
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

/// The setting "New drawing engine", read by `draw` on the tokio side.
static NEW_DRAWING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Start the renderer when needed and draw, always as a picture. Runs on the tokio runtime.
pub async fn draw(
    cell: SharedRenderer,
    browser: Option<std::path::PathBuf>,
    html: String,
    opts: RenderOptions,
) -> anyhow::Result<RenderedMail> {
    Ok(draw_with(cell, browser, html, opts, false, true, false).await?.mail)
}

/// `draw_with` at a size: laid out for the pane at that size, then all made bigger.
#[allow(clippy::too_many_arguments)]
async fn draw_zoomed(
    cell: SharedRenderer,
    browser: Option<std::path::PathBuf>,
    html: String,
    opts: RenderOptions,
    zoom: f32,
    touch: bool,
    quick: bool,
) -> anyhow::Result<Drawing> {
    let opts = RenderOptions {
        width: crate::mail_zoom::css_width(opts.width, zoom),
        // a sharp picture at the size it is shown
        scale: opts.scale * zoom,
        ..opts
    };
    let d = draw_with(cell, browser, html, opts, true, touch, quick).await?;
    Ok(crate::mail_zoom::scaled(d, zoom))
}

async fn draw_with(
    cell: SharedRenderer,
    browser: Option<std::path::PathBuf>,
    html: String,
    opts: RenderOptions,
    native: bool,
    touch: bool,
    quick: bool,
) -> anyhow::Result<Drawing> {
    // the new engine draws here in the app; pictures from the internet stay with the
    // browser and its rules. Any trouble: the browser draws it after all
    if NEW_DRAWING.load(std::sync::atomic::Ordering::Relaxed) {
        // pictures from the internet: fetched here first, through the same checked way
        // out the browser uses (public addresses only), then drawn like inside pictures
        let page = if opts.allow_remote {
            match with_web_pictures(&html).await {
                Ok(p) => p,
                Err(e) => {
                    tracing::info!("pictures for the new engine not fetched: {e:#}");
                    html.clone()
                }
            }
        } else {
            html.clone()
        };
        let (width, scale) = (opts.width, opts.scale);
        let t = std::time::Instant::now();
        let page = if native {
            let html = page.clone();
            match tokio::task::spawn_blocking(move || htmldraw::layout(&html, width)).await {
                Ok(Ok(laid)) => {
                    tracing::info!(
                        "mail laid out in {} ms (new engine, {} items)",
                        t.elapsed().as_millis(),
                        laid.items.len()
                    );
                    return Ok(native_drawing(laid));
                }
                Ok(Err(e)) => tracing::info!("new engine could not lay out the mail: {e:#}"),
                Err(e) => tracing::warn!("new engine crashed laying out a mail: {e}"),
            }
            page
        } else {
            page
        };
        let kept = crate::views::mail_pictures::keep_page(&page);
        match tokio::task::spawn_blocking(move || htmldraw::draw(&page, width, scale)).await {
            Ok(Ok(mail)) => {
                tracing::info!("mail drawn in {} ms (new engine)", t.elapsed().as_millis());
                return Ok(Drawing { mail, native: None, page: kept });
            }
            Ok(Err(e)) => tracing::info!("new engine could not draw the mail: {e:#}"),
            Err(e) => tracing::warn!("new engine crashed on a mail: {e}"),
        }
    }
    let online = opts.allow_remote;
    let r = cell.get(browser.as_deref(), online, touch).await?;
    let mail = if quick {
        r.render_first(&html, opts).await?
    } else {
        r.render(&html, opts).await?
    };
    Ok(Drawing { mail, native: None, page: crate::views::mail_pictures::keep_page(&html) })
}

/// There is no Edge, Chrome or Chromium to make a pdf with.
#[derive(Debug)]
pub struct NoBrowser;

impl std::fmt::Display for NoBrowser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no Edge, Chrome or Chromium found")
    }
}

impl std::error::Error for NoBrowser {}

/// A page of the app (the print page) to a pdf, with the offline render browser: the
/// page has all in it, it needs no network. Runs on the tokio runtime.
pub async fn pdf_of(
    cell: SharedRenderer,
    browser: Option<std::path::PathBuf>,
    html: String,
) -> anyhow::Result<Vec<u8>> {
    if session::find_browser(browser.as_deref()).is_none() {
        return Err(NoBrowser.into());
    }
    let r = cell.get(browser.as_deref(), false, true).await?;
    r.print_pdf(&html).await
}

/// Big enough for the quick look first: the browser engine and a lot of html.
fn big_mail(body: &outlook_core::MessageBody, new_engine: bool) -> bool {
    let len = body.html.as_ref().map_or(body.text.len(), String::len);
    !new_engine && len > session::QUICK_FROM
}

fn native_drawing(page: htmldraw::Page) -> Drawing {
    let pictures = page
        .pictures
        .into_iter()
        .map(|p| {
            let png = Arc::try_unwrap(p.png).unwrap_or_else(|a| (*a).clone());
            Arc::new(Image::from_bytes(ImageFormat::Png, png))
        })
        .collect();
    Drawing {
        mail: page.mail,
        native: Some(Native {
            items: page.items,
            pictures,
        }),
        page: None,
    }
}

impl Shell {
    /// Drawn mails are old after a change of tracker protection: draw again.
    pub(crate) fn forget_drawn(&mut self) {
        self.mail_view.cache.clear();
        self.mail_view.key = None;
        self.mail_view.drawn = None;
        self.mail_view.era += 1;
    }

    /// Draw the open mail again after a setting changed.
    pub(crate) fn redraw_mail(&mut self, cx: &mut Context<Self>) {
        // a Show pictures click stays
        let shown = self.mail_view.key.as_ref().is_some_and(|k| k.1);
        self.forget_drawn();
        self.render_mail(shown, cx);
        cx.notify();
    }

    /// The size of the text changed: the mails are drawn again, what is on screen stays
    /// until the new one is there.
    pub(crate) fn redraw_zoomed(&mut self, cx: &mut Context<Self>) {
        let shown = self.mail_view.key.as_ref().is_some_and(|k| k.1);
        self.mail_view.cache.clear();
        self.mail_view.era += 1;
        // the places of a selection are of the old size
        self.mail_sel = None;
        self.mail_pts = None;
        self.mail_sel_cell.set(None);
        if self.mail_view.key.is_some() {
            self.render_mail(shown, cx);
        }
        cx.notify();
    }

    /// Is the old mail under this one folded away? Not in a forward: there it is the
    /// mail itself.
    fn may_fold(&self, id: &str) -> bool {
        self.settings.mail.fold_quotes
            && !self
                .selected()
                .filter(|m| m.id == id)
                .cloned()
                .or_else(|| self.store.lock().ok()?.message(id).ok().flatten())
                .is_some_and(|m| mail::quotes::is_forward(&m.subject))
    }

    /// The button with the three dots: the old mail shows, or goes away again.
    pub(crate) fn toggle_quote(&mut self, cx: &mut Context<Self>) {
        let Some((id, shown)) = self.mail_view.key.clone() else {
            return;
        };
        if !self.mail_view.unfolded.remove(&id) {
            self.mail_view.unfolded.insert(id.clone());
        }
        // only this mail is drawn again. The drawing stays on screen until the new one is
        // there; one that is under way is of the old state, the era drops it
        self.mail_view.cache.retain(|d| d.key.0 != id);
        self.mail_view.era += 1;
        self.render_mail(shown, cx);
        cx.notify();
    }

    /// Find looks in the whole mail.
    pub(crate) fn unfold_quote(&mut self, cx: &mut Context<Self>) {
        if self.mail_view.quote == Quote::Folded {
            self.toggle_quote(cx);
        }
    }

    /// Draw the opened mail. `allow_remote` is the Show pictures click.
    pub(crate) fn render_mail(&mut self, allow_remote: bool, cx: &mut Context<Self>) {
        self.sync_drawing_engine();
        let Some(body) = self.body.clone() else {
            return;
        };
        let (body, trackers) = tracker_free(body, self.settings.privacy.block_trackers);
        self.mail_view.trackers = trackers;
        let folded = self.may_fold(&body.id).then(|| fold_body(&body)).flatten();
        let body = match folded {
            Some(short) if !self.mail_view.unfolded.contains(&body.id) => {
                self.mail_view.quote = Quote::Folded;
                short
            }
            Some(_) => {
                self.mail_view.quote = Quote::Open;
                body
            }
            None => {
                self.mail_view.quote = Quote::None;
                body
            }
        };
        // junk never loads by itself, also not with the setting on
        let auto = (self.settings.mail.load_remote_images && !self.in_junk(&body.id))
            || self.sender_trusted(&body.id);
        let allow = allow_remote || auto;
        let key = (body.id.clone(), allow);
        // a selection belongs to the mail it was made on
        if self.mail_view.key.as_ref().map(|k| &k.0) != Some(&key.0) {
            self.mail_sel = None;
            self.mail_pts = None;
            self.mail_sel_cell.set(None);
        }
        self.mail_view.blocked = !allow && body.html.as_deref().is_some_and(session::wants_remote);
        self.mail_view.error = None;
        let width = width_for(self.reader_width.get());
        let fits = |d: &&Arc<Drawn>| d.key == key && d.asked.abs_diff(width) <= WIDTH_SLACK;
        if let Some(hit) = self.mail_view.cache.iter().find(fits).cloned() {
            tracing::info!("mail shown at once, it was drawn already (width {width})");
            self.mail_view.opened = None;
            self.mail_view.key = Some(key);
            self.mail_view.drawn = Some(hit);
            self.mail_view.busy = false;
            return;
        }
        self.mail_view.key = Some(key.clone());
        self.mail_view.busy = true;
        let cell = self.renderer.clone();
        let browser = self.settings.general.browser.clone();
        let handle = self.handle.clone();
        let opts = RenderOptions {
            width,
            scale: self.scale,
            allow_remote: allow,
        };
        // first without the pictures in the text (they come over the session, that can
        // take seconds behind the company proxy), then again with them
        let has_inline = body
            .html
            .as_deref()
            .is_some_and(|h| h.to_ascii_lowercase().contains("cid:"));
        // a big mail: the top of it first (a second or so), the whole one after it
        let quick = big_mail(&body, self.settings.mail.new_drawing);
        let second = (has_inline || quick)
            .then(|| (body.clone(), handle.clone(), cell.clone(), browser.clone()));
        let kept_store = self.store.clone();
        let era = self.mail_view.era;
        let zoom = self.mail_zoom();
        let task = self.rt.spawn(async move {
            let t = std::time::Instant::now();
            let page = mail::format::for_render(body.html.as_deref(), &body.text, &[]);
            let out = draw_zoomed(cell, browser, page, opts, zoom, true, quick).await;
            let (links, texts) = out
                .as_ref()
                .map(|d| (d.mail.links.len(), d.mail.text.len()))
                .unwrap_or((0, 0));
            tracing::info!(
                "mail drawn in {} ms (text first{}), {links} links, {texts} text pieces",
                t.elapsed().as_millis(),
                if quick { ", top only" } else { "" }
            );
            out
        });
        let key2 = key.clone();
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            match &outcome {
                Ok(Ok(d)) => tracing::debug!(
                    "mail drawn {}x{}, {} links",
                    d.mail.width,
                    d.mail.height,
                    d.mail.links.len()
                ),
                Ok(Err(e)) => tracing::warn!("mail not drawn: {e:#}"),
                Err(e) => tracing::warn!("render task: {e}"),
            }
            let _ = this.update(cx, |shell, cx| {
                if shell.mail_view.key.as_ref() != Some(&key) || shell.mail_view.era != era {
                    return;
                }
                shell.mail_view.busy = false;
                match outcome {
                    Ok(Ok(d)) => {
                        let drawn = Drawn::new(key, d, width, zoom);
                        shell.mail_view.cache.retain(|d| d.key != drawn.key);
                        shell.mail_view.cache.push(drawn.clone());
                        if shell.mail_view.cache.len() > CACHE {
                            shell.mail_view.cache.remove(0);
                        }
                        shell.mail_view.drawn = Some(drawn);
                        if let Some(t) = shell.mail_view.opened.take() {
                            tracing::info!(
                                "mail on screen {} ms after it was opened ({})",
                                t.elapsed().as_millis(),
                                key2.0
                            );
                        }
                    }
                    Ok(Err(e)) => shell.mail_view.error = Some(format!("{e:#}")),
                    Err(e) => shell.mail_view.error = Some(format!("render crashed: {e}")),
                }
                cx.notify();
            });
            // now the pictures in the text, the mail stays readable meanwhile
            let Some((body, handle, cell, browser)) = second else {
                return;
            };
            let rt = match this.update(cx, |s, _| s.rt.clone()) {
                Ok(rt) => rt,
                Err(_) => return,
            };
            let job = rt.spawn(async move {
                let t = std::time::Instant::now();
                let page = page_of(&body, handle.as_ref(), Some(&*kept_store)).await;
                let fetched = t.elapsed().as_millis();
                let out = draw_zoomed(cell, browser, page, opts, zoom, true, false).await;
                tracing::info!(
                    "whole mail with its pictures: {fetched} ms to get them, {} ms in all",
                    t.elapsed().as_millis()
                );
                out
            });
            let Ok(Ok(d)) = job.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                // tracker protection changed meanwhile: this drawing has the old rule
                if shell.mail_view.era != era {
                    return;
                }
                let drawn = Drawn::new(key2.clone(), d, width, zoom);
                shell.mail_view.cache.retain(|d| d.key != drawn.key);
                shell.mail_view.cache.push(drawn.clone());
                if shell.mail_view.cache.len() > CACHE {
                    shell.mail_view.cache.remove(0);
                }
                // only when that mail is still the one on screen
                if shell.mail_view.key.as_ref() == Some(&key2) {
                    shell.mail_view.drawn = Some(drawn);
                    cx.notify();
                }
            });
        })
        .detach();
    }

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
    /// check that closes an unused browser. The browser itself starts only when the
    /// first mail is opened (warm_renderer), not here: it costs memory for nothing
    /// while the user only looks at the list or the calendar.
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
        self.rt.spawn(async move {
            if let Err(e) = cell.get(browser.as_deref(), false, true).await {
                tracing::debug!("render browser not started early: {e:#}");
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
                        let allow = (s.settings.mail.load_remote_images && !s.in_junk(&id))
                            || s.sender_trusted(&id);
                        let fold = s.may_fold(&id) && !s.mail_view.unfolded.contains(&id);
                        if s.is_drawn(&id, allow, width)
                            || s.selected_message.as_deref() == Some(id.as_str())
                        {
                            continue;
                        }
                        // no session yet: only what is in the cache, the rest comes when
                        // the session is there (after the first sync)
                        let h = s.handle.as_ref().map(|h| h.bulk());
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
                            (s.settings.privacy.block_trackers, s.mail_view.era, fold, s.mail_zoom()),
                        ));
                    }
                    None
                });
                let Ok(Some((id, allow, width, store, handle, cell, browser, scale, rt, (no_trackers, era, fold, zoom)))) = next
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
                    let opts = RenderOptions {
                        width,
                        scale,
                        allow_remote: allow,
                    };
                    let mail = draw_zoomed(cell, browser, page, opts, zoom, false, false).await?;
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
                    s.mail_view.cache.retain(|d| d.key != key);
                    s.mail_view.cache.push(Drawn::new(key, mail, width, zoom));
                    if s.mail_view.cache.len() > CACHE {
                        s.mail_view.cache.remove(0);
                    }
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
    use super::*;

    #[test]
    fn only_big_mails_get_the_quick_look_first() {
        let small = outlook_core::MessageBody {
            html: Some("<p>hi</p>".into()),
            ..Default::default()
        };
        assert!(!big_mail(&small, false));
        let big = outlook_core::MessageBody {
            html: Some("x".repeat(session::QUICK_FROM + 1)),
            ..Default::default()
        };
        assert!(big_mail(&big, false));
        // the new engine draws it in the app, no quick look there
        assert!(!big_mail(&big, true));
    }
}
