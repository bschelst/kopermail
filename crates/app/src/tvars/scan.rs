// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small scanner for {{KM_Name}}, {{KM_Name="arg"}} and {{KM_If:"a":"b":"c"}}.
//! Arguments can hold variables of their own ({{...}} inside the quotes), those are
//! skipped as a whole so their quotes do not end the argument. No regex: nesting.

/// One variable as it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Var {
    /// lowercase, without KM_
    pub name: String,
    /// the quoted arguments, raw (variables inside are filled in later)
    pub args: Vec<String>,
    /// the form with colons, {{KM_If:"a":"b"}}
    pub colons: bool,
    /// bytes of the source it takes, "{{" to "}}"
    pub len: usize,
}

const OPEN: &str = "{{";
const CLOSE: &str = "}}";

/// The end of the {{ ... }} at the start of `s` (after its "}}"), nested ones counted.
pub(super) fn braces_end(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with(OPEN) {
            depth += 1;
            i += 2;
        } else if rest.starts_with(CLOSE) {
            depth = depth.checked_sub(1)?;
            i += 2;
            if depth == 0 {
                return Some(i);
            }
        } else {
            i += rest.chars().next()?.len_utf8();
        }
    }
    None
}

/// `"text"` (or `&quot;text&quot;` in html) at the start of `s`: the text and how much
/// of `s` it takes. `\"` keeps a quote; a {{...}} inside is taken whole.
pub(super) fn quoted(s: &str) -> Option<(String, usize)> {
    let q = ["\"", "&quot;", "&#34;"].into_iter().find(|q| s.starts_with(q))?;
    let body = &s[q.len()..];
    let mut text = String::new();
    let mut i = 0;
    while i < body.len() {
        let rest = &body[i..];
        if let Some(r) = rest.strip_prefix("\\\"") {
            let _ = r;
            text.push('"');
            i += 2;
            continue;
        }
        if rest.starts_with(OPEN) {
            let n = braces_end(rest)?;
            text.push_str(&rest[..n]);
            i += n;
            continue;
        }
        if rest.starts_with(q) {
            return Some((text, q.len() + i + q.len()));
        }
        let c = rest.chars().next()?;
        text.push(c);
        i += c.len_utf8();
    }
    None
}

/// "{{KM_" at the start, the only thing `parse` reads further into.
pub(super) fn is_ours(s: &str) -> bool {
    s.strip_prefix(OPEN)
        .and_then(|r| r.get(..3))
        .is_some_and(|r| r.eq_ignore_ascii_case("KM_"))
}

/// Has the variable at the start of `s` a argument? Only that is read further than its name.
pub(super) fn has_argument(s: &str) -> bool {
    is_ours(s) && s[5..].trim_start_matches(|c: char| c.is_ascii_alphanumeric()).starts_with([':', '='])
}

/// A variable at the start of `s` ("{{KM_..."), None when it is not one (then the
/// text stays as it is).
pub(super) fn parse(s: &str) -> Option<Var> {
    let inner = s.strip_prefix(OPEN)?;
    if !inner.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("KM_")) {
        return None;
    }
    let after_km = &inner[3..];
    let n = after_km.bytes().take_while(u8::is_ascii_alphanumeric).count();
    if n == 0 {
        return None;
    }
    let name = after_km[..n].to_ascii_lowercase();
    let mut at = 2 + 3 + n;
    let mut args = Vec::new();
    let mut colons = false;
    if let Some(r) = s[at..].strip_prefix('=') {
        let (text, len) = quoted(r)?;
        args.push(text);
        at += 1 + len;
    } else {
        while let Some(r) = s[at..].strip_prefix(':') {
            let (text, len) = quoted(r)?;
            args.push(text);
            at += 1 + len;
            colons = true;
            if args.len() > 3 {
                return None;
            }
        }
    }
    s[at..].starts_with(CLOSE).then(|| Var {
        name,
        args,
        colons,
        len: at + 2,
    })
}

/// How long the variable at the start of `text` is, 0 when there is none (for the
/// token look in the editor).
pub fn var_len(text: &str) -> usize {
    parse(text).map_or(0, |v| v.len)
}

/// The {{ word typed right before the end of `text` ("{{", "{{KM_To"), with where it
/// starts. None when the text does not end in one.
pub fn typed_token(text: &str) -> Option<(usize, &str)> {
    let at = text.rfind(OPEN)?;
    if text[..at].ends_with('\\') {
        return None;
    }
    let tail = &text[at..];
    tail[2..]
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
        .then_some((at, tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_and_with_args() {
        let v = parse("{{KM_Date}} rest").unwrap();
        assert_eq!((v.name.as_str(), v.len, v.colons), ("date", 11, false));
        let v = parse("{{km_DateFormat=\"dd-MM\"}}").unwrap();
        assert_eq!(v.args, vec!["dd-MM"]);
        let v = parse("{{KM_Quotes=&quot;a&quot;}}").unwrap();
        assert_eq!(v.args, vec!["a"]);
        assert!(parse("{{Date}}").is_none());
        assert!(parse("{{KM_}}").is_none());
        // byte 3 in the middle of a letter
        assert!(parse("{{abé}}").is_none());
        assert!(parse("{{日本}}").is_none());
        assert!(parse("{{KM_Date").is_none());
        assert!(parse("{{KM_Date=\"x}}").is_none());
    }

    #[test]
    fn nested_in_if() {
        let src = "{{KM_If:\"{{KM_ToFName}}\":\"Hello {{KM_DateFormat=\"dd\"}},\":\"Hello,\"}}!";
        let v = parse(src).unwrap();
        assert_eq!(v.name, "if");
        assert!(v.colons);
        assert_eq!(
            v.args,
            vec!["{{KM_ToFName}}", "Hello {{KM_DateFormat=\"dd\"}},", "Hello,"]
        );
        assert_eq!(&src[v.len..], "!");
    }

    #[test]
    fn escaped_quote_and_braces() {
        let (t, n) = quoted(r#""say \"hi\"" x"#).unwrap();
        assert_eq!((t.as_str(), n), ("say \"hi\"", 12));
        assert_eq!(braces_end("{{a{{b}}c}}d"), Some(11));
        assert_eq!(braces_end("{{a"), None);
    }

    #[test]
    fn typed_tokens() {
        assert_eq!(typed_token("Hi {{KM_To"), Some((3, "{{KM_To")));
        assert_eq!(typed_token("Hi {{"), Some((3, "{{")));
        assert_eq!(typed_token("Hi {{To there"), None);
        assert_eq!(typed_token("Hi \\{{"), None);
        assert_eq!(typed_token("Hi"), None);
        assert_eq!(var_len("{{KM_Date}}, x"), 11);
        assert_eq!(var_len("{{x}}"), 0);
    }
}
