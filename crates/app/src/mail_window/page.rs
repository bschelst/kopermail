// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the window of one mail shows.

use lang::tr;
use super::*;

impl MailWindow {
    pub(super) fn page(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some((img, m)) = &self.drawn else {
            return match &self.body {
                // the text until the picture is there: wrapped to the window, never wider
                Some(b) => div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(SharedString::from(b.text.clone()))
                    .into_any_element(),
                None => crate::ui::busy(tr!("Loading the message..."), p).into_any_element(),
            };
        };
        let (w, h) = (m.width as f32, m.height as f32);
        let mut page = div()
            .relative()
            .overflow_hidden()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .bg(crate::mail_view::page_color(self.dark, false))
            .border_1()
            .border_color(p.border)
            .child(gpui::img(img.clone()).size_full())
            .child({
                let o = self.pics.origin.clone();
                gpui::canvas(move |b, _, _| o.set(Some(b.origin)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
            })
            .child(crate::views::selection::layer(
                std::sync::Arc::new(m.text.clone()),
                self.sel.pts,
                self.sel.fixed,
                self.sel.cell.clone(),
                self.sel.clicks,
            ));
        // the hits of find, under the links so those still click
        page = page.children(self.find_overlay(cx));
        // the hand over the pictures, before the links so these stay on top
        page = page.children(self.picture_hands(w, h));
        for (i, l) in m.links.iter().enumerate() {
            let (x0, y0) = (l.x.clamp(0., w), l.y.clamp(0., h));
            let (x1, y1) = ((l.x + l.w).clamp(0., w), (l.y + l.h).clamp(0., h));
            if x1 - x0 < 1. || y1 - y0 < 1. {
                continue;
            }
            let url = l.url.clone();
            // the hover says where it really goes, a click opens it as it came
            let tip = SharedString::from(crate::views::link_unwrap::unwrap(&url).0);
            page = page.child(
                div()
                    .id(("win-link", i))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .absolute()
                    .left(px(x0))
                    .top(px(y0))
                    .w(px(x1 - x0))
                    .h(px(y1 - y0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |w, _, _, cx| {
                        // the end of a text selection is no click on the link
                        if w.sel.dragged {
                            return;
                        }
                        let u = url.clone();
                        let html = w.body.as_ref().and_then(|b| b.html.clone());
                        let warn = w
                            .shell
                            .upgrade()
                            .and_then(|s| s.read(cx).link_mismatch(&u, html.as_deref()));
                        let same = w.link_warned.as_ref().filter(|(l, _, _)| *l == u);
                        // the second click of a double click is too fast to have read it
                        if same.is_some_and(|(_, _, at)| at.elapsed() < WARN_READ) {
                            return;
                        }
                        let again = same.is_some();
                        if let (Some((shown, real)), false) = (warn, again) {
                            let text = tr!(
                                "This link says {shown} but opens {real}. Click it again to open it anyway.", shown = shown, real = real);
                            w.link_warned = Some((u, text, std::time::Instant::now()));
                            cx.notify();
                            return;
                        }
                        w.link_warned = None;
                        let _ = w.shell.update(cx, |s, cx| s.open_link(&u, cx));
                        cx.notify();
                    })),
            );
        }
        let this = cx.entity().downgrade();
        let page = page
            .id("win-picture")
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|w, ev: &gpui::MouseDownEvent, window, cx| {
                    // a click on a picture shows it big, a link over it wins
                    if ev.click_count == 1 && w.picture_click(ev.position, window, cx) {
                        return;
                    }
                    // shift+click extends the last selection
                    let start = w.sel.auto.press(&w.sel.scroll, ev.position, ev.modifiers.shift);
                    (w.sel.pts, w.sel.fixed, w.sel.start) = (Some((start, ev.position)), None, Some(start));
                    w.sel.clicks = ev.click_count;
                    w.sel.dragged = ev.click_count >= 2 || start != ev.position;
                    if let Some(f) = &w.focus {
                        window.focus(f, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|w, ev: &gpui::MouseMoveEvent, _, cx| {
                let Some(start) = w.sel.start else {
                    return;
                };
                if ev.pressed_button != Some(gpui::MouseButton::Left) {
                    w.sel.start = None;
                    return;
                }
                let moved = f32::from((ev.position.x - start.x).abs())
                    + f32::from((ev.position.y - start.y).abs());
                if moved > 4. {
                    w.sel.dragged = true;
                }
                w.sel.pts = Some((start, ev.position));
                cx.notify();
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|w, _, _, cx| {
                    w.sel.start = None;
                    w.sel.fixed = if w.sel.dragged {
                        w.sel.cell.get()
                    } else {
                        None
                    };
                    if !w.sel.dragged {
                        w.sel.cell.set(None);
                    }
                    w.sel.pts = None;
                    cx.notify();
                }),
            )
            .context_menu(move |menu, window, cx| {
                let (a, b, t) = (this.clone(), this.clone(), this.clone());
                // selected text and a service set: its translation in a card at the mouse
                let at = window.mouse_position();
                let can_mt = this.upgrade().is_some_and(|w| w.read(cx).can_translate_selection(cx));
                let menu = if can_mt {
                    menu.item(
                        gpui_kit::component::menu::PopupMenuItem::new(tr!("Translate selection"))
                            .icon(IconName::Languages)
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |w, cx| w.translate_selection(at, cx));
                            }),
                    )
                    .separator()
                } else {
                    menu
                };
                menu.item(
                    gpui_kit::component::menu::PopupMenuItem::new(tr!("Copy"))
                        .icon(IconName::Copy)
                        .on_click(move |_, _, cx| {
                            let _ = a.update(cx, |w, cx| w.copy(cx));
                        }),
                )
                .item(
                    gpui_kit::component::menu::PopupMenuItem::new(tr!("Select all")).icon(IconName::MousePointerClick).on_click(
                        move |_, _, cx| {
                            let _ = b.update(cx, |w, cx| w.select_all(cx));
                        },
                    ),
                )
            });
        div()
            .id("win-page")
            .w_full()
            // a scroll down must stay down, not slide the mail sideways
            .restrict_scroll_to_axis()
            .overflow_x_scrollbar()
            .child(page)
            .into_any_element()
    }

    pub(super) fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        self.scale = window.scale_factor();
        // the room for the mail: the window less the padding of the content (px_8 on both
        // sides). Measured inside the scroll area it only ever got smaller, never wider.
        let room = f32::from(window.viewport_size().width) - CONTENT_PAD;
        if room > 0. {
            self.width.set(room);
        }
        self.redraw_if_resized(cx);
        let m = self.msg.clone();
        let actions = ribbon::strip(&p)
            .child(ribbon::group(
                vec![
                    self.act(
                        "w-reply",
                        IconName::Reply,
                        tr!("Reply"),
                        cx,
                        |s, id, _, cx| s.open_compose_front(ComposeKind::Reply(id), cx),
                        false,
                    ),
                    self.act(
                        "w-reply-all",
                        IconName::ReplyAll,
                        tr!("Reply all"),
                        cx,
                        |s, id, _, cx| s.open_compose_front(ComposeKind::ReplyAll(id), cx),
                        false,
                    ),
                    self.act(
                        "w-forward",
                        IconName::Forward,
                        tr!("Forward"),
                        cx,
                        |s, id, _, cx| s.open_compose_front(ComposeKind::Forward(id), cx),
                        false,
                    ),
                ],
                &p,
            ))
            .child(ribbon::group(
                vec![
                    self.act(
                        "w-delete",
                        IconName::Trash,
                        tr!("Delete"),
                        cx,
                        // closes the window it self, in Deleted Items only after the yes
                        |s, id, reader, cx| s.delete_from_window(id, reader, cx),
                        false,
                    ),
                    self.act(
                        "w-archive",
                        IconName::Archive,
                        tr!("Archive"),
                        cx,
                        |s, id, _, cx| s.remove_message_id(id, Some(MoveTarget::Archive), cx),
                        true,
                    ),
                    self.act(
                        "w-junk",
                        IconName::ShieldAlert,
                        tr!("Junk"),
                        cx,
                        |s, id, _, cx| s.remove_message_id(id, Some(MoveTarget::Junk), cx),
                        true,
                    ),
                ],
                &p,
            ))
            .child(ribbon::group(
                vec![
                    ribbon::button("w-print", IconName::Printer, tr!("Print"))
                        .on_click(cx.listener(|w, _, _, cx| w.print(false, cx)))
                        .into_any_element(),
                    ribbon::button("w-pdf", IconName::Download, tr!("Save as PDF..."))
                        .on_click(cx.listener(|w, _, _, cx| w.print(true, cx)))
                        .into_any_element(),
                ],
                &p,
            ))
            .child(ribbon::group(
                vec![
                    ribbon::button("w-find", IconName::Search, tr!("Find"))
                        .on_click(cx.listener(|w, _, window, cx| w.open_find(window, cx)))
                        .into_any_element(),
                    // the rest of the ... of the reading pane: translate, read, flag, ...
                    self.more_button(cx),
                ],
                &p,
            ));
        let from = self
            .body
            .as_ref()
            .map(|b| b.from.clone())
            .filter(|f| !f.is_empty())
            .unwrap_or(m.from.clone());
        let header = v_flex()
            .gap_1()
            .pb_3()
            .border_b_1()
            .border_color(p.border)
            // two lines at most like the reading pane, all of it in the tooltip (and
            // the title bar)
            .child(
                div()
                    .id("w-subject")
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .tooltip({
                        let tip = SharedString::from(m.subject.clone());
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        }
                    })
                    // selectable like in the reading pane, the 2 lines are the clamp of
                    // the view self, a clamped div around it can not be selected
                    .child(
                        crate::views::reader::pickable(
                            "w-subject-text",
                            if m.subject.is_empty() { tr!("(no subject)") } else { &m.subject },
                        )
                        .scrollable(false)
                        .max_lines(2),
                    ),
            )
            .child({
                // like the reading pane: the picture, who and when. The actions are in
                // the toolbar above, not a second time here
                let photo = self
                    .shell
                    .upgrade()
                    .and_then(|sh| sh.read(cx).photos.get(&m.from_address));
                let (name, addr) = crate::views::reader::split_name(&from);
                let who = crate::views::sender::Sender {
                    place: "w",
                    mail_id: &m.id,
                    name: &name,
                    addr: &addr,
                    unverified: self.shell.upgrade().is_some_and(|sh| {
                        sh.read(cx).invites.get(&m.id).is_some_and(|x| {
                            matches!(x.sender, mail::extras::SenderCheck::Failed { .. })
                        })
                    }),
                    shell: self.shell.clone(),
                };
                // like outlook: date right on the name line, To and Cc under the
                // first letter of the name, not under the picture
                let date = div()
                    .flex_none()
                    .text_sm()
                    .text_color(p.muted)
                    .child(crate::views::full_date(m.received, self.time_fmt));
                let name_row = h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(who.line(&p, true, cx)))
                    .child(date);
                let people = self.body.as_ref().map(|b| self.people(b, &p, cx));
                v_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child({
                                // the teams status in the corner, like the reading pane
                                let face = crate::views::avatar::avatar(&m.from, photo, 40., self.scale);
                                let rgb = self.shell.upgrade().and_then(|sh| sh.read(cx).dot_rgb(&addr));
                                self.ask_dots(vec![addr.clone()], cx);
                                crate::presence_dots::with_dot(face, rgb, p.surface)
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(name_row)
                                    .children(people),
                            ),
                    )
                    .children(crate::hover_card::layer(&who.hover_place(), &m.id, |a, cx| {
                        self.shell.upgrade().map(|s| crate::hover_card::known_of(s.read(cx), a)).unwrap_or_default()
                    }, self.shell.clone(), self.scale, &p, cx))
            });
        let warnings = match self.shell.upgrade() {
            Some(shell) => {
                let s = shell.read(cx);
                if s.active_id == self.account && s.invites.contains_key(&m.id) {
                    self.sender_failed = s.sender_warned(&m.id, &m.from_address);
                }
                // the address field, else the address in "Name <address>"
                let who = if m.from_address.is_empty() { &m.from } else { &m.from_address };
                s.window_warnings(&self.account, who, self.sender_failed, &p)
            }
            None => Vec::new(),
        };
        let files = self.file_cards(&p, cx);
        let blocked = !self.remote
            && !self.load_remote
            && self
                .body
                .as_ref()
                .and_then(|b| b.html.as_deref())
                .is_some_and(session::wants_remote);
        let width_cell = self.width.clone();
        // the width of the window, not of the mail in it: else the measured width never
        // changed on a resize (and a wide mail scrolls sideways in `win-page`)
        let mut content = v_flex()
            .w_full()
            .gap_3()
            .px_8()
            .py_5()
            .child(
                gpui::canvas(
                    move |b, _, _| {
                        // only a smaller room than the window (a scrollbar) counts here
                        let now = f32::from(b.size.width);
                        if now > 0. && now < width_cell.get() {
                            width_cell.set(now);
                        }
                    },
                    |_, _, _, _| {},
                )
                .w_full()
                .h(px(0.)),
            )
            .child(header)
            .children(warnings)
            .child(files)
            .when(blocked, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .items_center()
                        .text_sm()
                        .child(div().flex_1().min_w(crate::theme::spx(160.)).text_color(p.muted).child(
                            tr!("Pictures from the internet are blocked to protect your privacy."),
                        ))
                        .child(
                            Button::new("w-pictures")
                                .label(tr!("Show pictures"))
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|w, _, _, cx| {
                                    w.remote = true;
                                    w.draw(cx);
                                })),
                        ),
                )
            })
            .when_some(self.link_warned.as_ref(), |d, (_, text, _)| {
                d.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .text_color(p.danger)
                        .child(IconName::TriangleAlert)
                        .child(SharedString::from(text.clone())),
                )
            })
            .children(self.find_bar(&p, cx))
            .children(self.mt_note(&p))
            .child(self.mail_or_translation(&p, cx))
            .children(self.sel_mt_card(&p, cx));
        if let Some(e) = &self.error {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(p.danger)
                    .child(SharedString::from(e.clone())),
            );
        }
        v_flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            // the focus is on the whole window, so the keys below work everywhere in it
            .when_some(self.focus.clone(), |d, f| d.track_focus(&f))
            // ctrl+p prints the mail of this window, not the one of the main window.
            // ctrl+c copies the selection, ctrl+a takes all text of the mail
            .on_key_down(cx.listener(|w, ev: &gpui::KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                if k.key == "escape" && w.find_is_open() {
                    w.close_find(window, cx);
                    cx.stop_propagation();
                    return;
                }
                // typing in the find field: its own copy and select all, not the mail
                if w.find_typing(window, cx) {
                    return;
                }
                if k.modifiers.secondary() && !k.modifiers.shift && !k.modifiers.alt {
                    match k.key.as_str() {
                        "f" => w.open_find(window, cx),
                        "p" => w.print(false, cx),
                        "c" => w.copy(cx),
                        "a" => w.select_all(cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    return;
                }
                // PgUp, PgDn, Home and End scroll the mail of this window, it had none
                let m = &k.modifiers;
                let plain = !(m.control || m.alt || m.shift || m.platform);
                if plain && crate::views::find::page_scroll(&w.sel.scroll, k.key.as_str(), cx) {
                    cx.stop_propagation();
                }
            }))
            .child(self.title_strip(&p, window, cx))
            .child(
                div()
                    .bg(p.surface)
                    .border_b_1()
                    .border_color(p.border)
                    .child(actions),
            )
            .child(
                div()
                    .id("win-scroll")
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .child(crate::views::drag_scroll::follower(self, cx))
                    // first the scrollbar, then track: the other way the handle got the
                    // content and not the view, so PgUp/PgDn did not move (max was 0)
                    .overflow_y_scrollbar()
                    .track_scroll(&self.sel.scroll),
            )
    }
}
