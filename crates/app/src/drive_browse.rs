// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The lower part of the OneDrive pane, like the web: "browse files by" (people,
//! meetings, media) and "quick access" (the sites you follow, with a coloured tile).
//! The lists load when their item is opened, once per account. Shared with you comes
//! from the search api too now, sharedWithMe is gone after november 2026.

use lang::{tr, trn};
use gpui::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px, rgb,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use mail::onedrive::DriveFile;
use mail::onedrive::search::{self, Site};

use crate::account_pick::Page;
use crate::drive::DriveSection;
use crate::state::Shell;
use crate::theme::Palette;

/// tile colours like onedrive gives its sites, picked by the name
const TILE_COLORS: [u32; 10] = [
    0x038387, 0x0078d4, 0x8764b8, 0xca5010, 0x498205, 0xc239b3, 0x986f0b, 0x004e8c, 0xd13438,
    0x5c2e91,
];

/// One list that loads on its own when opened.
#[derive(Default)]
pub struct Lazy {
    pub files: Vec<DriveFile>,
    pub loading: bool,
    pub error: Option<String>,
    /// the account the files are of, None: not asked yet
    pub of: Option<String>,
}

#[derive(Default)]
pub struct Browse {
    /// the own address, for "shared with me" in the search
    pub me: Option<String>,
    pub shared: Lazy,
    pub meetings: Lazy,
    pub media: Lazy,
    /// people: the person opened, None: the list of people
    pub person: Option<String>,
    pub sites: Vec<Site>,
    pub sites_loading: bool,
    pub sites_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Shared,
    Meetings,
    Media,
}

impl Browse {
    fn list_mut(&mut self, which: List) -> &mut Lazy {
        match which {
            List::Shared => &mut self.shared,
            List::Meetings => &mut self.meetings,
            List::Media => &mut self.media,
        }
    }
}

/// Up to two letters for the tile: the first of the first two words.
pub(crate) fn initials(name: &str) -> String {
    let out: String = name
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|w| w.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if out.is_empty() { "?".into() } else { out }
}

/// The same name gets the same colour, every run (fnv-1a over the bytes).
pub(crate) fn tile_color(name: &str) -> u32 {
    let h = name.to_lowercase().bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    TILE_COLORS[h as usize % TILE_COLORS.len()]
}

fn tile(name: &str, size: f32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_sm()
        .bg(rgb(tile_color(name)))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .child(initials(name))
}

fn group_title(t: &'static str, p: &Palette) -> gpui::Div {
    div()
        .px_2()
        .pt_4()
        .pb_1()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(t)
}

impl Shell {
    /// Load what the open section needs, unless it is there already.
    pub(crate) fn load_section(&mut self, cx: &mut Context<Self>) {
        let personal = self.drive.personal;
        match self.drive.section {
            DriveSection::Home => {}
            DriveSection::Mine | DriveSection::Site(_) => self.load_mine(cx),
            DriveSection::Shared | DriveSection::People if !personal => {
                self.load_list(List::Shared, cx)
            }
            DriveSection::Media if !personal => self.load_list(List::Media, cx),
            DriveSection::Meetings => self.load_list(List::Meetings, cx),
            // outlook.com: shared comes from the recent list, no people or media
            DriveSection::Shared | DriveSection::People | DriveSection::Media => {}
        }
    }

    fn load_list(&mut self, which: List, cx: &mut Context<Self>) {
        let Some(acct) = self.shown_account(Page::Drive, self.drive.account.as_deref()) else {
            return;
        };
        let Some(h) = self.handle_for(&acct) else {
            return;
        };
        let me = self.drive.browse.me.clone();
        let web = self.drive.web_url.clone();
        let lazy = self.drive.browse.list_mut(which);
        if lazy.loading || lazy.of.as_deref() == Some(acct.as_str()) {
            return;
        }
        lazy.loading = true;
        lazy.error = None;
        lazy.of = Some(acct.clone());
        let task = match which {
            List::Shared => self.rt.spawn(async move {
                let me = match me {
                    Some(m) => m,
                    None => search::my_address(&h).await?,
                };
                search::shared_with_me(&h, &me).await
            }),
            List::Meetings => self.rt.spawn(async move { search::recordings(&h).await }),
            List::Media => self.rt.spawn(async move {
                let web = match web {
                    Some(w) => w,
                    None => mail::onedrive::web_url(&h).await?.ok_or_else(|| {
                        anyhow::anyhow!("the address of your OneDrive is not known")
                    })?,
                };
                search::media(&h, &web).await
            }),
        };
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                // another account or a load again in the mean time: this answer is old
                if s.drive.browse.list_mut(which).of.as_deref() != Some(acct.as_str()) {
                    return;
                }
                let lazy = s.drive.browse.list_mut(which);
                lazy.loading = false;
                match out {
                    Ok(Ok(files)) => lazy.files = files,
                    Ok(Err(e)) => {
                        tracing::warn!("onedrive {which:?}: {e:#}");
                        let text = s.drive_error_text(&e);
                        s.drive.browse.list_mut(which).error = Some(text);
                    }
                    Err(e) => lazy.error = Some(format!("{e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The followed sites for quick access (work or school only).
    pub(crate) fn load_sites(&mut self, cx: &mut Context<Self>) {
        let Some(acct) = self.shown_account(Page::Drive, self.drive.account.as_deref()) else {
            return;
        };
        let Some(h) = self.handle_for(&acct) else {
            return;
        };
        if self.drive.browse.sites_loading {
            return;
        }
        self.drive.browse.sites_loading = true;
        let task = self
            .rt
            .spawn(async move { search::followed_sites(&h).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.drive.shown.as_deref() != Some(acct.as_str()) {
                    return;
                }
                let b = &mut s.drive.browse;
                b.sites_loading = false;
                match out {
                    Ok(Ok(sites)) => {
                        b.sites = sites;
                        // a site was open (load again): its files come now, or home
                        // when the site is not followed anymore
                        if let DriveSection::Site(i) = s.drive.section {
                            if i < s.drive.browse.sites.len() {
                                s.load_mine(cx);
                            } else {
                                s.drive.section = DriveSection::Home;
                                s.drive.path.clear();
                            }
                        }
                    }
                    Ok(Err(e)) => {
                        let text = format!("{e:#}");
                        // a account that may not read followed sites is normal, no warning
                        if text.contains("does not allow") {
                            tracing::info!("onedrive sites: {text}");
                        } else {
                            tracing::warn!("onedrive sites: {text}");
                        }
                        let text = s.drive_error_text(&e);
                        s.drive.browse.sites_error = Some(text);
                    }
                    Err(e) => b.sites_error = Some(format!("{e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One item of the pane: the bar at the edge and bold when open, like the web.
    pub(crate) fn drive_nav_row(
        &self,
        id: ElementId,
        section: DriveSection,
        lead: AnyElement,
        label: SharedString,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let on = self.drive.section == section;
        let hover = p.raised;
        h_flex()
            .id(id)
            .relative()
            .gap_3()
            .px_3()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .text_color(if on { p.accent } else { p.text })
            .when(on, |d| {
                d.bg(p.raised).font_weight(gpui::FontWeight::SEMIBOLD)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.set_drive_section(section, cx)))
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(6.))
                        .bottom(px(6.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(p.accent),
                )
            })
            .child(lead)
            .child(div().min_w_0().truncate().child(label))
    }

    /// "Browse files by" and "Quick access" under home, my files and shared.
    pub(crate) fn drive_nav_more(
        &self,
        nav: gpui::Div,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let personal = self.drive.personal;
        let browse = [
            (DriveSection::People, IconName::Users, tr!("People"), !personal),
            (DriveSection::Meetings, IconName::Calendar, tr!("Meetings"), true),
            (DriveSection::Media, IconName::Image, tr!("Media"), !personal),
        ];
        let mut nav = nav.child(group_title(tr!("Browse files by"), p));
        for (i, (section, icon, label, shown)) in browse.into_iter().enumerate() {
            if shown {
                let lead = icon.into_any_element();
                nav = nav.child(self.drive_nav_row(
                    ("drive-browse", i).into(),
                    section,
                    lead,
                    label.into(),
                    p,
                    cx,
                ));
            }
        }
        if personal {
            return nav;
        }
        let b = &self.drive.browse;
        nav = nav.child(group_title(tr!("Quick access"), p));
        if b.sites_loading && b.sites.is_empty() {
            return nav.child(note(tr!("Loading..."), p));
        }
        if let Some(e) = &b.sites_error {
            return nav.child(note(e.clone(), p));
        }
        if b.sites.is_empty() {
            return nav.child(note(tr!("No followed sites"), p));
        }
        for (i, site) in b.sites.iter().enumerate() {
            let lead = tile(&site.name, 20.).into_any_element();
            nav = nav.child(self.drive_nav_row(
                ("drive-site", i).into(),
                DriveSection::Site(i),
                lead,
                site.name.clone().into(),
                p,
                cx,
            ));
        }
        nav
    }

    /// The name of the open site, for the path above its files.
    pub(crate) fn drive_site_name(&self, i: usize) -> String {
        self.drive
            .browse
            .sites
            .get(i)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| tr!("Site").into())
    }

    /// A list that loads on its own: busy, its error, or the table.
    fn drive_lazy(
        &self,
        title: &'static str,
        about: &'static str,
        lazy: &Lazy,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        if lazy.loading && lazy.files.is_empty() {
            return crate::ui::page_busy(tr!("Loading the files..."), p);
        }
        let body = match &lazy.error {
            Some(e) => error_box(e, p),
            None => {
                let files: Vec<&DriveFile> = lazy.files.iter().collect();
                self.drive_table(&files, true, p, cx)
            }
        };
        v_flex()
            .gap_4()
            .child(self.drive_filters(title, p, cx))
            .child(div().text_xs().text_color(p.muted).child(about))
            .child(body)
    }

    pub(crate) fn drive_shared(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        if self.drive.personal {
            // outlook.com: what the recent list has of others
            let files: Vec<&DriveFile> = self.drive.files.iter().filter(|f| f.shared).collect();
            return v_flex()
                .gap_4()
                .child(self.drive_filters(tr!("Shared with you"), p, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr!("The files of others you opened lately")),
                )
                .child(self.drive_table(&files, true, p, cx));
        }
        self.drive_lazy(
            tr!("Shared with you"),
            tr!("Files people shared with you by name"),
            &self.drive.browse.shared,
            p,
            cx,
        )
    }

    pub(crate) fn drive_meetings(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        self.drive_lazy(
            tr!("Meetings"),
            tr!("The recordings of your meetings, from the Recordings folder of your OneDrive"),
            &self.drive.browse.meetings,
            p,
            cx,
        )
    }

    pub(crate) fn drive_media(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        if self.drive.personal {
            return not_here(p);
        }
        self.drive_lazy(
            tr!("Media"),
            tr!("Photos and videos in your OneDrive"),
            &self.drive.browse.media,
            p,
            cx,
        )
    }

    /// People: who shared files with you, a click shows their files.
    pub(crate) fn drive_people(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        if self.drive.personal {
            return not_here(p);
        }
        let lazy = &self.drive.browse.shared;
        if lazy.loading && lazy.files.is_empty() {
            return crate::ui::page_busy(tr!("Loading the files..."), p);
        }
        if let Some(e) = &lazy.error {
            return v_flex()
                .gap_4()
                .child(crate::drive_view::section_title(tr!("People"), p))
                .child(error_box(e, p));
        }
        if let Some(who) = &self.drive.browse.person {
            let files: Vec<&DriveFile> = lazy
                .files
                .iter()
                .filter(|f| search::person_of(f) == who.as_str())
                .collect();
            let crumbs = h_flex()
                .gap_1()
                .items_center()
                .text_lg()
                .child(
                    div()
                        .id("drive-people-top")
                        .text_color(p.muted)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drive.browse.person = None;
                            cx.notify();
                        }))
                        .child(tr!("People")),
                )
                .child(div().text_color(p.muted).child(IconName::ChevronRight))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(who.clone()),
                );
            return v_flex()
                .gap_4()
                .child(crumbs)
                .child(self.drive_table(&files, true, p, cx));
        }
        let people = search::group_by_person(&lazy.files);
        let hover = p.raised;
        let mut list = v_flex()
            .rounded_lg()
            .border_1()
            .border_color(p.border)
            .bg(p.bg);
        if people.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .text_color(p.muted)
                    .child(tr!("Nobody shared files with you")),
            );
        }
        for (i, person) in people.into_iter().enumerate() {
            let name = person.name.clone();
            let count = trn!(person.files, "{n} file", "{n} files");
            list = list.child(
                h_flex()
                    .id(("drive-person", i))
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.drive.browse.person = Some(name.clone());
                        cx.notify();
                    }))
                    .child(tile(&person.name, 28.).rounded_full())
                    .child(div().flex_1().min_w_0().truncate().child(person.name))
                    .child(div().text_sm().text_color(p.muted).child(count)),
            );
        }
        v_flex()
            .gap_4()
            .child(crate::drive_view::section_title(tr!("People"), p))
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("The people who shared files with you")),
            )
            .child(list)
    }
}

fn note(t: impl Into<SharedString>, p: &Palette) -> gpui::Div {
    div()
        .px_3()
        .py_1()
        .text_xs()
        .text_color(p.muted)
        .child(t.into())
}

fn error_box(e: &str, p: &Palette) -> gpui::Div {
    div()
        .p_6()
        .rounded_lg()
        .border_1()
        .border_color(p.border)
        .text_sm()
        .text_color(p.muted)
        .child(e.to_owned())
}

fn not_here(p: &Palette) -> gpui::Div {
    div()
        .pt_10()
        .text_color(p.muted)
        .child(tr!("Not available for Outlook.com accounts"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_get_initials_and_a_fixed_colour() {
        assert_eq!(initials("Finance Team"), "FT");
        assert_eq!(initials("legal"), "L");
        assert_eq!(initials("BT_ITMS_BNL"), "BI");
        assert_eq!(initials("  "), "?");
        assert_eq!(initials("été plan"), "ÉP");
        assert_eq!(tile_color("Finance"), tile_color("finance"));
        assert!(TILE_COLORS.contains(&tile_color("anything")));
        // not all the same colour
        let names = ["a", "b", "c", "d", "e", "f"];
        let first = tile_color(names[0]);
        assert!(names.iter().any(|n| tile_color(n) != first));
    }
}
