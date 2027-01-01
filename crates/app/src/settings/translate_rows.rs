// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Translate: which service (off by default), its key in the keyring
//! or the LibreTranslate address, and the language to translate into.

use lang::tr;
use gpui::{Context, Div, ParentElement, Styled, div, prelude::*};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use settings::TranslateProvider;

use crate::state::Shell;
use crate::theme::Palette;
use crate::translate_view::{DEEPL_KEY, LIBRE_KEY};
use crate::ui;

/// a api key: printable, no spaces, not endless
fn key_ok(k: &str) -> bool {
    !k.is_empty() && k.len() <= 256 && k.chars().all(|c| c.is_ascii_graphic())
}

impl Shell {
    pub(super) fn translate_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Div> {
        let t = &self.settings.translate;
        let mut seg = div().flex().gap_1();
        for (i, (v, label)) in [
            (TranslateProvider::Off, tr!("Off")),
            (TranslateProvider::Deepl, tr!("DeepL")),
            (TranslateProvider::Libre, tr!("LibreTranslate")),
        ]
        .into_iter()
        .enumerate()
        {
            seg = seg.child(
                ui::segment(("mt-provider", i), label, p, t.provider == v).on_click(cx.listener(
                    move |this, _, _, cx| {
                        // other service: the old translation is not of this one
                        if this.settings.translate.provider != v {
                            this.mt_clear();
                        }
                        this.update_settings(|s| s.translate.provider = v, cx)
                    },
                )),
            );
        }
        let mut rows = vec![ui::row(
            tr!("Translate mails with"),
            Some(
                tr!("A Translate item appears in the ... (More) menu of an open mail once the key or server is set. The text goes out only when you click it."),
            ),
            seg,
            p,
        )];
        match t.provider {
            TranslateProvider::Off => return rows,
            TranslateProvider::Deepl => rows.push(self.key_row(
                tr!("DeepL API key"),
                tr!("In the keyring. A free key ends in :fx and uses api-free.deepl.com"),
                t.deepl_key_set,
                false,
                p,
                cx,
            )),
            TranslateProvider::Libre => {
                let now = if t.libre_url.is_empty() {
                    tr!("No server set. Use https://, or http:// only for a server on this computer")
                        .to_owned()
                } else {
                    t.libre_url.clone()
                };
                rows.push(ui::row(
                    tr!("LibreTranslate server"),
                    Some(&now),
                    Button::new("mt-libre-url")
                        .label(tr!("Change..."))
                        .small()
                        .outline()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.ask_libre_url(window, cx)),
                        ),
                    p,
                ));
                rows.push(self.key_row(
                    tr!("LibreTranslate API key"),
                    tr!("Optional, only when the server asks one. In the keyring"),
                    t.libre_key_set,
                    true,
                    p,
                    cx,
                ));
            }
        }
        let name = |c: &str| crate::langs::by_code(c).map_or_else(|| c.to_owned(), |l| l.shown().to_owned());
        let into = match t.target.as_str() {
            "" => tr!("System language ({name})", name = name(&self.mt_target())),
            c => name(c),
        };
        let buttons = div()
            .flex()
            .gap_1()
            .when(!t.target.is_empty(), |d| {
                d.child(
                    Button::new("mt-target-system")
                        .label(tr!("Use system language"))
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| this.set_mt_target(String::new(), cx))),
                )
            })
            .child(
                Button::new("mt-target")
                    .label(tr!("Change..."))
                    .small()
                    .outline()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_mt_lang_pick(window, cx)),
                    ),
            );
        rows.push(ui::row(tr!("Translate into"), Some(&into), buttons, p));
        // the search list under the row, the same one as in the Translate menus
        if let Some((picker, _)) = &self.mt_lang_pick {
            rows.push(div().flex().justify_end().pb_2().child(picker.clone()));
        }
        rows
    }

    fn key_row(
        &self,
        label: &'static str,
        desc: &str,
        set: bool,
        libre: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let desc = format!("{desc}. {}", if set { tr!("Stored") } else { tr!("Not set") });
        let buttons =
            div()
                .flex()
                .gap_1()
                .child(
                    Button::new(if libre {
                        "mt-libre-key"
                    } else {
                        "mt-deepl-key"
                    })
                    .label(if set { tr!("Change...") } else { tr!("Set...") })
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_mt_key(label, libre, window, cx)
                    })),
                )
                .when(set, |d| {
                    d.child(
                        Button::new(if libre {
                            "mt-libre-key-x"
                        } else {
                            "mt-deepl-key-x"
                        })
                        .label(tr!("Remove"))
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| this.drop_mt_key(libre, cx))),
                    )
                });
        ui::row(label, Some(&desc), buttons, p)
    }

    fn ask_mt_key(
        &mut self,
        label: &'static str,
        libre: bool,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_secret(
            label,
            tr!("The key goes into the keyring of the system, not in the settings file."),
            tr!("Save key"),
            move |s, text, cx| {
                let key = text.trim().to_owned();
                if !key_ok(&key) {
                    s.notice = Some(tr!("That key looks wrong, nothing saved").into());
                    return;
                }
                let name = if libre { LIBRE_KEY } else { DEEPL_KEY };
                match vault::secret_set(name, &key) {
                    Ok(()) => {
                        s.update_settings(
                            move |st| {
                                if libre {
                                    st.translate.libre_key_set = true;
                                } else {
                                    st.translate.deepl_key_set = true;
                                }
                            },
                            cx,
                        );
                        s.notice = Some(tr!("Key saved").into());
                    }
                    Err(e) => {
                        s.notice = Some(tr!("The key could not go into the keyring: {e}", e = e))
                    }
                }
            },
            window,
            cx,
        );
    }

    fn drop_mt_key(&mut self, libre: bool, cx: &mut Context<Self>) {
        vault::secret_delete(if libre { LIBRE_KEY } else { DEEPL_KEY });
        self.update_settings(
            move |st| {
                if libre {
                    st.translate.libre_key_set = false;
                } else {
                    st.translate.deepl_key_set = false;
                }
            },
            cx,
        );
        self.notice = Some(tr!("Key removed").into());
    }

    fn ask_libre_url(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let now = self.settings.translate.libre_url.clone();
        self.ask_text(
            tr!("LibreTranslate server"),
            tr!("The address of the server, like https://translate.example.com. http:// only for \
             a server on this computer (localhost or 127.0.0.1)."),
            "https://translate.example.com",
            tr!("Save"),
            |s, text, cx| match crate::translate_api::libre_url(&text) {
                Ok(u) => {
                    let url = u.as_str().trim_end_matches('/').to_owned();
                    s.update_settings(move |st| st.translate.libre_url = url, cx);
                }
                Err(why) => s.notice = Some(tr!("Address not saved: {why}", why = why)),
            },
            window,
            cx,
        );
        if !now.is_empty() {
            self.prefill_dialog(now, window, cx);
        }
    }

    /// The language search popup of the Agents page, here for one language.
    fn open_mt_lang_pick(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let p = crate::theme::palette(cx);
        let now = crate::langs::by_code(&self.mt_target()).map_or("", |l| l.code);
        // the service does not know the dialects, the assistant does
        let picker = cx.new(|cx| {
            crate::langs::picker::LangPicker::of(tr!("Translate into"), |l| !l.only_assistant(), now, p, window, cx)
        });
        let sub = cx.subscribe(&picker, |s, _, ev: &crate::langs::picker::LangPicked, cx| {
            s.mt_lang_pick = None;
            let lang = ev.0.and_then(|i| crate::langs::LANGS.get(usize::from(i)));
            if let Some(l) = lang {
                s.set_mt_target(l.code.to_owned(), cx);
            }
            cx.notify();
        });
        self.mt_lang_pick = Some((picker, sub));
        cx.notify();
    }

    /// Empty is the language of this computer.
    fn set_mt_target(&mut self, code: String, cx: &mut Context<Self>) {
        if !code.is_empty() && !settings::valid_lang_code(&code) {
            return;
        }
        let before = self.mt_target();
        self.update_settings(move |st| st.translate.target = code, cx);
        // a other language: the stored translation is of the old one
        if self.mt_target() != before {
            self.mt_clear();
        }
    }
}
