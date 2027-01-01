// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The compose window laid out like outlook: ribbon tabs Message, Insert, Format text,
//! Options; then Send and Discard; then To with Cc and Bcc at its end, and the subject.

use lang::tr;
use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement, Styled, div,
    prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use mail::Importance;

use super::ComposeView;
use crate::ribbon;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Tab {
    #[default]
    Message,
    Insert,
    Format,
    Draw,
    Options,
}

/// The groups of the big ribbon, collected for the strip that can scroll.
#[derive(Default)]
struct Groups(Vec<AnyElement>);

impl ParentElement for Groups {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl FluentBuilder for Groups {}

impl ComposeView {
    fn tab_button(
        &self,
        tab: Tab,
        label: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ribbon::tab(("compose-tab", tab as usize), label, self.tab == tab, p)
            .on_click(cx.listener(move |v, _, _, cx| {
                v.tab = tab;
                // the other tab starts at its first button
                v.strip_scroll.set_offset(Default::default());
                // in the main window the ribbon shows this mail's tabs again
                if let Some(shell) = v.shell.upgrade() {
                    shell.update(cx, |s, cx| {
                        s.ribbon_compose = true;
                        cx.notify();
                    });
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn attach_button(&self, cx: &mut Context<Self>) -> AnyElement {
        ribbon::sized("rb-attach", IconName::Paperclip, tr!("Attach file"), true)
            .on_click(cx.listener(|v, _, window, cx| v.attach(window, cx)))
            .into_any_element()
    }

    fn picture_button(&self, cx: &mut Context<Self>) -> AnyElement {
        ribbon::sized("rb-picture", IconName::Image, tr!("Pictures"), true)
            .tooltip(tr!("Put a picture in the text"))
            .on_click(cx.listener(|v, _, window, cx| v.insert_pictures(window, cx)))
            .into_any_element()
    }

    fn share_button(&self, cx: &mut Context<Self>) -> AnyElement {
        ribbon::sized("rb-share", IconName::CloudUpload, tr!("Share link"), true)
            .tooltip(tr!("Attach a OneDrive or SharePoint file as a link"))
            .on_click(cx.listener(|v, _, _, cx| {
                v.show_link_input = !v.show_link_input;
                cx.notify();
            }))
            .into_any_element()
    }

    fn importance_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let high = self.importance == Importance::High;
        let low = self.importance == Importance::Low;
        // with their name in the big ribbon, like outlook; only the icon in the line
        let importance = |id: &'static str, icon: IconName, label: &'static str, on: bool| {
            if ribbon::is_big() {
                ribbon::button(id, icon, label).when(on, |b| b.primary())
            } else {
                ribbon::icon(id, icon, label, on)
            }
        };
        vec![
            importance("rb-high", IconName::TriangleAlert, tr!("High importance"), high)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.importance = if high {
                        Importance::Normal
                    } else {
                        Importance::High
                    };
                    cx.notify();
                }))
                .into_any_element(),
            importance("rb-low", IconName::ArrowDown, tr!("Low importance"), low)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.importance = if low {
                        Importance::Normal
                    } else {
                        Importance::Low
                    };
                    cx.notify();
                }))
                .into_any_element(),
        ]
    }

    fn format_choice(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let html = self.html;
        vec![
            ribbon::button("rb-html", IconName::Paintbrush, "HTML")
                .when(html, |b| b.primary())
                .on_click(cx.listener(|v, _, _, cx| {
                    v.html = true;
                    cx.notify();
                }))
                .into_any_element(),
            ribbon::button("rb-plain", IconName::FileText, tr!("Plain text"))
                .when(!html, |b| b.primary())
                .on_click(cx.listener(|v, _, _, cx| {
                    v.html = false;
                    cx.notify();
                }))
                .into_any_element(),
        ]
    }

    /// The tab titles of a mail being written: in its own window above its ribbon,
    /// in the main window behind Home, View and Help.
    pub(crate) fn ribbon_tab_buttons(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            self.tab_button(Tab::Message, tr!("Message"), p, cx),
            self.tab_button(Tab::Insert, tr!("Insert"), p, cx),
            self.tab_button(Tab::Format, tr!("Format text"), p, cx),
            self.tab_button(Tab::Draw, tr!("Draw"), p, cx),
            self.tab_button(Tab::Options, tr!("Options"), p, cx),
        ]
    }

    /// Tabs and buttons, for a mail in a window of its own.
    pub(super) fn ribbon_view(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(ribbon::tabs(p).children(self.ribbon_tab_buttons(p, cx)))
            .child(self.ribbon_strip(p, cx))
    }

    /// The buttons of the open tab: big with group names, or one line.
    pub(crate) fn ribbon_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if ribbon::is_big() {
            return self.big_strip(p, cx);
        }
        let m = self.menus(cx);
        let f = self.html.then(|| self.format_parts(cx));
        let plain_note = || {
            div()
                .px_2()
                .text_xs()
                .text_color(p.muted)
                .child(tr!("Plain text mail, switch to HTML under Format text for formatting"))
                .into_any_element()
        };
        let mut strip = ribbon::strip_wrap(p);
        match self.tab {
            Tab::Message => {
                if let Some(f) = f {
                    strip = strip
                        .children(ribbon::flat(vec![f.font, f.size], p))
                        .children(ribbon::flat(
                            vec![f.bold, f.italic, f.underline, f.highlight, f.color],
                            p,
                        ))
                        .children(ribbon::flat(
                            vec![f.bullets, f.numbers, f.outdent, f.indent],
                            p,
                        ))
                        .children(ribbon::flat(vec![f.style], p))
                        .children(ribbon::flat(
                            vec![self.attach_button(cx), f.link, self.emoji_button(cx), m.signature],
                            p,
                        ));
                } else {
                    strip = strip
                        .children(ribbon::flat(vec![plain_note()], p))
                        .children(ribbon::flat(
                            vec![self.attach_button(cx), self.emoji_button(cx), m.signature],
                            p,
                        ));
                }
                strip = strip
                    .children(ribbon::flat(self.importance_buttons(cx), p))
                    .children(ribbon::flat(
                        [m.template, self.var_button(cx)].into_iter().chain(self.merge_button(cx)).collect(),
                        p,
                    ))
                    .when(dictate::AVAILABLE, |d| d.children(ribbon::flat(vec![self.dictate_button(cx)], p)));
            }
            Tab::Insert => {
                let mut first = vec![self.attach_button(cx), self.share_button(cx)];
                if self.html {
                    first.push(self.picture_button(cx));
                }
                strip = strip.children(ribbon::flat(first, p));
                if let Some(f) = f {
                    strip = strip.children(ribbon::flat(vec![f.link, self.table_button(cx)], p));
                }
                strip = strip.children(ribbon::flat(vec![self.emoji_button(cx)], p));
                strip = strip.children(ribbon::flat(
                    [m.signature, m.template, self.var_button(cx)].into_iter().chain(self.merge_button(cx)).collect(),
                    p,
                ));
            }
            Tab::Format => {
                if let Some(f) = f {
                    strip = strip
                        .children(ribbon::flat(vec![f.font, f.size], p))
                        .children(ribbon::flat(
                            vec![
                                f.bold,
                                f.italic,
                                f.underline,
                                f.strike,
                                f.highlight,
                                f.color,
                                f.clear,
                            ],
                            p,
                        ))
                        .children(ribbon::flat(
                            vec![f.bullets, f.numbers, f.outdent, f.indent, f.quote],
                            p,
                        ))
                        .children(ribbon::flat(
                            vec![f.align_left, f.align_center, f.align_right, f.align_justify],
                            p,
                        ))
                        .children(ribbon::flat(vec![f.style], p));
                } else {
                    strip = strip.children(ribbon::flat(vec![plain_note()], p));
                }
                strip = strip.children(ribbon::flat(self.format_choice(cx), p));
            }
            Tab::Draw => strip = strip.children(self.draw_groups(p, cx)),
            Tab::Options => {
                let toggle = |id: &'static str, label: &'static str, on: bool| {
                    super::bar::toggle_button(id, label, on)
                };
                strip = strip
                    .children(ribbon::flat(self.pgp_buttons(cx), p))
                    .children(ribbon::flat(self.smime_buttons(cx), p))
                    .children(ribbon::flat(
                        vec![
                            toggle("rb-bcc", tr!("Bcc"), self.show_bcc)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.show_bcc = !v.show_bcc;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            toggle("rb-reply-to", tr!("Direct replies to"), self.show_reply_to)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.show_reply_to = !v.show_reply_to;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            self.dark_page_toggle(cx),
                        ],
                        p,
                    ))
                    .children(ribbon::flat(self.importance_buttons(cx), p))
                    .children(ribbon::flat(vec![m.sensitivity, m.categories], p))
                    .children(ribbon::flat(
                        vec![
                            toggle(
                                "rb-read-receipt",
                                tr!("Request a read receipt"),
                                self.read_receipt,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.read_receipt = !v.read_receipt;
                                cx.notify();
                            }))
                            .into_any_element(),
                            toggle(
                                "rb-delivery-receipt",
                                tr!("Request a delivery receipt"),
                                self.delivery_receipt,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.delivery_receipt = !v.delivery_receipt;
                                cx.notify();
                            }))
                            .into_any_element(),
                        ],
                        p,
                    ))
                    .child(m.later)
                    .child(m.remind);
            }
        }
        strip
    }

    /// Pens, highlighter and eraser (lit up when chosen), undo, canvas and insert.
    fn draw_groups(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Div> {
        use super::draw::Tool;
        let open = self.draw.open;
        let black = self.pen_button("dr-black", tr!("Black pen"), Tool::Black, cx);
        let red = self.pen_button("dr-red", tr!("Red pen"), Tool::Red, cx);
        let marker = self.pen_button("dr-marker", tr!("Highlighter"), Tool::Highlighter, cx);
        let tool = |id: &'static str, icon: IconName, label: &'static str, t: Tool| {
            ribbon::sized(id, icon, label, true)
                .selected(open && self.draw.tool == t)
                .when(open && self.draw.tool == t, |b| b.outline())
                .on_click(cx.listener(move |v, _, _, cx| v.draw_tool(t, cx)))
                .into_any_element()
        };
        let tools = vec![
            black,
            red,
            marker,
            tool("dr-eraser", IconName::Eraser, tr!("Eraser"), Tool::Eraser),
        ];
        let undo = vec![
            ribbon::button("dr-undo", IconName::Undo, tr!("Undo"))
                .on_click(cx.listener(|v, _, _, cx| v.draw_undo(cx)))
                .into_any_element(),
            ribbon::button("dr-redo", IconName::Redo, tr!("Redo"))
                .on_click(cx.listener(|v, _, _, cx| v.draw_redo(cx)))
                .into_any_element(),
            ribbon::button("dr-clear", IconName::Trash, tr!("Clear"))
                .on_click(cx.listener(|v, _, _, cx| v.draw_clear(cx)))
                .into_any_element(),
        ];
        let insert = vec![
            ribbon::sized("dr-canvas", IconName::Square, tr!("Drawing canvas"), true)
                .when(open, |b| b.outline())
                .tooltip(tr!("Show or hide the canvas to draw on"))
                .on_click(cx.listener(|v, _, _, cx| v.draw_toggle_canvas(cx)))
                .into_any_element(),
            ribbon::sized("dr-insert", IconName::Image, tr!("Insert drawing"), true)
                .tooltip(tr!("Put the drawing in the mail as a picture"))
                .on_click(cx.listener(|v, _, _, cx| v.draw_insert(cx)))
                .into_any_element(),
        ];
        if ribbon::is_big() {
            vec![
                ribbon::big_group(tr!("Undo"), vec![], undo, p),
                ribbon::big_group(tr!("Drawing tools"), tools, vec![], p),
                ribbon::big_group(tr!("Insert"), insert, vec![], p),
            ]
        } else {
            vec![
                ribbon::group(undo, p),
                ribbon::group(tools, p),
                ribbon::group(insert, p),
            ]
        }
    }

    /// Sign and Encrypt with PGP; encrypt signs too. Lit up when on.
    fn pgp_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use mail::PgpMode;
        let b = |id: &'static str,
                 icon: IconName,
                 label: &'static str,
                 mode: PgpMode,
                 tip: &'static str| {
            let on = self.pgp == Some(mode);
            ribbon::sized(id, icon, label, true)
                .when(on, |b| b.primary())
                .tooltip(tip)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.pgp = if v.pgp == Some(mode) {
                        None
                    } else {
                        Some(mode)
                    };
                    // one of the two, PGP or S/MIME
                    if v.pgp.is_some() {
                        v.smime = None;
                        v.smime_warn = None;
                    }
                    v.encrypt_changed(cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        vec![
            b(
                "rb-pgp-sign",
                IconName::Pencil,
                tr!("Sign"),
                PgpMode::Sign,
                tr!("Sign with your PGP key, everyone can still read it"),
            ),
            b(
                "rb-pgp-encrypt",
                IconName::ShieldAlert,
                tr!("Encrypt"),
                PgpMode::Encrypt,
                tr!("Encrypt with PGP: only the recipients (with a PGP key) can read it, and it is signed"),
            ),
        ]
    }

    /// Paste (big), Cut and Copy, then Undo and Redo, like the Clipboard of outlook.
    fn clipboard_groups(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Div> {
        use crate::editor::ClipCmd;
        let cmd = |id: &'static str, icon: IconName, label: &'static str, c: ClipCmd, big: bool| {
            let editor = self.editor.clone();
            ribbon::sized(id, icon, label, big)
                .on_click(cx.listener(move |_, _, window, cx| {
                    editor.update(cx, |e, cx| e.clipboard_cmd(c, window, cx));
                }))
                .into_any_element()
        };
        let editor = self.editor.clone();
        // the editor keeps no formatting from other programs: paste is text only
        let paste = ribbon::large("rb-paste", IconName::Clipboard, tr!("Paste"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let editor = editor.clone();
                menu.label(tr!("Paste options")).item(
                    gpui_kit::component::menu::PopupMenuItem::new(tr!("Keep text only"))
                        .icon(IconName::Clipboard)
                        .on_click(move |_, window, cx| {
                            editor.update(cx, |e, cx| e.clipboard_cmd(ClipCmd::Paste, window, cx));
                        }),
                )
            })
            .into_any_element();
        vec![
            ribbon::big_group(
                tr!("Clipboard"),
                vec![paste],
                vec![
                    cmd("rb-cut", IconName::Scissors, tr!("Cut"), ClipCmd::Cut, false),
                    cmd("rb-copy", IconName::Copy, tr!("Copy"), ClipCmd::Copy, false),
                ],
                p,
            ),
            ribbon::big_group(
                tr!("Undo"),
                vec![],
                vec![
                    cmd("rb-undo", IconName::Undo2, tr!("Undo"), ClipCmd::Undo, false),
                    cmd("rb-redo", IconName::Redo2, tr!("Redo"), ClipCmd::Redo, false),
                ],
                p,
            ),
        ]
    }

    /// The big ribbon of a mail, groups like outlook: Text, Paragraph, Insert, Tags...
    fn big_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = self.menus(cx);
        let f = self.html.then(|| self.format_parts(cx));
        let mut strip = Groups::default();
        // Clipboard and Undo first on Message and Format text, like outlook
        if matches!(self.tab, Tab::Message | Tab::Format) {
            strip = strip.children(self.clipboard_groups(p, cx));
        }
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            super::bar::toggle_button(id, label, on)
        };
        match self.tab {
            Tab::Message => {
                if let Some(f) = f {
                    strip = strip
                        .child(ribbon::rows_group(
                            tr!("Text"),
                            vec![
                                vec![f.font, f.size],
                                vec![f.bold, f.italic, f.underline, f.highlight, f.color],
                            ],
                            p,
                        ))
                        .child(ribbon::rows_group(
                            tr!("Paragraph"),
                            vec![
                                vec![f.bullets, f.numbers, f.outdent, f.indent],
                                vec![f.style],
                            ],
                            p,
                        ))
                        .child(ribbon::big_group(
                            tr!("Insert"),
                            vec![self.attach_button(cx), self.emoji_button(cx)],
                            vec![f.link, m.signature],
                            p,
                        ));
                } else {
                    strip = strip.child(ribbon::big_group(
                        tr!("Insert"),
                        vec![self.attach_button(cx), self.emoji_button(cx)],
                        vec![m.signature],
                        p,
                    ));
                }
                strip = strip
                    .child(ribbon::big_group(
                        tr!("Tags"),
                        vec![],
                        self.importance_buttons(cx),
                        p,
                    ))
                    .child(ribbon::big_group(
                        tr!("Templates"),
                        vec![],
                        [m.template, self.var_button(cx)].into_iter().chain(self.merge_button(cx)).collect(),
                        p,
                    ))
                    .when(dictate::AVAILABLE, |d| {
                        d.child(ribbon::big_group(tr!("Voice"), vec![self.dictate_button(cx)], vec![], p))
                    });
            }
            Tab::Insert => {
                let mut big = vec![self.attach_button(cx), self.share_button(cx)];
                if self.html {
                    big.push(self.picture_button(cx));
                }
                if self.html {
                    big.push(self.table_button(cx));
                }
                big.push(self.emoji_button(cx));
                let mut small = vec![m.signature, m.template, self.var_button(cx)];
                if let Some(f) = f {
                    small.insert(0, f.link);
                }
                small.extend(self.merge_button(cx));
                strip = strip.child(ribbon::big_group(tr!("Include"), big, small, p));
            }
            Tab::Format => {
                if let Some(f) = f {
                    strip = strip
                        .child(ribbon::rows_group(
                            tr!("Text"),
                            vec![
                                vec![f.font, f.size],
                                vec![
                                    f.bold,
                                    f.italic,
                                    f.underline,
                                    f.strike,
                                    f.highlight,
                                    f.color,
                                    f.clear,
                                ],
                            ],
                            p,
                        ))
                        .child(ribbon::rows_group(
                            tr!("Paragraph"),
                            vec![
                                vec![f.bullets, f.numbers, f.outdent, f.indent, f.quote],
                                vec![f.align_left, f.align_center, f.align_right, f.align_justify],
                            ],
                            p,
                        ))
                        .child(ribbon::big_group(tr!("Styles"), vec![], vec![f.style], p));
                }
                strip = strip.child(ribbon::big_group(
                    tr!("Format"),
                    vec![],
                    self.format_choice(cx),
                    p,
                ));
            }
            Tab::Draw => strip = strip.children(self.draw_groups(p, cx)),
            Tab::Options => {
                strip = strip
                    .child(ribbon::big_group(tr!("Send"), vec![m.later, m.remind], vec![], p))
                    .child(ribbon::big_group("PGP", self.pgp_buttons(cx), vec![], p))
                    .child(ribbon::big_group("S/MIME", self.smime_buttons(cx), vec![], p))
                    .child(ribbon::big_group(
                        tr!("Show"),
                        vec![],
                        vec![
                            toggle("rb-bcc", tr!("Bcc"), self.show_bcc)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.show_bcc = !v.show_bcc;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            toggle("rb-reply-to", tr!("Direct replies to"), self.show_reply_to)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.show_reply_to = !v.show_reply_to;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            self.dark_page_toggle(cx),
                        ],
                        p,
                    ))
                    .child(ribbon::big_group(
                        tr!("Tracking"),
                        vec![],
                        vec![
                            toggle(
                                "rb-read-receipt",
                                tr!("Request a read receipt"),
                                self.read_receipt,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.read_receipt = !v.read_receipt;
                                cx.notify();
                            }))
                            .into_any_element(),
                            toggle(
                                "rb-delivery-receipt",
                                tr!("Request a delivery receipt"),
                                self.delivery_receipt,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.delivery_receipt = !v.delivery_receipt;
                                cx.notify();
                            }))
                            .into_any_element(),
                        ],
                        p,
                    ))
                    .child(ribbon::big_group(
                        tr!("Labels"),
                        vec![m.sensitivity],
                        {
                            let mut v = self.importance_buttons(cx);
                            v.push(m.categories);
                            v
                        },
                        p,
                    ));
            }
        }
        self.scrolling_strip(strip.0, p, cx)
    }

    /// Send (with Schedule send), Discard, Save, Preview, then the messages.
    pub(super) fn action_row(&self, _p: &Palette, cx: &mut Context<Self>) -> Div {
        // messages on the left, the actions on the right with Send last, like outlook
        // the error has its own line under this row, the status (saved to drafts...) is
        // at the right of the subject, like outlook
        let row = h_flex()
            .gap_1()
            .px_4()
            .py_2()
            .items_center()
            // with big text or in a small window the last buttons go to a second line, at the
            // right under the others, else Discard was cut
            .flex_wrap()
            .justify_end();
        // like outlook: Send and From on the left, the rest on the right
        let from = self.sender_picker(cx);
        // Send itself is the big button left of To, like outlook. In a tab the quick
        // buttons lead, a window has them in its title bar
        let quick = self.embedded.then(|| self.quick_buttons(cx).mr_2());
        row.children(quick)
            .children(from)
            .child(div().flex_1())
            .child(
                ribbon::button("compose-find", IconName::Search, tr!("Find"))
                    .tooltip(tr!("Find in this mail (Ctrl+F)"))
                    .on_click(cx.listener(|v, _, window, cx| {
                        if v.find.open {
                            v.close_find(window, cx)
                        } else {
                            v.open_find(window, cx)
                        }
                    })),
            )
            .when(self.ai_on(cx), |r| {
                r.child(
                    ribbon::button("compose-ai", IconName::Sparkles, tr!("AI"))
                        .tooltip(tr!("Improve, shorten, translate or write out your text"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.ai.open = !v.ai.open;
                            cx.notify();
                        })),
                )
            })
            .child(
                ribbon::button(
                    "preview",
                    IconName::Eye,
                    if self.preview_on {
                        tr!("Back to editing")
                    } else {
                        tr!("Preview")
                    },
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.preview_on = !v.preview_on;
                    if v.preview_on {
                        v.refresh_preview(cx);
                    }
                    cx.notify();
                })),
            )
            .child(
                ribbon::button(
                    "save-draft",
                    IconName::Save,
                    if self.busy { tr!("Saving...") } else { tr!("Save draft") },
                )
                .disabled(self.busy)
                .on_click(cx.listener(|v, _, window, cx| v.save(false, window, cx))),
            )
            .child(
                ribbon::button(
                    "discard",
                    IconName::Trash,
                    if self.discard_armed {
                        tr!("Discard?")
                    } else {
                        tr!("Discard")
                    },
                )
                .on_click(cx.listener(|v, _, window, cx| v.discard(window, cx))),
            )
            .when(self.embedded, |row| {
                row.child(
                    ribbon::icon(
                        "pop-out",
                        IconName::ExternalLink,
                        tr!("Open in a window of its own"),
                        false,
                    )
                    .on_click(cx.listener(|v, _, _, cx| {
                        let id = cx.entity_id();
                        if let Some(shell) = v.shell.upgrade() {
                            cx.defer(move |cx| shell.update(cx, |s, cx| s.pop_out_compose(id, cx)));
                        }
                    })),
                )
            })
    }
}
