// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Closing a compose when something is in the way: a send that still draws its
//! pictures, or a save to Drafts that failed. The x (and Discard) must always work,
//! so these ask and then close, they never leave the window stuck.

use lang::tr;
use gpui::{Context, Window};

use super::ComposeView;

impl ComposeView {
    /// The send that waits for its pictures stops, its result is dropped.
    pub(super) fn stop_send(&mut self) {
        self.send_gen += 1;
        self.sending = false;
        self.baked = None;
        self.busy = false;
        self.status = Some(tr!("Send stopped").into());
    }

    /// The x during a send: stop it (the mail stays open) or let it go on.
    pub(super) fn ask_stop_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = tr!("Stop sending?");
        let question = tr!("This mail is still being prepared to send. Stop the send and keep the mail open?");
        let me = cx.entity().downgrade();
        if self.embedded {
            if let Some(shell) = self.shell.upgrade() {
                shell.update(cx, |s, cx| {
                    s.ask(
                        title,
                        question,
                        tr!("Stop sending"),
                        true,
                        move |_, cx| {
                            let _ = me.update(cx, |v, cx| {
                                if v.sending {
                                    v.stop_send();
                                    cx.notify();
                                }
                            });
                        },
                        cx,
                    )
                });
            }
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            title,
            Some(question),
            &[tr!("Stop sending"), tr!("Go on")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update(cx, |v, cx| {
                    if v.sending {
                        v.stop_send();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// The mail can not be saved (no session, the server said no): ask to close
    /// anyway. Keep open is the safe choice, the text stays on screen.
    pub(super) fn ask_close_unsaved(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = tr!("Close without saving?");
        let text = format!("{why}\n\n{}", tr!("If you close it now, what you wrote is lost."));
        let me = cx.entity().downgrade();
        if self.embedded {
            if let Some(shell) = self.shell.upgrade() {
                shell.update(cx, |s, cx| {
                    s.ask(
                        title,
                        text,
                        tr!("Close anyway"),
                        true,
                        move |_, cx| {
                            let _ = me.update(cx, |v, cx| v.force_close(None, cx));
                        },
                        cx,
                    )
                });
            }
            cx.notify();
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            title,
            Some(&text),
            &[tr!("Close anyway"), tr!("Keep open")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update_in(cx, |v, window, cx| v.force_close(Some(window), cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// Close without saving, the autosave stops first.
    pub(super) fn force_close(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self._autosave = None;
        self.close_after_save = false;
        match window {
            Some(window) => self.close_view(window, cx),
            None => self.close_tab(cx),
        }
    }
}
