// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The whole window: panes, bars and what lies over them.

use super::*;

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::once("render start");
        // a search line of the AI waits for the window to go in the box
        self.apply_search_ai(window, cx);
        if self.lock.locked {
            return self.lock_screen(window, cx);
        }
        // the Outbox or Local drafts open: their list follows the lists here, they
        // change in many places (a send, a save) without a reload of the folder
        if self.in_local_box() && self.search_results.is_none() {
            let rows = self.local_box_rows();
            // not the time: an Outbox row has none of its own, it takes now
            let same = rows.len() == self.messages.len()
                && rows.iter().zip(&self.messages).all(|(a, b)| {
                    a.id == b.id && a.subject == b.subject && a.preview == b.preview && a.to == b.to
                });
            if !same {
                self.messages = rows;
            }
        }
        // every mouse move and key press counts as being there (auto lock)
        gpui::div()
            .size_full()
            .on_mouse_move(cx.listener(|this, _: &gpui::MouseMoveEvent, _, _| this.touch()))
            .on_key_down(cx.listener(|this, _: &gpui::KeyDownEvent, _, _| this.touch()))
            // timed from the key or click to the frame that shows it
            .capture_any_mouse_down(|_, _, _| crate::perf::mark("click"))
            .child({
                let main = self.render_main(window, cx);
                crate::perf::once("render built");
                main
            })
            .child(self.pane_drag_layer(cx))
            .child(crate::perf::probe())
            .into_any_element()
    }
}

impl Shell {
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // a new notice or sync outcome goes into the list behind the status bar arrow
        if self.record_status() {
            // draw again when it is due to leave the bar
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(super::super::status_log::SHOW_FOR)
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        self.sync_modal_focus(window, cx);
        self.sync_settings_focus(window, cx);
        self.note_key_pane(window, cx);
        // statistics turned off while its page was open: back to the mail
        if !self.settings.general.statistics {
            if self.view == View::Stats {
                self.view = View::Mail;
            }
            if self.settings_behind == View::Stats {
                self.settings_behind = View::Mail;
            }
        }
        let appearance = window.appearance();
        if appearance != self.system_appearance {
            // the desktop switched light/dark, follow it when the setting is System
            self.system_appearance = appearance;
            theme::apply(&self.settings.appearance, appearance, cx);
        }
        self.follow_dark(cx);
        self.scale = window.scale_factor();
        self.sync_folder_tabs();
        if self.settings.agents.panel != "button" {
            // the AI panel is always there, its question field too
            self.ensure_ai_input(window, cx);
        }
        self.take_pending_compose(window, cx);
        let big = self.settings.appearance.ribbon_big;
        crate::ribbon::set_big(big);
        // the big ribbon has room for names in its small stacks, the line has not
        let narrow = if big {
            1200.
        } else {
            crate::ribbon::COMPACT_BELOW
        };
        let width = f32::from(window.viewport_size().width);
        crate::ribbon::set_compact(width < narrow * crate::theme::text_scale());
        // the real label widths, once, the fitting of the ribbon uses them
        crate::ribbon::measure_labels(window, super::super::toolbar::RIBBON_LABELS);
        crate::ribbon::set_width(width);
        let p = theme::palette(cx);
        // the photos of the people on screen, a few at a time in the background
        let wanted: Vec<String> = match self.view {
            View::Mail => self
                .visible_messages()
                .iter()
                .take(60)
                .map(|m| m.from_address.clone())
                .collect(),
            View::People => self
                .people
                .list
                .iter()
                .take(80)
                .filter_map(|c| c.emails.first().cloned())
                .collect(),
            View::Org => self
                .org
                .view
                .iter()
                .flat_map(|v| {
                    v.managers
                        .iter()
                        .chain(std::iter::once(&v.person))
                        .chain(&v.peers)
                        .chain(&v.reports)
                        .map(|p| p.address.clone())
                })
                .take(80)
                .collect(),
            View::Calendar => self
                .cal
                .open_event()
                .map(|e| e.attendees.iter().map(|a| a.address.clone()).collect())
                .unwrap_or_default(),
            View::Settings(_) | View::Drive | View::Todo | View::Stats => Vec::new(),
        };
        self.want_photos(wanted.iter().map(String::as_str), cx);
        if matches!(self.view, View::Mail) {
            // the rows at the top of the list with an attachment: their picture
            let ids: Vec<String> = self
                .visible_messages()
                .iter()
                .take(40)
                .filter(|m| m.has_attachments && !m.is_draft)
                .map(|m| m.id.clone())
                .collect();
            self.want_thumbs(ids.iter().map(String::as_str), cx);
        }
        if matches!(self.view, View::Calendar) && !self.cal.scrolled {
            // the day starts at eight, like outlook shows it
            self.cal.scrolled = true;
            self.cal
                .scroll
                .set_offset(gpui::point(px(0.), px(-8. * crate::calendar::hour_h())));
        }
        self.want_event_text(cx);
        // with_ai sets it again when the page has the floating card
        self.ai.float_here.set(false);
        let body = match self.view {
            View::Mail => self.mail_body(&p, cx),
            View::Calendar => self.calendar_body(&p, cx),
            View::People => self.people_body(&p, cx),
            View::Org => self.org_body(&p, cx),
            View::Drive => self.drive_body(&p, cx),
            View::Todo => self.todo_body(&p, cx),
            View::Stats => self.stats_body(&p, cx),
            // the settings are a popup now: behind it what was on screen
            View::Settings(_) => match self.settings_behind {
                View::Calendar => self.calendar_body(&p, cx),
                View::People => self.people_body(&p, cx),
                View::Org => self.org_body(&p, cx),
                View::Drive => self.drive_body(&p, cx),
                View::Todo => self.todo_body(&p, cx),
                View::Stats => self.stats_body(&p, cx),
                _ => self.mail_body(&p, cx),
            },
        };
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .child(self.rail(&p, cx))
            // a flex column, else the flex_1 of the mail view has no height to fill
            .child(v_flex().flex_1().min_w_0().h_full().child(body));
        v_flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(self.settings.appearance.font_size))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &NewMail, _, cx| this.open_compose(ComposeKind::New, cx)),
            )
            .on_action(cx.listener(|this, _: &Reply, _, cx| {
                if let Some(k) = this.reply_kind(ComposeKind::Reply) {
                    this.open_compose(k, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ReplyAll, _, cx| {
                if let Some(k) = this.reply_kind(ComposeKind::ReplyAll) {
                    this.open_compose(k, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Forward, _, cx| {
                if let Some(k) = this.reply_kind(ComposeKind::Forward) {
                    this.open_compose(k, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Delete, _, cx| this.delete_key(false, cx)))
            .on_action(
                cx.listener(|this, _: &DeletePermanently, _, cx| this.delete_key(true, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleRead, _, cx| this.mail_key(cx, |s, cx| s.toggle_read_targets(cx))))
            .on_action(cx.listener(|this, _: &MarkUnread, _, cx| this.mail_key(cx, |s, cx| s.mark_unread_targets(cx))))
            .on_action(cx.listener(|this, _: &MoveToFolder, window, cx| {
                this.mail_key(cx, |s, cx| s.open_move_jump(window, cx))
            }))
            .on_action(cx.listener(|this, _: &RowMenu, window, cx| {
                this.mail_key(cx, |s, _| s.row_menu_by_key(window))
            }))
            .on_action(cx.listener(|this, _: &ToggleFlag, _, cx| this.mail_key(cx, |s, cx| s.toggle_flag_targets(cx))))
            .on_action(
                cx.listener(|this, _: &Archive, _, cx| {
                    this.mail_key(cx, |s, cx| s.move_targets(MoveTarget::Archive, cx))
                }),
            )
            .on_action(cx.listener(|this, _: &NextMessage, _, cx| this.step_page(1, cx)))
            .on_action(cx.listener(|this, _: &PrevMessage, _, cx| this.step_page(-1, cx)))
            .on_action(cx.listener(|this, _: &PickNext, window, cx| this.pick_by_key(1, window, cx)))
            .on_action(cx.listener(|this, _: &PickPrev, window, cx| this.pick_by_key(-1, window, cx)))
            .on_action(cx.listener(|this, _: &SyncNow, _, cx| this.start_sync(Duration::ZERO, cx)))
            .on_action(cx.listener(|this, _: &FindInMail, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &CopyMailText, window, cx| {
                // text selected in a text view (event panel, subject, the AI answer) goes
                // first, Ctrl+C only knew the drawn mail and copied nothing of those
                let picked = gpui_kit::base::TextSelection::selected_text(window, cx);
                if !picked.trim().is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(picked));
                    this.notice = Some("Copied".into());
                    cx.notify();
                    return;
                }
                this.copy_mail_text(cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectAllMailText, _, cx| this.select_all_mail_text(cx)),
            )
            .on_action(cx.listener(|this, _: &PrintMail, _, cx| {
                this.print_shortcut(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Module1, w, cx| this.go_module_nr(0, w, cx)))
            .on_action(cx.listener(|this, _: &Module2, w, cx| this.go_module_nr(1, w, cx)))
            .on_action(cx.listener(|this, _: &Module3, w, cx| this.go_module_nr(2, w, cx)))
            .on_action(cx.listener(|this, _: &Module4, w, cx| this.go_module_nr(3, w, cx)))
            .on_action(cx.listener(|this, _: &Module5, w, cx| this.go_module_nr(4, w, cx)))
            .on_action(cx.listener(|this, _: &Module6, w, cx| this.go_module_nr(5, w, cx)))
            .on_action(cx.listener(|this, _: &Module7, w, cx| this.go_module_nr(6, w, cx)))
            // f1: the help with the list of keys
            .on_action(cx.listener(|this, _: &ShowShortcuts, w, cx| {
                this.open_section(crate::settings::Section::Help, w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.jump_to_search(window, cx)))
            .on_action(cx.listener(|this, _: &QuickJump, window, cx| this.open_jump(window, cx)))
            // account groups, no keys out of the box: a user can give them one
            .on_action(cx.listener(|this, _: &GroupAll, _, cx| this.choose_group(None, cx)))
            .on_action(cx.listener(|this, _: &GroupNext, _, cx| this.step_group(true, cx)))
            .on_action(cx.listener(|this, _: &GroupPrev, _, cx| this.step_group(false, cx)))
            .on_action(cx.listener(|this, _: &Group1, _, cx| this.choose_group_nr(0, cx)))
            .on_action(cx.listener(|this, _: &Group2, _, cx| this.choose_group_nr(1, cx)))
            .on_action(cx.listener(|this, _: &Group3, _, cx| this.choose_group_nr(2, cx)))
            .on_action(cx.listener(|this, _: &Group4, _, cx| this.choose_group_nr(3, cx)))
            .on_action(cx.listener(|this, _: &Group5, _, cx| this.choose_group_nr(4, cx)))
            // the mail tabs: only with the strip there and no text field in the focus,
            // else the key goes further
            .on_action(cx.listener(|this, _: &CloseMailTab, window, cx| {
                if !this.mail_tab_keys_free(window, cx) {
                    cx.propagate();
                    return;
                }
                this.close_mail_tab(this.mail_tabs.active_index(), cx);
            }))
            .on_action(cx.listener(|this, _: &NextMailTab, window, cx| {
                if !this.mail_tab_keys_free(window, cx) {
                    cx.propagate();
                    return;
                }
                this.step_mail_tab(true, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevMailTab, window, cx| {
                if !this.mail_tab_keys_free(window, cx) {
                    cx.propagate();
                    return;
                }
                this.step_mail_tab(false, cx);
            }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    // the picked mails go, the open one stays open. Not when a field, a
                    // panel or a popup over the list had the key
                    if !this.selection.is_empty() && this.can_unpick_by_key(window, cx) {
                        this.selection.clear();
                        cx.notify();
                        return;
                    }
                    this.escape_pressed(cx);
                }
                // the page keys scroll the open mail or the calendar, but never when a
                // text field has the focus (its Home and End would be gone)
                let m = &ev.keystroke.modifiers;
                let free = window.focused(cx).is_none() || this.focus.is_focused(window);
                let plain = !(m.control || m.alt || m.shift || m.platform);
                // the page keys in the AI panel scroll its text, a field in it keeps them
                if plain && this.ai_text_has_keys(window, cx) {
                    let s = this.ai.scroll.clone();
                    if super::super::find::page_scroll(&s, ev.keystroke.key.as_str(), cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                if m.shift && !(m.control || m.alt || m.platform) {
                    if this.pick_page_key(ev.keystroke.key.as_str(), window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                if !free || m.control || m.alt || m.platform {
                    return;
                }
                let key = ev.keystroke.key.as_str();
                // like a double click on the row
                if key == "enter" && !ev.is_held && this.keys_on_list && this.can_pick_by_key(window, cx) {
                    if let Some(id) = this.selected_message.clone() {
                        this.open_mail_window(id, cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                let done = match this.view {
                    crate::state::View::Mail if this.thread_has_keys() => this.thread_page_key(key, cx),
                    crate::state::View::Mail if !this.keys_on_list && this.mail_in_view() => {
                        this.reader_key(key, cx)
                    }
                    // the list has the focus (a click in it): a page of mails further, like
                    // outlook, and not the open mail. A click in the mail gives them back
                    // behind a mail being written the list is not on screen, nothing moves
                    crate::state::View::Mail if this.compose_active.is_none() => {
                        this.list_page_key(key, cx)
                    }
                    crate::state::View::Calendar => {
                        let s = this.cal.scroll.clone();
                        super::super::find::page_scroll(&s, key, cx)
                    }
                    _ => false,
                };
                if done {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .child(self.top_bar(&p, window, cx))
            // which account the sign-in window is for
            .children(self.sign_in_banner(&p, cx))
            .child(body)
            .child(self.status_bar(&p, cx))
            // the floating AI card over the whole window, under the popups
            .children(self.ai_float_layer(&p, cx))
            .children(self.settings_overlay(&p, window.viewport_size(), cx))
            .children(self.template_preview_layer(&p, cx))
            .children(self.meeting_overlay(&p, cx))
            .children(self.outbox_panel_layer(&p, cx))
            .children(self.local_drafts_panel_layer(&p, cx))
            // the bell popup over all of it, a click outside closes it
            .children(self.bell_panel_view(&p, cx))
            // while an operator is typed its hints, else people and meetings
            .children(
                self.search_help_panel(&p, cx)
                    .or_else(|| self.search_hint_panel(&p, window, cx))
                    .or_else(|| self.global_panel(&p, window, cx)),
            )
            .children(self.toast_layer(&p, cx))
            .children(self.invite_popup_layer(&p, cx))
            .children(self.onboarding_layer(&p, cx))
            .children(self.search_folder_dialog_layer(&p, cx))
            .children(self.pst_dialog_layer(&p, cx))
            .children(self.jump_layer(&p, window, cx))
            .children(self.mbox_card_layer(&p, cx))
            .children(self.mail_import_layer(&p, cx))
            .children(self.dialog_layer(&p, cx))
            .children(self.viewer_layer(cx))
            .children(self.doc_viewer_layer(cx))
            .map(|d| {
                // all of it is built now, so it is known if the AI panel is there
                self.free_lost_ai_focus(window, cx);
                d
            })
    }
}
