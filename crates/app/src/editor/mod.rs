// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mail editor: what you see is what is sent, like the editor in outlook. Headings,
//! fonts, sizes, colours, lists, indent, alignment, links and pictures. The document is
//! a richtext::Doc, this part does the editing, the keys, the mouse and the ime.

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

/// `part` in place of `a..b` of `doc`, as a new doc with the caret after it. None when
/// that range is not `was` anymore (typed in meanwhile).
/// The pictures in `a..b`, each on a line of its own, with an empty line before and
/// after so they never stick to the text around them. None when there are none.
fn pictures_in(doc: &Doc, a: Pos, b: Pos) -> Option<Doc> {
    let (a, b) = order(a, b);
    let mut blocks = vec![richtext::Block::default()];
    for (bi, blk) in doc
        .blocks
        .iter()
        .enumerate()
        .take(b.block + 1)
        .skip(a.block)
    {
        let mut at = 0;
        for run in &blk.runs {
            let inside = (bi > a.block || at >= a.offset) && (bi < b.block || at < b.offset);
            if inside && run.style.image.is_some() {
                blocks.push(richtext::Block {
                    runs: vec![run.clone()],
                    ..Default::default()
                });
            }
            at += run.text.chars().count();
        }
    }
    if blocks.len() == 1 {
        return None;
    }
    blocks.push(richtext::Block::default());
    Some(Doc { blocks })
}

/// The doc without the pictures of `cids`, the rest stays as it is.
fn without_pictures(doc: &Doc, cids: &[String]) -> Doc {
    Doc {
        blocks: doc
            .blocks
            .iter()
            .map(|b| richtext::Block {
                runs: b
                    .runs
                    .iter()
                    .filter(|r| r.style.image.as_ref().is_none_or(|c| !cids.contains(c)))
                    .cloned()
                    .collect(),
                ..b.clone()
            })
            .collect(),
    }
}

fn doc_in_range(doc: &Doc, a: Pos, b: Pos, was: &str, part: &Doc) -> Option<(Doc, Pos)> {
    let (a, b) = order(doc.clamp(a), doc.clamp(b));
    if doc.text_between(a, b) != was {
        return None;
    }
    let mut out = doc.clone();
    let at = out.delete(a, b);
    // at the start of a block the first new block brings its kind along (a heading)
    if at.offset == 0
        && let Some(first) = part.blocks.first()
        && let Some(blk) = out.blocks.get_mut(at.block)
    {
        blk.kind = first.kind;
        blk.align = first.align;
        blk.indent = first.indent;
    }
    let end = out.insert_doc(at, part);
    Some((out, end))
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

/// The text as it goes out, see `bake_input`.
pub struct BakedMail {
    pub html: String,
    /// new cid, cid of the original, the picture with its effect
    pub files: Vec<(String, String, picfx::Baked)>,
    /// cids in the html, an original that is not in there anymore stays home
    pub used: std::collections::HashSet<String>,
    /// pictures whose effect could not be drawn, they go as the original
    pub failed: usize,
}

/// See `RichEditor::bake_input`, `avail` is the text width.
pub fn bake_doc(doc: &Doc, pictures: &HashMap<String, Picture>, avail: f32) -> BakedMail {
    let mut doc = doc.clone();
    let mut done: HashMap<(String, ImageFx), String> = HashMap::new();
    let mut sizes: HashMap<(String, ImageFx), (u32, u32)> = HashMap::new();
    let mut files = Vec::new();
    let mut failed = 0;
    for run in doc.blocks.iter_mut().flat_map(|b| b.runs.iter_mut()) {
        let (Some(cid), Some(fx)) = (run.style.image.clone(), run.style.image_fx) else {
            continue;
        };
        if let Some(new) = done.get(&(cid.clone(), fx)) {
            run.style.image = Some(new.clone());
            continue;
        }
        let Some((w, h)) = pictures
            .get(&cid)
            .map(|p| picfx::image_size(p.width, p.height, Some(&fx), avail))
        else {
            continue;
        };
        let (w, h) = (w.round().max(1.), h.round().max(1.));
        let baked = pictures
            .get(&cid)
            .and_then(|pic| picfx::bake_bytes(&pic.image.bytes, &fx, w, h, picfx::SEND_RATIO));
        match baked {
            Some(b) => {
                // its own id: the same picture can be in the text twice, once plain
                let new = baked_cid(&cid, files.len() + 1);
                sizes.insert((new.clone(), fx), b.css);
                done.insert((cid.clone(), fx), new.clone());
                run.style.image = Some(new.clone());
                files.push((new, cid, b));
            }
            None => {
                // only a size, or it could not be drawn: the original at that size
                if fx.draws() {
                    failed += 1;
                    tracing::warn!("picture effect could not be drawn, the original goes out");
                }
                sizes.insert((cid, fx), (w as u32, h as u32));
            }
        }
    }
    let size = |cid: &str, fx: Option<&ImageFx>| sizes.get(&(cid.to_owned(), *fx?)).copied();
    let html = richtext::to_html_with(&doc, &size, false);
    let used = doc
        .blocks
        .iter()
        .flat_map(|b| b.runs.iter())
        .filter_map(|r| r.style.image.clone())
        .collect();
    BakedMail {
        html,
        files,
        used,
        failed,
    }
}

/// cid of a baked copy: short and safe, whatever the original cid looks like
fn baked_cid(cid: &str, n: usize) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cid.hash(&mut h);
    format!("fx{n}.{:016x}@kopermail", h.finish())
}

/// A picture got selected, or the selection or its format changed.
pub struct PictureSelection;

impl gpui::EventEmitter<PictureSelection> for RichEditor {}

/// A picture was pasted, the owner decides what to do with it.
pub struct PastedPicture(pub std::sync::Arc<gpui::Image>);

impl gpui::EventEmitter<PastedPicture> for RichEditor {}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// utf16 index in `s` to a byte index. An index inside a surrogate pair goes past it.
fn byte_of_utf16(s: &str, u16: usize) -> usize {
    let mut count = 0;
    for (i, c) in s.char_indices() {
        if count >= u16 {
            return i;
        }
        count += c.len_utf16();
    }
    s.len()
}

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
            // a tab stop, so Tab from Subject lands in the text
            focus: cx.focus_handle().tab_stop(true),
            pictures: HashMap::new(),
            cache: Rc::default(),
            version: 0,
            dragging: false,
            resize: None,
            hover_link: None,
            placeholder: "Write your message",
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

    /// The whole document, for the AI layout task (it cuts its own part out).
    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    /// Width and height in pixels of a picture file, None when it is not here.
    pub fn picture_pixels(&self, cid: &str) -> Option<(u32, u32)> {
        let p = self.pictures.get(cid)?;
        Some((p.width.round() as u32, p.height.round() as u32))
    }

    /// Html of the text, a picture with a format gets its size and keeps the format.
    pub fn html(&self) -> String {
        let size = |cid: &str, fx: Option<&ImageFx>| {
            let (w, h) = self.picture_size(cid, Some(fx?))?;
            Some((w.round() as u32, h.round() as u32))
        };
        richtext::to_html_with(&self.doc, &size, true)
    }

    /// What `bake_doc` needs for the text as it is sent: a picture with an effect gets it
    /// drawn in, as a new inline file. A copy, so it can be baked in the background. The
    /// originals stay here, a change later starts from them again.
    pub fn bake_input(&self) -> (Doc, HashMap<String, Picture>, f32) {
        (self.doc.clone(), self.pictures.clone(), self.text_width())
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

    pub fn add_picture(&mut self, cid: &str, picture: Picture) {
        self.pictures.insert(cid.to_owned(), picture);
        // a picture that comes later (the quote of a reply or forward) changes no text,
        // the kept layout of its block still had the grey box: lay out again
        self.version += 1;
        self.cache.borrow_mut().memo = Default::default();
    }

    /// Pictures that never came (a web picture of a quote that could not be fetched)
    /// out of the text, no undo step: for the user they were never there.
    pub fn drop_pictures(&mut self, cids: &[String], cx: &mut Context<Self>) {
        if cids.is_empty() {
            return;
        }
        self.doc = without_pictures(&self.doc, cids);
        self.changed(cx);
    }

    /// cids of the pictures still in the text, the others can go from the attachments
    pub fn picture_ids(&self) -> Vec<String> {
        self.doc
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter())
            .filter_map(|r| r.style.image.clone())
            .collect()
    }

    /// The picture when that alone is selected: where it starts, its id and format.
    pub fn selected_picture(&self) -> Option<(Pos, String, Option<ImageFx>)> {
        let (a, b) = self.selection();
        if a.block != b.block || b.offset != a.offset + IMAGE_CHAR.len_utf8() {
            return None;
        }
        let (cid, fx) = self.doc.picture_at(a)?;
        Some((a, cid, fx))
    }

    /// New look for the selected picture, one undo step.
    pub fn set_picture_fx(&mut self, fx: ImageFx, cx: &mut Context<Self>) {
        let Some((at, _, old)) = self.selected_picture() else {
            return;
        };
        let new = (!fx.is_plain()).then_some(fx);
        if old != new {
            self.edit(EditKind::Other, cx, |e| {
                e.doc.set_picture_fx(at, new);
            });
        }
    }

    /// Picture at `at` selected, like a click on it.
    pub fn select_picture(&mut self, at: Pos, cx: &mut Context<Self>) {
        if self.doc.picture_at(at).is_none() {
            return;
        }
        self.anchor = at;
        self.head = Pos::new(at.block, at.offset + IMAGE_CHAR.len_utf8());
        self.pending = None;
        self.goal_x = None;
        self.marked = None;
        self.last_edit = None;
        cx.notify();
    }

    /// The display size of a picture: the size it gets in the editor at this width.
    pub fn picture_size(&self, cid: &str, fx: Option<&ImageFx>) -> Option<(f32, f32)> {
        let pic = self.pictures.get(cid)?;
        Some(picfx::image_size(
            pic.width,
            pic.height,
            fx,
            self.text_width(),
        ))
    }

    /// width for the text at the last paint, a sane mail width before that
    fn text_width(&self) -> f32 {
        let width = f32::from(self.cache.borrow().width);
        if width > 0. {
            width - 2. * layout::PAD
        } else {
            600.
        }
    }

    /// Draws the effects of these pictures in the background, the editor shows them when
    /// they are done. Until then the plain picture is there.
    pub(crate) fn bake_missing(&mut self, keys: Vec<BakeKey>, cx: &mut Context<Self>) {
        for key in keys {
            if self.baked.borrow_mut().want(key.clone()) {
                self.start_bake(key, cx);
            }
        }
    }

    /// One job, `want` said yes. When it is done the last size asked meanwhile goes next.
    fn start_bake(&mut self, key: BakeKey, cx: &mut Context<Self>) {
        let Some(pic) = self.pictures.get(&key.0) else {
            // picture gone: mark it so the next one of that cid can run
            let next = self.baked.borrow_mut().finish(key, None);
            if let Some(next) = next {
                self.start_bake(next, cx);
            }
            return;
        };
        tracing::debug!(
            jobs = self.baked.borrow().jobs,
            w = key.2,
            "picture effect bake job"
        );
        let bytes = pic.image.bytes.clone();
        let (_, fx, w, h) = key.clone();
        let job = cx.background_executor().spawn(async move {
            picfx::bake_bytes(&bytes, &fx, w as f32, h as f32, picfx::SEND_RATIO)
        });
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let pic = match out {
                Some(b) => {
                    let format = if b.content_type == "image/png" {
                        gpui::ImageFormat::Png
                    } else {
                        gpui::ImageFormat::Jpeg
                    };
                    Some(Picture {
                        image: std::sync::Arc::new(gpui::Image::from_bytes(format, b.bytes)),
                        width: b.width as f32,
                        height: b.height as f32,
                    })
                }
                None => {
                    tracing::debug!("picture effect could not be drawn, the plain one shows");
                    None
                }
            };
            let _ = this.update(cx, |e, cx| {
                let next = e.baked.borrow_mut().finish(key, pic);
                if let Some(next) = next {
                    e.start_bake(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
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

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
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

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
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

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.doc.word_left(self.head);
        let from = self.head;
        self.edit(EditKind::Other, cx, |e| {
            let at = e.doc.delete(to, from);
            e.anchor = at;
            e.head = at;
        });
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.doc.word_right(self.head);
        let from = self.head;
        self.edit(EditKind::Other, cx, |e| {
            let at = e.doc.delete(from, to);
            e.anchor = at;
            e.head = at;
        });
    }

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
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

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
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

    fn shift_tab(&mut self, _: &ShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        if self.tab_in_table(false, cx) {
            return;
        }
        self.indent(false, cx);
    }

    fn horizontal(&mut self, right: bool, extend: bool, word: bool, cx: &mut Context<Self>) {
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

    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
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

    fn home_end(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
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

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.anchor = Pos::default();
        self.head = self.doc.end();
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let (a, b) = self.selection();
        if a != b {
            // the formatting goes along, for a paste in the app; a table as a table
            let part = self.doc.slice(a, b);
            cx.write_to_clipboard(crate::clip::rich_item(
                part.plain_text(),
                &richtext::to_html(&part),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        if self.has_selection() {
            self.edit(EditKind::Other, cx, |e| {
                e.replace_selection("");
            });
        }
    }

    /// Html (from a copy in the app) keeps its look, a picture goes to the owner of the
    /// editor (compose makes an inline attachment of it), else the plain text.
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(html) = crate::clip::html_of(&item) {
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
                return;
            }
        }
        if let Some(image) = crate::clip::image_of(&item) {
            cx.emit(PastedPicture(image));
            return;
        }
        if let Some(text) = item.text() {
            self.insert_text(&text, cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.history.back(self.snapshot()) {
            self.restore(s, cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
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

    fn restore(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        self.doc = s.doc;
        self.anchor = s.anchor;
        self.head = s.head;
        self.last_edit = None;
        self.marked = None;
        self.changed(cx);
    }

    // ---------------------------------------------------------------- mouse

    fn hit(&self, window_pos: Point<Pixels>) -> Option<Pos> {
        let cache = self.cache.borrow();
        let origin = cache.origin;
        cache.layout.as_ref().map(|l| l.hit(window_pos - origin))
    }

    /// A right click on a wrong word takes that word, the menu offers its suggestions.
    fn right_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // the page around the editor must not move the cursor to the end again
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        // a handle of the selected picture: pull it bigger or smaller
        if ev.click_count == 1 && !ev.modifiers.shift && self.start_pic_resize(ev.position) {
            cx.notify();
            return;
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

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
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

    // ---------------------------------------------------------------- ime helpers

    /// The ime range in utf16, safe when the text changed under it.
    fn marked_utf16(&self, flat: &str) -> Option<Range<usize>> {
        let m = self.marked.as_ref()?;
        let fl = |i: usize| {
            let mut i = i.min(flat.len());
            while !flat.is_char_boundary(i) {
                i -= 1;
            }
            utf16_len(&flat[..i])
        };
        Some(fl(m.start)..fl(m.end.max(m.start)))
    }

    fn flat_utf16_to_pos(&self, flat: &str, u16: usize) -> Pos {
        self.doc.from_flat(byte_of_utf16(flat, u16))
    }

    fn pos_to_utf16(&self, flat: &str, p: Pos) -> usize {
        utf16_len(&flat[..self.doc.to_flat(p).min(flat.len())])
    }
}

impl gpui::EntityInputHandler for RichEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let flat = self.doc.flat_text();
        let (s, e) = (
            byte_of_utf16(&flat, range.start),
            byte_of_utf16(&flat, range.end),
        );
        *adjusted = Some(utf16_len(&flat[..s])..utf16_len(&flat[..e.max(s)]));
        Some(flat[s..e.max(s)].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let flat = self.doc.flat_text();
        let (a, b) = self.selection();
        Some(UTF16Selection {
            range: self.pos_to_utf16(&flat, a)..self.pos_to_utf16(&flat, b),
            reversed: self.head < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let flat = self.doc.flat_text();
        self.marked_utf16(&flat)
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flat = self.doc.flat_text();
        if let Some(r) = range.or_else(|| self.marked_utf16(&flat)) {
            self.anchor = self.flat_utf16_to_pos(&flat, r.start);
            self.head = self.flat_utf16_to_pos(&flat, r.end);
        }
        let composing = self.marked.take().is_some();
        // newlines from the ime or a paste become new blocks, other control chars go
        self.edit(EditKind::Typing, cx, |e| {
            e.replace_selection(text);
        });
        if !composing {
            self.auto_emoticon(text, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flat = self.doc.flat_text();
        if let Some(r) = range.or_else(|| self.marked_utf16(&flat)) {
            self.anchor = self.flat_utf16_to_pos(&flat, r.start);
            self.head = self.flat_utf16_to_pos(&flat, r.end);
        }
        self.edit(EditKind::Typing, cx, |e| {
            let (start, end) = e.replace_selection(text);
            let (s, t) = (e.doc.to_flat(start), e.doc.to_flat(end));
            e.marked = (!text.is_empty()).then_some(s..t);
            if let Some(sel) = new_selected {
                let inserted = e.doc.flat_text();
                let base = utf16_len(&inserted[..s]);
                e.anchor = e.flat_utf16_to_pos(&inserted, base + sel.start);
                e.head = e.flat_utf16_to_pos(&inserted, base + sel.end);
            }
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element_bounds: gpui::Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::Bounds<Pixels>> {
        let flat = self.doc.flat_text();
        let p = self.flat_utf16_to_pos(&flat, range.start);
        let (pt, h) = self.layout_do(|l| l.caret(p))?;
        Some(gpui::Bounds::new(
            element_bounds.origin + pt,
            gpui::size(gpui::px(2.), h),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let p = self.hit(point)?;
        let flat = self.doc.flat_text();
        Some(self.pos_to_utf16(&flat, p))
    }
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

/// The right click menu of the text: suggestions for a wrong word first, then the
/// clipboard.
fn spell_menu(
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
            menu = menu.item(PopupMenuItem::new("No suggestions").disabled(true));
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
            PopupMenuItem::new("Add to dictionary")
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
    menu.item(item("Cut", IconName::Scissors, ClipCmd::Cut))
        .item(item("Copy", IconName::Copy, ClipCmd::Copy))
        .item(item("Paste", IconName::ClipboardPaste, ClipCmd::Paste))
}

#[cfg(test)]
mod tests {
    use super::*;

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
