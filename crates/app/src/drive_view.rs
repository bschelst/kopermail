// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How OneDrive looks, like OneDrive on the web: the sections on the left, home with
//! cards of your latest files and the recent list, my files with its folders, shared.
//! The browse lists and quick access are in drive_browse.rs.

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::onedrive::DriveFile;

use crate::account_pick::Page;
use crate::drive::{ACTIONS_W, DriveSection, KINDS, ONEDRIVE_WEB, file_key, matches_query};
use crate::ribbon::{self, PageGroup};
use crate::state::Shell;
use crate::theme::Palette;

/// how many cards "for you" shows
const CARDS: usize = 4;
const CARD_W: f32 = 270.;
const NAV_W: f32 = 240.;

/// The colour of a kind of file, the one office uses for it, so a file is known at a look.
/// On a dark background a lighter one of the same colour, the dark ones are hard to see.
fn kind_rgb(kind: &str, dark: bool) -> Option<u32> {
    let (light, on_dark) = match kind {
        "Word" => (0x185abd, 0x6ea2f0),
        "Excel" => (0x107c41, 0x5fd08f),
        "PowerPoint" => (0xc43e1c, 0xf2825f),
        "PDF" => (0xd13438, 0xf27a7d),
        _ => return None,
    };
    Some(if dark { on_dark } else { light })
}

fn kind_color(kind: &str, p: &Palette) -> Option<gpui::Hsla> {
    kind_rgb(kind, p.bg.l < 0.5).map(|c| rgb(c).into())
}

fn kind_icon(f: &DriveFile) -> IconName {
    if f.folder {
        return IconName::Folder;
    }
    match f.kind {
        "Excel" => IconName::Sheet,
        "PowerPoint" => IconName::Presentation,
        "PDF" | "Word" => IconName::FileText,
        _ => IconName::File,
    }
}

/// The icon of a file in its colour (folders and others in the accent).
fn file_icon(f: &DriveFile, p: &Palette) -> gpui::Div {
    let color = kind_color(f.kind, p)
        .filter(|_| !f.folder)
        .unwrap_or(p.accent);
    div().flex_none().text_color(color).child(kind_icon(f))
}

impl Shell {
    pub fn drive_body(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let main = if let Some(e) = &self.drive.error {
            self.drive_error(e, p, cx)
        } else {
            match self.drive.section {
                DriveSection::Home => self.drive_home(p, cx),
                DriveSection::Shared => self.drive_shared(p, cx),
                DriveSection::Mine => self.drive_mine(tr!("My files").into(), p, cx),
                DriveSection::People => self.drive_people(p, cx),
                DriveSection::Meetings => self.drive_meetings(p, cx),
                DriveSection::Media => self.drive_media(p, cx),
                DriveSection::Site(i) => self.drive_mine(self.drive_site_name(i), p, cx),
            }
        };
        let page = h_flex()
            .flex_1()
            .min_h_0()
            .when(self.settings.appearance.folder_pane, |d| {
                d.child(self.drive_nav(p, cx))
            })
            .child(
                div()
                    .id("drive-scroll")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .child(main.px_8().py_6()),
            );
        v_flex()
            .size_full()
            .child(self.page_top(true, Self::drive_home_tab, Self::drive_view_tab, p, cx))
            .child(page)
    }

    /// Home of the onedrive ribbon.
    fn drive_home_tab(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        let web =
            |id: &'static str, icon: IconName, label: &'static str, cx: &mut Context<Self>| {
                ribbon::sized(id, icon, label, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let url = this.drive.web_url.clone();
                        cx.open_url(url.as_deref().unwrap_or(ONEDRIVE_WEB))
                    }))
                    .into_any_element()
            };
        let new = web("drive-new", IconName::Plus, tr!("Create or upload"), cx);
        let open_web = web(
            "drive-web",
            IconName::ExternalLink,
            tr!("OneDrive on the web"),
            cx,
        );
        let sections = [
            (DriveSection::Home, IconName::Clock, tr!("Home")),
            (DriveSection::Mine, IconName::Folder, tr!("My files")),
            (DriveSection::Shared, IconName::Users, tr!("Shared")),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (section, icon, label))| {
            ribbon::sized(("drive-go", i), icon, label, true)
                .when(self.drive.section == section, |b| b.outline())
                .on_click(cx.listener(move |this, _, _, cx| this.set_drive_section(section, cx)))
                .into_any_element()
        })
        .collect();
        let refresh = ribbon::sized("drive-refresh", IconName::RefreshCw, tr!("Refresh"), true)
            .tooltip(tr!("Load the files again"))
            .on_click(cx.listener(|this, _, _, cx| this.load_drive(cx)))
            .into_any_element();
        vec![
            (tr!("New"), vec![new], vec![]),
            (tr!("Go to"), sections, vec![]),
            (tr!("Refresh"), vec![refresh], vec![]),
            (tr!("Web"), vec![open_web], vec![]),
        ]
    }

    /// OneDrive has no own view options, View has only the general part.
    fn drive_view_tab(&self, _: &Palette, _: &mut Context<Self>) -> Vec<PageGroup> {
        Vec::new()
    }

    fn drive_nav(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let acct = self
            .shown_account(Page::Drive, self.drive.account.as_deref())
            .unwrap_or_default();
        let name = self
            .accounts_for(Page::Drive)
            .into_iter()
            .find(|(id, _)| *id == acct)
            .map(|(_, l)| l)
            .unwrap_or_default();
        let mut nav = v_flex()
            .w(crate::theme::spx(NAV_W))
            .gap_1()
            .px_4()
            .py_5()
            // the account of these files, the pick of an other one is in the ribbon
            .child(
                div()
                    .px_2()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .truncate()
                    .child(name),
            )
            .child(div().h(px(6.)));
        let items = [
            (DriveSection::Home, IconName::Clock, tr!("Home")),
            (DriveSection::Mine, IconName::Folder, tr!("My files")),
            (DriveSection::Shared, IconName::Users, tr!("Shared")),
        ];
        for (i, (section, icon, label)) in items.into_iter().enumerate() {
            let lead = icon.into_any_element();
            nav = nav.child(self.drive_nav_row(
                ("drive-nav", i).into(),
                section,
                lead,
                label.into(),
                p,
                cx,
            ));
        }
        // the pane gets long with many sites: it scrolls on its own
        div()
            .id("drive-nav-scroll")
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(self.drive_nav_more(nav, p, cx))
    }

    fn drive_error(&self, e: &str, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        v_flex()
            .items_center()
            .gap_3()
            .pt_10()
            .child(
                div()
                    .text_lg()
                    .child(tr!("OneDrive can not be reached from this session")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .max_w(crate::theme::spx(560.))
                    .child(e.to_owned()),
            )
            .child(
                Button::new("drive-web-big")
                    .label(tr!("Open OneDrive in the browser"))
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let url = this.drive.web_url.clone();
                        cx.open_url(url.as_deref().unwrap_or(ONEDRIVE_WEB))
                    })),
            )
    }

    /// Home: cards of the latest files, then the recent list with its filters.
    fn drive_home(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        if self.drive.loading && self.drive.files.is_empty() {
            return crate::ui::page_busy(tr!("Loading your files..."), p);
        }
        let mut cards = h_flex().gap_4().pb_2();
        for (i, f) in self.drive.files.iter().take(CARDS).enumerate() {
            cards = cards.child(self.drive_card(i, f, p, cx));
        }
        let files: Vec<&DriveFile> = self.drive.files.iter().collect();
        v_flex()
            .gap_4()
            .child(section_title(tr!("For you"), p))
            .child(cards)
            .child(self.drive_filters(tr!("Recent"), p, cx))
            .child(self.drive_table(&files, true, p, cx))
    }

    /// A folder tree: my files, or the library of a site (`root` is its name).
    fn drive_mine(&self, root: String, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        // the path: My files > a > b, each part goes back there
        let mut crumbs = h_flex().gap_1().items_center().text_lg();
        let depth = self.drive.path.len();
        let parts = std::iter::once(root).chain(self.drive.path.iter().map(|f| f.name.clone()));
        for (i, name) in parts.enumerate() {
            let last = i == depth;
            if i > 0 {
                crumbs = crumbs.child(div().text_color(p.muted).child(IconName::ChevronRight));
            }
            crumbs = crumbs.child(
                div()
                    .id(("drive-crumb", i))
                    .when(last, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                    .when(!last, |d| {
                        d.text_color(p.muted)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(cx.listener(move |this, _, _, cx| this.drive_crumb(i, cx)))
                    })
                    .child(name),
            );
        }
        let files: Vec<&DriveFile> = self.drive.mine.iter().collect();
        let body = if self.drive.mine_loading && files.is_empty() {
            crate::ui::page_busy(tr!("Loading the folder..."), p)
        } else {
            self.drive_table(&files, false, p, cx)
        };
        v_flex().gap_4().child(crumbs).child(body)
    }

    /// "Recent" with the chips per kind and the filter box.
    pub(crate) fn drive_filters(
        &self,
        title: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let kind = if self.drive.kind.is_empty() {
            KINDS[0]
        } else {
            self.drive.kind
        };
        let mut chips = h_flex().gap_2();
        for (i, k) in KINDS.iter().enumerate() {
            let on = *k == kind;
            let hover = p.raised;
            let icon_color = kind_color(k, p).unwrap_or(p.muted);
            chips = chips.child(
                h_flex()
                    .id(("drive-kind", i))
                    .gap_1p5()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .border_1()
                    .border_color(if on { p.accent } else { p.border })
                    .when(on, |d| {
                        d.bg(p.raised).font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .text_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.drive.kind = KINDS[i];
                        cx.notify();
                    }))
                    .when(*k != "All", |d| {
                        let icon = match *k {
                            "Excel" => IconName::Sheet,
                            "PowerPoint" => IconName::Presentation,
                            "Word" | "PDF" => IconName::FileText,
                            _ => IconName::File,
                        };
                        d.child(div().text_color(icon_color).child(icon))
                    })
                    .child(lang::text(k)),
            );
        }
        h_flex()
            .gap_4()
            .items_center()
            .flex_wrap()
            .child(section_title(title, p))
            .child(chips)
            .child(div().flex_1())
            .children(
                self.drive
                    .query
                    .as_ref()
                    .map(|q| div().w(crate::theme::spx(260.)).child(Input::new(q).small())),
            )
            .child(
                Button::new("drive-refresh")
                    .icon(IconName::RefreshCw)
                    .small()
                    .ghost()
                    .tooltip(tr!("Refresh the list"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_drive(cx))),
            )
    }

    /// One "for you" card: the file, who changed it and when, Open.
    fn drive_card(
        &self,
        i: usize,
        f: &DriveFile,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let open_f = f.clone();
        let fmt = self.settings.regional.day_and_time();
        let who = if f.by.is_empty() {
            f.owner.clone()
        } else {
            f.by.clone()
        };
        v_flex()
            .w(crate::theme::spx(CARD_W))
            .flex_none()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(p.border)
            .bg(p.bg)
            .child(
                h_flex()
                    .gap_2()
                    .pb_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(file_icon(f, p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(f.name.clone()),
                    ),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .min_h(px(40.))
                    .child(div().text_sm().truncate().text_color(p.text).child(who))
                    .when(f.modified > 0, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(crate::views::list::short_date(f.modified, fmt)),
                        )
                    }),
            )
            .child(
                h_flex().child(
                    Button::new(("drive-card-open", i))
                        .label(tr!("Open"))
                        .small()
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.drive_fetch(open_f.clone(), false, cx)
                        })),
                ),
            )
    }

    /// The list of files: name (with where it is), changed, owner, the buttons.
    /// `filter`: the chips and the filter box apply (not in my files).
    pub(crate) fn drive_table(
        &self,
        files: &[&DriveFile],
        filter: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let kind = if self.drive.kind.is_empty() {
            KINDS[0]
        } else {
            self.drive.kind
        };
        let q = if filter {
            self.drive.query_text(cx)
        } else {
            String::new()
        };
        let shown: Vec<&DriveFile> = files
            .iter()
            .copied()
            .filter(|f| !filter || kind == KINDS[0] || f.kind == kind)
            .filter(|f| matches_query(f, &q))
            .collect();
        let col = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        let mut table = v_flex()
            .rounded_lg()
            .border_1()
            .border_color(p.border)
            .bg(p.bg)
            .child(
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().w(px(22.)))
                    .child(col(tr!("Name")).flex_1())
                    .child(col(tr!("Changed")).w(crate::theme::spx(150.)))
                    .child(col(tr!("Owner")).w(crate::theme::spx(200.)))
                    .child(div().w(crate::theme::spx(ACTIONS_W))),
            );
        if shown.is_empty() {
            table = table.child(div().p_6().text_color(p.muted).child(tr!("No files")));
        }
        for (i, f) in shown.into_iter().enumerate() {
            table = table.child(self.drive_row(i, f, p, cx));
        }
        table
    }

    fn drive_row(
        &self,
        i: usize,
        f: &DriveFile,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let fmt = self.settings.regional.day_and_time();
        let (open_f, save_f, web) = (f.clone(), f.clone(), f.url.clone());
        let key = file_key(f);
        let busy = self.drive.fetching.contains(&key);
        let saved = self.drive.saved.get(&key).cloned();
        let hover = p.raised;
        let folder = f.folder;
        let owner = if f.owner.is_empty() {
            f.by.clone()
        } else {
            f.owner.clone()
        };
        h_flex()
            .id(("drive-file", i))
            .gap_3()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            // a folder opens, a file opens with its program, like a file in a mail
            .on_click(cx.listener(move |this, _, _, cx| {
                if folder {
                    this.open_drive_folder(open_f.clone(), cx);
                } else {
                    this.drive_fetch(open_f.clone(), false, cx);
                }
            }))
            .child(file_icon(f, p).w(px(22.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(f.name.clone()))
                    .when(!f.location.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .truncate()
                                .child(f.location.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .w(crate::theme::spx(150.))
                    .text_sm()
                    .text_color(p.muted)
                    .when(f.modified > 0, |d| {
                        d.child(crate::views::list::short_date(f.modified, fmt))
                    }),
            )
            .child(
                div()
                    .w(crate::theme::spx(200.))
                    .truncate()
                    .text_sm()
                    .text_color(p.muted)
                    .child(owner),
            )
            .child(
                h_flex()
                    .w(crate::theme::spx(ACTIONS_W))
                    .gap_1()
                    .items_center()
                    .justify_end()
                    .when(busy, |d| {
                        d.child(div().text_xs().text_color(p.accent).child(tr!("Downloading...")))
                    })
                    .when_some(saved.filter(|_| !busy), |d, path| {
                        let tip = tr!("Saved to {path}", path = path.display());
                        let dir = path.parent().map(std::path::Path::to_path_buf);
                        d.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .text_xs()
                                .text_color(p.accent)
                                .child(IconName::CircleCheck)
                                .child(tr!("Saved")),
                        )
                        .child(
                            Button::new(("drive-shown", i))
                                .icon(IconName::Folder)
                                .xsmall()
                                .ghost()
                                .tooltip(tip)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(dir) = &dir {
                                        cx.open_with_system(dir);
                                    }
                                })),
                        )
                    })
                    .when(!folder, |d| {
                        d.child(
                            Button::new(("drive-save", i))
                                .icon(IconName::Download)
                                .xsmall()
                                .ghost()
                                .tooltip(tr!("Download"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.drive_fetch(save_f.clone(), true, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(("drive-web-file", i))
                            .icon(IconName::Globe)
                            .xsmall()
                            .ghost()
                            .tooltip(tr!("Open in the browser"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_link(&web, cx)
                            })),
                    ),
            )
    }
}

pub(crate) fn section_title(t: &'static str, p: &Palette) -> gpui::Div {
    div()
        .text_lg()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.text)
        .child(t)
}

#[cfg(test)]
mod color_tests {
    use super::*;

    #[test]
    fn dark_mode_kind_colours_are_light_enough() {
        for k in ["Word", "Excel", "PowerPoint", "PDF"] {
            let light = kind_rgb(k, false).unwrap();
            let dark = kind_rgb(k, true).unwrap();
            let hl: gpui::Hsla = rgb(light).into();
            let hd: gpui::Hsla = rgb(dark).into();
            // lighter than the office colour, good on the dark grey
            assert!(hd.l > hl.l && hd.l >= 0.55, "{k}");
        }
        assert_eq!(kind_rgb("Text", true), None);
    }
}
