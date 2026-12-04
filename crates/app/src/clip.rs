// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Rich text and pictures on the clipboard. The html goes as a real html entry (other
//! programs paste it with formatting) and also as metadata of the text, so a paste
//! inside the app gets it back even where the platform has no html (mac for now).

use std::sync::Arc;

use gpui::{ClipboardEntry, ClipboardItem, ClipboardString, Image};
use serde::{Deserialize, Serialize};

/// Max html we put along, a huge newsletter is not worth it.
const HTML_MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Rich {
    html: String,
}

/// Text for everyone, html for programs that take it and for a paste in the app
/// (when not too big).
pub fn rich_item(text: String, html: &str) -> ClipboardItem {
    if html.len() > HTML_MAX_BYTES {
        return ClipboardItem::new_string(text);
    }
    let item = match serde_json::to_string(&Rich {
        html: html.to_owned(),
    }) {
        Ok(meta) => ClipboardItem::new_string_with_metadata(text, meta),
        Err(_) => ClipboardItem::new_string(text),
    };
    item.with_html(html.to_owned())
}

/// The html of a paste: ours from the metadata first (same app, exact), else html
/// from another program. Too big html is skipped, then the text is used.
pub fn html_of(item: &ClipboardItem) -> Option<String> {
    let ours = item.entries().iter().find_map(|e| match e {
        ClipboardEntry::String(s) => s.metadata_json::<Rich>().map(|r| r.html),
        _ => None,
    });
    ours.or_else(|| {
        item.html()
            .filter(|h| h.len() <= HTML_MAX_BYTES && !h.trim().is_empty())
            .map(str::to_owned)
    })
}

/// A picture on the clipboard, only when there is no text (office puts both, then the
/// text is what is meant).
pub fn image_of(item: &ClipboardItem) -> Option<Arc<Image>> {
    if item.entries().iter().any(
        |e| matches!(e, ClipboardEntry::String(ClipboardString { text, .. }) if !text.is_empty()),
    ) {
        return None;
    }
    item.entries().iter().find_map(|e| match e {
        ClipboardEntry::Image(i) if !i.bytes.is_empty() => Some(Arc::new(i.clone())),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_rides_along_with_the_text() {
        let item = rich_item("hi".into(), "<b>hi</b>");
        assert_eq!(item.text().as_deref(), Some("hi"));
        assert_eq!(html_of(&item).as_deref(), Some("<b>hi</b>"));
        assert!(html_of(&ClipboardItem::new_string("x".into())).is_none());
        // other metadata (from another editor) is no html
        let other = ClipboardItem::new_string_with_metadata("x".into(), "{\"a\":1}".into());
        assert!(html_of(&other).is_none());
    }

    #[test]
    fn copy_offers_real_html_to_other_programs() {
        let item = rich_item("hi".into(), "<b>hi</b>");
        assert_eq!(item.html(), Some("<b>hi</b>"));
        // too big: only the text
        let big = "x".repeat(HTML_MAX_BYTES + 1);
        assert!(rich_item("hi".into(), &big).html().is_none());
    }

    #[test]
    fn html_from_another_program_is_used() {
        let item = ClipboardItem::new_string_with_html("hi".into(), "<i>hi</i>".into());
        assert_eq!(html_of(&item).as_deref(), Some("<i>hi</i>"));
        // ours wins when both are there
        let both = ClipboardItem::new_string_with_metadata(
            "hi".into(),
            "{\"html\":\"<b>ours</b>\"}".into(),
        )
        .with_html("<i>theirs</i>".into());
        assert_eq!(html_of(&both).as_deref(), Some("<b>ours</b>"));
        let blank = ClipboardItem::new_string_with_html("hi".into(), "  ".into());
        assert!(html_of(&blank).is_none());
    }

    #[test]
    fn foreign_html_drops_scripts_and_remote_pictures() {
        let html = "<html><head><style>p{color:red}</style><script>x()</script></head>\
                    <body><p><b>bold</b> <a href='javascript:y'>bad</a>\
                    <img src='https://t.example/p.gif'><img src='cid:nope'></p></body></html>";
        let item = ClipboardItem::new_string_with_html("bold bad".into(), html.into());
        let doc = richtext::from_html(&html_of(&item).unwrap_or_default());
        let runs: Vec<_> = doc.blocks.iter().flat_map(|b| b.runs.iter()).collect();
        assert!(runs.iter().any(|r| r.style.bold && r.text.contains("bold")));
        assert!(runs.iter().all(|r| !r.text.contains("x()")));
        assert!(
            runs.iter()
                .all(|r| r.style.link.as_deref() != Some("javascript:y"))
        );
        // remote pictures stay out, a cid picture is left for the editor to check
        assert!(
            runs.iter()
                .all(|r| r.style.image.as_deref() != Some("https://t.example/p.gif"))
        );
    }

    #[test]
    fn a_picture_only_without_text() {
        let img = Image::from_bytes(gpui::ImageFormat::Png, vec![1, 2, 3]);
        let item = ClipboardItem::new_image(&img);
        assert_eq!(
            image_of(&item).map(|i| i.bytes.clone()),
            Some(vec![1, 2, 3])
        );
        assert!(image_of(&ClipboardItem::new_string("x".into())).is_none());
        let empty = ClipboardItem::new_image(&Image::from_bytes(gpui::ImageFormat::Png, vec![]));
        assert!(image_of(&empty).is_none());
    }
}

/// The html helpers of the clipboard in gpui (CF_HTML, html bytes, read items).
#[cfg(test)]
mod gpui_html_tests {
    use gpui::clipboard_html::*;
    use gpui::{ClipboardEntry, Image, ImageFormat};

    #[test]
    fn cf_html_offsets_point_at_the_fragment() {
        let html = "<b>héllo</b>";
        let encoded = encode_cf_html(html);
        let bytes = encoded.as_bytes();
        let num = |key: &str| -> usize {
            let at = encoded.find(key).unwrap() + key.len();
            encoded[at..at + 10].parse().unwrap()
        };
        assert_eq!(
            &bytes[num("StartFragment:")..num("EndFragment:")],
            html.as_bytes()
        );
        assert!(encoded[num("StartHTML:")..].starts_with("<html>"));
        assert_eq!(num("EndHTML:"), bytes.len());
        assert!(encoded.starts_with("Version:0.9\r\n"));
    }

    #[test]
    fn cf_html_round_trip_and_whole_document() {
        assert_eq!(
            decode_cf_html(encode_cf_html("<i>x</i>").as_bytes()).as_deref(),
            Some("<i>x</i>")
        );
        // a whole document gives only its body as fragment
        let doc = "<html><head><style>p{}</style></head><BODY class=a><p>hi</p></body></html>";
        assert_eq!(
            decode_cf_html(encode_cf_html(doc).as_bytes()).as_deref(),
            Some("<p>hi</p>")
        );
        // trailing NUL, as windows hands it
        let mut with_nul = encode_cf_html("<u>y</u>").into_bytes();
        with_nul.push(0);
        assert_eq!(decode_cf_html(&with_nul).as_deref(), Some("<u>y</u>"));
    }

    #[test]
    fn cf_html_from_other_programs() {
        // offsets broken or missing: whole html part, or all from the first tag
        let broken = "Version:1.0\r\nStartHTML:-1\r\nEndHTML:-1\r\nStartFragment:900\r\nEndFragment:999\r\n<p>a</p>";
        assert_eq!(
            decode_cf_html(broken.as_bytes()).as_deref(),
            Some("<p>a</p>")
        );
        let no_offsets = "Version:0.9\r\n<html><body>b</body></html>";
        assert_eq!(
            decode_cf_html(no_offsets.as_bytes()).as_deref(),
            Some("<html><body>b</body></html>")
        );
        assert!(decode_cf_html(b"").is_none());
        assert!(decode_cf_html(b"Version:0.9\r\n").is_none());
    }

    #[test]
    fn html_bytes_in_utf8_and_utf16() {
        assert_eq!(
            decode_html_bytes(b"<b>x</b>\0").as_deref(),
            Some("<b>x</b>")
        );
        let mut le = vec![0xFF, 0xFE];
        le.extend("<i>é</i>".encode_utf16().flat_map(|w| w.to_le_bytes()));
        assert_eq!(decode_html_bytes(&le).as_deref(), Some("<i>é</i>"));
        let mut be = vec![0xFE, 0xFF];
        be.extend("<p>z</p>".encode_utf16().flat_map(|w| w.to_be_bytes()));
        assert_eq!(decode_html_bytes(&be).as_deref(), Some("<p>z</p>"));
        assert!(decode_html_bytes(b"  \0").is_none());
    }

    #[test]
    fn read_item_keeps_text_and_html_and_a_picture_only_without_text() {
        let image = Image::from_bytes(ImageFormat::Png, vec![1, 2]);
        let item = item_from_parts(
            Some("hi".into()),
            Some("<b>hi</b>".into()),
            Some(image.clone()),
        )
        .unwrap();
        assert_eq!(item.text().as_deref(), Some("hi"));
        assert_eq!(item.html(), Some("<b>hi</b>"));
        assert!(
            !item
                .entries()
                .iter()
                .any(|e| matches!(e, ClipboardEntry::Image(_)))
        );

        let only_picture = item_from_parts(
            None,
            Some("<img src='https://x/y.png'>".into()),
            Some(image),
        )
        .unwrap();
        assert!(only_picture.text().is_none());
        assert!(
            only_picture
                .entries()
                .iter()
                .any(|e| matches!(e, ClipboardEntry::Image(_)))
        );
        assert!(item_from_parts(Some(String::new()), Some(" ".into()), None).is_none());
    }
}
