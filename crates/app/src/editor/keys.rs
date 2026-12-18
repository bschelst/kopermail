// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The keys and menu commands of the editor: move, delete, copy, paste.

use super::*;

impl RichEditor {
    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.has_selection() {
            return self.edit(EditKind::Other, cx, |e| {
                e.replace_selection("");
            });
        }
        let p = self.head;
        let blk = &self.doc.blocks[p.block];
        // at the start of a list item or indented line: first undo that, like outlook
        if p.offset == 0 && (blk.kind != Kind::Paragraph || blk.indent > 0) {
            return self.edit(EditKind::Other, cx, |e| {
                e.doc.blocks_mut(p, p, |b| {
                    if b.kind != Kind::Paragraph {
                        b.kind = Kind::Paragraph;
                    } else {
                        b.indent -= 1;
                    }
                })
            });
        }
        if self.backspace_at_edge(cx) {
            return;
        }
        let prev = self.doc.prev_char(p);
        self.edit(EditKind::Typing, cx, |e| {
            let at = e.doc.delete(prev, p);
            e.anchor = at;
            e.head = at;
        });
    }

    pub(super) fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.delete_at_edge(cx) {
            return;
        }
        let (a, b) = if self.has_selection() {
            self.selection()
        } else {
            (self.head, self.doc.next_char(self.head))
        };
        self.edit(EditKind::Other, cx, |e| {
            let at = e.doc.delete(a, b);
            e.anchor = at;
            e.head = at;
        });
    }

    pub(super) fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.doc.word_left(self.head);
        let from = self.head;
        self.edit(EditKind::Other, cx, |e| {
            let at = e.doc.delete(to, from);
            e.anchor = at;
            e.head = at;
        });
    }

    pub(super) fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.doc.word_right(self.head);
        let from = self.head;
        self.edit(EditKind::Other, cx, |e| {
            let at = e.doc.delete(from, to);
            e.anchor = at;
            e.head = at;
        });
    }

    pub(super) fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.popup_key("enter", cx) {
            return;
        }
        if self.enter_above_table(cx) {
            return;
        }
        let p = self.head;
        let blk = &self.doc.blocks[p.block];
        // enter on an empty list item ends the list
        if !self.has_selection()
            && blk.is_empty()
            && matches!(blk.kind, Kind::Bullet | Kind::Numbered | Kind::Quote)
        {
            return self.edit(EditKind::Other, cx, |e| {
                e.doc.blocks_mut(p, p, |b| b.kind = Kind::Paragraph)
            });
        }
        let style = self.current_style();
        self.edit(EditKind::Other, cx, |e| {
            e.replace_selection("");
            let next = e.doc.split_block(e.head);
            e.anchor = next;
            e.head = next;
            // keep typing in the same style on the new line
            e.pending = Some(style);
        });
    }

    pub(super) fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.popup_key("tab", cx) {
            return;
        }
        if self.tab_in_table(true, cx) {
            return;
        }
        let (kind, _) = self.current_block();
        if matches!(kind, Kind::Bullet | Kind::Numbered) || self.has_selection() {
            self.indent(true, cx);
        } else {
            self.insert_text("    ", cx);
        }
    }

    pub(super) fn shift_tab(&mut self, _: &ShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        if self.tab_in_table(false, cx) {
            return;
        }
        self.indent(false, cx);
    }

    pub(super) fn horizontal(&mut self, right: bool, extend: bool, word: bool, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        if !extend && a != b && !word {
            return self.set_cursor(if right { b } else { a }, false, cx);
        }
        let p = match (right, word) {
            (true, false) => self.doc.next_char(self.head),
            (false, false) => self.doc.prev_char(self.head),
            (true, true) => self.doc.word_right(self.head),
            (false, true) => self.doc.word_left(self.head),
        };
        self.goal_x = None;
        self.set_cursor(p, extend, cx);
    }

    pub(super) fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        if !extend && self.popup_key(if down { "down" } else { "up" }, cx) {
            return;
        }
        let head = self.head;
        let goal = self
            .goal_x
            .or_else(|| self.layout_do(|l| l.caret(head).map(|c| c.0.x)));
        let Some(goal) = goal else { return };
        let target = self
            .layout_do(|l| l.vertical(head, goal, down))
            .unwrap_or(if down { self.doc.end() } else { Pos::default() });
        self.set_cursor(target, extend, cx);
        self.goal_x = Some(goal);
    }

    /// PgUp, PgDn (shift: select): the cursor a page further, `step` is the height of
    /// the page that shows the text. On the first or last page: to the start or end
    pub fn page(&mut self, down: bool, extend: bool, step: Pixels, cx: &mut Context<Self>) {
        let head = self.head;
        let goal = self
            .goal_x
            .or_else(|| self.layout_do(|l| l.caret(head).map(|c| c.0.x)));
        let Some(goal) = goal else { return };
        let target = match self.layout_do(|l| l.page(head, goal, down, step)) {
            Some(p) if p != head => p,
            // no line further: to the very start or end. Stuck for a other reason
            // (a odd table): stay, never a jump to the end of the mail
            _ if self.layout_do(|l| l.vertical(head, goal, down)).is_some() => return,
            _ if down => self.doc.end(),
            _ => Pos::default(),
        };
        self.set_cursor(target, extend, cx);
        self.goal_x = Some(goal);
    }

    pub(super) fn home_end(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let head = self.head;
        let line = self.layout_do(|l| l.line_bounds(head));
        let p = match line {
            Some((s, e)) => {
                if end {
                    e
                } else {
                    s
                }
            }
            None => Pos::new(
                head.block,
                if end {
                    self.doc.blocks[head.block].len()
                } else {
                    0
                },
            ),
        };
        self.set_cursor(p, extend, cx);
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.anchor = Pos::default();
        self.head = self.doc.end();
        cx.notify();
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        if a != b {
            // the formatting goes along, for a paste in the app; a table as a table
            let part = self.doc.slice(a, b);
            // the pictures as data: ones, a other editor or program has no cid of ours
            let (html, _) = super::clip_pics::cids_to_data(&richtext::to_html(&part), &self.pictures, true);
            cx.write_to_clipboard(crate::clip::rich_item(part.plain_text(), &html));
        }
    }

    pub(super) fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        if self.has_selection() {
            self.edit(EditKind::Other, cx, |e| {
                e.replace_selection("");
            });
        }
    }

    /// Html (from a copy in the app) keeps its look, a picture goes to the owner of the
    /// editor (compose makes an inline attachment of it), else the plain text.
    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(html) = crate::clip::html_of(&item) {
            // copied pictures come as data: ones, they become pictures of this editor
            let (html, new) = if self.paste_pictures {
                let stamp = chrono::Utc::now().timestamp_millis();
                let has = |c: &str| self.pictures.contains_key(c);
                super::clip_pics::data_to_cids(&html, &has, stamp)
            } else {
                (html, Vec::new())
            };
            for p in &new {
                if let Some(cid) = p.file.inline_id.as_deref() {
                    self.add_picture(cid, p.picture.clone());
                }
            }
            // from_html builds only styled runs, scripts and unsafe links stay out
            let mut doc = richtext::from_html(&html);
            // cid pictures this editor does not have would be sent broken, they go
            for b in &mut doc.blocks {
                b.runs.retain(|r| {
                    r.style
                        .image
                        .as_ref()
                        .is_none_or(|c| self.pictures.contains_key(c))
                });
            }
            if !doc.is_empty() {
                self.insert_doc(&doc, cx);
                if !new.is_empty() {
                    // the mail window makes inline files of them, else they are sent broken
                    cx.emit(PastedFiles(new.into_iter().map(|p| p.file).collect()));
                }
                return;
            }
            // nothing went in, its pictures neither
            let unused: Vec<String> = new.iter().filter_map(|p| p.file.inline_id.clone()).collect();
            self.forget_pictures(&unused);
        }
        if let Some(image) = crate::clip::image_of(&item) {
            cx.emit(PastedPicture(image));
            return;
        }
        if let Some(text) = item.text() {
            self.insert_text(&text, cx);
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.history.back(self.snapshot()) {
            self.restore(s, cx);
        }
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.history.forward(self.snapshot()) {
            self.restore(s, cx);
        }
    }

    /// For the ribbon buttons: the same as the keys.
    pub fn clipboard_cmd(&mut self, cmd: ClipCmd, w: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            ClipCmd::Cut => self.cut(&Cut, w, cx),
            ClipCmd::Copy => self.copy(&Copy, w, cx),
            ClipCmd::Paste => self.paste(&Paste, w, cx),
            ClipCmd::Undo => self.undo(&Undo, w, cx),
            ClipCmd::Redo => self.redo(&Redo, w, cx),
        }
    }
}
