// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The View and Help tabs of the ribbon.

use lang::{tr, trc};
use super::*;

impl Shell {
    /// A View button with a menu of choices, the active one has a check mark. The
    /// button gets a frame when it is not on its normal choice, so that shows too.
    pub(crate) fn view_choice(
        &self,
        id: &'static str,
        icon: IconName,
        label: &'static str,
        changed: bool,
        options: Vec<ViewOption>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.entity().downgrade();
        ribbon::sized(id, icon, label, true)
            .dropdown_caret(true)
            .when(changed, |b| b.outline())
            .dropdown_menu(move |menu, _, _| {
                options.iter().fold(menu, |menu, (name, on, f)| {
                    let (t, f) = (this.clone(), *f);
                    menu.item(
                        PopupMenuItem::new(*name)
                            .checked(*on)
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| {
                                    s.update_settings(f, cx);
                                    s.reload_from_store();
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    /// View, like outlook: settings; messages (conversations, preview, zoom, sync);
    /// layout (ribbon, folder pane, reading pane, density, focused inbox).
    pub(super) fn view_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = self.settings.mail.clone();
        let a = self.settings.appearance.clone();
        let pane = m.reading_pane;
        let view_settings = ribbon::sized(
            "tb-view-settings",
            IconName::Settings,
            tr!("View settings"),
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_section(crate::settings::Section::Mail, window, cx);
            cx.notify();
        }))
        .into_any_element();
        let conv = self.view_choice(
            "tb-conv",
            IconName::MessagesSquare,
            tr!("Conversations"),
            !m.conversation_view,
            vec![
                (tr!("Group mails by conversation"), m.conversation_view, |s| {
                    s.mail.conversation_view = true
                }),
                (tr!("Show every mail on its own"), !m.conversation_view, |s| {
                    s.mail.conversation_view = false
                }),
            ],
            cx,
        );
        let preview = self.view_choice(
            "tb-preview",
            IconName::TextAlignStart,
            tr!("Message preview"),
            !m.list_preview,
            vec![
                (tr!("Show the preview text"), m.list_preview, |s| {
                    s.mail.list_preview = true
                }),
                (tr!("Hide the preview text"), !m.list_preview, |s| {
                    s.mail.list_preview = false
                }),
                (tr!("Show attachment previews"), m.list_thumbs, |s| {
                    s.mail.list_thumbs = true
                }),
                (tr!("Hide attachment previews"), !m.list_thumbs, |s| {
                    s.mail.list_thumbs = false
                }),
            ],
            cx,
        );
        let zoom = self.zoom_choice(cx);
        let sync = ribbon::sized("tb-view-sync", IconName::RefreshCw, tr!("Sync"), true)
            .on_click(cx.listener(|this, _, _, cx| this.start_sync(std::time::Duration::ZERO, cx)))
            .into_any_element();
        let ribbon_choice = self.ribbon_choice(cx);
        let folders = self.view_choice(
            "tb-folders",
            IconName::PanelLeft,
            tr!("Folder pane"),
            !a.folder_pane,
            vec![
                (tr!("Show"), a.folder_pane, |s| s.appearance.folder_pane = true),
                (tr!("Hide"), !a.folder_pane, |s| s.appearance.folder_pane = false),
            ],
            cx,
        );
        let reading = self.view_choice(
            "tb-pane",
            IconName::PanelRight,
            tr!("Reading pane"),
            pane != ReadingPane::Right,
            vec![
                (tr!("Show on the right"), pane == ReadingPane::Right, |s| {
                    s.mail.reading_pane = ReadingPane::Right
                }),
                (tr!("Show on the bottom"), pane == ReadingPane::Bottom, |s| {
                    s.mail.reading_pane = ReadingPane::Bottom
                }),
                (tr!("Hide"), pane == ReadingPane::Off, |s| {
                    s.mail.reading_pane = ReadingPane::Off
                }),
            ],
            cx,
        );
        let layout = self.settings.list_columns.layout;
        let list_layout = self.view_choice(
            "tb-list-layout",
            IconName::Table,
            tr!("Message list"),
            layout != settings::ListLayout::Compact,
            vec![
                (tr!("Compact"), layout == settings::ListLayout::Compact, |s| {
                    s.list_columns.layout = settings::ListLayout::Compact
                }),
                (trc!("list|Columns"), layout == settings::ListLayout::Columns, |s| {
                    s.list_columns.layout = settings::ListLayout::Columns
                }),
            ],
            cx,
        );
        let density = self.view_choice(
            "tb-density",
            IconName::Rows3,
            tr!("Density"),
            a.compact,
            vec![
                (tr!("Roomy"), !a.compact, |s| s.appearance.compact = false),
                (tr!("Compact"), a.compact, |s| s.appearance.compact = true),
            ],
            cx,
        );
        let focused = self.view_choice(
            "tb-focused",
            IconName::Inbox,
            tr!("Focused Inbox"),
            !m.focused_inbox,
            vec![
                (tr!("Focused and Other"), m.focused_inbox, |s| {
                    s.mail.focused_inbox = true
                }),
                (tr!("One inbox"), !m.focused_inbox, |s| {
                    s.mail.focused_inbox = false
                }),
            ],
            cx,
        );
        if ribbon::is_big() {
            return ribbon::big_strip(p)
                .child(ribbon::big_group(
                    tr!("Settings"),
                    vec![view_settings],
                    vec![],
                    p,
                ))
                .child(ribbon::big_group(
                    tr!("Messages"),
                    vec![conv, preview, zoom, sync],
                    vec![],
                    p,
                ))
                .child(ribbon::big_group(
                    tr!("Layout"),
                    vec![
                        ribbon_choice,
                        folders,
                        reading,
                        list_layout,
                        density,
                        focused,
                    ],
                    vec![],
                    p,
                ))
                .child(div().flex_1())
                .child(self.ribbon_size_toggle(cx));
        }
        ribbon::strip(p)
            .child(ribbon::group(vec![view_settings], p))
            .child(ribbon::group(vec![conv, preview, zoom, sync], p))
            .child(ribbon::group(
                vec![
                    ribbon_choice,
                    folders,
                    reading,
                    list_layout,
                    density,
                    focused,
                ],
                p,
            ))
            .child(div().flex_1())
            .child(self.ribbon_size_toggle(cx))
    }

    pub(in crate::views) fn help_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let page =
            |id: &'static str, icon: IconName, label: &'static str, s: crate::settings::Section| {
                ribbon::sized(id, icon, label, true)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_section(s, window, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            };
        let pages = vec![
            page(
                "tb-help",
                IconName::CircleQuestionMark,
                tr!("Help"),
                crate::settings::Section::Help,
            ),
            // the guide on the website, in the browser of the user
            ribbon::sized("tb-guide", IconName::BookOpen, tr!("User guide"), true)
                .on_click(|_, _, cx| cx.open_url(USER_GUIDE_URL))
                .into_any_element(),
            page(
                "tb-about",
                IconName::Info,
                tr!("About"),
                crate::settings::Section::About,
            ),
            page(
                "tb-settings",
                IconName::Settings,
                tr!("Settings"),
                crate::settings::Section::General,
            ),
        ];
        if ribbon::is_big() {
            return ribbon::big_strip(p)
                .child(ribbon::big_group(tr!("Help"), pages, vec![], p))
                .child(div().flex_1())
                .child(self.ribbon_size_toggle(cx));
        }
        ribbon::strip(p)
            .child(ribbon::group(pages, p))
            .child(div().flex_1())
            .child(self.ribbon_size_toggle(cx))
    }
}
