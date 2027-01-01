// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Mail, under "Check spelling": the dictionaries there are, each with its
//! flag, and "Add a dictionary..." with a search over all languages of libreoffice.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::spell_offers::{Offer, offer_for, search, sorted};
use crate::state::Shell;
use crate::theme::Palette;

/// Flag and name of a dictionary, the code when we do not know it.
fn dict_label(code: &str, p: &Palette) -> Div {
    let (flag, name) = match offer_for(code) {
        Some(o) => (o.flag, o.shown().to_owned()),
        None => (None, code.to_owned()),
    };
    h_flex()
        .gap_2()
        .items_center()
        .min_w_0()
        .child(crate::langs::country_flag_el(flag))
        .child(div().text_sm().text_color(p.text).truncate().child(name))
}

impl Shell {
    /// The dictionaries that check now: downloaded ones and the system ones asked for.
    fn dictionaries_in_use(&self) -> Vec<String> {
        crate::spell::wanted(&self.settings.mail.spell_languages)
            .into_iter()
            .filter(|l| crate::spell::installed(l))
            .collect()
    }

    pub(crate) fn open_dict_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search a language or country")));
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, st, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => cx.notify(),
            // Enter takes the first hit
            InputEvent::PressEnter { .. } => {
                let q = st.read(cx).value().to_string();
                let have = this.dictionaries_in_use();
                let first = search(&addable(&have), &q).first().map(|o| o.code);
                if let Some(code) = first {
                    this.dict_search = None;
                    this.get_dictionary(code, cx);
                }
            }
            _ => {}
        });
        self.dict_search = Some((input, sub));
        cx.notify();
    }

    /// The x next to a downloaded dictionary: the files go, the others check on.
    pub(crate) fn remove_dictionary(&mut self, code: &str, cx: &mut Context<Self>) {
        let name = crate::spell_offers::name_of(code);
        if self.demo {
            self.notice = Some(tr!("Demo mode: dictionaries stay where they are").into());
            cx.notify();
            return;
        }
        match crate::spell::remove_own(code) {
            Ok(()) => {
                tracing::info!("spelling: dictionary {code} removed");
                self.notice = Some(tr!("{name} dictionary removed", name = name));
                let m = &self.settings.mail;
                crate::spell::reload(crate::spell::wanted(&m.spell_languages), m.own_words.clone());
            }
            Err(e) => {
                tracing::warn!("spelling: dictionary {code} not removed: {e}");
                self.notice = Some(tr!("The {name} dictionary could not be removed: {e}", name = name, e = e));
            }
        }
        cx.notify();
    }

    /// Under "Check spelling": the list with flags, then Add or the picker.
    pub(crate) fn dictionary_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let have = self.dictionaries_in_use();
        let mut list = v_flex()
            .id("dict-list")
            .max_h(px(220.))
            .overflow_y_scroll()
            .border_1()
            .border_color(p.border);
        for (i, code) in have.iter().enumerate() {
            let own = crate::spell::own_installed(code);
            let c = code.clone();
            list = list.child(
                h_flex()
                    .id(("dict", i))
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .hover(|s| s.bg(p.raised))
                    .child(dict_label(code, p))
                    .when(!own, |d| {
                        d.child(div().text_xs().text_color(p.muted).flex_none().child(tr!("from the system")))
                    })
                    .when(own, |d| {
                        d.child(
                            div()
                                .id(("dict-remove", i))
                                .flex_none()
                                .cursor_pointer()
                                .text_color(p.muted)
                                .hover(|s| s.text_color(p.danger))
                                .child(gpui_kit::component::Icon::new(IconName::Close).size(px(14.)))
                                .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new(tr!("Remove this dictionary")).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_dictionary(&c, cx))),
                        )
                    }),
            );
        }
        if have.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("No dictionary yet, add one below.")),
            );
        }
        let busy = self.dict_busy.as_deref().map(|c| {
            div()
                .text_sm()
                .text_color(p.muted)
                .child(tr!("Getting {name}...", name = crate::spell_offers::name_of(c)))
        });
        v_flex()
            .gap_2()
            .pl_4()
            .text_sm()
            .child(div().text_color(p.muted).child(tr!("Dictionaries")))
            .child(list)
            .children(busy)
            .child(match &self.dict_search {
                Some(_) => self.dict_picker(&have, p, cx).into_any_element(),
                None => div()
                    .child(
                        crate::ui::button("dict-add", tr!("Add a dictionary..."), false)
                            .on_click(cx.listener(|this, _, window, cx| this.open_dict_picker(window, cx))),
                    )
                    .into_any_element(),
            })
    }

    /// The search field and every language that is not there yet, a click gets it.
    fn dict_picker(&self, have: &[String], p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((input, _)) = &self.dict_search else {
            return div();
        };
        let q = input.read(cx).value().to_string();
        let hits = search(&addable(have), &q);
        let mut list = v_flex()
            .id("dict-pick-list")
            .h(px(260.))
            .overflow_y_scroll()
            .border_1()
            .border_color(p.border);
        for (i, o) in hits.iter().enumerate() {
            let code = o.code;
            list = list.child(
                h_flex()
                    .id(("dict-pick", i))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.raised))
                    .child(dict_label(code, p))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dict_search = None;
                        this.get_dictionary(code, cx);
                    })),
            );
        }
        if hits.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("No dictionary with that name")),
            );
        }
        v_flex()
            .gap_2()
            .p_2()
            .border_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_color(p.text).child(tr!("Add a dictionary")))
                    .child(
                        div()
                            .id("dict-pick-close")
                            .cursor_pointer()
                            .text_color(p.muted)
                            .child(gpui_kit::component::Icon::new(IconName::Close).size(px(14.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dict_search = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().text_xs().text_color(p.muted).child(
                tr!("From the libreoffice dictionaries, downloaded once into the folder of the app."),
            ))
            .child(Input::new(input).small())
            .child(list)
    }
}

/// The offers that are not in use yet, by name.
fn addable(have: &[String]) -> Vec<&'static Offer> {
    sorted()
        .into_iter()
        .filter(|o| !have.iter().any(|h| h == o.code))
        .collect()
}
