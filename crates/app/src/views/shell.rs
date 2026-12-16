// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Context, Div, IntoElement, ParentElement, Render, Styled, Window, actions,
    div, prelude::*, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::{ComposeKind, MoveTarget};
use outlook_core::SessionState;
use settings::{Pane, ReadingPane};

use crate::state::{Shell, View};
use crate::sync::SyncStatus;
use crate::theme::{self, Palette};

actions!(
    mail,
    [
        NewMail,
        Reply,
        ReplyAll,
        Forward,
        Delete,
        DeletePermanently,
        ToggleRead,
        ToggleFlag,
        Archive,
        NextMessage,
        PrevMessage,
        SyncNow,
        FindInMail,
        FocusSearch,
        QuickJump,
        CopyMailText,
        SelectAllMailText,
        PrintMail,
        Module1,
        Module2,
        Module3,
        Module4,
        Module5,
        Module6,
        Module7,
        ShowShortcuts,
        GroupAll,
        GroupNext,
        GroupPrev,
        Group1,
        Group2,
        Group3,
        Group4,
        Group5,
        CloseMailTab,
        NextMailTab,
        PrevMailTab
    ]
);

const CONTEXT: &str = "Mail";

impl Shell {
    /// Ctrl+number: the module at that place of the rail
    fn go_module_nr(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = super::rail::MODULES.get(i) {
            self.go_module(*v, window, cx);
        }
    }

    /// There is a mail before (-1) or after (1) the open one in the list.
    pub(crate) fn can_step(&self, delta: isize) -> bool {
        let list = self.visible_messages();
        let pos = self
            .selected_message
            .as_ref()
            .and_then(|id| list.iter().position(|m| &m.id == id));
        pos.and_then(|i| i.checked_add_signed(delta))
            .is_some_and(|j| j < list.len())
    }

    pub(crate) fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let list = self.visible_messages();
        if list.is_empty() {
            return;
        }
        let pos = self
            .selected_message
            .as_ref()
            .and_then(|id| list.iter().position(|m| &m.id == id));
        let next = match pos {
            Some(i) => i.saturating_add_signed(delta).min(list.len() - 1),
            None => 0,
        };
        let id = list[next].id.clone();
        self.open_message(id, cx);
        self.reveal_in_list(next);
        cx.notify();
    }

    /// PgDn, PgUp, Home and End with the focus on the list: the mail a page further
    /// (or the first, the last) opens, like up and down do one at a time.
    pub(crate) fn list_page_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let len = self.visible_messages().len() as isize;
        if len == 0 {
            return false;
        }
        let page = self.list_page_rows();
        let delta = match key {
            "pagedown" => page,
            "pageup" => -page,
            "home" => -len,
            "end" => len,
            _ => return false,
        };
        self.step(delta, cx);
        true
    }

    /// How many rows the list shows now, one less so the last one stays in sight.
    /// Group heads (Today, Yesterday) count too, near enough for a page.
    fn list_page_rows(&self) -> isize {
        let st = &self.list_state;
        let bottom = st.viewport_bounds().bottom();
        let mut ix = st.logical_scroll_top().item_ix;
        let mut seen: isize = 0;
        while seen < 500 {
            match st.bounds_for_item(ix) {
                Some(b) if b.top() < bottom => {
                    seen += 1;
                    ix += 1;
                }
                _ => break,
            }
        }
        // nothing laid out yet: a usual page
        if seen == 0 { 8 } else { (seen - 1).max(1) }
    }

    fn reply_kind(&self, make: fn(String) -> ComposeKind) -> Option<ComposeKind> {
        self.selected_message.clone().map(make)
    }

    /// Folder pane visible in the mail view. A narrow window hides it by itself, else
    /// the reader kept only a strip of ~70 px at 800 px (header words broken in two).
    pub(crate) fn folders_shown(&self) -> bool {
        if narrow_window() {
            self.folders_open_narrow
        } else {
            self.settings.appearance.folder_pane
        }
    }

    /// The hamburger: in a narrow window it opens the pane only for now, the setting
    /// for the normal width stays as it is.
    pub(crate) fn toggle_folders(&mut self, cx: &mut Context<Self>) {
        if narrow_window() {
            self.folders_open_narrow = !self.folders_open_narrow;
        } else {
            self.update_settings(|s| s.appearance.folder_pane = !s.appearance.folder_pane, cx);
        }
    }

    fn mail_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        // a mail being written takes the place of list and reader, the folders stay
        let writing = self
            .compose_active
            .and_then(|i| self.compose_tabs.get(i))
            .cloned();
        let content = match writing {
            Some(view) => div().size_full().child(view).into_any_element(),
            None => {
                let list = self.message_pane(p, cx);
                match self.settings.mail.reading_pane {
                    ReadingPane::Right => h_resizable("list-reader-h")
                        .on_resize(self.on_split(Pane::ListRight, cx))
                        .child(
                            resizable_panel()
                                .size(self.pane_size(Pane::ListRight))
                                .size_range(pane_range(Pane::ListRight))
                                .child(list),
                        )
                        .child(resizable_panel().child(self.reader_pane(p, cx)))
                        .into_any_element(),
                    ReadingPane::Bottom => v_resizable("list-reader")
                        .on_resize(self.on_split(Pane::ListBottom, cx))
                        .child(
                            resizable_panel()
                                .size(self.pane_size(Pane::ListBottom))
                                .size_range(pane_range(Pane::ListBottom))
                                .child(list),
                        )
                        .child(resizable_panel().child(self.reader_pane(p, cx)))
                        .into_any_element(),
                    ReadingPane::Off => div().size_full().child(list).into_any_element(),
                }
            }
        };
        // the tabs of the mails being written sit under the content only, right of the
        // folders, like outlook
        let right = v_flex()
            .size_full()
            .children(self.folder_tab_strip(p, cx))
            .child(div().flex_1().min_h_0().child(content))
            .children(self.compose_tab_bar(p, cx));
        let panes = if self.folders_shown() {
            h_resizable("mail-panes")
                .on_resize(self.on_split(Pane::Folders, cx))
                .child(
                    resizable_panel()
                        .size(self.pane_size(Pane::Folders))
                        .size_range(pane_range(Pane::Folders))
                        .child(self.folder_pane_with_quota(p, cx)),
                )
                .child(resizable_panel().child(right))
                .into_any_element()
        } else {
            // folder pane hidden (View > Folder pane): the mail has the whole width
            right.into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.toolbar(p, cx))
            .child(div().flex_1().min_h_0().child(panes))
    }

    fn status_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (label, color) = match &self.session {
            _ if self.demo => ("Demo mode, made-up data".to_string(), p.muted),
            SessionState::Idle => (
                "Not signed in, showing the local cache".to_string(),
                p.muted,
            ),
            SessionState::Starting => ("Starting session".to_string(), p.muted),
            SessionState::NeedsSignIn => match self.gateway_name(&self.active_id) {
                Some(gw) => (super::status_accounts::waiting_on_gateway(&gw), p.accent),
                None => ("Waiting for sign-in in the browser".to_string(), p.accent),
            },
            SessionState::Ready { .. } => (
                match &self.account {
                    Some((name, addr)) if !addr.is_empty() => {
                        format!("Signed in as {name} <{addr}>")
                    }
                    _ => "Signed in".to_string(),
                },
                p.text,
            ),
            SessionState::Failed(e) => (format!("Session failed: {e}"), p.danger),
        };
        let running = !matches!(self.session, SessionState::Idle | SessionState::Failed(_));
        let mut bar = h_flex()
            .gap_3()
            .px_4()
            .py_1()
            .border_t_1()
            .border_color(p.border)
            .bg(p.surface)
            .text_sm();
        // more accounts: how many are connected and an arrow to their list
        bar = match self.status_accounts(p, cx) {
            Some(all) => bar.child(all),
            None => bar.child(div().flex_1().truncate().text_color(color).child(label)),
        };
        // the real target of a protected link, its host in full colour
        bar = bar.children(self.hover_link.as_deref().map(|u| super::link_unwrap::status_link(u, p)));
        // mails that wait for their account: they are saved, not lost
        if !self.outbox.is_empty() {
            let n = self.outbox.len();
            let refused = self.outbox_refused();
            let raised = p.raised;
            let label = if refused > 0 {
                format!("Local outbox ({n}), {refused} not sent")
            } else {
                format!("Local outbox ({n})")
            };
            bar = bar.child(
                div()
                    .id("outbox-count")
                    .text_color(if refused > 0 { p.danger } else { p.text })
                    // a click shows what waits, there was no place to see it before
                    .cursor_pointer()
                    .px_1()
                    .rounded_sm()
                    .hover(move |s| s.bg(raised))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.outbox_panel = !this.outbox_panel;
                        this.local.panel = false;
                        cx.notify();
                    }))
                    .child(label)
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "Mail that waits in the Local outbox. Click to see it, open it again, send it now or delete it",
                        )
                        .build(window, cx)
                    }),
            );
        }
        // changes made offline that wait for the server
        bar = bar.children(self.pending_status(p, cx));
        if let Some(ps) = &self.pending_send {
            bar = bar
                .child(div().text_color(p.text).child(format!(
                    "Sending {} in {}s",
                    ps.subject,
                    ps.seconds_left()
                )))
                .child(
                    Button::new("undo-send")
                        .label("Undo")
                        .xsmall()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.undo_send(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("send-now")
                        .label("Send now")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.flush_send(cx);
                            cx.notify();
                        })),
                );
        }
        // one line: the latest message (or that a sync runs), the arrow opens the list
        bar = bar.children(self.status_latest(p, cx));
        if self.mcp.is_some() {
            // a small icon, what it is in the tooltip
            bar = bar.child(
                Button::new("local-server")
                    .icon(gpui_kit::assets::IconName::Server)
                    .xsmall()
                    .ghost()
                    .text_color(p.muted)
                    .tooltip("Local server for other apps: on"),
            );
        }
        // the AI of the open mail, also with its panel closed
        bar = bar.children(self.ai_status_button(p, cx));
        if matches!(self.session, SessionState::Ready { .. }) && self.sync != SyncStatus::Running {
            bar = bar.child(
                Button::new("sync-now")
                    .label("Sync")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.start_sync(Duration::ZERO, cx))),
            );
        }
        // no button on the empty first account: there is nothing to sign in to, the
        // welcome popup asks wich account to add
        if !self.demo && !self.hidden_account(&self.active_id) {
            // an imap or pop account connects to its server, it has no sign-in page
            let offline = if self.kind_of(&self.active_id).is_mail_server() {
                "Connect"
            } else {
                "Sign in"
            };
            let action = if running { "Go offline" } else { offline };
            bar = bar.child(
                Button::new("session-toggle")
                    .label(action)
                    .xsmall()
                    .when(!running, |b| b.primary())
                    .when(running, |b| {
                        b.ghost()
                            .tooltip("Stop talking to the server, the cached mail stays")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if running {
                            // ends the session, so ask first
                            this.ask(
                                "Go offline?",
                                "Syncing and sending stop until you sign in again. \
                                 Your cached mail stays readable.",
                                "Go offline",
                                false,
                                |s, cx| {
                                    s.stop_session();
                                    cx.notify();
                                },
                                cx,
                            );
                        } else {
                            this.start_session(cx)
                        }
                        cx.notify();
                    })),
            );
        }
        // the last one, at the same place as in outlook
        bar.children(self.zoom_control(p, cx))
    }

    /// Like outlook: the name left, the search in the middle, settings at the right.
    /// The grid of apps left in the top bar, like outlook web: the other microsoft 365
    /// apps, they open in the browser.
    fn app_grid(&self, p: &Palette, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use gpui_kit::assets::IconName as I;
        const APPS: [(&str, &str, I); 5] = [
            (
                "Microsoft 365",
                "https://www.microsoft365.com/",
                I::LayoutGrid,
            ),
            ("Word", "https://www.office.com/launch/word", I::FileText),
            ("Excel", "https://www.office.com/launch/excel", I::Sheet),
            (
                "PowerPoint",
                "https://www.office.com/launch/powerpoint",
                I::Presentation,
            ),
            ("Teams", "https://teams.microsoft.com/", I::Video),
        ];
        let this = cx.entity().downgrade();
        Button::new("app-grid")
            // the dots of the app launcher, in the colour of the theme
            .icon(gpui_kit::assets::IconName::Grip)
            .text_color(p.accent)
            .xsmall()
            .ghost()
            .tooltip("Other apps, they open in the browser")
            .dropdown_menu(move |mut menu, _, _| {
                for (name, url, icon) in APPS {
                    let t = this.clone();
                    menu = menu.item(
                        gpui_kit::component::menu::PopupMenuItem::new(name)
                            .icon(icon)
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| s.open_link(url, cx));
                            }),
                    );
                }
                menu
            })
    }

    fn top_bar(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = &p.area(::settings::ThemeArea::TopBar);
        let in_settings = matches!(self.view, View::Settings(_));
        let system_bar =
            crate::chrome::opened_with(window, cx, self.settings.appearance.system_title_bar);
        let is_title_bar = crate::chrome::is_title_bar(window, system_bar);
        // as wide as the name needs (a long company name fits), it may grow up to the
        // search box, only then it gets cut
        let left = h_flex()
            .flex_initial()
            .min_w(crate::theme::spx(240.))
            .gap_2()
            .items_center()
            .children((!self.demo).then(|| div().occlude().child(self.app_grid(p, cx))))
            .child(gpui::img(logo()).size(px(22.)))
            .child(
                div()
                    .min_w_0()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .truncate()
                    .child(
                        self.settings
                            .appearance
                            .title
                            .clone()
                            .unwrap_or_else(|| ::settings::DISPLAY_NAME.to_owned()),
                    ),
            );
        let search =
            div()
                .flex_1()
                // the search gives way first on a small window, the window buttons
                // at the right must stay whole
                .min_w_0()
                .flex()
                .justify_center()
                .when(!in_settings, |d| {
                    // only the box itself, the room beside it still moves the window
                    d.child(
                        h_flex()
                            .w(crate::theme::spx(520.))
                            .min_w_0()
                            .flex_shrink_1()
                            .gap_1()
                            .occlude()
                            .child(div().flex_1().min_w_0().child(self.search_box(p, window, cx)))
                            // the operators (from:, is:unread ...), a click shows them all
                            .child(self.search_help_button(cx)),
                    )
                });
        let who = self.account.as_ref().map(|(name, addr)| {
            // an imap server gives no name: the address gives the letter then, the circle
            // was empty before
            let face = if name.trim().is_empty() { addr } else { name };
            let avatar = super::avatar::avatar(face, self.account_photo.clone(), 28., self.scale);
            // your own teams status in the corner, like teams and new outlook
            let avatar = match self.dot_rgb(addr).map(|rgb| crate::hover_parts::presence_dot_sized(rgb, p, 11.)) {
                Some(dot) => div().relative().child(avatar).child(dot).into_any_element(),
                None => avatar,
            };
            let big = BigAvatar {
                name: face.clone(),
                photo: self.account_photo.clone(),
                scale: self.scale,
            };
            let (name, addr) = (name.clone(), addr.clone());
            // the account page of the active account, the one the header shows, none
            // for imap
            let page = account_page(&self.kind_of(&self.active_id));
            let this = cx.entity().downgrade();
            // the other accounts, a click makes one the active one
            let others: Vec<(String, String)> = self
                .others
                .iter()
                .map(|o| (o.id.clone(), o.label()))
                .collect();
            // only the round picture, no button box around it
            Button::new("account-menu")
                .ghost()
                .compact()
                .p_0()
                .rounded(gpui_kit::component::button::ButtonRounded::Size(px(16.)))
                .tooltip("Account")
                .child(avatar)
                .dropdown_menu(move |menu, _, _| {
                    account_menu(menu, &name, &addr, &others, big.clone(), page, this.clone())
                })
        });
        let right = h_flex()
            .gap_2()
            .occlude()
            .children(who)
            .child(self.bell_button(p, cx))
            .child(
                Button::new("open-settings")
                    .icon(gpui_kit::assets::IconName::Settings)
                    .small()
                    .when(in_settings, |b| b.primary())
                    .when(!in_settings, |b| b.ghost())
                    .tooltip("Settings")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if in_settings {
                            this.close_settings(cx);
                        } else {
                            this.open_section(crate::settings::Section::General, window, cx);
                        }
                        cx.notify();
                    })),
            );
        let bar = h_flex()
            .relative()
            .flex_none()
            .h(crate::theme::spx(TOP_BAR_H))
            .px_4()
            .items_center()
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface);
        // the background picture: behind everything, a dark layer keeps the text readable
        let bar = match self.header_image.clone() {
            Some(img) => bar
                .text_color(gpui::white())
                .child(
                    gpui::img(img)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(gpui::ObjectFit::Cover),
                )
                .child(div().absolute().inset_0().bg(gpui::hsla(0., 0., 0., 0.45))),
            // the own header picture goes first, else the one of the theme
            None => crate::theme::backdrop(bar, ::settings::ThemeArea::TopBar, p, cx),
        };
        // as wide as the left side, then the search stays in the middle
        let right = h_flex()
            .flex_none()
            .min_w(crate::theme::spx(240.))
            .h_full()
            .justify_end()
            .child(right);
        let close_to_tray = self.settings.general.close_to_tray;
        let buttons = crate::chrome::draws_buttons(window, system_bar);
        let right = if buttons {
            let on_close: crate::chrome::OnClose = std::rc::Rc::new(move |window, _| {
                crate::close_main_window(close_to_tray, window)
            });
            right
                .gap_3()
                .child(crate::chrome::window_buttons(p, window, on_close))
        } else {
            right
        };
        let bar = bar
            // the window buttons go to the very edge, like the ones of the system
            .when(buttons, |b| b.pr_0())
            .pl(px(16.) + crate::chrome::left_inset(window, system_bar))
            .child(left)
            .child(search)
            .child(right);
        crate::chrome::title_bar(bar, window, cx, is_title_bar)
    }
}

impl Shell {
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // a new notice or sync outcome goes into the list behind the status bar arrow
        if self.record_status() {
            // draw again when it is due to leave the bar
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(super::status_log::SHOW_FOR)
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        self.sync_modal_focus(window, cx);
        // statistics turned off while its page was open: back to the mail
        if !self.settings.general.statistics {
            if self.view == View::Stats {
                self.view = View::Mail;
            }
            if self.settings_behind == View::Stats {
                self.settings_behind = View::Mail;
            }
        }
        let appearance = window.appearance();
        if appearance != self.system_appearance {
            // the desktop switched light/dark, follow it when the setting is System
            self.system_appearance = appearance;
            theme::apply(&self.settings.appearance, appearance, cx);
        }
        self.scale = window.scale_factor();
        self.sync_folder_tabs();
        if self.settings.agents.panel != "button" {
            // the AI panel is always there, its question field too
            self.ensure_ai_input(window, cx);
        }
        self.take_pending_compose(window, cx);
        let big = self.settings.appearance.ribbon_big;
        crate::ribbon::set_big(big);
        // the big ribbon has room for names in its small stacks, the line has not
        let narrow = if big {
            1200.
        } else {
            crate::ribbon::COMPACT_BELOW
        };
        let width = f32::from(window.viewport_size().width);
        crate::ribbon::set_compact(width < narrow * crate::theme::text_scale());
        // the real label widths, once, the fitting of the ribbon uses them
        crate::ribbon::measure_labels(window, super::toolbar::RIBBON_LABELS);
        crate::ribbon::set_width(width);
        let p = theme::palette(cx);
        // the photos of the people on screen, a few at a time in the background
        let wanted: Vec<String> = match self.view {
            View::Mail => self
                .visible_messages()
                .iter()
                .take(60)
                .map(|m| m.from_address.clone())
                .collect(),
            View::People => self
                .people
                .list
                .iter()
                .take(80)
                .filter_map(|c| c.emails.first().cloned())
                .collect(),
            View::Org => self
                .org
                .view
                .iter()
                .flat_map(|v| {
                    v.managers
                        .iter()
                        .chain(std::iter::once(&v.person))
                        .chain(&v.peers)
                        .chain(&v.reports)
                        .map(|p| p.address.clone())
                })
                .take(80)
                .collect(),
            View::Calendar => self
                .cal
                .open_event()
                .map(|e| e.attendees.iter().map(|a| a.address.clone()).collect())
                .unwrap_or_default(),
            View::Settings(_) | View::Drive | View::Todo | View::Stats => Vec::new(),
        };
        self.want_photos(wanted.iter().map(String::as_str), cx);
        if matches!(self.view, View::Mail) {
            // the rows at the top of the list with an attachment: their picture
            let ids: Vec<String> = self
                .visible_messages()
                .iter()
                .take(40)
                .filter(|m| m.has_attachments && !m.is_draft)
                .map(|m| m.id.clone())
                .collect();
            self.want_thumbs(ids.iter().map(String::as_str), cx);
        }
        if matches!(self.view, View::Calendar) && !self.cal.scrolled {
            // the day starts at eight, like outlook shows it
            self.cal.scrolled = true;
            self.cal
                .scroll
                .set_offset(gpui::point(px(0.), px(-8. * crate::calendar::hour_h())));
        }
        let body = match self.view {
            View::Mail => self.mail_body(&p, cx),
            View::Calendar => self.calendar_body(&p, cx),
            View::People => self.people_body(&p, cx),
            View::Org => self.org_body(&p, cx),
            View::Drive => self.drive_body(&p, cx),
            View::Todo => self.todo_body(&p, cx),
            View::Stats => self.stats_body(&p, cx),
            // the settings are a popup now: behind it what was on screen
            View::Settings(_) => match self.settings_behind {
                View::Calendar => self.calendar_body(&p, cx),
                View::People => self.people_body(&p, cx),
                View::Org => self.org_body(&p, cx),
                View::Drive => self.drive_body(&p, cx),
                View::Todo => self.todo_body(&p, cx),
                View::Stats => self.stats_body(&p, cx),
                _ => self.mail_body(&p, cx),
            },
        };
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .child(self.rail(&p, cx))
            // a flex column, else the flex_1 of the mail view has no height to fill
            .child(v_flex().flex_1().min_w_0().h_full().child(body));
        v_flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(self.settings.appearance.font_size))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &NewMail, _, cx| this.open_compose(ComposeKind::New, cx)),
            )
            .on_action(cx.listener(|this, _: &Reply, _, cx| {
                if let Some(k) = this.reply_kind(ComposeKind::Reply) {
                    this.open_compose(k, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ReplyAll, _, cx| {
                if let Some(k) = this.reply_kind(ComposeKind::ReplyAll) {
                    this.open_compose(k, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Forward, _, cx| {
                if let Some(k) = this.reply_kind(ComposeKind::Forward) {
                    this.open_compose(k, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Delete, _, cx| this.delete_targets(false, cx)))
            .on_action(
                cx.listener(|this, _: &DeletePermanently, _, cx| this.delete_targets(true, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleRead, _, cx| this.toggle_read_targets(cx)))
            .on_action(cx.listener(|this, _: &ToggleFlag, _, cx| this.toggle_flag_targets(cx)))
            .on_action(
                cx.listener(|this, _: &Archive, _, cx| this.move_targets(MoveTarget::Archive, cx)),
            )
            .on_action(cx.listener(|this, _: &NextMessage, _, cx| this.step_page(1, cx)))
            .on_action(cx.listener(|this, _: &PrevMessage, _, cx| this.step_page(-1, cx)))
            .on_action(cx.listener(|this, _: &SyncNow, _, cx| this.start_sync(Duration::ZERO, cx)))
            .on_action(cx.listener(|this, _: &FindInMail, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &CopyMailText, window, cx| {
                // text selected in a text view (event panel, subject, the AI answer) goes
                // first, Ctrl+C only knew the drawn mail and copied nothing of those
                let picked = gpui_kit::base::TextSelection::selected_text(window, cx);
                if !picked.trim().is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(picked));
                    this.notice = Some("Copied".into());
                    cx.notify();
                    return;
                }
                this.copy_mail_text(cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectAllMailText, _, cx| this.select_all_mail_text(cx)),
            )
            .on_action(cx.listener(|this, _: &PrintMail, _, cx| {
                this.print_shortcut(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Module1, w, cx| this.go_module_nr(0, w, cx)))
            .on_action(cx.listener(|this, _: &Module2, w, cx| this.go_module_nr(1, w, cx)))
            .on_action(cx.listener(|this, _: &Module3, w, cx| this.go_module_nr(2, w, cx)))
            .on_action(cx.listener(|this, _: &Module4, w, cx| this.go_module_nr(3, w, cx)))
            .on_action(cx.listener(|this, _: &Module5, w, cx| this.go_module_nr(4, w, cx)))
            .on_action(cx.listener(|this, _: &Module6, w, cx| this.go_module_nr(5, w, cx)))
            .on_action(cx.listener(|this, _: &Module7, w, cx| this.go_module_nr(6, w, cx)))
            // f1: the help with the list of keys
            .on_action(cx.listener(|this, _: &ShowShortcuts, w, cx| {
                this.open_section(crate::settings::Section::Help, w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.jump_to_search(window, cx)))
            .on_action(cx.listener(|this, _: &QuickJump, window, cx| this.open_jump(window, cx)))
            // account groups, no keys out of the box: a user can give them one
            .on_action(cx.listener(|this, _: &GroupAll, _, cx| this.choose_group(None, cx)))
            .on_action(cx.listener(|this, _: &GroupNext, _, cx| this.step_group(true, cx)))
            .on_action(cx.listener(|this, _: &GroupPrev, _, cx| this.step_group(false, cx)))
            .on_action(cx.listener(|this, _: &Group1, _, cx| this.choose_group_nr(0, cx)))
            .on_action(cx.listener(|this, _: &Group2, _, cx| this.choose_group_nr(1, cx)))
            .on_action(cx.listener(|this, _: &Group3, _, cx| this.choose_group_nr(2, cx)))
            .on_action(cx.listener(|this, _: &Group4, _, cx| this.choose_group_nr(3, cx)))
            .on_action(cx.listener(|this, _: &Group5, _, cx| this.choose_group_nr(4, cx)))
            // the mail tabs: only with the strip there and no text field in the focus,
            // else the key goes further
            .on_action(cx.listener(|this, _: &CloseMailTab, window, cx| {
                if !this.mail_tab_keys_free(window, cx) {
                    cx.propagate();
                    return;
                }
                this.close_mail_tab(this.mail_tabs.active_index(), cx);
            }))
            .on_action(cx.listener(|this, _: &NextMailTab, window, cx| {
                if !this.mail_tab_keys_free(window, cx) {
                    cx.propagate();
                    return;
                }
                this.step_mail_tab(true, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevMailTab, window, cx| {
                if !this.mail_tab_keys_free(window, cx) {
                    cx.propagate();
                    return;
                }
                this.step_mail_tab(false, cx);
            }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.escape_pressed(cx);
                }
                // the page keys scroll the open mail or the calendar, but never when a
                // text field has the focus (its Home and End would be gone)
                let m = &ev.keystroke.modifiers;
                let free = window.focused(cx).is_none() || this.focus.is_focused(window);
                if !free || m.control || m.alt || m.shift || m.platform {
                    return;
                }
                let key = ev.keystroke.key.as_str();
                let done = match this.view {
                    crate::state::View::Mail if !this.keys_on_list && this.body.is_some() => {
                        this.reader_key(key, cx)
                    }
                    // a mail is open: PgUp/PgDn scroll that mail, also after a click in
                    // the list. Home and End stay on the list (first, last mail)
                    crate::state::View::Mail
                        if this.body.is_some() && matches!(key, "pageup" | "pagedown") =>
                    {
                        this.reader_key(key, cx)
                    }
                    // the list has the focus: a page of mails further, like outlook
                    crate::state::View::Mail if this.keys_on_list => this.list_page_key(key, cx),
                    crate::state::View::Calendar => {
                        let s = this.cal.scroll.clone();
                        super::find::page_scroll(&s, key, cx)
                    }
                    _ => false,
                };
                if done {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .child(self.top_bar(&p, window, cx))
            // which account the sign-in window is for
            .children(self.sign_in_banner(&p, cx))
            .child(body)
            .child(self.status_bar(&p, cx))
            .children(self.settings_overlay(&p, window.viewport_size(), cx))
            .children(self.template_preview_layer(&p, cx))
            .children(self.meeting_overlay(&p, cx))
            .children(self.outbox_panel_layer(&p, cx))
            .children(self.local_drafts_panel_layer(&p, cx))
            // the bell popup over all of it, a click outside closes it
            .children(self.bell_panel_view(&p, cx))
            // while an operator is typed its hints, else people and meetings
            .children(
                self.search_help_panel(&p, cx)
                    .or_else(|| self.search_hint_panel(&p, window, cx))
                    .or_else(|| self.global_panel(&p, window, cx)),
            )
            .children(self.toast_layer(&p, cx))
            .children(self.invite_popup_layer(&p, cx))
            .children(self.onboarding_layer(&p, cx))
            .children(self.search_folder_dialog_layer(&p, cx))
            .children(self.pst_dialog_layer(&p, cx))
            .children(self.jump_layer(&p, window, cx))
            .children(self.mbox_card_layer(&p, cx))
            .children(self.mail_import_layer(&p, cx))
            .children(self.dialog_layer(&p, cx))
            .children(self.viewer_layer(cx))
            .children(self.doc_viewer_layer(cx))
    }
}

/// Notices are info ("Sent") or problems ("... failed: ..."), only problems go red.
pub(crate) fn is_problem(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    [
        "failed",
        "crashed",
        "could not",
        "cannot",
        "not saved",
        "blocked",
        "sign in first",
        "stopped",
        "refused",
        "denied",
        "did not",
        "were not",
        "not moved",
        "not loaded",
        "not made",
        "not added",
        "not changed",
        "not deleted",
        "not completed",
        "not removed",
        "without its photo",
        "can not",
        "too big",
        "no usable",
    ]
    .iter()
    .any(|w| l.contains(w))
        // "Demo mode: folders are not changed" is how it is meant
        && !l.starts_with("demo mode")
}

/// height of the top bar, panels that open from it start right under it
pub(crate) const TOP_BAR_H: f32 = 46.;


/// The app logo, the png is in the binary.
pub(crate) fn logo() -> Arc<gpui::Image> {
    static LOGO: std::sync::LazyLock<Arc<gpui::Image>> = std::sync::LazyLock::new(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../../../assets/icons/kopermail-64.png").to_vec(),
        ))
    });
    LOGO.clone()
}

impl Shell {
    /// The bell with a dot for what is new; a click opens the notifications panel.
    fn bell_button(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let unseen = self.bell.unseen;
        let accent = p.accent;
        div()
            .relative()
            .child(
                Button::new("bell")
                    .icon(gpui_kit::assets::IconName::Bell)
                    .small()
                    .ghost()
                    .tooltip("Notifications: new mail and meeting reminders")
                    // left of the bell, under it covered the next meeting banner
                    .tooltip_placement(gpui_kit::component::Placement::Left)
                    // a popup under the bell, a second click (outside it) closes it
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_bell_panel(cx))),
            )
            .when(unseen > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(8.))
                        .rounded_full()
                        .bg(accent),
                )
            })
    }
}

/// What the menu needs to draw the avatar again, the menu builds lazily.
#[derive(Clone)]
struct BigAvatar {
    name: String,
    photo: Option<Arc<super::avatar::Pic>>,
    scale: f32,
}

/// Like the account card of outlook web: photo, name, address, account page, sign out
/// and another account.
fn account_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    name: &str,
    addr: &str,
    others: &[(String, String)],
    big: BigAvatar,
    page: Option<&'static str>,
    this: gpui::WeakEntity<Shell>,
) -> gpui_kit::component::menu::PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    let (n, a) = (name.to_owned(), addr.to_owned());
    let header = PopupMenuItem::element(move |_, _| {
        let pic = super::avatar::avatar(&big.name, big.photo.clone(), 64., big.scale);
        h_flex().gap_3().py_2().items_center().child(pic).child(
            v_flex()
                .max_w(crate::theme::spx(220.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .truncate()
                        .child(n.clone()),
                )
                .child(div().text_xs().truncate().child(a.clone())),
        )
    });
    let sign_out = this.clone();
    let manage = this.clone();
    let add = this.clone();
    let mut menu = crate::ui::long_menu(menu).min_w(crate::theme::spx(300.)).item(header).separator();
    if !others.is_empty() {
        menu = menu.label("Other accounts");
        // only the name, no unread count: those big numbers said nothing usefull
        for (id, label) in others {
            let (t, id) = (this.clone(), id.clone());
            menu = menu.item(
                PopupMenuItem::new(label.clone())
                    .icon(gpui_kit::assets::IconName::User)
                    .on_click(move |_, _, cx| {
                        let _ = t.update(cx, |s, cx| {
                            s.switch_account(&id, cx);
                            // the calendar has no account box of his own anymore: load the new one here
                            if s.view == crate::state::View::Calendar {
                                s.open_calendar(cx);
                            }
                            cx.notify();
                        });
                    }),
            );
        }
        menu = menu.separator();
    }
    menu.when_some(page, |m, url| {
        m.item(
            PopupMenuItem::new("View account")
                .icon(gpui_kit::assets::IconName::ExternalLink)
                .on_click(move |_, _, cx| cx.open_url(url)),
        )
    })
    .item(
        PopupMenuItem::new("Add account")
            .icon(gpui_kit::assets::IconName::Plus)
            .on_click(move |_, _, cx| {
                let _ = add.update(cx, |s, cx| s.add_account_asking(cx));
            }),
    )
    .item(
        PopupMenuItem::new("Manage accounts")
            .icon(gpui_kit::assets::IconName::Settings)
            .on_click(move |_, window, cx| {
                let _ = manage.update(cx, |s, cx| {
                    s.open_section(crate::settings::Section::Account, window, cx);
                    cx.notify();
                });
            }),
    )
    .separator()
    .item(
        PopupMenuItem::new("Sign out")
            .icon(gpui_kit::assets::IconName::LogOut)
            .on_click(move |_, _, cx| {
                let _ = sign_out.update(cx, |s, cx| {
                    s.sign_out();
                    cx.notify();
                });
            }),
    )
}

/// the account page of a work account (microsoft 365)
const WORK_ACCOUNT_URL: &str = "https://myaccount.microsoft.com/";
/// the account page of a personal microsoft account (outlook.com, live, hotmail)
const PERSONAL_ACCOUNT_URL: &str = "https://account.microsoft.com/";

/// The web page "View account" opens. None for imap: there is no such page.
pub(crate) fn account_page(kind: &settings::AccountKind) -> Option<&'static str> {
    match kind {
        settings::AccountKind::Microsoft => Some(WORK_ACCOUNT_URL),
        // a shared mailbox has no sign-in, its page is the one of the work account
        settings::AccountKind::Shared { .. } => Some(WORK_ACCOUNT_URL),
        settings::AccountKind::Personal => Some(PERSONAL_ACCOUNT_URL),
        settings::AccountKind::Imap { .. } | settings::AccountKind::Pop { .. } => None,
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::once("render start");
        // a search line of the AI waits for the window to go in the box
        self.apply_search_ai(window, cx);
        if self.lock.locked {
            return self.lock_screen(window, cx);
        }
        // the Outbox or Local drafts open: their list follows the lists here, they
        // change in many places (a send, a save) without a reload of the folder
        if self.in_local_box() && self.search_results.is_none() {
            let rows = self.local_box_rows();
            // not the time: an Outbox row has none of its own, it takes now
            let same = rows.len() == self.messages.len()
                && rows.iter().zip(&self.messages).all(|(a, b)| {
                    a.id == b.id && a.subject == b.subject && a.preview == b.preview && a.to == b.to
                });
            if !same {
                self.messages = rows;
            }
        }
        // every mouse move and key press counts as being there (auto lock)
        gpui::div()
            .size_full()
            .on_mouse_move(cx.listener(|this, _: &gpui::MouseMoveEvent, _, _| this.touch()))
            .on_key_down(cx.listener(|this, _: &gpui::KeyDownEvent, _, _| this.touch()))
            // timed from the key or click to the frame that shows it
            .capture_any_mouse_down(|_, _, _| crate::perf::mark("click"))
            .child({
                let main = self.render_main(window, cx);
                crate::perf::once("render built");
                main
            })
            .child(self.pane_drag_layer(cx))
            .child(crate::perf::probe())
            .into_any_element()
    }
}

/// the smallest and biggest size of a split pane, from the settings
fn pane_range(pane: Pane) -> std::ops::Range<gpui::Pixels> {
    let (_, lo, hi) = pane.range();
    px(lo)..px(hi)
}

impl Shell {
    /// what a split does when a drag ends: its first panel size goes to the settings
    fn on_split(
        &self,
        pane: Pane,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::Entity<gpui_kit::component::resizable::ResizableState>, &mut Window, &mut gpui::App)
    + 'static {
        let this = cx.entity().downgrade();
        move |state, _, cx| {
            let sizes = state.read(cx).sizes().clone();
            let _ = this.update(cx, |s, cx| s.split_resized(pane, &sizes, cx));
        }
    }
}

/// below this window width the folder pane steps aside for list and reader
const FOLDERS_HIDE_BELOW: f32 = 960.;

fn narrow_window() -> bool {
    let w = crate::ribbon::width();
    // zero before the first frame measured anything
    w > 0. && w < FOLDERS_HIDE_BELOW
}

#[cfg(test)]
mod account_page_tests {
    use super::*;

    #[test]
    fn view_account_goes_to_the_right_page() {
        use settings::AccountKind as K;
        assert_eq!(account_page(&K::Microsoft), Some("https://myaccount.microsoft.com/"));
        assert_eq!(account_page(&K::Personal), Some("https://account.microsoft.com/"));
        let imap = K::Imap {
            imap_host: "imap.example".into(),
            imap_port: 993,
            smtp_host: "smtp.example".into(),
            smtp_port: 465,
            username: "me".into(),
            auth: Default::default(),
        };
        assert_eq!(account_page(&imap), None);
    }
}
