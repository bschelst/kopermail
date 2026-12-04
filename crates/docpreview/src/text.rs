// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Plain text files (.txt, .log, .csv) for the preview, cut at a limit.

/// at most this much of a text file is shown
pub const MAX_TEXT_BYTES: usize = 512 * 1024;
/// and at most this many lines
pub const MAX_LINES: usize = 5_000;
/// a line longer then this is cut (one huge line would make the layout slow)
const MAX_LINE_CHARS: usize = 2_000;

pub fn is_text_ext(ext: &str) -> bool {
    matches!(
        ext,
        "txt" | "log" | "csv" | "tsv" | "md" | "json" | "xml" | "yaml" | "yml" | "ini" | "cfg" | "conf"
    )
}

/// Bidi overrides and isolates, zero width signs and the BOM: they can turn text
/// around on screen ("exe.txt" that reads "txt.exe") or hide it, so they are left out.
fn hidden_sign(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200B}'..='\u{200F}' | '\u{FEFF}')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPreview {
    pub text: String,
    /// not all of the file is in `text`
    pub cut: bool,
}

/// The text to show: UTF-8 (a bad byte becomes a replacement character), CRLF as LF,
/// control characters other then tab left out. A file with many zero bytes is no text.
pub fn preview(bytes: &[u8]) -> Result<TextPreview, crate::Failure> {
    let sample = &bytes[..bytes.len().min(8192)];
    let zeros = sample.iter().filter(|b| **b == 0).count();
    if !sample.is_empty() && zeros * 100 > sample.len() {
        return Err(crate::Failure::Binary);
    }
    let mut cut = bytes.len() > MAX_TEXT_BYTES;
    let raw = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_TEXT_BYTES)]);
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut out = String::with_capacity(raw.len());
    for (n, line) in raw.split('\n').enumerate() {
        if n >= MAX_LINES {
            cut = true;
            break;
        }
        if n > 0 {
            out.push('\n');
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut chars = 0;
        for c in line.chars() {
            if chars >= MAX_LINE_CHARS {
                out.push('…');
                cut = true;
                break;
            }
            if c == '\t' || !(c.is_control() || hidden_sign(c)) {
                out.push(c);
                chars += 1;
            }
        }
    }
    Ok(TextPreview { text: out, cut })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_comes_through() {
        let p = preview(b"\xEF\xBB\xBFa,b\r\n1,2\r\n").unwrap();
        assert_eq!(p.text, "a,b\n1,2\n");
        assert!(!p.cut);
    }

    #[test]
    fn control_characters_and_bad_bytes() {
        let p = preview(b"bell\x07 esc\x1b[31m\ttab \xff end").unwrap();
        assert_eq!(p.text, "bell esc[31m\ttab \u{fffd} end");
    }

    #[test]
    fn signs_that_turn_or_hide_text_go() {
        let raw = "a\u{202E}gpj.exe\u{202C} b\u{200B}c\u{2066}d\u{2069} \u{FEFF}e\u{200F}";
        let p = preview(raw.as_bytes()).unwrap();
        assert_eq!(p.text, "agpj.exe bcd e");
    }

    #[test]
    fn binary_is_refused() {
        assert_eq!(preview(&[0u8; 100]).unwrap_err(), crate::Failure::Binary);
        assert!(preview(b"").unwrap().text.is_empty());
    }

    #[test]
    fn big_files_are_cut() {
        let big = "x\n".repeat(MAX_LINES + 10);
        let p = preview(big.as_bytes()).unwrap();
        assert!(p.cut);
        assert_eq!(p.text.lines().count(), MAX_LINES);
        let huge = vec![b'y'; MAX_TEXT_BYTES * 3];
        let p = preview(&huge).unwrap();
        assert!(p.cut);
        assert!(p.text.len() <= MAX_LINE_CHARS + 4);
        assert!(is_text_ext("log") && is_text_ext("csv") && !is_text_ext("exe"));
    }
}
