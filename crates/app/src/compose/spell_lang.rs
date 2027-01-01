// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The spelling language of one mail, like "Language" in outlook: a small chip with a
//! flag under the text. "All languages" is how it always was. The pick is kept per
//! person (first To address), the next mail to them starts with it.

use lang::tr;
use std::collections::BTreeMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{Context, IntoElement as _, ParentElement as _, Styled as _, px};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{Sizable as _, h_flex};

use super::ComposeView;
use crate::editor::spell_lang::{flag_of, label, lang_item};

/// The person a mail is for: the first To address, lower case.
pub(crate) fn recipient_key(to: &str) -> Option<String> {
    mail::split_addresses(to)
        .iter()
        .find_map(|r| mail::bare_address(r).map(str::to_lowercase))
}

/// The language kept for the first To address of `to`.
pub(crate) fn recall(map: &BTreeMap<String, String>, to: &str) -> Option<String> {
    recipient_key(to).and_then(|k| map.get(&k).cloned())
}

/// A new map with this pick: a language is kept, "All languages" forgets the person.
pub(crate) fn remembered(
    map: &BTreeMap<String, String>,
    key: &str,
    lang: Option<&str>,
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = map
        .iter()
        .filter(|(k, _)| k.as_str() != key)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(l) = lang
        && out.len() < settings::MAX_SPELL_RECIPIENTS
    {
        out.insert(key.to_owned(), l.to_owned());
    }
    out
}

impl ComposeView {
    /// The To line changed (or the window opened): take the language of that person,
    /// as long as the user did not pick one himself for this mail.
    pub(super) fn follow_spell_memory(&mut self, cx: &mut Context<Self>) {
        if self.spell_touched {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let to = self.field_text(super::AddressField::To, cx);
        let lang = recall(&shell.read(cx).settings.mail.spell_by_recipient, &to);
        self.editor.update(cx, |e, cx| e.set_spell_lang(lang, cx));
    }

    /// Picked in the chip or in the right click menu of a word.
    pub(super) fn pick_spell_lang(&mut self, lang: Option<String>, cx: &mut Context<Self>) {
        self.spell_touched = true;
        self.editor.update(cx, |e, cx| e.set_spell_lang(lang, cx));
        self.remember_spell_lang(cx);
        cx.notify();
    }

    /// Keep the pick for the first To address, also called at send (To can come later).
    pub(super) fn remember_spell_lang(&mut self, cx: &mut Context<Self>) {
        if !self.spell_touched || self.demo {
            return;
        }
        let to = self.field_text(super::AddressField::To, cx);
        let Some(key) = recipient_key(&to) else {
            return;
        };
        let lang = self.editor.read(cx).spell_lang.clone();
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        shell.update(cx, |s, cx| {
            let map = &s.settings.mail.spell_by_recipient;
            if map.get(&key) == lang.as_ref() {
                return;
            }
            let next = remembered(map, &key, lang.as_deref());
            s.update_settings(move |st| st.mail.spell_by_recipient = next, cx);
        });
    }

    /// The chip under the text: flag and language, a click gives the list. Only when
    /// spelling is on and has dictionaries.
    pub(super) fn spell_lang_chip(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let spell = crate::spell::get()?;
        let langs = spell.languages();
        let now = self.editor.read(cx).spell_lang.clone();
        let this = cx.entity().downgrade();
        let flag = flag_of(now.as_deref());
        let chip = Button::new("spell-lang")
            .ghost()
            .xsmall()
            .tooltip(tr!("Spelling language of this mail"))
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .when_some(flag, |d, f| d.child(crate::langs::country_flag_el(Some(f))))
                    .child(label(now.as_deref())),
            )
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui::Anchor::BottomRight, move |menu, _, _| {
                // many dictionaries: the list scrolls
                let mut m = menu.max_h(px(320.)).scrollable(true);
                for l in std::iter::once(None).chain(langs.iter().cloned().map(Some)) {
                    let t = this.clone();
                    let pick = l.clone();
                    m = m.item(lang_item(l.clone(), l == now).on_click(move |_, _, cx| {
                        let pick = pick.clone();
                        let _ = t.update(cx, |v, cx| v.pick_spell_lang(pick, cx));
                    }));
                }
                m
            });
        Some(
            h_flex()
                .justify_end()
                .px_4()
                .pb_1()
                .child(chip)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_to_address_is_the_key() {
        assert_eq!(
            recipient_key("Ann Smith <Ann@Example.com>; bob@x.com").as_deref(),
            Some("ann@example.com")
        );
        assert_eq!(recipient_key("Last, First <lf@x.com>").as_deref(), Some("lf@x.com"));
        assert_eq!(recipient_key("not an address"), None);
        assert_eq!(recipient_key(""), None);
    }

    #[test]
    fn a_pick_is_kept_per_person() {
        let empty = BTreeMap::new();
        let one = remembered(&empty, "ann@example.com", Some("nl_NL"));
        assert_eq!(recall(&one, "Ann <ANN@example.com>").as_deref(), Some("nl_NL"));
        // someone else starts with all languages
        assert_eq!(recall(&one, "bob@x.com"), None);
        // the old map is left as it was
        assert!(empty.is_empty());
        let two = remembered(&one, "bob@x.com", Some("de_DE"));
        assert_eq!(recall(&two, "bob@x.com").as_deref(), Some("de_DE"));
        assert_eq!(recall(&two, "ann@example.com").as_deref(), Some("nl_NL"));
        // changed again, and "All languages" forgets
        let changed = remembered(&two, "ann@example.com", Some("en_GB"));
        assert_eq!(recall(&changed, "ann@example.com").as_deref(), Some("en_GB"));
        let forgot = remembered(&changed, "ann@example.com", None);
        assert_eq!(recall(&forgot, "ann@example.com"), None);
        assert_eq!(forgot.len(), 1);
    }
}
