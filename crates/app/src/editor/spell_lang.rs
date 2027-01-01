// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The spelling language of one text: "All languages" (every loaded dictionary, like
//! before) or one of them. The right click menu of a wrong word can change it too.

use lang::tr;
use gpui::{Context, ParentElement as _, Styled as _, Window, px};
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

use super::RichEditor;

/// The user picked a language in the menu of the text (None: all languages).
pub struct SpellLangPicked(pub Option<String>);

impl gpui::EventEmitter<SpellLangPicked> for RichEditor {}

impl RichEditor {
    /// Check this text in `lang` only, None for all. A strange code is ignored.
    pub(crate) fn set_spell_lang(&mut self, lang: Option<String>, cx: &mut Context<Self>) {
        let lang = lang.filter(|l| {
            !l.is_empty()
                && l.len() <= 32
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        });
        if self.spell_lang != lang {
            self.spell_lang = lang;
            cx.notify();
        }
    }
}

/// "All languages" or the name of the language, for the chip and the menu.
pub(crate) fn label(lang: Option<&str>) -> String {
    lang.map_or_else(|| tr!("All languages").to_owned(), crate::spell_offers::name_of)
}

/// The flag of a dictionary code, when it has one.
pub(crate) fn flag_of(lang: Option<&str>) -> Option<&'static str> {
    lang.and_then(crate::spell_offers::offer_for)
        .and_then(|o| o.flag)
}

/// One row of the language menu: flag and name.
pub(crate) fn lang_item(lang: Option<String>, on: bool) -> PopupMenuItem {
    let name = label(lang.as_deref());
    let flag = flag_of(lang.as_deref());
    PopupMenuItem::element(move |_, _| {
        h_flex()
            .gap_2()
            .items_center()
            .child(crate::langs::country_flag_el(flag))
            .child(name.clone())
    })
    .checked(on)
}

/// "Language: Dutch" with a list of the loaded languages behind it.
pub(super) fn language_submenu(
    menu: PopupMenu,
    this: &gpui::WeakEntity<RichEditor>,
    lang: Option<&str>,
    spell: &crate::spell::Spell,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let langs = spell.languages();
    let now = lang.map(str::to_owned);
    let this = this.clone();
    menu.submenu(
        tr!("Language: {label}", label = label(lang)),
        window,
        cx,
        move |m, _, _| {
            // a long list scrolls, someone can have many dictionaries
            let mut m = m.max_h(px(320.)).scrollable(true);
            for l in std::iter::once(None).chain(langs.iter().cloned().map(Some)) {
                let e = this.clone();
                let pick = l.clone();
                m = m.item(lang_item(l.clone(), l == now).on_click(move |_, _, cx| {
                    let pick = pick.clone();
                    let _ = e.update(cx, |ed, cx| {
                        ed.set_spell_lang(pick.clone(), cx);
                        cx.emit(SpellLangPicked(pick));
                    });
                }));
            }
            m
        },
    )
}
