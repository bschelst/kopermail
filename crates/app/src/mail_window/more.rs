// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The ... of a mail window: what the ... of the reading pane has and the ribbon of
//! this window misses. Translate, read, flag, plain text, forward as attachment, rule.

use lang::tr;
use super::*;
use crate::translate_api;
use crate::translate_view::Mt;

/// The translation of the mail of this window, like the one of the reading pane.
#[derive(Default)]
pub(super) struct WinMt {
    state: Mt,
    /// the translation is shown, off: the mail itself
    showing: bool,
    /// a answer of a older click is dropped
    round: u64,
    /// why there is no translation (no key, no text, the service said no)
    note: Option<String>,
}

impl MailWindow {
    /// Something on the main window for the mail of this window: its account opens
    /// first. False when that account is gone.
    fn on_shell<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Shell, String, &mut Context<Shell>) -> R,
    ) -> Option<R> {
        let (mid, account) = (self.msg.id.clone(), self.account.clone());
        self.shell
            .update(cx, |s, cx| {
                let out = s.back_to_account(&account, cx).then(|| f(s, mid, cx));
                cx.notify();
                out
            })
            .ok()
            .flatten()
    }

    /// The mail as the list has it now: read or flagged can have changed there since
    /// this window opened.
    fn now_in_list(s: &Shell, id: &str) -> Option<outlook_core::MessageSummary> {
        s.visible_messages().iter().find(|m| m.id == id).cloned()
    }

    fn toggle_read(&mut self, cx: &mut Context<Self>) {
        let mine = self.msg.is_read;
        let done = self.on_shell(cx, move |s, id, cx| {
            let read = !Self::now_in_list(s, &id).map_or(mine, |m| m.is_read);
            s.set_read_now(&id, read, cx);
            read
        });
        if let Some(read) = done {
            self.msg.is_read = read;
            cx.notify();
        }
    }

    fn toggle_flag(&mut self, cx: &mut Context<Self>) {
        let mine = self.msg.flagged;
        let done = self.on_shell(cx, move |s, id, cx| {
            let flag = !Self::now_in_list(s, &id).map_or(mine, |m| m.flagged);
            s.set_flagged_now(&id, flag, cx);
            flag
        });
        if let Some(flag) = done {
            self.msg.flagged = flag;
            cx.notify();
        }
    }

    /// The mail drawn again, as plain text or with its formatting. A translation on
    /// screen goes away, else the click shows nothing.
    fn toggle_plain(&mut self, cx: &mut Context<Self>) {
        self.mt.showing = false;
        self.text_only = !self.text_only;
        self.draw(cx);
        cx.notify();
    }

    fn forward_attached(&mut self, cx: &mut Context<Self>) {
        self.on_shell(cx, |s, id, cx| s.forward_as_attachment(id, cx));
    }

    /// The Rules page is in the main window: that one comes to the front with a new
    /// rule from this mail.
    fn create_rule(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (m, account) = (self.msg.clone(), self.account.clone());
        // in the tray it has no window, this makes one
        crate::show_main_window(&shell, cx);
        let handle = shell.read(cx).main_window;
        let opened = handle.update(cx, |_, window, cx| {
            window.activate_window();
            shell.update(cx, |s, cx| {
                if s.back_to_account(&account, cx) {
                    s.create_rule_from_mail(&m, window, cx);
                }
                cx.notify();
            });
        });
        if opened.is_err() {
            self.error = Some(tr!("The main window did not open, the rule is not made").into());
            cx.notify();
        }
    }

    fn mt_fail(&mut self, why: String, cx: &mut Context<Self>) {
        self.mt.note = Some(why);
        cx.notify();
    }

    /// Translate: the text of this mail to the service of Settings > Translate, only
    /// after this click. The key comes out of the keyring now and is not kept.
    fn translate(&mut self, cx: &mut Context<Self>) {
        if matches!(self.mt.state, Mt::Busy { .. }) {
            return;
        }
        if self.demo {
            return self.mt_fail(tr!("Demo mode: nothing is sent to a translation service").into(), cx);
        }
        let Some(b) = self.body.as_ref() else {
            return self.mt_fail(tr!("The mail is not loaded yet").into(), cx);
        };
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (service, into) = {
            let s = shell.read(cx);
            (s.mt_service(), s.mt_target())
        };
        let service = match service {
            Ok(s) => s,
            Err(e) => return self.mt_fail(e, cx),
        };
        // the one we have, when service and language are still the same in Settings
        if let Mt::Done { into: was, by, .. } = &self.mt.state
            && *was == into
            && *by == service.name()
        {
            self.mt.showing = true;
            self.mt.note = None;
            return cx.notify();
        }
        let (text, cut) = translate_api::cap_text(&b.text);
        if text.trim().is_empty() {
            return self.mt_fail(tr!("This mail has no text to translate").into(), cx);
        }
        let text = text.to_owned();
        let by = service.name();
        self.mt.round = self.mt.round.wrapping_add(1);
        let round = self.mt.round;
        self.mt.state = Mt::Busy { by };
        self.mt.showing = true;
        self.mt.note = None;
        cx.notify();
        let job = self
            .rt
            .spawn(translate_api::translate(service, text, into.clone()));
        cx.spawn(async move |this, cx| {
            let out = job
                .await
                .map_err(|_| tr!("the translation stopped").to_owned())
                .and_then(|r| r);
            let _ = this.update(cx, |w, cx| {
                if w.mt.round != round {
                    return;
                }
                match out {
                    Ok(t) => {
                        w.mt.state = Mt::Done {
                            text: t.text.into(),
                            cut,
                            from: t.from,
                            into,
                            by,
                        };
                    }
                    Err(e) => {
                        tracing::info!("translate: {e}");
                        w.mt.state = Mt::Idle;
                        w.mt.showing = false;
                        w.mt.note = Some(tr!("Not translated: {e}", e = e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_original(&mut self, cx: &mut Context<Self>) {
        self.mt.showing = false;
        cx.notify();
    }

    /// The ... button: the same as the ... of the reading pane, without what the
    /// ribbon of this window already has.
    pub(super) fn more_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let this = cx.entity().downgrade();
        // .eml, .pst, archive, outbox: no read, flag, forward or rule
        let on_server = !self.read_only;
        let ready = self
            .shell
            .upgrade()
            .is_some_and(|s| s.read(cx).mt_ready());
        let mt = ready.then(|| {
            if matches!(self.mt.state, Mt::Done { .. }) && !self.mt.showing {
                tr!("Show translation")
            } else {
                tr!("Translate")
            }
        });
        let read = if self.msg.is_read { tr!("Mark as unread") } else { tr!("Mark as read") };
        let flag = if self.msg.flagged { tr!("Clear flag") } else { tr!("Flag") };
        let plain = if self.text_only { tr!("Show formatted") } else { tr!("Show as plain text") };
        ribbon::button("w-more", IconName::Ellipsis, tr!("More"))
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, icon: IconName, f: fn(&mut MailWindow, &mut Context<MailWindow>)| {
                    let t = this.clone();
                    PopupMenuItem::new(label).icon(icon).on_click(move |_, _, cx| {
                        let _ = t.update(cx, |w, cx| f(w, cx));
                    })
                };
                let mut menu = menu;
                if let Some(label) = mt {
                    menu = menu
                        .item(item(label, IconName::Languages, |w, cx| w.translate(cx)))
                        .separator();
                }
                if on_server {
                    menu = menu
                        .item(item(read, IconName::MailOpen, |w, cx| w.toggle_read(cx)))
                        .item(item(flag, IconName::Flag, |w, cx| w.toggle_flag(cx)))
                        .separator();
                }
                menu = menu.item(item(plain, IconName::FileText, |w, cx| w.toggle_plain(cx)));
                if on_server {
                    menu = menu
                        .separator()
                        .item(item(tr!("Forward as attachment"), IconName::Paperclip, |w, cx| {
                            w.forward_attached(cx)
                        }))
                        .item(item(tr!("Create rule..."), IconName::ListFilter, |w, cx| {
                            w.create_rule(cx)
                        }));
                }
                menu
            })
            .into_any_element()
    }

    /// Why there is no translation, in the window self (it has no status line).
    pub(super) fn mt_note(&self, p: &Palette) -> Option<gpui::AnyElement> {
        let note = self.mt.note.clone()?;
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .text_sm()
                .text_color(p.muted)
                .child(IconName::Languages)
                .child(SharedString::from(note))
                .into_any_element(),
        )
    }

    /// The mail, or its translation in the place of it (while busy above it).
    pub(super) fn mail_or_translation(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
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
                .child(div().flex_1().min_w(crate::theme::spx(160.)).text_color(p.muted).child(text))
        };
        if !self.mt.showing {
            return self.page(p, cx);
        }
        match &self.mt.state {
            Mt::Idle => self.page(p, cx),
            Mt::Busy { by } => v_flex()
                .gap_2()
                .child(line(tr!("Translating with {by}...", by = by)))
                .child(self.page(p, cx))
                .into_any_element(),
            Mt::Done { text, cut, from, into, by } => {
                let head = line(crate::views::translated::mt_title(from.as_deref(), into, by)).child(
                    Button::new("w-mt-original")
                        .label(tr!("Show original"))
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|w, _, _, cx| w.show_original(cx))),
                );
                v_flex()
                    .gap_2()
                    .child(head)
                    .child(
                        div()
                            .line_height(gpui::relative(1.55))
                            .child(crate::views::plain_select::plain_view("w-mt-body", text)),
                    )
                    .when(*cut, |c| {
                        c.child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(tr!("Translated the first part, the mail is longer.")),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    /// "Translate selection" of the right click: the selected text, in a card at `at`.
    pub(super) fn translate_selection(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some(text) = self.selected_text() else {
            return;
        };
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (service, into) = {
            let s = shell.read(cx);
            (s.mt_service(), s.mt_target())
        };
        let (demo, rt) = (self.demo, self.rt.clone());
        crate::sel_translate::run(self, |w| &mut w.sel_mt, at, &text, service, into, demo, &rt, cx);
    }

    /// The card of the translated selection, when there is one.
    pub(super) fn sel_mt_card(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        crate::sel_translate::card(self, |w| &w.sel_mt, |w| &mut w.sel_mt, p, cx)
    }

    /// Translate shows in the right click menu: a service set and text selected.
    pub(super) fn can_translate_selection(&self, cx: &gpui::App) -> bool {
        self.selected_text().is_some() && self.shell.upgrade().is_some_and(|s| s.read(cx).mt_ready())
    }
}
