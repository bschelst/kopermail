// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Open a mail in its own window.

use lang::tr;
use super::*;
use crate::window_place::{self, Which};

impl Shell {
    /// Double click in the list: the mail in its own window.
    pub fn open_mail_window(&mut self, id: String, cx: &mut Context<Self>) {
        let id = self.bring_row(id, cx);
        let msg = self
            .visible_messages()
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .or_else(|| {
                self.store
                    .lock()
                    .ok()
                    .and_then(|s| s.message(&id).ok().flatten())
            });
        let Some(msg) = msg else { return };
        if msg.is_draft {
            return self.open_draft(id, cx);
        }
        self.show_mail_window(msg, None, cx);
    }

    /// The window for one mail. `preset` is a mail that is not on a server (an .eml
    /// file): its body and files are given, nothing is fetched.
    pub(crate) fn show_mail_window(
        &mut self,
        msg: MessageSummary,
        preset: Option<crate::eml_open::Preset>,
        cx: &mut Context<Self>,
    ) {
        let title: SharedString = if msg.subject.is_empty() {
            tr!("(no subject)").into()
        } else {
            msg.subject.clone().into()
        };
        let store = self.store.clone();
        // the check of the sender, a double click does not always go by the reading pane
        if preset.is_none() {
            self.look_up_invite(&msg.id, cx);
        }
        // from the archive, a .pst or the outbox: the mail can not change from there
        let read_only = crate::eml_open::is_eml(&msg.id)
            || msg.id.starts_with(pstmail::FOLDER_PREFIX)
            || self.in_pst()
            || self.in_archive()
            || self.in_local_box();
        let load_remote = (self.settings.mail.load_remote_images && !self.junk_folder(&msg.folder_id))
            || self.sender_trusted(&msg.id);
        let w = MailWindow {
            msg,
            body: None,
            drawn: None,
            attachments: Vec::new(),
            error: None,
            remote: false,
            width: std::rc::Rc::new(std::cell::Cell::new(860.)),
            demo: self.demo,
            drawn_width: 0,
            _redraw: None,
            shell: cx.entity().downgrade(),
            account: self.active_id.clone(),
            sender_failed: false,
            handle: self.handle.clone(),
            rt: self.rt.clone(),
            renderer: self.renderer.clone(),
            browser: self.settings.general.browser.clone(),
            // the same rule as the reading pane: never by itself in Junk
            load_remote,
            no_trackers: self.settings.privacy.block_trackers,
            dark: self.mail_view.dark,
            link_warned: None,
            scale: self.scale,
            time_fmt: self.settings.regional.time_format,
            _watch: None,
            sel: Sel::default(),
            focus: None,
            people_open: false,
            people_fit: Default::default(),
            files_open: false,
            pics: Default::default(),
            eml_inline: Vec::new(),
            find: Default::default(),
            text_only: false,
            mt: Default::default(),
            read_only,
            draw_round: 0,
            sel_mt: None,
            title: title.clone(),
            title_hidden: false,
        };
        let bounds = window_place::small_bounds(Which::Mail, (980., 820.), cx);
        // our own title bar like the main window and the compose window
        let options = crate::chrome::window_options(
            WindowOptions {
                window_bounds: Some(bounds),
                app_id: Some(settings::APP_NAME.into()),
                ..Default::default()
            },
            title,
            self.settings.appearance.system_title_bar,
        );
        // after this update: the new window draws at once and reads the shell (the
        // photos), inside the click on the list that is a double lease and a crash
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                // focused from the start, else PgUp/PgDn and ctrl+c went nowhere until
                // a click in the mail
                let handle = cx.focus_handle();
                window.focus(&handle, cx);
                let e: Entity<MailWindow> = cx.new(|cx| {
                    let mut w = w;
                    w.focus = Some(handle);
                    window_place::follow(Which::Mail, window, cx);
                    // a minimized window is not drawn, its title must change too
                    if let Some(shell) = w.shell.upgrade() {
                        cx.observe_in(&shell, window, |w: &mut MailWindow, _, window, cx| w.sync_title(window, cx))
                            .detach();
                    }
                    match preset {
                        Some(pre) => {
                            w.attachments = pre.files.into_iter().filter(|a| !a.inline).collect();
                            w.body = Some(pre.body);
                            w.eml_inline = pre.inline;
                            // the bytes of the .eml stay as long as this window is open
                            let id = w.msg.id.clone();
                            cx.on_release(move |w: &mut MailWindow, cx| {
                                let _ = w.shell.update(cx, |s, _| s.emls.retain(|(i, _)| *i != id));
                            })
                            .detach();
                            w.draw(cx);
                        }
                        None => w.load(store, cx),
                    }
                    // the person card of this window goes with it (views/sender.rs hover_place)
                    let place = format!("w:{}", w.msg.id);
                    cx.on_release(move |_: &mut MailWindow, _| crate::hover_card::forget(&place))
                        .detach();
                    // the main window state changes (a saved file), this window shows it
                    if let Some(shell) = w.shell.upgrade() {
                        w._watch = Some(cx.observe(&shell, |_, _, cx| cx.notify()));
                    }
                    w
                });
                e
            });
            if let Err(e) = opened {
                let _ = me.update(cx, |s, cx| {
                    s.notice = Some(tr!("Cannot open the mail window: {e}", e = e));
                    cx.notify();
                });
            }
        });
    }
}
