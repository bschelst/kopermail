// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Emoji style and skin tone: which emoji font the whole app uses (picker, compose,
//! reader), and the tone put on hands and people from the picker.

use lang::tr;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{Context, Div, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div};
use settings::{EmojiLook, EmojiStyle, MAX_TONE};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// the tone of the settings, read by the picker (0 is the default yellow)
static TONE: AtomicU8 = AtomicU8::new(0);

/// the style the app started with: the font is only chosen then
static STARTED: std::sync::OnceLock<EmojiStyle> = std::sync::OnceLock::new();

pub(crate) fn set_tone(t: u8) {
    TONE.store(t.min(MAX_TONE), Ordering::Relaxed);
}

pub(crate) fn tone() -> u8 {
    TONE.load(Ordering::Relaxed)
}

fn skin(t: u8) -> emojis::SkinTone {
    match t {
        1 => emojis::SkinTone::Light,
        2 => emojis::SkinTone::MediumLight,
        3 => emojis::SkinTone::Medium,
        4 => emojis::SkinTone::MediumDark,
        5 => emojis::SkinTone::Dark,
        _ => emojis::SkinTone::Default,
    }
}

/// The emoji with skin tone `t` when it has tones (hands, people), else as it is. A
/// toned one gets the new tone, tone 0 gives the default yellow back.
pub(crate) fn toned(e: &'static str, t: u8) -> &'static str {
    emojis::get(e)
        .and_then(|x| x.with_skin_tone(skin(t)))
        .map_or(e, |x| x.as_str())
}

/// The family for a style out of the installed ones, and whether the style had to
/// fall back to the other one (its own font is not there).
pub(crate) fn pick_font(style: EmojiStyle, installed: &[String]) -> (Option<&'static str>, bool) {
    let has = |f: &str| installed.iter().any(|i| i.eq_ignore_ascii_case(f));
    if let Some(f) = style.fonts().iter().find(|f| has(f)) {
        return (Some(f), false);
    }
    let other = match style {
        EmojiStyle::Colour => EmojiStyle::Mono,
        EmojiStyle::Mono => EmojiStyle::Colour,
    };
    (other.fonts().iter().find(|f| has(f)).copied(), true)
}

/// The installed families, asked once: the system takes a while to list them.
pub(crate) fn font_names(cx: &gpui::App) -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| cx.text_system().all_font_names())
}

/// At start: the font for emoji everywhere, before any text is laid out.
pub(crate) fn apply_at_start(look: EmojiLook, cx: &gpui::App) {
    let _ = STARTED.set(look.style);
    let names = font_names(cx);
    let (font, fell_back) = pick_font(look.style, names);
    // black and white without its font: no colour font forced on every emoji, the
    // text fonts draw what they have in black and white, like before 0.3.243
    let font = if look.style == EmojiStyle::Mono && fell_back { None } else { font };
    gpui::set_preferred_emoji_font(font.map(str::to_owned));
    set_tone(look.tone());
}

/// the five tones and the default, as the picker shows them
const TONE_SAMPLE: &str = "👋";

impl Shell {
    /// "Emoji" and "Skin tone" on the Appearance page.
    pub(crate) fn emoji_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let look = self.settings.appearance.emoji;
        let names = font_names(cx);
        let mut styles = div().flex().items_center().gap_1();
        for (i, st) in EmojiStyle::ALL.iter().copied().enumerate() {
            styles = styles.child(ui::segment(("emoji-style", i), st.label(), p, look.style == st).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.update_settings(|s| s.appearance.emoji.style = st, cx);
                }),
            ));
        }
        let (font, fell_back) = pick_font(look.style, names);
        // the missing black and white font can be put in from here
        if look.style == EmojiStyle::Mono
            && fell_back
            && crate::emoji_font_get::can_install()
            && !crate::emoji_font_get::done()
        {
            let busy = crate::emoji_font_get::busy();
            // the same box look as the Colour / Black & white segments next to it
            let label = if busy { tr!("Installing...") } else { tr!("Install Noto Emoji (2 MB)") };
            let mut get = ui::segment("emoji-font-get", label, p, false);
            if !busy {
                get = get.on_click(cx.listener(|this, _, _, cx| this.install_emoji_font(cx)));
            }
            styles = styles.child(get);
        }
        let note = match (font, fell_back) {
            (Some(f), false) => tr!("Drawn with {f}. A change shows after a restart of Kopermail.", f = f),
            _ if crate::emoji_font_get::done() => {
                tr!("Noto Emoji is installed. Restart Kopermail to use it.").to_owned()
            }
            (Some(_), true) if look.style == EmojiStyle::Mono => tr!(
                "The black and white font is not installed ({font}): emoji the text font has are black and white, the others in colour.",
                font = look.style.fonts()[0]
            ),
            (Some(f), true) => tr!(
                "The font for this style is not installed ({font}), {other} is used instead.",
                font = look.style.fonts()[0],
                other = f
            ),
            (None, _) => tr!("No emoji font is installed, the system picks one per emoji.").to_owned(),
        };
        // the hands in the mail text family: its fallback finds the colour emoji font.
        // The ui font drew boxes, and naming the emoji font itself does too
        let mut out = div()
            .flex()
            .flex_col()
            .child(ui::row(tr!("Emoji"), Some(&note), styles, p));
        // said loud: the grey line above was missed, and the hands looked broken
        if STARTED.get().is_some_and(|s| *s != look.style) {
            out = out.child(
                div().pt_2().text_sm().text_color(p.warning).child(match look.style {
                    EmojiStyle::Colour => tr!("Restart Kopermail to see the emoji in color."),
                    EmojiStyle::Mono => tr!("Restart Kopermail to see the emoji in black & white."),
                }),
            );
        }
        // skin tone only applies to colour emoji; in black & white it does nothing
        if look.style == EmojiStyle::Colour {
            let mut tones = div().flex().flex_wrap().gap_1();
            if let Some(f) = crate::compose::emoji_part::known_text_family() {
                tones = tones.font_family(f);
            }
            for t in 0..=MAX_TONE {
                tones = tones.child(
                    ui::segment(("emoji-tone", t as usize), toned(TONE_SAMPLE, t), p, look.tone() == t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            set_tone(t);
                            this.update_settings(|s| s.appearance.emoji.tone = t, cx);
                        })),
                );
            }
            out = out.child(ui::row(
                tr!("Skin tone"),
                Some(tr!("For hands and people put in from the emoji picker")),
                tones,
                p,
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_and_people_take_the_tone_others_stay() {
        assert_eq!(toned("👋", 0), "👋");
        assert_eq!(toned("👋", 1), "👋\u{1F3FB}");
        assert_eq!(toned("👋", 5), "👋\u{1F3FF}");
        // no tone for a cat or a heart
        assert_eq!(toned("🐱", 3), "🐱");
        assert_eq!(toned("❤️", 3), "❤️");
        // a toned one gets the new tone, 0 brings back the yellow one
        assert_eq!(toned("👋\u{1F3FB}", 4), "👋\u{1F3FE}");
        assert_eq!(toned("👋\u{1F3FB}", 0), "👋");
        // out of range is the default
        assert_eq!(toned("👍", 9), "👍");
    }

    #[test]
    fn the_style_font_or_the_other_one_with_a_note() {
        let linux = vec!["DejaVu Sans".to_string(), "Noto Color Emoji".to_string()];
        assert_eq!(pick_font(EmojiStyle::Colour, &linux), (Some("Noto Color Emoji"), false));
        assert_eq!(pick_font(EmojiStyle::Mono, &linux), (Some("Noto Color Emoji"), true));
        let windows = vec!["Segoe UI Emoji".to_string(), "Segoe UI Symbol".to_string()];
        assert_eq!(pick_font(EmojiStyle::Mono, &windows), (Some("Segoe UI Symbol"), false));
        assert_eq!(pick_font(EmojiStyle::Colour, &[]), (None, true));
    }
}
