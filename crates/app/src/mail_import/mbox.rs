// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reads an mbox file mail by mail (Thunderbird, Apple Mail, Google Takeout). The file
//! is streamed, so a mbox of some GB never sits in memory: only one mail at a time, and
//! a mail over the cap is counted and skipped without keeping it.

use std::io::{self, BufRead, Read as _};

/// a line is read in pieces of at most this, one long line can not fill the memory
const LINE_MAX: u64 = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Mail(Vec<u8>),
    /// a mail bigger then the cap, with its size
    TooBig(u64),
}

pub(crate) struct MboxReader<R> {
    input: R,
    cap: u64,
    /// the "From " line of the next mail was read already
    have_from: bool,
    read: u64,
}

fn is_blank(line: &[u8]) -> bool {
    line == b"\n" || line == b"\r\n"
}

/// "From x Mon Jan  1 10:00:00 2024" has a time hh:mm in it
fn looks_dated(line: &[u8]) -> bool {
    line.windows(5).any(|w| {
        w[0].is_ascii_digit()
            && w[1].is_ascii_digit()
            && w[2] == b':'
            && w[3].is_ascii_digit()
            && w[4].is_ascii_digit()
    })
}

/// The line between two mails. After a blank line any "From " counts, else only one with
/// a time in it, so a body line "From now on..." that was not escaped stays in the mail.
pub(crate) fn is_separator(line: &[u8], prev_blank: bool) -> bool {
    line.starts_with(b"From ") && (prev_blank || looks_dated(line))
}

/// ">From " and ">>From " lose one '>' (mboxrd escaping), other lines stay
pub(crate) fn unescape(line: &[u8]) -> &[u8] {
    let n = line.iter().take_while(|b| **b == b'>').count();
    if n > 0 && line[n..].starts_with(b"From ") {
        &line[1..]
    } else {
        line
    }
}

/// the blank line before the next "From " is of the file, not of the mail
fn trim_one_blank(mail: &mut Vec<u8>) {
    if mail.ends_with(b"\r\n\r\n") {
        mail.truncate(mail.len() - 2);
    } else if mail.ends_with(b"\n\n") {
        mail.truncate(mail.len() - 1);
    }
}

impl<R: BufRead> MboxReader<R> {
    pub(crate) fn new(input: R, cap: u64) -> Self {
        Self {
            input,
            cap,
            have_from: false,
            read: 0,
        }
    }

    /// bytes of the file read so far, for the progress
    pub(crate) fn bytes_read(&self) -> u64 {
        self.read
    }

    /// one piece of a line, empty at the end of the file
    fn piece(&mut self, buf: &mut Vec<u8>) -> io::Result<()> {
        buf.clear();
        let n = (&mut self.input).take(LINE_MAX).read_until(b'\n', buf)?;
        self.read += n as u64;
        Ok(())
    }

    /// The next mail, None at the end. Text before the first "From " is no mail.
    pub(crate) fn next_mail(&mut self) -> io::Result<Option<Item>> {
        let mut line = Vec::new();
        let (mut at_start, mut prev_blank) = (true, true);
        while !self.have_from {
            self.piece(&mut line)?;
            if line.is_empty() {
                return Ok(None);
            }
            if at_start && is_separator(&line, prev_blank) {
                break;
            }
            at_start = line.ends_with(b"\n");
            prev_blank = at_start && is_blank(&line);
        }
        self.have_from = false;
        let mut mail = Vec::new();
        let mut size = 0u64;
        let mut too_big = false;
        let (mut at_start, mut prev_blank) = (true, false);
        loop {
            self.piece(&mut line)?;
            if line.is_empty() {
                break;
            }
            if at_start && is_separator(&line, prev_blank) {
                self.have_from = true;
                break;
            }
            let ends = line.ends_with(b"\n");
            let text = if at_start { unescape(&line) } else { &line[..] };
            size += text.len() as u64;
            if !too_big && size > self.cap {
                too_big = true;
                mail = Vec::new();
            }
            if !too_big {
                mail.extend_from_slice(text);
            }
            prev_blank = at_start && ends && is_blank(&line);
            at_start = ends;
        }
        if too_big {
            return Ok(Some(Item::TooBig(size)));
        }
        trim_one_blank(&mut mail);
        Ok(Some(Item::Mail(mail)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &[u8], cap: u64) -> Vec<Item> {
        let mut r = MboxReader::new(text, cap);
        let mut out = Vec::new();
        while let Some(m) = r.next_mail().unwrap() {
            out.push(m);
        }
        assert_eq!(r.bytes_read(), text.len() as u64);
        out
    }

    #[test]
    fn splits_on_from_lines() {
        let text = b"From a@b Mon Jan  1 10:00:00 2024\nSubject: one\n\nbody 1\n\nFrom c@d Tue Jan  2 11:00:00 2024\nSubject: two\n\nbody 2\n";
        let got = all(text, 1 << 20);
        assert_eq!(
            got,
            vec![
                Item::Mail(b"Subject: one\n\nbody 1\n".to_vec()),
                Item::Mail(b"Subject: two\n\nbody 2\n".to_vec()),
            ]
        );
    }

    #[test]
    fn unescapes_from_and_keeps_body_lines() {
        let text = b"From x Mon Jan  1 10:00:00 2024\nSubject: s\n\n>From the start\n>>From deeper\nFrom now on no time here\n";
        let got = all(text, 1 << 20);
        assert_eq!(
            got,
            vec![Item::Mail(
                b"Subject: s\n\nFrom the start\n>From deeper\nFrom now on no time here\n".to_vec()
            )]
        );
        assert_eq!(unescape(b">x"), b">x");
        assert_eq!(unescape(b">From a"), b"From a");
    }

    #[test]
    fn crlf_and_junk_before_first() {
        let text = b"junk line\r\nFrom x Mon Jan  1 10:00:00 2024\r\nA: b\r\n\r\nhi\r\n\r\n";
        assert_eq!(
            all(text, 1 << 20),
            vec![Item::Mail(b"A: b\r\n\r\nhi\r\n".to_vec())]
        );
        assert!(all(b"", 10).is_empty());
        assert!(all(b"no mbox at all\n", 10).is_empty());
    }

    #[test]
    fn too_big_is_skipped_and_the_next_still_comes() {
        let mut text = b"From x Mon Jan  1 10:00:00 2024\nA: b\n\n".to_vec();
        text.extend(std::iter::repeat_n(b'a', 300_000));
        text.extend(b"\n\nFrom y Mon Jan  1 10:00:00 2024\nA: c\n\nsmall\n");
        let got = all(&text, 1000);
        assert!(matches!(got[0], Item::TooBig(n) if n > 300_000));
        assert_eq!(got[1], Item::Mail(b"A: c\n\nsmall\n".to_vec()));
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn separator_rules() {
        assert!(is_separator(b"From a Mon Jan  1 10:00:00 2024\n", false));
        assert!(is_separator(b"From a\n", true));
        assert!(!is_separator(b"From a\n", false));
        assert!(!is_separator(b"from a 10:00\n", true));
    }
}
