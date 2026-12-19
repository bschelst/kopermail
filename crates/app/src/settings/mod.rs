// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings dialog: a nav on the left, one page per section.

mod account_picker;
mod applies;
mod eml_row;
mod browser;
pub(crate) use browser::check_browser;
mod teams;
mod gateway_client;
mod gateway_page;
pub use gateway_page::GatewayForm;
pub(crate) mod gateway_demo;
mod gateway_stats;
pub use gateway_stats::GatewayStatsState;
mod dev_page;
mod gateway_stats_view;
mod snippet_ai;
mod snippet_edit;
mod snippet_vars;

pub use snippet_edit::{SnippetEdit, SnippetKind};
pub(crate) use storage_page::human_size;
mod mail_pages;
mod rule_folder;
mod network_rows;
pub(crate) use network_rows::PROXY_RESTART;
pub(crate) mod account_list;
mod auto_copies_page;
mod contact_groups_page;
mod group_list;
mod pages;
mod pages_more;
mod privacy_page;
mod senders_page;
mod storage_page;
mod mailbox_page;
mod addons_page;
mod colour_rules_page;
pub(crate) use colour_rules_page::ColourEdit;
mod sync_rows;
mod translate_rows;
mod template_pages;
mod template_preview;
mod work_hours;

use gpui::{Context, Div, ParentElement, Styled, div, prelude::*, px};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;

use gpui_kit::component::scroll::ScrollableElement as _;

use crate::state::{Shell, View};
use crate::theme::Palette;
use crate::ui;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Notifications,
    Appearance,
    Addons,
    Mail,
    Compose,
    Sync,
    Translate,
    Signatures,
    AutoReplies,
    Rules,
    ColourRules,
    Privacy,
    Encryption,
    Storage,
    MailboxStorage,
    StorageOffline,
    StorageCleanup,
    Regional,
    Calendar,
    Lock,
    Shortcuts,
    Todo,
    Agents,
    Mcp,
    Account,
    DavAccounts,
    Gateway,
    Developer,
    Help,
    About,
}

impl Section {
    /// The icon in front of it in the settings menu.
    pub fn icon(self) -> gpui_kit::assets::IconName {
        use gpui_kit::assets::IconName as I;
        match self {
            Self::General => I::Settings,
            Self::Notifications => I::Bell,
            Self::Appearance => I::Paintbrush,
            Self::Addons => I::Palette,
            Self::Mail => I::Mail,
            Self::Compose => I::SquarePen,
            Self::Sync => I::RefreshCw,
            Self::Translate => I::Languages,
            Self::Signatures => I::FileText,
            Self::AutoReplies => I::Reply,
            Self::Rules => I::List,
            Self::ColourRules => I::Paintbrush,
            Self::Privacy => I::ShieldBan,
            Self::Encryption => I::ShieldCheck,
            Self::Storage => I::Archive,
            Self::MailboxStorage => I::Server,
            Self::StorageOffline => I::CloudDownload,
            Self::StorageCleanup => I::Eraser,
            Self::Regional => I::Clock,
            Self::Todo => I::SquareCheck,
            Self::Calendar => I::Calendar,
            Self::Lock => I::ShieldAlert,
            Self::Shortcuts => I::Keyboard,
            Self::Agents => I::Sparkles,
            Self::Mcp => I::Network,
            Self::Account => I::User,
            Self::DavAccounts => I::BookUser,
            Self::Gateway => I::Network,
            Self::Developer => I::SquareTerminal,
            Self::Help => I::CircleQuestionMark,
            Self::About => I::Info,
        }
    }

    /// Words a search in the settings finds this page by, besides its name.
    fn keywords(self) -> &'static str {
        match self {
            Self::General => {
                "browser hidden start tray close holidays statistics stats presence teams status online dot photo photos picture avatar clear login sign in autostart startup boot proxy socks socks5 network settings file reset"
            }
            Self::Notifications => "sound bell popup desktop preview quiet mute",
            Self::Appearance => {
                "theme dark light mails colour color scheme font size zoom compact ribbon picture header name title"
            }
            Self::Mail => {
                "reading pane layout conversation focused other preview mark read fold quotes drawing engine attachments download folder save"
            }
            Self::Compose => {
                "compose write reply html plain text receipt undo send spelling spell dictionary languages emoji emoticons dictate dictation speech voice microphone"
            }
            Self::Sync => "sync minutes push idle imap download ahead fetch",
            Self::Translate => "translate translation deepl libretranslate language key server",
            Self::Addons => "addons add-ons add on themes theme gallery github colours colors pictures background extension",
            Self::Signatures => "signature template snippet quotes cookie",
            Self::AutoReplies => "out of office away vacation holiday automatic reply",
            Self::Rules => "rule filter move inbox",
            Self::ColourRules => {
                "colour color rules conditional formatting highlight message list sender subject"
            }
            Self::Privacy => {
                "privacy security tracker trackers tracking pixel spy links utm clean block phishing look-alike lookalike external sender warning pictures images remote internet trusted senders read receipts"
            }
            Self::Encryption => {
                "encrypt encryption sign key gpg openpgp pgp certificate smime s/mime p12 pfx x509"
            }
            Self::Storage => "storage disk usage space size cache location account local file backup export restore",
            Self::MailboxStorage => {
                "storage mailbox server quota full space size folder empty deleted items"
            }
            Self::StorageOffline => {
                "storage offline available folders accounts attachments files full texts opened mails kept cache"
            }
            Self::StorageCleanup => {
                "storage clean cleanup compact clear cache keep period days sync delete free space"
            }
            Self::Regional => "time zone format 24 hour week start date month names numbers",
            Self::Calendar => {
                "calendar working hours work days work week all accounts combined teams meetings join rusty teams browser"
            }
            Self::Todo => "to do tasks delete confirm starred important planned smart lists",
            Self::Shortcuts => "keyboard shortcuts keys hotkeys keymap bindings",
            Self::Lock => "lock pin code screen auto lock minutes security privacy",
            Self::Agents => "ai assistant claude codex prompt instructions summarize translate",
            Self::Mcp => "token port agents server folders",
            Self::Account => {
                "account sign in sign out add remove imap pop outlook.com gmail google client id colour hide hidden folders cc bcc copies combined inbox browser profile groups"
            }
            Self::DavAccounts => {
                "caldav carddav dav calendar contacts address books groups distribution list on this computer local nextcloud radicale baikal sogo icloud fastmail"
            }
            Self::Gateway => "gateway gateways vm windows remote browser edge chrome other machine",
            Self::Developer => "log debug endpoints settings file json reload",
            Self::Help => "help faq problems",
            Self::About => "version licence license update updates",
        }
    }

    /// Does a search text find this page (its name or one of its words)?
    pub fn matches(self, q: &str) -> bool {
        let q = q.trim().to_lowercase();
        let label = self.label().to_lowercase();
        // every word must be there, "teams meetings" found nothing before
        q.is_empty()
            || label.contains(&q)
            || q.split_whitespace().all(|word| {
                label.contains(word) || self.keywords().split(' ').any(|k| k.contains(word))
            })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Notifications => "Notifications",
            Self::Appearance => "Appearance",
            Self::Addons => "Add-ons",
            Self::Mail => "Reading & layout",
            Self::Compose => "Compose & reply",
            Self::Sync => "Sync",
            Self::Translate => "Translate",
            Self::Signatures => "Signatures & templates",
            Self::AutoReplies => "Automatic replies",
            Self::Rules => "Rules",
            Self::ColourRules => "Colour rules",
            Self::Privacy => "Privacy & security",
            Self::Encryption => "Encryption",
            Self::Storage => "Disk usage",
            Self::MailboxStorage => "Mailbox on the server",
            Self::StorageOffline => "Kept offline",
            Self::StorageCleanup => "Clean up",
            Self::Regional => "Regional",
            Self::Todo => "To Do",
            Self::Calendar => "Calendar",
            Self::Lock => "Lock",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Agents => "AI assistants",
            Self::Mcp => "Local server (MCP)",
            Self::Account => "Accounts",
            Self::DavAccounts => "Calendar & contact accounts",
            Self::Gateway => "Gateways",
            Self::Developer => "Developer",
            Self::Help => "Help",
            Self::About => "About",
        }
    }
}

/// the widest a settings page gets, wider lines read badly
const PAGE_MAX_W: f32 = 960.;

/// the height of the fade at the bottom of the settings menu
const NAV_FADE: f32 = 32.;

/// The settings menu in groups, in this order.
const GROUPS: [(&str, &[Section]); 8] = [
    (
        "Accounts",
        &[Section::Account, Section::DavAccounts, Section::Gateway],
    ),
    (
        "General",
        &[
            Section::General,
            Section::Appearance,
            Section::Addons,
            Section::Notifications,
            Section::Regional,
            Section::Shortcuts,
        ],
    ),
    (
        "Storage",
        &[
            Section::MailboxStorage,
            Section::Storage,
            Section::StorageOffline,
            Section::StorageCleanup,
        ],
    ),
    (
        "Mail",
        &[
            Section::Mail,
            Section::Compose,
            Section::Sync,
            Section::Translate,
            Section::Signatures,
            Section::AutoReplies,
            Section::Rules,
            Section::ColourRules,
        ],
    ),
    ("Calendar & tasks", &[Section::Calendar, Section::Todo]),
    (
        "Privacy & security",
        &[Section::Privacy, Section::Lock, Section::Encryption],
    ),
    ("AI and tools", &[Section::Agents, Section::Mcp]),
    ("Help", &[Section::Help, Section::Developer, Section::About]),
];

/// height of the strip at the top of the settings popup you drag it with
const SETTINGS_GRIP_H: f32 = 24.;
/// and its width, centred at the top
const SETTINGS_GRIP_W: f32 = 200.;

/// A shift of the settings popup kept so its grip stays reachable: the top never goes
/// under the title bar, and a piece of the card stays in the window at every side.
/// The sizes follow the card in `settings_overlay` (90% wide up to 1280, 88% high).
fn clamp_settings_shift((x, y): (f32, f32), (win_w, win_h): (f32, f32)) -> (f32, f32) {
    const KEEP: f32 = 120.;
    let scale = crate::theme::text_scale();
    let area_h = (win_h - crate::views::shell::TOP_BAR_H * scale).max(0.);
    let card_w = (win_w * 0.9).min(1280. * scale);
    let card_h = area_h * 0.88;
    let free_x = (win_w - card_w) / 2.;
    let free_y = (area_h - card_h) / 2.;
    let max_x = (free_x + card_w - KEEP).max(0.);
    let max_down = (free_y + card_h - KEEP).max(0.);
    (x.clamp(-max_x, max_x), y.clamp(-free_y.max(0.), max_down))
}

impl Shell {
    pub fn render_settings(&self, section: Section, p: &Palette, cx: &mut Context<Self>) -> Div {
        // the menu is the scroll itself, so the page you are on can be scrolled in view
        let mut nav = div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.settings_nav_scroll)
            .py_6()
            .border_r_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("Settings"),
            )
            .children(self.settings_search.as_ref().map(|s| {
                div().px_3().pb_3().child(
                    gpui_kit::component::input::Input::new(s)
                        .small()
                        .prefix(gpui_kit::assets::IconName::Search)
                        .cleanable(true),
                )
            }));
        // index of the rows in the menu: title, search, then the rows below
        let mut ix = 1 + usize::from(self.settings_search.is_some());
        let mut sel_ix = None;
        // a search: the pages it finds, without the groups
        let q = self
            .settings_search
            .as_ref()
            .map(|s| s.read(cx).value().to_string())
            .unwrap_or_default();
        if !q.trim().is_empty() {
            let found: Vec<Section> = GROUPS
                .iter()
                .flat_map(|(_, items)| items.iter().copied())
                .filter(|s| s.matches(&q))
                .collect();
            if found.is_empty() {
                ix += 1;
                nav = nav.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(p.muted)
                        .child("Nothing found"),
                );
            }
            for s in found.into_iter().filter(|s| self.section_applies(*s)) {
                let selected = s == section;
                if selected {
                    sel_ix = Some(ix);
                }
                ix += 1;
                let raised = p.raised;
                nav = nav.child(
                    div()
                        .id(("settings-found", s as usize))
                        .px_4()
                        .py_1()
                        .border_l_2()
                        .border_color(if selected {
                            p.accent
                        } else {
                            gpui::transparent_black()
                        })
                        .when(selected, |d| {
                            d.bg(p.selected).font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .text_color(if selected { p.text } else { p.muted })
                        .cursor_pointer()
                        .hover(move |st| st.bg(raised))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_section(s, window, cx);
                            cx.notify();
                        }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_none().child(s.icon()))
                        .child(div().min_w_0().child(s.label())),
                );
            }
        }
        // groups like the settings of outlook, small groups so no folding, always open
        for (g, (title, items)) in GROUPS.iter().enumerate().filter(|_| q.trim().is_empty()) {
            let title_s: &'static str = title;
            ix += 1;
            nav = nav.child(
                div()
                    .id(("settings-group", g))
                    .px_4()
                    .pt_3()
                    .pb_1()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.muted)
                    .child(title_s),
            );
            for s in items.iter().copied().filter(|s| self.section_applies(*s)) {
                let selected = s == section;
                if selected {
                    sel_ix = Some(ix);
                }
                ix += 1;
                let raised = p.raised;
                nav = nav.child(
                    div()
                        .id(("settings-nav", s as usize))
                        .pl_4()
                        .pr_4()
                        .py_1()
                        .border_l_2()
                        .border_color(if selected {
                            p.accent
                        } else {
                            gpui::transparent_black()
                        })
                        .when(selected, |d| {
                            d.bg(p.selected).font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .text_color(if selected { p.text } else { p.muted })
                        .cursor_pointer()
                        .hover(move |st| st.bg(raised))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_section(s, window, cx);
                            cx.notify();
                        }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_none().child(s.icon()))
                        .child(div().min_w_0().child(s.label())),
                );
            }
        }
        let page = match section {
            Section::General => self.page_general(p, cx),
            Section::Notifications => self.page_notifications(p, cx),
            Section::Appearance => self.page_appearance(p, cx),
            Section::Addons => self.page_addons(p, cx),
            Section::Mail => self.page_mail(p, cx),
            Section::Compose => self.page_compose(p, cx),
            Section::Sync => self.page_sync(p, cx),
            Section::Translate => self.page_translate(p, cx),
            Section::Signatures => self.page_signatures(p, cx),
            Section::AutoReplies => self.page_auto_replies(p, cx),
            Section::Rules => self.page_rules(p, cx),
            Section::ColourRules => self.page_colour_rules(p, cx),
            Section::Privacy => self
                .page_privacy(p, cx)
                .child(self.mail_privacy_rows(p, cx)),
            Section::Encryption => div()
                .flex()
                .flex_col()
                .child(ui::heading("Encryption", p))
                .child(self.page_smime(p, cx))
                .child(self.page_pgp(p, cx)),
            Section::Regional => self.page_regional(p, cx),
            Section::Todo => self.page_todo(p, cx),
            Section::Calendar => self.page_calendar(p, cx),
            Section::Lock => self.page_lock(p, cx),
            Section::Shortcuts => self.page_shortcuts(p, cx),
            Section::Agents => self.page_agents(p, cx),
            Section::Mcp => self.page_mcp(p, cx),
            Section::Storage => self.page_storage(p, cx),
            Section::MailboxStorage => self.page_mailbox_storage(p, cx),
            Section::StorageOffline => self.page_storage_offline(p, cx),
            Section::StorageCleanup => self.page_storage_cleanup(p, cx),
            Section::Account => self.page_account(p, cx),
            Section::DavAccounts => self
                .page_dav_accounts(p, cx)
                .child(self.contact_groups_section(p, cx)),
            Section::Gateway => self.page_gateway(p, cx),
            Section::Help => self.page_help(p, cx),
            Section::About => self.page_about(p, cx),
            Section::Developer => self.page_developer(p, cx),
        };
        // the menu scrolls on its own too, a low window cut off the last sections
        // its own width: the scroll wrapper takes the size of what it wraps, without one it
        // took the whole width and the page was gone
        // once per page: else the menu jumps back when you scroll it yourself
        if self.settings_nav_seen.get() != Some(section) {
            match sel_ix {
                Some(i) => {
                    self.settings_nav_scroll.scroll_to_item(i);
                    // the first frame has no places of the rows yet, gpui scrolls only
                    // once it has them, so ask one frame more in stead of waiting on the mouse
                    if self.settings_nav_scroll.bounds_for_item(i).is_some() {
                        self.settings_nav_seen.set(Some(section));
                    } else {
                        cx.notify();
                    }
                }
                None => self.settings_nav_seen.set(Some(section)),
            }
        }
        let bar = div().absolute().inset_0().child(
            gpui_kit::component::scroll::Scrollbar::vertical(&self.settings_nav_scroll)
                .viewport_from_layout(),
        );
        // a fade at the bottom says there is more under it in a low window
        let fade = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(NAV_FADE))
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(p.surface.opacity(0.), 0.),
                gpui::linear_color_stop(p.surface, 1.),
            ));
        let nav = div()
            .relative()
            .flex_none()
            .w(crate::theme::spx(230.))
            // big text in a small window: the page keeps the most room, long names wrap
            .max_w(gpui::relative(0.38))
            .h_full()
            .child(nav)
            .child(fade)
            .child(bar);
        // min_w_0: the card is a flex row, without it the widest row of a page set the
        // width and the right side fell outside the card at 1024 px
        div().flex().flex_1().min_h_0().min_w_0().child(nav).child(
            div()
                .id("settings-page")
                .flex_1()
                // without it a wide row made the page wider than the dialog
                .min_w_0()
                .overflow_y_scrollbar()
                .px_12()
                .py_10()
                // the whole width up to a readable line length, the same on every page
                .child(page.w_full().max_w(crate::theme::spx(PAGE_MAX_W))),
        )
    }

    /// Go to a page, pages with server data load it now.
    /// The settings popup goes, the screen behind it is back.
    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        if matches!(self.view, View::Settings(_)) {
            self.view = match self.settings_behind {
                View::Settings(_) => View::Mail,
                v => v,
            };
            cx.notify();
        }
    }

    /// While the popup is dragged: moves and release over the whole window, so it keeps
    /// following when the mouse is a moment outside the card
    fn settings_drag_layer(&self, cx: &mut Context<Self>) -> gpui::Canvas<()> {
        let this = cx.entity().downgrade();
        let dragging = self.settings_drag.is_some();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                let t = this.clone();
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble {
                        return;
                    }
                    let view = window.viewport_size();
                    let view = (f32::from(view.width), f32::from(view.height));
                    let _ = t.update(cx, |s, cx| {
                        let Some((start, (x0, y0))) = s.settings_drag else {
                            return;
                        };
                        // button not held anymore, the up slipped by: stop following
                        if ev.pressed_button != Some(gpui::MouseButton::Left) {
                            s.settings_drag = None;
                        } else {
                            let want = (
                                x0 + f32::from(ev.position.x - start.x),
                                y0 + f32::from(ev.position.y - start.y),
                            );
                            s.settings_shift = clamp_settings_shift(want, view);
                        }
                        cx.notify();
                    });
                });
                window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.button == gpui::MouseButton::Left
                    {
                        let _ = this.update(cx, |s, cx| {
                            s.settings_drag = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// The settings as a popup over the app, like outlook: a dim screen behind it, a
    /// click on that, the cross or Esc closes it.
    pub fn settings_overlay(
        &self,
        p: &Palette,
        view: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{InteractiveElement as _, IntoElement as _, StatefulInteractiveElement as _};
        use gpui_kit::component::button::ButtonVariants as _;
        let View::Settings(section) = self.view else {
            return None;
        };
        let (card, dim, edge) = dialog_look(p);
        // clamped again here: after a drag the window can have shrunk, the grip
        // would be out of reach then
        let (sx, sy) = clamp_settings_shift(
            self.settings_shift,
            (f32::from(view.width), f32::from(view.height)),
        );
        let grip = p.border;
        Some(
            div()
                .absolute()
                // the top bar stays free: it is the title bar of the window too, its
                // buttons and the drag must keep working
                .top(crate::theme::spx(crate::views::shell::TOP_BAR_H))
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("settings-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(dim)
                        .occlude()
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                )
                .child(self.settings_drag_layer(cx))
                .child(
                    div()
                        .id("settings-card")
                        .relative()
                        // moved by the grip at the top, from the middle
                        .left(px(sx))
                        .top(px(sy))
                        .w(gpui::relative(0.9))
                        .max_w(crate::theme::spx(1280.))
                        .h(gpui::relative(0.88))
                        .flex()
                        .bg(card)
                        .border_1()
                        .border_color(edge)
                        .rounded_lg()
                        .shadow_lg()
                        .overflow_hidden()
                        .occlude()
                        .child(self.render_settings(section, p, cx))
                        // the strip at the top is the handle to move the popup, it lies in
                        // the empty padding above the menu title so it hides nothing
                        .child(
                            div()
                                .id("settings-grip")
                                .absolute()
                                .top_0()
                                // only the middle, the page under it keeps its clicks
                                // when it is scrolled up to the edge
                                .left(gpui::relative(0.5))
                                .ml(px(-SETTINGS_GRIP_W / 2.))
                                .w(px(SETTINGS_GRIP_W))
                                .h(px(SETTINGS_GRIP_H))
                                .flex()
                                .justify_center()
                                .pt(px(8.))
                                .cursor(gpui::CursorStyle::OpenHand)
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(
                                        "Drag to move, double click to center",
                                    )
                                    .build(window, cx)
                                })
                                .on_mouse_up(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                                        if this.settings_drag.take().is_some() {
                                            cx.notify();
                                        }
                                    }),
                                )
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                                        if ev.click_count >= 2 {
                                            this.settings_shift = (0., 0.);
                                            this.settings_drag = None;
                                        } else {
                                            // from where it is drawn, not from a place out
                                            // of a bigger window, else it jumps
                                            let v = window.viewport_size();
                                            this.settings_shift = clamp_settings_shift(
                                                this.settings_shift,
                                                (f32::from(v.width), f32::from(v.height)),
                                            );
                                            this.settings_drag =
                                                Some((ev.position, this.settings_shift));
                                        }
                                        // draws again, now with the listeners of the drag
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(div().w(crate::theme::spx(40.)).h(px(4.)).rounded_full().bg(grip)),
                        )
                        .child(
                            div().absolute().top_3().right_3().child(
                                Button::new("settings-close")
                                    .icon(gpui_kit::assets::IconName::Close)
                                    .small()
                                    .ghost()
                                    .tooltip("Close the settings (Esc)")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.close_settings(cx)),
                                    ),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn open_section(&mut self, s: Section, window: &mut gpui::Window, cx: &mut Context<Self>) {
        // the popup opens over what was on screen, that comes back when it closes
        if !matches!(self.view, View::Settings(_)) {
            crate::perf::mark("page Settings");
            self.settings_behind = self.view;
            // a new popup opens in the middle again
            self.settings_shift = (0., 0.);
            self.settings_drag = None;
        }
        if self.settings_search.is_none() {
            let input = cx.new(|cx| {
                gpui_kit::component::input::InputState::new(window, cx)
                    .placeholder("Search settings")
            });
            // the menu filters while typing
            self.settings_search_sub = Some(cx.subscribe(
                &input,
                |_, _, _: &gpui_kit::component::input::InputEvent, cx| cx.notify(),
            ));
            self.settings_search = Some(input);
        }
        self.view = View::Settings(s);
        match s {
            Section::Storage => {
                self.refresh_storage_stats_async(cx);
                self.refresh_account_sizes(cx);
            }
            Section::MailboxStorage => self.open_mailbox_storage(cx),
            Section::Addons => self.open_addons(cx),
            Section::StorageOffline => self.count_offline_folders(cx),
            Section::StorageCleanup => self.refresh_storage_stats_async(cx),
            Section::AutoReplies => self.open_auto_replies(window, cx),
            Section::Agents => self.open_ai_settings(window, cx),
            Section::Rules => self.open_rules(cx),
            Section::ColourRules => self.open_colour_rules(cx),
            Section::Encryption => self.open_pgp_settings(window, cx),
            Section::Signatures => self.open_quotes(window, cx),
            Section::DavAccounts => self.open_contact_groups(window, cx),
            Section::Account => {
                self.open_send_from(window, cx);
                self.open_auto_copies(window, cx);
            }
            Section::Shortcuts => self.open_shortcuts(window, cx),
            Section::Gateway => self.open_gateway_settings(window, cx),
            Section::General => self.check_eml_default(cx),
            _ => {}
        }
    }

    /// Fields without a text editor in the ui yet are edited in the json file.
    pub fn open_settings_file(&mut self, cx: &mut Context<Self>) {
        // the demo keeps its settings in memory, the real file is not touched
        if self.demo {
            self.notice = Some("Demo mode: the settings file is not opened".into());
            cx.notify();
            return;
        }
        if !self.paths.settings.exists() {
            match settings::on_disk::save_seen(&self.paths.settings, &self.settings) {
                Ok(seen) => self.settings_seen = Some(seen),
                Err(e) => {
                    self.notice = Some(format!("Settings not saved: {e}"));
                    return;
                }
            }
        }
        cx.open_with_system(&self.paths.settings);
    }

    pub fn reload_settings_file(&mut self, cx: &mut Context<Self>) {
        // no real settings in the demo, not even for reading
        if self.demo {
            self.notice = Some("Demo mode: the settings file is not loaded".into());
            cx.notify();
            return;
        }
        // a file that is not valid loads nothing: before it gave the defaults, and the
        // save after it wrote those over all accounts and signatures
        use settings::on_disk::OnDisk;
        match settings::on_disk::check(&self.paths.settings, None) {
            OnDisk::Changed(fresh, seen) => {
                self.settings_seen = Some(seen);
                // Reload means: the file like it is, a waiting change of the app is dropped
                self.settings_waiting = None;
                // the lock never comes from the file: else a edit outside the app takes
                // the pin away, and the keyring copy with it
                self.update_settings(
                    move |s| {
                        let lock = std::mem::take(&mut s.lock);
                        *s = *fresh;
                        s.lock = lock;
                    },
                    cx,
                );
            }
            OnDisk::Broken => {
                self.notice =
                    Some("settings.json is not valid, nothing loaded. Fix the file and try again".into());
                cx.notify();
            }
            OnDisk::Unreadable => {
                self.notice = Some("settings.json can not be read, nothing loaded".into());
                cx.notify();
            }
            OnDisk::Same => {
                self.notice = Some("There is no settings.json to load".into());
                cx.notify();
            }
        }
    }

    /// For Developer: normal users have nothing to do in this file.
    pub fn file_buttons(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap_2()
            .child(
                ui::button("open-settings-file", "Open settings.json", p, false)
                    .on_click(cx.listener(|this, _, _, cx| this.open_settings_file(cx))),
            )
            .child(
                ui::button("reload-settings-file", "Reload", p, false)
                    .on_click(cx.listener(|this, _, _, cx| this.reload_settings_file(cx))),
            )
    }
}

/// The settings popup and the dim behind it. On a dark page the card is a step lighter
/// with a light edge and the dim is stronger, it had the colour of the page before and
/// the dim was hard to see.
fn dialog_look(p: &Palette) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    if p.bg.l < 0.5 {
        let card = gpui::hsla(p.bg.h, p.bg.s, (p.bg.l + 0.07).min(1.), 1.);
        (
            card,
            gpui::hsla(0., 0., 0., 0.62),
            gpui::hsla(0., 0., 1., 0.16),
        )
    } else {
        (p.bg, gpui::hsla(0., 0., 0., 0.45), p.border)
    }
}

#[cfg(test)]
mod search_tests {
    use super::{Palette, Section, dialog_look};

    #[test]
    fn settings_search_finds_pages_by_word() {
        assert!(Section::Mcp.matches("token"));
        assert!(
            Section::AutoReplies.matches("out of office") || Section::AutoReplies.matches("office")
        );
        assert!(Section::Signatures.matches("Signature"));
        assert!(Section::Appearance.matches("dark"));
        assert!(!Section::Encryption.matches("dark"));
        assert!(Section::DavAccounts.matches("caldav"));
        assert!(Section::DavAccounts.matches("CardDAV"));
        assert!(Section::DavAccounts.matches("contacts groups") && !Section::Compose.matches("distribution"));
        assert!(Section::Encryption.matches("pgp") && Section::Encryption.matches("s/mime"));
        assert!(Section::Compose.matches("spelling"));
        assert!(Section::Translate.matches("deepl") && !Section::Sync.matches("deepl"));
        assert!(Section::Calendar.matches("teams meetings"));
        assert!(!Section::Calendar.matches("teams pizza"));
        assert!(!Section::Account.matches("caldav"));
        assert!(Section::Encryption.matches(""), "an empty search finds all");
    }

    #[test]
    fn the_storage_pages_are_found() {
        for s in [
            Section::Storage,
            Section::StorageOffline,
            Section::StorageCleanup,
        ] {
            assert!(s.matches("storage"), "{s:?}");
            assert!(s.matches("cache"), "{s:?}");
        }
        assert!(Section::Storage.matches("disk"));
        assert!(Section::StorageOffline.matches("attachments"));
        assert!(Section::StorageCleanup.matches("compact"));
        assert!(Section::StorageCleanup.matches("period"));
        // every page is in the menu once
        let all: Vec<Section> = super::GROUPS
            .iter()
            .flat_map(|(_, s)| s.iter().copied())
            .collect();
        for s in [
            Section::Storage,
            Section::StorageOffline,
            Section::StorageCleanup,
        ] {
            assert_eq!(all.iter().filter(|x| **x == s).count(), 1);
        }
    }

    #[test]
    fn the_dark_settings_card_stands_out() {
        let mut p = Palette::for_tests();
        p.bg = gpui::hsla(0., 0., 0.05, 1.);
        let (card, dim, _) = dialog_look(&p);
        assert!(card.l > p.bg.l + 0.05);
        assert!(dim.a > 0.5);
        p.bg = gpui::hsla(0., 0., 0.98, 1.);
        let (card, _, _) = dialog_look(&p);
        assert_eq!(card, p.bg);
    }
}

#[cfg(test)]
mod tests {
    use super::clamp_settings_shift;

    #[test]
    fn settings_popup_stays_reachable() {
        let win = (1600., 1000.);
        // a small move is kept as is
        assert_eq!(clamp_settings_shift((30., -10.), win), (30., -10.));
        // far up: the top stops at the title bar, the grip cant hide under it
        let (_, y) = clamp_settings_shift((0., -5000.), win);
        let area_h = 1000. - crate::views::shell::TOP_BAR_H;
        assert!((y + (area_h - area_h * 0.88) / 2.).abs() < 0.01);
        // far away to the sides and down: a piece of the card stays in the window
        let (x, y) = clamp_settings_shift((9000., 9000.), win);
        assert!(x < 1600. && y < area_h);
        let (x, _) = clamp_settings_shift((-9000., 0.), win);
        assert!(x > -1600.);
        // a tiny window gives no panic
        let _ = clamp_settings_shift((5., 5.), (10., 10.));
    }
}
