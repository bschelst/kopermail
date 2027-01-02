// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Regional: the language of the texts on the screen.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use lang::tr;

use crate::langs;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

type Languages = SearchableVec<Choice>;
pub(crate) type LanguageSelect = Entity<SelectState<Languages>>;

/// One line of the list. The code is None for the language of the computer.
#[derive(Clone)]
pub(crate) struct Choice {
    code: Option<String>,
    name: &'static str,
}

impl Choice {
    fn all() -> Vec<Self> {
        let own = std::iter::once(Self { code: None, name: "" });
        own.chain(lang::languages().iter().map(|l| Self { code: Some(l.code.to_owned()), name: l.name })).collect()
    }

    fn line(&self) -> AnyElement {
        let picture = match &self.code {
            Some(code) => langs::country_flag_el(langs::country_of(code)),
            // the same room as a flag
            None => h_flex()
                .w(px(20.))
                .flex_none()
                .justify_center()
                .child(Icon::new(IconName::Laptop).size(px(15.)))
                .into_any_element(),
        };
        h_flex().gap_2().items_center().child(picture).child(div().child(self.title())).into_any_element()
    }
}

impl SearchableListItem for Choice {
    type Value = Option<String>;

    /// A language has its own name, so you find yours back in a language you can't read.
    fn title(&self) -> SharedString {
        if self.code.is_none() { tr!("Same as the computer").into() } else { self.name.into() }
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(self.line())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.line()
    }

    fn value(&self) -> &Self::Value {
        &self.code
    }

    /// The own name, the english one or the code, accents do not count.
    fn matches(&self, query: &str) -> bool {
        let q = langs::fold(query.trim());
        let Some(code) = self.code.as_deref() else {
            return langs::fold(&self.title()).contains(&q);
        };
        let english = langs::by_code(&code.to_ascii_lowercase()).or_else(|| langs::by_code(langs::base(code))).map_or("", |l| l.name);
        langs::fold(self.name).contains(&q) || langs::fold(english).contains(&q) || langs::fold(code) == q
    }
}

/// The list lives as long as the window, a pick goes to the settings.
pub(crate) fn language_select(window: &mut Window, cx: &mut Context<Shell>) -> LanguageSelect {
    let select = cx.new(|cx| SelectState::new(SearchableVec::new(Choice::all()), None, window, cx).searchable(true));
    cx.subscribe(&select, |this: &mut Shell, _, ev: &SelectEvent<Languages>, cx| {
        let SelectEvent::Confirm(Some(code)) = ev else { return };
        let code = code.clone();
        this.update_settings(move |s| s.general.language = code, cx);
    })
    .detach();
    select
}

impl Shell {
    pub(super) fn language_row(&self, p: &Palette) -> impl IntoElement + use<> {
        let now = self.settings.general.language.as_deref();
        let name = lang::languages().iter().find(|l| Some(l.code) == now).map_or(tr!("Same as the computer"), |l| l.name);
        ui::row(
            tr!("Language"),
            Some(tr!("What is not translated yet shows in English")),
            div().w(crate::theme::spx(240.)).flex_none().child(
                Select::new(&self.language_select)
                    .small()
                    .accessibility_label(tr!("Language"))
                    // shows while the search has nothing on the place of the picked one
                    .placeholder(name)
                    .search_placeholder(tr!("Search a language"))
                    .empty(|_, _| div().p_2().text_sm().child(tr!("No language with that name"))),
            ),
            p,
        )
    }

    /// The setting can also change from outside: the file, or an other window.
    pub(crate) fn show_language(&self, window: &mut Window, cx: &mut Context<Self>) {
        let now = &self.settings.general.language;
        if self.language_select.read(cx).selected_value() != Some(now) {
            self.language_select.update(cx, |s, cx| s.set_selected_value(now, window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_is_found_by_every_name() {
        let nl = Choice { code: Some("nl".into()), name: "Nederlands" };
        for q in ["neder", "DUTCH", "nl", " nl ", ""] {
            assert!(nl.matches(q), "{q}");
        }
        assert!(!nl.matches("english"));
        let br = Choice { code: Some("pt-BR".into()), name: "Português (Brasil)" };
        assert!(br.matches("portugues") && br.matches("Portuguese") && br.matches("pt-br"));
        let be = Choice { code: Some("nl-BE".into()), name: "Vlaams" };
        assert!(be.matches("vlaams") && be.matches("Flemish") && be.matches("nl-be") && !be.matches("dutch"));
        let nb = Choice { code: Some("nb".into()), name: "Norsk bokmål" };
        assert!(nb.matches("Norwegian") && nb.matches("norsk") && nb.matches("nb"));
        assert!(Choice { code: None, name: "" }.matches("computer"));
    }

    #[test]
    fn every_language_has_a_line() {
        let all = Choice::all();
        assert_eq!(all.len(), lang::languages().len() + 1);
        assert!(all[0].code.is_none());
    }
}
