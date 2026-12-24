// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A signature imported from outlook ("exact"): nested tables, lines and pictures the
//! editor can not hold. In the editor it is one picture, drawn by the same renderer as
//! the reader, with the content id `km-sig-<key>@kopermail`. When the mail goes out that
//! picture is swapped for the real html, its pictures go along as inline attachments.
//! A draft keeps the drawn picture, so it opens again as it was, also when the
//! signature is gone from the settings by then (then the picture is what goes out).

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use mail::Attachment;
use settings::{EXACT_SIGNATURE_MARK, Signature, is_exact_signature};
use sha2::{Digest, Sha256};

/// drawn at twice the size, sharp on a hidpi screen
pub(crate) const SCALE: f32 = 2.0;
/// the width it is laid out in, a signature is smaller
const DRAW_WIDTH: u32 = 800;
/// cid of the drawn picture in the editor
const SIG_PREFIX: &str = "km-sig-";
/// cid of a picture of the signature when it goes out
const PIC_PREFIX: &str = "km-sigpic-";
const CID_HOST: &str = "@kopermail";
/// pixels lighter then this count as the white page around it
const WHITE: u8 = 248;
/// drawn signatures kept, one per signature in use is plenty
const KEEP_DRAWN: usize = 8;

/// The content id the drawn picture of this signature text gets.
pub(crate) fn cid_of(text: &str) -> String {
    format!("{SIG_PREFIX}{}{CID_HOST}", key_of(text))
}

/// The same short key for the same text.
fn key_of(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A picture of a normal (not exact) signature, see `editable_html`.
fn is_pic_cid(id: &str) -> bool {
    id.starts_with(PIC_PREFIX) && id.ends_with(CID_HOST)
}

/// A normal signature or template with data: pictures (a logo, an icon): those become
/// cid ones, so the editor shows them as pictures you can still type around. Their
/// attachments come from `editable_pics` of the same text.
pub(crate) fn editable_html(text: &str) -> std::borrow::Cow<'_, str> {
    if is_exact_signature(text) || !text.contains("src=\"data:") {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(data_to_cids(text, &format!("e{}", key_of(text))).0)
}

pub(crate) fn editable_pics(text: &str) -> Vec<Attachment> {
    if is_exact_signature(text) || !text.contains("src=\"data:") {
        return Vec::new();
    }
    data_to_cids(text, &format!("e{}", key_of(text))).1
}

/// A content id of a drawn exact signature.
pub(crate) fn is_sig_cid(id: &str) -> bool {
    id.starts_with(SIG_PREFIX) && id.ends_with(CID_HOST)
}

/// What goes in the editor for an exact signature: its drawn picture.
pub(crate) fn placeholder_html(text: &str) -> String {
    format!("<p><img src=\"cid:{}\"></p>", cid_of(text))
}

/// the html of the signature, without the mark
fn html_of(text: &str) -> &str {
    text.strip_prefix(EXACT_SIGNATURE_MARK).unwrap_or(text)
}

static DRAWN: Mutex<Vec<(String, Arc<Attachment>)>> = Mutex::new(Vec::new());

/// The signature drawn as a png attachment with its cid, None when it can not be drawn.
pub(crate) fn drawn(text: &str) -> Option<Arc<Attachment>> {
    let cid = cid_of(text);
    if let Ok(list) = DRAWN.lock()
        && let Some((_, a)) = list.iter().find(|(c, _)| *c == cid)
    {
        return Some(a.clone());
    }
    let png = match draw(html_of(text)) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("could not draw the signature: {e:#}");
            return None;
        }
    };
    let a = Arc::new(Attachment {
        name: "signature.png".into(),
        content_type: "image/png".into(),
        bytes: png,
        inline_id: Some(cid.clone()),
    });
    if let Ok(mut list) = DRAWN.lock() {
        list.retain(|(c, _)| *c != cid);
        list.push((cid, a.clone()));
        let over = list.len().saturating_sub(KEEP_DRAWN);
        list.drain(..over);
    }
    Some(a)
}

/// The html drawn, cut to what is on it (the white around goes), as png.
fn draw(html: &str) -> anyhow::Result<Vec<u8>> {
    // only for this picture: the drawing skips cell lines with collapsed borders and
    // cuts what runs out of a row that is too low, the room under it keeps that in view
    let html = html.replace("border-collapse:collapse", "border-collapse:separate");
    let page = format!(
        "<html><body style=\"margin:0;background:#fff\">{html}\
         <div style=\"height:400px\"></div></body></html>"
    );
    let r = htmldraw::draw(&page, DRAW_WIDTH, SCALE)?;
    let img = image::load_from_memory_with_format(&r.png, image::ImageFormat::Png)?.to_rgba8();
    let (w, h) = img.dimensions();
    let ink = |x: u32, y: u32| {
        let p = img.get_pixel(x, y).0;
        p[3] > 16 && (p[0] < WHITE || p[1] < WHITE || p[2] < WHITE)
    };
    let (mut right, mut bottom) = (0u32, 0u32);
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if ink(x, y) {
                any = true;
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
    }
    if !any {
        anyhow::bail!("the signature draws empty");
    }
    // a little room on the right and under it, the left and top stay as laid out
    let pad = SCALE as u32 * 2;
    let cw = (right + 1 + pad).min(w);
    let ch = (bottom + 1 + pad).min(h);
    let cut = image::imageops::crop_imm(&img, 0, 0, cw, ch).to_image();
    let mut out = Vec::new();
    cut.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)?;
    Ok(out)
}

/// The drawn picture of a signature text for an editor, with its cid.
pub(crate) fn picture(text: &str) -> Option<(String, crate::editor::layout::Picture)> {
    let a = drawn(text)?;
    Some((a.inline_id.clone()?, super::picture_of(&a)?))
}

/// The exact signature this cid was drawn from, among the saved ones.
pub(crate) fn find<'a>(cid: &str, sigs: &'a [Signature]) -> Option<&'a Signature> {
    sigs.iter()
        .filter(|s| is_exact_signature(&s.text))
        .find(|s| cid_of(&s.text) == cid)
}

/// The cids of drawn signatures in a html body.
fn sig_cids(body: &str) -> Vec<String> {
    cids_with(body, "cid:km-sig-")
        .into_iter()
        .filter(|i| is_sig_cid(i))
        .collect()
}

/// The cids in a html body that start with this (`cid:` included).
fn cids_with(body: &str, start: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find(start) {
        let after = &rest[i + 4..];
        let end = after
            .find(|c: char| c == '"' || c == '\'' || c == '>' || c.is_whitespace())
            .unwrap_or(after.len());
        let id = &after[..end];
        if !out.iter().any(|o| o == id) {
            out.push(id.to_owned());
        }
        rest = &after[end..];
    }
    out
}

/// Drawn pictures for the exact signatures in `ids` that have none yet in `atts`.
/// Gives the attachments it added, the editor needs their pictures too.
pub(crate) fn adopt<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    atts: &mut Vec<Attachment>,
    sigs: &[Signature],
) -> Vec<Attachment> {
    let mut added = Vec::new();
    // the pictures of all signatures, made once: a mail can name many ids that do not exist
    let mut pics: Option<Vec<Attachment>> = None;
    for id in ids.into_iter().filter(|i| is_sig_cid(i) || is_pic_cid(i)) {
        if atts.iter().any(|a| a.inline_id.as_deref() == Some(id)) {
            continue;
        }
        // a picture of a normal signature: the logo or icon itself
        if is_pic_cid(id) {
            let all = pics.get_or_insert_with(|| {
                sigs.iter().flat_map(|s| editable_pics(&s.text)).collect()
            });
            if let Some(a) = all.iter().find(|a| a.inline_id.as_deref() == Some(id)).cloned() {
                atts.push(a.clone());
                added.push(a);
            }
            continue;
        }
        let Some(a) = find(id, sigs).and_then(|s| drawn(&s.text)) else {
            continue;
        };
        atts.push((*a).clone());
        added.push((*a).clone());
    }
    added
}

/// `adopt` for a html body, before the editor is there.
pub(crate) fn adopt_body(body: &str, atts: &mut Vec<Attachment>, sigs: &[Signature]) {
    let mut ids = sig_cids(body);
    ids.extend(cids_with(body, "cid:km-sigpic-e").into_iter().filter(|i| is_pic_cid(i)));
    adopt(ids.iter().map(String::as_str), atts, sigs);
}

/// The mail as it goes out: each drawn signature swapped for its html, with its
/// pictures as inline attachments. A signature that is not saved anymore stays the
/// drawn picture.
pub(crate) fn expand(
    body: String,
    mut atts: Vec<Attachment>,
    sigs: &[Signature],
) -> (String, Vec<Attachment>) {
    let mut body = body;
    for cid in sig_cids(&body) {
        let Some(sig) = find(&cid, sigs) else {
            continue;
        };
        let key = &cid[SIG_PREFIX.len()..cid.len() - CID_HOST.len()];
        let (html, pics) = data_to_cids(html_of(&sig.text), key);
        // cleaned again, the settings file could be changed by hand
        let html = mail::sanitize::sanitize_signature(&html);
        // every copy of it, a template or a paste can put it in twice
        let mut swapped = 0;
        while swapped < 16
            && let Some(span) = img_span(&body, &cid)
        {
            body.replace_range(span, &html);
            swapped += 1;
        }
        if swapped == 0 {
            continue;
        }
        atts.retain(|a| a.inline_id.as_deref() != Some(cid.as_str()));
        for p in pics {
            if !atts.iter().any(|a| a.inline_id == p.inline_id) {
                atts.push(p);
            }
        }
    }
    (body, atts)
}

/// The `<img>` tag that has this cid as its picture. The cid in plain text, or in an
/// other tag, is not it: what is before that would go away with it.
fn img_tag(body: &str, cid: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(i) = body[from..].find("<img") {
        let start = from + i;
        let end = start + tag_len(&body[start..])?;
        let tag = &body[start..end];
        let shows = ["src=\"", "src='", "src="].iter().any(|open| {
            tag.split(&format!("{open}cid:{cid}")).skip(1).any(|after| {
                after.starts_with(|c: char| matches!(c, '"' | '\'' | '>' | '/') || c.is_whitespace())
            })
        });
        if shows {
            return Some((start, end));
        }
        from = end;
    }
    None
}

/// Length of the tag at the start of this text, a `>` between quotes does not end it.
fn tag_len(text: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (None, '>') => return Some(i + 1),
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            _ => {}
        }
    }
    None
}

/// Where the `<img>` of this cid is, with the paragraph around it when it is alone in
/// one (a table in a `<p>` is no good html).
fn img_span(body: &str, cid: &str) -> Option<std::ops::Range<usize>> {
    let (start, end) = img_tag(body, cid)?;
    // the paragraph around it, only spaces between
    let before = body[..start].trim_end();
    let after = body[end..].trim_start();
    let open = before.rfind('<').filter(|&o| {
        let tag = &before[o..];
        (tag.starts_with("<p") || tag.starts_with("<div"))
            && tag.ends_with('>')
            && !tag[1..].contains('<')
    });
    let close = ["</p>", "</div>"].into_iter().find(|c| after.starts_with(c));
    match (open, close) {
        (Some(o), Some(c)) if before[o..].starts_with(&c[..c.len() - 1].replace('/', "")) => {
            let tail = body.len() - after.len() + c.len();
            Some(o..tail)
        }
        _ => Some(start..end),
    }
}

/// The data: pictures in the html as `cid:` ones, with their attachments.
fn data_to_cids(html: &str, key: &str) -> (String, Vec<Attachment>) {
    let mut out = String::with_capacity(html.len());
    let mut pics = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("src=\"data:") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 10..];
        let Some(end) = after.find('"') else {
            rest = &rest[i..];
            break;
        };
        let url = &after[..end];
        match picture_of_data(url) {
            Some((mime, bytes)) => {
                let n = pics.len() + 1;
                let ext = mime.rsplit('/').next().unwrap_or("png");
                let cid = format!("{PIC_PREFIX}{key}-{n}{CID_HOST}");
                out.push_str(&format!("src=\"cid:{cid}\""));
                pics.push(Attachment {
                    name: format!("image{n:03}.{ext}"),
                    content_type: mime,
                    bytes,
                    inline_id: Some(cid),
                });
            }
            // not a picture we know: it goes, the alt text stays
            None => out.push_str("src=\"\""),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    (out, pics)
}

/// "image/png;base64,...." as its type and bytes, only png, jpeg and gif.
pub(crate) fn picture_of_data(url: &str) -> Option<(String, Vec<u8>)> {
    let (head, payload) = url.split_once(',')?;
    let mime = head.strip_suffix(";base64")?.to_ascii_lowercase();
    if !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/gif") {
        return None;
    }
    let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(clean).ok()?;
    Some((mime, bytes))
}

impl super::ComposeView {
    /// Pictures for exact signatures that came in the text after the start (a template,
    /// an other From). Cheap when there are none.
    pub(super) fn adopt_signatures(&mut self, cx: &mut gpui::Context<Self>) {
        let ids = self.editor.read(cx).picture_ids();
        if !ids.iter().any(|i| is_sig_cid(i) || is_pic_cid(i)) {
            return;
        }
        let added = adopt(ids.iter().map(String::as_str), &mut self.attachments, &self.signatures);
        if added.is_empty() {
            return;
        }
        self.editor.update(cx, |e, cx| {
            for a in &added {
                if let (Some(cid), Some(pic)) = (a.inline_id.as_deref(), super::picture_of(a)) {
                    e.add_picture(cid, pic);
                }
            }
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_picture_of_the_signature_is_replaced() {
        // the id in the text or in an alt is no picture, the words before it stay
        let body = "<img src=\"cid:a\">keep me cid:x <img alt=\"a>b cid:x\" src='cid:x'>end";
        let r = img_span(body, "x").unwrap();
        assert_eq!(&body[r], "<img alt=\"a>b cid:x\" src='cid:x'>");
        assert_eq!(img_span("<img src=\"cid:a\">keep cid:x <b>y</b>", "x"), None);
        assert_eq!(img_span("<img src=\"cid:xy\">", "x"), None);
        assert_eq!(img_span("<img src=\"cid:x", "x"), None);
    }

    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    fn sig(name: &str) -> Signature {
        Signature {
            name: name.into(),
            text: format!(
                "{EXACT_SIGNATURE_MARK}<div><table><tr><td>Bart</td></tr></table>\
                 <img width=\"20\" src=\"data:image/png;base64,{DOT}\"></div>"
            ),
            accounts: Vec::new(),
        }
    }

    #[test]
    fn the_cid_follows_the_text() {
        let s = sig("a");
        let id = cid_of(&s.text);
        assert!(is_sig_cid(&id));
        assert_eq!(id, cid_of(&s.text));
        assert_ne!(id, cid_of("other"));
        assert!(find(&id, std::slice::from_ref(&s)).is_some());
        // a plain signature is never taken for one
        let plain = Signature { text: "hi".into(), ..s.clone() };
        assert!(find(&cid_of("hi"), &[plain]).is_none());
    }

    #[test]
    fn sending_puts_the_real_html_back_with_its_pictures() {
        let s = sig("a");
        let cid = cid_of(&s.text);
        let body = format!(
            "<div>Hello</div><p style=\"margin:0\"><img src=\"cid:{cid}\" width=\"100\"></p>"
        );
        let atts = vec![Attachment {
            name: "signature.png".into(),
            content_type: "image/png".into(),
            bytes: vec![1],
            inline_id: Some(cid.clone()),
        }];
        let (out, atts) = expand(body, atts, &[s]);
        assert!(out.starts_with("<div>Hello</div><div><table>"), "{out}");
        assert!(!out.contains("<p style"), "the paragraph around goes: {out}");
        assert!(!out.contains("data:"));
        assert!(!out.contains(&cid));
        assert_eq!(atts.len(), 1);
        let pic = &atts[0];
        assert_eq!(pic.content_type, "image/png");
        assert!(out.contains(&format!("cid:{}", pic.inline_id.as_deref().unwrap())));
        assert_eq!(&pic.bytes[..4], b"\x89PNG");
    }

    #[test]
    fn every_copy_is_swapped() {
        let s = sig("a");
        let cid = cid_of(&s.text);
        let body = format!("<p><img src=\"cid:{cid}\"></p>x<p><img src=\"cid:{cid}\"></p>");
        let (out, _) = expand(body, Vec::new(), &[s]);
        assert!(!out.contains(&cid), "{out}");
        assert_eq!(out.matches("<table>").count(), 2);
    }

    #[test]
    fn a_signature_that_is_gone_stays_the_picture() {
        let s = sig("a");
        let cid = cid_of(&s.text);
        let body = format!("<p><img src=\"cid:{cid}\"></p>");
        let atts = vec![Attachment {
            inline_id: Some(cid.clone()),
            ..Attachment::default()
        }];
        let (out, kept) = expand(body.clone(), atts, &[]);
        assert_eq!(out, body);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn only_png_jpeg_and_gif_data_is_taken() {
        assert!(picture_of_data(&format!("image/png;base64,{DOT}")).is_some());
        assert!(picture_of_data("image/svg+xml;base64,PHN2Zz4=").is_none());
        assert!(picture_of_data("text/html;base64,PGI+").is_none());
        assert!(picture_of_data("image/png,notbase64").is_none());
    }

    #[test]
    fn the_img_alone_without_a_paragraph_is_swapped_too() {
        let body = "a<img src=\"cid:x\">b";
        assert_eq!(img_span(body, "x"), Some(1..18));
        let body = "<div><img src=\"cid:x\"></div>";
        assert_eq!(img_span(body, "x"), Some(0..body.len()));
        // a <p> that closes as a div is not taken as the paragraph around it
        let body = "<p><img src=\"cid:x\"></div>";
        assert_eq!(img_span(body, "x"), Some(3..20));
    }

    #[test]
    fn a_normal_signature_keeps_its_pictures_as_pictures() {
        let text = format!(
            "<p><a href=\"https://x.example/\"><img src=\"data:image/png;base64,{DOT}\"></a></p><p>Bart</p>"
        );
        let html = editable_html(&text);
        assert!(!html.contains("data:"), "{html}");
        let cid = cids_with(&html, "cid:km-sigpic-e").pop().expect("a cid");
        assert!(is_pic_cid(&cid));
        // the same text gives the same cid, the picture is found again
        assert_eq!(editable_html(&text), html);
        let sigs = vec![Signature {
            name: "S".into(),
            text: text.clone(),
            accounts: Vec::new(),
        }];
        let mut atts = Vec::new();
        adopt_body(&html, &mut atts, &sigs);
        assert_eq!(atts.len(), 1);
        assert_eq!(atts[0].inline_id.as_deref(), Some(cid.as_str()));
        assert_eq!(atts[0].content_type, "image/png");
        // twice does not add it twice
        adopt_body(&html, &mut atts, &sigs);
        assert_eq!(atts.len(), 1);
        // the logo in a link stays a link in the editor
        let doc = richtext::from_html(&html);
        let run = doc.blocks.iter().flat_map(|b| &b.runs).find(|r| r.style.image.is_some());
        assert_eq!(run.and_then(|r| r.style.link.as_deref()), Some("https://x.example/"));
        // an exact one is left alone
        let exact = format!("{EXACT_SIGNATURE_MARK}{text}");
        assert_eq!(editable_html(&exact), exact);
    }
}
