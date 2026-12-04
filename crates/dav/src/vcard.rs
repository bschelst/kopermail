// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Contacts as vCard (3.0 and 4.0). We read the fields the app shows and write a new
//! card, or change only those fields in an existing one: a photo, the address, birthday
//! and fields of other apps stay as they were.

use crate::text::{escape, fold_all, param, split_line, split_unescaped, unescape, unfold};

const MAX_FIELD: usize = 1000;
const MAX_LIST: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Phone {
    /// the TYPE as written, lower case ("cell", "work,voice"), empty when none
    pub kind: String,
    pub number: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Card {
    pub uid: String,
    pub full_name: String,
    pub given: String,
    pub family: String,
    pub emails: Vec<String>,
    pub phones: Vec<Phone>,
    pub org: String,
    pub title: String,
    pub note: String,
    pub categories: Vec<String>,
}

fn clip(s: &str) -> String {
    s.chars().filter(|c| *c == '\n' || !c.is_control()).take(MAX_FIELD).collect()
}

fn read_line(card: &mut Card, name: &str, params: &str, value: &str) {
    match name {
        "UID" => card.uid = clip(&unescape(value)),
        "FN" => card.full_name = clip(&unescape(value)),
        "N" => {
            let parts = split_unescaped(value, ';');
            card.family = clip(&unescape(parts.first().map_or("", String::as_str)));
            card.given = clip(&unescape(parts.get(1).map_or("", String::as_str)));
        }
        "EMAIL" if card.emails.len() < MAX_LIST => {
            let v = clip(unescape(value).trim());
            if !v.is_empty() {
                card.emails.push(v);
            }
        }
        "TEL" if card.phones.len() < MAX_LIST => {
            let number = clip(unescape(value).trim().trim_start_matches("tel:"));
            // vcard 2.1 writes TEL;CELL: without TYPE=
            let kind = param(params, "TYPE")
                .map(str::to_owned)
                .unwrap_or_else(|| params.split(';').filter(|p| !p.contains('=')).collect::<Vec<_>>().join(","))
                .to_ascii_lowercase();
            if !number.is_empty() {
                card.phones.push(Phone { kind: clip(&kind), number });
            }
        }
        "ORG" => {
            card.org = clip(&unescape(split_unescaped(value, ';').first().map_or("", String::as_str)));
        }
        "TITLE" => card.title = clip(&unescape(value)),
        "NOTE" => card.note = clip(&unescape(value)),
        "CATEGORIES" => {
            card.categories = split_unescaped(value, ',')
                .iter()
                .map(|c| clip(unescape(c).trim()))
                .filter(|c| !c.is_empty())
                .take(MAX_LIST)
                .collect();
        }
        _ => {}
    }
}

/// The first card in the text. None when there is none (or it has no name nor address).
pub fn parse(text: &str) -> Option<Card> {
    if text.len() > crate::MAX_ITEM {
        return None;
    }
    let mut card = Card::default();
    let mut inside = false;
    let mut depth = 0;
    for l in unfold(text) {
        let Some((name, params, value)) = split_line(&l) else { continue };
        match name.as_str() {
            "BEGIN" if value.eq_ignore_ascii_case("VCARD") => {
                if inside {
                    depth += 1;
                }
                inside = true;
            }
            "END" if value.eq_ignore_ascii_case("VCARD") && inside => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ if inside && depth == 0 => read_line(&mut card, &name, params, value),
            _ => {}
        }
    }
    if card.full_name.is_empty() {
        card.full_name = format!("{} {}", card.given, card.family).trim().to_owned();
    }
    if card.full_name.is_empty() {
        card.full_name = card.emails.first().cloned().unwrap_or_default();
    }
    (inside && !card.full_name.is_empty()).then_some(card)
}

/// "Jan de Vries" -> ("Jan", "de Vries"): the first word is the first name.
pub fn split_name(full: &str) -> (String, String) {
    match full.trim().split_once(' ') {
        Some((g, f)) => (g.to_owned(), f.trim().to_owned()),
        None => (full.trim().to_owned(), String::new()),
    }
}

fn field_lines(c: &Card) -> Vec<String> {
    let (given, family) = if c.given.is_empty() && c.family.is_empty() {
        split_name(&c.full_name)
    } else {
        (c.given.clone(), c.family.clone())
    };
    let mut l = vec![
        format!("FN:{}", escape(&c.full_name)),
        format!("N:{};{};;;", escape(&family), escape(&given)),
    ];
    l.extend(c.emails.iter().take(MAX_LIST).map(|e| format!("EMAIL;TYPE=INTERNET:{}", escape(e))));
    for p in c.phones.iter().take(MAX_LIST) {
        let kind: String = p
            .kind
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == ',' || *ch == '-')
            .collect();
        if kind.is_empty() {
            l.push(format!("TEL:{}", escape(&p.number)));
        } else {
            l.push(format!("TEL;TYPE={kind}:{}", escape(&p.number)));
        }
    }
    if !c.org.is_empty() {
        l.push(format!("ORG:{}", escape(&c.org)));
    }
    if !c.title.is_empty() {
        l.push(format!("TITLE:{}", escape(&c.title)));
    }
    l
}

/// A new card, vCard 3.0: the one every server takes (icloud wants it).
pub fn new_card(c: &Card) -> String {
    let mut lines = vec!["BEGIN:VCARD".to_owned(), "VERSION:3.0".to_owned(), "PRODID:-//Kopermail//Contacts//EN".to_owned()];
    lines.push(format!("UID:{}", escape(&c.uid)));
    lines.extend(field_lines(c));
    if !c.note.is_empty() {
        lines.push(format!("NOTE:{}", escape(&c.note)));
    }
    lines.push("END:VCARD".into());
    fold_all(&lines)
}

const EDITED: [&str; 6] = ["FN", "N", "EMAIL", "TEL", "ORG", "TITLE"];

/// The card with the edited fields replaced, the rest (PHOTO, ADR, X-...) as it was.
pub fn update_card(text: &str, c: &Card) -> Option<String> {
    let lines = unfold(text);
    let begin = lines.iter().position(|l| l.eq_ignore_ascii_case("BEGIN:VCARD"))?;
    let end = lines.iter().rposition(|l| l.eq_ignore_ascii_case("END:VCARD"))?;
    if end <= begin {
        return None;
    }
    let mut out: Vec<String> = lines[..=begin].to_vec();
    let mut placed = false;
    for l in &lines[begin + 1..end] {
        let name = split_line(l).map(|(n, _, _)| n).unwrap_or_default();
        if EDITED.contains(&name.as_str()) {
            // the new fields where the old ones began, after VERSION
            if !placed {
                out.extend(field_lines(c));
                placed = true;
            }
            continue;
        }
        out.push(l.clone());
    }
    if !placed {
        out.extend(field_lines(c));
    }
    out.extend(lines[end..].iter().cloned());
    Some(fold_all(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPLE: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Apple Inc.//iOS//EN\r\nN:de Vries;Jan;;;\r\nFN:Jan de Vries\r\nORG:Koper NV;Sales\r\nTITLE:Boss\r\nitem1.EMAIL;type=INTERNET;type=pref:jan@example.org\r\nTEL;type=CELL;type=VOICE:+32 470 12 34 56\r\nTEL;TYPE=work:02 123\r\nPHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEx\r\n QPFB0aHx4dGhwcICQuJyAiLCMcHCg3KSwwMTQ0NB8nOT04MjwuMzQy\r\nADR;TYPE=HOME:;;Straat 1;Gent;;9000;BE\r\nCATEGORIES:friends,work\r\nUID:abc-123\r\nEND:VCARD\r\n";

    #[test]
    fn an_apple_card_is_read() {
        let c = parse(APPLE).unwrap();
        assert_eq!(c.full_name, "Jan de Vries");
        assert_eq!((c.given.as_str(), c.family.as_str()), ("Jan", "de Vries"));
        assert_eq!(c.emails, vec!["jan@example.org"]);
        assert_eq!(c.phones[0].number, "+32 470 12 34 56");
        assert!(c.phones[0].kind.contains("cell"));
        assert_eq!(c.org, "Koper NV");
        assert_eq!(c.categories, vec!["friends", "work"]);
        assert_eq!(c.uid, "abc-123");
    }

    #[test]
    fn update_keeps_photo_and_address() {
        let mut c = parse(APPLE).unwrap();
        c.full_name = "Jan, the man".into();
        c.emails = vec!["new@example.org".into()];
        let new = update_card(APPLE, &c).unwrap();
        assert!(new.contains("PHOTO;ENCODING=b;TYPE=JPEG:/9j/"));
        assert!(new.contains("ADR;TYPE=HOME:;;Straat 1;Gent;;9000;BE"));
        assert!(!new.contains("jan@example.org"));
        let back = parse(&new).unwrap();
        assert_eq!(back.full_name, "Jan, the man");
        assert_eq!(back.emails, vec!["new@example.org"]);
        assert_eq!(back.phones.len(), 2);
        assert_eq!(back.uid, "abc-123");
    }

    #[test]
    fn new_card_round_trips() {
        let c = Card {
            uid: "u1".into(),
            full_name: "Anna Smit".into(),
            emails: vec!["anna@x.org".into()],
            phones: vec![Phone { kind: "cell".into(), number: "0470".into() }],
            org: "A;B".into(),
            ..Card::default()
        };
        let text = new_card(&c);
        assert!(text.contains("N:Smit;Anna;;;"));
        let back = parse(&text).unwrap();
        assert_eq!(back.full_name, "Anna Smit");
        assert_eq!(back.given, "Anna");
        assert_eq!(back.org, "A;B");
        assert_eq!(back.phones, c.phones);
    }

    #[test]
    fn odd_cards() {
        assert!(parse("").is_none());
        assert!(parse("BEGIN:VCARD\r\nVERSION:4.0\r\nEND:VCARD\r\n").is_none());
        let only_mail = parse("BEGIN:VCARD\nEMAIL:x@y.z\nEND:VCARD\n").unwrap();
        assert_eq!(only_mail.full_name, "x@y.z");
        let v21 = parse("BEGIN:VCARD\r\nVERSION:2.1\r\nFN:Old\r\nTEL;CELL:123\r\nEND:VCARD\r\n").unwrap();
        assert_eq!(v21.phones[0].kind, "cell");
    }
}
