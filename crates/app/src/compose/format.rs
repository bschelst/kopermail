// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The formatting ribbon of the compose window, on top of the rich editor: styles
//! (Normal, Heading 1-3, Quote), font, size, bold, italic, underline, strikethrough,
//! colours, lists, indent, alignment, links, and signatures and templates.

use lang::{tk, tr};
use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement, Styled, div,
    prelude::FluentBuilder as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};
use richtext::{Align, Doc, Kind};
use settings::{Signature, Template};

use super::ComposeView;
use super::bar::name_from;
use crate::theme::Palette;

const FONTS: &[&str] = &[
    "Aptos",
    "Calibri",
    "Arial",
    "Segoe UI",
    "Verdana",
    "Tahoma",
    "Georgia",
    "Times New Roman",
    "Courier New",
];
/// width of an icon button with a menu caret (the colour pickers)
const CARET_ICON_W: f32 = 38.;
const SIZES: &[u16] = &[8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];
const COLORS: &[(&str, u32)] = &[
    (tk!("Black"), 0x000000),
    (tk!("White"), 0xffffff),
    (tk!("Dark gray"), 0x595959),
    (tk!("Red"), 0xc50f1f),
    (tk!("Dark red"), 0x750b1c),
    (tk!("Orange"), 0xca5010),
    (tk!("Gold"), 0xc19c00),
    (tk!("Green"), 0x107c10),
    (tk!("Teal"), 0x038387),
    (tk!("Blue"), 0x0f6cbd),
    (tk!("Dark blue"), 0x003966),
    (tk!("Purple"), 0x5c2e91),
];
const HIGHLIGHTS: &[(&str, u32)] = &[
    (tk!("Yellow"), 0xffff00),
    (tk!("Bright green"), 0x00ff00),
    (tk!("Turquoise"), 0x00ffff),
    (tk!("Pink"), 0xff00ff),
    (tk!("Light gray"), 0xd9d9d9),
];
const STYLES: &[(&str, Kind)] = &[
    (tk!("Normal"), Kind::Paragraph),
    (tk!("Heading 1"), Kind::Heading(1)),
    (tk!("Heading 2"), Kind::Heading(2)),
    (tk!("Heading 3"), Kind::Heading(3)),
    (tk!("Quote"), Kind::Quote),
];

/// A stored signature as html for the start text of a new mail.
pub(crate) fn snippet_html(text: &str) -> String {
    // an outlook signature is its drawn picture in the editor, see sig_exact
    if settings::is_exact_signature(text) {
        return super::sig_exact::placeholder_html(text);
    }
    richtext::to_html(&snippet_doc(text))
}

/// A stored signature or template as a document. Old ones were markdown, new ones html.
pub(crate) fn snippet_doc(text: &str) -> Doc {
    if settings::is_exact_signature(text) {
        richtext::from_html(&super::sig_exact::placeholder_html(text))
    } else if text.trim_start().starts_with('<') {
        // its pictures as cid ones, the compose window adds them as inline attachments
        richtext::from_html(&super::sig_exact::editable_html(text))
    } else {
        richtext::from_html(&mail::format::markdown_to_html(text))
    }
}

type Act = Box<dyn Fn(&mut crate::editor::RichEditor, &mut Context<crate::editor::RichEditor>)>;
/// label, ticked, what it does
type MenuItem = (String, bool, Act);

/// Format controls of the compose ribbon.
pub(crate) struct FormatParts {
    pub style: AnyElement,
    pub font: AnyElement,
    pub size: AnyElement,
    pub bold: AnyElement,
    pub italic: AnyElement,
    pub underline: AnyElement,
    pub strike: AnyElement,
    pub highlight: AnyElement,
    pub color: AnyElement,
    pub bullets: AnyElement,
    pub numbers: AnyElement,
    pub outdent: AnyElement,
    pub indent: AnyElement,
    pub align_left: AnyElement,
    pub align_center: AnyElement,
    pub align_right: AnyElement,
    pub align_justify: AnyElement,
    pub quote: AnyElement,
    pub link: AnyElement,
    pub clear: AnyElement,
    /// the four align buttons as one menu, for a narrow bar
    pub align_menu: AnyElement,
    /// lists, strike, clear, indent and quote in one menu, for a narrow bar
    pub more: AnyElement,
}

impl ComposeView {
    fn with_editor(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::editor::RichEditor, &mut Context<crate::editor::RichEditor>),
    ) {
        self.editor.update(cx, f);
    }

    /// A signature goes on its own lines with an empty line above it.
    pub(super) fn insert_signature(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(put) = &mut self.sigs_put {
            put.push(text.to_owned());
        }
        let mut doc = Doc::new();
        doc.blocks.extend(snippet_doc(text).blocks);
        self.with_editor(cx, |e, cx| e.insert_doc(&doc, cx));
    }

    pub(super) fn save_template(&mut self, cx: &mut Context<Self>) {
        let (text, html) = {
            let e = self.editor.read(cx);
            (e.text(), e.html())
        };
        if text.trim().is_empty() {
            self.error = Some(tr!("Write something first, then save it as a template").into());
            return;
        }
        let subject = self.subject.read(cx).value().to_string();
        let name = if subject.trim().is_empty() {
            name_from(&text, tr!("Template"))
        } else {
            subject.trim().chars().take(40).collect()
        };
        let t = Template {
            name: name.clone(),
            subject,
            body: html,
            accounts: Vec::new(),
            // for the same kind of mail as this one
            kind: super::tpl_part::kind_of(self.started_as()),
            signature: None,
        };
        self.templates.retain(|x| x.name != name);
        self.templates.push(t.clone());
        let _ = self.shell.update(cx, |s, cx| {
            s.update_settings(
                move |st| {
                    st.mail.templates.retain(|x| x.name != t.name);
                    st.mail.templates.push(t);
                },
                cx,
            );
        });
        self.status = Some(tr!("Saved as template \"{name}\"", name = name));
    }

    pub(super) fn save_signature(&mut self, cx: &mut Context<Self>) {
        let (text, html) = {
            let e = self.editor.read(cx);
            (e.text(), e.html())
        };
        if text.trim().is_empty() {
            self.error = Some(tr!("Write the signature in the text first").into());
            return;
        }
        let name = name_from(&text, tr!("Signature"));
        let sig = Signature {
            name: name.clone(),
            text: html,
            accounts: Vec::new(),
        };
        self.signatures.retain(|s| s.name != name);
        self.signatures.push(sig.clone());
        let _ = self.shell.update(cx, |s, cx| {
            s.update_settings(
                move |st| {
                    st.mail.signatures.retain(|x| x.name != sig.name);
                    st.mail.signatures.push(sig);
                },
                cx,
            );
        });
        self.status = Some(tr!(
            "Saved as signature \"{name}\", pick defaults in Settings, Mail", name = name));
    }

    fn apply_link(&mut self, cx: &mut Context<Self>) {
        let url = self.hyperlink.read(cx).value().trim().to_string();
        let full = if url.contains("://") || url.starts_with("mailto:") {
            url
        } else if url.contains('@') {
            format!("mailto:{url}")
        } else {
            format!("https://{url}")
        };
        match mail::format::safe_link(&full) {
            Some(u) => {
                self.with_editor(cx, |e, cx| e.set_link(Some(u), cx));
                self.show_hyperlink = false;
                self.error = None;
            }
            None => self.error = Some(tr!("That is not a web or mail address").into()),
        }
        cx.notify();
    }

    pub(super) fn hyperlink_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if !self.show_hyperlink {
            return h_flex();
        }
        h_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.muted).child(tr!("Link to")))
            .child(div().flex_1().child(Input::new(&self.hyperlink).small()))
            .child(
                Button::new("hyperlink-apply")
                    .label(tr!("Insert"))
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, _, cx| v.apply_link(cx))),
            )
            .child(
                Button::new("hyperlink-remove")
                    .label(tr!("Remove link"))
                    .small()
                    .danger().outline()
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.with_editor(cx, |e, cx| e.set_link(None, cx));
                        v.show_hyperlink = false;
                        cx.notify();
                    })),
            )
    }

    /// The link box under the ribbon, open or shut (the Link button and Ctrl+K).
    pub(super) fn toggle_link_box(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.show_hyperlink = !self.show_hyperlink;
        if self.show_hyperlink {
            let current = self.editor.read(cx).current_style().link.unwrap_or_default();
            self.hyperlink.update(cx, |s, cx| {
                s.set_value(current, window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// All format controls, the ribbon tabs place them.
    pub(super) fn format_parts(&self, cx: &mut Context<Self>) -> FormatParts {
        let style = self.editor.read(cx).current_style();
        let link = Button::new("fmt-link")
            .icon(IconName::Link)
            .label(tr!("Link"))
            .small()
            .when(style.link.is_some(), |b| b.primary())
            .when(style.link.is_none(), |b| b.ghost())
            .tooltip(tr!("Insert link"))
            .on_click(cx.listener(|v, _, window, cx| v.toggle_link_box(window, cx)));
        FormatParts {
            link: link.into_any_element(),
            ..format_parts_for(self.editor.clone(), cx)
        }
    }
}

/// The formatting buttons for any rich editor: the mail window and the signature
/// editor in Settings use the same ones. The link button is a placeholder here.
pub(crate) fn format_parts_for(
    editor: gpui::Entity<crate::editor::RichEditor>,
    cx: &mut gpui::App,
) -> FormatParts {
    {
        let (style, (kind, align)) = {
            let e = editor.read(cx);
            (e.current_style(), e.current_block())
        };
        // same as menu_button, with an icon instead of a text (colour pickers)
        let menu_icon =
            |id: &'static str, icon: IconName, tip: &'static str, items: Vec<MenuItem>| {
                let editor = editor.clone();
                let items = std::rc::Rc::new(items);
                Button::new(id)
                    .icon(icon)
                    .small()
                    .ghost()
                    .tooltip(tip)
                    .dropdown_caret(true)
                    // an icon button is a small square, the caret was squeezed to a
                    // stray tick next to the icon: room for both
                    .w(crate::theme::spx(CARET_ICON_W))
                    .gap_0p5()
                    .dropdown_menu(move |menu, _, _| {
                        let mut menu = menu;
                        for i in 0..items.len() {
                            let (editor, items) = (editor.clone(), items.clone());
                            let (name, on) = (items[i].0.clone(), items[i].1);
                            menu = menu.item(PopupMenuItem::new(name).checked(on).on_click(
                                move |_, window, cx| {
                                    editor.update(cx, |e, cx| (items[i].2)(e, cx));
                                    let f = editor.read(cx).focus.clone();
                                    window.focus(&f, cx);
                                },
                            ));
                        }
                        menu
                    })
            };
        // dropdown helper: every item runs one change on the editor
        let menu_button = |id: &'static str, label: String, items: Vec<MenuItem>| {
            let editor = editor.clone();
            let items = std::rc::Rc::new(items);
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu;
                    for i in 0..items.len() {
                        let (editor, items) = (editor.clone(), items.clone());
                        let (name, on) = (items[i].0.clone(), items[i].1);
                        menu = menu.item(PopupMenuItem::new(name).checked(on).on_click(
                            move |_, window, cx| {
                                editor.update(cx, |e, cx| (items[i].2)(e, cx));
                                let f = editor.read(cx).focus.clone();
                                window.focus(&f, cx);
                            },
                        ));
                    }
                    menu
                })
        };
        let style_label = STYLES
            .iter()
            .find(|(_, k)| *k == kind)
            .map_or(tr!("Normal"), |(n, _)| lang::text(n))
            .to_string();
        let styles: Vec<(String, bool, Act)> = STYLES
            .iter()
            .map(|(n, k)| {
                let k = *k;
                let act: Act = Box::new(move |e, cx| {
                    if e.current_block().0 != k || k == Kind::Paragraph {
                        e.set_kind(k, cx)
                    }
                });
                (lang::text(n).to_string(), kind == k, act)
            })
            .collect();
        let font_now = style.font.as_deref().map(first_family);
        let font_label = font_now.unwrap_or("Aptos").to_owned();
        let fonts: Vec<(String, bool, Act)> = FONTS
            .iter()
            .map(|f| {
                let name = (*f).to_string();
                let set = name.clone();
                let act: Act = Box::new(move |e, cx| {
                    let v = set.clone();
                    e.style(cx, move |s| s.font = Some(v.clone()))
                });
                (
                    name.clone(),
                    font_now.is_some_and(|f| f.eq_ignore_ascii_case(&name)),
                    act,
                )
            })
            .collect();
        let size_now = style.size.unwrap_or(richtext_default_size(kind));
        let sizes: Vec<(String, bool, Act)> = SIZES
            .iter()
            .map(|n| {
                let n = *n;
                let act: Act = Box::new(move |e, cx| e.style(cx, move |s| s.size = Some(n)));
                (n.to_string(), n == size_now, act)
            })
            .collect();
        let aligns: Vec<(String, bool, Act)> = [
            (tr!("Align left"), Align::Left),
            (tr!("Center"), Align::Center),
            (tr!("Align right"), Align::Right),
            (tr!("Justify"), Align::Justify),
        ]
        .into_iter()
        .map(|(n, a)| {
            let act: Act = Box::new(move |e, cx| e.set_align(a, cx));
            (n.to_string(), align == a, act)
        })
        .collect();

        // a toggle button that keeps the focus in the text
        let tool = |id: &'static str, icon: IconName, tip: &'static str, on: bool, act: Act| {
            let editor = editor.clone();
            Button::new(id)
                .icon(icon)
                .small()
                .when(on, |b| b.primary())
                .when(!on, |b| b.ghost())
                .tooltip(tip)
                .on_click(move |_, window, cx| {
                    editor.update(cx, |e, cx| act(e, cx));
                    let f = editor.read(cx).focus.clone();
                    window.focus(&f, cx);
                })
        };
        // the link button needs the window it is in, the caller puts it in
        let link = div().into_any_element();
        let any = |b: Button| b.into_any_element();
        let align_btn = |id: &'static str, icon: IconName, tip: &'static str, a: Align| {
            tool(
                id,
                icon,
                tip,
                align == a,
                Box::new(move |e, cx| e.set_align(a, cx)),
            )
        };
        let align_icon = match align {
            Align::Left => IconName::TextAlignStart,
            Align::Center => IconName::TextAlignCenter,
            Align::Right => IconName::TextAlignEnd,
            Align::Justify => IconName::TextAlignJustify,
        };
        let align_menu = menu_icon("fmt-align", align_icon, tr!("Alignment"), aligns);
        let more_items: Vec<(String, bool, Act)> = vec![
            (
                tr!("Bullets").into(),
                kind == Kind::Bullet,
                Box::new(|e, cx| e.set_kind(Kind::Bullet, cx)),
            ),
            (
                tr!("Numbering").into(),
                kind == Kind::Numbered,
                Box::new(|e, cx| e.set_kind(Kind::Numbered, cx)),
            ),
            (
                tr!("Strikethrough").into(),
                style.strike,
                Box::new(|e, cx| e.toggle(cx, |s| s.strike, |s, v| s.strike = v)),
            ),
            (tr!("Clear all formatting").into(), false, Box::new(|e, cx| e.clear_format(cx))),
            (tr!("Decrease indent").into(), false, Box::new(|e, cx| e.indent(false, cx))),
            (tr!("Increase indent").into(), false, Box::new(|e, cx| e.indent(true, cx))),
            (
                tr!("Quote").into(),
                kind == Kind::Quote,
                Box::new(|e, cx| e.set_kind(Kind::Quote, cx)),
            ),
        ];
        let more = menu_icon("fmt-more", IconName::Ellipsis, tr!("More formatting"), more_items);
        FormatParts {
            align_menu: align_menu.into_any_element(),
            more: more.into_any_element(),
            style: menu_button("fmt-style", style_label, styles).into_any_element(),
            font: menu_button("fmt-font", font_label, fonts).into_any_element(),
            size: menu_button("fmt-size", size_now.to_string(), sizes).into_any_element(),
            bold: any(tool(
                "fmt-bold",
                IconName::Bold,
                tr!("Bold (Ctrl+B)"),
                style.bold,
                Box::new(|e, cx| e.toggle(cx, |s| s.bold, |s, v| s.bold = v)),
            )),
            italic: any(tool(
                "fmt-italic",
                IconName::Italic,
                tr!("Italic (Ctrl+I)"),
                style.italic,
                Box::new(|e, cx| e.toggle(cx, |s| s.italic, |s, v| s.italic = v)),
            )),
            underline: any(tool(
                "fmt-underline",
                IconName::Underline,
                tr!("Underline (Ctrl+U)"),
                style.underline,
                Box::new(|e, cx| e.toggle(cx, |s| s.underline, |s, v| s.underline = v)),
            )),
            strike: any(tool(
                "fmt-strike",
                IconName::Strikethrough,
                tr!("Strikethrough"),
                style.strike,
                Box::new(|e, cx| e.toggle(cx, |s| s.strike, |s, v| s.strike = v)),
            )),
            highlight: super::color_pick::split_button(
                "fmt-highlight",
                editor.clone(),
                super::color_pick::Which::Highlight,
                style.highlight,
                HIGHLIGHTS,
            ),
            color: super::color_pick::split_button(
                "fmt-color",
                editor.clone(),
                super::color_pick::Which::Font,
                style.color,
                COLORS,
            ),
            bullets: any(tool(
                "fmt-bullets",
                IconName::List,
                tr!("Bullets"),
                kind == Kind::Bullet,
                Box::new(|e, cx| e.set_kind(Kind::Bullet, cx)),
            )),
            numbers: any(tool(
                "fmt-numbers",
                IconName::ListOrdered,
                tr!("Numbering"),
                kind == Kind::Numbered,
                Box::new(|e, cx| e.set_kind(Kind::Numbered, cx)),
            )),
            outdent: any(tool(
                "fmt-outdent",
                IconName::ListIndentDecrease,
                tr!("Decrease indent"),
                false,
                Box::new(|e, cx| e.indent(false, cx)),
            )),
            indent: any(tool(
                "fmt-indent",
                IconName::ListIndentIncrease,
                tr!("Increase indent"),
                false,
                Box::new(|e, cx| e.indent(true, cx)),
            )),
            align_left: any(align_btn(
                "fmt-al",
                IconName::TextAlignStart,
                tr!("Align left"),
                Align::Left,
            )),
            align_center: any(align_btn(
                "fmt-ac",
                IconName::TextAlignCenter,
                tr!("Center"),
                Align::Center,
            )),
            align_right: any(align_btn(
                "fmt-ar",
                IconName::TextAlignEnd,
                tr!("Align right"),
                Align::Right,
            )),
            align_justify: any(align_btn(
                "fmt-aj",
                IconName::TextAlignJustify,
                tr!("Justify"),
                Align::Justify,
            )),
            quote: any(tool(
                "fmt-quote",
                IconName::Quote,
                tr!("Quote"),
                kind == Kind::Quote,
                Box::new(|e, cx| e.set_kind(Kind::Quote, cx)),
            )),
            link: link.into_any_element(),
            clear: any(tool(
                "fmt-clear",
                IconName::Eraser,
                tr!("Clear all formatting"),
                false,
                Box::new(|e, cx| e.clear_format(cx)),
            )),
        }
    }
}

fn richtext_default_size(kind: Kind) -> u16 {
    match kind {
        Kind::Heading(1) => 20,
        Kind::Heading(2) => 16,
        Kind::Heading(_) => 14,
        _ => crate::editor::layout::DEFAULT_PT,
    }
}

/// The first name of a css font list, a saved draft comes back with the whole list and that
/// did not fit on the button.
fn first_family(list: &str) -> &str {
    let quotes = |c: char| c == '"' || c == '\'' || c.is_whitespace();
    list.split(',').map(|f| f.trim_matches(quotes)).find(|f| !f.is_empty()).unwrap_or("Aptos")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_font_button_has_one_name() {
        assert_eq!(first_family("Aptos, Calibri, sans-serif"), "Aptos");
        assert_eq!(first_family("\"Segoe UI\", Arial"), "Segoe UI");
        assert_eq!(first_family("'Times New Roman'"), "Times New Roman");
        assert_eq!(first_family("Georgia"), "Georgia");
        assert_eq!(first_family(" , "), "Aptos");
    }

    #[test]
    fn snippets_old_and_new() {
        let old = snippet_doc("**Bart**\nCEO");
        assert!(old.blocks[0].runs[0].style.bold);
        let new = snippet_doc("<div><i>Bart</i></div><div>CEO</div>");
        assert_eq!(new.flat_text(), "Bart\nCEO");
        assert!(new.blocks[0].runs[0].style.italic);
    }
}
