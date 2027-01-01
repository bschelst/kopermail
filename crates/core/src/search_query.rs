// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The words of the search box, with operators like `from:ana is:unread -subject:"x y"`.
//! Pure: no clock, no io. The caller gives today for `today`/`yesterday`.
//!
//! Every term must match (AND). A leading `-` turns a term around. A key we do not
//! know, or a value that makes no sense (`before:soon`), is just text then.

/// most terms in one query, more are dropped
pub const MAX_TERMS: usize = 32;
/// longest value of one term in chars, longer is cut
pub const MAX_VALUE: usize = 254;

/// A day in the calendar, no time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn month_len(y: i32, m: u8) -> u8 {
    match m {
        2 if leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Day {
    /// None for a day that does not exist (2026-02-30) or a year far away.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Day> {
        let ok = (1900..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= month_len(year, month);
        ok.then_some(Day { year, month, day })
    }

    /// days since 1970-01-01 (the civil calendar trick, works for all our years)
    pub fn epoch_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    pub fn from_epoch_days(z: i64) -> Option<Day> {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        Day::new(
            i32::try_from(y).ok()?,
            u8::try_from(m).ok()?,
            u8::try_from(d).ok()?,
        )
    }

    pub fn plus_days(self, n: i64) -> Option<Day> {
        Day::from_epoch_days(self.epoch_days().checked_add(n)?)
    }

    /// 2026-11-03
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// 3-Nov-2026, the date form of imap SEARCH
    pub fn imap(self) -> String {
        let name = MONTHS[usize::from(self.month.clamp(1, 12)) - 1];
        format!("{}-{name}-{}", self.day, self.year)
    }

    /// unix second of 00:00 that day, for a zone `offset` seconds east of utc
    pub fn start_unix(self, offset: i64) -> i64 {
        self.epoch_days() * 86_400 - offset
    }

    /// yyyy-mm-dd or yyyy/mm/dd, or today and yesterday
    fn parse(text: &str, today: Day) -> Option<Day> {
        match text.to_ascii_lowercase().as_str() {
            "today" => return Some(today),
            "yesterday" => return today.plus_days(-1),
            _ => {}
        }
        let mut parts = text.split(['-', '/']);
        let y = parts.next()?;
        let m = parts.next()?;
        let d = parts.next()?;
        if parts.next().is_some() || y.len() != 4 {
            return None;
        }
        Day::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
    }
}

/// What one term looks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// plain word or "a phrase": anywhere
    Text(String),
    From(String),
    To(String),
    Cc(String),
    Subject(String),
    Body(String),
    HasAttachment,
    Unread,
    Read,
    Flagged,
    Pinned,
    /// a folder name (or inbox, sent, drafts ...)
    In(String),
    Category(String),
    /// received before this day (the day itself not)
    Before(Day),
    /// received on this day or later
    After(Day),
    On(Day),
    /// bigger than this many bytes
    Larger(u64),
    Smaller(u64),
}

/// One term with where it stands in the text (byte range), so a chip can take it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub negated: bool,
    pub filter: Filter,
    pub span: (usize, usize),
}

impl Term {
    /// short text for a chip: `from: ana`, `not unread`
    pub fn label(&self) -> String {
        let core = match &self.filter {
            Filter::Text(t) if t.contains(' ') => format!("\"{t}\""),
            Filter::Text(t) => t.clone(),
            Filter::From(v) => lang::tr!("from: {v}", v = v),
            Filter::To(v) => lang::tr!("to: {v}", v = v),
            Filter::Cc(v) => lang::tr!("cc: {v}", v = v),
            Filter::Subject(v) => lang::tr!("subject: {v}", v = v),
            Filter::Body(v) => lang::tr!("body: {v}", v = v),
            Filter::HasAttachment => lang::tr!("has attachment").into(),
            Filter::Unread => lang::tr!("unread").into(),
            Filter::Read => lang::tr!("read").into(),
            Filter::Flagged => lang::tr!("flagged").into(),
            Filter::Pinned => lang::tr!("pinned").into(),
            Filter::In(v) => lang::tr!("in: {v}", v = v),
            Filter::Category(v) => lang::tr!("category: {v}", v = v),
            Filter::Before(d) => lang::tr!("before {day}", day = d.iso()),
            Filter::After(d) => lang::tr!("after {day}", day = d.iso()),
            Filter::On(d) => lang::tr!("on {day}", day = d.iso()),
            Filter::Larger(n) => lang::tr!("larger than {size}", size = size_text(*n)),
            Filter::Smaller(n) => lang::tr!("smaller than {size}", size = size_text(*n)),
        };
        if self.negated {
            lang::tr!("not {what}", what = core)
        } else {
            core
        }
    }
}

fn size_text(n: u64) -> String {
    match n {
        n if n >= 1 << 20 && n % (1 << 20) == 0 => format!("{} MB", n >> 20),
        n if n >= 1 << 10 && n % (1 << 10) == 0 => format!("{} KB", n >> 10),
        n => format!("{n} bytes"),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub terms: Vec<Term>,
}

impl Query {
    pub fn parse(text: &str, today: Day) -> Query {
        let terms = tokens(text)
            .into_iter()
            .filter_map(|t| term(&t, today))
            .take(MAX_TERMS)
            .collect();
        Query { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// true when the query is more than plain words: then the operator search runs,
    /// plain words keep the old search as it was
    pub fn has_operators(&self) -> bool {
        self.terms
            .iter()
            .any(|t| t.negated || !matches!(t.filter, Filter::Text(_)))
    }

    /// the terms that are not plain positive words (these get a chip)
    pub fn operators(&self) -> impl Iterator<Item = &Term> {
        self.terms
            .iter()
            .filter(|t| t.negated || !matches!(t.filter, Filter::Text(_)))
    }
}

/// The text with the term of `span` taken out, spaces tidied.
pub fn without_span(text: &str, span: (usize, usize)) -> String {
    let (a, b) = span;
    if a > b || b > text.len() || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
        return text.to_owned();
    }
    let joined = format!("{}{}", &text[..a], &text[b..]);
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// a raw piece of the text: maybe a key, the value without its quotes, quoted or not
struct Token {
    negated: bool,
    key: Option<String>,
    value: String,
    quoted: bool,
    raw: String,
    span: (usize, usize),
}

/// Split on spaces, a "quoted part" stays together, also after `key:`.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut end = start;
        let mut in_quote = false;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_whitespace() && !in_quote {
                break;
            }
            if c == '"' {
                in_quote = !in_quote;
            }
            end = i + c.len_utf8();
            chars.next();
        }
        if let Some(t) = token(&text[start..end], (start, end)) {
            out.push(t);
        }
    }
    out
}

fn token(raw: &str, span: (usize, usize)) -> Option<Token> {
    let (negated, body) = match raw.strip_prefix('-') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, raw),
    };
    // a key only before the first quote: "a:b" is a phrase, not a key
    let key_end = body.find(':').filter(|&i| !body[..i].contains('"') && i > 0);
    let (key, rest) = match key_end {
        Some(i) => (Some(body[..i].to_ascii_lowercase()), &body[i + 1..]),
        None => (None, body),
    };
    let quoted = rest.starts_with('"');
    let value: String = rest
        .chars()
        .filter(|c| *c != '"' && !c.is_control())
        .take(MAX_VALUE)
        .collect();
    let value = value.trim().to_owned();
    if key.is_none() && value.is_empty() {
        return None;
    }
    Some(Token {
        negated,
        key,
        value,
        quoted,
        raw: body.chars().filter(|c| *c != '"').take(MAX_VALUE).collect(),
        span,
    })
}

fn term(t: &Token, today: Day) -> Option<Term> {
    let filter = match t.key.as_deref() {
        None => Some(Filter::Text(t.value.clone())),
        // still typing the value: no filter yet, also no text
        Some(k) if t.value.is_empty() && KEYS.contains(&k) && !t.quoted => return None,
        Some(k) => keyed(k, &t.value, today),
    };
    // unknown key or a value that makes no sense: the whole thing is text
    let filter = filter.unwrap_or_else(|| Filter::Text(t.raw.trim().to_owned()));
    if matches!(&filter, Filter::Text(s) if s.is_empty()) {
        return None;
    }
    Some(Term {
        negated: t.negated,
        filter,
        span: t.span,
    })
}

/// the keys we know
const KEYS: &[&str] = &[
    "from", "to", "cc", "subject", "body", "has", "is", "in", "folder", "before", "after", "on",
    "size", "larger", "smaller", "category",
];

fn keyed(key: &str, value: &str, today: Day) -> Option<Filter> {
    let low = value.to_lowercase();
    let text = || (!value.is_empty()).then(|| value.to_owned());
    Some(match key {
        "from" => Filter::From(text()?),
        "to" => Filter::To(text()?),
        "cc" => Filter::Cc(text()?),
        "subject" => Filter::Subject(text()?),
        "body" => Filter::Body(text()?),
        "category" => Filter::Category(text()?),
        "in" | "folder" => Filter::In(text()?),
        "has" => match low.as_str() {
            "attachment" | "attachments" => Filter::HasAttachment,
            _ => return None,
        },
        "is" => match low.as_str() {
            "unread" => Filter::Unread,
            "read" => Filter::Read,
            "flagged" => Filter::Flagged,
            "pinned" => Filter::Pinned,
            _ => return None,
        },
        "before" => Filter::Before(Day::parse(value, today)?),
        "after" => Filter::After(Day::parse(value, today)?),
        "on" => Filter::On(Day::parse(value, today)?),
        "larger" => Filter::Larger(bytes(&low)?),
        "smaller" => Filter::Smaller(bytes(&low)?),
        "size" => match low.strip_prefix('<') {
            Some(rest) => Filter::Smaller(bytes(rest)?),
            None => Filter::Larger(bytes(low.strip_prefix('>').unwrap_or(&low))?),
        },
        _ => return None,
    })
}

/// 500, 10k, 10kb, 2m, 2mb, 1g
fn bytes(text: &str) -> Option<u64> {
    let t = text.trim().trim_end_matches('b');
    let (num, unit) = match t.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => t.split_at(i),
        None => (t, ""),
    };
    let n: u64 = num.parse().ok()?;
    let mul: u64 = match unit {
        "" => 1,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        _ => return None,
    };
    n.checked_mul(mul)
}

/// The operators for the hint list while typing: (what goes in the box, what it does).
pub const OPERATORS: &[(&str, &str)] = &[
    ("from:", "sender name or address"),
    ("to:", "a To recipient"),
    ("cc:", "a Cc recipient"),
    ("subject:", "word in the subject"),
    ("body:", "word in the text of the mail"),
    ("has:attachment", "mails with attachments"),
    ("is:unread", "unread mails"),
    ("is:read", "read mails"),
    ("is:flagged", "flagged mails"),
    ("is:pinned", "pinned mails"),
    ("in:", "a folder, like in:inbox"),
    ("category:", "a category name"),
    ("before:", "received before a day: 2026-11-30, today, yesterday"),
    ("after:", "received on or after a day"),
    ("on:", "received on one day"),
    ("size:>", "bigger than, like size:>2m or size:>500k"),
    ("size:<", "smaller than, like size:<100k"),
];

/// The operators that fit the word being typed at the end of the text. Empty when the
/// last word is done (a space after it) or nothing fits.
pub fn completions(text: &str) -> Vec<(&'static str, &'static str)> {
    if text.is_empty() || text.ends_with(char::is_whitespace) {
        return Vec::new();
    }
    let last = text.split_whitespace().last().unwrap_or("");
    let last = last.strip_prefix('-').unwrap_or(last).to_lowercase();
    if last.is_empty() || last.contains('"') {
        return Vec::new();
    }
    OPERATORS
        .iter()
        .filter(|(op, _)| op.starts_with(&last) && op.len() > last.len())
        .copied()
        .collect()
}

/// The text with its last word replaced by the operator (a `-` before it stays).
pub fn complete(text: &str, op: &str) -> String {
    let cut = text
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let minus = if text[cut..].starts_with('-') { "-" } else { "" };
    // a whole operator gets a space after it, the next word can come
    let tail = if op.ends_with(':') || op.ends_with('>') || op.ends_with('<') {
        ""
    } else {
        " "
    };
    format!("{}{minus}{op}{tail}", &text[..cut])
}

#[cfg(test)]
#[path = "search_query_tests.rs"]
mod tests;
