// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How emoji look: colour or black and white, and the skin tone for the ones that
//! have one (hands, people).

use lang::tr;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmojiStyle {
    #[default]
    Colour,
    /// black and white outlines
    Mono,
}

impl EmojiStyle {
    pub const ALL: [EmojiStyle; 2] = [Self::Colour, Self::Mono];

    pub fn label(self) -> &'static str {
        match self {
            Self::Colour => tr!("Color"),
            Self::Mono => tr!("Black & white"),
        }
    }

    /// The families to try, the first one installed wins.
    pub fn fonts(self) -> &'static [&'static str] {
        match self {
            Self::Colour => &["Noto Color Emoji", "Segoe UI Emoji", "Apple Color Emoji", "Twemoji"],
            Self::Mono => &["Noto Emoji", "Segoe UI Symbol", "OpenMoji Black", "Symbola"],
        }
    }
}

/// the most a skin tone can be: 0 the default yellow, 1 to 5 the five tones
pub const MAX_TONE: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EmojiLook {
    pub style: EmojiStyle,
    /// 0 default, 1 light to 5 dark (U+1F3FB to U+1F3FF)
    pub tone: u8,
}

impl EmojiLook {
    /// The tone kept in range, a bad value from a hand edited file is the default.
    pub fn tone(self) -> u8 {
        if self.tone > MAX_TONE { 0 } else { self.tone }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_tone_is_the_default_and_old_files_read() {
        assert_eq!(EmojiLook { style: EmojiStyle::Colour, tone: 9 }.tone(), 0);
        assert_eq!(EmojiLook { style: EmojiStyle::Mono, tone: 3 }.tone(), 3);
        let l: EmojiLook = serde_json::from_str("{}").unwrap();
        assert_eq!(l, EmojiLook::default());
        let l: EmojiLook = serde_json::from_str(r#"{"style":"mono","tone":2}"#).unwrap();
        assert_eq!((l.style, l.tone), (EmojiStyle::Mono, 2));
    }
}
