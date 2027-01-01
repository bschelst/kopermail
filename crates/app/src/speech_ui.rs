// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Compose & reply, Dictate: the speech models and the language.

use lang::tk;
use lang::tr;
use dictate::models::{MODELS, Model};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, Window, div};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::h_flex;

use crate::langs::picker::{LangPicked, LangPicker};
use crate::speech_get::size_of;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// The language to listen for: the one given, else the one of the system, else english.
pub(crate) fn speech_language(asked: &str) -> &'static (&'static str, &'static str) {
    dictate::language(asked)
        .or_else(|| dictate::language(&sys_locale::get_locale()?))
        .unwrap_or(&ENGLISH)
}

const ENGLISH: (&str, &str) = ("en", tk!("English"));

impl Shell {
    pub(crate) fn speech_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let used = self.speech_model();
        let mut out = div().flex().flex_col().child(ui::section_title_with(
            tr!("Dictate"),
            tr!("Speak and Kopermail types it in your mail, with the Dictate button above a new mail. \
             This needs a speech model on this computer. The sound is never sent or kept."),
            p,
        ));
        for m in MODELS {
            out = out.child(ui::row(
                format!("{} ({})", lang::text_in(m.name), size_of(m)),
                Some(lang::text(m.about)),
                self.speech_control(m, used == Some(m), p, cx),
                p,
            ));
        }
        out.child(ui::row(
            tr!("Language you speak"),
            Some(tr!("A new mail starts with this one. You can pick another one while you dictate.")),
            self.speech_language_control(p, cx),
            p,
        ))
        .child(self.speech_fix_row(p, cx))
    }

    /// The text goes to the assistant then, so it says to which one.
    fn speech_fix_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let label = tr!("Correct what I dictate");
        let who = self.chosen_ai().filter(|_| self.settings.agents.enabled);
        let Some(who) = who else {
            let pick = ui::button("speech-fix-agents", tr!("Choose an assistant"), false)
                .on_click(|_, _, cx| cx.defer(|cx| crate::app_menu::open_page(crate::settings::Section::Agents, cx)));
            return ui::row(label, Some(tr!("Fixes wrong words and commas with AI. Needs an assistant first.")), pick, p)
                .into_any_element();
        };
        let desc = tr!("Fixes wrong words and commas when you pause. The dictated text goes to {assistant} for it.", assistant = who.name);
        ui::toggle_row("speech-fix", label, Some(&desc), self.settings.mail.speech_fix, p)
            .on_click(cx.listener(|s, _, _, cx| s.update_settings(|st| st.mail.speech_fix = !st.mail.speech_fix, cx)))
            .into_any_element()
    }

    fn speech_control(&self, m: &'static Model, used: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let row = h_flex().gap_2();
        if let Some(g) = self.speech_get.as_ref().filter(|g| g.model == m) {
            return row
                .child(div().text_sm().text_color(p.muted).child(tr!("Downloading, {pc}%", pc = g.percent())))
                .child(
                    ui::button(("speech-stop", m.bytes as usize), tr!("Cancel"), false)
                        .on_click(cx.listener(|s, _, _, cx| s.stop_speech_get(cx))),
                )
                .into_any_element();
        }
        if !self.speech_installed(m) {
            // one download at a time
            return row
                .when(self.speech_get.is_none(), |d| {
                    d.child(
                        ui::button(("speech-get", m.bytes as usize), tr!("Download"), false)
                            .on_click(cx.listener(move |s, _, _, cx| s.get_speech_model(m, cx))),
                    )
                })
                .into_any_element();
        }
        row.child(if used {
            div().text_sm().text_color(p.muted).child(tr!("In use")).into_any_element()
        } else {
            ui::button(("speech-use", m.bytes as usize), tr!("Use this one"), false)
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.update_settings(|st| st.mail.speech_model = m.id.into(), cx)
                }))
                .into_any_element()
        })
        .child(
            ui::button(("speech-remove", m.bytes as usize), tr!("Remove"), false)
                .on_click(cx.listener(move |s, _, _, cx| s.remove_speech_model(m, cx))),
        )
        .into_any_element()
    }

    fn speech_language_control(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let asked = &self.settings.mail.speech_language;
        let now = speech_language(asked);
        let label = if asked.is_empty() { tr!("Like the system ({name})", name = now.1) } else { now.1.to_owned() };
        h_flex()
            .gap_2()
            .when(!asked.is_empty(), |d| {
                d.child(
                    Button::new("speech-language-system")
                        .label(tr!("Use system language"))
                        .small()
                        .ghost()
                        .on_click(cx.listener(|s, _, _, cx| s.set_speech_language("", cx))),
                )
            })
            .child(speech_flag(now.0))
            .child(div().text_sm().text_color(p.text).child(label))
            .child(
                Button::new("speech-language")
                    .label(tr!("Change..."))
                    .small()
                    .outline()
                    .on_click(cx.listener(|s, _, window, cx| s.open_speech_lang_pick(window, cx))),
            )
            .relative()
            .children(self.speech_lang_pick.as_ref().map(|(l, _)| {
                let out = cx.listener(|s, _: &gpui::MouseDownEvent, _, cx| {
                    s.speech_lang_pick = None;
                    s.speech_lang_closed = Some(std::time::Instant::now());
                    cx.notify();
                });
                // the row is low on the page, so the list goes up from it
                div().absolute().top_0().right_0().child(floating(l, gpui::Anchor::BottomRight, out))
            }))
    }

    fn open_speech_lang_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a second click closes it
        if self.speech_lang_closed.take().is_some_and(|t| t.elapsed() < SAME_CLICK) {
            return;
        }
        let now = speech_language(&self.settings.mail.speech_language).0;
        let picker = speech_picker(now, window, cx);
        let sub = cx.subscribe(&picker, |s, _, ev: &LangPicked, cx| {
            s.speech_lang_pick = None;
            if let Some(l) = picked(ev) {
                s.set_speech_language(l.0, cx);
            }
            cx.notify();
        });
        self.speech_lang_pick = Some((picker, sub));
        cx.notify();
    }

    fn set_speech_language(&mut self, code: &'static str, cx: &mut Context<Self>) {
        self.update_settings(|st| st.mail.speech_language = code.into(), cx);
        cx.notify();
    }
}

/// The search list with flags, only the languages Dictate can listen for.
pub(crate) fn speech_picker(now: &'static str, window: &mut Window, cx: &mut App) -> Entity<LangPicker> {
    let p = crate::theme::palette(cx);
    cx.new(|cx| LangPicker::of(tr!("Listen for"), |l| !l.only_assistant() && dictate::language(l.code).is_some(), now, p, window, cx))
}

/// The list as a card over everything, at `corner` of the place it is put. `out` is a press
/// next to it.
pub(crate) fn floating(
    picker: &Entity<LangPicker>,
    corner: gpui::Anchor,
    out: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> gpui::Deferred {
    let card = div().w(crate::theme::spx(300.)).on_mouse_down_out(out).child(picker.clone());
    gpui::deferred(
        gpui::anchored()
            .anchor(corner)
            .snap_to_window_with_margin(gpui::px(8.))
            .child(card),
    )
    .with_priority(1)
}

/// press and release of one click: the press closed the list, the release must not open it
pub(crate) const SAME_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// What was picked in it, None when it was only closed.
pub(crate) fn picked(ev: &LangPicked) -> Option<&'static (&'static str, &'static str)> {
    let l = crate::langs::LANGS.get(usize::from(ev.0?))?;
    dictate::language(l.code)
}

pub(crate) fn speech_flag(code: &str) -> AnyElement {
    crate::langs::country_flag_el(crate::langs::by_code(code).and_then(|l| l.flag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_its_flag_in_the_list() {
        for (code, name) in dictate::LANGUAGES {
            let l = crate::langs::by_code(code).unwrap_or_else(|| panic!("{name} is not in the list"));
            assert_eq!(l.native, *name);
            assert!(l.flag.is_some_and(crate::langs::has_flag), "{name}");
            assert_eq!(picked(&LangPicked(crate::langs::index_of(code))).unwrap().0, *code);
        }
        assert!(picked(&LangPicked(None)).is_none());
        // a language the model part does not offer
        assert!(picked(&LangPicked(crate::langs::index_of("la"))).is_none());
    }

    #[test]
    fn the_asked_language_wins() {
        assert_eq!(speech_language("nl").0, "nl");
        assert_eq!(speech_language("fr_BE").0, "fr");
        // not known: something that is in the list
        assert!(dictate::language(speech_language("xx").0).is_some());
    }
}
