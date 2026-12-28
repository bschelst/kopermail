// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Html mail drawn by a headless Edge/Chrome of its own, like outlook shows it. The mail
//! comes back as a picture plus the boxes of its links, so nothing of it runs in the app.
//! That browser has an empty throw-away profile and no scripts. The offline one has no
//! network at all (no names resolve, every connection goes to a dead proxy). The online
//! one, for "Show pictures", checks every request: public addresses only.

mod snapshot;
mod net;

use snapshot::{links_from_snapshot, pictures_from_snapshot, quad_box, text_from_snapshot, trim_for_shot};
pub use net::wants_remote;
use net::{decide, strip_hints};
pub(crate) use net::public_ip;

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::cdp::Cdp;
use crate::launch::{Launched, find_browser, launch_with};

/// switches that cut the offline renderer from every network, preconnect and dns
/// prefetch included: names do not resolve and the proxy on port 9 does not answer
const OFFLINE_SWITCHES: [&str; 4] = [
    "--host-resolver-rules=MAP * ~NOTFOUND",
    "--proxy-server=socks5://127.0.0.1:9",
    "--proxy-bypass-list=<-loopback>",
    "--dns-prefetch-disable",
];
/// less processes and less on disk for a browser that only draws one page: one
/// renderer process, no extensions, updates, sync or background traffic, tiny caches
const LEAN_SWITCHES: [&str; 11] = [
    "--renderer-process-limit=1",
    "--disable-extensions",
    // edge keeps a few built-in extensions with their own renderer, also those not
    "--disable-component-extensions-with-background-pages",
    "--disable-component-update",
    "--disable-background-networking",
    "--disable-sync",
    "--disable-default-apps",
    "--no-pings",
    "--disk-cache-size=1048576",
    "--media-cache-size=1048576",
    // the page has no scripts, only our own small reads of the boxes run: a small js heap
    "--js-flags=--max-old-space-size=128",
];
/// the picture of one mail stays below this many device pixels (~160 MB rgba)
const MAX_PIXELS: f32 = 40_000_000.;

/// very long newsletters are cut here, the picture would get huge
pub const MAX_HEIGHT: u32 = 12_000;
/// html past this is cut for the picture, more than MAX_HEIGHT px of normal mail
const TRIM_AT: usize = 600_000;
/// the first quick look at a big mail: this much html and this many px, the whole
/// picture comes after it (`render_first`)
const QUICK_TRIM: usize = 100_000;
const QUICK_HEIGHT: u32 = 2_500;
/// html from this size gets the quick look first
pub const QUICK_FROM: usize = 150_000;
/// a narrow reading pane asks this at least, with 320 its mails were cut off at the right
pub const MIN_WIDTH: u32 = 240;
/// a wider mail than this is cut at the right
const MAX_WIDTH: u32 = 4_000;
const MAX_LINKS: usize = 400;
const MAX_HTML: usize = 6 * 1024 * 1024;
const REMOTE_WAIT: Duration = Duration::from_millis(1500);
/// the print page has the mail as a png in it, so it can be a lot more then a mail
const MAX_PRINT_HTML: usize = 60 * 1024 * 1024;
const A4_WIDTH_IN: f64 = 210. / 25.4;
const A4_HEIGHT_IN: f64 = 297. / 25.4;
/// 15 mm on each side
const PDF_MARGIN_IN: f64 = 15. / 25.4;

/// everything that would leave the machine
const BLOCK_ALL: [&str; 6] = [
    "http://*",
    "https://*",
    "ftp://*",
    "file://*",
    "ws://*",
    "wss://*",
];
/// with remote images on, still no local files and nothing on this machine
const BLOCK_LOCAL: [&str; 7] = [
    "file://*",
    "ws://*",
    "wss://*",
    "http://localhost*",
    "https://localhost*",
    "http://127.*",
    "https://127.*",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    /// css pixels
    pub width: u32,
    /// device pixels per css pixel, the window scale for a sharp picture
    pub scale: f32,
    pub allow_remote: bool,
    /// the browser turns the colours of the mail dark, pictures stay as they are
    pub dark: bool,
    /// the page colour of a dark mail (0xrrggbb), the background of the theme
    pub dark_bg: u32,
}

/// What a white page becomes in a dark drawn mail.
pub const DARK_PAGE: u32 = 0x121212;

#[derive(Debug, Clone, PartialEq)]
pub struct LinkBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub url: String,
}

/// Where a picture (<img>) is on the drawn mail, css px, as the browser drew it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PictureBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// pictures kept per mail, a newsletter full of spacers stays bounded
const MAX_PICTURES: usize = 1_000;

#[derive(Debug, Clone)]
pub struct RenderedMail {
    pub png: Vec<u8>,
    /// css pixels, the size to show the picture at
    pub width: u32,
    pub height: u32,
    pub links: Vec<LinkBox>,
    /// the text of the mail by line piece, in reading order, for selecting and copying
    pub text: Vec<TextBox>,
    /// the pictures, in document order; empty when the mail was not drawn by the browser
    pub pictures: Vec<PictureBox>,
    /// the mail cut at MAX_HEIGHT
    pub cut: bool,
}

/// One piece of text on the drawn mail (a line of a paragraph, a cell).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    /// every letter has the same width (code, a log)
    pub mono: bool,
    /// drawn bold or italic, a copy of a part of the mail keeps it
    pub bold: bool,
    pub italic: bool,
}

/// pieces of text kept per mail, a huge newsletter stays bounded
const MAX_TEXT_BOXES: usize = 20_000;

pub struct Renderer {
    cdp: Cdp,
    session: String,
    frame: String,
    busy: Mutex<()>,
    online: bool,
    /// the proxy of the online renderer, stops with it
    _egress: Option<crate::egress::Egress>,
    browser: Launched,
    /// dropped after the browser (field order), the dir goes when the browser is gone
    _profile: crate::render_profile::RenderProfile,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // first the browser realy away, else it writes in the profile while we remove it
        self.browser.kill_blocking(Duration::from_millis(800));
    }
}

impl Renderer {
    /// Start a render browser. `browser` is the one from the settings, if any. Only an
    /// `online` one can load pictures from the internet.
    pub async fn start(browser: Option<&Path>, online: bool) -> Result<Self> {
        let exe = find_browser(browser).context("no Edge or Chrome found to show html mail")?;
        let profile = crate::render_profile::RenderProfile::create()
            .context("no temp dir for the render browser")?;
        // online: every connection goes through our own proxy, that one checks the
        // address it really connects to (no dns rebinding), the browser resolves nothing
        let egress = if online {
            Some(crate::egress::start(crate::egress::system_resolver()).await?)
        } else {
            None
        };
        let proxy_arg = egress
            .as_ref()
            .map(|e| format!("--proxy-server=http://127.0.0.1:{}", e.port));
        let mut extra: Vec<&str> = match &proxy_arg {
            Some(p) => vec![
                p.as_str(),
                // also loopback goes through the proxy, and there it is refused
                "--proxy-bypass-list=<-loopback>",
                "--dns-prefetch-disable",
                // webrtc could go around a proxy, it gets no local addresses
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            ],
            None => OFFLINE_SWITCHES.to_vec(),
        };
        extra.extend(LEAN_SWITCHES);
        let mut launched = launch_with(&exe, profile.path(), true, &extra).await?;
        let (cdp, mut events) = launched.connect()?;
        // every request of the online renderer waits here for a check, the rest of the
        // events are only drained so they do not pile up
        let checker = cdp.clone();
        tokio::spawn(async move {
            while let Some(ev) = events.recv().await {
                if ev.method == "Fetch.requestPaused" {
                    let c = checker.clone();
                    tokio::spawn(async move { decide(&c, ev).await });
                }
            }
        });

        let targets = cdp.call("Target.getTargets", json!({}), None).await?;
        let target = targets["targetInfos"]
            .as_array()
            .and_then(|all| all.iter().find(|t| t["type"] == "page"))
            .and_then(|t| t["targetId"].as_str())
            .context("the render browser has no page")?
            .to_owned();
        let attached = cdp
            .call(
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
                None,
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .context("no render session")?
            .to_owned();
        let s = Some(session.as_str());
        cdp.call("Page.enable", json!({}), s).await?;
        crate::browser::deny_downloads(&cdp, &session).await;
        cdp.call("DOM.enable", json!({}), s).await?;
        cdp.call("Network.enable", json!({}), s).await?;
        if online {
            cdp.call(
                "Fetch.enable",
                json!({ "patterns": [{ "urlPattern": "*" }] }),
                s,
            )
            .await?;
        }
        cdp.call(
            "Emulation.setScriptExecutionDisabled",
            json!({ "value": true }),
            s,
        )
        .await?;
        let tree = cdp.call("Page.getFrameTree", json!({}), s).await?;
        let frame = tree["frameTree"]["frame"]["id"]
            .as_str()
            .context("no frame in the render page")?
            .to_owned();
        Ok(Self {
            cdp,
            session,
            frame,
            busy: Mutex::new(()),
            online,
            _egress: egress,
            browser: launched,
            _profile: profile,
        })
    }

    /// The browser stopped (crash, killed), this one draws nothing any more.
    pub fn is_closed(&self) -> bool {
        self.cdp.is_closed()
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.cdp.call(method, params, Some(&self.session)).await
    }

    /// Draw one mail. Calls wait on each other, there is one page.
    pub async fn render(&self, html: &str, opts: RenderOptions) -> Result<RenderedMail> {
        self.render_capped(html, opts, TRIM_AT, MAX_HEIGHT).await
    }

    /// Only the top of a big mail, a lot quicker (less to lay out, a smaller picture
    /// and snapshot). The reader shows it while `render` makes the whole one.
    pub async fn render_first(&self, html: &str, opts: RenderOptions) -> Result<RenderedMail> {
        self.render_capped(html, opts, QUICK_TRIM, QUICK_HEIGHT)
            .await
    }

    async fn render_capped(
        &self,
        html: &str,
        opts: RenderOptions,
        trim_at: usize,
        max_height: u32,
    ) -> Result<RenderedMail> {
        if html.len() > MAX_HTML {
            bail!("this mail is too big to show");
        }
        let _one_at_a_time = self.busy.lock().await;
        let width = opts.width.clamp(MIN_WIDTH, 2000);
        let scale = if opts.scale.is_finite() {
            opts.scale.clamp(1.0, 3.0)
        } else {
            1.0
        };
        if opts.allow_remote && !self.online {
            bail!("this renderer has no network, pictures need the online one");
        }
        let blocked: &[&str] = if opts.allow_remote {
            &BLOCK_LOCAL
        } else {
            &BLOCK_ALL
        };
        self.call("Network.setBlockedURLs", json!({ "urls": blocked }))
            .await?;
        // a low viewport, the content height then is the real one and not the window
        self.metrics(width, 40, scale).await?;
        let t = std::time::Instant::now();
        // only the first MAX_HEIGHT px are shown: a 5 MB table took 20 s to lay out
        // and snapshot, a part of it gives the same picture
        let (html, trimmed) = trim_for_shot(html, trim_at);
        let html = strip_hints(html);
        self.dark(opts.dark).await;
        // a dark mail on the colour of the theme in stead of the black of the browser.
        // Only the page itself, a coloured table of the mail keeps its own
        let html = if opts.dark {
            format!("<style>html,body{{background-color:#{:06x}!important}}</style>{html}", opts.dark_bg & 0xff_ffff)
        } else {
            html
        };
        // pictures that can not load now (blocked or still coming) would show the broken
        // picture icon with a frame, they stay invisible but keep their place
        let html = if opts.allow_remote {
            html
        } else {
            format!("<style>img:not([src^=\"data:\"]){{visibility:hidden!important}}</style>{html}")
        };
        self.call(
            "Page.setDocumentContent",
            json!({ "frameId": self.frame, "html": html }),
        )
        .await?;
        if opts.allow_remote && wants_remote(&html) {
            tokio::time::sleep(REMOTE_WAIT).await;
        }
        let layout = self.call("Page.getLayoutMetrics", json!({})).await?;
        let laid = t.elapsed().as_millis();
        let content = layout["cssContentSize"]["height"].as_f64().unwrap_or(400.0);
        let full = content.ceil().max(1.0) as u32;
        // a fixed wide table or picture: the shot as wide as the content (up to a cap),
        // the reader scrolls sideways. Before the right part was cut off
        let content_w = layout["cssContentSize"]["width"].as_f64().unwrap_or(0.0);
        let shot_w = if content_w.is_finite() {
            (content_w.ceil() as u32).clamp(width, MAX_WIDTH)
        } else {
            width
        };
        // tall and wide and sharp at once would make a huge picture
        let by_pixels = (MAX_PIXELS / (shot_w as f32 * scale * scale)) as u32;
        let height = full.min(max_height).min(by_pixels.max(100));
        self.metrics(width, height, scale).await?;
        let shot = self
            .cdp
            .call_with_timeout(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    // less compression, a lot faster for a tall mail; the size is no issue here
                    "optimizeForSpeed": true,
                    "captureBeyondViewport": true,
                    "clip": { "x": 0, "y": 0, "width": shot_w, "height": height, "scale": 1 },
                }),
                Some(&self.session),
                Duration::from_secs(60),
            )
            .await?;
        let png = base64::engine::general_purpose::STANDARD
            .decode(shot["data"].as_str().context("no picture came back")?)
            .context("the picture is broken")?;
        let shot_ms = t.elapsed().as_millis();
        let (links, text, pictures) = self.boxes(height).await.unwrap_or_else(|e| {
            tracing::debug!("link and text boxes: {e:#}");
            (Vec::new(), Vec::new(), Vec::new())
        });
        tracing::info!(
            "render steps: laid out {laid} ms, picture {shot_ms} ms, boxes {} ms ({} kB html, \
             {height} px)",
            t.elapsed().as_millis(),
            html.len() / 1024
        );
        Ok(RenderedMail {
            png,
            width: shot_w,
            height,
            links,
            text,
            pictures,
            cut: full > max_height || trimmed,
        })
    }

    /// Dark colours on or off for the next page. It stays on in the browser, so each
    /// drawing says what it wants.
    async fn dark(&self, on: bool) {
        let ask = json!({ "enabled": on });
        if let Err(e) = self.call("Emulation.setAutoDarkModeOverride", ask).await {
            tracing::debug!("dark colours not set: {e:#}");
        }
    }

    /// A page the app made itself (the print page) to a pdf on A4. Same page, same rules
    /// as a mail: no scripts, nothing from the network. Waits on a drawing like `render`.
    pub async fn print_pdf(&self, html: &str) -> Result<Vec<u8>> {
        if html.len() > MAX_PRINT_HTML {
            bail!("the page is too big for a pdf");
        }
        let _one_at_a_time = self.busy.lock().await;
        self.call("Network.setBlockedURLs", json!({ "urls": BLOCK_ALL }))
            .await?;
        // paper is white, also after a dark drawn mail
        self.dark(false).await;
        // the paper gives the size, not the window of the last drawn mail
        self.call("Emulation.clearDeviceMetricsOverride", json!({}))
            .await?;
        self.call(
            "Page.setDocumentContent",
            json!({ "frameId": self.frame, "html": html }),
        )
        .await?;
        let out = self
            .cdp
            .call_with_timeout(
                "Page.printToPDF",
                json!({
                    // inches, A4 is 210 x 297 mm
                    "paperWidth": A4_WIDTH_IN,
                    "paperHeight": A4_HEIGHT_IN,
                    "marginTop": PDF_MARGIN_IN,
                    "marginBottom": PDF_MARGIN_IN,
                    "marginLeft": PDF_MARGIN_IN,
                    "marginRight": PDF_MARGIN_IN,
                    "printBackground": true,
                    "displayHeaderFooter": false,
                    "preferCSSPageSize": false,
                }),
                Some(&self.session),
                Duration::from_secs(90),
            )
            .await?;
        let pdf = base64::engine::general_purpose::STANDARD
            .decode(out["data"].as_str().context("no pdf came back")?)
            .context("the pdf is broken")?;
        if !pdf.starts_with(b"%PDF") {
            bail!("the browser gave no pdf");
        }
        Ok(pdf)
    }

    async fn metrics(&self, width: u32, height: u32, scale: f32) -> Result<()> {
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width, "height": height, "deviceScaleFactor": scale, "mobile": false }),
        )
        .await?;
        Ok(())
    }

    /// Boxes of the <a href> elements: one snapshot of the page with all boxes in one
    /// call. A mail with 200 links took 400 calls the old way, that was a second.
    async fn boxes(&self, height: u32) -> Result<(Vec<LinkBox>, Vec<TextBox>, Vec<PictureBox>)> {
        match self
            .call(
                "DOMSnapshot.captureSnapshot",
                json!({ "computedStyles": ["font-family", "font-weight", "font-style"] }),
            )
            .await
        {
            Ok(snap) => Ok((
                links_from_snapshot(&snap, height),
                text_from_snapshot(&snap, height),
                pictures_from_snapshot(&snap, height),
            )),
            Err(e) => {
                tracing::debug!("snapshot for links: {e:#}");
                Ok((self.links_one_by_one(height).await?, Vec::new(), Vec::new()))
            }
        }
    }

    /// The old way, a call per link: only when the snapshot is not there.
    async fn links_one_by_one(&self, height: u32) -> Result<Vec<LinkBox>> {
        let doc = self.call("DOM.getDocument", json!({ "depth": 0 })).await?;
        let root = doc["root"]["nodeId"].as_i64().context("no document node")?;
        let found = self
            .call(
                "DOM.querySelectorAll",
                json!({ "nodeId": root, "selector": "a[href]" }),
            )
            .await?;
        let ids: Vec<i64> = found["nodeIds"]
            .as_array()
            .map(|l| l.iter().filter_map(Value::as_i64).take(MAX_LINKS).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for id in ids {
            let attrs = self
                .call("DOM.getAttributes", json!({ "nodeId": id }))
                .await?;
            let list = attrs["attributes"].as_array().cloned().unwrap_or_default();
            let href = list
                .chunks(2)
                .find(|kv| {
                    kv[0]
                        .as_str()
                        .is_some_and(|k| k.eq_ignore_ascii_case("href"))
                })
                .and_then(|kv| kv.get(1))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            if href.is_empty() || href.len() > 2048 {
                continue;
            }
            // hidden links have no box, that is fine
            let Ok(model) = self.call("DOM.getBoxModel", json!({ "nodeId": id })).await else {
                continue;
            };
            let quad = model["model"]["border"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if let Some((x, y, w, h)) = quad_box(&quad)
                && y < height as f32
            {
                out.push(LinkBox {
                    x,
                    y,
                    w,
                    h,
                    url: href,
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod live {
    use super::*;

    /// Needs Edge or Chrome on the machine: cargo test -p session -- --ignored
    #[tokio::test]
    #[ignore]
    async fn pdf_has_a_big_picture() {
        // a tall picture like a long mail at print size: PDF_TEST_PNG=<png> PDF_TEST_OUT=<pdf>
        let (Ok(png), Ok(out)) = (std::env::var("PDF_TEST_PNG"), std::env::var("PDF_TEST_OUT"))
        else {
            return;
        };
        // a whole print page when PDF_TEST_PNG ends on .html
        let html = if png.ends_with(".html") {
            std::fs::read_to_string(png).unwrap()
        } else {
            let bytes = std::fs::read(png).unwrap();
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            format!(
                "<html><body><h1>big</h1><img style='width:100%' src='data:image/png;base64,{b64}'></body></html>"
            )
        };
        let r = Renderer::start(None, false).await.unwrap();
        let pdf = r.print_pdf(&html).await.unwrap();
        std::fs::write(out, pdf).unwrap();
    }

    #[tokio::test]
    #[ignore]
    async fn draws_html_with_links_and_no_network() {
        let r = Renderer::start(None, false).await.unwrap();
        let html = "<html><body style='font-family:sans-serif'><h1>Hi</h1>\
            <table width=600 bgcolor='#ffe0c0'><tr><td>cell</td></tr></table>\
            <a href='https://example.com/x'>link</a><img src='https://example.com/t.gif'>\
            <script>document.body.innerHTML='ran'</script></body></html>";
        let opts = RenderOptions {
            width: 800,
            scale: 1.0,
            allow_remote: false,
            dark: false,
            dark_bg: DARK_PAGE,
        };
        let out = r.render(html, opts).await.unwrap();
        assert!(out.png.starts_with(b"\x89PNG"));
        assert_eq!(out.width, 800);
        assert_eq!(out.links.len(), 1, "{:?}", out.links);
        assert_eq!(out.links[0].url, "https://example.com/x");
        // the text pieces for selecting, in reading order
        let words: Vec<&str> = out.text.iter().map(|t| t.text.trim()).collect();
        assert_eq!(words, vec!["Hi", "cell", "link"], "{:?}", out.text);
        std::fs::write(
            std::env::temp_dir().join("kopermail-render-test.png"),
            &out.png,
        )
        .unwrap();
    }
}

#[cfg(test)]
mod live_network {
    use super::*;

    /// Nothing may reach a local listener, not from a picture, a preconnect or css.
    /// Needs Edge or Chrome: cargo test -p session -- --ignored
    #[tokio::test]
    #[ignore]
    async fn mail_cannot_reach_this_machine() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while listener.accept().await.is_ok() {
                h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let html = format!(
            "<link rel=preconnect href='http://127.0.0.1:{port}'><link rel=dns-prefetch href='http://127.0.0.1:{port}'>\
             <link rel=stylesheet href='http://127.0.0.1:{port}/s.css'><div style=\"background:url(http://127.0.0.1:{port}/b.png)\">x</div>\
             <img src='http://127.0.0.1:{port}/p.png'><img src='http://localhost:{port}/q.png'>"
        );
        for online in [false, true] {
            let r = Renderer::start(None, online).await.unwrap();
            let opts = RenderOptions {
                width: 600,
                scale: 1.0,
                allow_remote: online,
                dark: false,
                dark_bg: DARK_PAGE,
            };
            r.render(&html, opts).await.unwrap();
            tokio::time::sleep(Duration::from_millis(800)).await;
            assert_eq!(
                hits.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "online={online}"
            );
        }
    }
}
