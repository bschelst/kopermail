// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The rtf body some mails only have (PR_RTF_COMPRESSED): unpacked (MS-OXRTFCP), then the
//! html taken out when the rtf wraps html (MS-OXRTFEX, `\fromhtml1`), else its plain text.
//! No real rtf layout, only what is needed to read the mail.

use anyhow::{Result, bail};

/// the most an unpacked rtf body may be
const MAX_RTF: usize = 32 * 1024 * 1024;
/// groups nested deeper than this are a broken or hostile body
const MAX_NESTING: usize = 512;

const PREBUF: &[u8] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";

const LZFU: u32 = 0x7546_5A4C;
const MELA: u32 = 0x414C_454D;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The rtf text of a compressed rtf value.
pub(crate) fn decompress(data: &[u8]) -> Result<Vec<u8>> {
    let (Some(raw_size), Some(kind)) = (u32_at(data, 4), u32_at(data, 8)) else { bail!("rtf header cut short") };
    let raw_size = (raw_size as usize).min(MAX_RTF);
    let body = data.get(16..).unwrap_or_default();
    if kind == MELA {
        return Ok(body.iter().copied().take(raw_size).collect());
    }
    if kind != LZFU {
        bail!("not a compressed rtf body");
    }
    let mut dict = [0u8; 4096];
    dict[..PREBUF.len()].copy_from_slice(PREBUF);
    let mut write = PREBUF.len();
    let mut out = Vec::with_capacity(raw_size.min(1 << 20));
    let mut at = 0;
    while at < body.len() && out.len() < raw_size {
        let control = body[at];
        at += 1;
        for bit in 0..8 {
            if out.len() >= raw_size || at >= body.len() {
                break;
            }
            if control & (1 << bit) == 0 {
                let c = body[at];
                at += 1;
                out.push(c);
                dict[write] = c;
                write = (write + 1) % 4096;
                continue;
            }
            let Some(pair) = body.get(at..at + 2) else { bail!("rtf body cut short") };
            at += 2;
            let token = u16::from_be_bytes([pair[0], pair[1]]);
            let offset = usize::from(token >> 4);
            let len = usize::from(token & 0xF) + 2;
            if offset == write {
                return Ok(out);
            }
            for i in 0..len {
                let c = dict[(offset + i) % 4096];
                out.push(c);
                dict[write] = c;
                write = (write + 1) % 4096;
            }
        }
    }
    Ok(out)
}

pub(crate) enum Converted {
    Html(String),
    Text(String),
}

/// A control word: its name and its number, when it has one.
fn control_word(b: &[u8], mut at: usize) -> (String, Option<i32>, usize) {
    let start = at;
    while at < b.len() && b[at].is_ascii_alphabetic() && at - start < 32 {
        at += 1;
    }
    let name = String::from_utf8_lossy(&b[start..at]).into_owned();
    let num_start = at;
    if at < b.len() && b[at] == b'-' {
        at += 1;
    }
    while at < b.len() && b[at].is_ascii_digit() && at - num_start < 10 {
        at += 1;
    }
    let num = std::str::from_utf8(&b[num_start..at]).ok().and_then(|s| s.parse().ok());
    // one space after a control word belongs to it
    if at < b.len() && b[at] == b' ' {
        at += 1;
    }
    (name, num, at)
}

#[derive(Clone, Copy, Default)]
struct Group {
    /// skipped: font table, colors, pictures, any \* destination we do not know
    skip: bool,
    /// inside \*\htmltag: html of the wrapped mail
    tag: bool,
    /// \htmlrtf on: rtf only, not part of the html
    rtf_only: bool,
    /// \ucN: how many fallback characters come after a \uN, None is the normal 1
    fallback: Option<usize>,
}

/// the windows code page when the rtf does not say one
const DEFAULT_CODEPAGE: u32 = 1252;

/// The bytes in the code page of the rtf up to here, as text. All together: in the asian
/// code pages one character can be two bytes.
fn flush(run: &mut Vec<u8>, codepage: u32, out: &mut Vec<u8>) {
    if !run.is_empty() {
        out.extend_from_slice(pst::decode_string8(run, codepage).as_bytes());
        run.clear();
    }
}

/// Past the fallback characters after a \uN, each is a plain one or a \'hh.
fn skip_fallback(b: &[u8], mut at: usize, count: usize) -> usize {
    for _ in 0..count {
        match b.get(at) {
            Some(b'\\') if b.get(at + 1) == Some(&b'\'') => at = (at + 4).min(b.len()),
            None | Some(b'\\' | b'{' | b'}') => break,
            Some(_) => at += 1,
        }
    }
    at
}

const SKIPPED: [&str; 9] = ["fonttbl", "colortbl", "stylesheet", "info", "pict", "object", "header", "footer", "listtable"];

/// The html a `\fromhtml1` body wraps, else the plain text of the rtf.
pub(crate) fn convert(b: &[u8]) -> Converted {
    let from_html = b.windows(10).take(4096).any(|w| w == b"\\fromhtml1");
    let mut out: Vec<u8> = Vec::new();
    let mut run: Vec<u8> = Vec::new();
    let mut codepage = DEFAULT_CODEPAGE;
    let mut stack = vec![Group::default()];
    let mut at = 0;
    let mut star = false;
    while at < b.len() && out.len() < MAX_RTF {
        let cur = stack.last().copied().unwrap_or_default();
        let keep = !cur.skip && (!from_html || cur.tag || !cur.rtf_only);
        match b[at] {
            b'{' => {
                flush(&mut run, codepage, &mut out);
                if stack.len() < MAX_NESTING {
                    stack.push(cur);
                }
                at += 1;
            }
            b'}' => {
                flush(&mut run, codepage, &mut out);
                if stack.len() > 1 {
                    stack.pop();
                }
                at += 1;
            }
            b'\\' => {
                let Some(&next) = b.get(at + 1) else { break };
                if next == b'\'' {
                    let hex = b.get(at + 2..at + 4).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                    if let (Some(c), true) = (hex, keep) {
                        run.push(c);
                    }
                    at += 4;
                    continue;
                }
                if !next.is_ascii_alphabetic() {
                    if next == b'*' {
                        star = true;
                    } else if keep && matches!(next, b'\\' | b'{' | b'}') {
                        run.push(next);
                    }
                    at += 2;
                    continue;
                }
                flush(&mut run, codepage, &mut out);
                let (word, num, end) = control_word(b, at + 1);
                at = end;
                let g = stack.last_mut();
                match (word.as_str(), g) {
                    ("htmltag", Some(g)) => {
                        g.tag = true;
                        g.skip = false;
                    }
                    ("htmlrtf", Some(g)) => g.rtf_only = num != Some(0),
                    ("ansicpg", _) => {
                        if let Some(cp) = num.and_then(|n| u32::try_from(n).ok()).filter(|n| *n != 0) {
                            codepage = cp;
                        }
                    }
                    ("uc", Some(g)) => g.fallback = num.and_then(|n| usize::try_from(n).ok()),
                    (w, Some(g)) if SKIPPED.contains(&w) || star => g.skip = true,
                    ("par" | "line", _) if keep && !from_html => out.push(b'\n'),
                    ("tab", _) if keep && !from_html => out.push(b'\t'),
                    ("u", _) if keep => {
                        if let Some(c) = num.and_then(|n| char::from_u32(u32::from(n as u16))) {
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                        }
                        at = skip_fallback(b, at, cur.fallback.unwrap_or(1));
                    }
                    _ => {}
                }
                star = false;
            }
            b'\r' | b'\n' => at += 1,
            c => {
                if keep {
                    run.push(c);
                }
                at += 1;
            }
        }
    }
    flush(&mut run, codepage, &mut out);
    let s = String::from_utf8_lossy(&out).into_owned();
    if from_html { Converted::Html(s) } else { Converted::Text(s.trim().to_owned()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prebuffer_is_the_one_of_the_spec() {
        assert_eq!(PREBUF.len(), 207);
    }

    /// the example of MS-OXRTFCP 4.1
    #[test]
    fn the_spec_example_unpacks() {
        let packed = [
            0x2d, 0x00, 0x00, 0x00, 0x2b, 0x00, 0x00, 0x00, 0x4c, 0x5a, 0x46, 0x75, 0xf1, 0xc5, 0xc7, 0xa7, 0x03, 0x00, 0x0a, 0x00, 0x72, 0x63,
            0x70, 0x67, 0x31, 0x32, 0x35, 0x42, 0x32, 0x0a, 0xf3, 0x20, 0x68, 0x65, 0x6c, 0x09, 0x00, 0x20, 0x62, 0x77, 0x05, 0xb0, 0x6c, 0x64,
            0x7d, 0x0a, 0x80, 0x0f, 0xa0,
        ];
        let out = decompress(&packed).unwrap();
        assert_eq!(out, b"{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n");
    }

    #[test]
    fn plain_rtf_becomes_text() {
        let Converted::Text(t) = convert(b"{\\rtf1\\ansi{\\fonttbl{\\f0 Arial;}}\\pard Hello\\par W\\'e9reld\\u8364?}") else { panic!() };
        assert_eq!(t, "Hello\nWéreld€");
    }

    #[test]
    fn the_code_page_of_the_header_is_used() {
        let text = |rtf: &[u8]| match convert(rtf) {
            Converted::Text(t) => t,
            Converted::Html(_) => panic!("no html in there"),
        };
        // no code page: windows-1252, where 80 is the euro and not a control character
        assert_eq!(text(b"{\\rtf1\\ansi 5 \\'80}"), "5 €");
        assert_eq!(text(b"{\\rtf1\\ansi\\ansicpg1251 \\'cf\\'f0\\'e8}"), "При");
        // two bytes for one character
        assert_eq!(text(b"{\\rtf1\\ansi\\ansicpg932 \\'93\\'fa}"), "日");
    }

    #[test]
    fn the_fallback_after_a_unicode_character_goes() {
        let Converted::Text(t) = convert(b"{\\rtf1\\ansi a\\u8364\\'80b{\\uc0 \\u8364 c}\\uc2\\u8364 ??d}") else { panic!() };
        assert_eq!(t, "a€b€c€d");
    }

    #[test]
    fn wrapped_html_comes_out() {
        let rtf = b"{\\rtf1\\ansi\\fromhtml1 {\\*\\htmltag19 <html>}{\\*\\htmltag64 <p>}\\htmlrtf {\\b\\htmlrtf0 Hi\\htmlrtf }\\htmlrtf0 {\\*\\htmltag72 </p>}}";
        let Converted::Html(h) = convert(rtf) else { panic!() };
        assert_eq!(h.replace(' ', ""), "<html><p>Hi</p>");
    }

    #[test]
    fn junk_ends_without_panic() {
        for junk in [&b""[..], b"\\", b"{{{{", b"}}}}", b"\\'", b"\\u-", &[0xFF; 64]] {
            let _ = convert(junk);
            let _ = decompress(junk);
        }
        let mut lie = vec![0u8; 16];
        lie[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        lie[8..12].copy_from_slice(&LZFU.to_le_bytes());
        lie.extend([0xFF; 40]);
        assert!(decompress(&lie).is_err() || decompress(&lie).is_ok_and(|o| o.len() < MAX_RTF));
    }
}
