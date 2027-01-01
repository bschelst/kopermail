// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! An outlook signature file made into an exact signature (see `sig_exact`). Outlook
//! keeps them as `Name.htm` with the pictures in `Name_files/` next to it. The styles
//! of its classes (`p.MsoNormal` and so on) are put on the tags themselves, a mail
//! program throws a `<style>` away often. The pictures go in as data: so the signature
//! is one text in the settings. It is cleaned like any html we send.

use lang::tr;
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use settings::{EXACT_SIGNATURE_MARK, MAX_EXACT_SIGNATURE_BYTES};

/// biggest signature file read
const MAX_FILE: u64 = 2 * 1024 * 1024;
/// biggest picture taken in
const MAX_PICTURE: u64 = 512 * 1024;
const MAX_PICTURES: usize = 24;
/// a tag longer then this is no tag of a signature
const MAX_TAG: usize = 16 * 1024;
/// class rules taken from the style, outlook writes some ten
const MAX_RULES: usize = 200;
/// css of one rule, and of all classes on one tag
const MAX_RULE_CSS: usize = 2048;
const MAX_TAG_CSS: usize = 4096;
const TOO_BIG: &str = "that signature is too big (1 MB at most with its pictures)";

/// The file as a signature: its name (the file name) and its text for the settings.
pub(crate) fn import_file(path: &Path) -> Result<(String, String)> {
    let meta = std::fs::metadata(path).context("could not read the file")?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        bail!("that is no signature file (2 MB at most)");
    }
    let raw = std::fs::read(path).context("could not read the file")?;
    let html = decode(&raw);
    let dir = path.parent().unwrap_or(Path::new("."));
    let text = from_html(&html, |src| picture_file(dir, src))?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| tr!("Imported signature").into());
    Ok((name, text))
}

/// The bytes as text: utf-8 (with or without bom), utf-16 with a bom, else
/// windows-1252 like outlook writes it on windows.
fn decode(raw: &[u8]) -> String {
    if let Some(r) = raw.strip_prefix(b"\xef\xbb\xbf") {
        return String::from_utf8_lossy(r).into_owned();
    }
    let utf16 = |le: bool, r: &[u8]| {
        let units: Vec<u16> = r
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(r) = raw.strip_prefix(b"\xff\xfe") {
        return utf16(true, r);
    }
    if let Some(r) = raw.strip_prefix(b"\xfe\xff") {
        return utf16(false, r);
    }
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) => raw.iter().map(|&b| cp1252(b)).collect(),
    }
}

/// one windows-1252 byte, the 0x80-0x9f range differs from latin-1
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
        '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[usize::from(b - 0x80)],
        _ => char::from(b),
    }
}

/// A picture next to the signature file, by the address in its `src`. Only files in
/// that folder or under it, only png, jpeg and gif.
fn picture_file(dir: &Path, src: &str) -> Option<(String, Vec<u8>)> {
    let rel = percent_decode(src.trim());
    if rel.contains(':') || rel.starts_with('/') || rel.starts_with('\\') {
        return None;
    }
    let base = dir.canonicalize().ok()?;
    let full = base.join(rel.replace('\\', "/")).canonicalize().ok()?;
    if !full.starts_with(&base) {
        return None;
    }
    let meta = std::fs::metadata(&full).ok()?;
    if !meta.is_file() || meta.len() > MAX_PICTURE {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    Some((sniff(&bytes)?.to_owned(), bytes))
}

/// the picture type by its first bytes, the name can lie
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The signature html as the text we keep. `picture` gives the bytes of a picture that
/// is no data: or web address (one next to the file).
pub(crate) fn from_html(
    html: &str,
    picture: impl Fn(&str) -> Option<(String, Vec<u8>)>,
) -> Result<String> {
    let rules = class_rules(html);
    let body = body_of(html);
    // the pictures as cid: first, the cleaner keeps no data:, after it they go back in
    let mut pics: Vec<(String, Vec<u8>)> = Vec::new();
    let tagged = map_tags(body, MAX_EXACT_SIGNATURE_BYTES, |name, tag| {
        let mut attrs = attrs_of(tag);
        let class = attrs.iter().find(|(k, _)| k == "class").map(|(_, v)| v.clone());
        let mut changed = false;
        if let Some(class) = class {
            let mut css_len = 0;
            let css: Vec<&str> = class
                .split_whitespace()
                .filter_map(|c| {
                    rules
                        .get(&(name.to_owned(), c.to_ascii_lowercase()))
                        .or_else(|| rules.get(&(String::new(), c.to_ascii_lowercase())))
                        .map(String::as_str)
                })
                .take_while(|c| {
                    css_len += c.len() + 1;
                    css_len <= MAX_TAG_CSS
                })
                .collect();
            if !css.is_empty() {
                let own = take(&mut attrs, "style").unwrap_or_default();
                // its own style after the class one, it wins like in css
                attrs.push(("style".into(), format!("{};{own}", css.join(";"))));
                changed = true;
            }
        }
        if name == "a"
            && let Some(real) = attrs
                .iter()
                .find(|(k, _)| k == "href")
                .and_then(|(_, h)| unwrap_safelink(h))
        {
            // the address behind an outlook safe link, its title is only about that
            take(&mut attrs, "href");
            take(&mut attrs, "title");
            attrs.push(("href".into(), real));
            changed = true;
        }
        if name == "img" {
            let src = take(&mut attrs, "src").unwrap_or_default();
            let found = if let Some(data) = src.strip_prefix("data:") {
                super::sig_exact::picture_of_data(data)
            } else if src.starts_with("https://") || src.starts_with("http://") {
                None
            } else {
                picture(&src)
            };
            let new_src = match found {
                Some(p) if pics.len() < MAX_PICTURES => {
                    pics.push(p);
                    format!("cid:km-pic-{}", pics.len())
                }
                // a web picture stays as it is, like outlook sends it
                _ if src.starts_with("https://") => src,
                _ => String::new(),
            };
            attrs.push(("src".into(), new_src));
            changed = true;
        }
        changed.then(|| build_tag(name, &attrs))
    });
    // too big already: no cleaning and no text made of it, that is slow on such a size
    let Some(tagged) = tagged else {
        bail!(TOO_BIG);
    };
    let in_pics: usize = pics.iter().map(|(_, b)| b.len().div_ceil(3) * 4).sum();
    if tagged.len().saturating_add(in_pics) > MAX_EXACT_SIGNATURE_BYTES {
        bail!(TOO_BIG);
    }
    let clean = mail::sanitize::sanitize_signature(&tagged);
    let mut out = clean;
    for (n, (mime, bytes)) in pics.iter().enumerate().rev() {
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        out = out.replace(&format!("cid:km-pic-{}\"", n + 1), &format!("data:{mime};base64,{b64}\""));
    }
    if mail::format::html_to_text(&out).trim().is_empty() && pics.is_empty() {
        bail!("there is nothing in that signature");
    }
    let text = format!("{EXACT_SIGNATURE_MARK}<div>{out}</div>");
    if text.len() > MAX_EXACT_SIGNATURE_BYTES {
        bail!(TOO_BIG);
    }
    Ok(text)
}

/// The real address in an outlook "safe link", None for any other link.
fn unwrap_safelink(href: &str) -> Option<String> {
    let rest = href.trim().strip_prefix("https://")?;
    let (host, query) = rest.split_once('?')?;
    let host = host.trim_end_matches('/').to_ascii_lowercase();
    if !host.ends_with(".safelinks.protection.outlook.com") {
        return None;
    }
    let url = query
        .split('&')
        .find_map(|p| p.strip_prefix("url="))
        .map(percent_decode)?;
    let lower = url.to_ascii_lowercase();
    let ok = (lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:"))
        && !url.chars().any(|c| c.is_control() || c == '"' || c == '<' || c == '>');
    ok.then_some(url)
}

fn take(attrs: &mut Vec<(String, String)>, key: &str) -> Option<String> {
    let i = attrs.iter().position(|(k, _)| k == key)?;
    Some(attrs.remove(i).1)
}

/// What is in `<body>`, the whole text when there is none.
fn body_of(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    let Some(open) = lower.find("<body") else {
        return html;
    };
    let Some(start) = lower[open..].find('>').map(|i| open + i + 1) else {
        return html;
    };
    let end = lower[start..].rfind("</body").map_or(html.len(), |i| start + i);
    &html[start..end]
}

/// The css of simple class rules in the `<style>` blocks: (tag or "", class) -> css.
/// Only `p.Name`, `.Name` and lists of those, the rest (fonts, pages, links) is skipped.
fn class_rules(html: &str) -> HashMap<(String, String), String> {
    let mut rules = HashMap::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<style") {
        let s = from + i;
        let Some(open) = lower[s..].find('>').map(|j| s + j + 1) else {
            break;
        };
        let close = lower[open..].find("</style").map_or(html.len(), |j| open + j);
        add_rules(&html[open..close], &mut rules);
        from = close;
    }
    rules
}

fn add_rules(css: &str, rules: &mut HashMap<(String, String), String>) {
    let css = strip_comments(&css.replace("<!--", "").replace("-->", ""));
    let mut rest = css.as_str();
    while let Some(open) = rest.find('{') {
        let sel = rest[..open].trim();
        if sel.starts_with('@') {
            // @media and friends hold rules in them, the whole block is skipped
            let Some(end) = block_end(&rest[open..]) else {
                break;
            };
            rest = &rest[open + end..];
            continue;
        }
        let Some(close) = rest[open..].find('}').map(|j| open + j) else {
            break;
        };
        let body: String = rest[open + 1..close]
            .split(';')
            .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|d| !d.is_empty())
            .collect::<Vec<_>>()
            .join(";");
        if body.len() <= MAX_RULE_CSS && rules.len() < MAX_RULES {
            for one in sel.split(',').map(str::trim).take(MAX_RULES) {
                if let Some((tag, class)) = one.split_once('.')
                    && !class.is_empty()
                    && tag.chars().all(|c| c.is_ascii_alphanumeric())
                    && class.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    rules.insert((tag.to_ascii_lowercase(), class.to_ascii_lowercase()), body.clone());
                }
            }
        }
        rest = &rest[close + 1..];
    }
}

/// the length of the {...} block at the start of `t`, with the blocks in it
fn block_end(t: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in t.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..].find("*/").map_or("", |j| &rest[i + 2 + j + 2..]);
    }
    out.push_str(rest);
    out
}

/// Each start tag through `f(name, tag)`, Some is the tag in its place. Comments and
/// end tags stay as they are. The cleaner after this checks it all again. None as soon as
/// it gets longer then `max`: a small file can grow a lot, each tag gets the css of its class.
fn map_tags(html: &str, max: usize, mut f: impl FnMut(&str, &str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(html.len().min(max));
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        if out.len() > max {
            return None;
        }
        out.push_str(&rest[..i]);
        let t = &rest[i..];
        if let Some(c) = t.strip_prefix("<!--") {
            let end = c.find("-->").map_or(t.len(), |j| 4 + j + 3);
            out.push_str(&t[..end]);
            rest = &t[end..];
            continue;
        }
        let starts = t[1..].starts_with(|c: char| c.is_ascii_alphabetic());
        match tag_end(t).filter(|_| starts) {
            Some(end) => {
                let tag = &t[..end];
                let name: String = tag[1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == ':')
                    .collect::<String>()
                    .to_ascii_lowercase();
                out.push_str(&f(&name, tag).unwrap_or_else(|| tag.to_owned()));
                rest = &t[end..];
            }
            None => {
                out.push('<');
                rest = &t[1..];
            }
        }
    }
    out.push_str(rest);
    (out.len() <= max).then_some(out)
}

/// the length of the tag at the start of `t`, quotes are skipped over
fn tag_end(t: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in t.char_indices().take(MAX_TAG) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            // a quote opens a value only right after the = (spaces between are fine)
            (None, '"' | '\'') if t[..i].trim_end().ends_with('=') => quote = Some(c),
            (None, '>') => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// The attributes of a start tag, names lower case, values as written (entities stay).
fn attrs_of(tag: &str) -> Vec<(String, String)> {
    let inner = tag.trim_start_matches('<').trim_end_matches('>').trim_end_matches('/');
    let mut s = inner.trim_start_matches(|c: char| !c.is_whitespace());
    let mut out = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        let n = s.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(s.len());
        let name = s[..n].to_ascii_lowercase();
        s = s[n..].trim_start();
        let value = if let Some(v) = s.strip_prefix('=') {
            let v = v.trim_start();
            match v.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let end = v[1..].find(q).map_or(v.len(), |j| j + 1);
                    let val = v[1..end].to_owned();
                    s = v.get(end + 1..).unwrap_or("");
                    val
                }
                _ => {
                    let end = v.find(char::is_whitespace).unwrap_or(v.len());
                    let val = v[..end].to_owned();
                    s = &v[end..];
                    val
                }
            }
        } else {
            String::new()
        };
        if !name.is_empty() && !out.iter().any(|(k, _): &(String, String)| *k == name) {
            out.push((name, value));
        }
    }
    out
}

fn build_tag(name: &str, attrs: &[(String, String)]) -> String {
    let mut t = format!("<{name}");
    for (k, v) in attrs {
        t.push_str(&format!(" {k}=\"{}\"", v.replace('"', "&quot;")));
    }
    t.push('>');
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    const OUTLOOK: &str = "<html><head><style><!--\n@font-face {font-family:Calibri}\n\
        p.MsoNormal, li.MsoNormal\n\t{margin:0cm;\n\tfont-size:12.0pt;\n\tfont-family:\"Aptos\",sans-serif}\n\
        /* note */ a:link {color:blue}\n--></style></head><body lang=NL>\
        <table border=0 cellpadding=0 width=359 style='width:269.55pt;border-collapse:collapse'><tr>\
        <td style='border:none;border-bottom:solid #EB0000 2.25pt;padding:10.0pt 0cm 0cm 0cm;height:8.1pt'>\
        <p class=MsoNormal><span style='font-size:11.0pt'>Schelstraete Bart</span>\
        <a href=\"https://www.rackspace.com/\"><img border=0 width=103 height=34 \
        src=\"Sig_files/image002.png\" alt=Rackspace onerror=\"x()\"></a></p>\
        <script>alert(1)</script></td></tr></table></body></html>";

    fn import(html: &str) -> String {
        from_html(html, |src| (src == "Sig_files/image002.png").then(|| ("image/png".into(), PNG.to_vec())))
            .unwrap()
    }

    #[test]
    fn an_outlook_signature_keeps_its_look() {
        let t = import(OUTLOOK);
        assert!(t.starts_with(EXACT_SIGNATURE_MARK));
        // the class style is on the paragraph now
        assert!(t.contains("margin:0cm;font-size:12.0pt"), "{t}");
        // the red line, the padding and the picture size stay
        assert!(t.contains("border-bottom:solid #EB0000 2.25pt"), "{t}");
        assert!(t.contains("padding:10.0pt 0cm 0cm 0cm"));
        assert!(t.contains("width=\"103\"") && t.contains("height=\"34\""), "{t}");
        assert!(t.contains("src=\"data:image/png;base64,"), "{t}");
        assert!(t.contains("https://www.rackspace.com/"));
        // and nothing that runs
        assert!(!t.contains("alert") && !t.contains("onerror") && !t.contains("<style"));
        assert!(!t.contains("@font-face"));
    }

    #[test]
    fn pictures_outside_the_folder_are_not_read() {
        let dir = std::env::temp_dir().join(format!("km-sig-test-{}", std::process::id()));
        let inner = dir.join("sig");
        std::fs::create_dir_all(inner.join("Sig_files")).unwrap();
        std::fs::write(inner.join("Sig_files/a b.png"), PNG).unwrap();
        std::fs::write(dir.join("secret.png"), PNG).unwrap();
        std::fs::write(inner.join("Sig_files/fake.png"), b"not a picture").unwrap();
        assert!(picture_file(&inner, "Sig_files/a%20b.png").is_some());
        assert!(picture_file(&inner, "../secret.png").is_none());
        assert!(picture_file(&inner, "Sig_files/../../secret.png").is_none());
        assert!(picture_file(&inner, "/etc/passwd").is_none());
        assert!(picture_file(&inner, "file:///etc/passwd").is_none());
        assert!(picture_file(&inner, "Sig_files/fake.png").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// by hand: KM_SIG_FILE=x.htm KM_SIG_OUT=y.png cargo test draw_a_real_file -- --ignored
    #[test]
    #[ignore]
    fn draw_a_real_file() {
        let (Ok(file), Ok(out)) = (std::env::var("KM_SIG_FILE"), std::env::var("KM_SIG_OUT")) else {
            return;
        };
        let (name, text) = import_file(Path::new(&file)).unwrap();
        let a = super::super::sig_exact::drawn(&text).unwrap();
        std::fs::write(&out, &a.bytes).unwrap();
        std::fs::write(format!("{out}.txt"), &text).unwrap();
        eprintln!("{name}: {} bytes of text, {} bytes png", text.len(), a.bytes.len());
    }

    #[test]
    fn a_safe_link_becomes_the_real_one() {
        let h = "https://nam12.safelinks.protection.outlook.com/?url=https%3A%2F%2Ftwitter.com%2FRackspace&amp;data=05%7C01";
        assert_eq!(unwrap_safelink(h).as_deref(), Some("https://twitter.com/Rackspace"));
        assert_eq!(unwrap_safelink("https://example.com/?url=https%3A%2F%2Fx"), None);
        let bad = "https://eu.safelinks.protection.outlook.com/?url=javascript%3Aalert(1)";
        assert_eq!(unwrap_safelink(bad), None);
        let t = from_html(
            &format!("<p>x <a href=\"{h}\" title=\"Originele URL\">t</a></p>"),
            |_| None,
        )
        .unwrap();
        assert!(t.contains("href=\"https://twitter.com/Rackspace\"") && !t.contains("Originele"), "{t}");
    }

    #[test]
    fn windows_text_and_an_empty_file() {
        assert_eq!(decode(b"caf\xe9 \x80"), "café €");
        assert_eq!(decode("ok é".as_bytes()), "ok é");
        assert!(from_html("<html><body> </body></html>", |_| None).is_err());
    }

    #[test]
    fn a_signature_that_grows_too_big_stops_early() {
        let mut calls = 0;
        let out = map_tags(&"<p>".repeat(1000), 100, |_, _| {
            calls += 1;
            Some("x".repeat(50))
        });
        assert!(out.is_none());
        assert_eq!(calls, 3);
        assert_eq!(map_tags("a<b>c", 5, |_, _| None).as_deref(), Some("a<b>c"));
        assert_eq!(map_tags("a<b>cd", 5, |_, _| None), None);
        // a small file, but every tag gets 2 kB of css
        let css = format!("color:red;font-family:{}", "a".repeat(1900));
        let html = format!(
            "<style>.X {{{css}}}</style><body>{}</body>",
            "<p class=X>a</p>".repeat(2000)
        );
        let err = from_html(&html, |_| None).unwrap_err();
        assert!(err.to_string().contains("too big"), "{err}");
    }

    #[test]
    fn attributes_in_every_form() {
        let a = attrs_of("<img border=0 src='a b.png' alt=\"x>y\" hidden>");
        assert_eq!(
            a,
            vec![
                ("border".into(), "0".into()),
                ("src".into(), "a b.png".into()),
                ("alt".into(), "x>y".into()),
                ("hidden".into(), String::new()),
            ]
        );
        assert_eq!(tag_end("<a alt=\"x>y\">rest"), Some(13));
        // a quote in an unquoted value opens nothing
        assert_eq!(tag_end("<a title=it's>x'"), Some(14));
        let mut rules = HashMap::new();
        add_rules("@media print { p.A {color:red} } p.B {color:blue}", &mut rules);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[&("p".to_owned(), "b".to_owned())], "color:blue");
    }
}
