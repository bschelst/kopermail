// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The html a user types or pastes in the compose editor, cleaned before it goes in a
//! mail. Layout tags and safe styles stay (indent, alignment, font, size, colours,
//! tables), everything else goes: scripts, event handlers, and css that can load
//! something (url(), expression, @import). Links and pictures keep only safe schemes,
//! checked again in `format`. The parsing is ammonia (html5ever), so a malformed tag can
//! not slip past like it could past a hand written scanner.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ammonia::Builder;

/// tags that stay: what the editor makes from markdown (strong, em, lists, tables, links,
/// pictures, code) and the layout tags a user may type.
const TAGS: &[&str] = &[
    "p", "br", "div", "span", "u", "b", "strong", "i", "em", "s", "del", "sub", "sup",
    "small", "big", "code", "pre", "blockquote", "hr", "h1", "h2", "h3", "h4", "h5", "h6",
    "ul", "ol", "li", "input", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "a",
    "img",
];

/// the contents of these never show (removed with what is inside)
const DROP_WITH_CONTENT: &[&str] = &["script", "style", "title", "head", "iframe", "object"];

/// attributes allowed on any tag (the layout ones), cleaned in the filter below
const GENERIC_ATTRS: &[&str] = &[
    "style", "colspan", "rowspan", "align", "valign", "width", "cellpadding", "cellspacing",
];

const STYLES: [&str; 22] = [
    "color",
    "background-color",
    "font-size",
    "font-family",
    "font-weight",
    "font-style",
    "text-decoration",
    "text-align",
    "vertical-align",
    "line-height",
    "margin",
    "margin-left",
    "margin-right",
    "margin-top",
    "margin-bottom",
    "padding",
    "padding-left",
    "border",
    "border-collapse",
    "width",
    "display",
    "white-space",
];
const MAX_VALUE: usize = 200;

fn safe_value(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    v.len() <= MAX_VALUE
        && ![
            "url(",
            // an entity could spell url( after this check
            "&",
            "expression",
            "javascript",
            "@import",
            "behavior",
            "\\",
            "<",
            ">",
            "\"",
            "/*",
        ]
        .iter()
        .any(|bad| l.contains(bad))
        && !v.chars().any(char::is_control)
}

fn clean_style(style: &str, extra: &[&str]) -> String {
    style
        .split(';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            // "Aptos",sans-serif from outlook: the same with single quotes, a double one
            // can not be in the attribute
            let v = if k == "font-family" { v.replace('"', "'") } else { v.to_owned() };
            let v = v.as_str();
            let display_ok = k != "display" || matches!(v, "block" | "inline-block" | "inline");
            let known = STYLES.contains(&k.as_str()) || extra.contains(&k.as_str());
            (known && safe_value(v) && display_ok)
                .then(|| format!("{k}:{v}"))
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// a plain layout value: letters, digits, percent or a dot (colspan, width, align, ...).
/// None drops the attribute.
fn clean_simple(v: &str) -> Option<String> {
    (!v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '%' || c == '.'))
        .then(|| v.to_owned())
}

/// more css a signature made in outlook needs: the lines of its cells, padding on every
/// side, row heights. Still no url(), see safe_value
const SIG_STYLES: &[&str] = &[
    "border-top",
    "border-bottom",
    "border-left",
    "border-right",
    "border-width",
    "border-style",
    "border-color",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "height",
    "min-width",
    "max-width",
    "background",
    "letter-spacing",
    "text-transform",
    "text-indent",
];

/// layout attributes a signature table uses on top of GENERIC_ATTRS
const SIG_ATTRS: &[&str] = &["height", "bgcolor", "border", "nowrap"];

/// A cleaner set up with our whitelist. Built per call, compose rendering is no hot loop.
/// `sig` is the wider one for an imported signature, see `sanitize_signature`.
fn cleaner(sig: bool) -> Builder<'static> {
    let img: &[&str] = if sig {
        &["src", "alt", "title", "width", "height", "border"]
    } else {
        &["src", "alt", "title"]
    };
    let tag_attributes: HashMap<&str, HashSet<&str>> = HashMap::from([
        ("a", HashSet::from(["href", "title"])),
        ("img", img.iter().copied().collect()),
        ("input", HashSet::from(["type", "disabled", "checked"])),
    ]);
    let extra: &'static [&'static str] = if sig { SIG_STYLES } else { &[] };
    let mut generic: HashSet<&str> = GENERIC_ATTRS.iter().copied().collect();
    if sig {
        generic.extend(SIG_ATTRS.iter().copied());
    }
    let mut b = Builder::default();
    b.tags(TAGS.iter().copied().collect())
        .clean_content_tags(DROP_WITH_CONTENT.iter().copied().collect())
        .generic_attributes(generic)
        .tag_attributes(tag_attributes)
        // links get no rel added, pictures and links keep only safe schemes
        .link_rel(None)
        .url_schemes(["http", "https", "mailto", "cid"].into_iter().collect())
        .attribute_filter(move |_element, attribute, value| match attribute {
            "style" => {
                let c = clean_style(value, extra);
                (!c.is_empty()).then_some(Cow::Owned(c))
            }
            "colspan" | "rowspan" | "align" | "valign" | "width" | "cellpadding"
            | "cellspacing" | "height" | "border" | "nowrap" => {
                clean_simple(value).map(Cow::Owned)
            }
            "bgcolor" => clean_color(value).map(Cow::Owned),
            // href, src, alt, title and the input flags: kept as is, urls are checked by
            // url_schemes here and by format::strip_bad_* after
            _ => Some(Cow::Borrowed(value)),
        });
    b
}

/// Raw html from the editor, safe to put in a mail.
pub fn sanitize(raw: &str) -> String {
    cleaner(false).clean(raw).to_string()
}

/// An outlook signature, safe to put in a mail but with its table lines, padding and
/// picture sizes kept. Pictures must be cid: or web ones by now, data: goes.
pub fn sanitize_signature(raw: &str) -> String {
    cleaner(true).clean(raw).to_string()
}

/// a colour attribute: #abc, #aabbcc or a plain name
fn clean_color(v: &str) -> Option<String> {
    let v = v.trim();
    let hex = v.strip_prefix('#').is_some_and(|h| {
        matches!(h.len(), 3 | 6) && h.chars().all(|c| c.is_ascii_hexdigit())
    });
    let name = !v.is_empty() && v.len() <= 20 && v.chars().all(|c| c.is_ascii_alphabetic());
    (hex || name).then(|| v.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_styles_stay() {
        assert_eq!(
            sanitize("<div style=\"margin-left:40px; text-align:center\">x</div>"),
            "<div style=\"margin-left:40px;text-align:center\">x</div>"
        );
        assert_eq!(
            sanitize("<span style='color:#c50f1f;font-size:18px'>y</span>"),
            "<span style=\"color:#c50f1f;font-size:18px\">y</span>"
        );
        assert_eq!(sanitize("<u>z</u>"), "<u>z</u>");
        // a table cell keeps its span and width (inside a table, like real mail)
        assert!(
            sanitize("<table><tr><td colspan=2 width=\"50%\">a</td></tr></table>")
                .contains("<td colspan=\"2\" width=\"50%\">a</td>")
        );
    }

    #[test]
    fn a_signature_keeps_its_lines_and_picture_size_but_nothing_that_runs() {
        let raw = "<td bgcolor=\"#ffffff\" height=\"20\" style=\"border-bottom:solid #EB0000 2.25pt;\
                   padding-top:10pt;background:url(https://t/p.gif)\" onclick=\"x()\">\
                   <img src=\"cid:a\" width=\"103\" height=\"34\" border=\"0\" onerror=\"x()\"></td>";
        let wide = sanitize_signature(&format!("<table><tr>{raw}</tr></table>"));
        assert!(wide.contains("border-bottom:solid #EB0000 2.25pt"), "{wide}");
        assert!(wide.contains("padding-top:10pt"));
        assert!(wide.contains("width=\"103\"") && wide.contains("height=\"34\""), "{wide}");
        assert!(wide.contains("bgcolor=\"#ffffff\""));
        let font = sanitize_signature("<p style=\"font-family:&quot;Aptos&quot;,sans-serif\">x</p>");
        assert!(font.contains("font-family:'Aptos',sans-serif"), "{font}");
        for bad in ["url(", "onclick", "onerror"] {
            assert!(!wide.contains(bad), "{bad} in {wide}");
        }
        // the normal cleaner stays as strict as it was
        let normal = sanitize(&format!("<table><tr>{raw}</tr></table>"));
        assert!(!normal.contains("border-bottom") && !normal.contains("height="), "{normal}");
    }

    #[test]
    fn dangerous_things_go() {
        for (bad, must_not) in [
            ("<script>alert(1)</script>ok", "alert"),
            ("<img src=x onerror=alert(1)>", "onerror"),
            ("<a href=\"javascript:alert(1)\">x</a>", "javascript"),
            (
                "<div style=\"background:url(https://track/p.gif)\">x</div>",
                "url(",
            ),
            (
                "<div style=\"width:expression(alert(1))\">x</div>",
                "expression",
            ),
            ("<div onclick=\"x()\">x</div>", "onclick"),
            ("<style>body{display:none}</style>t", "display"),
            ("<iframe src=https://x></iframe>", "iframe"),
            ("<div style=\"display:none\">x</div>", "none"),
            ("<!-- <script>x</script> -->y", "script"),
        ] {
            let s = sanitize(bad);
            assert!(!s.to_ascii_lowercase().contains(must_not), "{bad} -> {s}");
        }
        assert_eq!(sanitize("<script>x</script>ok"), "ok");
    }

    #[test]
    fn whole_document_is_balanced_and_text_is_escaped() {
        // ammonia closes what the editor left open, so pieces glued back together are whole
        assert_eq!(
            sanitize("<div style=\"color:#000\">a</div>"),
            "<div style=\"color:#000\">a</div>"
        );
        // a stray < is text, not the start of a tag
        assert_eq!(sanitize("a < b"), "a &lt; b");
        // display is only kept for the safe values
        assert_eq!(
            sanitize("<div style=\"display:inline-block\">x</div>"),
            "<div style=\"display:inline-block\">x</div>"
        );
    }
}
