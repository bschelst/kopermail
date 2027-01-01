// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Draw a mail as a picture or a pdf.

use lang::tr;
use super::*;

/// There is no Edge, Chrome or Chromium to make a pdf with.
#[derive(Debug)]
pub struct NoBrowser;

impl std::fmt::Display for NoBrowser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr!("no Edge, Chrome or Chromium found"))
    }
}

impl std::error::Error for NoBrowser {}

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
pub(super) async fn draw_zoomed(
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
    // dark colours are only known by the browser, so that one draws them when it is there
    let for_browser = opts.dark && session::find_browser(browser.as_deref()).is_some();
    if !for_browser && NEW_DRAWING.load(std::sync::atomic::Ordering::Relaxed) {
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
    let mail = match shoot(&r, &html, opts, quick).await {
        // the browser went away under a mail somebody looks at: one more time with a new one.
        // Not for drawing ahead, a mail that crashes it would do that twice for nothing
        Err(e) if touch && r.is_closed() => {
            tracing::info!("the render browser stopped while drawing, again: {e:#}");
            drop(r);
            let r = cell.get(browser.as_deref(), online, touch).await?;
            shoot(&r, &html, opts, quick).await?
        }
        out => out?,
    };
    Ok(Drawing { mail, native: None, page: crate::views::mail_pictures::keep_page(&html) })
}

async fn shoot(
    r: &session::Renderer,
    html: &str,
    opts: RenderOptions,
    quick: bool,
) -> anyhow::Result<RenderedMail> {
    if quick {
        r.render_first(html, opts).await
    } else {
        r.render(html, opts).await
    }
}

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
pub(super) fn big_mail(body: &outlook_core::MessageBody, new_engine: bool) -> bool {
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
