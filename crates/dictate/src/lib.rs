// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Speech to text on this computer. The app starts itself again as a helper
//! (`--dictate-worker`), that one has the microphone and the speech model. A crash or the
//! memory of the model is then never a problem for a half written mail.

// without the engine only the microphone part is checked (for an other system)
#![cfg_attr(not(speech), allow(dead_code, unused_imports))]

mod client;
mod cut;
#[cfg(speech)]
mod engine;
mod mic;
#[cfg(any(windows, target_os = "macos", test))]
mod resample;
pub mod models;
#[cfg(speech)]
mod voice;
mod worker;

pub use client::Dictation;
pub use worker::run as run_worker;

use serde::{Deserialize, Serialize};

/// What everything here works with: mono, this many samples a second.
pub(crate) const RATE: usize = 16_000;

/// False on a system the speech engine does not build for, then Dictate is not shown.
pub const AVAILABLE: bool = cfg!(speech);

/// The argument that makes the app the helper.
pub const WORKER_ARG: &str = "--dictate-worker";

/// What the helper tells, one json line each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Event {
    /// the model is loaded and the microphone is open
    Listening,
    /// how loud it is now, 0 to 1
    Level { value: f32 },
    /// only zeros come from the microphone (muted, or not allowed), and later off again
    Silence { on: bool },
    /// a sentence is being worked out
    Busy,
    Text { text: String },
    /// one sentence could not be read, the rest goes on
    Skipped,
    Failed { message: String },
    /// everything that was said is written down, the helper is gone
    Ended,
}

/// What the app asks, one json line each. A closed pipe means stop too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "lowercase")]
pub enum Ask {
    Pause,
    Resume,
    Language { code: String },
    Stop,
}

/// The languages to choose from: the code of the model and the name on the screen.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("nl", "Nederlands"),
    ("en", "English"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("it", "Italiano"),
    ("pt", "Português"),
    ("pl", "Polski"),
    ("da", "Dansk"),
    ("sv", "Svenska"),
    ("no", "Norsk"),
    ("fi", "Suomi"),
    ("cs", "Čeština"),
    ("tr", "Türkçe"),
    ("ro", "Română"),
    ("hu", "Magyar"),
    ("el", "Ελληνικά"),
    ("uk", "Українська"),
    ("ru", "Русский"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh", "中文"),
];

/// The code when we know it ("nl_BE" and "nl-BE" are nl), else None.
pub fn language(code: &str) -> Option<&'static (&'static str, &'static str)> {
    let short = code.split(['_', '-', '.']).next()?.to_ascii_lowercase();
    LANGUAGES.iter().find(|(c, _)| *c == short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_gives_its_language() {
        assert_eq!(language("nl_BE.UTF-8").unwrap().0, "nl");
        assert_eq!(language("EN-us").unwrap().0, "en");
        assert!(language("xx").is_none());
        assert!(language("").is_none());
    }

    #[test]
    fn events_go_over_the_pipe_and_back() {
        for ev in [Event::Listening, Event::Silence { on: true }, Event::Level { value: 0.5 }, Event::Text { text: "één\nregel".into() }] {
            let line = serde_json::to_string(&ev).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Event>(&line).unwrap(), ev);
        }
    }
}
