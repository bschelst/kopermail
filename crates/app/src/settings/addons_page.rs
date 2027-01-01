// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Add-ons: the themes that are installed and the ones on GitHub, as cards
//! with a screenshot, the details and one button. A theme is colours and pictures only.

use lang::tr;
use std::sync::Arc;

use gpui::{
    Context, Div, FontWeight, Hsla, InteractiveElement as _, ParentElement, Styled,
    StatefulInteractiveElement as _, StyledImage as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use settings::{ThemeArea, UserTheme};

use crate::state::Shell;
use crate::theme::Palette;
use crate::theme_files::{AddonTab, GalleryTheme};
use crate::ui;

/// one card, three fit next to each other on the widest settings page
const CARD_W: f32 = 284.;
/// the screenshot on top of a card, about 16:9
const SHOT_H: f32 = 160.;
const LOGO: f32 = 56.;
const SWATCH: f32 = 14.;
/// name, author and two lines of text: the same on every card, so the rows under it line up
const DETAILS_H: f32 = 92.;
const LINE_H: f32 = 20.;
/// "Created" and "Updated", so the days stand under each other
const DATE_LABEL_W: f32 = 56.;

/// cards on one page: two full rows on the widest page
const PER_PAGE: usize = 6;

/// The page that can be shown (never past the end) and how many there are.
fn page_of(total: usize, wanted: usize) -> (usize, usize) {
    let pages = total.div_ceil(PER_PAGE).max(1);
    (wanted.min(pages - 1), pages)
}

/// Does the search text fit this theme? Empty search: all fit.
fn fits(q: &str, parts: &[&str]) -> bool {
    q.is_empty() || parts.iter().any(|x| x.to_lowercase().contains(q))
}

fn hex(v: u32) -> Hsla {
    gpui::rgb(v).into()
}

/// Which parts of the window get a picture, for the line on the card.
fn picture_areas(t: &UserTheme) -> Option<String> {
    let names: Vec<&str> = ThemeArea::ALL
        .iter()
        .filter(|a| t.area(**a).image.is_some())
        .map(|a| match a {
            ThemeArea::TopBar => "top bar",
            ThemeArea::Rail => "side bar",
            ThemeArea::Ribbon => "ribbon",
            ThemeArea::Folders => "folders",
            ThemeArea::List => "list",
            ThemeArea::Reader => "reader",
        })
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// The top of a card: the screenshot, or our logo on a calm panel when there is none.
fn shot(img: Option<Arc<gpui::Image>>, panel: Hsla, p: &Palette) -> Div {
    let frame = div()
        .h(px(SHOT_H))
        .w_full()
        .flex_none()
        .overflow_hidden()
        .border_b_1()
        .border_color(p.border);
    match img {
        Some(img) => frame.child(
            gpui::img(img)
                .size_full()
                .object_fit(gpui::ObjectFit::Cover),
        ),
        None => frame
            .bg(panel)
            .flex()
            .items_center()
            .justify_center()
            .child(gpui::img(ui::app_logo()).size(px(LOGO)).opacity(0.85)),
    }
}

/// A small chip with a word, like "Dark" or "From Kopermail".
fn chip(text: impl Into<gpui::SharedString>, p: &Palette) -> Div {
    div()
        .px_2()
        .py(px(1.))
        .rounded_sm()
        .border_1()
        .border_color(p.border)
        .text_xs()
        .text_color(p.muted)
        .child(text.into())
}

/// What kind of add-on it is. Today all are themes, the chip makes room for more
/// kinds later without the page saying the wrong thing.
fn kind_chip(p: &Palette) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .px_2()
        .py(px(1.))
        .rounded_sm()
        .border_1()
        .border_color(p.accent)
        .text_xs()
        .text_color(p.accent)
        .child(gpui_kit::component::Icon::new(IconName::Palette).size(px(11.)))
        .child(tr!("Theme"))
}

/// The colours of a theme as dots, so you see it before you use it.
fn swatches(t: &UserTheme, p: &Palette) -> Div {
    let c = &t.colors;
    let dot = |v: u32| div().size(px(SWATCH)).rounded_full().border_1().border_color(p.border).bg(hex(v));
    h_flex()
        .gap_1()
        .child(dot(c.background))
        .child(dot(c.surface))
        .child(dot(c.text))
        .child(dot(c.muted))
        .child(dot(c.accent))
}

/// The frame of every card: the same width, border and hover for all.
fn card(id: String, p: &Palette) -> gpui::Stateful<Div> {
    let hover = p.accent.opacity(0.55);
    div()
        .id(gpui::SharedString::from(id))
        .w(crate::theme::spx(CARD_W))
        .flex()
        .flex_col()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
        .hover(move |s| s.border_color(hover))
}

/// Name, author and what it is, the same on every card.
fn details(name: &str, author: Option<&str>, about: Option<String>, p: &Palette) -> Div {
    v_flex()
        .h(crate::theme::spx(DETAILS_H))
        .overflow_hidden()
        .gap_1()
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .truncate()
                .child(name.to_owned()),
        )
        .when_some(author, |d, a| {
            d.child(div().text_xs().text_color(p.muted).truncate().child(tr!("by {author}", author = a)))
        })
        .when_some(about, |d, a| {
            // two lines at most, the card stays the same height
            d.child(
                div()
                    .text_sm()
                    .line_height(crate::theme::spx(LINE_H))
                    .text_color(p.muted)
                    .max_h(crate::theme::spx(LINE_H * 2.))
                    .overflow_hidden()
                    .child(a),
            )
        })
}

/// When the theme came out and when it was changed last.
fn date_rows(lines: Vec<(&'static str, String)>, p: &Palette) -> Div {
    let rows = v_flex().gap(px(2.)).text_xs().text_color(p.muted);
    if lines.is_empty() {
        return rows.child(tr!("From a file, no dates known"));
    }
    rows.children(lines.into_iter().map(|(what, day)| {
        h_flex().child(div().w(crate::theme::spx(DATE_LABEL_W)).flex_none().child(lang::text(what))).child(div().text_color(p.text).child(day))
    }))
}

impl Shell {
    /// The dates of a theme: from the gallery, else the ones that came with this build.
    fn dates_of(&self, id: &str) -> crate::theme_dates::Dates {
        self.themes
            .gallery
            .iter()
            .find(|g| g.id == id)
            .map(|g| crate::theme_dates::Dates { released: g.released.clone(), updated: g.updated.clone() })
            .unwrap_or_default()
            .or(crate::theme_dates::built_in(id))
    }

    /// The page opens: the folder is read again (a theme copied in by hand shows up).
    pub(super) fn open_addons(&mut self, cx: &mut Context<Self>) {
        self.reload_themes(cx);
        if self.themes.tab == AddonTab::Gallery && self.themes.gallery.is_empty() {
            self.load_theme_gallery(cx);
        } else {
            self.check_theme_updates(cx);
        }
    }

    /// The Update button of a theme where the gallery has a newer one.
    fn update_button(&self, id: &str, cx: &mut Context<Self>) -> Option<Button> {
        if !self.themes.updates.contains(id) {
            return None;
        }
        let t = self.themes.gallery.iter().find(|g| g.id == id)?.clone();
        Some(
            Button::new(gpui::SharedString::from(format!("addons-update-{id}")))
                .label(tr!("Update"))
                .icon(IconName::RefreshCw)
                .small()
                .primary()
                .disabled(self.themes.busy)
                .tooltip(tr!("A newer version is in the gallery"))
                .on_click(cx.listener(move |s, _, _, cx| s.install_gallery_theme(t.clone(), cx))),
        )
    }

    fn show_addon_tab(&mut self, tab: AddonTab, cx: &mut Context<Self>) {
        if self.themes.tab != tab {
            self.themes.page = 0;
        }
        self.themes.tab = tab;
        if tab == AddonTab::Gallery && self.themes.gallery.is_empty() && !self.themes.busy {
            self.load_theme_gallery(cx);
        } else if tab == AddonTab::Gallery && !self.themes.previews_asked && !self.demo {
            // the list came with the update check, without the pictures
            self.fetch_theme_previews(self.themes.gallery.clone(), cx);
        }
        cx.notify();
    }

    pub(super) fn page_addons(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let add = Button::new("addons-add-file")
            .label(tr!("Add theme file…"))
            .icon(IconName::Plus)
            .small()
            .outline()
            .disabled(self.themes.busy)
            .on_click(cx.listener(|s, _, _, cx| s.add_theme_file(cx)));
        let folder = Button::new("addons-open-folder")
            .label(tr!("Open folder"))
            .icon(IconName::FolderOpen)
            .small()
            .outline()
            .on_click(cx.listener(|s, _, _, cx| s.open_themes_folder(cx)));
        let head = h_flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(ui::heading(tr!("Add-ons"), p)))
            .child(add)
            .child(folder);
        let intro = div().max_w(crate::theme::spx(640.)).text_sm().text_color(p.muted).child(
            tr!("Add-ons change how Kopermail looks and works, and hold no code that runs. For now \
             they are themes: the colours and pictures of each part of the window. Every colour \
             is checked so text stays readable, and every picture is made new before it is \
             shown."),
        );
        let q = self.addon_filter.read(cx).value().trim().to_lowercase();
        let total = match self.themes.tab {
            AddonTab::Installed => self.installed_shown(&q).len(),
            AddonTab::Gallery => self.gallery_shown(&q).len(),
        };
        let wanted = if self.themes.page_search == q { self.themes.page } else { 0 };
        let (page, pages) = page_of(total, wanted);
        let grid = match self.themes.tab {
            AddonTab::Installed => self.installed_cards(&q, page, p, cx),
            AddonTab::Gallery => self.gallery_cards(&q, page, p, cx),
        };
        v_flex()
            .child(head)
            .child(intro)
            .child(self.addons_bar(p, cx))
            .when(pages > 1, |d| {
                d.child(self.pager("top", &q, (page, pages, total), p, cx).pb_4())
            })
            .when_some(self.themes.note.clone(), |d, n| {
                d.child(if self.themes.busy {
                    div().pb_4().child(ui::busy(n, p))
                } else {
                    div().pb_4().text_sm().text_color(p.muted).child(n)
                })
            })
            .child(grid)
            .when(pages > 1, |d| {
                d.child(self.pager("bottom", &q, (page, pages, total), p, cx).pt_6())
            })
            .when(self.themes.tab == AddonTab::Installed && !self.themes.bad.is_empty(), |d| {
                d.child(self.bad_theme_files(p))
            })
    }

    /// The two tabs on the left, the search on the right.
    fn addons_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, label: String, which: AddonTab, cx: &mut Context<Self>| {
            let on = self.themes.tab == which;
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_sm()
                .text_sm()
                .cursor_pointer()
                .when(on, |d| d.bg(p.surface).text_color(p.text).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.text_color(p.muted).hover(|s| s.text_color(p.text)))
                .child(label)
                .on_click(cx.listener(move |s, _, _, cx| s.show_addon_tab(which, cx)))
        };
        // the built in default is a card too, so it counts
        let installed = tr!("Installed  {n}", n = self.themes.installed.len() + 1);
        let tabs = h_flex()
            .p(px(3.))
            .gap_1()
            .rounded_md()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .child(tab("addons-tab-installed", installed, AddonTab::Installed, cx))
            .child(tab("addons-tab-gallery", tr!("From Kopermail").into(), AddonTab::Gallery, cx));
        h_flex()
            .pt_6()
            .pb_4()
            .items_center()
            .gap_3()
            .when(crate::theme::text_scale() > 1.2, |r| r.flex_wrap())
            .child(tabs)
            .child(div().flex_1())
            .child(self.sort_button(cx))
            .child(div().w(crate::theme::spx(260.)).flex_none().child(Input::new(&self.addon_filter).small().prefix(
                gpui_kit::component::Icon::new(IconName::Search).small().text_color(p.muted),
            )))
    }

    /// "7-12 of 16" with the buttons to the other pages.
    fn pager(
        &self,
        place: &str,
        q: &str,
        (page, pages, total): (usize, usize, usize),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let go = |name: &str, to: usize, off: bool, icon: IconName, tip: &'static str, cx: &mut Context<Self>| {
            let q = q.to_owned();
            Button::new(gpui::SharedString::from(format!("addons-{name}-{place}")))
                .icon(icon)
                .small()
                .outline()
                .disabled(off)
                .tooltip(tip)
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.themes.page = to;
                    s.themes.page_search = q.clone();
                    cx.notify();
                }))
        };
        let back = go("prev", page.saturating_sub(1), page == 0, IconName::ChevronLeft, tr!("Previous page"), cx);
        let next = go("next", page + 1, page + 1 >= pages, IconName::ChevronRight, tr!("Next page"), cx);
        let first = page * PER_PAGE + 1;
        let last = (first + PER_PAGE - 1).min(total);
        h_flex()
            .items_center()
            .gap_2()
            .text_sm()
            .text_color(p.muted)
            .child(div().flex_1().child(tr!("{first}-{last} of {total}", first = first, last = last, total = total)))
            .child(back)
            .child(tr!("Page {n} of {pages}", n = page + 1, pages = pages))
            .child(next)
    }

    /// The installed themes that fit the search, None is the built in look.
    fn installed_shown(&self, q: &str) -> Vec<Option<&UserTheme>> {
        let default = fits(q, &["kopermail default normal standard", tr!("Kopermail default")]).then_some(None);
        let mut themes: Vec<&UserTheme> = self
            .themes
            .installed
            .iter()
            .filter(|t| fits(q, &[&t.name, t.author.as_deref().unwrap_or(""), &t.id]))
            .collect();
        // an installed theme has the dates of the gallery theme with the same id, one
        // from a file has none and goes last on a date sort
        crate::theme_dates::order(
            &mut themes,
            self.themes.sort,
            |t| t.name.clone(),
            |t| self.dates_of(&t.id),
        );
        // the built in default stays the first card
        default.into_iter().chain(themes.into_iter().map(Some)).collect()
    }

    fn gallery_shown(&self, q: &str) -> Vec<&GalleryTheme> {
        let mut list: Vec<&GalleryTheme> = self
            .themes
            .gallery
            .iter()
            .filter(|t| fits(q, &[&t.name, &t.author, &t.description, &t.id]))
            .collect();
        crate::theme_dates::order(&mut list, self.themes.sort, |t| t.name.clone(), |t| self.dates_of(&t.id));
        list
    }

    /// "Sort: Name" with the choices in a menu
    fn sort_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let now = self.themes.sort;
        let this = cx.entity().downgrade();
        Button::new("addons-sort")
            .label(tr!("Sort: {what}", what = now.label()))
            .icon(IconName::ArrowUpDown)
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                for s in crate::theme_dates::AddonSort::ALL {
                    let t = this.clone();
                    menu = menu.item(PopupMenuItem::new(s.label()).checked(s == now).on_click(move |_, _, cx| {
                        let _ = t.update(cx, |shell, cx| {
                            shell.themes.sort = s;
                            // an other order starts on the first page again
                            shell.themes.page = 0;
                            cx.notify();
                        });
                    }));
                }
                menu
            })
    }

    fn installed_cards(&self, q: &str, page: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let now = self.settings.appearance.theme.clone();
        let list = self.installed_shown(q);
        let none_found = list.is_empty();
        let mut grid = div().flex().flex_wrap().gap_4();
        for t in list.into_iter().skip(page * PER_PAGE).take(PER_PAGE) {
            grid = grid.child(match t {
                None => self.default_card(now.is_none(), p, cx),
                Some(t) => self.installed_card(t, now.as_deref() == Some(t.id.as_str()), p, cx),
            });
        }
        if none_found && !q.is_empty() {
            return v_flex().gap_4().child(grid).child(nothing_found(q, p));
        }
        grid
    }

    /// The look of the app without a theme file, always there to go back to.
    fn default_card(&self, in_use: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let action = use_button("addons-use-default".into(), in_use, cx.listener(|s, _, _, cx| {
            s.choose_theme(None, cx)
        }));
        card("addons-card-default".into(), p)
            .child(shot(None, p.raised, p))
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .flex_1()
                    .child(details(
                        tr!("Kopermail default"),
                        Some(tr!("Kopermail")),
                        Some(tr!("The normal look. Colours and light or dark come from Appearance.").into()),
                        p,
                    ))
                    .child(h_flex().gap_2().child(kind_chip(p)).child(chip(tr!("Built in"), p)))
                    .child(div().text_xs().text_color(p.muted).child(tr!("Comes with Kopermail {version}", version = env!("CARGO_PKG_VERSION"))))
                    .child(div().flex_1())
                    .child(h_flex().justify_end().child(action)),
            )
    }

    fn installed_card(&self, t: &UserTheme, in_use: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let id = t.id.clone();
        let use_it = use_button(format!("addons-use-{}", t.id), in_use, cx.listener(move |s, _, _, cx| {
            s.choose_theme(Some(id.clone()), cx)
        }));
        let id = t.id.clone();
        let remove = Button::new(gpui::SharedString::from(format!("addons-remove-{}", t.id)))
            .icon(IconName::Trash)
            .small()
            .ghost()
            .tooltip(tr!("Remove this theme"))
            .on_click(cx.listener(move |s, _, _, cx| s.remove_theme(id.clone(), cx)));
        let pictures = picture_areas(t).map(|a| tr!("Pictures: {a}", a = a));
        card(format!("addons-card-{}", t.id), p)
            // no screenshot: the logo on the own background of the theme
            .child(shot(self.themes.previews.get(&t.id).cloned(), hex(t.colors.background), p))
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .flex_1()
                    .child(details(&t.name, t.author.as_deref(), pictures, p))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(kind_chip(p))
                            .child(swatches(t, p))
                            .child(div().flex_1())
                            .child(chip(if t.dark { tr!("Dark") } else { tr!("Light") }, p)),
                    )
                    .child(date_rows(self.dates_of(&t.id).lines(self.settings.regional.date_style), p))
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(remove)
                            .child(div().flex_1())
                            .children(self.update_button(&t.id, cx))
                            .child(use_it),
                    ),
            )
    }

    fn gallery_cards(&self, q: &str, page: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let list = self.gallery_shown(q);
        if list.is_empty() && !q.is_empty() {
            return nothing_found(q, p);
        }
        if list.is_empty() {
            return if self.themes.busy { div() } else { self.empty_gallery(p, cx) };
        }
        let mut grid = div().flex().flex_wrap().gap_4();
        for t in list.into_iter().skip(page * PER_PAGE).take(PER_PAGE) {
            grid = grid.child(self.gallery_card(t, p, cx));
        }
        grid
    }

    fn gallery_card(&self, t: &GalleryTheme, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let have = self.themes.installed.iter().any(|i| i.id == t.id);
        let in_use = self.settings.appearance.theme.as_deref() == Some(t.id.as_str());
        let action = if have {
            let id = t.id.clone();
            use_button(format!("addons-gh-use-{}", t.id), in_use, cx.listener(move |s, _, _, cx| {
                s.choose_theme(Some(id.clone()), cx)
            }))
        } else {
            let theme = t.clone();
            Button::new(gpui::SharedString::from(format!("addons-install-{}", t.id)))
                .label(tr!("Install"))
                .icon(IconName::Download)
                .small()
                .primary()
                .disabled(self.themes.busy)
                .on_click(cx.listener(move |s, _, _, cx| s.install_gallery_theme(theme.clone(), cx)))
        };
        let about = (!t.description.is_empty()).then(|| t.description.clone());
        card(format!("addons-gh-card-{}", t.id), p)
            .child(shot(self.themes.previews.get(&t.id).cloned(), p.raised, p))
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .flex_1()
                    .child(details(&t.name, Some(&t.author), about, p))
                    .child(
                        // three chips do not fit the card next to each other: they wrap,
                        // in stead of running over the right edge
                        h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(kind_chip(p))
                            .child(chip(tr!("From Kopermail"), p))
                            .when(have, |d| d.child(chip(tr!("Installed"), p))),
                    )
                    .child(date_rows(self.dates_of(&t.id).lines(self.settings.regional.date_style), p))
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .children(self.update_button(&t.id, cx))
                            .child(action),
                    ),
            )
    }

    /// Nothing came from GitHub (offline, or it failed): say so, with a way to try again.
    fn empty_gallery(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let again = Button::new("addons-gallery-again")
            .label(tr!("Try again"))
            .icon(IconName::RefreshCw)
            .small()
            .outline()
            .on_click(cx.listener(|s, _, _, cx| s.load_theme_gallery(cx)));
        v_flex()
            .w_full()
            .py_12()
            .items_center()
            .gap_3()
            .rounded_md()
            .border_1()
            .border_color(p.border)
            .child(gpui::img(ui::app_logo()).size(px(LOGO)).opacity(0.6))
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(tr!("No themes to show")))
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("The gallery comes from Kopermail. Check the connection and try again.")),
            )
            .when(!self.demo, |d| d.child(again))
    }

    /// Files in the themes folder that were not loaded, with why: the author can fix them.
    fn bad_theme_files(&self, p: &Palette) -> Div {
        let mut list = v_flex().gap_1().pt_2();
        for (file, why) in &self.themes.bad {
            list = list.child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(div().flex_none().text_color(p.text).font_weight(FontWeight::MEDIUM).child(file.clone()))
                    .child(div().text_color(p.warning).truncate().child(why.clone())),
            );
        }
        v_flex()
            .mt_8()
            .pt_4()
            .border_t_1()
            .border_color(p.border)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(tr!("Not loaded")))
            .child(list)
    }
}

/// "Use", or a quiet "In use" with a check when it is the theme of now.
fn use_button(
    id: String,
    in_use: bool,
    on: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Button {
    let b = Button::new(gpui::SharedString::from(id)).small();
    if in_use {
        b.label(tr!("In use")).icon(IconName::CircleCheck).ghost().disabled(true)
    } else {
        b.label(tr!("Use")).primary().on_click(on)
    }
}

fn nothing_found(q: &str, p: &Palette) -> Div {
    div()
        .pt_2()
        .text_sm()
        .text_color(p.muted)
        .child(tr!("No add-ons match “{q}”", q = q))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_never_past_the_end() {
        assert_eq!(page_of(0, 0), (0, 1));
        assert_eq!(page_of(6, 3), (0, 1));
        assert_eq!(page_of(7, 1), (1, 2));
        // a theme was removed while the last page was open
        assert_eq!(page_of(12, 2), (1, 2));
        assert_eq!(page_of(16, 2), (2, 3));
    }
}
