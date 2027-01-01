// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mail merge: a list of people out of a CSV file, and the {{fields}} of one mail filled
//! in for each of them. No I/O here, the app reads the file and does the sending.

use crate::bare_address;
use crate::link_lines::hidden;
use crate::mime_out::valid_address;

/// a list of people is small, a bigger file is something else
pub const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// Exchange and gmail stop a normal mailbox at some hundreds up to 2000 a day
pub const MAX_PEOPLE: usize = 500;
const MAX_COLUMNS: usize = 50;
const MAX_CELL: usize = 2000;
const EMAIL_NAMES: [&str; 8] = [
    "email",
    "e-mail",
    "mail",
    "email address",
    "e-mail address",
    "emailadres",
    "e-mailadres",
    "mailadres",
];
/// longer than this between {{ and }} is no field
const MAX_NAME: usize = 100;
/// the same as bytes in html, &quot; is one character
const MAX_FIELD: usize = MAX_NAME * 7;

/// `fill` got over its maximum
pub const TOO_LONG: &str = "The mail gets too long with the text of the list";

/// The people of the file, each with a address that can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeList {
    pub columns: Vec<String>,
    rows: Vec<Vec<String>>,
    email: usize,
    /// rows left out: no usable address in it
    pub bad: usize,
    /// rows left out: that address was there already
    pub doubles: usize,
}

impl MergeList {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The name of the column the addresses are from.
    pub fn email_column(&self) -> &str {
        &self.columns[self.email]
    }

    /// The bare address of person `i`.
    pub fn address(&self, i: usize) -> Option<&str> {
        bare_address(self.rows.get(i)?.get(self.email)?)
    }

    /// What person `i` has for `field`. None: there is no such column.
    pub fn value(&self, i: usize, field: &str) -> Option<&str> {
        let want = same(field);
        let col = self.columns.iter().position(|c| same(c) == want)?;
        Some(self.rows.get(i)?.get(col).map_or("", String::as_str))
    }
}

/// "First  name" and "first name" are the same column.
fn same(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The list out of the bytes of the file, or why not (shown as it is).
pub fn read_list(bytes: &[u8]) -> Result<MergeList, String> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(lang::tr!("This file is too big for a list of people (5 MB at most)").into());
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err(lang::tr!("This is a spreadsheet. Save it as CSV first, then pick that file").into());
    }
    let text = decode(bytes);
    if text.contains('\0') {
        return Err(lang::tr!("This is not a text file. Pick a CSV file").into());
    }
    let rows = split_rows(&text)?;
    make_list(rows)
}

/// Excel writes utf-8 with or without a BOM, utf-16 or the old windows letters.
fn decode(bytes: &[u8]) -> String {
    if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[skip..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// ; , or tab, the one the first line has the most of. Not counted inside quotes.
fn separator(text: &str) -> char {
    let mut quoted = false;
    let mut n = [0usize; 3];
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' | '\r' if !quoted => break,
            ';' if !quoted => n[0] += 1,
            ',' if !quoted => n[1] += 1,
            '\t' if !quoted => n[2] += 1,
            _ => {}
        }
    }
    let best = n.iter().copied().max().unwrap_or(0);
    match n.iter().position(|&x| x == best) {
        Some(0) if best > 0 => ';',
        Some(2) => '\t',
        _ => ',',
    }
}

fn split_rows(text: &str) -> Result<Vec<Vec<String>>, String> {
    let text = text.trim_start_matches(['\r', '\n']);
    // excel puts "sep=;" on top of some files
    let first = text.split(['\r', '\n']).next().unwrap_or("");
    // blanks can come after it, and a tab is a separator itself
    let mut told = first.strip_prefix("sep=").unwrap_or("").chars();
    let told = told.next().filter(|&c| c != ' ' && told.all(char::is_whitespace));
    let (text, sep) = match told {
        Some(c) => (text.get(first.len()..).unwrap_or(""), c),
        None => (text, separator(text)),
    };
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    // inside "quotes", and if this cell had them (then a new quote is just a character)
    let (mut quoted, mut was_quoted) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                _ => cell.push(c),
            }
            continue;
        }
        if c == '"' && !was_quoted && cell.is_empty() {
            (quoted, was_quoted) = (true, true);
        } else if c == sep || c == '\n' || c == '\r' {
            push_cell(&mut row, &mut cell)?;
            was_quoted = false;
            if c != sep {
                push_row(&mut rows, &mut row);
            }
        } else if was_quoted && !c.is_whitespace() {
            // a stray " can pull the next person in this cell
            return Err(format!("Line {}: there is text right after a closing \"", rows.len() + 1));
        } else if !cell.is_empty() || !c.is_whitespace() {
            // no blanks in front, so a quote after them still sees a empty cell
            cell.push(c);
        }
    }
    if quoted {
        return Err(lang::tr!("The file has a \" that is never closed, so the columns can not be read").into());
    }
    push_cell(&mut row, &mut cell)?;
    push_row(&mut rows, &mut row);
    Ok(rows)
}

fn push_cell(row: &mut Vec<String>, cell: &mut String) -> Result<(), String> {
    let done = std::mem::take(cell);
    let done = done.trim();
    if done.chars().count() > MAX_CELL {
        return Err(lang::tr!("A cell of the file has more than {n} characters", n = MAX_CELL));
    }
    if row.len() >= MAX_COLUMNS && !done.is_empty() {
        return Err(lang::tr!("The file has more than {n} columns", n = MAX_COLUMNS));
    }
    // millions of empty ones at the end of a line cost only memory
    if row.len() < MAX_COLUMNS {
        row.push(done.to_owned());
    }
    Ok(())
}

/// Empty lines are nothing, also not a person without a address.
fn push_row(rows: &mut Vec<Vec<String>>, row: &mut Vec<String>) {
    let done = std::mem::take(row);
    if done.iter().any(|c| !c.is_empty()) {
        rows.push(done);
    }
}

/// A normal dot and what looks like one in a domain.
const DOTS: [char; 5] = ['.', '\u{ff0e}', '\u{3002}', '\u{ff61}', '\u{fe52}'];

fn usable(cell: &str) -> Option<&str> {
    // "Ann <a@..>, Bob <b@..>" would give only Bob. The name can be the address itself
    let name = cell.rfind('<').map_or("", |i| &cell[..i]);
    if name.contains('<') || (name.contains('@') && name.contains([',', ';'])) {
        return None;
    }
    // a character you can not see makes it look like the address of somebody else, and so
    // does a other address as the name
    let to = has_address(cell).filter(|a| !a.chars().any(hidden))?;
    // the wide @ of asian keyboards looks the same, a thin blank is hardly seen
    let name = visible(name).replace(['\u{ff20}', '\u{fe6b}'], "@");
    let ends = |c: char| matches!(c, ' ' | '"' | '(' | ')' | '[' | ']' | '\u{201c}' | '\u{201d}');
    let bare = |w: &str| w.trim_matches(['.', ':', '\'', ',', ';', '\u{2018}', '\u{2019}']).to_lowercase();
    // 't.hof@.. can start with a quote itself
    let is_to = |w: &str| [w.to_lowercase(), bare(w)].contains(&to.to_lowercase());
    let other = |w: &str| {
        // the wide dots count too. Not replaced in the name, before the @ it is an other mailbox
        !is_to(w) && bare(w).split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains(DOTS))
    };
    (!name.split(ends).any(other)).then_some(to)
}

fn has_address(cell: &str) -> Option<&str> {
    bare_address(cell).filter(|a| valid_address(a))
}

/// Meant as a address, also when `usable` says no to it.
fn meant_as_address(cell: &str) -> bool {
    has_address(&visible(cell)).is_some()
}

/// Without what can not be seen. A normal space stays in, "call @ 9.30" is only text.
fn visible(s: &str) -> String {
    s.replace(|c| c != ' ' && hidden(c), "")
}

fn make_list(mut rows: Vec<Vec<String>>) -> Result<MergeList, String> {
    if rows.is_empty() {
        return Err(lang::tr!("The file is empty").into());
    }
    let width = rows[0].len().min(MAX_COLUMNS);
    // one separator too many and each cell after it belongs to the wrong column
    if let Some(i) = rows.iter().position(|r| r.iter().skip(width).any(|c| !c.is_empty())) {
        return Err(lang::tr!(
            "Line {n} has more columns than the first line. Put \" around a text with a separator in it",
            n = i + 1
        ));
    }
    // a address in the first line: there are no column names
    let head = if rows[0].iter().any(|c| meant_as_address(c)) { Vec::new() } else { rows.remove(0) };
    if let Some(i) = head.iter().position(|h| h.chars().count() > MAX_NAME) {
        return Err(lang::tr!("The name of column {n} has more than {max} characters", n = i + 1, max = MAX_NAME));
    }
    if let Some(h) = head.iter().find(|h| h.contains(['{', '}'])) {
        return Err(lang::tr!("The column \"{name}\" has a curly brace in its name, that can not be a field. Give it another name", name = h));
    }
    let columns: Vec<String> = (0..width)
        .map(|i| match head.get(i).map(|h| h.split_whitespace().collect::<Vec<_>>().join(" ")) {
            Some(h) if !h.is_empty() => h,
            // not translated: this name goes in the mail as {{Column 2}}, and a saved draft has
            // to find it back in an other language
            _ => format!("Column {}", i + 1),
        })
        .collect();
    for (i, c) in columns.iter().enumerate() {
        if columns[..i].iter().any(|b| same(b) == same(c)) {
            return Err(lang::tr!("Two columns have the name \"{name}\". Give each its own name", name = c));
        }
    }
    // also the ones that are left out later: else the column of somebody else can win
    let count = |col: usize| rows.iter().filter(|r| r.get(col).is_some_and(|c| meant_as_address(c))).count();
    let named = |i: usize| EMAIL_NAMES.contains(&same(&columns[i]).as_str());
    // never the next best one then: that can be the address of somebody else
    if let Some(i) = (0..width).find(|&i| named(i))
        && !(0..width).any(|i| named(i) && count(i) > 0)
    {
        return Err(lang::tr!("The column \"{name}\" has no mail addresses in it", name = columns[i]));
    }
    // the column that is called e-mail, else one that has it in its name ("Manager e-mail" is
    // somebody else), else the one with the most addresses
    let email = (0..width)
        .find(|&i| named(i) && count(i) > 0)
        .or_else(|| (0..width).find(|&i| columns[i].to_lowercase().contains("mail") && count(i) > 0))
        .or_else(|| (0..width).rev().max_by_key(|&i| count(i)).filter(|&i| count(i) > 0))
        .ok_or(lang::tr!("No mail addresses found in this file"))?;
    let mut seen = std::collections::HashSet::new();
    let (mut bad, mut doubles) = (0, 0);
    let mut people = Vec::new();
    for r in rows {
        match r.get(email).and_then(|c| usable(c)).map(str::to_lowercase) {
            None => bad += 1,
            Some(a) if !seen.insert(a.clone()) => doubles += 1,
            Some(_) => people.push(r),
        }
    }
    if people.is_empty() {
        return Err(lang::tr!("No address in the column \"{name}\" can be used", name = columns[email]));
    }
    if people.len() > MAX_PEOPLE {
        return Err(lang::tr!(
            "The file has {n} people, a mail merge takes {max} at most. Split it in more files",
            n = people.len(),
            max = MAX_PEOPLE
        ));
    }
    Ok(MergeList { columns, rows: people, email, bad, doubles })
}

/// What kind of text the fields are in, a value is made safe for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    /// one line, for the subject
    Line,
    Plain,
    Html,
}

/// The names of the {{fields}} in `src`, in order, a name can be there more than once.
pub fn fields(src: &str, kind: Text) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    fill(src, kind, usize::MAX, |name| {
        out.push(name.to_owned());
        Some(String::new())
    })?;
    Ok(out)
}

/// `src` with each {{field}} replaced by its value. A field `value` does not know is a
/// error: a mail with {{Frist name}} in it must never go out. It stops with TOO_LONG as soon
/// as there are more than `max` bytes.
pub fn fill(
    src: &str,
    kind: Text,
    max: usize,
    mut value: impl FnMut(&str) -> Option<String>,
) -> Result<String, String> {
    let html = kind == Text::Html;
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    let mut found = 0;
    while let Some(c) = rest.chars().next() {
        if out.len() > max {
            return Err(TOO_LONG.into());
        }
        if html && c == '<' {
            let tag = tag_at(rest);
            no_field_in(tag)?;
            out.push_str(tag);
            rest = &rest[tag.len()..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("{{") {
            let (name, tags, left) = field_at(after, html)?;
            let v = value(&name).ok_or_else(|| lang::tr!("The list has no column \"{name}\"", name = name))?;
            out.push_str(&safe(&v, kind));
            // <b> that opened inside the field has to stay, its </b> comes later
            out.push_str(&tags);
            rest = left;
            found += 1;
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    // "{" and "{" with a tag in between looks like a field to the writer
    if html && without_tags(src).matches("{{").count() != found {
        return Err(lang::tr!("A field has other formatting in the middle of its {{ }}. Type it again").into());
    }
    if out.len() > max {
        return Err(TOO_LONG.into());
    }
    Ok(out)
}

fn ends_line(tag: &str) -> bool {
    let name = tag.trim_start_matches(['<', '/']).split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
    ["br", "div", "p", "li", "td", "tr"].iter().any(|t| name.eq_ignore_ascii_case(t))
}

fn no_field_in(tag: &str) -> Result<(), String> {
    let low = tag.to_lowercase();
    if low.contains("{{") || low.contains("%7b%7b") {
        return Err(lang::tr!("A field inside the address of a link or picture can not be filled in").into());
    }
    Ok(())
}

/// The whole tag at the start of `s`, a > inside quotes does not end it.
fn tag_at(s: &str) -> &str {
    if let Some(body) = s.strip_prefix("<!--") {
        return body.find("-->").map_or(s, |i| &s[..i + 7]);
    }
    // "a < b" is no tag
    if !s[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
        return &s[..1];
    }
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if q == c => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return &s[..=i],
            _ => {}
        }
    }
    s
}

fn without_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let tag = if c == '<' { tag_at(rest) } else { "" };
        if tag.len() > 1 {
            rest = &rest[tag.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// After the {{: the name, the tags that were inside it, and what comes after the }}.
fn field_at(s: &str, html: bool) -> Result<(String, String, &str), String> {
    let (mut name, mut tags) = (String::new(), String::new());
    let mut rest = s;
    loop {
        if let Some(left) = rest.strip_prefix("}}") {
            let plain = if html { unescape(&name) } else { name };
            let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
            if plain.is_empty() {
                return Err(lang::tr!("There is a empty field: {{}}").into());
            }
            return Ok((plain, tags, left));
        }
        let c = rest.chars().next().filter(|_| name.len() <= MAX_FIELD);
        let Some(c) = c else {
            return Err(lang::tr!("A field is opened with two curly braces but not closed after its name").into());
        };
        let tag = if html && c == '<' { tag_at(rest) } else { "" };
        if tag.len() > 1 {
            no_field_in(tag)?;
            // two lines on the screen are not one word
            if ends_line(tag) {
                name.push(' ');
            }
            tags.push_str(tag);
            rest = &rest[tag.len()..];
        } else {
            name.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
}

fn unescape(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn safe(v: &str, kind: Text) -> String {
    match kind {
        Text::Line => v.split(|c: char| c.is_control()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" "),
        Text::Plain => v.to_owned(),
        Text::Html => v
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace("\r\n", "\n")
            .replace(['\n', '\r'], "<br>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(src: &str, kind: Text, value: impl FnMut(&str) -> Option<String>) -> Result<String, String> {
        super::fill(src, kind, usize::MAX, value)
    }

    fn list(s: &str) -> MergeList {
        read_list(s.as_bytes()).unwrap()
    }

    #[test]
    fn reads_the_usual_files() {
        for sep in [";", ",", "\t"] {
            let l = list(&format!("First name{sep}E-mail\r\nAnn{sep}ann@example.com\r\n\r\nBob{sep}bob@example.com\r\n"));
            assert_eq!(l.columns, ["First name", "E-mail"], "{sep:?}");
            assert_eq!((l.len(), l.bad, l.doubles), (2, 0, 0));
            assert_eq!(l.address(1), Some("bob@example.com"));
            assert_eq!(l.value(0, " first  NAME "), Some("Ann"));
            assert_eq!(l.value(0, "Town"), None);
        }
        // quotes, a quote and a new line inside, and excel's own first line
        let l = list("sep=;\r\nName;Mail;Note\r\n\"Peeters; Jan\";jan@example.com;\"says \"\"hi\"\"\nthere\"\r\n");
        assert_eq!(l.value(0, "name"), Some("Peeters; Jan"));
        assert_eq!(l.value(0, "note"), Some("says \"hi\"\nthere"));
        // old mac line ends, and a row that is shorter
        let l = list("Mail,Town\ra@example.com\rb@example.com,Gent");
        assert_eq!((l.value(0, "town"), l.value(1, "town")), (Some(""), Some("Gent")));
    }

    #[test]
    fn a_column_called_pk_is_no_spreadsheet() {
        assert_eq!(list("PK,Mail\n1,ann@example.com\n").len(), 1);
    }

    #[test]
    fn letters_of_every_excel() {
        let text = "Naam;Mail\r\nZoë;zoe@example.com\r\n";
        let bom = [b"\xEF\xBB\xBF", text.as_bytes()].concat();
        let utf16: Vec<u8> =
            [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let old = encoding_rs::WINDOWS_1252.encode(text).0.into_owned();
        for bytes in [text.as_bytes().to_vec(), bom, utf16, old] {
            let l = read_list(&bytes).unwrap();
            assert_eq!(l.columns[0], "Naam");
            assert_eq!(l.value(0, "naam"), Some("Zoë"));
        }
    }

    #[test]
    fn reads_the_told_separator() {
        for end in ["\n", "\r\n", "\r"] {
            let l = list(&["sep=;", "Name;Mail", "Ann;ann@example.com", ""].join(end));
            assert_eq!((l.len(), l.value(0, "Name")), (1, Some("Ann")), "{end:?}");
            let l = list(&["sep=\t", "Name\tMail\tTown", "Ann\tann@example.com\tGent", ""].join(end));
            assert_eq!(l.value(0, "Town"), Some("Gent"), "{end:?}");
            // blanks after it, that is no part of the separator
            let l = list(&["sep=;\t ", "Name;Mail;Town", "Ann;ann@example.com;Gent", ""].join(end));
            assert_eq!(l.value(0, "Town"), Some("Gent"), "{end:?}");
            // a empty line on top
            let l = list(&["", "Name;Mail", "\"Ann\";ann@example.com"].join(end));
            assert_eq!(l.len(), 1, "{end:?}");
        }
    }

    #[test]
    fn finds_the_address_column() {
        // the word mail in a column without addresses does not count
        let l = list("Mailing;Contact;Backup\nyes;ann@example.com;\nyes;bob@example.com;x@example.com\n");
        assert_eq!(l.address(0), Some("ann@example.com"));
        // a other person in front of it
        let l = list("Name;Manager e-mail;E-mail\nAnn;boss@example.com;ann@example.com\n");
        assert_eq!((l.address(0), l.email_column()), (Some("ann@example.com"), "E-mail"));
        // the own column is empty: then not the boss
        let e = read_list(b"Name;Manager e-mail;E-mail\nAnn;boss@example.com;not known\n").unwrap_err();
        assert!(e.contains("\"E-mail\" has no mail addresses"), "{e}");
        // empty columns behind it, more than fit
        assert_eq!(list(&format!("Mail\na@example.com{}\n", ",".repeat(9000))).len(), 1);
        // no names on top: every line is a person
        let l = list("Ann,ann@example.com\nBob,Bob B <bob@example.com>\n");
        assert_eq!((l.len(), l.value(0, "column 1")), (2, Some("Ann")));
        assert_eq!(l.address(1), Some("bob@example.com"));
        // only addresses, one on each line
        assert_eq!(list("a@example.com\nb@example.com\n").len(), 2);
    }

    #[test]
    fn leaves_out_and_counts() {
        let l = list("Mail\na@example.com\nA@Example.com\nnot known\n\"b@example.com, c@example.com\"\n;;\nd@example.com\n");
        // two addresses in one cell is not one person
        assert_eq!((l.len(), l.bad, l.doubles), (2, 3, 1));
        let l = list("Mail\n\"Ann <a@example.com>, Bob <b@example.com>\"\n\"a@example.com, Bob <b@example.com>\"\nc@example.com <c@example.com>\n\"Doe, Jo <d@example.com>\"\n");
        assert_eq!((l.len(), l.bad), (2, 2));
        assert_eq!(l.address(1), Some("d@example.com"));
    }

    #[test]
    fn a_address_that_looks_like_an_other_one_is_left_out() {
        let l = list(concat!(
            "Mail\n",
            "ann@example.com <x@evil.example>\n",
            "\"\"\"ann@example.com\"\" <x@evil.example>\"\n",
            "Ann (ann@example.com) <x@evil.example>\n",
            "ann@\u{200b}example.com <x@evil.example>\n",
            "ann@exa\u{200b}mple.com\n",
            "\u{202e}moc.elpmaxe@nna.example\n",
            "Bob <bob@example.com>\n",
            "Bob@Example.com. <bob2@example.com>\n",
            "\"\"\"C@example.com\"\" <c@example.com>\"\n",
            "Dee @ Work <d@example.com>\n",
        ));
        let to: Vec<_> = (0..l.len()).filter_map(|i| l.address(i)).collect();
        assert_eq!((to, l.bad), (vec!["bob@example.com", "c@example.com", "d@example.com"], 7));
        // on the first line it is a person too, not the name of a column
        for first in ["ann@example.com <x@evil.example>", "ann@exam\u{a0}ple.com"] {
            let l = list(&format!("{first}\nb@example.com\n"));
            assert_eq!((l.len(), l.bad), (1, 1), "{first}");
        }
    }

    #[test]
    fn a_name_with_an_address_in_it() {
        let ok = |c: &str| usable(c).is_some();
        assert!(ok("_info@example.com <_info@example.com>"));
        assert!(ok("'ann@example.com' <ann@example.com>"));
        assert!(ok("Jan@Acme <jan@example.com>"));
        assert!(ok("\u{2018}ann@example.com\u{2019} <ann@example.com>"));
        assert!(ok("\u{201c}ann@example.com\u{201d} <ann@example.com>"));
        assert!(ok("'t.hof@example.com <'t.hof@example.com>"));
        assert!(!ok("_ann@example.com <ann@example.com>"));
        assert!(!ok("ann@example.com@ <x@evil.example>"));
        assert!(!ok("ann\u{ff20}example.com <x@evil.example>"));
        // and the wide dots
        for dot in DOTS {
            assert!(!ok(&format!("ann@example{dot}com <x@evil.example>")), "{dot:?}");
        }
        // before the @ a wide dot is an other mailbox, the same one on both sides is fine
        assert!(!ok("ann\u{ff0e}jones@example.com <ann.jones@example.com>"));
        assert!(ok("ann\u{ff0e}jones@example.com <ann\u{ff0e}jones@example.com>"));
        for blank in ['\u{a0}', '\u{200a}', '\u{202f}', '\u{200b}', '\t'] {
            assert!(!ok(&format!("ann@{blank}example.com <x@evil.example>")), "{blank:?}");
            assert!(!ok(&format!("ann{blank}@example.com <x@evil.example>")), "{blank:?}");
            assert!(ok(&format!("Ann{blank}Peeters <ann@example.com>")), "{blank:?}");
        }
        assert!(ok("Ann ann@example.com <ann@example.com>"));
        assert!(!ok("ann@example.co\u{200b}m <ann@example.co>"));
        assert!(!ok("a\u{200a}nn@example.com <nn@example.com>"));
        assert!(!ok("x@evil.example\u{a0}ann@exa\u{a0}mple.com <x@evil.example>"));
        assert!(ok("ann@\u{c9}xample.com <ann@\u{e9}xample.com>"));
    }

    #[test]
    fn text_with_an_at_sign_is_no_address() {
        let l = list("Contact;Mail remarks;Guest @ Dec. meeting\nann@example.com;call @ 9.30;yes\n;call @ 10.30;no\n");
        assert_eq!((l.columns[0].as_str(), l.email_column()), ("Contact", "Contact"));
        assert_eq!((l.len(), l.bad, l.address(0)), (1, 1, Some("ann@example.com")));
    }

    #[test]
    fn a_column_with_only_wrong_addresses_never_gives_the_one_next_to_it() {
        for cell in ["ann@exa\u{200b}mple.com", "ann@example.com <x@evil.example>", "ann@exam\u{a0}ple.com"] {
            for head in ["Work mail;Manager mail", "Work;Manager"] {
                let e = read_list(format!("{head}\n{cell};boss@example.com\n").as_bytes()).unwrap_err();
                assert!(e.contains("\"Work"), "{head} {cell:?}: {e}");
            }
        }
    }

    #[test]
    fn blanks_with_many_quotes_are_read_in_one_go() {
        let half = MAX_FILE_BYTES as usize / 2 - 10;
        let text = format!("{}a{}", " ".repeat(half), "\"".repeat(half));
        let start = std::time::Instant::now();
        assert!(read_list(text.as_bytes()).unwrap_err().contains("characters"));
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
        // blanks around quotes are still nothing
        let l = list("Name;Mail\n  \"Doe; Jo\"  ; jo@example.com \n");
        assert_eq!((l.value(0, "name"), l.address(0)), (Some("Doe; Jo"), Some("jo@example.com")));
    }

    #[test]
    fn fill_stops_at_the_maximum() {
        let x = |_: &str| Some("&".repeat(10));
        assert_eq!(super::fill("ab{{x}}", Text::Plain, 12, x).unwrap().len(), 12);
        assert_eq!(super::fill("ab{{x}}c", Text::Plain, 12, x).unwrap_err(), TOO_LONG);
        assert_eq!(super::fill("ab{{x}}", Text::Html, 12, x).unwrap_err(), TOO_LONG);
        // not first all of them
        let mut asked = 0;
        let many = "{{x}}".repeat(1000);
        super::fill(&many, Text::Plain, 25, |n| {
            asked += 1;
            x(n)
        })
        .unwrap_err();
        assert_eq!(asked, 3);
    }

    #[test]
    fn says_no_to_other_files() {
        let no = |b: &[u8]| read_list(b).unwrap_err();
        assert!(no(b"PK\x03\x04").contains("CSV"));
        assert!(no(b"a\0b").contains("not a text file"));
        assert!(no(b"").contains("empty"));
        assert!(no(b"Name;Town\nAnn;Gent\n").contains("No mail addresses"));
        assert!(no(b"Name;Mail\n\"Ann;ann@example.com\n").contains("never closed"));
        assert!(no(&vec![b'a'; MAX_FILE_BYTES as usize + 1]).contains("too big"));
        assert!(no(b"Mail,Name,Sum\nann@example.com,Smith, Ann,500\n").contains("Line 2"));
        assert!(no(b"Mail;Sum}}USD\na@example.com;4\n").contains("\"Sum}}USD\""));
        assert!(no(b"Mail;Name;name\na@example.com;x;y\n").contains("Two columns"));
        assert!(no(b"Mail;Name\na@example.com;\"x\" y\n").contains("Line 2"));
        assert!(no(format!("Mail;{}\na@example.com;x\n", "x".repeat(MAX_NAME + 1)).as_bytes()).contains("column 2"));
        let long = format!("{}&", "語".repeat(MAX_NAME - 1));
        let l = list(&format!("Mail;{long}\na@example.com;x\n"));
        let field = format!("{{{{{}}}}}", long.replace('&', "&amp;"));
        assert_eq!(fill(&field, Text::Html, |n| l.value(0, n).map(str::to_owned)).unwrap(), "x");
        let cell = format!("Mail;Note\na@example.com;{}\n", "x".repeat(MAX_CELL + 1));
        assert!(no(cell.as_bytes()).contains("characters"));
        let many: String = (0..=MAX_PEOPLE).map(|i| format!("p{i}@example.com\n")).collect();
        assert!(no(many.as_bytes()).contains("501 people"));
        assert!(no(";".repeat(60).replace(';', "x;").as_bytes()).contains("columns"));
    }

    fn ann(name: &str) -> Option<String> {
        match name {
            "First name" => Some("Ann <b> & \"co\"".into()),
            "Two" => Some("one\r\ntwo".into()),
            _ => None,
        }
    }

    #[test]
    fn fills_each_kind_of_text() {
        assert_eq!(fill("Hi {{First name}}!", Text::Plain, ann).unwrap(), "Hi Ann <b> & \"co\"!");
        assert_eq!(fill("{{ Two }}", Text::Line, ann).unwrap(), "one two");
        assert_eq!(fill("{{Two}}", Text::Html, ann).unwrap(), "one<br>two");
        assert_eq!(
            fill("<p>Hi {{First name}}</p>", Text::Html, ann).unwrap(),
            "<p>Hi Ann &lt;b&gt; &amp; &quot;co&quot;</p>"
        );
        // a value with {{ }} in it is not filled in again
        assert_eq!(fill("{{x}}", Text::Plain, |_| Some("{{x}}".into())).unwrap(), "{{x}}");
        // é, a < that is no tag, one { alone
        assert_eq!(fill("é < 3 {a}", Text::Html, ann).unwrap(), "é < 3 {a}");
    }

    #[test]
    fn reads_a_field_with_formatting_in_it() {
        let got = fill("{{First&nbsp;<b>na</b>me}} x", Text::Html, |n| Some(n.to_uppercase())).unwrap();
        assert_eq!(got, "FIRST NAME<b></b> x");
        assert_eq!(fields("<div>{{First</div><div>Name}}</div>", Text::Html).unwrap(), ["First Name"]);
        assert_eq!(fields("{{First<BR/>name}}", Text::Html).unwrap(), ["First name"]);
        assert_eq!(fields("{{a}} <i>{{b}}</i> {{a}}", Text::Html).unwrap(), ["a", "b", "a"]);
        assert_eq!(fields("<a title=\"x > y\">{{R&amp;D}}</a>", Text::Html).unwrap(), ["R&D"]);
    }

    #[test]
    fn a_wrong_field_stops_it() {
        let no = |s: &str| fill(s, Text::Html, ann).unwrap_err();
        assert!(no("{{Frist name}}").contains("\"Frist name\""));
        assert!(no("{{First name").contains("not closed"));
        assert!(no("{{ }}").contains("empty"));
        assert!(no("{<b>{First name}}</b>").contains("formatting"));
        assert!(no("<a href=\"https://example.com/{{First name}}\">x</a>").contains("link"));
        assert!(no("<a href=\"https://example.com/%7B%7Bx%7D%7D\">x</a>").contains("link"));
        assert!(no("{{First <a href=\"/{{x}}\">name}}</a>").contains("link"));
    }
}
