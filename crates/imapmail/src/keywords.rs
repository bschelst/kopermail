// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Outlook categories as imap keywords (rfc 3501 flag keywords), like thunderbird keeps
//! its tags. A name that is a plain imap atom goes as it is (case kept). Every other
//! byte of the utf-8 name is written as `#XX` (upper hex), the `#` itself too, and a `$`
//! at the start also (those are for the system keywords): "To Do" is "To#20Do", "Privé"
//! is "Priv#C3#A9". The thunderbird tags $label1..$label5 are its five default names.
//! Keywords with a `$` (other then $labelN) or a backslash are flags of other programs,
//! no category. A name that is such a mark ("Junk") gets its first char escaped.

use serde_json::{Value, json};

/// most categories on one mail, the app reads no more then this too
pub(crate) const MAX_CATEGORIES: usize = 25;
/// longest name, in chars
pub(crate) const MAX_NAME: usize = 100;
/// longest keyword read from the server or written to it, in bytes
const MAX_KEYWORD: usize = 1200;

/// thunderbird's default tags, with the outlook colour preset that comes closest
const LABELS: [(&str, &str, &str); 5] = [
    ("$label1", "Important", "preset0"),
    ("$label2", "Work", "preset1"),
    ("$label3", "Personal", "preset4"),
    ("$label4", "To Do", "preset7"),
    ("$label5", "Later", "preset8"),
];

/// keywords without a `$` that still are no category (junk marks of some programs)
const NOT_CATEGORY: [&str; 4] = ["junk", "nonjunk", "notjunk", "forwarded"];

/// The server or the request said no for good, a retry gives the same: the answer is a
/// 4xx so the app shows it and does not keep it for later.
#[derive(Debug)]
pub(crate) struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

fn refused(text: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Refused(text.into()))
}

/// may this byte go plain in a keyword? an atom char (no ( ) { space ctl % * " \ ]),
/// and not our escape `#`
fn plain(b: u8) -> bool {
    (0x21..0x7f).contains(&b) && !b"(){%*\"\\]#".contains(&b)
}

/// only atom chars: safe to put in a STORE or SEARCH as it is
pub(crate) fn is_atom(kw: &str) -> bool {
    !kw.is_empty() && kw.len() <= MAX_KEYWORD && kw.bytes().all(|b| plain(b) || b == b'#')
}

/// a name a user may give: not empty, not to long, no control chars, no , or ; (those
/// split the category list in outlook)
pub(crate) fn name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_NAME
        && !name.chars().any(|c| c.is_control() || c == ',' || c == ';')
}

/// The keyword of a category name. None for a name that is not ok.
pub(crate) fn keyword_of(name: &str) -> Option<String> {
    let name = name.trim();
    if !name_ok(name) {
        return None;
    }
    if let Some((kw, _, _)) = LABELS.iter().find(|(_, n, _)| n.eq_ignore_ascii_case(name)) {
        return Some((*kw).to_owned());
    }
    // a name like "Junk" would be read back as a junk mark, its first char escaped then
    let taken = NOT_CATEGORY.contains(&name.to_ascii_lowercase().as_str());
    let mut out = String::with_capacity(name.len());
    for (i, b) in name.bytes().enumerate() {
        if plain(b) && !(i == 0 && (b == b'$' || taken)) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("#{b:02X}"));
        }
    }
    (out.len() <= MAX_KEYWORD).then_some(out)
}

/// `#XX` back to bytes, None when it is no good escape (then the keyword is shown as it is)
fn unescape(kw: &str) -> Option<String> {
    let b = kw.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The category name of a keyword from the server, None for system flags and keywords
/// of other programs.
pub(crate) fn name_of(kw: &str) -> Option<String> {
    // a non ascii keyword (utf8=accept) could be shown but never taken off again,
    // so it is no category for us
    if !is_atom(kw) || kw.starts_with('\\') {
        return None;
    }
    let lower = kw.to_ascii_lowercase();
    if let Some((_, n, _)) = LABELS.iter().find(|(k, _, _)| *k == lower) {
        return Some((*n).to_owned());
    }
    if kw.starts_with('$') || NOT_CATEGORY.contains(&lower.as_str()) {
        return None;
    }
    let name = match unescape(kw) {
        Some(n) if name_ok(&n) => n,
        // a keyword of an other program with a # in it
        _ => kw.to_owned(),
    };
    name_ok(&name).then_some(name)
}

/// The categories of a mail from its flags: no doubles (case blind), at most MAX_CATEGORIES.
pub(crate) fn categories<'a>(flags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in flags.into_iter().filter_map(name_of) {
        if out.len() >= MAX_CATEGORIES {
            break;
        }
        if !out.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    out
}

/// The keywords of the flags of an async-imap fetch (only the custom ones).
pub(crate) fn custom_flags<'a>(
    flags: impl Iterator<Item = async_imap::types::Flag<'a>>,
) -> Vec<String> {
    flags
        .filter_map(|f| match f {
            async_imap::types::Flag::Custom(c) => Some(c.into_owned()),
            _ => None,
        })
        .take(500)
        .collect()
}

/// The categories asked in a patch body. None when the body has no Categories; an error
/// for a list that is not one of good names.
pub(crate) fn wanted(body: &Value) -> anyhow::Result<Option<Vec<String>>> {
    let Some(v) = body.get("Categories") else {
        return Ok(None);
    };
    let Some(list) = v.as_array() else {
        return Err(refused("Categories must be a list of names"));
    };
    if list.len() > MAX_CATEGORIES {
        return Err(refused(format!("at most {MAX_CATEGORIES} categories on one mail")));
    }
    let mut out: Vec<String> = Vec::new();
    for item in list {
        let Some(name) = item.as_str().map(str::trim) else {
            return Err(refused("a category must be a name"));
        };
        if name.is_empty() {
            continue;
        }
        if !name_ok(name) {
            return Err(refused(format!(
                "a category name has at most {MAX_NAME} characters and no , or ;"
            )));
        }
        if !out.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            out.push(name.to_owned());
        }
    }
    Ok(Some(out))
}

/// What to STORE: (keywords to add, keywords to take off). `current` are the keywords
/// the mail has now, only the ones that are a category are touched.
pub(crate) fn diff(current: &[String], wanted: &[String]) -> (Vec<String>, Vec<String>) {
    let has = |list: &[String], name: &str| list.iter().any(|n| n.eq_ignore_ascii_case(name));
    let now: Vec<(String, &String)> = current
        .iter()
        .filter(|kw| is_atom(kw))
        .filter_map(|kw| name_of(kw).map(|n| (n, kw)))
        .collect();
    let remove: Vec<String> = now
        .iter()
        .filter(|(n, _)| !has(wanted, n))
        .map(|(_, kw)| (*kw).clone())
        .collect();
    let mut add: Vec<String> = Vec::new();
    for name in wanted {
        if now.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            continue;
        }
        if let Some(kw) = keyword_of(name)
            && !add.contains(&kw)
        {
            add.push(kw);
        }
    }
    (add, remove)
}

/// Can the open mailbox keep these new keywords? PERMANENTFLAGS with `\*` says any new
/// keyword is fine, else only the ones it lists. No PERMANENTFLAGS at all means every
/// flag is kept (rfc 3501 7.1).
pub(crate) fn can_keep(permanent: &[async_imap::types::Flag<'_>], add: &[String]) -> bool {
    use async_imap::types::Flag;
    permanent.is_empty()
        || permanent.iter().any(|f| matches!(f, Flag::MayCreate))
        || add.iter().all(|kw| {
            permanent
                .iter()
                .any(|f| matches!(f, Flag::Custom(c) if c.eq_ignore_ascii_case(kw)))
        })
}

pub(crate) const CANT_KEEP: &str = "this mail server can not keep categories";

pub(crate) fn cant_keep() -> anyhow::Error {
    refused(CANT_KEEP)
}

/// A colour for a name: the thunderbird ones their own, others a fixed one from the name.
fn color_of(name: &str) -> String {
    if let Some((_, _, c)) = LABELS.iter().find(|(_, n, _)| n.eq_ignore_ascii_case(name)) {
        return (*c).to_owned();
    }
    let sum = name
        .to_lowercase()
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    format!("preset{}", sum % 25)
}

/// The master category list of an imap or pop account: it has none on the server, so the
/// five thunderbird ones and the ones found in use.
pub(crate) fn master_list(in_use: &[String]) -> Value {
    let mut names: Vec<String> = LABELS.iter().map(|(_, n, _)| (*n).to_owned()).collect();
    for n in in_use.iter().take(200) {
        if name_ok(n) && !names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
            names.push(n.clone());
        }
    }
    let value: Vec<Value> = names
        .iter()
        .map(|n| json!({"Id": n, "DisplayName": n, "Color": color_of(n)}))
        .collect();
    json!({ "value": value })
}

/// A new master category: only checked and answered, it is kept on the mails it gets.
pub(crate) fn new_category(body: &Value) -> anyhow::Result<Value> {
    let name = body
        .get("DisplayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if !name_ok(name) || keyword_of(name).is_none() {
        return Err(refused(format!(
            "a category needs a name of at most {MAX_NAME} characters, without , or ;"
        )));
    }
    Ok(json!({"Id": name, "DisplayName": name, "Color": color_of(name)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::types::Flag;
    use std::borrow::Cow;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn plain_names_go_as_they_are() {
        assert_eq!(keyword_of("Red").as_deref(), Some("Red"));
        assert_eq!(keyword_of("project-x_2").as_deref(), Some("project-x_2"));
        assert_eq!(keyword_of("  Blue ").as_deref(), Some("Blue"));
    }

    #[test]
    fn other_names_are_escaped_and_come_back() {
        for name in [
            "To Do later",
            "Privé",
            "a#b",
            "$money",
            "x(y)z",
            "50% \"off\"",
            "back\\slash]",
            "日本",
            "smile 😀",
        ] {
            let kw = keyword_of(name).unwrap();
            assert!(is_atom(&kw), "{kw} is no atom");
            assert!(!kw.starts_with('$') && !kw.starts_with('\\'));
            assert_eq!(name_of(&kw).as_deref(), Some(name), "{kw}");
        }
        assert_eq!(keyword_of("To Do later").as_deref(), Some("To#20Do#20later"));
        assert_eq!(keyword_of("Privé").as_deref(), Some("Priv#C3#A9"));
        assert_eq!(keyword_of("$money").as_deref(), Some("#24money"));
        assert_eq!(keyword_of("a#b").as_deref(), Some("a#23b"));
        assert_eq!(keyword_of("Junk").as_deref(), Some("#4Aunk"));
        assert_eq!(name_of("#4Aunk").as_deref(), Some("Junk"));
    }

    #[test]
    fn thunderbird_labels() {
        assert_eq!(name_of("$label1").as_deref(), Some("Important"));
        assert_eq!(name_of("$Label4").as_deref(), Some("To Do"));
        assert_eq!(keyword_of("to do").as_deref(), Some("$label4"));
        assert_eq!(keyword_of("Later").as_deref(), Some("$label5"));
        assert_eq!(name_of("$label6"), None);
    }

    #[test]
    fn bad_names_are_refused() {
        assert_eq!(keyword_of(""), None);
        assert_eq!(keyword_of("   "), None);
        assert_eq!(keyword_of("a,b"), None);
        assert_eq!(keyword_of("a;b"), None);
        assert_eq!(keyword_of("a\nb"), None);
        assert_eq!(keyword_of(&"x".repeat(MAX_NAME + 1)), None);
        assert!(keyword_of(&"x".repeat(MAX_NAME)).is_some());
        // a long non ascii name still fits
        assert!(keyword_of(&"é".repeat(MAX_NAME)).is_some_and(|k| k.len() <= MAX_KEYWORD));
    }

    #[test]
    fn system_and_other_keywords_are_no_category() {
        for kw in [
            "\\Seen", "\\Junk", "$Forwarded", "$MDNSent", "$Junk", "$NotJunk", "NonJunk", "Junk",
            "$Phishing", "$SubmitPending", "$Submitted", "$MailFlagBit0", "$MailFlagBit2", "",
        ] {
            assert_eq!(name_of(kw), None, "{kw}");
        }
        // a keyword of an other program with a # that is no escape: as it is
        assert_eq!(name_of("C#").as_deref(), Some("C#"));
        assert_eq!(name_of("#zz").as_deref(), Some("#zz"));
        // an escape that makes a control char: as it is too
        assert_eq!(name_of("a#0Ab").as_deref(), Some("a#0Ab"));
        assert_eq!(name_of(&"x".repeat(MAX_KEYWORD + 1)), None);
    }

    #[test]
    fn categories_of_flags() {
        let got = categories(["$label1", "Red", "red", "$Forwarded", "\\Seen", "Priv#C3#A9"]);
        assert_eq!(got, s(&["Important", "Red", "Privé"]));
        let many: Vec<String> = (0..100).map(|i| format!("k{i}")).collect();
        assert_eq!(categories(many.iter().map(String::as_str)).len(), MAX_CATEGORIES);
    }

    #[test]
    fn diff_adds_and_removes_only_categories() {
        let current = s(&["$Forwarded", "$label1", "Red", "NonJunk"]);
        let (add, remove) = diff(&current, &s(&["important", "To Do", "Blue sky"]));
        assert_eq!(add, s(&["$label4", "Blue#20sky"]));
        assert_eq!(remove, s(&["Red"]));
        let (add, remove) = diff(&current, &[]);
        assert!(add.is_empty());
        assert_eq!(remove, s(&["$label1", "Red"]));
        // the same name twice in an other case: the keyword already there stays
        let (add, remove) = diff(&s(&["Important", "$label1"]), &s(&["Important"]));
        assert!(add.is_empty() && remove.is_empty());
    }

    #[test]
    fn wanted_from_body() {
        assert_eq!(wanted(&json!({"IsRead": true})).unwrap(), None);
        assert_eq!(
            wanted(&json!({"Categories": ["Red", " red ", "", "Blue"]})).unwrap(),
            Some(s(&["Red", "Blue"]))
        );
        assert_eq!(wanted(&json!({"Categories": []})).unwrap(), Some(vec![]));
        for bad in [
            json!({"Categories": "Red"}),
            json!({"Categories": [1]}),
            json!({"Categories": ["a;b"]}),
            json!({"Categories": vec!["x"; MAX_CATEGORIES + 1]}),
        ] {
            let e = wanted(&bad).unwrap_err();
            assert!(e.downcast_ref::<Refused>().is_some());
        }
    }

    #[test]
    fn permanent_flags() {
        let add = s(&["Red"]);
        assert!(can_keep(&[], &add));
        assert!(can_keep(&[Flag::Seen, Flag::MayCreate], &add));
        assert!(!can_keep(&[Flag::Seen, Flag::Flagged], &add));
        assert!(can_keep(&[Flag::Seen, Flag::Custom(Cow::Borrowed("red"))], &add));
        assert!(can_keep(&[Flag::Seen], &[]));
    }

    #[test]
    fn master_list_and_new() {
        let v = master_list(&s(&["Red", "important", "a;b"]));
        let names: Vec<&str> = v["value"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["DisplayName"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Important", "Work", "Personal", "To Do", "Later", "Red"]);
        assert_eq!(v["value"][0]["Color"], "preset0");
        assert_eq!(color_of("Red"), color_of("red"));
        assert_eq!(new_category(&json!({"DisplayName": " Blue "})).unwrap()["DisplayName"], "Blue");
        assert!(new_category(&json!({"DisplayName": ""})).is_err());
        assert!(new_category(&json!({})).is_err());
    }
}
