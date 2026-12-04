// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The line format that icalendar and vcard share: folded lines, NAME;PARAM=x:value,
//! backslash escapes. Used to write and to change single properties in place, so the
//! rest of an object (alarms, photos, fields we do not know) stays as the server had it.

/// a line is folded after this many bytes (RFC 5545 says 75 octets)
const FOLD: usize = 75;

/// The logical lines: folded ones joined, line ends cut.
pub fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        match (line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')), out.last_mut()) {
            (Some(rest), Some(prev)) => prev.push_str(rest),
            _ if line.is_empty() => {}
            _ => out.push(line.to_owned()),
        }
    }
    out
}

/// One logical line folded to 75 bytes, never inside a utf-8 char, with CRLF.
pub fn fold_into(line: &str, out: &mut String) {
    let mut width = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if width + n > FOLD {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += n;
    }
    out.push_str("\r\n");
}

pub fn fold_all(lines: &[String]) -> String {
    let mut out = String::new();
    for l in lines {
        fold_into(l, &mut out);
    }
    out
}

/// A text value for in a line: \\ ; , and new lines escaped, other control chars out.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(x) => out.push(x),
            None => {}
        }
    }
    out
}

/// Split on a separator that is not escaped (the parts of N, ADR, ORG).
pub fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut esc = false;
    for c in s.chars() {
        if esc {
            cur.push('\\');
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == sep {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts
}

/// A content line in its parts: (group-less upper name, params as written, value).
/// The colon in a quoted param value ("mailto:" in a DELEGATED-TO) is skipped.
pub fn split_line(line: &str) -> Option<(String, &str, &str)> {
    let mut quoted = false;
    let mut name_end = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted && name_end.is_none() => name_end = Some(i),
            ':' if !quoted => {
                let n_end = name_end.unwrap_or(i);
                let name = &line[..n_end];
                // "item1.EMAIL" of apple: the group goes
                let name = name.rsplit('.').next().unwrap_or(name).to_ascii_uppercase();
                let params = if n_end < i { &line[n_end + 1..i] } else { "" };
                return Some((name, params, &line[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// A param value of the line ("TYPE=work,voice" -> "work,voice"), case of the name ignored.
pub fn param<'a>(params: &'a str, name: &str) -> Option<&'a str> {
    params.split(';').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim_matches('"'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_round_trip() {
        let long = format!("DESCRIPTION:{}", "één woord ".repeat(30));
        let mut s = String::new();
        fold_into(&long, &mut s);
        assert!(s.split("\r\n").all(|l| l.len() <= 75));
        assert_eq!(unfold(&s), vec![long]);
        assert_eq!(unfold("A:1\n B\r\n\tC\nD:2"), vec!["A:1BC", "D:2"]);
    }

    #[test]
    fn escapes_both_ways() {
        let raw = "a;b,c\\d\nnext";
        assert_eq!(unescape(&escape(raw)), raw);
        assert_eq!(split_unescaped("Doe;John\\;Jr;;", ';'), vec!["Doe", "John\\;Jr", "", ""]);
    }

    #[test]
    fn lines_split_with_quotes_and_groups() {
        let (n, p, v) = split_line("ATTENDEE;CN=\"Doe: J\";ROLE=REQ-PARTICIPANT:mailto:j@x.org").unwrap();
        assert_eq!(n, "ATTENDEE");
        assert_eq!(param(p, "cn"), Some("Doe: J"));
        assert_eq!(v, "mailto:j@x.org");
        let (n, p, v) = split_line("item1.EMAIL;type=INTERNET:a@b.c").unwrap();
        assert_eq!((n.as_str(), p, v), ("EMAIL", "type=INTERNET", "a@b.c"));
        assert!(split_line("no colon here").is_none());
    }
}
