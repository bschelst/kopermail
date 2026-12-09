// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Translate a mail with a translation service (DeepL or a LibreTranslate server), and
//! push for new mail over IMAP IDLE. The api keys are not in here, they live in the
//! keyring; here only if one was stored.

use serde::{Deserialize, Serialize};

/// the longest LibreTranslate address that is kept
pub const MAX_TRANSLATE_URL: usize = 300;

/// Who translates. Off until the user picks one: nothing goes out before that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranslateProvider {
    #[default]
    Off,
    Deepl,
    Libre,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Translate {
    pub provider: TranslateProvider,
    /// the LibreTranslate server, https (http only for this computer)
    pub libre_url: String,
    /// language code to translate into ("nl"), empty: the system language, else english
    pub target: String,
    /// a DeepL key is in the keyring (so drawing the page does not ask the keyring)
    pub deepl_key_set: bool,
    /// a LibreTranslate key is in the keyring, it is optional
    pub libre_key_set: bool,
}

/// A quick look at a LibreTranslate address, the app checks it fully with a url parser.
fn plausible_url(u: &str) -> bool {
    let lower = u.to_ascii_lowercase();
    u.len() <= MAX_TRANSLATE_URL
        && !u.chars().any(|c| c.is_control() || c.is_whitespace())
        && (lower.starts_with("https://")
            || lower.starts_with("http://localhost")
            || lower.starts_with("http://127.0.0.1"))
}

/// a 2 letter code, or 2 letters, a dash and 2 to 4 letters (pt-br, zh-hans)
pub fn valid_lang_code(c: &str) -> bool {
    let mut parts = c.split('-');
    let main = parts.next().unwrap_or_default();
    let sub = parts.next();
    parts.next().is_none()
        && main.len() == 2
        && main.chars().all(|c| c.is_ascii_lowercase())
        && sub.is_none_or(|s| {
            (2..=4).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphabetic())
        })
}

impl Translate {
    pub fn sanitized(self) -> Self {
        let libre_url = Some(self.libre_url.trim().to_owned())
            .filter(|u| plausible_url(u))
            .unwrap_or_default();
        let target = Some(self.target.trim().to_ascii_lowercase())
            .filter(|t| valid_lang_code(t))
            .unwrap_or_default();
        Self {
            libre_url,
            target,
            ..self
        }
    }

    /// Is the chosen service ready to use (key or address there)?
    pub fn ready(&self) -> bool {
        match self.provider {
            TranslateProvider::Off => false,
            TranslateProvider::Deepl => self.deepl_key_set,
            TranslateProvider::Libre => !self.libre_url.is_empty(),
        }
    }
}

/// New mail pushed by the server (IMAP IDLE) next to the timed checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Push {
    /// one extra connection per imap account that waits on the Inbox
    pub imap_idle: bool,
}

impl Default for Push {
    fn default() -> Self {
        Self { imap_idle: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_and_push_on_from_an_old_file() {
        let t: Translate = serde_json::from_str("{}").unwrap();
        assert_eq!(t.provider, TranslateProvider::Off);
        assert!(!t.ready());
        let p: Push = serde_json::from_str("{}").unwrap();
        assert!(p.imap_idle);
        let p: Push = serde_json::from_str(r#"{"imap_idle":false}"#).unwrap();
        assert!(!p.imap_idle);
    }

    #[test]
    fn bad_url_and_language_are_dropped() {
        let t = Translate {
            provider: TranslateProvider::Libre,
            libre_url: "http://translate.example.com".into(),
            target: "Dutch".into(),
            ..Translate::default()
        }
        .sanitized();
        assert_eq!(t.libre_url, "");
        assert_eq!(t.target, "");
        assert!(!t.ready());
        let t = Translate {
            libre_url: " https://lt.example.com ".into(),
            target: "NL".into(),
            ..Translate::default()
        }
        .sanitized();
        assert_eq!(t.libre_url, "https://lt.example.com");
        assert_eq!(t.target, "nl");
        let t = Translate {
            libre_url: "http://localhost:5000".into(),
            ..Translate::default()
        };
        assert_eq!(t.sanitized().libre_url, "http://localhost:5000");
    }

    #[test]
    fn language_codes() {
        assert!(valid_lang_code("nl"));
        assert!(valid_lang_code("pt-br"));
        assert!(!valid_lang_code("n"));
        assert!(!valid_lang_code("nl-"));
        assert!(!valid_lang_code("nl-be-x"));
        assert!(!valid_lang_code("NL"));
    }

    #[test]
    fn deepl_needs_its_key() {
        let mut t = Translate {
            provider: TranslateProvider::Deepl,
            ..Translate::default()
        };
        assert!(!t.ready());
        t.deepl_key_set = true;
        assert!(t.ready());
    }
}
