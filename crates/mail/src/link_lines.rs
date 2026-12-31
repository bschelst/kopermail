// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The "[1]: https://..." lines under a mail as plain text. html2text writes the address
//! with every ? = & and # as %3F, a link of a newsletter does not open any more then.
//! Here they come like they are in the mail, only control and hidden characters stay a code. All
//! the rest is the plain decorator of html2text.

use html2text::render::{PlainDecorator, TaggedLine, TextDecorator};

#[derive(Clone, Debug)]
pub(crate) struct LinkLines(PlainDecorator);

impl LinkLines {
    pub(crate) fn new() -> Self {
        Self(PlainDecorator::new())
    }
}

/// Can not be seen, or only as a blank: with that a address looks like an other one. The
/// list of unicode (Default_Ignorable_Code_Point), and every kind of space.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || c.is_whitespace()
        || crate::attachments::turns_text(c)
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200d}' | '\u{2060}'..='\u{206f}' | '\u{2800}'
            | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// The address like it was before html2text encoded it. What is hidden stays a %XX code: a
/// escape code never goes to a terminal, and the link still opens the same page. Taken out
/// it could be an other domain. Tabs and line ends do go, a browser drops those too.
fn address(encoded: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
    let raw = encoded.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        match (raw[i], hex(raw.get(i + 1)), hex(raw.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    let text = String::from_utf8_lossy(&out);
    let mut shown = String::with_capacity(text.len());
    // the ends without blanks and control characters, also like a browser
    for c in text.trim_matches(|c: char| c <= ' ').chars() {
        match c {
            '\t' | '\n' | '\r' => {}
            c if hidden(c) => {
                let mut buf = [0; 4];
                shown.extend(c.encode_utf8(&mut buf).bytes().map(|b| format!("%{b:02X}")));
            }
            c => shown.push(c),
        }
    }
    shown
}

impl TextDecorator for LinkLines {
    type Annotation = ();

    fn finalise(&mut self, urls: Vec<String>) -> Vec<TaggedLine<()>> {
        urls.iter()
            .enumerate()
            .map(|(i, u)| TaggedLine::from_string(format!("[{}]: {}", i + 1, address(u)), &()))
            .collect()
    }

    fn decorate_link_start(&mut self, url: &str) -> (String, ()) {
        self.0.decorate_link_start(url)
    }
    fn decorate_link_end(&mut self) -> String {
        self.0.decorate_link_end()
    }
    fn decorate_em_start(&self) -> (String, ()) {
        self.0.decorate_em_start()
    }
    fn decorate_em_end(&self) -> String {
        self.0.decorate_em_end()
    }
    fn decorate_strong_start(&self) -> (String, ()) {
        self.0.decorate_strong_start()
    }
    fn decorate_strong_end(&self) -> String {
        self.0.decorate_strong_end()
    }
    fn decorate_strikeout_start(&self) -> (String, ()) {
        self.0.decorate_strikeout_start()
    }
    fn decorate_strikeout_end(&self) -> String {
        self.0.decorate_strikeout_end()
    }
    fn decorate_code_start(&self) -> (String, ()) {
        self.0.decorate_code_start()
    }
    fn decorate_code_end(&self) -> String {
        self.0.decorate_code_end()
    }
    fn quote_prefix(&self) -> String {
        self.0.quote_prefix()
    }
    fn unordered_item_prefix(&self) -> String {
        self.0.unordered_item_prefix()
    }
    fn decorate_preformat_first(&self) {}
    fn decorate_preformat_cont(&self) {}
    fn decorate_image(&mut self, src: &str, title: &str) -> (String, ()) {
        self.0.decorate_image(src, title)
    }
    fn header_prefix(&self, level: usize) -> String {
        self.0.header_prefix(level)
    }
    fn ordered_item_prefix(&self, i: i64) -> String {
        self.0.ordered_item_prefix(i)
    }
    fn make_subblock_decorator(&self) -> Self {
        self.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_comes_back_like_it_was() {
        assert_eq!(address("https://e.com/a%3Fb%3D1%26c%3D2%23d"), "https://e.com/a?b=1&c=2#d");
        // a %20 of the mail itself is encoded once more, and stays %20
        assert_eq!(address("https://e.com/a%2520b"), "https://e.com/a%20b");
        assert_eq!(address("https://e.com/%C3%A9"), "https://e.com/\u{e9}");
        // a escape code never gets out
        assert_eq!(address("https://e.com/%1B%5D0%3Bx%07%C2%9By"), "https://e.com/%1B]0;x%07%C2%9By");
        // the ends and the line breaks go, like in a browser
        assert_eq!(address("%20%0Ahttps://e.com/a%0D%0A%09b%1B%20"), "https://e.com/ab");
        // turned around, not to be seen, or a blank: to be seen now, and still the same link
        for code in [
            "%E2%80%AE", "%E2%81%A9", "%E2%80%8B", "%EF%BB%BF", "%C2%AD", "%E2%80%A8", "%F3%A0%81%81",
            "%E3%85%A4", "%EF%BE%A0", "%E1%85%9F", "%E1%A0%8B", "%EF%B8%8F", "%E2%81%AA", "%E2%A0%80",
            "%E3%80%80", "%C2%A0", "%F3%A0%84%80", "%F0%9D%85%B3", "%F0%9B%B2%A0",
        ] {
            let link = format!("https://a{code}b.example/x{code}y");
            assert_eq!(address(&link), link);
        }
        // a space in the middle of a link
        assert_eq!(address("https://e.com/a%20b"), "https://e.com/a%20b");
        // persian and indic names need these two, without them it is an other domain
        assert_eq!(address("https://%D9%86%E2%80%8C%D8%A7.example"), "https://\u{646}%E2%80%8C\u{627}.example");
        // never made by html2text, still no crash
        assert_eq!(address("%"), "%");
        assert_eq!(address("a%4"), "a%4");
        assert_eq!(address("%zz%FF"), "%zz\u{fffd}");
    }
}
