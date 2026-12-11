// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Html mail drawn by a headless Edge/Chrome of its own, like outlook shows it. The mail
//! comes back as a picture plus the boxes of its links, so nothing of it runs in the app.
//! That browser has an empty throw-away profile and no scripts. The offline one has no
//! network at all (no names resolve, every connection goes to a dead proxy). The online
//! one, for "Show pictures", checks every request: public addresses only.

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
}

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
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    /// every letter has the same width (code, a log)
    pub mono: bool,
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

/// Does the html want anything from the internet (images, css)?
pub fn wants_remote(html: &str) -> bool {
    let l = html.to_ascii_lowercase();
    [
        "src=\"http",
        "src='http",
        "src=http",
        "url(http",
        "url('http",
        "url(\"http",
        "background=\"http",
    ]
    .iter()
    .any(|p| l.contains(p))
}

/// The four corners of a box model quad to x, y, w, h.
fn quad_box(q: &[Value]) -> Option<(f32, f32, f32, f32)> {
    let n: Vec<f32> = q
        .iter()
        .filter_map(Value::as_f64)
        .map(|v| v as f32)
        .collect();
    if n.len() < 8 {
        return None;
    }
    let xs = [n[0], n[2], n[4], n[6]];
    let ys = [n[1], n[3], n[5], n[7]];
    let (x0, x1) = (
        xs.iter().cloned().fold(f32::MAX, f32::min),
        xs.iter().cloned().fold(f32::MIN, f32::max),
    );
    let (y0, y1) = (
        ys.iter().cloned().fold(f32::MAX, f32::min),
        ys.iter().cloned().fold(f32::MIN, f32::max),
    );
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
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
        let width = opts.width.clamp(320, 2000);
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

    /// A page the app made itself (the print page) to a pdf on A4. Same page, same rules
    /// as a mail: no scripts, nothing from the network. Waits on a drawing like `render`.
    pub async fn print_pdf(&self, html: &str) -> Result<Vec<u8>> {
        if html.len() > MAX_PRINT_HTML {
            bail!("the page is too big for a pdf");
        }
        let _one_at_a_time = self.busy.lock().await;
        self.call("Network.setBlockedURLs", json!({ "urls": BLOCK_ALL }))
            .await?;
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
                json!({ "computedStyles": ["font-family"] }),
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

/// The links out of a DOMSnapshot: nodes have a name and attributes as string indexes,
/// the layout lists the boxes by node index.
fn links_from_snapshot(snap: &Value, height: u32) -> Vec<LinkBox> {
    let strings: Vec<&str> = snap["strings"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap_or_default()).collect())
        .unwrap_or_default();
    let text = |v: &Value| -> &str {
        v.as_u64()
            .and_then(|i| strings.get(i as usize).copied())
            .unwrap_or_default()
    };
    let Some(doc) = snap["documents"].as_array().and_then(|d| d.first()) else {
        return Vec::new();
    };
    let names = doc["nodes"]["nodeName"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let attrs = doc["nodes"]["attributes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // node index -> href, only for <a href>
    let mut href_of = std::collections::HashMap::new();
    for (i, name) in names.iter().enumerate() {
        if !text(name).eq_ignore_ascii_case("a") {
            continue;
        }
        let list = attrs
            .get(i)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let href = list
            .chunks(2)
            .find(|kv| text(&kv[0]).eq_ignore_ascii_case("href"))
            .and_then(|kv| kv.get(1))
            .map(|v| text(v).trim().to_owned())
            .unwrap_or_default();
        if !href.is_empty() && href.len() <= 2048 {
            href_of.insert(i as u64, href);
        }
    }
    let layout = &doc["layout"];
    let nodes = layout["nodeIndex"].as_array().cloned().unwrap_or_default();
    let bounds = layout["bounds"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (n, b) in nodes.iter().zip(bounds.iter()) {
        let Some(href) = n.as_u64().and_then(|n| href_of.get(&n)) else {
            continue;
        };
        let f = |k: usize| b.get(k).and_then(Value::as_f64).unwrap_or(0.) as f32;
        let (x, y, w, h) = (f(0), f(1), f(2), f(3));
        if w > 0. && h > 0. && y < height as f32 && x.is_finite() && y.is_finite() {
            out.push(LinkBox {
                x,
                y,
                w,
                h,
                url: href.clone(),
            });
            if out.len() >= MAX_LINKS {
                break;
            }
        }
    }
    out
}

/// The <img> boxes out of a DOMSnapshot, in document order. Same tables as the links:
/// node names are string indexes, the layout lists boxes by node index.
fn pictures_from_snapshot(snap: &Value, height: u32) -> Vec<PictureBox> {
    let strings: Vec<&str> = snap["strings"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap_or_default()).collect())
        .unwrap_or_default();
    let Some(doc) = snap["documents"].as_array().and_then(|d| d.first()) else {
        return Vec::new();
    };
    let names = doc["nodes"]["nodeName"].as_array().cloned().unwrap_or_default();
    let is_img = |n: u64| {
        names
            .get(n as usize)
            .and_then(Value::as_u64)
            .and_then(|i| strings.get(i as usize))
            .is_some_and(|s| s.eq_ignore_ascii_case("img"))
    };
    let layout = &doc["layout"];
    let nodes = layout["nodeIndex"].as_array().cloned().unwrap_or_default();
    let bounds = layout["bounds"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (n, b) in nodes.iter().zip(bounds.iter()) {
        if !n.as_u64().is_some_and(is_img) {
            continue;
        }
        let f = |k: usize| b.get(k).and_then(Value::as_f64).unwrap_or(0.) as f32;
        let (x, y, w, h) = (f(0), f(1), f(2), f(3));
        let fine = [x, y, w, h].iter().all(|v| v.is_finite());
        if fine && w > 0. && h > 0. && y < height as f32 {
            out.push(PictureBox { x, y, w, h });
            if out.len() >= MAX_PICTURES {
                break;
            }
        }
    }
    out
}

/// Is the first font of a font-family one where every letter is equally wide?
fn is_mono(family: &str) -> bool {
    let first = family.split(',').next().unwrap_or_default().to_ascii_lowercase();
    ["mono", "courier", "consolas", "menlo", "lucida console", "cascadia", "fixed"]
        .iter()
        .any(|m| first.contains(m))
}

/// The text pieces of a DOMSnapshot: textBoxes point to a layout node (its text) with a
/// start and a length, and have their own box. In document order already.
fn text_from_snapshot(snap: &Value, height: u32) -> Vec<TextBox> {
    let strings: Vec<&str> = snap["strings"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap_or_default()).collect())
        .unwrap_or_default();
    let Some(doc) = snap["documents"].as_array().and_then(|d| d.first()) else {
        return Vec::new();
    };
    let layout_text = doc["layout"]["text"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let styles = doc["layout"]["styles"].as_array().cloned().unwrap_or_default();
    // the one style we ask is the font
    let mono_at = |layout: usize| {
        styles
            .get(layout)
            .and_then(|s| s.get(0))
            .and_then(Value::as_u64)
            .and_then(|i| strings.get(i as usize))
            .is_some_and(|f| is_mono(f))
    };
    let tb = &doc["textBoxes"];
    let idx = tb["layoutIndex"].as_array().cloned().unwrap_or_default();
    let bounds = tb["bounds"].as_array().cloned().unwrap_or_default();
    let starts = tb["start"].as_array().cloned().unwrap_or_default();
    let lens = tb["length"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    // one text node has many boxes: its utf-16 form is made once, not once per box
    let mut units_of: std::collections::HashMap<usize, Vec<u16>> = std::collections::HashMap::new();
    for (i, li) in idx.iter().enumerate() {
        let Some(si) = li
            .as_u64()
            .and_then(|l| layout_text.get(l as usize))
            .and_then(Value::as_i64)
            .and_then(|s| usize::try_from(s).ok())
        else {
            continue;
        };
        let Some(full) = strings.get(si) else {
            continue;
        };
        let start = starts.get(i).and_then(Value::as_u64).unwrap_or(0) as usize;
        let len = lens.get(i).and_then(Value::as_u64).unwrap_or(0) as usize;
        // start and length count utf-16 units in chromium
        let units = units_of
            .entry(si)
            .or_insert_with(|| full.encode_utf16().collect());
        let Some(part) = units.get(start..start.saturating_add(len).min(units.len())) else {
            continue;
        };
        let text = String::from_utf16_lossy(part);
        if text.trim().is_empty() {
            continue;
        }
        let b = bounds.get(i).cloned().unwrap_or_default();
        let f = |k: usize| b.get(k).and_then(Value::as_f64).unwrap_or(0.) as f32;
        let (x, y, w, h) = (f(0), f(1), f(2), f(3));
        if w > 0. && h > 0. && y < height as f32 {
            let mono = li.as_u64().is_some_and(|l| mono_at(l as usize));
            out.push(TextBox { x, y, w, h, text, mono });
            if out.len() >= MAX_TEXT_BOXES {
                break;
            }
        }
    }
    out
}

/// Link hints open connections without a request the Fetch check would see (a
/// preconnect is only a tcp connect). They have no use in a mail, so they go.
/// The html cut before a row, block or line break after about TRIM_AT bytes, and
/// whether it was cut. The browser closes the open tags itself.
fn trim_for_shot(html: &str, trim_at: usize) -> (&str, bool) {
    if html.len() <= trim_at {
        return (html, false);
    }
    let mut end = trim_at;
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let head = html[..end].to_ascii_lowercase();
    let at = ["<tr", "<div", "<p", "<li", "<br", "<table"]
        .iter()
        .filter_map(|t| head.rfind(t))
        .max()
        .filter(|&i| i > trim_at / 2);
    match at {
        Some(i) => (&html[..i], true),
        // no good place in the second half (one huge picture): all of it
        None => (html, false),
    }
}

fn strip_hints(html: &str) -> String {
    const HINTS: [&str; 6] = [
        "dns-prefetch",
        "preconnect",
        "prefetch",
        "prerender",
        "modulepreload",
        "preload",
    ];
    let mut out = html.to_owned();
    for h in HINTS {
        let lower = out.to_ascii_lowercase();
        if !lower.contains(h) {
            continue;
        }
        let mut next = String::with_capacity(out.len());
        let mut last = 0;
        for (i, _) in lower.match_indices(h) {
            if i < last {
                continue;
            }
            next.push_str(&out[last..i]);
            next.push_str("x-blocked");
            last = i + h.len();
        }
        next.push_str(&out[last..]);
        out = next;
    }
    out
}

/// Is this an address on the internet, not this machine or the local network?
pub(crate) fn public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || v.is_documentation()
                || o[0] == 0
                // shared address space (carrier nat) 100.64.0.0/10
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                // benchmarking 198.18.0.0/15
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                // ietf protocol assignments 192.0.0.0/24
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                // reserved 240.0.0.0/4, broadcast is in there to
                || o[0] >= 240)
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            if let Some(v4) = embedded_v4(v) {
                return public_ip(IpAddr::V4(v4));
            }
            let seg = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                // unique local fc00::/7 and link local fe80::/10
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                // old site local fec0::/10
                || (seg[0] & 0xffc0) == 0xfec0
                // teredo 2001::/32, tunnel can end anywhere so never trust it
                || (seg[0] == 0x2001 && seg[1] == 0)
                // documentation 2001:db8::/32 and 3fff::/20
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
                || (seg[0] & 0xfff0) == 0x3ff0
                // local use nat64 64:ff9b:1::/48, place of the v4 is not fixed
                || (seg[0] == 0x64 && seg[1] == 0xff9b && seg[2] == 1))
        }
    }
}

/// The ipv4 address that sits inside a v6 one, for the forms where it is on a fixed
/// place: v4 compatible ::a.b.c.d, nat64 64:ff9b::/96 and 6to4 2002::/16.
fn embedded_v4(v: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let s = v.segments();
    let v4 = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        std::net::Ipv4Addr::new(a, b, c, d)
    };
    if s[..6].iter().all(|&x| x == 0) {
        // also :: and ::1, they become 0.0.0.x and the v4 check refuses them
        return Some(v4(s[6], s[7]));
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6].iter().all(|&x| x == 0) {
        return Some(v4(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        // 6to4, v4 is in bits 16..48
        return Some(v4(s[1], s[2]));
    }
    None
}

/// May the online renderer load this url? https and http to public hosts only. A name
/// is resolved first, a name that points into the local network is refused too.
async fn allowed(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    match u.scheme() {
        "data" | "blob" => return true,
        "http" | "https" => {}
        _ => return false,
    }
    let port = u.port_or_known_default().unwrap_or(443);
    match u.host() {
        Some(url::Host::Ipv4(ip)) => public_ip(ip.into()),
        Some(url::Host::Ipv6(ip)) => public_ip(ip.into()),
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            let local_name = d == "localhost"
                || [
                    ".localhost",
                    ".local",
                    ".lan",
                    ".internal",
                    ".home",
                    ".corp",
                ]
                .iter()
                .any(|s| d.ends_with(s))
                || !d.contains('.');
            if local_name {
                return false;
            }
            let lookup = tokio::time::timeout(
                Duration::from_secs(3),
                tokio::net::lookup_host((d.as_str(), port)),
            )
            .await;
            match lookup {
                Ok(Ok(addrs)) => {
                    let ips: Vec<_> = addrs.map(|a| a.ip()).collect();
                    !ips.is_empty() && ips.into_iter().all(public_ip)
                }
                _ => false,
            }
        }
        None => false,
    }
}

/// Only what draws the mail goes out: pictures, their css and fonts. No page loads
/// (a meta refresh to a other site), no beacons, fetches or pings.
fn wanted_type(resource_type: &str) -> bool {
    matches!(resource_type, "Image" | "Stylesheet" | "Font" | "Media")
}

/// Let a paused request go on, or stop it.
async fn decide(cdp: &Cdp, ev: crate::cdp::CdpEvent) {
    let Some(id) = ev.params["requestId"].as_str() else {
        return;
    };
    let url = ev.params["request"]["url"].as_str().unwrap_or_default();
    let kind = ev.params["resourceType"].as_str().unwrap_or_default();
    let session = ev.session_id.as_deref();
    let ok = wanted_type(kind) && allowed(url).await;
    let (method, params) = if ok {
        ("Fetch.continueRequest", json!({ "requestId": id }))
    } else {
        tracing::debug!("render request blocked");
        (
            "Fetch.failRequest",
            json!({ "requestId": id, "errorReason": "BlockedByClient" }),
        )
    };
    if let Err(e) = cdp.call(method, params, session).await {
        tracing::debug!("render request decision: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_mail_is_cut_before_a_row() {
        let small = "<p>hi</p>";
        assert_eq!(trim_for_shot(small, TRIM_AT), (small, false));
        let big = "<tr><td>row</td></tr>".repeat(TRIM_AT / 10);
        let (part, cut) = trim_for_shot(&big, TRIM_AT);
        assert!(cut && part.len() <= TRIM_AT && part.ends_with("</tr>"));
        // the quick look takes a lot less of the same mail
        let (quick, cut) = trim_for_shot(&big, QUICK_TRIM);
        assert!(cut && quick.len() <= QUICK_TRIM && quick.len() > QUICK_TRIM / 2);
        const { assert!(QUICK_TRIM < QUICK_FROM && QUICK_HEIGHT < MAX_HEIGHT) };
        // one long picture without a place to cut: kept whole
        let pic = format!(
            "<img src=\"data:image/png;base64,{}\">",
            "A".repeat(TRIM_AT + 10)
        );
        assert!(!trim_for_shot(&pic, TRIM_AT).1);
    }

    #[test]
    fn link_hints_go() {
        let h = strip_hints(
            "<link REL=preconnect href=x><link rel='dns-prefetch'><link rel=modulepreload>",
        );
        assert!(!h.to_ascii_lowercase().contains("preconnect"));
        assert!(!h.contains("prefetch") && !h.contains("preload"));
    }

    #[test]
    fn text_comes_from_the_snapshot() {
        let snap = json!({
            "strings": ["Hello world", "x", "\"Courier New\", Arial"],
            "documents": [{
                "nodes": {"nodeName": [], "attributes": []},
                "layout": {"nodeIndex": [], "bounds": [], "text": [0, -1], "styles": [[2], []]},
                "textBoxes": {
                    "layoutIndex": [0, 0, 1],
                    "bounds": [[10, 20, 40, 16], [10, 40, 40, 16], [0, 0, 5, 5]],
                    "start": [0, 6, 0],
                    "length": [6, 5, 1]
                }
            }]
        });
        let t = text_from_snapshot(&snap, 1000);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].text, "Hello ");
        assert_eq!(t[1].text, "world");
        assert_eq!(t[1].y, 40.);
        assert!(t[0].mono);
        assert!(!is_mono("Arial, monospace") && !is_mono(""));
    }

    #[test]
    fn pictures_come_from_the_snapshot() {
        let snap = json!({
            "strings": ["HTML", "IMG", "DIV", "img"],
            "documents": [{
                "nodes": { "nodeName": [0, 1, 2, 3] },
                "layout": {
                    "nodeIndex": [0, 1, 2, 3],
                    "bounds": [[0, 0, 800, 900], [10, 400, 300, 120], [0, 0, 5, 5], [1, 2, 0, 4]]
                }
            }]
        });
        // the <img>, not the div, and not the one of zero wide
        assert_eq!(
            pictures_from_snapshot(&snap, 1000),
            vec![PictureBox { x: 10., y: 400., w: 300., h: 120. }]
        );
        // below the drawn height it is cut
        assert!(pictures_from_snapshot(&snap, 300).is_empty());
        assert!(pictures_from_snapshot(&json!({}), 1000).is_empty());
    }

    #[test]
    fn links_come_from_one_snapshot() {
        let snap = json!({
            "strings": ["HTML", "A", "href", "https://x.org/a", "DIV", "title", "t"],
            "documents": [{
                "nodes": {
                    "nodeName": [0, 1, 4, 1],
                    "attributes": [[], [2, 3], [5, 6], [5, 6]]
                },
                "layout": {
                    "nodeIndex": [1, 2, 3],
                    "bounds": [[10, 20, 100, 16], [0, 0, 50, 50], [1, 2, 3, 4]]
                }
            }]
        });
        let links = links_from_snapshot(&snap, 1000);
        // only the <a> with an href, the second <a> has none
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://x.org/a");
        assert_eq!(
            (links[0].x, links[0].y, links[0].w, links[0].h),
            (10., 20., 100., 16.)
        );
        // below the drawn height it is cut
        assert!(links_from_snapshot(&snap, 10).is_empty());
    }

    #[test]
    fn only_picture_requests_go_out() {
        for t in ["Image", "Stylesheet", "Font", "Media"] {
            assert!(wanted_type(t), "{t}");
        }
        for t in [
            "Document",
            "Script",
            "XHR",
            "Fetch",
            "Ping",
            "WebSocket",
            "Other",
            "",
        ] {
            assert!(!wanted_type(t), "{t}");
        }
    }

    #[test]
    fn only_public_addresses() {
        let ip = |s: &str| public_ip(s.parse().unwrap());
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.1.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!ip(bad), "{bad}");
        }
        assert!(ip("8.8.8.8") && ip("2606:4700::1111"));
    }

    #[test]
    fn special_ranges_are_refused() {
        let ip = |s: &str| public_ip(s.parse().unwrap());
        for bad in [
            // ipv4
            "192.0.0.8",
            "240.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "198.19.255.255",
            "100.64.0.1",
            "100.127.255.255",
            "224.0.0.1",
            "239.255.255.250",
            // v4 compatible
            "::127.0.0.1",
            "::10.0.0.1",
            "::",
            // nat64 with a local v4
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::808:808",
            // 6to4 with a local v4
            "2002:7f00:1::",
            "2002:c0a8:101::1",
            // teredo and documentation
            "2001::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "2001:db8::1",
            "3fff::1",
            "fec0::1",
        ] {
            assert!(!ip(bad), "{bad}");
        }
        for good in [
            "1.1.1.1",
            "93.184.216.34",
            "2606:4700::1111",
            "2a00:1450:4001::200e",
            "64:ff9b::808:808",
            "2002:808:808::1",
        ] {
            assert!(ip(good), "{good}");
        }
    }

    #[tokio::test]
    async fn local_urls_are_refused() {
        for bad in [
            "http://192.168.1.1/cgi-bin/reboot",
            "http://169.254.169.254/latest",
            "http://[::1]:631/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://localhost:8080/",
            "http://printer/",
            "http://nas.local/",
            "file:///etc/passwd",
            "ftp://x.example/",
        ] {
            assert!(!allowed(bad).await, "{bad}");
        }
        assert!(allowed("data:image/png;base64,AA").await);
    }

    #[test]
    fn remote_content_is_seen() {
        assert!(wants_remote("<img SRC=\"https://t.example/p.gif\">"));
        assert!(wants_remote(
            "<td style=\"background:url(http://x/y.png)\">"
        ));
        assert!(!wants_remote(
            "<img src=\"data:image/png;base64,AA\"> <a href=\"https://x\">x</a>"
        ));
    }

    #[test]
    fn quads_become_boxes() {
        let q: Vec<Value> = [10., 20., 110., 20., 110., 40., 10., 40.]
            .iter()
            .map(|v| json!(v))
            .collect();
        assert_eq!(quad_box(&q), Some((10., 20., 100., 20.)));
        assert_eq!(quad_box(&q[..4]), None);
    }
}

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
