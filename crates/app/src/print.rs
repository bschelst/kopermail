// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Print and Save as PDF, of a mail and of the statistics. The html of a mail never goes
//! to a browser: the app draws the mail itself (the same way as the reader) and the
//! print page only has an escaped header with that picture under it. Print opens the
//! page with the system so its browser shows the print dialog; the pdf comes from the
//! render browser the app already has.

use std::future::Future;
use std::path::PathBuf;

use base64::Engine as _;
use gpui::Context;
use outlook_core::{MessageBody, MessageSummary};
use session::{RenderOptions, SessionHandle};

use crate::mail_view::{NoBrowser, SharedRenderer, draw, page_of, pdf_of};
use crate::state::{Shell, View};

/// css px of the mail on paper, about the width of A4 less the margins
const PRINT_WIDTH: u32 = 760;
/// device pixels per css px, sharp on a printer
const PRINT_SCALE: f32 = 2.0;
pub(crate) const DIALOG_SCRIPT: &str =
    "<script>window.onload=function(){window.print()}</script>";
const CUT_LINE: &str = "The mail is longer than this print, see the rest in Kopermail";
const NO_BROWSER: &str = "Save as PDF needs Edge, Chrome or Chromium; Print still works";
/// a file name longer then this is cut
const NAME_MAX_CHARS: usize = 100;

pub(crate) fn esc(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The lines above the mail on paper.
pub(crate) struct Header {
    pub subject: String,
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    /// unix seconds
    pub sent: i64,
}

impl Header {
    pub(crate) fn of(m: &MessageSummary, b: &MessageBody) -> Self {
        Self {
            subject: m.subject.clone(),
            from: if b.from.is_empty() {
                m.from.clone()
            } else {
                b.from.clone()
            },
            to: b.to.clone(),
            cc: b.cc.clone(),
            sent: m.received,
        }
    }
}

/// The mail itself on the page.
pub(crate) enum Body {
    /// drawn by the app; `cut` when the mail was longer then the drawing can be
    Picture { png: Vec<u8>, cut: bool },
    /// a plain text mail, or one that could not be drawn
    Text(String),
}

const STYLE: &str = "@page{margin:15mm}\
    body{font:14px/1.5 sans-serif;margin:0 auto;max-width:760px;color:#111;background:#fff}\
    h1{font-size:20px;margin:0 0 8px}\
    table.head{border-collapse:collapse;margin-bottom:12px}\
    table.head th{text-align:left;padding:0 1em 0 0;vertical-align:top;color:#555;font-weight:600}\
    table.head td{vertical-align:top}\
    .mail{border-top:1px solid #ccc;padding-top:12px}\
    img.mail-picture{display:block;width:100%;height:auto;break-inside:avoid;page-break-inside:avoid}\
    pre{white-space:pre-wrap;font:inherit;margin:0}\
    p.cut{color:#555;font-style:italic;border-top:1px dashed #aaa;padding-top:8px}";

/// Print size of the mail picture: 760 css px wide at scale 2, so 2 pixels a css px.
/// An A4 page (15 mm margins) holds about 1120 css px of it; the first page also has
/// the header.
const FIRST_SLICE_PX: u32 = 850 * 2;
const SLICE_PX: u32 = 1050 * 2;
/// how far up a cut may move to find an empty row between two lines
const LOOK_BACK_PX: u32 = 300 * 2;

/// The drawn mail in pieces that each fit a page, cut on an empty row (no text cut in
/// half). One tall picture did not start on the first page, it left the page after the
/// header empty and the browser cut it through the lines.
fn slices(png: &[u8]) -> Vec<Vec<u8>> {
    let Ok(img) = image::load_from_memory_with_format(png, image::ImageFormat::Png) else {
        return vec![png.to_vec()];
    };
    let img = img.to_rgba8();
    let (w, h) = img.dimensions();
    let cuts = cut_rows(h, FIRST_SLICE_PX, SLICE_PX, LOOK_BACK_PX, |y| {
        let first = img.get_pixel(0, y);
        (0..w).all(|x| near(img.get_pixel(x, y), first))
    });
    // one cut is already two pieces (a mail of one to two pages)
    if cuts.is_empty() {
        return vec![png.to_vec()];
    }
    let mut out = Vec::new();
    let mut top = 0;
    for &bottom in cuts.iter().chain(std::iter::once(&h)) {
        if bottom <= top {
            continue;
        }
        let part = image::imageops::crop_imm(&img, 0, top, w, bottom - top).to_image();
        let mut bytes = std::io::Cursor::new(Vec::new());
        if part.write_to(&mut bytes, image::ImageFormat::Png).is_err() {
            return vec![png.to_vec()];
        }
        out.push(bytes.into_inner());
        top = bottom;
    }
    out
}

fn near(a: &image::Rgba<u8>, b: &image::Rgba<u8>) -> bool {
    a.0.iter().zip(b.0.iter()).all(|(x, y)| x.abs_diff(*y) <= 6)
}

/// Where to cut a picture `h` high: about every `step` (the first one at `first`), moved
/// up to an empty row when there is one within `back`, else right at the step.
fn cut_rows(h: u32, first: u32, step: u32, back: u32, empty: impl Fn(u32) -> bool) -> Vec<u32> {
    let mut cuts = Vec::new();
    let mut want = first;
    while want < h {
        let low = want.saturating_sub(back).max(cuts.last().copied().unwrap_or(0) + 1);
        let at = (low..=want).rev().find(|&y| empty(y)).unwrap_or(want);
        cuts.push(at);
        want = at + step;
    }
    cuts
}

/// The whole print page: only escaped text and the picture as data, nothing of the
/// html of the mail. `dialog` adds the script for the print dialog of the browser.
pub(crate) fn page(h: &Header, body: &Body, dialog: bool) -> String {
    let when = chrono::DateTime::from_timestamp(h.sent, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%A %-d %B %Y %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let row = |k: &str, v: &str| {
        if v.trim().is_empty() {
            String::new()
        } else {
            format!("<tr><th>{k}</th><td>{}</td></tr>", esc(v))
        }
    };
    let mail = match body {
        Body::Picture { png, cut } => format!(
            "{}{}",
            slices(png)
                .iter()
                .map(|p| format!(
                    "<img class=\"mail-picture\" alt=\"\" src=\"data:image/png;base64,{}\">",
                    base64::engine::general_purpose::STANDARD.encode(p)
                ))
                .collect::<String>(),
            if *cut {
                format!("<p class=\"cut\">{CUT_LINE}</p>")
            } else {
                String::new()
            }
        ),
        Body::Text(t) => format!("<pre>{}</pre>", esc(t)),
    };
    let subject = if h.subject.trim().is_empty() {
        "(no subject)".to_owned()
    } else {
        esc(&h.subject)
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{subject}</title>\
         <style>{STYLE}</style></head><body><h1>{subject}</h1>\
         <table class=\"head\">{}{}{}{}</table><div class=\"mail\">{mail}</div>{}</body></html>",
        row("From", &h.from),
        row("To", &h.to.join("; ")),
        row("Cc", &h.cc.join("; ")),
        row("Sent", &when),
        if dialog { DIALOG_SCRIPT } else { "" },
    )
}

/// A file name from a subject: no characters that some system does not allow, not too
/// long, never empty. `ext` without the dot.
pub(crate) fn file_name(subject: &str, ext: &str) -> String {
    let cleaned: String = subject
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = joined.chars().take(NAME_MAX_CHARS).collect();
    // windows does not like a dot or space at the end, a leading dot hides the file
    let stem = short.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let reserved = {
        let up = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
        matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((up.starts_with("COM") || up.starts_with("LPT"))
                && up.len() == 4
                && up.ends_with(|c: char| c.is_ascii_digit()))
    };
    let stem = match stem {
        "" => "mail".to_owned(),
        s if reserved => format!("{s}_"),
        s => s.to_owned(),
    };
    format!("{stem}.{ext}")
}

/// Write a print page in the print folder of the cache, the next print replaces it.
pub(crate) fn write_print_file(name: &str, page: &str) -> Result<PathBuf, String> {
    let dir = settings::project_dirs()
        .map_err(|e| e.to_string())?
        .cache_dir()
        .join("print");
    let path = dir.join(name);
    std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&path, page))
        .map_err(|e| e.to_string())?;
    Ok(path)
}

/// The mail as the app draws it, at print width. Plain text stays text; when drawing
/// fails the text goes on paper too. Logs no content.
async fn mail_body(
    cell: SharedRenderer,
    browser: Option<PathBuf>,
    handle: Option<SessionHandle>,
    body: MessageBody,
    allow_remote: bool,
) -> Body {
    if body.html.as_deref().is_none_or(|h| h.trim().is_empty()) {
        return Body::Text(body.text);
    }
    let html = page_of(&body, handle.as_ref(), None).await;
    let opts = RenderOptions {
        width: PRINT_WIDTH,
        scale: PRINT_SCALE,
        allow_remote,
    };
    match draw(cell, browser, html, opts).await {
        Ok(m) if !m.png.is_empty() => Body::Picture {
            png: m.png,
            cut: m.cut,
        },
        Ok(_) => Body::Text(body.text),
        Err(e) => {
            tracing::info!("mail for print not drawn, it goes as text: {e:#}");
            Body::Text(body.text)
        }
    }
}

impl Shell {
    /// Ctrl+P: the statistics when they are open, else the open mail.
    pub(crate) fn print_shortcut(&mut self, cx: &mut Context<Self>) {
        match self.view {
            View::Stats => self.print_stats(cx),
            View::Mail => self.print_mail(cx),
            _ => {}
        }
    }

    /// Remote pictures like the reader shows this mail: what it has drawn now, else
    /// the same rule it uses.
    pub(crate) fn reader_allows_remote(&self, id: &str) -> bool {
        if let Some((k, allow)) = &self.mail_view.key
            && k == id
        {
            return *allow;
        }
        (self.settings.mail.load_remote_images && !self.in_junk(id)) || self.sender_trusted(id)
    }

    fn open_mail(&mut self) -> Option<(MessageSummary, MessageBody, bool)> {
        let (Some(m), Some(b)) = (self.selected().cloned(), self.body.clone()) else {
            self.notice = Some("Open a mail first, then print it".into());
            return None;
        };
        if b.id != m.id {
            self.notice = Some("The mail is still loading, try again".into());
            return None;
        }
        let allow = self.reader_allows_remote(&m.id);
        Some((m, b, allow))
    }

    /// Print the open mail of the main window.
    pub fn print_mail(&mut self, cx: &mut Context<Self>) {
        if let Some((m, b, allow)) = self.open_mail() {
            self.print_message(m, b, allow, cx);
        }
    }

    /// Save as PDF of the open mail of the main window.
    pub fn save_mail_pdf(&mut self, cx: &mut Context<Self>) {
        if let Some((m, b, allow)) = self.open_mail() {
            self.save_message_pdf(m, b, allow, cx);
        }
    }

    fn print_page_job(
        &self,
        m: MessageSummary,
        b: MessageBody,
        allow: bool,
        dialog: bool,
    ) -> impl Future<Output = String> + Send + 'static {
        let (cell, browser, handle) = (
            self.renderer.clone(),
            self.settings.general.browser.clone(),
            self.handle.clone(),
        );
        // the paper copy has no spy pixels either, also from a mail window
        let no_trackers = self.settings.privacy.block_trackers;
        async move {
            let b = crate::mail_view::tracker_free(b, no_trackers).0;
            let head = Header::of(&m, &b);
            let body = mail_body(cell, browser, handle, b, allow).await;
            page(&head, &body, dialog)
        }
    }

    /// Draw the mail, write the print page and open it; the browser shows its print
    /// dialog. Also from a mail window, with its own mail.
    pub(crate) fn print_message(
        &mut self,
        m: MessageSummary,
        b: MessageBody,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some("Getting the mail ready to print...".into());
        let job = self.print_page_job(m, b, allow, true);
        let task = self.rt.spawn(async move {
            let page = job.await;
            tokio::task::spawn_blocking(move || write_print_file("mail.html", &page))
                .await
                .map_err(|e| e.to_string())?
        });
        cx.spawn(async move |this, cx| {
            let written = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                match written {
                    Ok(path) => {
                        s.notice = None;
                        // the system opens the .html with the browser, also on windows
                        cx.open_with_system(&path);
                    }
                    Err(e) => s.notice = Some(format!("Cannot print: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask where, then the mail as a pdf there.
    pub(crate) fn save_message_pdf(
        &mut self,
        m: MessageSummary,
        b: MessageBody,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        let name = file_name(&m.subject, "pdf");
        let job = self.print_page_job(m, b, allow, false);
        self.save_pdf(name, job, cx);
    }

    /// Ask where to save `name`, then make the pdf of the page `page` gives and write it.
    pub(crate) fn save_pdf(
        &mut self,
        name: String,
        page: impl Future<Output = String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let browser = self.settings.general.browser.clone();
        // before the dialog: without a browser there is nothing to ask
        if session::find_browser(browser.as_deref()).is_none() {
            self.notice = Some(NO_BROWSER.into());
            cx.notify();
            return;
        }
        let dir = self.download_dir();
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        let (rt, cell) = (self.rt.clone(), self.renderer.clone());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let path = if path.extension().is_some() {
                path
            } else {
                path.with_extension("pdf")
            };
            let _ = this.update(cx, |s, cx| {
                s.notice = Some("Making the PDF...".into());
                cx.notify();
            });
            let to = path.clone();
            let task = rt.spawn(async move {
                let html = page.await;
                let pdf = pdf_of(cell, browser, html).await?;
                tokio::task::spawn_blocking(move || std::fs::write(&to, pdf)).await??;
                anyhow::Ok(())
            });
            let done = match task.await {
                Ok(r) => r,
                Err(e) => Err(e.into()),
            };
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match done {
                    Ok(()) => format!("Saved to {}", path.display()),
                    Err(e) if e.is::<NoBrowser>() => NO_BROWSER.into(),
                    Err(e) => {
                        tracing::warn!("pdf not made: {e:#}");
                        format!("Could not save the PDF: {e}")
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_land_on_empty_rows_and_never_in_text() {
        // text lines of 30 rows with 10 empty rows between them
        let empty = |y: u32| y % 40 >= 30;
        let cuts = cut_rows(10_000, 1700, 2100, 600, empty);
        assert!(!cuts.is_empty());
        assert!(cuts.iter().all(|&c| empty(c)));
        assert!(cuts.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] <= 2100));
        assert!(cuts[0] <= 1700);
    }

    #[test]
    fn a_picture_without_gaps_is_cut_at_the_step() {
        let cuts = cut_rows(5000, 1700, 2100, 600, |_| false);
        assert_eq!(cuts, vec![1700, 3800]);
    }

    /// PRINT_PNG=<drawn mail png> PRINT_PAGE_OUT=<html>: a print page of a big mail
    #[test]
    #[ignore]
    fn page_of_a_big_picture() {
        let (Ok(png), Ok(out)) = (std::env::var("PRINT_PNG"), std::env::var("PRINT_PAGE_OUT"))
        else {
            return;
        };
        let h = Header {
            subject: "A long mail".into(),
            from: "Someone <someone@example.com>".into(),
            to: vec!["you@example.com".into()],
            cc: Vec::new(),
            sent: 0,
        };
        let body = Body::Picture { png: std::fs::read(png).unwrap(), cut: false };
        std::fs::write(out, page(&h, &body, false)).unwrap();
    }

    #[test]
    fn a_mail_with_one_cut_gives_two_pieces() {
        // text bands with empty rows between, 2000 rows: one cut near 1700
        let img = image::RgbaImage::from_fn(40, 2000, |_, y| {
            if y % 40 < 30 {
                image::Rgba([0, 0, 0, 255])
            } else {
                image::Rgba([255, 255, 255, 255])
            }
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let parts = slices(&png.into_inner());
        assert_eq!(parts.len(), 2);
        let height = |p: &Vec<u8>| image::load_from_memory(p).unwrap().height();
        assert_eq!(parts.iter().map(height).sum::<u32>(), 2000);
    }

    #[test]
    fn a_short_mail_stays_one_piece() {
        assert!(cut_rows(1200, 1700, 2100, 600, |_| true).is_empty());
    }

    fn head() -> Header {
        Header {
            subject: "<b>Q3</b> & \"more\"".into(),
            from: "Eve <eve@example.com>".into(),
            to: vec!["<script>alert(1)</script>".into()],
            cc: vec![],
            sent: 1_700_000_000,
        }
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Re: plan / Q3?", "pdf"), "Re plan Q3.pdf");
        assert_eq!(file_name("  ", "pdf"), "mail.pdf");
        assert_eq!(file_name("...", "pdf"), "mail.pdf");
        assert_eq!(file_name("a\u{0}b\nc\t<d>|\"e*", "pdf"), "a b c d e.pdf");
        assert_eq!(file_name("..hidden.", "pdf"), "hidden.pdf");
        assert_eq!(file_name("con", "pdf"), "con_.pdf");
        assert_eq!(file_name("COM1", "pdf"), "COM1_.pdf");
        assert_eq!(file_name("Combined plan", "pdf"), "Combined plan.pdf");
        let long = "x".repeat(500);
        assert_eq!(file_name(&long, "pdf").chars().count(), NAME_MAX_CHARS + 4);
        assert_eq!(file_name("Größe café", "pdf"), "Größe café.pdf");
    }

    #[test]
    fn the_header_is_escaped() {
        let p = page(&head(), &Body::Text("x".into()), false);
        assert!(p.contains("&lt;b&gt;Q3&lt;/b&gt; &amp; &quot;more&quot;"));
        assert!(p.contains("Eve &lt;eve@example.com&gt;"));
        assert!(p.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!p.contains("<script>alert"));
        assert!(!p.contains("<b>Q3"));
        // no cc, no empty row
        assert!(!p.contains("<th>Cc</th>"));
        assert!(!p.contains("<script"));
        assert!(page(&head(), &Body::Text(String::new()), true).contains(DIALOG_SCRIPT));
    }

    #[test]
    fn no_mail_html_reaches_the_page() {
        let html = "<html><body><script>steal()</script><form action=\"https://evil.example\">\
                    <img src=\"https://track.example/p.gif\"><table bgcolor=red></table></body></html>";
        let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        let p = page(
            &head(),
            &Body::Picture {
                png: png.clone(),
                cut: false,
            },
            false,
        );
        for bad in ["steal()", "<form", "evil.example", "track.example", "bgcolor", "<script"] {
            assert!(!p.contains(bad), "{bad} is in the page");
        }
        let data = format!(
            "src=\"data:image/png;base64,{}\"",
            base64::engine::general_purpose::STANDARD.encode(&png)
        );
        assert!(p.contains(&data));
        // the only picture is the drawn mail, nothing else loads
        assert_eq!(p.matches("<img").count(), 1);
        assert!(!p.contains("http"));
        assert!(!p.contains(CUT_LINE));
        // the text of a mail is escaped too
        let t = page(&head(), &Body::Text(html.into()), false);
        assert!(!t.contains("<script>steal"));
        assert!(!t.contains("<form"));
        assert!(t.contains("&lt;form action="));
    }

    /// The demo mail and the demo statistics through the real drawing and pdf path, into
    /// $PRINT_OUT (a dir), to look at them. Needs Edge or Chrome:
    /// `PRINT_OUT=/tmp/p cargo test -p app demo_print_and_pdf -- --ignored`
    #[test]
    #[ignore]
    fn demo_print_and_pdf() {
        let Ok(out) = std::env::var("PRINT_OUT") else { return };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).expect("out dir");
        let m = MessageSummary {
            id: "demo-0".into(),
            subject: "Planning for next sprint".into(),
            from: "Team Lead".into(),
            from_address: "lead@example.com".into(),
            preview: "Hi all, attached is the draft plan for next sprint.".into(),
            received: 1_700_000_000,
            ..MessageSummary::default()
        };
        let b = crate::demo::body_for(&m);
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let cell = SharedRenderer::default();
        let head = Header::of(&m, &b);
        let body = rt.block_on(mail_body(cell.clone(), None, None, b, false));
        assert!(matches!(body, Body::Picture { .. }), "the mail was not drawn");
        std::fs::write(out.join("mail.html"), page(&head, &body, true)).expect("write");
        let pdf = rt
            .block_on(pdf_of(cell.clone(), None, page(&head, &body, false)))
            .expect("mail pdf");
        std::fs::write(out.join("mail.pdf"), pdf).expect("write");
        let stats = crate::stats::print::report_html(
            &crate::stats::demo::data(chrono::Local::now()),
            true,
            false,
        );
        let pdf = rt.block_on(pdf_of(cell.clone(), None, stats)).expect("stats pdf");
        std::fs::write(out.join("statistics.pdf"), pdf).expect("write");
        cell.shutdown();
    }

    #[test]
    fn a_cut_mail_says_so() {
        let p = page(
            &head(),
            &Body::Picture {
                png: vec![1],
                cut: true,
            },
            false,
        );
        assert!(p.contains(CUT_LINE));
    }
}
