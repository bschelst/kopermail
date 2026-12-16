// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Contacts as vcard, out and in.

use super::*;

/// RFC 6350 text escapes: \ , ; and newline
fn vescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// lines longer then 75 octets are folded, the next line starts with a space
fn fold(line: &str, out: &mut String) {
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
}

pub fn to_vcard(c: &Contact) -> String {
    let mut lines = vec!["BEGIN:VCARD".to_owned(), "VERSION:3.0".to_owned()];
    let fn_name = if c.display_name.trim().is_empty() {
        format!("{} {}", c.given_name, c.surname).trim().to_owned()
    } else {
        c.display_name.clone()
    };
    let fn_name = if fn_name.is_empty() {
        c.emails.first().cloned().unwrap_or_default()
    } else {
        fn_name
    };
    lines.push(format!("FN:{}", vescape(&fn_name)));
    lines.push(format!(
        "N:{};{};;;",
        vescape(&c.surname),
        vescape(&c.given_name)
    ));
    for e in &c.emails {
        lines.push(format!("EMAIL;TYPE=INTERNET:{}", vescape(e)));
    }
    for p in &c.phones {
        let kind = match p.kind {
            PhoneKind::Business => "WORK,VOICE",
            PhoneKind::Home => "HOME,VOICE",
            PhoneKind::Mobile => "CELL",
        };
        lines.push(format!("TEL;TYPE={kind}:{}", vescape(&p.number)));
    }
    if !c.company.is_empty() || !c.department.is_empty() {
        lines.push(format!(
            "ORG:{};{}",
            vescape(&c.company),
            vescape(&c.department)
        ));
    }
    if !c.job_title.is_empty() {
        lines.push(format!("TITLE:{}", vescape(&c.job_title)));
    }
    if !c.categories.is_empty() {
        let cats: Vec<String> = c.categories.iter().map(|s| vescape(s)).collect();
        lines.push(format!("CATEGORIES:{}", cats.join(",")));
    }
    lines.push("END:VCARD".to_owned());
    let mut out = String::new();
    for l in &lines {
        fold(l, &mut out);
    }
    out
}

/// Split on a separator that is not escaped with a backslash.
fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                // keep the escape, vunescape takes it out later
                if let Some(last) = parts.last_mut() {
                    last.push('\\');
                    last.push(n);
                }
            }
        } else if c == sep {
            parts.push(String::new());
        } else if let Some(last) = parts.last_mut() {
            last.push(c);
        }
    }
    parts
}

fn vunescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(n) => out.push(n),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    clean(out.trim(), MAX_TEXT)
}

/// "item1.TEL;TYPE=CELL:+32 ..." into (TEL, params upper case, value). The colon in a
/// quoted parameter does not count.
fn split_line(line: &str) -> Option<(String, String, &str)> {
    let mut quoted = false;
    let colon = line.char_indices().find_map(|(i, c)| match c {
        '"' => {
            quoted = !quoted;
            None
        }
        ':' if !quoted => Some(i),
        _ => None,
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    let name = name
        .rsplit('.')
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_uppercase();
    Some((name, params.to_ascii_uppercase(), value))
}

fn phone_kind(params: &str) -> PhoneKind {
    // TYPE=CELL, TYPE=cell,voice or the old 2.1 style ;CELL
    let has = |w: &str| {
        params
            .split([';', ',', '='])
            .any(|p| p.trim_matches('"') == w)
    };
    if has("CELL") {
        PhoneKind::Mobile
    } else if has("HOME") {
        PhoneKind::Home
    } else {
        PhoneKind::Business
    }
}

fn apply_line(card: &mut NewContact, name: &str, params: &str, value: &str) {
    match name {
        "FN" => card.display_name = vunescape(value),
        "N" => {
            let parts = split_unescaped(value, ';');
            card.surname = parts.first().map(|s| vunescape(s)).unwrap_or_default();
            card.given_name = parts.get(1).map(|s| vunescape(s)).unwrap_or_default();
        }
        "EMAIL" if card.emails.len() < MAX_EMAILS => {
            let e = vunescape(value);
            if let Some(a) = bare_address(&e) {
                card.emails.push(a.to_owned());
            }
        }
        "TEL" if card.phones.len() < MAX_PHONES => {
            let raw = vunescape(value);
            // tel: uri in 4.0
            let number = raw.strip_prefix("tel:").unwrap_or(&raw);
            if let Ok(number) = phone_number(number) {
                card.phones.push(Phone {
                    kind: phone_kind(params),
                    number,
                });
            }
        }
        "ORG" => {
            let parts = split_unescaped(value, ';');
            card.company = parts.first().map(|s| vunescape(s)).unwrap_or_default();
            card.department = parts.get(1).map(|s| vunescape(s)).unwrap_or_default();
        }
        "TITLE" => card.job_title = vunescape(value),
        _ => {}
    }
}

/// Cards from a .vcf file, several in one file is fine. Only FN, N, EMAIL, TEL, ORG
/// and TITLE are read. A card without name and without mail is skipped.
pub fn from_vcard(text: &str) -> Vec<NewContact> {
    if text.len() > MAX_VCARD_BYTES {
        tracing::warn!("vcard file too big, nothing read");
        return Vec::new();
    }
    // unfold first: a line that starts with a space or tab goes on the line before
    let unfolded = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut cards = Vec::new();
    let mut current: Option<NewContact> = None;
    for line in unfolded.lines() {
        let Some((name, params, value)) = split_line(line) else {
            continue;
        };
        match (name.as_str(), value.trim().to_ascii_uppercase().as_str()) {
            ("BEGIN", "VCARD") => current = Some(NewContact::default()),
            ("END", "VCARD") => {
                if let Some(c) = current.take()
                    && (!c.display_name.is_empty()
                        || !c.given_name.is_empty()
                        || !c.surname.is_empty()
                        || !c.emails.is_empty())
                {
                    cards.push(c);
                    if cards.len() >= MAX_CONTACTS {
                        break;
                    }
                }
            }
            _ => {
                if let Some(c) = current.as_mut() {
                    apply_line(c, &name, &params, value);
                }
            }
        }
    }
    cards
}
