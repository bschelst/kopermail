// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Translate" on a open mail: the plain text goes to DeepL or LibreTranslate only
//! after the click, the answer shows in the reader with "Show original". The keys
//! come out of the keyring at that click and are not kept here.

use lang::tr;
use gpui::{Context, SharedString};
use settings::TranslateProvider;

use crate::state::Shell;
use crate::translate_api::{self, Service};

/// keyring names of the api keys
pub(crate) const DEEPL_KEY: &str = "translate-deepl-key";
pub(crate) const LIBRE_KEY: &str = "translate-libre-key";

#[derive(Debug, Clone, Default)]
pub(crate) enum Mt {
    #[default]
    Idle,
    Busy {
        by: &'static str,
    },
    Done {
        text: SharedString,
        /// only the first part of the mail went out
        cut: bool,
        from: Option<String>,
        into: String,
        by: &'static str,
    },
}

/// The translation of one mail, the open one.
#[derive(Debug, Default)]
pub(crate) struct MtState {
    /// imap ids repeat over accounts, so the mail is account plus id
    pub(crate) account: String,
    pub(crate) for_id: String,
    pub(crate) state: Mt,
    /// the translation is shown, off: the original
    pub(crate) showing: bool,
    /// a answer of a older click is dropped
    round: u64,
}

impl Shell {
    /// A service is chosen and has what it needs (so the menu item shows).
    pub(crate) fn mt_ready(&self) -> bool {
        self.settings.translate.ready()
    }

    /// The language to translate into: the setting, else the system one, else english.
    pub(crate) fn mt_target(&self) -> String {
        let set = &self.settings.translate.target;
        if !set.is_empty() {
            return set.clone();
        }
        crate::langs::system_lang().unwrap_or_else(|| "en".into())
    }

    /// Is the stored translation of this mail? A open mail is always of the active
    /// account, a mail of a other one makes that account active first.
    fn mt_is_for(&self, mail_id: &str) -> bool {
        self.mt.for_id == mail_id && self.mt.account == self.active_id
    }

    /// The stored translation is gone (other account, other service or language).
    /// The round goes up so a answer still on the way is dropped too.
    pub(crate) fn mt_clear(&mut self) {
        let round = self.mt.round.wrapping_add(1);
        self.sel_mt = None;
        self.mt = MtState {
            round,
            ..MtState::default()
        };
    }

    /// What the menu item says for the open mail.
    pub(crate) fn mt_label(&self) -> &'static str {
        let same = self.body.as_ref().is_some_and(|b| self.mt_is_for(&b.id));
        match (&self.mt.state, self.mt.showing) {
            (Mt::Done { .. }, false) if same => tr!("Show translation"),
            _ => tr!("Translate"),
        }
    }

    pub(crate) fn mt_show_original(&mut self, cx: &mut Context<Self>) {
        self.mt.showing = false;
        cx.notify();
    }

    pub(crate) fn mt_service(&self) -> Result<Service, String> {
        let t = &self.settings.translate;
        match t.provider {
            TranslateProvider::Off => {
                Err(tr!("Choose a translation service in Settings > Translate first").into())
            }
            TranslateProvider::Deepl => vault::secret_get(DEEPL_KEY)
                .filter(|k| !k.trim().is_empty())
                .map(|key| Service::Deepl { key })
                .ok_or_else(|| tr!("No DeepL API key stored, set it in Settings > Translate").into()),
            TranslateProvider::Libre => {
                let url = translate_api::libre_url(&t.libre_url)
                    .map_err(|e| tr!("The LibreTranslate address is not usable: {e}", e = e))?;
                let key = t
                    .libre_key_set
                    .then(|| vault::secret_get(LIBRE_KEY))
                    .flatten();
                Ok(Service::Libre { url, key })
            }
        }
    }

    /// The click on Translate: send the text of the open mail, or show the one we have.
    pub(crate) fn mt_translate(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.body.as_ref() else {
            self.notice = Some(tr!("Open a mail first").into());
            return cx.notify();
        };
        let id = b.id.clone();
        let account = self.active_id.clone();
        if self.mt_is_for(&id) {
            match self.mt.state {
                Mt::Done { .. } => {
                    self.mt.showing = true;
                    return cx.notify();
                }
                Mt::Busy { .. } => return,
                Mt::Idle => {}
            }
        }
        if self.demo {
            self.notice = Some(tr!("Demo mode: nothing is sent to a translation service").into());
            return cx.notify();
        }
        let service = match self.mt_service() {
            Ok(s) => s,
            Err(e) => {
                self.notice = Some(e);
                return cx.notify();
            }
        };
        let (text, cut) = translate_api::cap_text(&b.text);
        if text.trim().is_empty() {
            self.notice = Some(tr!("This mail has no text to translate").into());
            return cx.notify();
        }
        let text = text.to_owned();
        let into = self.mt_target();
        let by = service.name();
        self.mt.round += 1;
        let round = self.mt.round;
        self.mt.for_id = id.clone();
        self.mt.account = account.clone();
        self.mt.state = Mt::Busy { by };
        self.mt.showing = true;
        cx.notify();
        let job = self
            .rt
            .spawn(translate_api::translate(service, text, into.clone()));
        cx.spawn(async move |this, cx| {
            let out = job
                .await
                .map_err(|_| tr!("the translation stopped").to_owned())
                .and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                if s.mt.round != round || s.mt.for_id != id || s.mt.account != account {
                    return;
                }
                match out {
                    Ok(t) => {
                        s.mt.state = Mt::Done {
                            text: t.text.into(),
                            cut,
                            from: t.from,
                            into,
                            by,
                        };
                    }
                    Err(e) => {
                        tracing::info!("translate: {e}");
                        s.mt.state = Mt::Idle;
                        s.mt.showing = false;
                        s.notice = Some(tr!("Not translated: {e}", e = e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Translate selection" of the right click: the selected mail text, in a card at `at`.
    pub(crate) fn translate_selection(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some(text) = self.selected_mail_text() else {
            return;
        };
        let (service, into) = (self.mt_service(), self.mt_target());
        let (demo, rt) = (self.demo, self.rt.clone());
        crate::sel_translate::run(self, |s| &mut s.sel_mt, at, &text, service, into, demo, &rt, cx);
    }

    /// The card of the translated selection, when there is one.
    pub(crate) fn sel_mt_card(&self, p: &crate::theme::Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        crate::sel_translate::card(self, |s| &s.sel_mt, |s| &mut s.sel_mt, p, cx)
    }

    /// The translation of the open mail when it is to be shown.
    pub(crate) fn mt_current(&self) -> Option<&Mt> {
        let b = self.body.as_ref()?;
        (self.mt.showing && self.mt_is_for(&b.id) && !matches!(self.mt.state, Mt::Idle))
            .then_some(&self.mt.state)
    }
}
