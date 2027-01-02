// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The languages Translate knows, each with its own name and a small flag. The flags
//! are the 4x3 svgs of the flag-icons project (MIT, assets/flags/LICENSE), built in:
//! nothing is fetched while the app runs. A language without a country has no flag. The two
//! flemish ones are from wikimedia commons (CC0 and public domain).

pub(crate) mod picker;

use lang::{tk, tr};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use settings::MAX_TRANSLATE_LANGS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lang {
    pub code: &'static str,
    /// the english name, also what the assistant is asked
    pub name: &'static str,
    /// how the language calls itself
    pub native: &'static str,
    /// country of the flag, None: no flag (esperanto, catalan, latin)
    pub flag: Option<&'static str>,
}

const fn l(code: &'static str, name: &'static str, native: &'static str, flag: &'static str) -> Lang {
    Lang {
        code,
        name,
        native,
        flag: Some(flag),
    }
}

const fn n(code: &'static str, name: &'static str, native: &'static str) -> Lang {
    Lang {
        code,
        name,
        native,
        flag: None,
    }
}

pub const LANGS: [Lang; 51] = [
    l("en", tk!("English"), "English", "gb"),
    l("nl", tk!("Dutch"), "Nederlands", "nl"),
    l("nl-be", tk!("Flemish"), "Vlaams", "be-vlg"),
    l("vls", tk!("West Flemish"), "West-Vlams", "be-vwv"),
    l("fr", tk!("French"), "Français", "fr"),
    l("de", tk!("German"), "Deutsch", "de"),
    l("es", tk!("Spanish"), "Español", "es"),
    l("it", tk!("Italian"), "Italiano", "it"),
    l("pt", tk!("Portuguese"), "Português", "pt"),
    l("pl", tk!("Polish"), "Polski", "pl"),
    l("sv", tk!("Swedish"), "Svenska", "se"),
    l("da", tk!("Danish"), "Dansk", "dk"),
    l("no", tk!("Norwegian"), "Norsk", "no"),
    l("fi", tk!("Finnish"), "Suomi", "fi"),
    l("is", tk!("Icelandic"), "Íslenska", "is"),
    l("cs", tk!("Czech"), "Čeština", "cz"),
    l("sk", tk!("Slovak"), "Slovenčina", "sk"),
    l("hu", tk!("Hungarian"), "Magyar", "hu"),
    l("ro", tk!("Romanian"), "Română", "ro"),
    l("bg", tk!("Bulgarian"), "Български", "bg"),
    l("hr", tk!("Croatian"), "Hrvatski", "hr"),
    l("sr", tk!("Serbian"), "Српски", "rs"),
    l("sl", tk!("Slovenian"), "Slovenščina", "si"),
    l("el", tk!("Greek"), "Ελληνικά", "gr"),
    l("tr", tk!("Turkish"), "Türkçe", "tr"),
    l("ru", tk!("Russian"), "Русский", "ru"),
    l("uk", tk!("Ukrainian"), "Українська", "ua"),
    l("et", tk!("Estonian"), "Eesti", "ee"),
    l("lv", tk!("Latvian"), "Latviešu", "lv"),
    l("lt", tk!("Lithuanian"), "Lietuvių", "lt"),
    l("ga", tk!("Irish"), "Gaeilge", "ie"),
    l("mt", tk!("Maltese"), "Malti", "mt"),
    l("ar", tk!("Arabic"), "العربية", "sa"),
    l("he", tk!("Hebrew"), "עברית", "il"),
    l("fa", tk!("Persian"), "فارسی", "ir"),
    l("hi", tk!("Hindi"), "हिन्दी", "in"),
    l("bn", tk!("Bengali"), "বাংলা", "bd"),
    l("ur", tk!("Urdu"), "اردو", "pk"),
    l("zh", tk!("Chinese"), "中文", "cn"),
    l("ja", tk!("Japanese"), "日本語", "jp"),
    l("ko", tk!("Korean"), "한국어", "kr"),
    l("th", tk!("Thai"), "ไทย", "th"),
    l("vi", tk!("Vietnamese"), "Tiếng Việt", "vn"),
    l("id", tk!("Indonesian"), "Bahasa Indonesia", "id"),
    l("ms", tk!("Malay"), "Bahasa Melayu", "my"),
    l("tl", tk!("Filipino"), "Filipino", "ph"),
    l("sw", tk!("Swahili"), "Kiswahili", "ke"),
    l("af", tk!("Afrikaans"), "Afrikaans", "za"),
    n("ca", tk!("Catalan"), "Català"),
    n("eo", tk!("Esperanto"), "Esperanto"),
    n("la", tk!("Latin"), "Latina"),
];

impl Lang {
    /// The name in the language of the app. `name` stays english, the assistant gets that one.
    pub fn shown(&self) -> &'static str {
        lang::text(self.name)
    }

    /// How the assistant is asked for it.
    pub fn asked(&self) -> &'static str {
        lang::asked(self.code).unwrap_or(self.name)
    }

    /// Only the assistant can write it, a translation service or the dictation has dutch only.
    pub fn only_assistant(&self) -> bool {
        matches!(self.code, "nl-be" | "vls")
    }
}

pub fn by_code(code: &str) -> Option<&'static Lang> {
    // the list says "no" for norwegian, the app and the system have the code of bokmål
    let code = if code == "nb" { "no" } else { code };
    LANGS.iter().find(|l| l.code == code)
}

/// "pt" of "pt-BR".
pub(crate) fn base(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

/// The country of the flag for a language of the app: "pt-BR" has the one of Brazil.
pub(crate) fn country_of(code: &str) -> Option<&'static str> {
    // "nl-BE" and "vls" are in the list with a flag of their own, belgium is not
    if let Some(l) = by_code(&code.to_ascii_lowercase()) {
        return l.flag;
    }
    let own = code.split('-').nth(1).map(str::to_lowercase);
    own.and_then(|c| FLAGS.iter().find(|f| **f == c).copied()).or_else(|| by_code(base(code))?.flag)
}

/// The place of a language in LANGS, what AiTask::Translate carries.
pub fn index_of(code: &str) -> Option<u8> {
    LANGS.iter().position(|l| l.code == code).map(|i| i as u8)
}

/// Lowercase without the common accents, so "francais" finds Français.
pub(crate) fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'č' => 'c',
            'š' => 's',
            'ž' => 'z',
            'ñ' => 'n',
            'ă' => 'a',
            'ț' => 't',
            'ș' => 's',
            other => other,
        })
        .collect()
}

/// The languages that match: the name on the screen, the english or own one, or the code. Empty: all.
pub fn search(query: &str) -> Vec<&'static Lang> {
    let q = fold(query.trim());
    if q.is_empty() {
        return LANGS.iter().collect();
    }
    LANGS
        .iter()
        .filter(|l| fold(l.name).contains(&q) || fold(l.shown()).contains(&q) || fold(l.native).contains(&q) || l.code == q)
        .collect()
}

/// A tick on or off. Err when a sixth would go on.
pub fn toggle(chosen: &[String], code: &str) -> Result<Vec<String>, &'static str> {
    if chosen.iter().any(|c| c == code) {
        return Ok(chosen.iter().filter(|c| *c != code).cloned().collect());
    }
    if chosen.len() >= MAX_TRANSLATE_LANGS {
        return Err(tr!("at most 5"));
    }
    if by_code(code).is_none() {
        return Ok(chosen.to_vec());
    }
    Ok(chosen.iter().cloned().chain([code.to_owned()]).collect())
}

/// The language of the system ("nl" of nl_BE.UTF-8), when the app knows it.
pub fn system_lang() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
        .and_then(|v| v.get(..2).map(str::to_ascii_lowercase))
        .filter(|c| by_code(c).is_some())
}

/// What Translate offers: the ones ticked, or english and the system language.
pub fn chosen(setting: &[String], system: Option<&str>) -> Vec<&'static Lang> {
    let codes: Vec<String> = if setting.is_empty() {
        std::iter::once("en".to_owned())
            .chain(system.filter(|s| *s != "en").map(str::to_owned))
            .collect()
    } else {
        setting.to_vec()
    };
    codes.iter().filter_map(|c| by_code(c)).collect()
}

macro_rules! flags {
    ($($c:literal),* $(,)?) => {
        /// The countries with a flag.
        const FLAGS: &[&str] = &[$($c),*];

        /// The svg of a flag, built in.
        fn flag_svg(country: &str) -> Option<&'static [u8]> {
            match country {
                $($c => Some(include_bytes!(concat!("../../../../assets/flags/", $c, ".svg")).as_slice()),)*
                _ => None,
            }
        }
    };
}
flags!(
    "gb", "nl", "fr", "de", "es", "it", "pt", "pl", "se", "dk", "no", "fi", "is", "cz", "sk",
    "hu", "ro", "bg", "hr", "rs", "si", "gr", "tr", "ru", "ua", "ee", "lv", "lt", "ie", "mt",
    "sa", "il", "ir", "in", "bd", "pk", "cn", "jp", "kr", "th", "vn", "id", "my", "ph", "ke",
    "za", "at", "ch", "au", "ca", "us", "ar", "bo", "cl", "co", "cr", "cu", "do", "ec", "gq",
    "gt", "hn", "mx", "ni", "pa", "pe", "pr", "py", "sv", "uy", "ve", "by", "ba", "iq", "mn",
    "np", "lk", "al", "tz", "la", "br", "gb-sct", "be-vlg", "be-vwv"
);

/// A flag of this country is built in.
#[cfg(test)]
pub fn has_flag(country: &str) -> bool {
    flag_svg(country).is_some()
}

/// The svg with a small size of its own: drawn at 640x480 (the view box) it would take
/// a megabyte per flag. Twice the shown size, it stays sharp on a hidpi screen.
fn sized_svg(svg: &[u8]) -> Vec<u8> {
    const SIZE: &[u8] = br#"<svg width="40" height="30" "#;
    match svg.windows(5).position(|w| w == b"<svg ") {
        Some(at) => {
            let mut out = Vec::with_capacity(svg.len() + SIZE.len());
            out.extend_from_slice(&svg[..at]);
            out.extend_from_slice(SIZE);
            out.extend_from_slice(&svg[at + 5..]);
            out
        }
        None => svg.to_vec(),
    }
}

/// The flag of a country (flag-icons name) as a picture, made once.
pub fn country_flag(country: &'static str) -> Option<Arc<gpui::Image>> {
    static CACHE: LazyLock<Mutex<HashMap<&'static str, Arc<gpui::Image>>>> =
        LazyLock::new(Default::default);
    let mut cache = CACHE.lock().ok()?;
    if let Some(img) = cache.get(country) {
        return Some(img.clone());
    }
    let img = Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Svg,
        sized_svg(flag_svg(country)?),
    ));
    cache.insert(country, img.clone());
    Some(img)
}

/// A flag 20x15, or the same room empty, so names line up.
pub fn flag_el(lang: &Lang) -> gpui::AnyElement {
    country_flag_el(lang.flag)
}

/// Same for a country, None gives the empty room.
pub fn country_flag_el(country: Option<&'static str>) -> gpui::AnyElement {
    use gpui::{IntoElement as _, Styled as _, div, px};
    match country.and_then(country_flag) {
        Some(img) => gpui::img(img)
            .w(px(20.))
            .h(px(15.))
            .flex_none()
            .into_any_element(),
        None => div().w(px(20.)).h(px(15.)).flex_none().into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_45_languages_with_flags_where_there_is_a_country() {
        assert!(LANGS.len() >= 45);
        for l in &LANGS {
            match l.flag {
                Some(c) => assert!(flag_svg(c).is_some(), "no flag for {}", l.code),
                None => assert!(["ca", "eo", "la"].contains(&l.code)),
            }
        }
        assert_eq!(by_code("en").unwrap().flag, Some("gb"));
        assert_eq!(by_code("nl").unwrap().asked(), "Dutch");
        assert!(by_code("vls").unwrap().asked().starts_with("West Flemish (the dialect"));
        assert!(by_code("nl-be").unwrap().only_assistant() && !by_code("nl").unwrap().only_assistant());
        assert_eq!(by_code("es").unwrap().flag, Some("es"));
        assert_eq!(by_code("ar").unwrap().flag, Some("sa"));
        assert_eq!(by_code("pt").unwrap().flag, Some("pt"));
        assert_eq!(by_code("zh").unwrap().flag, Some("cn"));
    }

    #[test]
    fn a_language_of_a_country_has_that_flag() {
        assert_eq!(country_of("nl"), Some("nl"));
        assert_eq!(country_of("en"), Some("gb"));
        assert_eq!(country_of("pt-BR"), Some("br"));
        assert_eq!(country_of("nl-BE"), Some("be-vlg"));
        assert_eq!(country_of("vls"), Some("be-vwv"));
        // no flag of that part: the one of the language, or none
        assert_eq!(country_of("zh-Hant"), Some("cn"));
        assert_eq!([country_of("nb"), country_of("uk"), country_of("ja")], [Some("no"), Some("ua"), Some("jp")]);
        assert_eq!(country_of("eo"), None);
        assert_eq!(country_of(""), None);
    }

    #[test]
    fn codes_are_unique() {
        for (i, a) in LANGS.iter().enumerate() {
            assert!(LANGS.iter().skip(i + 1).all(|b| b.code != a.code));
        }
    }

    #[test]
    fn search_finds_the_own_name_too() {
        let hit = search("Nederlands");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].code, "nl");
        assert_eq!(search("dutch")[0].code, "nl");
        assert_eq!(search("flemish").iter().map(|l| l.code).collect::<Vec<_>>(), ["nl-be", "vls"]);
        assert_eq!(search("francais")[0].code, "fr");
        assert_eq!(search("DEUTSCH")[0].code, "de");
        assert_eq!(search("ja")[0].code, "ja");
        assert_eq!(search("").len(), LANGS.len());
        assert!(search("klingon").is_empty());
    }

    #[test]
    fn at_most_five_ticked() {
        let mut list: Vec<String> = Vec::new();
        for c in ["en", "nl", "fr", "de", "es"] {
            list = toggle(&list, c).unwrap();
        }
        assert_eq!(list.len(), 5);
        assert_eq!(toggle(&list, "it"), Err("at most 5"));
        // taking one off always works, and makes room again
        let less = toggle(&list, "fr").unwrap();
        assert_eq!(less, vec!["en", "nl", "de", "es"]);
        assert_eq!(toggle(&less, "it").unwrap().len(), 5);
        // an unknown code changes nothing
        assert_eq!(toggle(&less, "xx").unwrap(), less);
    }

    #[test]
    fn defaults_are_english_and_the_system_language() {
        let c: Vec<&str> = chosen(&[], Some("nl")).iter().map(|l| l.code).collect();
        assert_eq!(c, vec!["en", "nl"]);
        let c: Vec<&str> = chosen(&[], Some("en")).iter().map(|l| l.code).collect();
        assert_eq!(c, vec!["en"]);
        let own = vec!["fr".to_string(), "xx".to_string(), "de".to_string()];
        let c: Vec<&str> = chosen(&own, Some("nl")).iter().map(|l| l.code).collect();
        assert_eq!(c, vec!["fr", "de"]);
    }

    #[test]
    fn flags_get_a_small_size() {
        let s = sized_svg(br#"<svg xmlns="x" viewBox="0 0 640 480"></svg>"#);
        assert!(String::from_utf8(s).unwrap().starts_with(r#"<svg width="40" height="30" xmlns"#));
    }
}
