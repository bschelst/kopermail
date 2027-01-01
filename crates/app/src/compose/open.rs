// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Open a new mail, a reply or a draft in a tab or in its own window.

use lang::tr;
use super::*;

/// A window of its own for a mail being written (new, or popped out of its tab).
fn open_compose_window(
    title: String,
    init: ComposeInit,
    system_bar: bool,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    open_window_for(title, system_bar, cx, move |window, cx| {
        cx.new(|cx| ComposeView::new(init, window, cx))
    })
}

pub(crate) fn open_window_for(
    title: String,
    system_bar: bool,
    cx: &mut gpui::App,
    build: impl FnOnce(&mut Window, &mut gpui::App) -> Entity<ComposeView> + 'static,
) -> anyhow::Result<()> {
    {
        let bounds = Bounds::centered(None, size(px(820.), px(760.)), cx);
        // our own title bar like the main window, it holds the quick buttons
        let options = crate::chrome::window_options(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // the desktop entry (and its icon) is found through the app id
                app_id: Some(settings::APP_NAME.into()),
                ..Default::default()
            },
            title.into(),
            system_bar,
        );
        let (handle, view) = gpui_kit::open_window(options, cx, build)?;
        // the x of the system, alt+f4: save what was typed, like the x of a tab
        handle.update(cx, |_, window, cx| {
            window.on_window_should_close(cx, move |window, cx| {
                view.update(cx, |v, cx| v.close_request(window, cx));
                // close_request closes it, or asks first
                false
            });
        })?;
        Ok(())
    }
}

impl Shell {
    pub fn open_compose(&mut self, kind: ComposeKind, cx: &mut Context<Self>) {
        self.open_compose_with(kind, None, cx);
    }

    /// From a mail in its own window: the compose is a tab of the main window, that one
    /// comes to the front, else the reply opened behind the mail and nothing seemed to happen.
    pub fn open_compose_front(&mut self, kind: ComposeKind, cx: &mut Context<Self>) {
        self.open_compose(kind, cx);
        if self.settings.mail.compose_in_window {
            return;
        }
        let main = self.main_window;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, _| window.activate_window());
        });
    }

    /// `prefill` is a draft from Drafts, or a mail back from Undo send.
    pub fn open_compose_with(
        &mut self,
        kind: ComposeKind,
        prefill: Option<(Draft, Option<DraftRef>)>,
        cx: &mut Context<Self>,
    ) {
        self.open_compose_full(kind, prefill, None, None, cx);
    }

    /// Same, but written from `account` (a mail of the outbox back for a fix).
    pub(crate) fn open_compose_from(
        &mut self,
        account: String,
        kind: ComposeKind,
        prefill: Option<(Draft, Option<DraftRef>)>,
        cx: &mut Context<Self>,
    ) {
        self.open_compose_full(kind, prefill, None, Some(account), cx);
    }

    /// A reply with a text on top already (from the assistant): subject, signature and
    /// the quoted mail like a normal reply.
    pub fn open_reply_with_text(
        &mut self,
        kind: ComposeKind,
        html: String,
        cx: &mut Context<Self>,
    ) {
        self.open_compose_full(kind, None, Some(html), None, cx);
    }

    /// The address of an account and its other From addresses.
    pub(super) fn from_choices(&self, from: &str) -> (String, Vec<String>) {
        let me = if from == self.active_id {
            // the main account also before its session is there (offline, demo)
            let saved = (from == crate::accounts::PRIMARY)
                .then(|| self.settings.general.account.clone())
                .flatten();
            self.account
                .as_ref()
                .map(|(_, a)| a.clone())
                .or(saved)
                .unwrap_or_default()
        } else {
            self.others
                .iter()
                .find(|o| o.id == from)
                .map(|o| o.address.clone())
                .unwrap_or_default()
        };
        // only over smtp (imap, pop3, Gmail): outlook sends from the mailbox itself
        let senders = if self.is_local_account(from) {
            self.settings.mail.send_from.get(from).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        (me, senders)
    }

    fn open_compose_full(
        &mut self,
        kind: ComposeKind,
        prefill: Option<(Draft, Option<DraftRef>)>,
        intro: Option<String>,
        from: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // the automatic Cc/Bcc: a new mail, reply or forward (also one with people in it
        // already, like mailto), not a saved draft or a mail back from the outbox
        let auto = from.is_none() && prefill.as_ref().is_none_or(|(_, r)| r.is_none());
        // the account it is written from, the open one when nothing else is said
        let from = from
            .filter(|a| a == &self.active_id || self.others.iter().any(|o| &o.id == a))
            .unwrap_or_else(|| self.active_id.clone());
        // the open account first, then the account the mail is answered from: a mail of
        // an other account in the folder pane is not in the open store, the reply came
        // without subject and without the quote
        let stores: Vec<_> = std::iter::once(self.store.clone())
            .chain(
                self.store_for(&from)
                    .filter(|s| !std::sync::Arc::ptr_eq(s, &self.store)),
            )
            .collect();
        let original = match &kind {
            ComposeKind::New => None,
            ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) | ComposeKind::Forward(id) => self
                .visible_messages()
                .iter()
                .find(|m| &m.id == id)
                .cloned()
                // the mail open in the reader, also when its list is an other one
                .or_else(|| self.selected().filter(|m| &m.id == id).cloned())
                .or_else(|| {
                    stores
                        .iter()
                        .find_map(|st| st.lock().ok().and_then(|s| s.message(id).ok().flatten()))
                }),
        };
        // the text the reader has open first: it is not always in the cache (the demo,
        // a mail that was never kept offline), and then the reply had no quote at all
        let quoted_body = original.as_ref().and_then(|m| {
            self.body.clone().filter(|b| b.id == m.id).or_else(|| {
                stores
                    .iter()
                    .find_map(|st| st.lock().ok().and_then(|s| s.body(&m.id).ok().flatten()))
            })
        });
        if !matches!(kind, ComposeKind::New) && (original.is_none() || quoted_body.is_none()) {
            tracing::warn!(
                "compose: the original mail is not cached (found {}, body {}), the quote stays out",
                original.is_some(),
                quoted_body.is_some()
            );
        }
        let subject = original
            .as_ref()
            .map(|m| {
                let prefix = if matches!(kind, ComposeKind::Forward(_)) {
                    "FW: "
                } else {
                    "RE: "
                };
                let lower = m.subject.to_ascii_lowercase();
                // "FW: x" answered is "RE: FW: x", outlook does the same
                let has_prefix = if matches!(kind, ComposeKind::Forward(_)) {
                    lower.starts_with("fw:") || lower.starts_with("fwd:")
                } else {
                    lower.starts_with("re:")
                };
                if has_prefix {
                    m.subject.clone()
                } else {
                    format!("{prefix}{}", m.subject)
                }
            })
            .unwrap_or_default();
        // the signature of the account it is written from, else the general one
        let reply = !matches!(kind, ComposeKind::New);
        let signature = self
            .settings
            .mail
            .default_signature(&from, reply)
            .map(|s| s.text.clone());
        let editing = prefill.as_ref().is_some_and(|(_, r)| r.is_some());
        let (me, senders) = self.from_choices(&from);
        let original = original.map(|m| (m, quoted_body));
        // the default template of the account, not for a draft or a text that came along
        let template = if prefill.is_none() && intro.is_none() {
            self.start_template(&kind, &from, original.as_ref(), &subject, &me, cx)
        } else {
            None
        };
        let subject = template
            .as_ref()
            .and_then(|t| t.subject.clone())
            .unwrap_or(subject);
        let mail_settings = &self.settings.mail;
        let title = kind_title(&kind, editing);
        let in_window = self.settings.mail.compose_in_window;
        // signed by default per account, only with a key of its own (or its owner's)
        let pgp_default = (self.settings.pgp.signs(&from) && self.pgp_key_account(&from).is_some())
            .then_some(mail::PgpMode::Sign);
        let (smime_default, smime_book) = self.smime_compose_init(&from);
        // the quote is the opened text of a mail that was encrypted: without this it went
        // readable to Drafts by itself, and out
        let seal = original.as_ref().and_then(|(m, _)| self.sealed.get(&m.id).copied());
        let (pgp_default, smime_default) = super::smime_part::sealed_start(seal, pgp_default, smime_default);
        // the web pictures of the quote only when the reader shows them for that mail
        // (the setting or a trusted sender), never from Junk
        let web_pictures = original.as_ref().is_some_and(|(m, _)| {
            self.folder_ranks.get(&m.folder_id) != Some(&4) && self.reader_allows_remote(&m.id)
        });
        let init = ComposeInit {
            read_receipt: mail_settings.ask_read_receipt,
            embedded: !in_window,
            pgp_default,
            smime_default,
            smime_book,
            sealed: seal.is_some(),
            kind,
            original,
            time_fmt: self.settings.regional.time_format,
            prefill,
            intro,
            subject,
            signature,
            template,
            html: mail_settings.compose_html,
            signatures: mail_settings.signatures_for(&from),
            templates: mail_settings.templates_for(&from),
            categories: self.categories.clone(),
            renderer: self.renderer.clone(),
            browser: self.settings.general.browser.clone(),
            preview: self.demo && std::env::args().any(|a| a == "--demo-open=compose-preview"),
            store: self.store_for(&from).unwrap_or_else(|| self.store.clone()),
            handle: self.handle_for(&from),
            rt: self.rt.clone(),
            demo: self.demo,
            shell: cx.entity().downgrade(),
            me,
            senders,
            auto_copies: if auto {
                auto_copies::copies_for(&mail_settings.auto_copies, &from)
            } else {
                Default::default()
            },
            account: from,
            web_pictures,
            no_trackers: self.settings.privacy.block_trackers,
            emoticons: mail_settings.emoticons,
            emoji_recent: mail_settings.emoji_recent.clone(),
            local_row: self.local.opening.take(),
            name_stores: self.name_stores(),
        };
        if !in_window {
            // a tab in the main window, made in the next frame (that needs the window)
            self.pending_compose.push(init);
            self.view = crate::state::View::Mail;
            cx.notify();
            return;
        }
        // after this update: the new window draws at once and may read the shell
        let me = cx.entity().downgrade();
        let title = title.to_string();
        let system_bar = self.settings.appearance.system_title_bar;
        cx.defer(move |cx| {
            if let Err(e) = open_compose_window(title, init, system_bar, cx) {
                let _ = me.update(cx, |s, cx| {
                    s.notice = Some(tr!("Cannot open the compose window: {e}", e = e));
                    cx.notify();
                });
            }
        });
    }
}
