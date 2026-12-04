//! The bit of html a user may type in the compose editor: layout tags and safe styles
//! (indent, alignment, font, size, colours, tables). Everything else goes: scripts,
//! event handlers, links and pictures from raw html (those come from markdown, checked),
//! and css that can load something (url(), expression, @import).

const TAGS: [&str; 30] = [
    "div",
    "span",
    "p",
    "br",
    "u",
    "b",
    "strong",
    "i",
    "em",
    "s",
    "sub",
    "sup",
    "small",
    "big",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "ul",
    "ol",
    "li",
    "blockquote",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
];
/// the contents of these never show
const DROP_WITH_CONTENT: [&str; 6] = ["script", "style", "title", "head", "iframe", "object"];
const ATTRS: [&str; 8] = [
    "style",
    "colspan",
    "rowspan",
    "align",
    "valign",
    "width",
    "cellpadding",
    "cellspacing",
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

fn clean_style(style: &str) -> String {
    style
        .split(';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            let display_ok = k != "display" || matches!(v, "block" | "inline-block" | "inline");
            (STYLES.contains(&k.as_str()) && safe_value(v) && display_ok)
                .then(|| format!("{k}:{v}"))
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn clean_attr(name: &str, value: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    if !ATTRS.contains(&name.as_str()) {
        return None;
    }
    let value = if name == "style" {
        clean_style(value)
    } else {
        // numbers, percent and simple words only
        value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '%' || c == '.')
            .then(|| value.to_owned())?
    };
    (!value.is_empty()).then(|| format!("{name}=\"{}\"", value.replace('"', "")))
}

/// attributes of a tag body like ` style="x" width=3`
fn attrs(mut s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() || out.len() > 20 {
            return out;
        }
        let name_end = s
            .find(|c: char| c == '=' || c.is_whitespace() || c == '/')
            .unwrap_or(s.len());
        let name = s[..name_end].to_owned();
        s = s[name_end..].trim_start();
        if name.is_empty() {
            // a stray / or =, skip one char
            s = &s[s.chars().next().map_or(0, char::len_utf8)..];
            continue;
        }
        let mut value = String::new();
        if let Some(rest) = s.strip_prefix('=') {
            let rest = rest.trim_start();
            match rest.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &rest[1..];
                    let end = body.find(q).unwrap_or(body.len());
                    value = body[..end].to_owned();
                    s = body.get(end + 1..).unwrap_or("");
                }
                _ => {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    value = rest[..end].to_owned();
                    s = &rest[end..];
                }
            }
        }
        out.push((name, value));
    }
}

/// One `<...>` tag cleaned, or None when it goes.
fn clean_tag(inner: &str) -> Option<String> {
    let (closing, body) = match inner.strip_prefix('/') {
        Some(b) => (true, b),
        None => (false, inner),
    };
    let body = body.trim_end_matches('/').trim();
    let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
    let name = body[..name_end].to_ascii_lowercase();
    if !TAGS.contains(&name.as_str()) {
        return None;
    }
    if closing {
        return Some(format!("</{name}>"));
    }
    let kept: Vec<String> = attrs(&body[name_end..])
        .iter()
        .filter_map(|(k, v)| clean_attr(k, v))
        .collect();
    Some(if kept.is_empty() {
        format!("<{name}>")
    } else {
        format!("<{name} {}>", kept.join(" "))
    })
}

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// `<name` followed by the end of the name, so `<head` does not hit `<header`.
fn find_tag(lower: &str, open: &str, from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(i) = lower[at..].find(open) {
        let pos = at + i;
        let next = lower[pos + open.len()..].chars().next();
        if next.is_none_or(|c| c.is_whitespace() || c == '>' || c == '/') {
            return Some(pos);
        }
        at = pos + open.len();
    }
    None
}

/// Remove script, style and the like with what is inside, over the whole text. Markdown
/// cuts html in pieces, so per piece the content in between would get through.
pub fn drop_blocks(src: &str) -> String {
    let mut out = src.to_owned();
    for tag in DROP_WITH_CONTENT {
        loop {
            let lower = out.to_ascii_lowercase();
            let Some(start) = find_tag(&lower, &format!("<{tag}"), 0) else {
                break;
            };
            let end = find_tag(&lower, &format!("</{tag}"), start)
                .and_then(|e| lower[e..].find('>').map(|g| e + g + 1))
                .unwrap_or(out.len());
            out.replace_range(start..end, "");
        }
    }
    out
}

/// Raw html from the editor, safe to put in a mail.
pub fn sanitize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    let mut dropping: Option<String> = None;
    while let Some(lt) = rest.find('<') {
        if dropping.is_none() {
            escape_text(&rest[..lt], &mut out);
        }
        let after = &rest[lt + 1..];
        if let Some(c) = after.strip_prefix("!--") {
            rest = c.find("-->").map_or("", |e| &c[e + 3..]);
            continue;
        }
        let Some(gt) = after.find('>') else {
            // an unclosed < is text
            if dropping.is_none() {
                escape_text(&rest[lt..], &mut out);
            }
            return out;
        };
        let inner = &after[..gt];
        rest = &after[gt + 1..];
        let lname = inner
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if let Some(d) = &dropping {
            if inner.starts_with('/') && &lname == d {
                dropping = None;
            }
            continue;
        }
        if DROP_WITH_CONTENT.contains(&lname.as_str()) && !inner.starts_with('/') {
            dropping = Some(lname);
            continue;
        }
        if let Some(tag) = clean_tag(inner) {
            out.push_str(&tag);
        }
    }
    if dropping.is_none() {
        escape_text(rest, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_stays() {
        let s = sanitize(
            "<div style=\"margin-left:40px; text-align:center\">x</div><span style='color:#c50f1f;font-size:18px'>y</span><u>z</u>",
        );
        assert_eq!(
            s,
            "<div style=\"margin-left:40px;text-align:center\">x</div><span style=\"color:#c50f1f;font-size:18px\">y</span><u>z</u>"
        );
        assert_eq!(
            sanitize("<td colspan=2 width=\"50%\">a</td>"),
            "<td colspan=\"2\" width=\"50%\">a</td>"
        );
    }

    #[test]
    fn dangerous_things_go() {
        for (bad, must_not) in [
            ("<script>alert(1)</script>ok", "alert"),
            ("<img src=x onerror=alert(1)>", "onerror"),
            ("<a href=\"javascript:alert(1)\">x</a>", "href"),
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
        assert_eq!(
            drop_blocks("a<SCRIPT src=x>b</script >c<header>d</header>"),
            "ac<header>d</header>"
        );
        assert_eq!(sanitize("a < b"), "a &lt; b");
    }
}
