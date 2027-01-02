// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mail editor: what you see is what is sent, like the editor in outlook. Headings,
//! fonts, sizes, colours, lists, indent, alignment, links and pictures. The document is
//! a richtext::Doc, this part does the editing, the keys, the mouse and the ime.

mod keys;
pub(crate) mod clip_pics;
mod find;
mod baking;
mod mouse;
mod input;

use lang::tr;
use baking::pictures_in;
pub use baking::{BakedMail, bake_doc};
use mouse::spell_menu;

mod bakecache;
mod element;
mod emoticon;
pub mod layout;
mod marker;
mod memo;
mod mention;
mod pic_resize;
pub mod picfx;
mod pointer;
pub(crate) mod spell_lang;
mod table_ops;
pub use marker::PopupKey;
pub(crate) use spell_lang::SpellLangPicked;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, Styled as _, UTF16Selection, Window,
    actions, div,
};
use gpui_kit::component::menu::ContextMenuExt as _;
use richtext::{Align, Doc, IMAGE_CHAR, ImageFx, Kind, MAX_INDENT, Pos, Style, order};

use layout::{Fonts, Layout, Picture};

actions!(
    rich_editor,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Enter,
        Tab,
        ShiftTab,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        Bold,
        Italic,
        Underline,
        InsertLink,
    ]
);

const CONTEXT: &str = "RichEditor";
const UNDO_LIMIT: usize = 300;
/// typing within this time is one undo step
const COALESCE: Duration = Duration::from_millis(1200);

// the keys of the editor are in keymap::registry, like in outlook

#[derive(Clone)]
struct Snapshot {
    doc: Doc,
    anchor: Pos,
    head: Pos,
}

/// The undo and redo lists, without the window, so a test can walk them too.
#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl History {
    /// a new step: the state from before it
    fn push(&mut self, before: Snapshot) {
        self.undo.push(before);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }

    fn back(&mut self, now: Snapshot) -> Option<Snapshot> {
        let s = self.undo.pop()?;
        self.redo.push(now);
        Some(s)
    }

    fn forward(&mut self, now: Snapshot) -> Option<Snapshot> {
        let s = self.redo.pop()?;
        self.undo.push(now);
        Some(s)
    }

    fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

fn doc_in_range(doc: &Doc, a: Pos, b: Pos, was: &str, part: &Doc) -> Option<(Doc, Pos)> {
    let (a, b) = order(doc.clamp(a), doc.clamp(b));
    if doc.text_between(a, b) != was {
        return None;
    }
    let mut out = doc.clone();
    let at = out.delete(a, b);
    let end = put_doc(&mut out, at, part);
    Some((out, end))
}

/// Like `doc_in_range` for whole lines: a table in it goes too, not only what is in the cells.
pub(crate) fn lines_swapped(doc: &Doc, a: Pos, b: Pos, was: &str, part: &Doc) -> Option<Doc> {
    let (a, b) = order(doc.clamp(a), doc.clamp(b));
    if doc.text_between(a, b) != was {
        return None;
    }
    let mut out = doc.clone();
    let at = out.take_out_tables(a, b).unwrap_or_else(|| out.delete(a, b));
    let end = put_doc(&mut out, at, part).block;
    // a table brings a line under it, with one there already it would be one more every time
    let empty = |i: usize| out.blocks.get(i).is_some_and(|x| x.cell.is_none() && x.is_empty());
    if part.blocks.iter().any(|x| x.cell.is_some()) && empty(end) && empty(end + 1) {
        out.blocks.remove(end);
    }
    Some(out)
}

fn put_doc(out: &mut Doc, at: Pos, part: &Doc) -> Pos {
    // at the start of a block the first new block brings its kind along (a heading)
    if at.offset == 0
        && let Some(first) = part.blocks.first()
        && let Some(blk) = out.blocks.get_mut(at.block)
    {
        blk.kind = first.kind;
        blk.align = first.align;
        blk.indent = first.indent;
    }
    out.insert_doc(at, part)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Other,
}

/// Layout of the last paint, shared with the element.
#[derive(Default)]
pub(crate) struct Cache {
    pub layout: Option<Layout>,
    pub width: Pixels,
    pub version: u64,
    pub origin: Point<Pixels>,
    pub fonts: Option<Fonts>,
    /// the lines of every block, only changed blocks are laid out again
    pub memo: memo::BlockMemo,
    /// the shaped words, shared by the layouts at every width
    pub shapes: memo::ShapeCache,
    /// layouts at the other widths of this frame: (width, version, layout)
    pub others: Vec<(Pixels, u64, Layout)>,
    /// {{ variables drawn as tokens (the template editor)
    pub vars: bool,
}

pub struct RichEditor {
    pub(crate) doc: Doc,
    /// the wrong word that was right clicked, for the suggestions in the menu
    spell_word: Option<String>,
    /// the spelling language of this text, None: all loaded ones
    pub(crate) spell_lang: Option<String>,
    anchor: Pos,
    head: Pos,
    /// ime composition (marked text) as a flat byte range
    marked: Option<Range<usize>>,
    /// style for the next typed text when nothing is selected (bold on, then type)
    pending: Option<Style>,
    goal_x: Option<Pixels>,
    history: History,
    last_edit: Option<(EditKind, Instant)>,
    pub focus: FocusHandle,
    pub(crate) pictures: HashMap<String, Picture>,
    /// pictures in pasted html become pictures of this editor. Only for a owner that
    /// keeps their files (a mail, a signature), the calendar form would send a dead cid
    pub paste_pictures: bool,
    pub(crate) cache: Rc<RefCell<Cache>>,
    pub(crate) version: u64,
    dragging: bool,
    /// a corner of the selected picture is pulled, see pic_resize.rs
    resize: Option<pic_resize::PicResize>,
    /// the link under the mouse, see pointer.rs
    hover_link: Option<String>,
    placeholder: &'static str,
    /// dark page in dark mode, only how it looks here
    pub(crate) dark: bool,
    /// pictures with their effect drawn in, busy or failed
    pub(crate) baked: Rc<RefCell<BakeCache<Picture>>>,
    /// the selected picture at the last render, to tell the owner when it changes
    pic_sel: Option<(String, Option<ImageFx>)>,
    /// a list hangs under the typing (the {{ autocomplete): Enter, Tab and the
    /// arrows go to its owner, see marker.rs
    pub(crate) popup_open: bool,
    /// :) turns into an emoji while typing (the mail setting), off in other editors
    pub(crate) emoticons: bool,
}

pub(crate) use bakecache::{Bake, BakeCache, BakeKey};

/// A picture got selected, or the selection or its format changed.
pub struct PictureSelection;

impl gpui::EventEmitter<PictureSelection> for RichEditor {}

/// A picture was pasted, the owner decides what to do with it.
pub struct PastedPicture(pub std::sync::Arc<gpui::Image>);

impl gpui::EventEmitter<PastedPicture> for RichEditor {}

/// Pictures that came with pasted html (a copy out of a other mail), already in the
/// text: the owner keeps their files, or takes them out with `drop_pictures`.
pub struct PastedFiles(pub Vec<mail::Attachment>);

impl gpui::EventEmitter<PastedFiles> for RichEditor {}

/// Ctrl+click (Cmd on a Mac) on a link, the owner opens it like Outlook does.
pub struct OpenLink(pub String);

impl gpui::EventEmitter<OpenLink> for RichEditor {}

impl RichEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            spell_word: None,
            spell_lang: None,
            doc: Doc::new(),
            anchor: Pos::default(),
            head: Pos::default(),
            marked: None,
            pending: None,
            goal_x: None,
            history: History::default(),
            last_edit: None,
            emoticons: false,
            paste_pictures: false,
            // a tab stop, so Tab from Subject lands in the text
            focus: cx.focus_handle().tab_stop(true),
            pictures: HashMap::new(),
            cache: Rc::default(),
            version: 0,
            dragging: false,
            resize: None,
            hover_link: None,
            placeholder: tr!("Write your message"),
            dark: false,
            baked: Rc::default(),
            pic_sel: None,
            popup_open: false,
        }
    }

    /// Light text on a dark page, or back. The html that is sent does not change.
    pub fn set_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.dark != dark {
            self.dark = dark;
            // lay out again, the colours sit in the shaped lines
            self.version = self.version.wrapping_add(1);
            cx.notify();
        }
    }

    /// The grey text in an empty editor.
    pub fn placeholder(mut self, text: &'static str) -> Self {
        self.placeholder = text;
        self
    }

    // ---------------------------------------------------------------- content

    pub fn set_doc(&mut self, doc: Doc, cx: &mut Context<Self>) {
        self.doc = doc;
        self.anchor = Pos::default();
        self.head = Pos::default();
        self.history.clear();
        self.marked = None;
        self.changed(cx);
    }

    /// The whole text replaced as one step that ctrl+z takes back (`set_doc` is for a
    /// new mail and starts the undo list over).
    pub fn replace_doc(&mut self, doc: Doc, cx: &mut Context<Self>) {
        self.edit(EditKind::Other, cx, |e| {
            e.doc = doc;
            e.anchor = Pos::default();
            e.head = Pos::default();
        });
    }

    /// The selected text with where it is, None without a selection.
    pub fn selected(&self) -> Option<(Pos, Pos, String)> {
        let (a, b) = self.selection();
        (a != b).then(|| (a, b, self.doc.text_between(a, b)))
    }

    /// Text in place of `a..b`, one undo step. False when that part is not `was` anymore
    /// (typed in meanwhile): then nothing changes.
    pub fn replace_range(
        &mut self,
        a: Pos,
        b: Pos,
        was: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let (a, b) = (self.doc.clamp(a), self.doc.clamp(b));
        if self.doc.text_between(a, b) != was {
            return false;
        }
        // an answer is only text: the pictures that were in that part come back under it,
        // else "Improve" and Replace threw away the picture of the user
        let pictures = pictures_in(&self.doc, a, b);
        self.edit(EditKind::Other, cx, |e| {
            e.anchor = a;
            e.head = b;
            e.replace_selection(text);
            if let Some(pics) = &pictures {
                let end = e.doc.insert_doc(e.head, pics);
                e.anchor = end;
                e.head = end;
            }
        });
        true
    }

    /// Other words in place of `was`, that starts at `from` in the flat text. One undo step,
    /// the cursor stays where the user has it. Back: how much longer the text became, None
    /// when that part was changed meanwhile, then nothing happens.
    pub fn swap_words(&mut self, from: usize, was: &str, text: &str, cx: &mut Context<Self>) -> Option<isize> {
        // a word is being composed with the keyboard: its place would be wrong after this
        if self.marked.is_some() || was.is_empty() {
            return None;
        }
        let from = place_of(&self.doc.flat_text(), was, from)?;
        let to = from + was.len();
        let first = was.chars().next()?.len_utf8();
        let style = self.doc.style_at(self.doc.from_flat(from + first));
        let mixed = was.char_indices().any(|(i, c)| self.doc.style_at(self.doc.from_flat(from + i + c.len_utf8())) != style);
        // made bold or a link in the meantime, one new text would lose that
        if mixed {
            return None;
        }
        let by = text.len() as isize - was.len() as isize;
        let moved = |p: usize| match p {
            p if p <= from => p,
            p if p >= to => p.saturating_add_signed(by),
            _ => from + text.len(),
        };
        let (anchor, head) = (moved(self.doc.to_flat(self.anchor)), moved(self.doc.to_flat(self.head)));
        self.edit(EditKind::Other, cx, |e| {
            let (a, b) = (e.doc.from_flat(from), e.doc.from_flat(to));
            let at = e.doc.delete(a, b);
            e.doc.insert(at, text, &style);
            e.anchor = e.doc.from_flat(anchor);
            e.head = e.doc.from_flat(head);
        });
        Some(by)
    }

    /// A formatted doc in place of `a..b`, one undo step. False when that part is not
    /// `was` anymore, then nothing changes (like `replace_range`).
    pub fn replace_range_doc(
        &mut self,
        a: Pos,
        b: Pos,
        was: &str,
        part: &Doc,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((doc, end)) = doc_in_range(&self.doc, a, b, was, part) else {
            return false;
        };
        self.edit(EditKind::Other, cx, |e| {
            e.doc = doc;
            e.anchor = end;
            e.head = end;
        });
        true
    }

    /// A formatted doc in place of `was`, that starts at `from` in the flat text. Like
    /// `replace_range_doc`, but the cursor stays where the user has it.
    pub fn swap_doc(&mut self, from: usize, was: &str, part: &Doc, cx: &mut Context<Self>) -> bool {
        let to = from + was.len();
        let (a, b) = (self.doc.from_flat(from), self.doc.from_flat(to));
        let (anchor, head) = (self.doc.to_flat(self.anchor), self.doc.to_flat(self.head));
        let Some(doc) = lines_swapped(&self.doc, a, b, was, part) else {
            return false;
        };
        // what is under it stays as far from the end
        let (before, after) = (self.doc.flat_text().len(), doc.flat_text().len());
        let moved = |p: usize| match p {
            p if p <= from => p,
            p if p >= to => (p + after).saturating_sub(before),
            _ => from,
        };
        self.edit(EditKind::Other, cx, |e| {
            e.anchor = doc.from_flat(moved(anchor));
            e.head = doc.from_flat(moved(head));
            e.doc = doc;
        });
        true
    }

    /// The whole document, for the AI layout task (it cuts its own part out).
    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    /// Html of the text, a picture with a format gets its size and keeps the format.
    pub fn html(&self) -> String {
        let size = |cid: &str, fx: Option<&ImageFx>| {
            let (w, h) = self.picture_size(cid, Some(fx?))?;
            Some((w.round() as u32, h.round() as u32))
        };
        richtext::to_html_with(&self.doc, &size, true)
    }

    /// The html with the pictures in it as data: ones, for a text kept outside a mail
    /// (a signature): a cid only means something inside one mail.
    /// Also how many pictures could not go in (too big), those would be dead there.
    pub fn html_with_pictures(&self) -> (String, usize) {
        clip_pics::cids_to_data(&self.html(), &self.pictures, false)
    }

    /// The text for a plain text mail, a table row as "a | b".
    pub fn text(&self) -> String {
        self.doc.plain_text()
    }

    /// A click under the text: focus with the cursor after the last character.
    pub fn focus_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let end = self.doc.end();
        self.set_cursor(end, false, cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        // every table a full grid with a line after it, a no-op without tables
        self.doc.fix_tables();
        self.version += 1;
        self.anchor = self.doc.clamp(self.anchor);
        self.head = self.doc.clamp(self.head);
        cx.notify();
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            doc: self.doc.clone(),
            anchor: self.anchor,
            head: self.head,
        }
    }

    /// Every change goes through here: one undo step, then the change.
    fn edit(&mut self, kind: EditKind, cx: &mut Context<Self>, f: impl FnOnce(&mut Self)) {
        let coalesce = kind == EditKind::Typing
            && self
                .last_edit
                .is_some_and(|(k, t)| k == EditKind::Typing && t.elapsed() < COALESCE);
        if !coalesce {
            self.history.push(self.snapshot());
        }
        self.history.redo.clear();
        self.last_edit = Some((kind, Instant::now()));
        // a composition only lives until the next change, replace_and_mark sets it again
        self.marked = None;
        f(self);
        self.goal_x = None;
        self.changed(cx);
    }

    pub fn selection(&self) -> (Pos, Pos) {
        order(self.anchor, self.head)
    }

    fn has_selection(&self) -> bool {
        self.anchor != self.head
    }

    fn set_cursor(&mut self, p: Pos, extend: bool, cx: &mut Context<Self>) {
        let p = self.doc.clamp(p);
        self.head = p;
        if !extend {
            self.anchor = p;
        }
        self.pending = None;
        self.last_edit = None;
        self.marked = None;
        cx.notify();
    }

    /// The style typing would get now.
    pub fn current_style(&self) -> Style {
        if let Some(p) = &self.pending {
            return p.clone();
        }
        let (a, b) = self.selection();
        if a == b {
            self.doc.style_at(a)
        } else {
            self.doc.style_at(self.doc.next_char(a))
        }
    }

    pub fn current_block(&self) -> (Kind, Align) {
        let b = &self.doc.blocks[self.doc.clamp(self.head).block];
        (b.kind, b.align)
    }

    /// Replace the selection with text, the way typing does.
    fn replace_selection(&mut self, text: &str) -> (Pos, Pos) {
        let (a, b) = self.selection();
        let style = self.pending.clone().unwrap_or_else(|| self.doc.style_at(a));
        let start = self.doc.delete(a, b);
        let end = self.doc.insert(start, text, &style);
        self.anchor = end;
        self.head = end;
        (start, end)
    }

    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit(EditKind::Other, cx, |e| {
            e.replace_selection(text);
        });
    }

    /// A signature or a template at the caret, with its own formatting.
    pub fn insert_doc(&mut self, doc: &Doc, cx: &mut Context<Self>) {
        self.edit(EditKind::Other, cx, |e| {
            let (a, b) = e.selection();
            let at = e.doc.delete(a, b);
            let end = e.doc.insert_doc(at, doc);
            e.anchor = end;
            e.head = end;
        });
    }

    pub fn insert_picture(&mut self, cid: &str, picture: Picture, cx: &mut Context<Self>) {
        self.add_picture(cid, picture);
        self.edit(EditKind::Other, cx, |e| {
            let (a, b) = e.selection();
            let at = e.doc.delete(a, b);
            let end = e.doc.insert_image(at, cid);
            e.anchor = end;
            e.head = end;
        });
    }

    // ---------------------------------------------------------------- formatting

    /// Change the inline style of the selection, or of what is typed next.
    pub fn style(&mut self, cx: &mut Context<Self>, f: impl Fn(&mut Style)) {
        let (a, b) = self.selection();
        if a == b {
            let mut s = self.current_style();
            f(&mut s);
            self.pending = Some(s);
            cx.notify();
            return;
        }
        self.edit(EditKind::Other, cx, |e| e.doc.format(a, b, &f));
    }

    /// Bold, italic and so on: on when not all of the selection has it, else off.
    pub fn toggle(
        &mut self,
        cx: &mut Context<Self>,
        get: fn(&Style) -> bool,
        set: fn(&mut Style, bool),
    ) {
        let (a, b) = self.selection();
        let on = if a == b {
            !get(&self.current_style())
        } else {
            !self.doc.all(a, b, get)
        };
        self.style(cx, move |s| set(s, on));
    }

    pub fn clear_format(&mut self, cx: &mut Context<Self>) {
        self.style(cx, |s| {
            let image = s.image.take();
            *s = Style {
                image,
                ..Style::default()
            };
        });
        let (a, b) = self.selection();
        self.edit(EditKind::Other, cx, |e| {
            e.doc.blocks_mut(a, b, |blk| {
                blk.kind = Kind::Paragraph;
                blk.align = Align::Left;
                blk.indent = 0;
            })
        });
    }

    /// Heading, list or quote. Asking for what it already is makes it a paragraph.
    pub fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        let all_same = self.doc.blocks[a.block..=b.block]
            .iter()
            .all(|blk| blk.kind == kind);
        let next = if all_same { Kind::Paragraph } else { kind };
        self.edit(EditKind::Other, cx, |e| {
            e.doc.blocks_mut(a, b, |blk| blk.kind = next)
        });
    }

    pub fn set_align(&mut self, align: Align, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        self.edit(EditKind::Other, cx, |e| {
            e.doc.blocks_mut(a, b, |blk| blk.align = align)
        });
    }

    pub fn indent(&mut self, more: bool, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        self.edit(EditKind::Other, cx, |e| {
            e.doc.blocks_mut(a, b, |blk| {
                blk.indent = if more {
                    (blk.indent + 1).min(MAX_INDENT)
                } else {
                    blk.indent.saturating_sub(1)
                }
            })
        });
    }

    /// Link on the selection, or the address itself as linked text at the caret.
    pub fn set_link(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        if a == b {
            if let Some(u) = url {
                let style = Style {
                    link: Some(u.clone()),
                    ..self.doc.style_at(a)
                };
                self.edit(EditKind::Other, cx, |e| {
                    let end = e.doc.insert(a, &u, &style);
                    e.anchor = end;
                    e.head = end;
                });
            }
            return;
        }
        self.edit(EditKind::Other, cx, |e| {
            e.doc.format(a, b, |s| s.link = url.clone())
        });
    }

    // ---------------------------------------------------------------- keys

    fn layout_do<T>(&self, f: impl FnOnce(&Layout) -> Option<T>) -> Option<T> {
        self.cache.borrow().layout.as_ref().and_then(f)
    }

    fn restore(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        self.doc = s.doc;
        self.anchor = s.anchor;
        self.head = s.head;
        self.last_edit = None;
        self.marked = None;
        self.changed(cx);
    }

    // ---------------------------------------------------------------- mouse

    // ---------------------------------------------------------------- ime helpers
}

impl Render for RichEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sel = self.selected_picture().map(|(_, cid, fx)| (cid, fx));
        if sel != self.pic_sel {
            self.pic_sel = sel;
            cx.emit(PictureSelection);
        }
        div()
            .id("rich-editor")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor_text()
            .w_full()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::shift_tab))
            .on_action(cx.listener(|e, _: &Left, _, cx| e.horizontal(false, false, false, cx)))
            .on_action(cx.listener(|e, _: &Right, _, cx| e.horizontal(true, false, false, cx)))
            .on_action(cx.listener(|e, _: &SelectLeft, _, cx| e.horizontal(false, true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectRight, _, cx| e.horizontal(true, true, false, cx)))
            .on_action(cx.listener(|e, _: &WordLeft, _, cx| e.horizontal(false, false, true, cx)))
            .on_action(cx.listener(|e, _: &WordRight, _, cx| e.horizontal(true, false, true, cx)))
            .on_action(
                cx.listener(|e, _: &SelectWordLeft, _, cx| e.horizontal(false, true, true, cx)),
            )
            .on_action(
                cx.listener(|e, _: &SelectWordRight, _, cx| e.horizontal(true, true, true, cx)),
            )
            .on_action(cx.listener(|e, _: &Up, _, cx| e.vertical(false, false, cx)))
            .on_action(cx.listener(|e, _: &Down, _, cx| e.vertical(true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectUp, _, cx| e.vertical(false, true, cx)))
            .on_action(cx.listener(|e, _: &SelectDown, _, cx| e.vertical(true, true, cx)))
            .on_action(cx.listener(|e, _: &Home, _, cx| e.home_end(false, false, cx)))
            .on_action(cx.listener(|e, _: &End, _, cx| e.home_end(true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectHome, _, cx| e.home_end(false, true, cx)))
            .on_action(cx.listener(|e, _: &SelectEnd, _, cx| e.home_end(true, true, cx)))
            .on_action(
                cx.listener(|e, _: &DocStart, _, cx| e.set_cursor(Pos::default(), false, cx)),
            )
            .on_action(cx.listener(|e, _: &DocEnd, _, cx| {
                let end = e.doc.end();
                e.set_cursor(end, false, cx)
            }))
            .on_action(
                cx.listener(|e, _: &SelectDocStart, _, cx| e.set_cursor(Pos::default(), true, cx)),
            )
            .on_action(cx.listener(|e, _: &SelectDocEnd, _, cx| {
                let end = e.doc.end();
                e.set_cursor(end, true, cx)
            }))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(
                cx.listener(|e, _: &Bold, _, cx| e.toggle(cx, |s| s.bold, |s, v| s.bold = v)),
            )
            .on_action(
                cx.listener(|e, _: &Italic, _, cx| e.toggle(cx, |s| s.italic, |s, v| s.italic = v)),
            )
            .on_action(cx.listener(|e, _: &Underline, _, cx| {
                e.toggle(cx, |s| s.underline, |s, v| s.underline = v)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|e, _, _, cx| {
                    e.dragging = false;
                    e.end_resize(cx);
                }),
            )
            .child(element::EditorElement::new(cx.entity(), self.placeholder))
            .context_menu({
                let this = cx.entity().downgrade();
                // read when the menu is made, the right click has set the word by then
                move |menu, window, cx| {
                    let (word, lang, cell) = this
                        .upgrade()
                        .map(|e| {
                            let e = e.read(cx);
                            (e.spell_word.clone(), e.spell_lang.clone(), e.in_table())
                        })
                        .unwrap_or_default();
                    let menu =
                        spell_menu(menu, &this, word.as_deref(), lang.as_deref(), window, cx);
                    if cell {
                        table_ops::table_menu(menu, &this)
                    } else {
                        menu
                    }
                }
            })
    }
}

/// Where `was` is now: at `from`, or on the only other place when something was typed before it.
fn place_of(flat: &str, was: &str, from: usize) -> Option<usize> {
    if flat.get(from..from + was.len()) == Some(was) {
        return Some(from);
    }
    let mut all = flat.match_indices(was);
    let (at, _) = all.next()?;
    all.next().is_none().then_some(at)
}

#[cfg(test)]
mod tests {
    #[test]
    fn said_words_are_found_back() {
        use super::place_of;
        assert_eq!(place_of("Dag Jan, ik kom", "ik kom", 9), Some(9));
        assert_eq!(place_of("Één. Dag Jan, ik kom", "ik kom", 9), Some(16));
        assert_eq!(place_of("ik kom en ik kom", "ik kom", 3), None);
        assert_eq!(place_of("weg", "ik kom", 900), None);
    }

    use super::*;
    use super::baking::without_pictures;
    use super::input::{byte_of_utf16, utf16_len};

    #[test]
    fn a_text_answer_keeps_the_pictures_of_that_part() {
        let mut doc = Doc::from_text("Hello there\nend");
        doc.blocks[0].runs.push(richtext::Run {
            text: IMAGE_CHAR.to_string(),
            style: Style {
                image: Some("pic1".into()),
                ..Style::default()
            },
        });
        // the whole first line with its picture
        let pics = pictures_in(&doc, Pos::new(0, 0), Pos::new(0, 12)).unwrap();
        let ids: Vec<_> = pics
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter())
            .filter_map(|r| r.style.image.clone())
            .collect();
        assert_eq!(ids, vec!["pic1".to_string()]);
        // a part without the picture has none
        assert!(pictures_in(&doc, Pos::new(0, 0), Pos::new(0, 5)).is_none());
        assert!(pictures_in(&doc, Pos::new(1, 0), Pos::new(1, 3)).is_none());
    }

    #[test]
    fn pictures_that_never_came_go_out_of_the_text() {
        let pic = |id: &str| richtext::Run {
            text: IMAGE_CHAR.to_string(),
            style: Style {
                image: Some(id.into()),
                ..Style::default()
            },
        };
        let mut doc = Doc::from_text("Hello\nend");
        doc.blocks[0].runs.push(pic("web1"));
        doc.blocks[1].runs.push(pic("web2"));
        let out = without_pictures(&doc, &["web1".to_owned()]);
        let ids: Vec<_> = out
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter())
            .filter_map(|r| r.style.image.clone())
            .collect();
        assert_eq!(ids, vec!["web2".to_string()]);
        assert_eq!(out.blocks[0].text(), "Hello");
        // the old doc stays as it was
        assert_eq!(doc.blocks[0].runs.len(), 2);
    }

    fn photo_pictures() -> (Vec<u8>, HashMap<String, Picture>) {
        let img = image::RgbaImage::from_pixel(200, 100, image::Rgba([40, 120, 200, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let pic = Picture {
            image: std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                png.clone(),
            )),
            width: 200.,
            height: 100.,
        };
        (png, HashMap::from([("p1".to_owned(), pic)]))
    }

    #[test]
    fn sending_bakes_a_copy_and_keeps_the_original() {
        let (png, pictures) = photo_pictures();
        let mut doc = Doc::new();
        let p = doc.insert_image(Pos::default(), "p1");
        // the same picture twice: once with a shadow, once only smaller
        doc.insert_image(p, "p1");
        let shadow = ImageFx {
            shadow: true,
            ..ImageFx::default()
        };
        let half = ImageFx {
            scale: 50,
            ..ImageFx::default()
        };
        doc.set_picture_fx(Pos::default(), Some(shadow));
        doc.set_picture_fx(p, Some(half));
        let before = doc.clone();
        let mail = bake_doc(&doc, &pictures, 600.);
        // the editor keeps its text and the original bytes, a change starts from them
        assert_eq!(doc, before);
        assert_eq!(pictures["p1"].image.bytes, png);
        assert_eq!(mail.files.len(), 1);
        let (cid, from, b) = &mail.files[0];
        assert_eq!(from, "p1");
        assert!(cid.starts_with("fx1.") && cid.ends_with("@kopermail"));
        assert_ne!(b.bytes, png);
        // the baked one with its box size, the plain one at half size, no data-kfx
        let (bw, bh) = picfx::box_size(200., 100., Some(&shadow));
        assert!(
            mail.html.contains(&format!(
                "<img src=\"cid:{cid}\" width=\"{}\" height=\"{}\"",
                bw as u32, bh as u32
            )),
            "{}",
            mail.html
        );
        assert!(
            mail.html
                .contains("<img src=\"cid:p1\" width=\"100\" height=\"50\"")
        );
        assert!(!mail.html.contains("data-kfx"));
        assert!(mail.used.contains("p1") && mail.used.contains(cid));
    }

    #[test]
    fn plain_pictures_go_out_as_before() {
        let (_, pictures) = photo_pictures();
        let mut doc = Doc::new();
        doc.insert_image(Pos::default(), "p1");
        let mail = bake_doc(&doc, &pictures, 600.);
        assert!(mail.files.is_empty());
        assert_eq!(mail.html, richtext::to_html(&doc));
    }

    #[test]
    fn a_layout_apply_is_one_undo_step() {
        let doc = richtext::from_html("<div>Hi all</div><div>one two</div><div>Bye</div>");
        let part = richtext::from_html("<h2>Hi all</h2><ul><li>one</li><li>two</li></ul>");
        let a = Pos::new(0, 0);
        let b = Pos::new(1, 7);
        let was = doc.text_between(a, b);
        // the same path as replace_range_doc: one push, then the new doc
        let mut h = History::default();
        let snap = |d: &Doc| Snapshot {
            doc: d.clone(),
            anchor: Pos::default(),
            head: Pos::default(),
        };
        let (new, _) = doc_in_range(&doc, a, b, &was, &part).unwrap();
        h.push(snap(&doc));
        assert_eq!(new.blocks[0].kind, richtext::Kind::Heading(2));
        assert_eq!(new.blocks[1].kind, richtext::Kind::Bullet);
        assert_eq!(new.flat_text(), "Hi all\none\ntwo\nBye");
        // one ctrl+z gives the old text back, there is nothing more to undo
        let back = h.back(snap(&new)).unwrap();
        assert_eq!(back.doc, doc);
        assert!(h.back(snap(&doc)).is_none());
        // and redo brings the layout again
        assert_eq!(h.forward(snap(&doc)).unwrap().doc, new);
    }

    #[test]
    fn a_layout_apply_checks_the_text_is_still_there() {
        let doc = richtext::from_html("<div>Hi all</div>");
        let part = Doc::from_text("x");
        assert!(doc_in_range(&doc, Pos::new(0, 0), Pos::new(0, 2), "Ho", &part).is_none());
        assert!(doc_in_range(&doc, Pos::new(0, 0), Pos::new(0, 2), "Hi", &part).is_some());
    }

    #[test]
    fn utf16_mapping() {
        let s = "a😀b";
        assert_eq!(utf16_len(s), 4);
        assert_eq!(byte_of_utf16(s, 1), 1);
        assert_eq!(byte_of_utf16(s, 3), 5);
        assert_eq!(byte_of_utf16(s, 2), 5); // inside the emoji rounds up past it
        assert_eq!(byte_of_utf16(s, 99), 6);
    }
}

/// What the Clipboard and Undo buttons of the ribbon do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipCmd {
    Cut,
    Copy,
    Paste,
    Undo,
    Redo,
}
