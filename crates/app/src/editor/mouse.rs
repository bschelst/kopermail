// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Clicks and drags in the editor.

use lang::tr;
use super::*;

/// The right click menu of the text: suggestions for a wrong word first, then the
/// clipboard.
pub(super) fn spell_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    this: &gpui::WeakEntity<RichEditor>,
    word: Option<&str>,
    lang: Option<&str>,
    window: &mut Window,
    cx: &mut Context<gpui_kit::component::menu::PopupMenu>,
) -> gpui_kit::component::menu::PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    let mut menu = menu;
    if let (Some(word), Some(spell)) = (word, crate::spell::get()) {
        let tips = spell.suggest_in(word, lang);
        if tips.is_empty() {
            menu = menu.item(PopupMenuItem::new(tr!("No suggestions")).disabled(true));
        }
        for t in tips {
            let e = this.clone();
            menu = menu.item(PopupMenuItem::new(t.clone()).on_click(move |_, _, cx| {
                let t = t.clone();
                let _ = e.update(cx, |ed, cx| ed.insert_text(&t, cx));
            }));
        }
        let (e, w) = (this.clone(), word.to_owned());
        menu = menu.item(
            PopupMenuItem::new(tr!("Add to dictionary"))
                .icon(gpui_kit::assets::IconName::BookPlus)
                .on_click(move |_, _, cx| {
                    crate::spell::add_own(&w);
                    let _ = e.update(cx, |_, cx| cx.notify());
                }),
        );
        menu = spell_lang::language_submenu(menu, this, lang, &spell, window, cx).separator();
    }
    let item = |label: &'static str, icon: gpui_kit::assets::IconName, c: ClipCmd| {
        let e = this.clone();
        PopupMenuItem::new(label)
            .icon(icon)
            .on_click(move |_, window, cx| {
                let _ = e.update(cx, |ed, cx| ed.clipboard_cmd(c, window, cx));
            })
    };
    use gpui_kit::assets::IconName;
    menu.item(item(tr!("Cut"), IconName::Scissors, ClipCmd::Cut))
        .item(item(tr!("Copy"), IconName::Copy, ClipCmd::Copy))
        .item(item(tr!("Paste"), IconName::ClipboardPaste, ClipCmd::Paste))
}

impl RichEditor {
    pub(super) fn hit(&self, window_pos: Point<Pixels>) -> Option<Pos> {
        let cache = self.cache.borrow();
        let origin = cache.origin;
        cache.layout.as_ref().map(|l| l.hit(window_pos - origin))
    }

    /// A right click on a wrong word takes that word, the menu offers its suggestions.
    pub(super) fn right_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.spell_word = None;
        let Some(p) = self.hit(ev.position) else {
            return;
        };
        let p = self.doc.clamp(p);
        self.right_click_cell(p, cx);
        let Some(spell) = crate::spell::get() else {
            return;
        };
        let text = self.doc.blocks[p.block].text();
        let links = mention::link_spans(&self.doc.blocks[p.block]);
        if let Some(r) = spell
            .misspelled_in(&text, self.spell_lang.as_deref())
            .into_iter()
            .find(|r| p.offset >= r.start && p.offset <= r.end && mention::outside_links(r, &links))
        {
            self.anchor = Pos {
                block: p.block,
                offset: r.start,
            };
            self.head = Pos {
                block: p.block,
                offset: r.end,
            };
            self.spell_word = Some(text[r].to_owned());
            cx.notify();
        }
    }

    pub(super) fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // the page around the editor must not move the cursor to the end again
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        // a handle of the selected picture: pull it bigger or smaller
        if ev.click_count == 1 && !ev.modifiers.shift && self.start_pic_resize(ev.position) {
            cx.notify();
            return;
        }
        // ctrl+click on a link opens it, a plain click still puts the cursor there
        if ev.click_count == 1 && ev.modifiers.secondary() {
            self.follow_link(ev.position, cx);
            if let Some(url) = self.hover_link.clone() {
                cx.emit(super::OpenLink(url));
                return;
            }
        }
        let Some(p) = self.hit(ev.position) else {
            return;
        };
        let p = self.doc.clamp(p);
        match ev.click_count {
            2 => {
                let (a, b) = self.doc.word_at(p);
                self.anchor = a;
                self.head = b;
            }
            n if n >= 3 => {
                self.anchor = Pos::new(p.block, 0);
                self.head = Pos::new(p.block, self.doc.blocks[p.block].len());
            }
            _ => {
                // a click on a picture selects it, the format bar comes up for it
                let local = {
                    let c = self.cache.borrow();
                    c.layout
                        .as_ref()
                        .and_then(|l| l.picture_at(ev.position - c.origin))
                };
                if !ev.modifiers.shift
                    && let Some(at) = local
                {
                    self.select_picture(at, cx);
                    return;
                }
                self.head = p;
                if !ev.modifiers.shift {
                    self.anchor = p;
                }
                self.dragging = true;
            }
        }
        self.pending = None;
        self.goal_x = None;
        self.marked = None;
        cx.notify();
    }

    pub(super) fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if ev.pressed_button.is_none() {
            self.follow_link(ev.position, cx);
        }
        if self.is_resizing() {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.resize_to(ev.position, cx);
            } else {
                self.end_resize(cx);
            }
            return;
        }
        if !self.dragging || ev.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return;
        }
        if let Some(p) = self.hit(ev.position) {
            let p = self.doc.clamp(p);
            if p != self.head {
                self.head = p;
                cx.notify();
            }
        }
    }
}
