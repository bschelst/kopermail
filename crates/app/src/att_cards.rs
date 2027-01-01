// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Attachment cards like outlook: a tile in the colour of the program (Word blue,
//! Excel green, ...), the name cut in the middle so the extension stays, the size
//! under it, and a chevron with the menu. A click selects, a double click previews.
//! Used by the reading pane and the mail window, the tile and plain card also by a
//! new mail.

use lang::tr;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window, div, px, rgb,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::attachments::AttachmentInfo;

use crate::state::Shell;
use crate::theme::Palette;

/// the width of a card, like outlook; in a narrow pane two still fit next to each other
pub(crate) const CARD_W: f32 = 236.;
const CARD_MIN_W: f32 = 190.;
const TILE: f32 = 32.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Word,
    Excel,
    PowerPoint,
    Pdf,
    Archive,
    Image,
    Text,
    Audio,
    Video,
    Calendar,
    Mail,
    Other,
}

/// the kind of a file, by its extension first, else by its content type
pub(crate) fn kind_of(name: &str, content_type: &str) -> FileKind {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let by_ext = match ext.as_str() {
        "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "rtf" => Some(FileKind::Word),
        "xls" | "xlsx" | "xlsm" | "xlsb" | "csv" | "ods" => Some(FileKind::Excel),
        "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "odp" => Some(FileKind::PowerPoint),
        "pdf" => Some(FileKind::Pdf),
        "zip" | "7z" | "rar" | "gz" | "tgz" | "tar" | "bz2" | "xz" | "zst" => Some(FileKind::Archive),
        "png" | "jpg" | "jpeg" | "jpe" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "heic"
        | "ico" => Some(FileKind::Image),
        "txt" | "log" | "md" | "json" | "xml" | "yaml" | "yml" | "ini" | "cfg" | "conf" => {
            Some(FileKind::Text)
        }
        "mp3" | "wav" | "m4a" | "ogg" | "flac" | "aac" | "wma" | "opus" => Some(FileKind::Audio),
        "mp4" | "mov" | "avi" | "mkv" | "webm" | "wmv" | "m4v" => Some(FileKind::Video),
        "ics" | "vcs" => Some(FileKind::Calendar),
        "eml" | "msg" => Some(FileKind::Mail),
        _ => None,
    };
    if let Some(k) = by_ext {
        return k;
    }
    let ct = content_type.to_ascii_lowercase();
    match ct.split('/').next().unwrap_or("") {
        "image" => FileKind::Image,
        "audio" => FileKind::Audio,
        "video" => FileKind::Video,
        "text" if ct.contains("calendar") => FileKind::Calendar,
        "text" => FileKind::Text,
        "message" => FileKind::Mail,
        _ if ct.contains("pdf") => FileKind::Pdf,
        _ if ct.contains("zip") => FileKind::Archive,
        _ => FileKind::Other,
    }
}

/// the colour of the tile and what is on it: a letter for the office files, else an icon
pub(crate) fn kind_look(k: FileKind) -> (Hsla, Option<&'static str>, IconName) {
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    match k {
        FileKind::Word => (c(0x185ABD), Some("W"), IconName::FileText),
        FileKind::Excel => (c(0x107C41), Some("X"), IconName::FileSpreadsheet),
        FileKind::PowerPoint => (c(0xC43E1C), Some("P"), IconName::Presentation),
        FileKind::Pdf => (c(0xD13438), Some("PDF"), IconName::FileText),
        FileKind::Archive => (c(0x8E6A00), None, IconName::FileArchive),
        FileKind::Image => (c(0x8764B8), None, IconName::FileImage),
        FileKind::Text => (c(0x5C6670), None, IconName::FileText),
        FileKind::Audio => (c(0x038387), None, IconName::FileMusic),
        FileKind::Video => (c(0x5C2E91), None, IconName::FileVideoCamera),
        FileKind::Calendar => (c(0x0F6CBD), None, IconName::CalendarDays),
        FileKind::Mail => (c(0x0078D4), None, IconName::Mail),
        FileKind::Other => (c(0x6B7280), None, IconName::File),
    }
}

/// The coloured tile of a file: a letter for the office files, else an icon
pub(crate) fn file_tile(name: &str, content_type: &str) -> gpui::Div {
    let (colour, letter, icon) = kind_look(kind_of(name, content_type));
    div()
        .flex_none()
        .size(px(TILE))
        .rounded(px(4.))
        .bg(colour)
        .text_color(gpui::white())
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match letter {
            Some(l) => d
                .font_weight(FontWeight::BOLD)
                .text_size(px(if l.len() > 1 { 10. } else { 15. }))
                .child(l),
            None => d.child(gpui_kit::component::Icon::new(icon).size(px(18.))),
        })
}

/// A card for a file of a new mail: same size and tile as in the reading pane, the
/// name (stem cut, extension stays) and a grey line under it. The caller adds the
/// click, the tooltip and its buttons
pub(crate) fn plain_card(
    id: impl Into<gpui::ElementId>,
    name: &str,
    content_type: &str,
    note: String,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let raised = p.raised;
    let (stem, ext) = crate::views::reader::split_ext(name);
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .child(
            h_flex()
                .min_w_0()
                .text_sm()
                .child(div().min_w_0().truncate().child(SharedString::from(stem)))
                .child(div().flex_none().child(SharedString::from(ext))),
        )
        .child(div().text_xs().text_color(p.muted).child(SharedString::from(note)));
    h_flex()
        .id(id)
        .flex_1()
        .min_w(crate::theme::spx(CARD_MIN_W))
        .max_w(crate::theme::spx(CARD_W))
        .h(crate::theme::spx(52.))
        .pl_2()
        .pr_1()
        .gap_2()
        .items_center()
        .border_1()
        .rounded(px(4.))
        .border_color(p.border)
        .bg(p.surface)
        .hover(move |s| s.bg(raised))
        .child(file_tile(name, content_type))
        .child(text)
}

thread_local! {
    /// the selected cards per place and mail ("r:<id>", "w:<id>")
    static SELECTED: RefCell<HashMap<String, HashSet<String>>> = RefCell::new(HashMap::new());
}

fn is_selected(key: &str, id: &str) -> bool {
    SELECTED.with(|s| s.borrow().get(key).is_some_and(|set| set.contains(id)))
}

/// a click: only this one, ctrl adds or takes it away
fn select(key: &str, id: &str, add: bool) {
    SELECTED.with(|s| {
        let mut s = s.borrow_mut();
        // the selection of other mails is not kept
        s.retain(|k, _| k == key);
        let set = s.entry(key.to_owned()).or_default();
        if add {
            if !set.remove(id) {
                set.insert(id.to_owned());
            }
        } else {
            set.clear();
            set.insert(id.to_owned());
        }
    });
}

fn select_all(key: &str, ids: impl IntoIterator<Item = String>) {
    SELECTED.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|k, _| k == key);
        s.insert(key.to_owned(), ids.into_iter().collect());
    });
}

/// what a preview does in this window: the viewer of the reader or of the mail window
pub(crate) type OnPreview = Rc<dyn Fn(AttachmentInfo, &mut Window, &mut App)>;

/// Everything the cards of one mail share.
#[derive(Clone)]
pub(crate) struct Cards {
    /// "r" reading pane, "w" mail window
    pub place: &'static str,
    pub mid: String,
    /// the account the mail is of, a mail window can have an other one than the main window
    pub account: String,
    pub list: Rc<Vec<AttachmentInfo>>,
    pub shell: WeakEntity<Shell>,
    pub on_preview: OnPreview,
    /// what Download did: Some(path) saved, None still saving
    pub saved: Rc<HashMap<String, Option<std::path::PathBuf>>>,
    /// false while a preview lies over the cards: a name tooltip shown at the double
    /// click stayed over the preview (it does not know it is covered)
    pub tips: bool,
}

/// the Download state of the files of a mail, by attachment id
pub(crate) fn saved_map(
    shell: &Shell,
    account: &str,
    mid: &str,
    list: &[AttachmentInfo],
) -> HashMap<String, Option<std::path::PathBuf>> {
    list.iter()
        .filter_map(|a| match crate::mail_ops::save_state(shell, account, mid, &a.id) {
            (Some(p), _) => Some((a.id.clone(), Some(p))),
            (None, true) => Some((a.id.clone(), None)),
            (None, false) => None,
        })
        .collect()
}

impl Cards {
    fn key(&self) -> String {
        format!("{}:{}", self.place, self.mid)
    }

    fn with_shell(&self, cx: &mut App, f: impl FnOnce(&mut Shell, &mut gpui::Context<Shell>)) {
        let _ = self.shell.update(cx, f);
    }

    /// The card of attachment `i`.
    pub(crate) fn card(&self, i: usize, p: &Palette) -> AnyElement {
        let Some(a) = self.list.get(i).cloned() else {
            return div().into_any_element();
        };
        let key = self.key();
        let selected = is_selected(&key, &a.id);
        let tile = file_tile(&a.name, &a.content_type);
        let size = if a.link.is_some() {
            tr!("Cloud file").to_owned()
        } else if a.is_item {
            tr!("Attached item").to_owned()
        } else {
            let size = crate::views::list_columns::size_label(a.size);
            match self.saved.get(&a.id) {
                Some(Some(_)) => tr!("{size} · Saved", size = size),
                Some(None) => format!("{size} · Saving..."),
                None => size,
            }
        };
        let full = SharedString::from(a.name.clone());
        let tips = self.tips;
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .child({
                // only the stem is cut, at the width the card has, the extension stays in
                // view. first cutting in the middle too gave two "…" on a narrow card
                let (stem, ext) = crate::views::reader::split_ext(&a.name);
                h_flex()
                    .id((SharedString::from(format!("{}-att-name", self.place)), i))
                    .min_w_0()
                    .text_sm()
                    .when(tips, |d| {
                        d.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(full.clone())
                                .build(window, cx)
                        })
                    })
                    .child(div().min_w_0().truncate().child(SharedString::from(stem)))
                    .child(div().flex_none().child(SharedString::from(ext)))
            })
            .child(div().text_xs().text_color(p.muted).child(SharedString::from(size)));
        let (me, id) = (self.clone(), a.id.clone());
        let a2 = a.clone();
        let shield = risk_of(&a).map(|why| {
            let why = SharedString::from(why);
            div()
                .id((SharedString::from(format!("{}-att-risky", self.place)), i))
                .flex_none()
                .text_color(p.muted)
                .child(gpui_kit::component::Icon::new(IconName::ShieldAlert).size(px(14.)))
                .when(tips, |d| {
                    d.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(why.clone()).build(window, cx)
                    })
                })
        });
        h_flex()
            .id((SharedString::from(format!("{}-att", self.place)), i))
            .flex_1()
            .min_w(crate::theme::spx(CARD_MIN_W))
            .max_w(crate::theme::spx(CARD_W))
            .h(crate::theme::spx(52.))
            .pl_2()
            .pr_1()
            .gap_2()
            .items_center()
            .border_1()
            .rounded(px(4.))
            .cursor_pointer()
            .map(|d| {
                if selected {
                    d.border_color(p.accent).bg(p.selected)
                } else {
                    d.border_color(p.border).bg(p.surface).hover(|s| s.bg(p.raised))
                }
            })
            .on_click(move |ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    me.preview(a2.clone(), window, cx);
                    return;
                }
                select(&me.key(), &id, ev.modifiers().secondary());
                window.refresh();
            })
            .child(tile)
            .child(text)
            .children(shield)
            .child(self.chevron(i, a))
            .into_any_element()
    }

    fn chevron(&self, i: usize, a: AttachmentInfo) -> impl gpui::IntoElement {
        let me = self.clone();
        Button::new((SharedString::from(format!("{}-att-more", self.place)), i))
            .icon(IconName::ChevronDown)
            .xsmall()
            .ghost()
            .tooltip(tr!("More actions"))
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, icon: IconName, f: fn(&Cards, AttachmentInfo, &mut Window, &mut App)| {
                    let (c, a) = (me.clone(), a.clone());
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, window, cx| f(&c, a.clone(), window, cx))
                };
                // a risky file: open and print are there but grey, the reason under them
                let risk = risk_of(&a);
                let mut m = menu
                    .item(item(tr!("Preview"), IconName::Eye, |c, a, w, cx| c.preview(a, w, cx)))
                    .item(item(tr!("Open"), IconName::ExternalLink, |c, a, _, cx| c.open(a, cx)).disabled(risk.is_some()));
                if crate::att_actions::has_bytes(&a) {
                    m = m.item(
                        item(tr!("Quick print"), IconName::Printer, |c, a, _, cx| {
                            let mid = c.mid.clone();
                            c.with_shell(cx, |s, cx| s.quick_print_attachment(&c.account, mid, a, cx));
                        })
                        .disabled(risk.is_some()),
                    );
                }
                if let Some(why) = risk {
                    m = m.item(PopupMenuItem::label(tr!("{why}. Save it first.", why = why)));
                }
                if crate::att_actions::has_bytes(&a) {
                    m = m
                        .separator()
                        .item(item(tr!("Save as..."), IconName::Save, |c, a, _, cx| {
                            let mid = c.mid.clone();
                            c.with_shell(cx, |s, cx| s.save_attachment_as(&c.account, mid, a, cx));
                        }));
                    m = match me.saved.get(&a.id).cloned().flatten() {
                        // a saved .desktop or .sh can run code: the same rule as open and preview,
                        // the user opens such one himself from the folder. only a info line, no button
                        Some(path) if crate::mail_ops::is_risky_file(&path.to_string_lossy()) => m.item(
                            PopupMenuItem::label(tr!("Saved, open it yourself from the folder")),
                        ),
                        Some(path) => m.item(
                            PopupMenuItem::new(tr!("Open saved file"))
                                .icon(IconName::Check)
                                .on_click(move |_, _, cx| cx.open_with_system(&path)),
                        ),
                        None => m.item(item(tr!("Download"), IconName::Download, |c, a, _, cx| {
                            let mid = c.mid.clone();
                            c.with_shell(cx, |s, cx| s.save_attachment_of(&c.account, mid, a, cx));
                        })),
                    };
                } else {
                    m = m.separator();
                    // a file over the limit: say why there is no save, in stead of nothing
                    if a.link.is_none() && !a.is_item {
                        m = m.item(PopupMenuItem::label(too_big_line()));
                    }
                }
                m.item(item(tr!("Save all attachments..."), IconName::FolderDown, |c, _, _, cx| {
                    let (mid, list) = (c.mid.clone(), c.list.to_vec());
                    c.with_shell(cx, |s, cx| s.save_all_attachments(c.account.clone(), mid, list, cx));
                }))
                .separator()
                .item(item(tr!("Copy"), IconName::Copy, |c, a, _, cx| {
                    let mid = c.mid.clone();
                    c.with_shell(cx, |s, cx| s.copy_attachment(&c.account, mid, a, cx));
                }))
                .item(item(tr!("Select all"), IconName::ListChecks, |c, _, w, _| {
                    select_all(&c.key(), c.list.iter().map(|a| a.id.clone()));
                    w.refresh();
                }))
            })
    }

    /// Preview or the double click. A risky file the app can not show itself is not
    /// handed on to open, the user gets the reason in stead
    fn preview(&self, a: AttachmentInfo, window: &mut Window, cx: &mut App) {
        if let Some(why) = risk_of(&a).filter(|_| !shown_inside(&a)) {
            let msg = mail::attachments::not_opened_notice(&a.name, why);
            self.with_shell(cx, |s, cx| {
                s.notice = Some(msg);
                cx.notify();
            });
            return;
        }
        (self.on_preview)(a, window, cx);
    }

    /// Open: with its program, a cloud file in the browser
    fn open(&self, a: AttachmentInfo, cx: &mut App) {
        let mid = self.mid.clone();
        self.with_shell(cx, |s, cx| match a.link.clone() {
            Some(url) => s.open_link(&url, cx),
            None => s.open_attachment_of(&self.account, mid, a, cx),
        });
    }
}

/// the grey line in the menu of a file over the download limit
fn too_big_line() -> String {
    let mb = mail::attachments::MAX_DOWNLOAD_BYTES / (1024 * 1024);
    tr!("Too big to save here (over {mb} MB)", mb = mb)
}

/// why this attachment is not opened from here, None when it can be. A cloud file opens
/// in the browser and an attached mail is fetched as .eml, those never are refused
fn risk_of(a: &AttachmentInfo) -> Option<&'static str> {
    if a.link.is_some() || a.is_item {
        return None;
    }
    mail::attachments::risky_reason(&a.name)
}

/// the picture viewer or the preview of the app shows it, nothing runs then
fn shown_inside(a: &AttachmentInfo) -> bool {
    crate::att_actions::has_bytes(a)
        && (crate::att_actions::viewer_picture(a) || crate::docviewer::can_preview(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension_then_type() {
        assert_eq!(kind_of("Plan.DOCX", ""), FileKind::Word);
        assert_eq!(kind_of("budget.xlsx", ""), FileKind::Excel);
        assert_eq!(kind_of("deck.pptx", ""), FileKind::PowerPoint);
        assert_eq!(kind_of("scan.pdf", ""), FileKind::Pdf);
        assert_eq!(kind_of("logs.zip", ""), FileKind::Archive);
        assert_eq!(kind_of("photo.jpeg", ""), FileKind::Image);
        assert_eq!(kind_of("notes.txt", ""), FileKind::Text);
        assert_eq!(kind_of("call.mp3", ""), FileKind::Audio);
        assert_eq!(kind_of("demo.mp4", ""), FileKind::Video);
        assert_eq!(kind_of("invite.ics", ""), FileKind::Calendar);
        assert_eq!(kind_of("fwd.eml", ""), FileKind::Mail);
        assert_eq!(kind_of("fwd.msg", ""), FileKind::Mail);
        assert_eq!(kind_of("thing.bin", ""), FileKind::Other);
        // no extension: the content type
        assert_eq!(kind_of("scan", "application/pdf"), FileKind::Pdf);
        assert_eq!(kind_of("picture", "image/png"), FileKind::Image);
        assert_eq!(kind_of("meeting", "text/calendar"), FileKind::Calendar);
        assert_eq!(kind_of("Re: hello", "message/rfc822"), FileKind::Mail);
        assert_eq!(kind_of("x", ""), FileKind::Other);
    }

    #[test]
    fn office_files_get_a_letter() {
        assert_eq!(kind_look(FileKind::Word).1, Some("W"));
        assert_eq!(kind_look(FileKind::Excel).1, Some("X"));
        assert_eq!(kind_look(FileKind::PowerPoint).1, Some("P"));
        assert_eq!(kind_look(FileKind::Image).1, None);
        // each kind its own colour
        let all = [
            FileKind::Word, FileKind::Excel, FileKind::PowerPoint, FileKind::Pdf,
            FileKind::Archive, FileKind::Image, FileKind::Text, FileKind::Audio,
            FileKind::Video, FileKind::Calendar, FileKind::Mail, FileKind::Other,
        ];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(kind_look(*a).0, kind_look(*b).0, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn selection_click_and_ctrl_click() {
        select("t:1", "a", false);
        select("t:1", "b", true);
        assert!(is_selected("t:1", "a") && is_selected("t:1", "b"));
        select("t:1", "b", true);
        assert!(!is_selected("t:1", "b"));
        select("t:1", "c", false);
        assert!(!is_selected("t:1", "a") && is_selected("t:1", "c"));
        select_all("t:1", ["x".to_owned(), "y".to_owned()]);
        assert!(is_selected("t:1", "x") && !is_selected("t:1", "c"));
        // another mail: the old selection is gone
        select("t:2", "z", false);
        assert!(!is_selected("t:1", "x"));
    }
}
