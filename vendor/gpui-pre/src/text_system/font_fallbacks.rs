use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The fallback fonts that can be configured for a given font.
/// Fallback fonts family names are stored here.
#[derive(Default, Clone, Eq, PartialEq, Hash, Debug, Deserialize, Serialize, JsonSchema)]
pub struct FontFallbacks(pub Arc<Vec<String>>);

impl FontFallbacks {
    /// Get the fallback fonts family names
    pub fn fallback_list(&self) -> &[String] {
        self.0.as_slice()
    }

    /// Create a font fallback from a list of strings
    pub fn from_fonts(fonts: Vec<String>) -> Self {
        FontFallbacks(Arc::new(fonts))
    }
}

/// The file where the list of the system fonts is kept between two starts.
static FONT_INDEX_FILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Set the file for the list of the system fonts. Only counts before the platform is made,
/// without it every start reads all fonts.
pub fn set_font_index_file(path: std::path::PathBuf) {
    let _ = FONT_INDEX_FILE.set(path);
}

/// The file set with `set_font_index_file`.
pub fn font_index_file() -> Option<&'static std::path::Path> {
    FONT_INDEX_FILE.get().map(std::path::PathBuf::as_path)
}

/// The emoji family the app wants for emoji, or None for what the system picks. Set
/// once at start, before text is laid out: fonts loaded later get it as their last
/// fallback, and emoji go to it before the primary font.
static PREFERRED_EMOJI_FONT: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Set the emoji family (see `PREFERRED_EMOJI_FONT`).
pub fn set_preferred_emoji_font(family: Option<String>) {
    if let std::result::Result::Ok(mut f) = PREFERRED_EMOJI_FONT.write() {
        *f = family.filter(|f| !f.trim().is_empty());
    }
}

/// The emoji family set with `set_preferred_emoji_font`.
pub fn preferred_emoji_font() -> Option<String> {
    PREFERRED_EMOJI_FONT.read().ok().and_then(|f| f.clone())
}

/// A codepoint that is drawn as an emoji: the pictographs (with the regional flags
/// and the skin tones), the symbols and dingbats blocks.
pub fn is_emoji_char(ch: char) -> bool {
    matches!(ch as u32,
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF)
}
