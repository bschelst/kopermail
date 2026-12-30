// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The "[1]: https://..." lines under a mail as plain text. html2text writes the address
//! with every ? = & and # as %3F, a link of a newsletter does not open any more then.
//! Here they come like they are in the mail, only without control and hidden characters. All the rest
//! is the plain decorator of html2text.

use html2text::render::{PlainDecorator, TaggedLine, TextDecorator};

#[derive(Clone, Debug)]
pub(crate) struct LinkLines(PlainDecorator);

impl LinkLines {
    pub(crate) fn new() -> Self {
        Self(PlainDecorator::new())
    }
}

/// The address like it was before html2text encoded it. A escape code in it would go to
/// a terminal, so no control characters. And nothing that turns the text around or can not
/// be seen, with that a address looks like an other one.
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
    let hidden = |c: char| {
        matches!(c, '\u{ad}' | '\u{34f}' | '\u{180e}' | '\u{200b}'..='\u{200d}' | '\u{2028}' | '\u{2029}'
            | '\u{2060}'..='\u{2064}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    String::from_utf8_lossy(&out)
        .chars()
        .filter(|c| !c.is_control() && !crate::attachments::turns_text(*c) && !hidden(*c))
        .collect()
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
        assert_eq!(address("https://e.com/%1B%5D0%3Bx%07%0A%C2%9B"), "https://e.com/]0;x");
        // turned around or not to be seen
        assert_eq!(address("https://e.com/%E2%80%AEmoc.knab%E2%81%A9%E2%80%8B%EF%BB%BF"), "https://e.com/moc.knab");
        assert_eq!(address("https://e.com/a%C2%ADb%E2%80%A8c%F3%A0%81%81d"), "https://e.com/abcd");
        // never made by html2text, still no crash
        assert_eq!(address("%"), "%");
        assert_eq!(address("a%4"), "a%4");
        assert_eq!(address("%zz%FF"), "%zz\u{fffd}");
    }
}
