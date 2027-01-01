// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Every hunspell dictionary of the libreoffice dictionaries repository, at one pinned
//! commit: what "Add a dictionary..." offers. The code is also the file name in the own
//! folder, so the old codes (en_US, nl_NL, de_DE ...) must never change.

use lang::tk;
/// One commit of github.com/LibreOffice/dictionaries, so the files never change under
/// us. A newer one: take the sha of master and check the paths below again.
pub(crate) const COMMIT: &str = "79195b017e6d70151337856c59e7d13d311d6630";
pub(crate) const BASE: &str = "https://raw.githubusercontent.com/LibreOffice/dictionaries";

/// A language that can be downloaded: code (also the file name here), its name, the
/// country of its flag, and where its .aff/.dic are in the repository.
pub struct Offer {
    pub code: &'static str,
    pub name: &'static str,
    /// flag-icons name of the country, None: a language without one country
    pub flag: Option<&'static str>,
    folder: &'static str,
    stem: &'static str,
}

const fn o(
    code: &'static str,
    name: &'static str,
    flag: &'static str,
    folder: &'static str,
    stem: &'static str,
) -> Offer {
    Offer {
        code,
        name,
        flag: Some(flag),
        folder,
        stem,
    }
}

/// no flag: esperanto, arabic, catalan and such
const fn x(code: &'static str, name: &'static str, folder: &'static str, stem: &'static str) -> Offer {
    Offer {
        code,
        name,
        flag: None,
        folder,
        stem,
    }
}

/// Checked against the repository at `COMMIT` (every .aff/.dic pair there).
pub const OFFERS: &[Offer] = &[
    // the first twelve were there before, their codes stay like this
    o("en_US", tk!("English (US)"), "us", "en", "en_US"),
    o("en_GB", tk!("English (UK)"), "gb", "en", "en_GB"),
    o("nl_NL", tk!("Dutch"), "nl", "nl_NL", "nl_NL"),
    o("de_DE", tk!("German"), "de", "de", "de_DE_frami"),
    o("fr_FR", tk!("French"), "fr", "fr_FR/dictionaries", "fr"),
    o("es_ES", tk!("Spanish"), "es", "es", "es_ES"),
    o("it_IT", tk!("Italian"), "it", "it_IT", "it_IT"),
    o("pt_PT", tk!("Portuguese"), "pt", "pt_PT", "pt_PT"),
    o("pt_BR", tk!("Portuguese (Brazil)"), "br", "pt_BR", "pt_BR"),
    o("pl_PL", tk!("Polish"), "pl", "pl_PL", "pl_PL"),
    o("sv_SE", tk!("Swedish"), "se", "sv_SE/dictionaries", "sv_SE"),
    o("da_DK", tk!("Danish"), "dk", "da_DK", "da_DK"),
    o("af_ZA", tk!("Afrikaans"), "za", "af_ZA", "af_ZA"),
    o("an_ES", tk!("Aragonese"), "es", "an_ES", "an_ES"),
    x("ar", tk!("Arabic"), "ar", "ar"),
    o("as_IN", tk!("Assamese"), "in", "as_IN", "as_IN"),
    o("be_BY", tk!("Belarusian"), "by", "be_BY", "be-official"),
    o("bg_BG", tk!("Bulgarian"), "bg", "bg_BG", "bg_BG"),
    o("bn_BD", tk!("Bengali"), "bd", "bn_BD", "bn_BD"),
    x("bo", tk!("Tibetan"), "bo", "bo"),
    o("br_FR", tk!("Breton"), "fr", "br_FR", "br_FR"),
    o("bs_BA", tk!("Bosnian"), "ba", "bs_BA", "bs_BA"),
    x("ca", tk!("Catalan"), "ca/dictionaries", "ca"),
    x("ca_valencia", tk!("Catalan (Valencian)"), "ca/dictionaries", "ca-valencia"),
    o("ckb", tk!("Kurdish (Central)"), "iq", "ckb/dictionaries", "ckb"),
    o("cs_CZ", tk!("Czech"), "cz", "cs_CZ", "cs_CZ"),
    o("de_AT", tk!("German (Austria)"), "at", "de", "de_AT_frami"),
    o("de_CH", tk!("German (Switzerland)"), "ch", "de", "de_CH_frami"),
    o("el_GR", tk!("Greek"), "gr", "el_GR", "el_GR"),
    o("en_AU", tk!("English (Australia)"), "au", "en", "en_AU"),
    o("en_CA", tk!("English (Canada)"), "ca", "en", "en_CA"),
    o("en_ZA", tk!("English (South Africa)"), "za", "en", "en_ZA"),
    x("eo", tk!("Esperanto"), "eo", "eo"),
    o("es_AR", tk!("Spanish (Argentina)"), "ar", "es", "es_AR"),
    o("es_BO", tk!("Spanish (Bolivia)"), "bo", "es", "es_BO"),
    o("es_CL", tk!("Spanish (Chile)"), "cl", "es", "es_CL"),
    o("es_CO", tk!("Spanish (Colombia)"), "co", "es", "es_CO"),
    o("es_CR", tk!("Spanish (Costa Rica)"), "cr", "es", "es_CR"),
    o("es_CU", tk!("Spanish (Cuba)"), "cu", "es", "es_CU"),
    o("es_DO", tk!("Spanish (Dominican Republic)"), "do", "es", "es_DO"),
    o("es_EC", tk!("Spanish (Ecuador)"), "ec", "es", "es_EC"),
    o("es_GQ", tk!("Spanish (Equatorial Guinea)"), "gq", "es", "es_GQ"),
    o("es_GT", tk!("Spanish (Guatemala)"), "gt", "es", "es_GT"),
    o("es_HN", tk!("Spanish (Honduras)"), "hn", "es", "es_HN"),
    o("es_MX", tk!("Spanish (Mexico)"), "mx", "es", "es_MX"),
    o("es_NI", tk!("Spanish (Nicaragua)"), "ni", "es", "es_NI"),
    o("es_PA", tk!("Spanish (Panama)"), "pa", "es", "es_PA"),
    o("es_PE", tk!("Spanish (Peru)"), "pe", "es", "es_PE"),
    o("es_PH", tk!("Spanish (Philippines)"), "ph", "es", "es_PH"),
    o("es_PR", tk!("Spanish (Puerto Rico)"), "pr", "es", "es_PR"),
    o("es_PY", tk!("Spanish (Paraguay)"), "py", "es", "es_PY"),
    o("es_SV", tk!("Spanish (El Salvador)"), "sv", "es", "es_SV"),
    o("es_US", tk!("Spanish (US)"), "us", "es", "es_US"),
    o("es_UY", tk!("Spanish (Uruguay)"), "uy", "es", "es_UY"),
    o("es_VE", tk!("Spanish (Venezuela)"), "ve", "es", "es_VE"),
    o("et_EE", tk!("Estonian"), "ee", "et_EE", "et_EE"),
    o("fa_IR", tk!("Persian"), "ir", "fa_IR", "fa-IR"),
    o("gd_GB", tk!("Scottish Gaelic"), "gb-sct", "gd_GB", "gd_GB"),
    o("gl_ES", tk!("Galician"), "es", "gl", "gl_ES"),
    o("gu_IN", tk!("Gujarati"), "in", "gu_IN", "gu_IN"),
    o("gug", tk!("Guarani"), "py", "gug", "gug"),
    o("he_IL", tk!("Hebrew"), "il", "he_IL", "he_IL"),
    o("hi_IN", tk!("Hindi"), "in", "hi_IN", "hi_IN"),
    o("hr_HR", tk!("Croatian"), "hr", "hr_HR", "hr_HR"),
    o("hu_HU", tk!("Hungarian"), "hu", "hu_HU", "hu_HU"),
    o("id_ID", tk!("Indonesian"), "id", "id", "id_ID"),
    o("is_IS", tk!("Icelandic"), "is", "is", "is"),
    x("kmr_Latn", tk!("Kurdish (Kurmanji)"), "kmr_Latn", "kmr_Latn"),
    o("kn_IN", tk!("Kannada"), "in", "kn_IN", "kn_IN"),
    o("ko_KR", tk!("Korean"), "kr", "ko_KR", "ko_KR"),
    o("lij_IT", tk!("Ligurian"), "it", "lij_IT", "lij_IT"),
    o("lo_LA", tk!("Lao"), "la", "lo_LA", "lo_LA"),
    o("lt_LT", tk!("Lithuanian"), "lt", "lt_LT", "lt"),
    o("lv_LV", tk!("Latvian"), "lv", "lv_LV", "lv_LV"),
    o("mn_MN", tk!("Mongolian"), "mn", "mn_MN", "mn_MN"),
    o("mr_IN", tk!("Marathi"), "in", "mr_IN", "mr_IN"),
    o("ne_NP", tk!("Nepali"), "np", "ne_NP", "ne_NP"),
    o("nb_NO", tk!("Norwegian Bokmål"), "no", "no", "nb_NO"),
    o("nn_NO", tk!("Norwegian Nynorsk"), "no", "no", "nn_NO"),
    o("oc_FR", tk!("Occitan"), "fr", "oc_FR", "oc_FR"),
    o("or_IN", tk!("Odia"), "in", "or_IN", "or_IN"),
    o("pa_IN", tk!("Punjabi"), "in", "pa_IN", "pa_IN"),
    o("ro_RO", tk!("Romanian"), "ro", "ro", "ro_RO"),
    o("ru_RU", tk!("Russian"), "ru", "ru_RU", "ru_RU"),
    o("sa_IN", tk!("Sanskrit"), "in", "sa_IN", "sa_IN"),
    o("si_LK", tk!("Sinhala"), "lk", "si_LK", "si_LK"),
    o("sk_SK", tk!("Slovak"), "sk", "sk_SK", "sk_SK"),
    o("sl_SI", tk!("Slovenian"), "si", "sl_SI", "sl_SI"),
    o("sq_AL", tk!("Albanian"), "al", "sq_AL", "sq_AL"),
    o("sr_RS", tk!("Serbian (Cyrillic)"), "rs", "sr", "sr"),
    o("sr_Latn_RS", tk!("Serbian (Latin)"), "rs", "sr", "sr-Latn"),
    o("sv_FI", tk!("Swedish (Finland)"), "fi", "sv_SE/dictionaries", "sv_FI"),
    o("sw_TZ", tk!("Swahili"), "tz", "sw_TZ", "sw_TZ"),
    o("ta_IN", tk!("Tamil"), "in", "ta_IN", "ta_IN"),
    o("te_IN", tk!("Telugu"), "in", "te_IN", "te_IN"),
    o("th_TH", tk!("Thai"), "th", "th_TH", "th_TH"),
    o("tr_TR", tk!("Turkish"), "tr", "tr_TR", "tr_TR"),
    o("uk_UA", tk!("Ukrainian"), "ua", "uk_UA", "uk_UA"),
    o("vi_VN", tk!("Vietnamese"), "vn", "vi", "vi_VN"),
];

impl Offer {
    pub(crate) fn shown(&self) -> &'static str {
        lang::text(self.name)
    }

    pub(crate) fn url(&self, ext: &str) -> String {
        format!("{BASE}/{COMMIT}/{}/{}.{ext}", self.folder, self.stem)
    }
}

pub fn offer_for(code: &str) -> Option<&'static Offer> {
    OFFERS.iter().find(|o| o.code == code)
}

/// The name to show for a dictionary code, the code itself for one we do not know.
pub fn name_of(code: &str) -> String {
    offer_for(code).map_or_else(|| code.to_owned(), |o| o.shown().to_owned())
}

/// Lowercase without accents, so "bokmal" finds Bokmål.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'å' | 'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            other => other,
        })
        .collect()
}

/// The offers that match a search on name or code, the order of the list. Empty: all.
pub fn search<'a>(list: &[&'a Offer], query: &str) -> Vec<&'a Offer> {
    let q = fold(query.trim());
    list.iter()
        .copied()
        .filter(|o| q.is_empty() || fold(o.name).contains(&q) || fold(o.shown()).contains(&q) || fold(o.code).contains(&q))
        .collect()
}

/// By name, for the picker.
pub fn sorted() -> Vec<&'static Offer> {
    let mut all: Vec<&Offer> = OFFERS.iter().collect();
    all.sort_by_key(|o| fold(o.shown()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_pinned_and_https() {
        let de = offer_for("de_DE").unwrap();
        assert_eq!(de.url("dic"), format!("{BASE}/{COMMIT}/de/de_DE_frami.dic"));
        for o in OFFERS {
            for ext in ["aff", "dic"] {
                let u = o.url(ext);
                assert!(u.starts_with(&format!("https://raw.githubusercontent.com/LibreOffice/dictionaries/{COMMIT}/")));
                assert!(!u.contains(".."), "{u}");
            }
        }
    }

    #[test]
    fn codes_are_unique_and_safe_file_names() {
        let mut seen = std::collections::HashSet::new();
        for o in OFFERS {
            assert!(seen.insert(o.code), "double {}", o.code);
            assert!(!o.code.is_empty() && o.code.len() <= 16);
            assert!(o.code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            assert!(!o.name.is_empty());
        }
        // the whole repository, not a handful
        assert!(OFFERS.len() >= 99);
    }

    #[test]
    fn old_codes_stay_the_same() {
        for c in [
            "en_US", "en_GB", "nl_NL", "de_DE", "fr_FR", "es_ES", "it_IT", "pt_PT", "pt_BR",
            "pl_PL", "sv_SE", "da_DK",
        ] {
            assert!(offer_for(c).is_some(), "{c} is gone");
        }
        assert_eq!(offer_for("fr_FR").unwrap().url("aff"), format!("{BASE}/{COMMIT}/fr_FR/dictionaries/fr.aff"));
    }

    #[test]
    fn every_flag_file_is_there() {
        for o in OFFERS {
            if let Some(c) = o.flag {
                assert!(crate::langs::has_flag(c), "no flag {c} for {}", o.code);
            }
        }
    }

    #[test]
    fn search_finds_by_name_and_code() {
        let all = sorted();
        assert_eq!(search(&all, "").len(), OFFERS.len());
        let mx = search(&all, "mexico");
        assert_eq!(mx.len(), 1);
        assert_eq!(mx[0].code, "es_MX");
        assert_eq!(search(&all, "bokmal")[0].code, "nb_NO");
        assert!(search(&all, "nl_nl").iter().any(|o| o.code == "nl_NL"));
        assert!(search(&all, "klingon").is_empty());
    }
}
