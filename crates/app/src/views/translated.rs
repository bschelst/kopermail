// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The translation of a mail in the reader: a line who translated it and into what,
//! "Show original", then the text (select and copy works like the plain view).

use lang::tr;
use gpui::{AnyElement, Context, ParentElement, Styled, div, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;
use crate::translate_view::Mt;

/// "Dutch" for nl, else the code itself
fn lang_name(code: &str) -> String {
    let main = code.split('-').next().unwrap_or(code).to_ascii_lowercase();
    crate::langs::by_code(&main).map_or_else(|| code.to_owned(), |l| l.shown().to_owned())
}

/// The line above a translation. The mail was already in the language asked: say so,
/// "from English into English" helped nobody.
pub(crate) fn mt_title(from: Option<&str>, into: &str, by: &str) -> String {
    let main = |c: &str| c.split('-').next().unwrap_or(c).to_ascii_lowercase();
    match from {
        Some(f) if main(f) == main(into) => tr!(
            "This mail is already in {language}. Choose an other language under Settings > Translate",
            language = lang_name(into)
        ),
        Some(f) => tr!(
            "Translated from {from} into {into} by {by}",
            from = lang_name(f),
            into = lang_name(into),
            by = by
        ),
        None => tr!("Translated into {into} by {by}", into = lang_name(into), by = by),
    }
}

impl Shell {
    /// The translation for the reader, with true when it takes the place of the mail
    /// (false: still busy, the mail stays under it).
    pub(super) fn translated_block(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, bool)> {
        let line = |text: String| {
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .px_3()
                .py_1()
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .text_sm()
                .child(div().text_color(p.muted).child(IconName::Languages))
                .child(
                    div()
                        .flex_1()
                        .min_w(crate::theme::spx(160.))
                        .text_color(p.muted)
                        .child(text),
                )
        };
        match self.mt_current()? {
            Mt::Idle => None,
            Mt::Busy { by } => Some((
                line(tr!("Translating with {by}...", by = by)).into_any_element(),
                false,
            )),
            Mt::Done {
                text,
                cut,
                from,
                into,
                by,
            } => {
                let what = mt_title(from.as_deref(), into, by);
                let head = line(what).child(
                    Button::new("mt-original")
                        .label(tr!("Show original"))
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| this.mt_show_original(cx))),
                );
                let body = v_flex()
                    .gap_2()
                    .child(head)
                    .child(
                        div()
                            .line_height(gpui::relative(1.55))
                            .child(super::plain_select::plain_view("mt-body", text)),
                    )
                    .when(*cut, |c| {
                        c.child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(tr!("Translated the first part, the mail is longer.")),
                        )
                    });
                Some((body.into_any_element(), true))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mail_already_in_that_language_says_so() {
        let same = mt_title(Some("EN"), "en-GB", "DeepL");
        assert!(same.starts_with("This mail is already in"), "{same}");
        let other = mt_title(Some("NL"), "en", "DeepL");
        assert!(other.starts_with("Translated from") && other.ends_with("by DeepL"), "{other}");
        assert!(mt_title(None, "en", "DeepL").starts_with("Translated into"));
    }

    #[test]
    fn language_names() {
        assert_eq!(lang_name("unknown-xx"), "unknown-xx");
        assert_eq!(lang_name("zz"), "zz");
    }
}
