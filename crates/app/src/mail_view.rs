// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The opened mail as outlook shows it: drawn by the render browser (session::Renderer),
//! shown as a picture with the links on top. Pictures from the internet stay blocked
//! until the user clicks Show pictures, or turned that on in the settings.

mod pictures;
mod drawing;
mod ahead;

use lang::tr;
pub(crate) use pictures::{fetch_quote_pictures, page_of, public_proxy, tracker_free};
use pictures::with_web_pictures;
pub use drawing::{NoBrowser, draw, pdf_of};
use drawing::{big_mail, draw_zoomed};

use std::sync::Arc;

use gpui::{Context, Image, ImageFormat};
use session::{RenderOptions, RenderedMail};

use crate::state::Shell;

/// css width of the drawn mail before the pane was measured
pub const MAIL_WIDTH: u32 = 820;
/// a pane resize smaller than this does not draw the mail again
const WIDTH_SLACK: u32 = 24;

/// a narrower pane still gets the mail at its width, not cut off at the right
const MIN_DRAW_WIDTH: u32 = session::RENDER_MIN_WIDTH;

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

/// The newest mail the reader asked to draw. One browser draws one mail at a time, so
/// with the arrow key held down the draws waited in a row and each one was made in
/// full and thrown away; now a draw that gets its turn after a newer ask is skipped
static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// one reader draw at a time, so a waiting one can see it is old before it starts
fn draw_gate() -> &'static tokio::sync::Mutex<()> {
    static GATE: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// A draw that was not made, a newer mail was asked meanwhile. No error for the user
#[derive(Debug)]
struct Skipped;

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a newer mail was asked")
    }
}

impl std::error::Error for Skipped {}

/// Wait for the turn of draw `turn`, None when a newer mail was asked by then. The
/// guard keeps the turn till the draw is done
async fn turn_of(turn: u64) -> Option<tokio::sync::MutexGuard<'static, ()>> {
    let guard = draw_gate().lock().await;
    (ASKED.load(std::sync::atomic::Ordering::SeqCst) == turn).then_some(guard)
}

/// Mails in dark colours: only when the user wants it and the theme is dark.
pub(crate) fn wants_dark(setting: bool, cx: &gpui::App) -> bool {
    setting && crate::theme::palette(cx).bg.l < 0.5
}

/// the page colour of a dark mail: the background of the theme, set in `follow_dark`
static DARK_BG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(session::DARK_PAGE);

pub(crate) fn dark_bg() -> u32 {
    DARK_BG.load(std::sync::atomic::Ordering::Relaxed)
}

/// The theme background as 0xrrggbb, without its transparency.
fn rgb_of(c: gpui::Hsla) -> u32 {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b)
}

/// The colour behind a drawn mail. The new engine only knows the real colours.
pub(crate) fn page_color(dark: bool, native: bool) -> gpui::Hsla {
    if dark && !native { gpui::rgb(dark_bg()).into() } else { gpui::white() }
}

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

/// the drawn mails in the cache together, about; the count alone let 30 tall mails
/// keep a lot of memory
const CACHE_BYTES: usize = 96 * 1024 * 1024;

/// `drawn` in the cache, the oldest out when there are too many or they take too much
pub(crate) fn keep_in_cache(cache: &mut Vec<Arc<Drawn>>, drawn: Arc<Drawn>) {
    cache.retain(|d| d.key != drawn.key);
    cache.push(drawn);
    let mut total: usize = cache.iter().map(|d| d.bytes()).sum();
    // the newest stays, also when it is bigger then the budget on its own
    while cache.len() > 1 && (cache.len() > CACHE || total > CACHE_BYTES) {
        total = total.saturating_sub(cache[0].bytes());
        cache.remove(0);
    }
}

impl Drawn {
    /// about what it keeps in memory: the picture and the text pieces
    fn bytes(&self) -> usize {
        let text: usize = self.texts.iter().map(|t| t.text.len() + 48).sum();
        self.image.bytes.len() + text
    }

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
    /// the mails are drawn with dark colours now (`follow_dark`)
    pub dark: bool,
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

    pub(crate) fn forget_unfolded(&mut self) {
        self.unfolded.clear();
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

/// Pictures of one mail together, and one picture, at most (bytes).
const PICTURES_MAX_BYTES: usize = 25 * 1024 * 1024;
const PICTURE_MAX_BYTES: usize = 5 * 1024 * 1024;
const PICTURE_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// pictures fetched at the same time
const PICTURES_AT_ONCE: usize = 6;

/// The way out for the pictures, made once.
static PICTURE_PROXY: tokio::sync::OnceCell<session::PictureProxy> =
    tokio::sync::OnceCell::const_new();

/// The setting "New drawing engine", read by `draw` on the tokio side.
static NEW_DRAWING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Shell {
    /// Drawn mails are old after a change of tracker protection: draw again.
    pub(crate) fn forget_drawn(&mut self) {
        self.mail_view.cache.clear();
        self.mail_view.key = None;
        self.mail_view.drawn = None;
        self.mail_view.era += 1;
    }

    /// Each frame: the theme or the setting can have changed, then all is drawn again.
    pub(crate) fn follow_dark(&mut self, cx: &mut Context<Self>) {
        let dark = wants_dark(self.settings.mail.dark_mail, cx);
        // a other theme colour draws the dark mail again on the new one
        let bg = rgb_of(crate::theme::palette(cx).bg);
        let new_bg = DARK_BG.swap(bg, std::sync::atomic::Ordering::Relaxed) != bg && dark;
        if self.mail_view.dark != dark || new_bg {
            self.mail_view.dark = dark;
            self.redraw_mail(cx);
        }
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
                .is_some_and(|m| outlook_core::subject::is_forward(&m.subject))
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

    /// The pictures from the web load without a click: the setting or a trusted sender.
    /// Never in junk, and never in a mail that was encrypted: who changed it on the way can
    /// put the text in the address of a picture, and then it goes out by only opening it.
    pub(crate) fn loads_remote(&self, id: &str) -> bool {
        !self.sealed.contains_key(id)
            && ((self.settings.mail.load_remote_images && !self.maybe_junk(id)) || self.sender_trusted(id))
    }

    /// The text of a signed or encrypted mail, opened here with the key. Only in memory: the
    /// plain text never goes in the cache. `seal`: it was encrypted.
    pub(crate) fn show_opened(
        &mut self,
        id: &str,
        body: outlook_core::MessageBody,
        seal: Option<crate::compose::Seal>,
        cx: &mut Context<Self>,
    ) {
        if let Some(seal) = seal {
            self.sealed.insert(id.to_owned(), seal);
        }
        self.rich = body.html.as_deref().map(mail::format::html_to_rich).unwrap_or_default();
        self.body = Some(body);
        // what was drawn before is the closed mail
        self.mail_view.cache.retain(|d| d.key.0 != id);
        self.mail_view.era += 1;
        self.render_mail(false, cx);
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
        let auto = self.loads_remote(&body.id);
        let allow = allow_remote || auto;
        let key = (body.id.clone(), allow);
        // a selection belongs to the mail it was made on
        if self.mail_view.key.as_ref().map(|k| &k.0) != Some(&key.0) {
            // the card with a translated selection too
            self.sel_mt = None;
            self.mail_sel = None;
            self.mail_pts = None;
            self.mail_sel_cell.set(None);
        }
        self.mail_view.blocked = !allow && body.html.as_deref().is_some_and(session::wants_remote);
        self.mail_view.error = None;
        let width = width_for(self.reader_width.get());
        // also a mail from the cache counts: a draw still waiting for a older one stops
        let turn = ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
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
            dark: self.mail_view.dark,
            dark_bg: dark_bg(),
        };
        // first without the pictures in the text (they come over the session, that can
        // take seconds behind the company proxy), then again with them
        let has_inline = body
            .html
            .as_deref()
            // without a lower case copy of a html of some MB at each open
            .is_some_and(|h| h.as_bytes().windows(4).any(|w| w.eq_ignore_ascii_case(b"cid:")));
        // a big mail: the top of it first (a second or so), the whole one after it
        let quick = big_mail(&body, self.settings.mail.new_drawing);
        let second = (has_inline || quick)
            .then(|| (body.clone(), handle.clone(), cell.clone(), browser.clone()));
        let kept_store = self.store.clone();
        let era = self.mail_view.era;
        let zoom = self.mail_zoom();
        let task = self.rt.spawn(async move {
            let Some(_turn) = turn_of(turn).await else {
                return Err(anyhow::Error::new(Skipped));
            };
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
            if matches!(&outcome, Ok(Err(e)) if e.is::<Skipped>()) {
                tracing::debug!("mail draw skipped, a newer one was asked");
                return;
            }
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
                        keep_in_cache(&mut shell.mail_view.cache, drawn.clone());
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
                    Err(e) => shell.mail_view.error = Some(tr!("render crashed: {e}", e = e)),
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
                let Some(_turn) = turn_of(turn).await else {
                    return Err(anyhow::Error::new(Skipped));
                };
                let t = std::time::Instant::now();
                let page = page_of(&body, handle.as_ref(), Some(&*kept_store)).await;
                let fetched = t.elapsed().as_millis();
                let out = draw_zoomed(cell, browser, page.html, opts, zoom, true, false).await;
                tracing::info!(
                    "whole mail with its pictures: {fetched} ms to get them, {} ms in all",
                    t.elapsed().as_millis()
                );
                out.map(|d| (d, page.whole))
            });
            let (d, whole) = match job.await {
                Ok(Ok(d)) => d,
                // skipped: the drawing in the cache is the one without pictures or only
                // the top, out with it so a next open draws the whole mail
                Ok(Err(e)) if e.is::<Skipped>() => {
                    let _ = this.update(cx, |shell, cx| {
                        shell.mail_view.cache.retain(|d| d.key != key2);
                        // the same mail is still on screen (it came from the cache): draw
                        // it whole now, else it stays without pictures
                        if shell.mail_view.key.as_ref() == Some(&key2) && shell.mail_view.era == era {
                            shell.render_mail(key2.1, cx);
                            cx.notify();
                        }
                    });
                    return;
                }
                // what is in the cache has no pictures: a next open tries it again
                _ => {
                    let _ = this.update(cx, |shell, _| {
                        shell.mail_view.cache.retain(|d| d.key != key2);
                    });
                    return;
                }
            };
            let _ = this.update(cx, |shell, cx| {
                // tracker protection changed meanwhile: this drawing has the old rule
                if shell.mail_view.era != era {
                    return;
                }
                let drawn = Drawn::new(key2.clone(), d, width, zoom);
                if whole {
                    keep_in_cache(&mut shell.mail_view.cache, drawn.clone());
                } else {
                    // no session for its pictures: shown now, asked again at a next open
                    shell.mail_view.cache.retain(|d| d.key != key2);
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_colour_as_rgb() {
        assert_eq!(rgb_of(gpui::rgb(0x1a3d4a).into()), 0x1a3d4a);
        assert_eq!(rgb_of(gpui::rgba(0x12345600).into()), 0x123456);
        assert_eq!(rgb_of(gpui::white()), 0xffffff);
    }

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
