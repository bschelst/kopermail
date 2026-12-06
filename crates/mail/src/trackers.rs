// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tracker protection: the spy pixels of a mail go out before it is drawn, also when
//! the pictures are shown, and links lose their tracking codes (utm_ and friends) when
//! they are opened. It is a guess on the html, not a list of every tracker in the
//! world: tiny or hidden pictures, and a few well known open trackers.

/// What came out of a mail: how many trackers and from which hosts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blocked {
    pub count: usize,
    /// the hosts, each one time, in the order they were found
    pub hosts: Vec<String>,
}

/// most a mail scan looks at: the drawing cuts a mail at the same size, so a longer
/// one is cut here too and the pixels in the part that is drawn go out
const MAX_SCAN: usize = 4 * 1024 * 1024;

/// parts of an address that only open trackers use (the hosts and paths of the
/// big mailing tools)
const KNOWN: &[&str] = &[
    "mailtrack.io/",
    "mailfoogae.appspot.com/",
    "list-manage.com/track/open",
    "mandrillapp.com/track/open",
    "awstrack.me/",
    "/wf/open?",
    "/track/open",
    "/open.php?",
    "google-analytics.com/collect",
    "facebook.com/tr?",
];

/// query keys that are only there to follow who clicked
const TRACK_KEYS: &[&str] = &[
    "fbclid", "gclid", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "igshid",
    "mc_cid", "mc_eid", "_hsenc", "_hsmi", "__hstc", "__hssc", "__hsfp", "hsctatracking",
    "mkt_tok", "_openstat", "oly_anon_id", "oly_enc_id", "vero_id", "vero_conv",
    "rb_clickid", "s_cid", "ml_subscriber", "ml_subscriber_hash", "trk", "trkcampaign",
];

/// The html without its trackers, and what was taken out. Nothing changes when no
/// tracker is found. A mail over 4 MB comes back cut at 4 MB, like the drawing does.
pub fn strip(html: &str) -> (String, Blocked) {
    let mut blocked = Blocked::default();
    let html = cut(html);
    // ascii lower case keeps every byte where it was, so the places fit both
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(rel) = lower[at..].find("<img") {
        let start = at + rel;
        // a tag without its > is left as it is
        let Some(end) = tag_end(html, start) else {
            break;
        };
        // <imgx is no picture, <img/src= is
        let after = lower.as_bytes().get(start + 4).copied();
        if !after.is_some_and(|b| b.is_ascii_whitespace() || b == b'/') {
            out.push_str(&html[at..start + 4]);
            at = start + 4;
            continue;
        }
        let tag = &html[start..end];
        out.push_str(&html[at..start]);
        match tracker_host(tag) {
            Some(host) => {
                blocked.count += 1;
                if !blocked.hosts.contains(&host) {
                    blocked.hosts.push(host);
                }
            }
            None => out.push_str(tag),
        }
        at = end;
    }
    out.push_str(&html[at..]);
    (out, blocked)
}

fn cut(html: &str) -> &str {
    if html.len() <= MAX_SCAN {
        return html;
    }
    let mut end = MAX_SCAN;
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    &html[..end]
}

/// The place after the > that closes the tag at `start`. A > in a quoted value
/// does not close it, a quote only opens a value right after the =.
pub fn tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    let mut last = 0u8;
    for (i, &c) in html.as_bytes().iter().enumerate().skip(start) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'>' => return Some(i + 1),
            None if (c == b'"' || c == b'\'') && last == b'=' => quote = Some(c),
            None => {}
        }
        if quote.is_none() && !c.is_ascii_whitespace() {
            last = c;
        }
    }
    None
}

/// The host of a picture tag when it is a tracker, else None.
fn tracker_host(tag: &str) -> Option<String> {
    let all = attrs(tag);
    let get = |name: &str| all.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    let src = get("src")?.trim().replace("&amp;", "&");
    let low = src.to_ascii_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://") || low.starts_with("//")) {
        return None;
    }
    // there but no plain number ("100%", "auto") is no small size
    let tiny = |v: Option<&str>| v.map(|v| px(v).is_some_and(|n| n <= 2));
    let (w, h) = (tiny(get("width")), tiny(get("height")));
    // both small, or one of 1 px and no other size: a pixel. 600x1 is a line
    let small = match (w, h) {
        (Some(a), Some(b)) => a && b,
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => false,
    };
    let hidden = get("style").is_some_and(hidden_style);
    let known = KNOWN.iter().any(|k| low.contains(k));
    (small || hidden || known).then(|| host_of(&low))
}

/// A style that hides the picture or makes it a dot. Each rule on its own, so
/// max-width:0 is no width:0.
fn hidden_style(style: &str) -> bool {
    let rules: Vec<(String, String)> = style
        .split(';')
        .filter_map(|r| r.split_once(':'))
        .map(|(k, v)| {
            let v = v.to_ascii_lowercase().replace("!important", "");
            (k.trim().to_ascii_lowercase(), v.trim().to_owned())
        })
        .collect();
    let get = |k: &str| rules.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let dot = |k: &str| get(k).and_then(px).is_some_and(|n| n <= 1);
    get("display") == Some("none") || get("visibility") == Some("hidden") || (dot("width") && dot("height"))
}

/// "1", "1px", "0" as a number, None for "100%" and the like.
fn px(v: &str) -> Option<u32> {
    let v = v.trim();
    v.strip_suffix("px").unwrap_or(v).trim().parse().ok()
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("//").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    // user:pass@host and host:port
    let host = host.rsplit('@').next().unwrap_or(host);
    host.split(':').next().unwrap_or(host).to_owned()
}

/// The attributes of a tag in their order, names in lower case, values without
/// their quotes. A name in a value of an other attribute is not seen as one.
pub fn attrs(tag: &str) -> Vec<(String, String)> {
    let b = tag.as_bytes();
    let stop = |c: u8| c.is_ascii_whitespace() || c == b'/' || c == b'>' || c == b'=';
    // past the < and the tag name
    let mut i = 1;
    while i < b.len() && !stop(b[i]) {
        i += 1;
    }
    let mut out = Vec::new();
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' {
            break;
        }
        let from = i;
        while i < b.len() && !stop(b[i]) {
            i += 1;
        }
        // a lone = without a name: step over it
        if i == from {
            i += 1;
            continue;
        }
        let name = tag[from..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let v0 = i + 1;
                    let v1 = b[v0..].iter().position(|&c| c == q).map_or(b.len(), |p| v0 + p);
                    value = tag[v0..v1].to_owned();
                    i = v1 + 1;
                }
                _ => {
                    let v0 = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    value = tag[v0..i].to_owned();
                }
            }
        }
        out.push((name, value));
    }
    out
}

/// The value of one attribute of a tag, without its quotes. The first one counts,
/// like in a browser.
pub fn attr(tag: &str, name: &str) -> Option<String> {
    attrs(tag).into_iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// The link without its tracking codes: utm_ and the click ids of the ad networks.
/// Other parts of the query stay, in their order. Only http and https.
pub fn clean_link(url: &str) -> String {
    let low = url.to_ascii_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://")) {
        return url.to_owned();
    }
    let (rest, frag) = match url.split_once('#') {
        Some((r, f)) => (r, Some(f)),
        None => (url, None),
    };
    let Some((base, query)) = rest.split_once('?') else {
        return url.to_owned();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|part| {
            let key = part.split('=').next().unwrap_or("").to_ascii_lowercase();
            !part.is_empty() && !key.starts_with("utm_") && !TRACK_KEYS.contains(&key.as_str())
        })
        .collect();
    let mut out = base.to_owned();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixel_goes_and_a_real_picture_stays() {
        let html = r#"<p>Hi</p><img src="https://t.example.com/o.gif?id=1" width="1" height="1"><IMG SRC='https://cdn.x.com/logo.png' width=200 height=50>"#;
        let (out, b) = strip(html);
        assert_eq!(b.count, 1);
        assert_eq!(b.hosts, ["t.example.com"]);
        assert!(!out.contains("o.gif"));
        assert!(out.contains("logo.png") && out.starts_with("<p>Hi</p>"));
    }

    #[test]
    fn hidden_and_known_trackers_go() {
        let html = concat!(
            r#"<img style="display: none" src="https://a.com/p.png">"#,
            r#"<img src="https://x.us1.list-manage.com/track/open.php?u=1">"#,
            r#"<img src="https://b.com/p.png" style="width:1px;height:1px">"#,
            r#"<img src="https://b.com/p.png" width="1px">"#,
        );
        let (out, b) = strip(html);
        assert_eq!(b.count, 4);
        assert_eq!(b.hosts, ["a.com", "x.us1.list-manage.com", "b.com"]);
        assert!(out.is_empty());
    }

    #[test]
    fn lines_inline_pictures_and_odd_tags_stay() {
        let html = r#"<img src="https://a.com/line.png" width="600" height="1"><img src="cid:logo" width="1" height="1"><imgx src="https://a.com/p" width=1><img data-src="https://a.com/z" src="https://a.com/big.png"><img src="https://a.com/p" width=1"#;
        let (out, b) = strip(html);
        assert_eq!(b.count, 0);
        assert_eq!(out, html);
    }

    #[test]
    fn tricky_tags_are_read_right() {
        // a > in a value, a size in an other value, a / before the src, a space in it
        let html = concat!(
            r#"<img alt=">" src="https://a.com/p" width=1 height=1>"#,
            r#"<img title=" width=500 height=500" src="https://b.com/p" width=1 height=1>"#,
            r#"<img/src=https://c.com/p width=1 height=1>"#,
            r#"<img src=" https://d.com/p" style="WIDTH: 1px; height:1px !important">"#,
            "<p>ok</p>",
        );
        let (out, b) = strip(html);
        assert_eq!(b.hosts, ["a.com", "b.com", "c.com", "d.com"]);
        assert_eq!(out, "<p>ok</p>");
        // the tag ends after the quoted >, no rest of it stays as text
        let (out, b) = strip(r#"<img src="https://e.com/p" width=1 height=1 alt="a>b">x"#);
        assert_eq!((b.count, out.as_str()), (1, "x"));
    }

    #[test]
    fn a_full_width_line_and_odd_styles_stay() {
        let html = concat!(
            r#"<img src="https://a.com/line.png" width="100%" height="1">"#,
            r#"<img src="https://a.com/x.png" style="max-width:0;line-height:0">"#,
        );
        let (out, b) = strip(html);
        assert_eq!(b.count, 0);
        assert_eq!(out, html);
    }

    #[test]
    fn a_huge_mail_is_still_cleaned_in_the_part_that_is_drawn() {
        let mut html = r#"<img src="https://t.com/p" width=1 height=1>é"#.to_owned();
        html.push_str(&"x".repeat(MAX_SCAN));
        let (out, b) = strip(&html);
        assert_eq!(b.count, 1);
        assert!(out.len() <= MAX_SCAN && out.starts_with("é"));
    }

    #[test]
    fn attributes_in_order() {
        assert_eq!(
            attrs(r#"<a HREF='x' data-href="y" checked title=a>"#),
            [("href".into(), "x".into()), ("data-href".into(), "y".into()), ("checked".into(), String::new()), ("title".into(), "a".into())]
        );
        assert_eq!(attr("<a data-src=x src=y>", "src").as_deref(), Some("y"));
    }

    #[test]
    fn tracking_codes_leave_the_link() {
        assert_eq!(
            clean_link("https://shop.com/item?id=5&utm_source=mail&UTM_Medium=x&fbclid=abc#top"),
            "https://shop.com/item?id=5#top"
        );
        assert_eq!(clean_link("https://a.com/?utm_source=x&gclid=1"), "https://a.com/");
        assert_eq!(clean_link("https://a.com/p?q=utm_source"), "https://a.com/p?q=utm_source");
        assert_eq!(clean_link("mailto:a@b.com?subject=x&utm_x=1"), "mailto:a@b.com?subject=x&utm_x=1");
        assert_eq!(clean_link("https://a.com/p"), "https://a.com/p");
    }
}
