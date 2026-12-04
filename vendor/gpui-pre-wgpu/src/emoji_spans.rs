//! Emoji go to the colour emoji family, also when the text font has a grey outline
//! of them. Only the emoji graphemes get that family, the rest of the run keeps the
//! normal font and the system fallback, so nothing that fallback finds turns into a box.

use std::ops::Range;

use smallvec::SmallVec;
use unicode_segmentation::UnicodeSegmentation;

const VS_EMOJI: char = '\u{FE0F}';
const VS_TEXT: char = '\u{FE0E}';

/// BMP codepoints that are drawn as emoji by default, also without U+FE0F
/// (Emoji_Presentation=Yes in the unicode emoji data)
const BMP_EMOJI_PRESENTATION: &[(u32, u32)] = &[
    (0x231A, 0x231B),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
];

/// does this grapheme want the colour emoji look. a symbol like ✓ or ★ without
/// U+FE0F stays text, so ui glyphs in labels keep their font
pub(crate) fn wants_emoji_font(grapheme: &str) -> bool {
    let mut chars = grapheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if grapheme.contains(VS_TEXT) {
        return false;
    }
    if grapheme.contains(VS_EMOJI) {
        return true;
    }
    let cp = first as u32;
    if (0x1F000..=0x1FAFF).contains(&cp) {
        return true;
    }
    BMP_EMOJI_PRESENTATION
        .iter()
        .any(|&(lo, hi)| (lo..=hi).contains(&cp))
}

/// quick test so plain text skips the grapheme walk
fn may_hold_emoji(s: &str) -> bool {
    s.chars().any(|c| c as u32 >= 0x2300)
}

/// cuts `range` of `text` in parts, `true` for the parts that go to the emoji
/// family. `covers` tells if the emoji font has the first char of a grapheme
pub(crate) fn split_emoji(
    text: &str,
    range: Range<usize>,
    covers: &impl Fn(char) -> bool,
) -> SmallVec<[(Range<usize>, bool); 4]> {
    let mut out: SmallVec<[(Range<usize>, bool); 4]> = SmallVec::new();
    let Some(part) = text.get(range.clone()) else {
        return out;
    };
    if part.is_empty() {
        return out;
    }
    if !may_hold_emoji(part) {
        out.push((range, false));
        return out;
    }
    for (ix, g) in part.grapheme_indices(true) {
        let start = range.start + ix;
        let end = start + g.len();
        let emoji = wants_emoji_font(g) && g.chars().next().is_some_and(covers);
        match out.last_mut() {
            Some((r, e)) if *e == emoji && r.end == start => r.end = end,
            _ => out.push((start..end, emoji)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_counts_as_emoji() {
        assert!(wants_emoji_font("😀"));
        assert!(wants_emoji_font("❤️"));
        assert!(wants_emoji_font("👋🏽"));
        assert!(wants_emoji_font("⭐"));
        assert!(wants_emoji_font("1️⃣"));
        // text look stays text
        assert!(!wants_emoji_font("❤"));
        assert!(!wants_emoji_font("✓"));
        assert!(!wants_emoji_font("★"));
        assert!(!wants_emoji_font("❤\u{FE0E}"));
        assert!(!wants_emoji_font("a"));
        assert!(!wants_emoji_font(""));
    }

    #[test]
    fn split_keeps_text_and_cuts_emoji_out() {
        let all = |_c: char| true;
        let t = "Hi 😀 there ❤️!";
        let parts = split_emoji(t, 0..t.len(), &all);
        let got: Vec<(&str, bool)> = parts.iter().map(|(r, e)| (&t[r.clone()], *e)).collect();
        assert_eq!(
            got,
            vec![("Hi ", false), ("😀", true), (" there ", false), ("❤️", true), ("!", false)]
        );
    }

    #[test]
    fn split_plain_text_is_one_part() {
        let t = "plain text";
        let parts = split_emoji(t, 2..t.len(), &|_| true);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0], (2..t.len(), false));
    }

    #[test]
    fn split_skips_emoji_the_font_lacks() {
        let none = |_c: char| false;
        let t = "a😀b";
        let parts = split_emoji(t, 0..t.len(), &none);
        assert_eq!(parts.len(), 1);
        assert!(!parts[0].1);
    }

    #[test]
    fn split_bad_range_is_empty() {
        let t = "😀";
        assert!(split_emoji(t, 1..3, &|_| true).is_empty());
    }
}
