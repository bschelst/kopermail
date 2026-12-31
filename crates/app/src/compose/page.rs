// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The page of a new mail: fields, text and bars.

use lang::tr;
use super::*;

impl Render for ComposeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::lock::is_locked(&self.shell, cx) {
            // nobody is there, so the microphone closes too
            self.dictate = None;
            return crate::lock::locked_window(&crate::theme::palette(cx));
        }
        self.track_focus(window, cx);
        self.flush_uploads(window, cx);
        self.page_follow(cx);
        // timed from the key or click to the frame that shows it
        gpui::div()
            .size_full()
            .capture_any_mouse_down(|_, _, _| crate::perf::mark("click"))
            .on_action(cx.listener(|v, _: &crate::editor::InsertLink, window, cx| {
                v.toggle_link_box(window, cx)
            }))
            .child(self.render_main(window, cx))
            .child(crate::perf::probe())
            .into_any_element()
    }
}

impl ComposeView {
    fn link_row(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        if !self.show_link_input {
            return h_flex();
        }
        h_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.muted).child(tr!("Link")))
            .child(div().flex_1().child(Input::new(&self.link_url).small()))
            .child(div().w(crate::theme::spx(180.)).child(Input::new(&self.link_name).small()))
            .child(
                Button::new("link-add")
                    .label(tr!("Add"))
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, window, cx| v.add_link(window, cx))),
            )
    }

    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // the compose ribbon is short, it only loses its labels in a really small window
        crate::ribbon::set_compact(f32::from(window.viewport_size().width) < 700.);
        let p = theme::palette(cx);
        let has_files = !self.attachments.is_empty()
            || !self.links.is_empty()
            || self.has_upload_chips()
            || self.dref.as_ref().is_some_and(|r| !r.uploaded.is_empty());
        // like outlook: ribbon, send row and addresses stay, the text fills the rest of
        // the window down to the bottom and scrolls on its own
        // dark mode: a dark page too when the setting says so, only on screen
        let dark_page = p.bg.l < 0.5 && send_bar::dark_page();
        let popup =
            self.vars.auto.is_some() || self.mention.as_ref().is_some_and(|m| !m.hits.is_empty());
        self.editor.update(cx, |e, cx| {
            e.set_dark(dark_page, cx);
            e.popup_open = popup;
        });
        let typing = !self.preview_on && self.editor.read(cx).focus.is_focused(window);
        let page = div()
            .id("compose-page")
            .on_hover(cx.listener(|v, over: &bool, _, cx| {
                if !*over {
                    v.editor.update(cx, |e, cx| e.leave_link(cx));
                }
            }))
            .flex_1()
            .min_h_0()
            .mx_4()
            .mb_3()
            .bg(if dark_page {
                gpui::rgb(0x1e1e1e).into()
            } else {
                gpui::white()
            })
            .border_1()
            .border_color(if typing { p.accent } else { p.border })
            // the same line as under the address fields, so you see the cursor is here
            .when(typing, |d| d.border_b_2())
            .overflow_y_scrollbar()
            .track_scroll(&self.page.handle)
            // PgUp and PgDn: the page scrolls and the cursor goes along, like in outlook
            .on_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, _, cx| {
                let m = &ev.keystroke.modifiers;
                let key = ev.keystroke.key.as_str();
                if v.preview_on || m.control || m.alt || m.platform {
                    return;
                }
                if v.page_key(key, m.shift, cx) {
                    cx.stop_propagation();
                }
            }))
            .when(self.preview_on, |d| d.child(self.preview_panel(&p, cx)))
            .when(!self.preview_on, |d| {
                let editor = self.editor.clone();
                // a click below the text puts the cursor at its end
                d.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    editor.update(cx, |e, cx| e.focus_end(window, cx));
                    // else the main window behind it takes the focus right back
                    window.prevent_default();
                })
                .child(self.editor.clone())
            });
        let embedded = self.embedded;
        let strip = (!embedded).then(|| self.title_strip(&p, window, cx));
        let card_bg = p.surface;
        let border = p.border;
        let warm = self.emoji_warm_layer(window, cx);
        let viewers = self.viewer_layers(cx);
        let body = v_flex()
            .relative()
            .size_full()
            .bg(p.bg)
            .when(embedded, |d| d.bg(card_bg))
            // first, so everything else is drawn over it
            .children(warm)
            .child(crate::views::drag_scroll::follower(self, cx))
            .text_color(p.text)
            .group(DROP_GROUP)
            // ctrl+f (cmd+f on a mac): find in the mail, esc closes it again
            .capture_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, window, cx| {
                let m = &ev.keystroke.modifiers;
                let key = ev.keystroke.key.as_str();
                if key == "f" && m.secondary() && !m.alt && !m.shift {
                    cx.stop_propagation();
                    v.open_find(window, cx);
                } else if key == "enter" && m.secondary() && !m.alt && !m.shift {
                    // ctrl+enter sends, like in Outlook. The same way as the button, with
                    // the check for no subject and the forgotten file
                    cx.stop_propagation();
                    if !v.sending && !v.send_waiting() {
                        v.send(window, cx);
                    }
                } else if key == "escape" && v.find_typing(window, cx) {
                    cx.stop_propagation();
                    v.close_find(window, cx);
                }
            }))
            // files dragged from the file manager become attachments
            .on_drop(cx.listener(|v, paths: &gpui::ExternalPaths, _, cx| {
                v.add_files(paths.paths().to_vec(), cx);
            }))
            // mails from the list come in as .eml, the shell fetches them
            .on_drop(cx.listener(|v, d: &crate::views::drag::DraggedMails, _, cx| {
                v.drop_mails(&d.ids, cx);
            }))
            // a window of its own: the quick buttons and the title on top, like outlook
            .children(strip)
            // in a tab of the main window the ribbon is up there, with Home and View
            .when(!self.embedded, |d| d.child(self.ribbon_view(&p, cx)))
            .child(self.action_row(&p, cx))
            .children(self.send_warn_bar(&p, cx))
            .children(self.merge_bar(&p, cx))
            .children(self.missing_bar(&p, cx))
            .children(self.smime_warn_bar(&p, cx))
            .children(self.error.clone().map(|e| {
                // its own line over the whole width, a long message is readable
                div()
                    .px_4()
                    .pb_1()
                    .text_sm()
                    .text_color(p.danger)
                    .child(SharedString::from(e))
            }))
            .child(self.address_block(&p, window, cx))
            .child(
                v_flex()
                    .gap_2()
                    .px_4()
                    .py_1()
                    .when(self.show_schedule_input, |d| {
                        d.child(self.schedule_row(&p, cx))
                    })
                    .when(self.remind.show_input, |d| d.child(self.remind_row(&p, cx)))
                    .when(self.show_hyperlink, |d| d.child(self.hyperlink_row(&p, cx)))
                    .when(self.show_table_form && self.html, |d| {
                        d.child(self.table_row(&p, cx))
                    })
                    .when(self.show_link_input, |d| d.child(self.link_row(&p, cx)))
                    .children(self.find_bar(&p, cx))
                    .when(has_files, |d| d.child(self.files_row(&p, cx))),
            )
            .children(
                self.picture_bar(&p, cx)
                    .map(|bar| div().px_4().pb_1().child(bar)),
            )
            .children(self.draw_canvas(&p, cx))
            .child(
                // the text, with the AI panel at its right when that is open
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            // the autocomplete gets the arrows, Enter, Tab and Escape first
                            .capture_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, _, cx| {
                                let key = ev.keystroke.key.as_str();
                                if v.mention_key(key, cx) || crate::tvars::ui::auto_key(v, key, cx)
                                {
                                    cx.stop_propagation();
                                }
                            }))
                            .child(page)
                            .children(self.link_status(&p, cx))
                            .children(crate::tvars::ui::layer(&self.vars))
                            .children(self.mention_layer(&p, window, cx))
                            .children(self.dictate_layer(&p, cx)),
                    )
                    .children(self.ai_panel(&p, window, cx)),
            )
            .children(self.spell_lang_chip(cx))
            .children(self.card_layer(&p, cx))
            .children(
                self.card
                    .is_none()
                    .then(|| {
                        // the hover card of the to, cc and bcc names, same as in the reader
                        let place = self.hover_place(cx);
                        let shell = self.shell.clone();
                        crate::hover_card::layer(
                            &place,
                            &place,
                            |a, cx| {
                                shell
                                    .upgrade()
                                    .map(|s| crate::hover_card::known_of(s.read(cx), a))
                                    .unwrap_or_default()
                            },
                            self.shell.clone(),
                            self.scale,
                            &p,
                            cx,
                        )
                    })
                    .flatten(),
            )
            // Esc closes the contact card, also when an input has the focus
            .capture_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && v.card.is_some() {
                    v.close_card(cx);
                    cx.stop_propagation();
                } else if v.quick_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(
                cx.listener(|v, _: &gpui_kit::component::input::Escape, _, cx| {
                    if v.card.is_some() {
                        v.close_card(cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(Self::drop_hint(&p))
            .children(viewers);
        // in the main window: a card with a border on the grey, like outlook
        div()
            .size_full()
            .when(embedded, |d| d.p_3().bg(p.bg))
            .child(
                div()
                    .size_full()
                    .when(embedded, |d| {
                        d.rounded_lg()
                            .border_1()
                            .border_color(border)
                            .shadow_md()
                            .overflow_hidden()
                    })
                    .child(body),
            )
    }
}
