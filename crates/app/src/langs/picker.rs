// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Picking languages: "Translate into" on Settings > AI assistants (up to five ticked) and the
//! small search popup behind "Other language..." in the Translate menus.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::{Lang, chosen, flag_el, search, system_lang, toggle};
use crate::state::Shell;
use crate::theme::Palette;

/// One row: flag, english name, own name in grey.
fn lang_row(l: &Lang, p: &Palette) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .min_w_0()
        .child(flag_el(l))
        .child(div().text_sm().text_color(p.text).child(l.shown()))
        .when(l.native != l.shown(), |d| {
            d.child(div().text_sm().text_color(p.muted).truncate().child(l.native))
        })
}

/// The languages of the Translate menu, in the order of the user.
pub(crate) fn menu_langs(setting: &[String]) -> Vec<&'static Lang> {
    chosen(setting, system_lang().as_deref())
}

impl Shell {
    /// The search field of "Translate into", made when the page opens.
    pub(crate) fn open_lang_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search a language, also by its own name")));
        let sub = cx.subscribe_in(&input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        self.ai.lang_search = Some((input, sub));
        self.ai.lang_note = None;
    }

    fn tick_lang(&mut self, code: &'static str, cx: &mut Context<Self>) {
        // the defaults count as ticked: the first tick starts from what the menu shows
        let now: Vec<String> = menu_langs(&self.settings.agents.translate_into)
            .iter()
            .map(|l| l.code.to_owned())
            .collect();
        match toggle(&now, code) {
            Ok(list) => {
                self.ai.lang_note = None;
                self.update_settings(move |s| s.agents.translate_into = list, cx);
            }
            Err(e) => self.ai.lang_note = Some(e.into()),
        }
        cx.notify();
    }

    /// Settings > AI assistants: "Translate into", a searchable list with flags.
    pub(crate) fn translate_settings(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let picked: Vec<&'static Lang> = menu_langs(&self.settings.agents.translate_into);
        let query = self
            .ai
            .lang_search
            .as_ref()
            .map(|(i, _)| i.read(cx).value().to_string())
            .unwrap_or_default();
        let mut list = v_flex()
            .id("lang-list")
            .h(px(260.))
            .overflow_y_scroll()
            .border_1()
            .border_color(p.border);
        for (i, l) in search(&query).into_iter().enumerate() {
            let on = picked.iter().any(|x| x.code == l.code);
            let code = l.code;
            list = list.child(
                h_flex()
                    .id(("lang", i))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.raised))
                    .child(
                        div()
                            .size(px(16.))
                            .flex_none()
                            .border_1()
                            .border_color(if on { p.accent } else { p.border })
                            .when(on, |d| d.bg(p.accent).text_color(p.surface))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(on, |d| {
                                d.child(gpui_kit::component::Icon::new(IconName::Check).size(px(12.)))
                            }),
                    )
                    .child(lang_row(l, p))
                    .on_click(cx.listener(move |this, _, _, cx| this.tick_lang(code, cx))),
            );
        }
        let order = picked
            .iter()
            .enumerate()
            .fold(h_flex().gap_3().flex_wrap(), |row, (i, l)| {
                row.child(
                    h_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(p.muted).child(format!("{}.", i + 1)))
                        .child(lang_row(l, p)),
                )
            });
        v_flex()
            .gap_2()
            .py_3()
            .border_b_1()
            .border_color(p.border)
            .child(div().text_color(p.text).child(tr!("Translate into")))
            .child(div().text_sm().text_color(p.muted).child(
                tr!("Up to 5 languages for the Translate menu, in the order you tick them. \
                 \"Other language...\" in that menu reaches the rest."),
            ))
            .child(order)
            .children(
                self.ai
                    .lang_note
                    .clone()
                    .map(|n| div().text_sm().text_color(p.danger).child(SharedString::from(n))),
            )
            .children(self.ai.lang_search.as_ref().map(|(i, _)| Input::new(i).small()))
            .child(list)
    }
}

/// A language was picked in the popup (its place in LANGS), or it was closed (None).
pub struct LangPicked(pub Option<u8>);

/// "Other language...": a search field and every language.
pub struct LangPicker {
    title: &'static str,
    /// which languages are in it
    offers: fn(&Lang) -> bool,
    /// the code of the one in use, it gets a tick
    now: Option<&'static str>,
    input: Entity<InputState>,
    focus: FocusHandle,
    palette: Palette,
    _sub: gpui::Subscription,
}

impl EventEmitter<LangPicked> for LangPicker {}

impl Focusable for LangPicker {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LangPicker {
    /// With its own title and only a part of the languages, `now` is the one in use.
    pub fn of(
        title: &'static str,
        offers: fn(&Lang) -> bool,
        now: &'static str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self { title, offers, now: Some(now), ..Self::new(palette, window, cx) }
    }

    fn hits(&self, query: &str) -> Vec<&'static Lang> {
        search(query).into_iter().filter(|l| (self.offers)(l)).collect()
    }

    pub fn new(palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Search a language")));
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Change => cx.notify(),
                // Enter takes the first hit
                InputEvent::PressEnter { .. } => {
                    let q = this.input.read(cx).value().to_string();
                    if let Some(l) = this.hits(&q).first() {
                        cx.emit(LangPicked(super::index_of(l.code)));
                    }
                }
                _ => {}
            }
        });
        Self {
            title: tr!("Translate into"),
            offers: |_| true,
            now: None,
            input,
            focus: cx.focus_handle(),
            palette,
            _sub: sub,
        }
    }
}

impl Render for LangPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let q = self.input.read(cx).value().to_string();
        let mut list = v_flex().id("lang-pick-list").max_h(px(300.)).overflow_y_scroll();
        let hits = self.hits(&q);
        let none = hits.is_empty();
        for (i, l) in hits.into_iter().enumerate() {
            let on = self.now == Some(l.code);
            let idx = super::index_of(l.code);
            let hover = p.raised;
            list = list.child(
                div()
                    .id(("lang-pick", i))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_between()
                            .child(lang_row(l, &p))
                            .when(on, |d| {
                                d.child(gpui_kit::component::Icon::new(IconName::Check).size(px(14.)))
                            }),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(LangPicked(idx)))),
            );
        }
        if none {
            list = list.child(div().p_2().text_sm().text_color(p.muted).child(tr!("No language with that name")));
        }
        v_flex()
            .id("lang-picker")
            .track_focus(&self.focus)
            .w_full()
            .max_w(crate::theme::spx(300.))
            .p_2()
            .gap_2()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .occlude()
            .on_key_down(cx.listener(|_, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.emit(LangPicked(None));
                }
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(self.title))
                    .child(
                        div()
                            .id("lang-pick-close")
                            .cursor_pointer()
                            .text_color(p.muted)
                            .child(gpui_kit::component::Icon::new(IconName::Close).size(px(14.)))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(LangPicked(None)))),
                    ),
            )
            .child(Input::new(&self.input).small())
            .child(list)
    }
}

/// What the Translate menu does with a pick: the place in LANGS, None for "Other".
pub(crate) type PickLang = std::rc::Rc<dyn Fn(Option<u8>, &mut Window, &mut gpui::App)>;

/// The Translate menu: the languages of the user with their flag, then "Other
/// language...". `pick` gets the place in LANGS, or None for the other one.
pub(crate) fn translate_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    setting: &[String],
    pick: PickLang,
) -> gpui_kit::component::menu::PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    let mut menu = menu;
    for l in menu_langs(setting) {
        let (f, idx) = (pick.clone(), super::index_of(l.code));
        menu = menu.item(
            PopupMenuItem::element(move |_, _| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(flag_el(l))
                    .child(tr!("Into {language}", language = l.shown()))
            })
            .on_click(move |_, window, cx| f(idx, window, cx)),
        );
    }
    menu.separator().item(
        PopupMenuItem::new(tr!("Other language..."))
            .icon(IconName::Languages)
            .on_click(move |_, window, cx| pick(None, window, cx)),
    )
}
