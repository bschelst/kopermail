// patched copy of xim-ctext 0.3.0 by Riey (MIT), https://github.com/Riey/xim-rs
// changed for kopermail, see compound_text_to_utf8 below

//! Currently only support utf8 mode

#![no_std]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

#[cfg(feature = "std")]
use std::io::{self, Write};

const UTF8_START: &[u8] = &[0x1B, 0x25, 0x47];
const UTF8_END: &[u8] = &[0x1B, 0x25, 0x40];

/// Wrapper for reduce allocation
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct CText<'s> {
    utf8: &'s str,
}

impl<'s> fmt::Debug for CText<'s> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.utf8)
    }
}

impl<'s> fmt::Display for CText<'s> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.utf8)
    }
}

impl<'s> CText<'s> {
    pub const fn new(utf8: &'s str) -> Self {
        Self { utf8 }
    }

    pub const fn len(self) -> usize {
        self.utf8.len() + UTF8_START.len() + UTF8_END.len()
    }

    #[cfg(feature = "std")]
    pub fn write(self, mut out: impl Write) -> io::Result<usize> {
        let mut writed = 0;
        writed += out.write(UTF8_START)?;
        writed += out.write(self.utf8.as_bytes())?;
        writed += out.write(UTF8_END)?;
        Ok(writed)
    }
}

/// Encoding utf8 to COMPOUND_TEXT with utf8 escape
pub fn utf8_to_compound_text(text: &str) -> Vec<u8> {
    let mut ret = Vec::with_capacity(text.len() + 6);
    ret.extend_from_slice(UTF8_START);
    ret.extend_from_slice(text.as_bytes());
    ret.extend_from_slice(UTF8_END);
    ret
}

#[derive(Debug, Clone)]
pub enum DecodeError {
    InvalidEncoding,
    UnsupportedEncoding,
    Utf8Error(alloc::string::FromUtf8Error),
}

impl From<alloc::string::FromUtf8Error> for DecodeError {
    fn from(err: alloc::string::FromUtf8Error) -> Self {
        DecodeError::Utf8Error(err)
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEncoding => write!(f, "Invalid compound text"),
            Self::UnsupportedEncoding => write!(f, "This encoding is not supported yet"),
            Self::Utf8Error(e) => write!(f, "Not a valid utf8 {}", e),
        }
    }
}

// kopermail: from here the decoder is rewriten. the original one read every unescaped
// high byte as utf-8, but xim sends latin-1 there (e = 0xE9), so typing an accent
// crashed the app trough the expect() in zed-xim. this one never fails, bytes it
// does not know are dropped.

/// a character set as COMPOUND_TEXT puts it in GL or GR
#[derive(Clone, Copy)]
enum Set {
    /// ascii in GL, the iso 8859-1 right half in GR, both are the default
    Latin1,
    /// a other 96 char right half, one byte a char
    Single(&'static encoding_rs::Encoding),
    /// a 94x94 set, two bytes a char, decoded as euc
    Double(&'static encoding_rs::Encoding),
    /// a set we dont know, its chars are dropped
    Unknown,
}

fn single_set(fin: u8) -> Set {
    use encoding_rs::*;
    match fin {
        b'A' => Set::Latin1,
        b'B' => Set::Single(ISO_8859_2),
        b'C' => Set::Single(ISO_8859_3),
        b'D' => Set::Single(ISO_8859_4),
        b'F' => Set::Single(ISO_8859_7),
        b'G' => Set::Single(ISO_8859_6),
        b'H' => Set::Single(ISO_8859_8),
        b'L' => Set::Single(ISO_8859_5),
        // thai 8859-11, windows-874 has the same right half
        b'T' => Set::Single(WINDOWS_874),
        // 8859-9, the right half is the same as windows-1254
        b'M' => Set::Single(WINDOWS_1254),
        b'V' => Set::Single(ISO_8859_10),
        b'Y' => Set::Single(ISO_8859_13),
        b'_' => Set::Single(ISO_8859_14),
        b'b' => Set::Single(ISO_8859_15),
        b'f' => Set::Single(ISO_8859_16),
        _ => Set::Unknown,
    }
}

fn double_set(fin: u8) -> Set {
    match fin {
        b'A' => Set::Double(encoding_rs::GBK),
        b'B' => Set::Double(encoding_rs::EUC_JP),
        b'C' => Set::Double(encoding_rs::EUC_KR),
        _ => Set::Unknown,
    }
}

fn push_decoded(out: &mut String, enc: &'static encoding_rs::Encoding, bytes: &[u8]) {
    out.push_str(&enc.decode_without_bom_handling(bytes).0);
}

/// puts the char at bytes[i] in out and gives back how many bytes it used
fn put(out: &mut String, set: Set, bytes: &[u8], i: usize, gr: bool) -> usize {
    let b = bytes[i];
    match set {
        // char::from(u8) is latin-1, for GL that is plain ascii
        Set::Latin1 => out.push(char::from(b)),
        Set::Single(enc) if gr => push_decoded(out, enc, &[b]),
        Set::Single(_) => out.push(char::from(b)),
        Set::Double(enc) => {
            let range = if gr { 0xA1..=0xFE } else { 0x21..=0x7E };
            return match bytes.get(i + 1).copied() {
                Some(next) if range.contains(&b) && range.contains(&next) => {
                    push_decoded(out, enc, &[b | 0x80, next | 0x80]);
                    2
                }
                // half a char, dropped
                _ => 1,
            };
        }
        Set::Unknown => {}
    }
    1
}

/// handles a escape sequence, i points just after the ESC. gives back where to go on
fn escape(bytes: &[u8], mut i: usize, gl: &mut Set, gr: &mut Set, out: &mut String) -> usize {
    match (bytes.get(i).copied(), bytes.get(i + 1).copied()) {
        // utf-8 segment till ESC % @ or the end
        (Some(b'%'), Some(b'G')) => {
            let start = i + 2;
            let end = bytes[start..]
                .windows(UTF8_END.len())
                .position(|w| w == UTF8_END)
                .map_or(bytes.len(), |p| start + p);
            out.push_str(&String::from_utf8_lossy(&bytes[start..end]));
            return (end + UTF8_END.len()).min(bytes.len());
        }
        // extended segment ESC % / F M L, the length is in M and L, we skip it
        (Some(b'%'), Some(b'/')) => {
            return match (bytes.get(i + 3).copied(), bytes.get(i + 4).copied()) {
                (Some(m), Some(l)) => {
                    let len = (usize::from(m & 0x7F) << 7) | usize::from(l & 0x7F);
                    (i + 5).saturating_add(len).min(bytes.len())
                }
                _ => bytes.len(),
            };
        }
        _ => {}
    }
    let start = i;
    while matches!(bytes.get(i).copied(), Some(0x20..=0x2F)) {
        i += 1;
    }
    let Some(fin) = bytes.get(i).copied() else {
        return bytes.len();
    };
    if !(0x30..=0x7E).contains(&fin) {
        // broken escape, go on with the byte after it
        return i;
    }
    match &bytes[start..i] {
        b"(" => *gl = if matches!(fin, b'B' | b'J') { Set::Latin1 } else { Set::Unknown },
        // a 94 char set in GR (jis katakana and such), we dont have those
        b")" => *gr = Set::Unknown,
        b"-" => *gr = single_set(fin),
        b"$" | b"$(" => *gl = double_set(fin),
        b"$)" => *gr = double_set(fin),
        _ => {}
    }
    i + 1
}

/// skips a CSI (0x9B) sequence, those only set the text direction
fn skip_csi(bytes: &[u8], mut i: usize) -> usize {
    while matches!(bytes.get(i).copied(), Some(0x20..=0x3F)) {
        i += 1;
    }
    if matches!(bytes.get(i).copied(), Some(0x40..=0x7E)) {
        i += 1;
    }
    i
}

/// Decodes COMPOUND_TEXT to utf8. Never gives a error, unknown bytes are dropped.
pub fn compound_text_to_utf8(bytes: &[u8]) -> Result<String, DecodeError> {
    // some input methods send plain utf-8 without escape, that worked before so keep it
    // only ESC counts here, 0x9B is also a normal utf-8 continuation byte (u with ^, s with ')
    if !bytes.contains(&0x1B) {
        if let Ok(s) = core::str::from_utf8(bytes) {
            return Ok(String::from(s));
        }
    }
    let mut out = String::with_capacity(bytes.len());
    let (mut gl, mut gr) = (Set::Latin1, Set::Latin1);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i = match b {
            0x1B => escape(bytes, i + 1, &mut gl, &mut gr, &mut out),
            0x9B => skip_csi(bytes, i + 1),
            0x09 | 0x0A | 0x0D | 0x20 => {
                out.push(char::from(b));
                i + 1
            }
            0x21..=0x7E => i + put(&mut out, gl, bytes, i, false),
            0xA0..=0xFF => i + put(&mut out, gr, bytes, i, true),
            // other control bytes mean nothing in text
            _ => i + 1,
        };
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::compound_text_to_utf8 as dec;

    #[test]
    fn korean() {
        const UTF8: &str = "가나다";
        const COMP: &[u8] = &[
            27, 37, 71, 234, 176, 128, 235, 130, 152, 235, 139, 164, 27, 37, 64,
        ];
        assert_eq!(crate::utf8_to_compound_text(UTF8), COMP);
        assert_eq!(dec(COMP).unwrap(), UTF8);
    }

    #[test]
    fn iso_2011_jp() {
        const UTF8: &str = "東京";
        const COMP: &[u8] = &[27, 36, 40, 66, 69, 108, 53, 126];
        assert_eq!(dec(COMP).unwrap(), UTF8);
    }

    #[test]
    fn french_accents_from_ibus_are_latin1() {
        assert_eq!(dec(&[0xE9]).unwrap(), "é");
        assert_eq!(dec(&[0xE0]).unwrap(), "à");
        assert_eq!(dec(&[0xE7]).unwrap(), "ç");
        assert_eq!(dec(&[0xE8]).unwrap(), "è");
        assert_eq!(dec(b"caf\xe9").unwrap(), "café");
    }

    #[test]
    fn oe_comes_as_latin9() {
        assert_eq!(dec(&[0x1B, 0x2D, 0x62, 0xBD]).unwrap(), "œ");
        assert_eq!(dec(&[0x1B, 0x2D, 0x62, 0xA4]).unwrap(), "€");
        // back to latin-1 for the right half
        assert_eq!(dec(&[0x1B, 0x2D, 0x62, 0xBD, 0x1B, 0x2D, 0x41, 0xE9]).unwrap(), "œé");
    }

    #[test]
    fn plain_utf8_without_escape_still_works() {
        assert_eq!(dec("가é".as_bytes()).unwrap(), "가é");
        assert_eq!(dec(b"").unwrap(), "");
        // 0x9B in there (U with ^ is C3 9B) is utf-8, not a CSI
        assert_eq!(dec("Û1 ś ě".as_bytes()).unwrap(), "Û1 ś ě");
    }

    #[test]
    fn utf8_segment_without_end_or_too_short() {
        assert_eq!(dec(&[0x1B, 0x25, 0x47, 0xC3, 0xA9]).unwrap(), "é");
        assert_eq!(dec(&[0x1B, 0x25, 0x47]).unwrap(), "");
        assert_eq!(dec(&[0x1B, 0x25]).unwrap(), "");
        assert_eq!(dec(&[0x1B]).unwrap(), "");
    }

    #[test]
    fn katakana_in_gr_is_dropped_not_read_as_latin1() {
        assert_eq!(dec(&[0x1B, 0x29, 0x49, 0xB1, 0x1B, 0x2D, 0x41, 0xE9]).unwrap(), "é");
    }

    #[test]
    fn ascii_set_switch_is_ignored_in_the_text() {
        assert_eq!(dec(b"a\x1b(Bb").unwrap(), "ab");
    }

    #[test]
    fn no_input_makes_it_panic() {
        for a in 0..=255u8 {
            let _ = dec(&[a]).unwrap();
            for b in 0..=255u8 {
                let _ = dec(&[0x1B, a, b]).unwrap();
                let _ = dec(&[0x1B, 0x24, 0x29, 0x42, a, b]).unwrap();
                let _ = dec(&[0x1B, 0x25, 0x2F, 0x31, a, b, 0x41]).unwrap();
                let _ = dec(&[0x9B, a, b]).unwrap();
            }
        }
    }
}
