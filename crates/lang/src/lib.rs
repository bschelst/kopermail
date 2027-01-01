// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The language of the texts on the screen. A text in the code stays english, `tr!` looks it
//! up in locales/<language>.json. What is not translated yet comes in english, so a language
//! that is half done works too. Flemish takes the rest from dutch, west flemish from flemish
//! (`parent`). How to add one: docs/TRANSLATING.md.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};

mod plural;

/// (code, the json) of every file in locales/, made by build.rs
static FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/files.rs"));

/// the key a language has its own name under ("Nederlands")
const NAME_KEY: &str = "_language_name";
/// between the context and the text, in the key of `trc!`
const CONTEXT: char = '|';

pub struct Language {
    /// "nl", or "pt-BR"
    pub code: &'static str,
    /// in the language itself
    pub name: &'static str,
    texts: HashMap<&'static str, &'static str>,
    dates: chrono::Locale,
}

/// english first, then on their code
static ALL: LazyLock<Vec<Language>> = LazyLock::new(|| {
    let own: Vec<Language> = FILES.iter().filter_map(|(code, json)| read(code, json)).collect();
    let mut all: Vec<Language> = own
        .iter()
        .map(|l| Language { code: l.code, name: l.name, texts: with_parents(l, &own), dates: l.dates })
        .collect();
    all.sort_by_key(|l| (l.code != "en", l.code));
    all
});

/// place in ALL, 0 is english
static NOW: AtomicUsize = AtomicUsize::new(0);

fn read(code: &'static str, json: &'static str) -> Option<Language> {
    // the files are in the binary and a test reads each of them, so this is only for a typo
    // that came trough anyway: then that language is not there, no crash
    let texts: HashMap<String, String> = serde_json::from_str(json).ok()?;
    let keep = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    // empty: not translated yet
    let texts: HashMap<&'static str, &'static str> = texts
        .into_iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .map(|(k, v)| (keep(k), keep(v)))
        .collect();
    let name = texts.get(NAME_KEY).copied().filter(|_| code != "en").unwrap_or(if code == "en" { "English" } else { code });
    Some(Language { code, name, texts, dates: dates(code) })
}

/// The language that fills in what this one does not have: "nl-BE" has dutch under it.
fn parent(code: &str) -> Option<&str> {
    // west flemish is no region of an other code, so it has to be told
    if code == "vls" { Some("nl-BE") } else { code.rsplit_once('-').map(|(main, _)| main) }
}

/// The texts of the language, with the ones of its parents for what is missing.
fn with_parents(own: &Language, all: &[Language]) -> HashMap<&'static str, &'static str> {
    let mut texts = own.texts.clone();
    let mut up = parent(own.code);
    while let Some(code) = up {
        for (k, v) in all.iter().filter(|l| l.code == code).flat_map(|l| &l.texts) {
            texts.entry(*k).or_insert(*v);
        }
        up = parent(code);
    }
    texts
}

/// The code for a library with texts of its own. Those do not know west flemish and would
/// show english.
pub fn library_code() -> &'static str {
    match current() {
        "vls" => "nl-BE",
        code => code,
    }
}

/// How an assistant is asked for flemish: only "Flemish" gives plain dutch too often. None for
/// a language where the english name is enough.
pub fn asked(code: &str) -> Option<&'static str> {
    match code.replace('_', "-").to_ascii_lowercase().as_str() {
        "nl-be" => Some("Flemish (Dutch the way it is written in Belgium)"),
        "vls" => Some("West Flemish (the dialect of West Flanders, written the way people there spell it, not standard Dutch)"),
        _ => None,
    }
}

/// Every language there is, english first.
pub fn languages() -> &'static [Language] {
    &ALL
}

/// The code of the language on the screen now.
pub fn current() -> &'static str {
    now().code
}

fn now() -> &'static Language {
    let i = NOW.load(Ordering::Relaxed);
    ALL.get(i).unwrap_or_else(|| {
        static EMPTY: OnceLock<Language> = OnceLock::new();
        EMPTY.get_or_init(|| Language { code: "en", name: "English", texts: HashMap::new(), dates: chrono::Locale::POSIX })
    })
}

/// For the names of days and months: `day.format_localized("%A", lang::locale())`.
pub fn locale() -> chrono::Locale {
    now().dates
}

/// A number that is written the english way ("1,234.5") how this language writes it:
/// "1.234,5" in dutch, flemish and german.
pub fn number(english: String) -> String {
    if matches!(current(), "nl" | "nl-BE" | "vls" | "de") { swap_marks(&english) } else { english }
}

fn swap_marks(number: &str) -> String {
    number
        .chars()
        .map(|c| match c {
            ',' => '.',
            '.' => ',',
            c => c,
        })
        .collect()
}

/// The pattern of a date, how this language writes it: "23 December" is "23. Dezember" in
/// german. `day.format_localized(lang::date("%a %-d %b"), lang::locale())`.
pub fn date(pattern: &'static str) -> &'static str {
    if current() == "de" { with_dots(pattern) } else { pattern }
}

fn with_dots(pattern: &'static str) -> &'static str {
    // only the handful of patterns from the code get in here, so it stays small
    static SEEN: Mutex<BTreeMap<&'static str, &'static str>> = Mutex::new(BTreeMap::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.entry(pattern).or_insert_with(|| {
        let dots = pattern.replace("%-d %", "%-d. %").replace("%A %-d", "%A, %-d").replace("%a %-d", "%a, %-d");
        Box::leak(dots.into_boxed_str())
    })
}

/// The names of days and months come from the glibc locales, those have a country too. For
/// most languages that is the same two letters, the others are in the list. One we dont
/// know gets the english names.
fn dates(code: &str) -> chrono::Locale {
    const COUNTRY: [(&str, &str); 28] = [
        ("ar", "EG"), ("be", "BY"), ("bs", "BA"), ("ca", "ES"), ("cs", "CZ"), ("cy", "GB"),
        ("da", "DK"), ("el", "GR"), ("et", "EE"), ("eu", "ES"), ("fa", "IR"), ("ga", "IE"),
        ("gl", "ES"), ("he", "IL"), ("hi", "IN"), ("hy", "AM"), ("ja", "JP"), ("ka", "GE"),
        ("kk", "KZ"), ("ko", "KR"), ("ms", "MY"), ("nb", "NO"), ("sl", "SI"), ("sr", "RS"),
        ("sv", "SE"), ("uk", "UA"), ("vi", "VN"), ("zh", "CN"),
    ];
    match code {
        "en" => return chrono::Locale::POSIX,
        // there is no locale of it, the days are the ones of flanders
        "vls" => return chrono::Locale::nl_BE,
        _ => {}
    }
    let with_country = match code.split_once('-') {
        Some((lang, country)) => format!("{lang}_{country}"),
        None => {
            let country = COUNTRY.iter().find(|(l, _)| *l == code).map_or_else(|| code.to_uppercase(), |(_, c)| (*c).to_owned());
            format!("{code}_{country}")
        }
    };
    chrono::Locale::try_from(with_country.as_str()).unwrap_or(chrono::Locale::POSIX)
}

/// Show this language from now on. None: the one of the computer. Gives the code it became.
pub fn set(chosen: Option<&str>) -> &'static str {
    let system = || sys_locale::get_locales().collect::<Vec<_>>();
    let wanted = chosen.map_or_else(system, |c| vec![c.to_owned()]);
    NOW.store(pick(&wanted), Ordering::Relaxed);
    current()
}

/// The first one of `wanted` we have: "nl-BE" also takes "nl". English when there is none.
fn pick(wanted: &[String]) -> usize {
    let clean = |s: &str| s.split(['.', '@']).next().unwrap_or("").replace('_', "-").to_lowercase();
    let find = |code: &str| ALL.iter().position(|l| l.code.to_lowercase() == code);
    wanted
        .iter()
        .map(|w| clean(w))
        .find_map(|w| find(&w).or_else(|| find(w.split('-').next().unwrap_or(""))))
        .unwrap_or(0)
}

/// Is there a language with this code? For a settings file that somebody changed by hand.
pub fn known(code: &str) -> bool {
    ALL.iter().any(|l| l.code == code)
}

/// For `tr!`: the text for `key`, or the key itself.
pub fn text(key: &'static str) -> &'static str {
    now().texts.get(key).copied().unwrap_or(key)
}

/// For `trc!`: the key is "context|text".
pub fn text_in(key: &'static str) -> &'static str {
    now().texts.get(key).copied().unwrap_or_else(|| key.split_once(CONTEXT).map_or(key, |(_, t)| t))
}

/// A label in the middle of a sentence ("By date"). German nouns keep their capital.
pub fn inside(label: &str) -> String {
    if current() == "de" { label.to_owned() } else { label.to_lowercase() }
}

/// For `trn!`: `many` is the key, the language says wich form belongs to `n`.
pub fn count(n: usize, one: &'static str, many: &'static str) -> &'static str {
    let l = now();
    let form = |suffix: &str| l.texts.get(format!("{many}_{suffix}").as_str()).copied();
    form(plural::suffix(l.code, n)).or_else(|| form("other")).unwrap_or(if n == 1 { one } else { many })
}

/// Put the values in the {names} of a text. A value with a { in it is not looked at again.
pub fn fill(text: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let found = after.split_once('}').and_then(|(name, left)| {
            values.iter().find(|(n, _)| *n == name).map(|(_, v)| (v.to_string(), left))
        });
        match found {
            Some((v, left)) => {
                out.push_str(&v);
                rest = left;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The english text behind something that is on the screen, "3 mails verplaatst" gives
/// "{n} mails moved". None in english, or when no text looks like it. The one with the
/// most fixed letters wins, so "{a} {b}" does not take everything.
pub fn source(shown: &str) -> Option<&'static str> {
    // the english text is the key itself, there is nothing to find
    if current() == "en" {
        return None;
    }
    let texts = &now().texts;
    texts
        .iter()
        .filter(|(_, v)| looks_like(shown, v))
        .max_by_key(|(k, v)| (fixed(v), **k))
        .map(|(k, _)| *k)
}

/// The parts of a text around its {values}.
fn parts(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((_, left)) = after.split_once('}') else { break };
        parts.push(before);
        rest = left;
    }
    parts.push(rest);
    parts
}

fn fixed(text: &str) -> usize {
    parts(text).iter().flat_map(|p| p.chars()).filter(|c| c.is_alphabetic()).count()
}

fn looks_like(shown: &str, text: &str) -> bool {
    let parts = parts(text);
    let [first, middle @ .., last] = parts.as_slice() else { return shown == text };
    // only values and no letters fits on everything
    if fixed(text) < 4 {
        return false;
    }
    let Some(mut rest) = shown.strip_prefix(first).and_then(|r| r.strip_suffix(last)) else { return false };
    middle.iter().all(|p| match rest.split_once(p) {
        Some((_, after)) => {
            rest = after;
            true
        }
        None => false,
    })
}

/// `tr!("New mail")` is a `&'static str`, `tr!("{n} shown", n = 3)` a `String`.
#[macro_export]
macro_rules! tr {
    ($key:literal $(,)?) => { $crate::text($key) };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::fill($crate::text($key), &[$((stringify!($name), &$value)),+])
    };
}

/// For a text in a `const`: `tk!("Blue")` is the literal itself, `lang::text(..)` translates
/// it on the place where it shows.
#[macro_export]
macro_rules! tk {
    ($key:literal $(,)?) => { $key };
}

/// The same word can need an other translation: `trc!("folder|Archive")` and
/// `trc!("button|Archive")`. In english only the part after the | shows.
#[macro_export]
macro_rules! trc {
    ($key:literal $(,)?) => { $crate::text_in($key) };
}

/// `trn!(n, "{n} mail", "{n} mails")`, a `String`. {n} is always there.
#[macro_export]
macro_rules! trn {
    ($n:expr, $one:literal, $many:literal $(, $name:ident = $value:expr)* $(,)?) => {{
        let n: usize = $n;
        $crate::fill($crate::count(n, $one, $many), &[("n", &n) $(, (stringify!($name), &$value))*])
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_language_of_the_computer() {
        let code = |w: &[&str]| ALL[pick(&w.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())].code;
        assert_eq!(code(&["nl-NL"]), "nl");
        assert_eq!(code(&["nl-BE"]), "nl-BE");
        assert_eq!(code(&["nl_BE.UTF-8", "fr-BE"]), "nl-BE");
        assert_eq!(code(&["vls-BE"]), "vls");
        // the first one is not there: the next one of the user
        assert_eq!(code(&["xx-YY", "nl"]), "nl");
        assert_eq!(code(&["xx"]), "en");
        assert_eq!(code(&["C.UTF-8"]), "en");
        assert_eq!(code(&[]), "en");
        assert!(known("nl") && !known("../nl") && !known(""));
    }

    #[test]
    fn fills_the_values_in() {
        assert_eq!(fill("{n} of {all}", &[("n", &1), ("all", &"{n}")]), "1 of {n}");
        assert_eq!(fill("{who} é {", &[("n", &1)]), "{who} é {");
        // other order, a translation can need that
        assert_eq!(fill("{b}, {a}", &[("a", &1), ("b", &2)]), "2, 1");
    }

    #[test]
    fn a_shown_text_is_found_back() {
        assert!(looks_like("3 mails verplaatst", "{n} mails verplaatst"));
        assert!(looks_like("Niet verplaatst: http 500", "Niet verplaatst: {e}"));
        assert!(looks_like("Van Jan naar {Piet}", "Van {a} naar {b}"));
        assert!(!looks_like("3 mails gewist", "{n} mails verplaatst"));
        assert!(!looks_like("Verplaatst", "Verplaatsen"));
        // the begin and the end may not use the same letters
        assert!(!looks_like("mails", "mails{n}mails"));
        assert!(!looks_like("whatever", "{a}: {b}"));
    }

    /// The only test that changes the language: the others see english.
    #[test]
    fn shows_the_language_and_english_for_the_rest() {
        assert_eq!(trn!(1, "{n} mail", "{n} mails"), "1 mail");
        assert_eq!(trn!(0, "{n} mail", "{n} mails"), "0 mails");
        assert_eq!(trc!("no such context|Archive"), "Archive");
        assert_eq!(set(Some("nl")), "nl");
        assert_eq!(inside("Datum"), "datum");
        assert_eq!(set(Some("de")), "de");
        assert_eq!(inside("Datum"), "Datum");
        assert_eq!(set(Some("nl")), "nl");
        assert_eq!(tr!("New mail"), "Nieuwe mail");
        assert_eq!(tr!("this is not in any file"), "this is not in any file");
        assert_eq!(trn!(3, "{n} thing without translation", "{n} things without translation"), "3 things without translation");
        // more keys can have this text, any of them is fine
        assert!(source("Nieuwe mail").is_some_and(|k| text(k) == "Nieuwe mail"));
        assert_eq!(source("zomaar iets dat nergens staat"), None);
        // the status bar takes a old sync error away with this
        assert_eq!(source(&tr!("Sync failed: {e}", e = "http 500")), Some("Sync failed: {e}"));
        assert_eq!(source(&tr!("Synced: {t}", t = "3 mappen")), Some("Synced: {t}"));
        assert_eq!(number("98,645".into()), "98.645");
        // flemish: its own word, else the dutch one
        assert_eq!(set(Some("nl-BE")), "nl-BE");
        assert_eq!((tr!("Mobile"), tr!("New mail")), ("Gsm", "Nieuwe mail"));
        assert_eq!(number("98,645".into()), "98.645");
        // west flemish: its own, then flemish, then dutch, and never english before those
        assert_eq!(set(Some("vls")), "vls");
        assert_eq!(library_code(), "nl-BE");
        assert_eq!((tr!("Delete"), tr!("Password"), tr!("Folding the newsletters")), ("Wegdoen", "Paswoord", "Nieuwsbrieven vouwen"));
        assert_eq!(number("98,645".into()), "98.645");
        assert_eq!(set(Some("en")), "en");
        assert_eq!(library_code(), "en");
        assert_eq!(number("98,645".into()), "98,645");
        assert_eq!(source("New mail"), None);
        assert_eq!(tr!("New mail"), "New mail");
    }

    #[test]
    fn a_language_has_the_texts_of_its_parents() {
        let of = |code: &str| ALL.iter().find(|l| l.code == code).unwrap();
        let (nl, be, vls) = (of("nl"), of("nl-BE"), of("vls"));
        for k in nl.texts.keys() {
            assert!(be.texts.contains_key(k) && vls.texts.contains_key(k), "{k}");
        }
        assert_eq!([nl.name, be.name, vls.name], ["Nederlands", "Vlaams", "West-Vlams"]);
        assert_eq!((parent("vls"), parent("nl-BE"), parent("nl")), (Some("nl-BE"), Some("nl"), None));
        // a language without a parent does not get texts of an other one
        assert!(!of("de").texts.values().any(|v| *v == "Nieuwe mail"));
    }

    #[test]
    fn numbers_change_the_dot_and_the_comma() {
        assert_eq!(swap_marks("98,645"), "98.645");
        assert_eq!(swap_marks("1,412.5 MB"), "1.412,5 MB");
    }

    #[test]
    fn german_dates_have_dots() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let show = |p| day.format_localized(with_dots(p), chrono::Locale::de_DE).to_string();
        assert_eq!(show("%A %-d %B %Y"), "Mittwoch, 23. Dezember 2026");
        assert_eq!(show("%a %-d %b"), "Mi, 23. Dez");
        assert_eq!(show("%B %Y"), "Dezember 2026");
    }

    #[test]
    fn days_and_months_have_a_locale() {
        assert_eq!(dates("en"), chrono::Locale::POSIX);
        assert_eq!(dates("nl"), chrono::Locale::nl_NL);
        assert_eq!(dates("sv"), chrono::Locale::sv_SE);
        assert_eq!(dates("pt-BR"), chrono::Locale::pt_BR);
        assert_eq!(dates("nl-BE"), chrono::Locale::nl_BE);
        assert_eq!(dates("vls"), chrono::Locale::nl_BE);
        assert_eq!(dates("xx"), chrono::Locale::POSIX);
        // a typo in the list would give english without a word
        for code in ["ar", "be", "bs", "ca", "cs", "cy", "da", "el", "et", "eu", "fa", "ga", "gl", "he", "hi", "hy", "ja",
            "ka", "kk", "ko", "ms", "nb", "sl", "sr", "sv", "uk", "vi", "zh", "de", "fr", "es", "it", "pl", "pt", "ru", "tr"]
        {
            assert_ne!(dates(code), chrono::Locale::POSIX, "{code}");
        }
        // each language we have, else its dates stay english and nobody sees why
        for l in languages().iter().filter(|l| l.code != "en") {
            assert_ne!(l.dates, chrono::Locale::POSIX, "{}: add its country to COUNTRY", l.code);
        }
    }
}
