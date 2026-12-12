// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings dialog: a nav on the left, one page per section.

mod browser;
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
    Signatures,
    AutoReplies,
    Rules,
    ColourRules,
    Privacy,
    Pgp,
    Smime,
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
            Self::Signatures => I::SquarePen,
            Self::AutoReplies => I::Reply,
            Self::Rules => I::List,
            Self::ColourRules => I::Paintbrush,
            Self::Privacy => I::ShieldBan,
            Self::Pgp => I::ShieldAlert,
            Self::Smime => I::ShieldCheck,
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
            Self::Gateway => I::Network,
            Self::Developer => I::FileText,
            Self::Help => I::CircleQuestionMark,
            Self::About => I::Info,
        }
    }

    /// Words a search in the settings finds this page by, besides its name.
    fn keywords(self) -> &'static str {
        match self {
            Self::General => {
                "browser hidden start tray close holidays combined inbox calendar statistics stats presence teams status online dot photo photos picture avatar clear login sign in autostart startup boot proxy socks socks5 network"
            }
            Self::Notifications => "sound bell popup desktop preview quiet mute",
            Self::Appearance => {
                "theme dark light colour color scheme font size zoom compact ribbon picture header name title"
            }
            Self::Mail => {
                "reading pane conversation focused preview read images remote undo send spelling spell favorites translate deepl libretranslate idle push"
            }
            Self::Addons => "addons add-ons add on themes theme gallery github colours colors pictures background extension",
            Self::Signatures => "signature template snippet quotes cookie",
            Self::AutoReplies => "out of office away vacation holiday automatic reply",
            Self::Rules => "rule filter move inbox",
            Self::ColourRules => {
                "colour color rules conditional formatting highlight message list sender subject"
            }
            Self::Privacy => {
                "privacy security tracker trackers tracking pixel spy links utm clean block phishing look-alike lookalike external sender warning"
            }
            Self::Pgp => "encrypt sign key gpg openpgp",
            Self::Smime => "encrypt sign certificate smime s/mime p12 pfx x509",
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
                "calendar working hours work days work week all accounts combined teams meetings join rusty teams browser caldav carddav dav contacts address books nextcloud radicale baikal sogo icloud fastmail"
            }
            Self::Todo => "to do tasks delete confirm starred important planned smart lists",
            Self::Shortcuts => "keyboard shortcuts keys hotkeys keymap bindings",
            Self::Lock => "lock pin code screen auto lock minutes security privacy",
            Self::Agents => "ai assistant claude codex prompt instructions summarize translate",
            Self::Mcp => "token port agents server folders",
            Self::Account => {
                "account sign in sign out add remove imap outlook.com gmail colour hide hidden folders cc bcc copies"
            }
            Self::Gateway => "gateway gateways vm windows remote browser edge chrome other machine",
            Self::Developer => "log debug endpoints",
            Self::Help => "help shortcuts keys",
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
            Self::Mail => "Mail",
            Self::Signatures => "Signatures & templates",
            Self::AutoReplies => "Automatic replies",
            Self::Rules => "Rules",
            Self::ColourRules => "Colour rules",
            Self::Privacy => "Privacy & security",
            Self::Pgp => "Encryption (PGP)",
            Self::Smime => "Encryption (S/MIME)",
            Self::Storage => "Disk usage",
            Self::MailboxStorage => "Mailbox on the server",
            Self::StorageOffline => "Kept offline",
            Self::StorageCleanup => "Clean up",
            Self::Regional => "Regional",
            Self::Todo => "To Do",
            Self::Calendar => "Calendar",
            Self::Lock => "Lock",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Agents => "Agents",
            Self::Mcp => "Local server (MCP)",
            Self::Account => "Account",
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
const GROUPS: [(&str, &[Section]); 7] = [
    ("Accounts", &[Section::Account, Section::Gateway]),
    (
        "General",
        &[
            Section::General,
            Section::Appearance,
            Section::Addons,
            Section::Notifications,
            Section::Regional,
            Section::Lock,
            Section::Shortcuts,
            Section::Todo,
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
            Section::Signatures,
            Section::AutoReplies,
            Section::Rules,
            Section::ColourRules,
            Section::Privacy,
            Section::Pgp,
            Section::Smime,
        ],
    ),
    ("Calendar", &[Section::Calendar]),
    ("AI and tools", &[Section::Agents, Section::Mcp]),
    ("Help", &[Section::Help, Section::Developer, Section::About]),
];

impl Shell {
    pub fn render_settings(&self, section: Section, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut nav = div()
            .flex()
            .flex_col()
            .w(px(230.))
            .min_h_full()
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
                nav = nav.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(p.muted)
                        .child("Nothing found"),
                );
            }
            for s in found {
                let selected = s == section;
                let raised = p.raised;
                nav = nav.child(
                    div()
                        .id(("settings-found", s as usize))
                        .px_4()
                        .py_1p5()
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
                        .child(s.label()),
                );
            }
        }
        // groups like the settings of outlook, small groups so no folding, always open
        for (g, (title, items)) in GROUPS.iter().enumerate().filter(|_| q.trim().is_empty()) {
            let title_s: &'static str = title;
            nav = nav.child(
                div()
                    .id(("settings-group", g))
                    .px_4()
                    .pt_4()
                    .pb_1()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(title_s),
            );
            for s in items.iter().copied() {
                let selected = s == section;
                let raised = p.raised;
                nav = nav.child(
                    div()
                        .id(("settings-nav", s as usize))
                        .pl_4()
                        .pr_4()
                        .py_1p5()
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
                        .child(s.label()),
                );
            }
        }
        let page = match section {
            Section::General => self.page_general(p, cx),
            Section::Notifications => self.page_notifications(p, cx),
            Section::Appearance => self.page_appearance(p, cx),
            Section::Addons => self.page_addons(p, cx),
            Section::Mail => self
                .page_mail(p, cx)
                .child(self.contact_groups_section(p, cx)),
            Section::Signatures => self.page_signatures(p, cx),
            Section::AutoReplies => self.page_auto_replies(p, cx),
            Section::Rules => self.page_rules(p, cx),
            Section::ColourRules => self.page_colour_rules(p, cx),
            Section::Privacy => self.page_privacy(p, cx),
            Section::Pgp => self.page_pgp(p, cx),
            Section::Smime => self.page_smime(p, cx),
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
            Section::Gateway => self.page_gateway(p, cx),
            Section::Help => self.page_help(p, cx),
            Section::About => self.page_about(p, cx),
            Section::Developer => self.page_developer(p, cx),
        };
        // the menu scrolls on its own too, a low window cut off the last sections
        // its own width: the scroll wrapper takes the size of what it wraps, without one it
        // took the whole width and the page was gone
        let nav = div()
            .id("settings-nav")
            .flex_none()
            .w(px(230.))
            .h_full()
            .overflow_y_scrollbar()
            .child(nav);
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
        let nav = div().relative().flex_none().h_full().child(nav).child(fade);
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
                .child(page.w_full().max_w(px(PAGE_MAX_W))),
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

    /// The settings as a popup over the app, like outlook: a dim screen behind it, a
    /// click on that, the cross or Esc closes it.
    pub fn settings_overlay(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{InteractiveElement as _, IntoElement as _, StatefulInteractiveElement as _};
        use gpui_kit::component::button::ButtonVariants as _;
        let View::Settings(section) = self.view else {
            return None;
        };
        let (card, dim, edge) = dialog_look(p);
        Some(
            div()
                .absolute()
                // the top bar stays free: it is the title bar of the window too, its
                // buttons and the drag must keep working
                .top(px(crate::views::shell::TOP_BAR_H))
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
                .child(
                    div()
                        .id("settings-card")
                        .relative()
                        .w(gpui::relative(0.9))
                        .max_w(px(1280.))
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
            Section::Pgp => self.open_pgp_settings(window, cx),
            Section::Signatures => self.open_quotes(window, cx),
            Section::Mail => self.open_contact_groups(window, cx),
            Section::Account => {
                self.open_send_from(window, cx);
                self.open_auto_copies(window, cx);
            }
            Section::Shortcuts => self.open_shortcuts(window, cx),
            Section::Gateway => self.open_gateway_settings(window, cx),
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
        if !self.paths.settings.exists()
            && let Err(e) = settings::save(&self.paths.settings, &self.settings)
        {
            self.notice = Some(format!("Settings not saved: {e}"));
            return;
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
        let fresh = settings::load(&self.paths.settings);
        self.update_settings(|s| *s = fresh, cx);
    }

    pub fn file_buttons(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .justify_end()
            .gap_2()
            .pt_4()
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
        assert!(!Section::Pgp.matches("dark"));
        assert!(Section::Calendar.matches("caldav"));
        assert!(Section::Calendar.matches("CardDAV"));
        assert!(Section::Calendar.matches("teams meetings"));
        assert!(!Section::Calendar.matches("teams pizza"));
        assert!(!Section::Account.matches("caldav"));
        assert!(Section::Pgp.matches(""), "an empty search finds all");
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
