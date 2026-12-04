//! Html on the system clipboard, the parts that are the same for every platform:
//! decoding the bytes other programs give, the windows "HTML Format" header and
//! which entries a read item gets.

use crate::{ClipboardEntry, ClipboardItem, ClipboardString, Image};

/// Biggest html we take from another program, more is a whole web page and not worth it.
pub const MAX_CLIPBOARD_HTML: usize = 8 * 1024 * 1024;

/// The mime type (and X11 target) for html.
pub const HTML_MIME_TYPE: &str = "text/html";

/// Bytes of a `text/html` target to a string. Most programs give utf-8, firefox gives
/// utf-16 with a BOM on some systems. A trailing NUL is cut, empty html is no html.
pub fn decode_html_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_CLIPBOARD_HTML {
        return None;
    }
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let text = text.trim_end_matches('\0');
    (!text.trim().is_empty()).then(|| text.to_owned())
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    let words: Vec<u16> = bytes.chunks_exact(2).map(|c| word([c[0], c[1]])).collect();
    String::from_utf16_lossy(&words)
}

/// The item for a read from another program: the text, the html and a picture. The
/// picture only goes in when there is no text, office programs put a render of the
/// selection next to the text and then the text is meant.
pub fn item_from_parts(
    text: Option<String>,
    html: Option<String>,
    image: Option<Image>,
) -> Option<ClipboardItem> {
    let text = text.filter(|t| !t.is_empty());
    let mut entries = Vec::new();
    let has_text = text.is_some();
    if let Some(text) = text {
        entries.push(ClipboardEntry::String(ClipboardString::new(text)));
    }
    if let Some(html) = html.filter(|h| !h.trim().is_empty() && h.len() <= MAX_CLIPBOARD_HTML) {
        entries.push(ClipboardEntry::Html(html));
    }
    if !has_text {
        if let Some(image) = image.filter(|i| !i.bytes.is_empty()) {
            entries.push(ClipboardEntry::Image(image));
        }
    }
    (!entries.is_empty()).then_some(ClipboardItem { entries })
}

const CF_HTML_FRAGMENT_START: &str = "<!--StartFragment-->";
const CF_HTML_FRAGMENT_END: &str = "<!--EndFragment-->";

/// The windows "HTML Format" (CF_HTML) for some html: a header with byte offsets and
/// the html with fragment markers around. A whole document gets only its body as
/// fragment. Utf-8, without the closing NUL (the caller adds it).
pub fn encode_cf_html(html: &str) -> String {
    let fragment = body_of(html).unwrap_or(html);
    // fixed width numbers, so the header length is known before the numbers are
    let header_len = cf_html_header(0, 0, 0, 0).len();
    let prefix = format!("<html><body>\r\n{CF_HTML_FRAGMENT_START}");
    let suffix = format!("{CF_HTML_FRAGMENT_END}\r\n</body>\r\n</html>");
    let start_html = header_len;
    let start_fragment = start_html + prefix.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + suffix.len();
    let mut out = cf_html_header(start_html, end_html, start_fragment, end_fragment);
    out.reserve(end_html - header_len);
    out.push_str(&prefix);
    out.push_str(fragment);
    out.push_str(&suffix);
    out
}

fn cf_html_header(
    start_html: usize,
    end_html: usize,
    start_fragment: usize,
    end_fragment: usize,
) -> String {
    format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\n\
         StartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    )
}

/// The inside of `<body ...>` .. `</body>`, when the html is a whole document.
fn body_of(html: &str) -> Option<&str> {
    // ascii lowercase keeps the byte offsets the same
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<body")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = lower.rfind("</body")?;
    (start <= end).then(|| html.get(start..end)).flatten()
}

/// The html out of windows "HTML Format" bytes. Takes the fragment when the offsets
/// make sense, else the whole html part, else everything from the first tag on.
pub fn decode_cf_html(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_CLIPBOARD_HTML {
        return None;
    }
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
    let bytes = &bytes[..end];
    let mut fields = CfHtmlOffsets::default();
    for line in bytes.split(|&b| b == b'\n') {
        let line = String::from_utf8_lossy(line);
        let line = line.trim();
        // header stops at the first tag
        if line.starts_with('<') {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().parse::<i64>().ok();
        match key.trim() {
            "StartHTML" => fields.start_html = value,
            "EndHTML" => fields.end_html = value,
            "StartFragment" => fields.start_fragment = value,
            "EndFragment" => fields.end_fragment = value,
            _ => {}
        }
    }
    let part = slice(bytes, fields.start_fragment, fields.end_fragment)
        .or_else(|| slice(bytes, fields.start_html, fields.end_html))
        .or_else(|| bytes.iter().position(|&b| b == b'<').map(|p| &bytes[p..]))?;
    let html = String::from_utf8_lossy(part).into_owned();
    (!html.trim().is_empty()).then_some(html)
}

#[derive(Default)]
struct CfHtmlOffsets {
    start_html: Option<i64>,
    end_html: Option<i64>,
    start_fragment: Option<i64>,
    end_fragment: Option<i64>,
}

fn slice(bytes: &[u8], start: Option<i64>, end: Option<i64>) -> Option<&[u8]> {
    let start = usize::try_from(start?).ok()?;
    let end = usize::try_from(end?).ok()?;
    (start < end).then(|| bytes.get(start..end)).flatten()
}

// tests are in the app crate (crates/app/src/clip.rs), the test build of this
// vendored crate misses its assets
