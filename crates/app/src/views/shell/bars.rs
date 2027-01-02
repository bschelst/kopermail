// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The top bar and the status bar.

use lang::tr;
use super::*;

/// Notices are info ("Sent") or problems ("... failed: ..."), only problems go red.
/// The words are the english ones, so in an other language the english text is looked up.
pub(crate) fn is_problem(n: &str) -> bool {
    sounds_wrong(n) || lang::source(n).is_some_and(|k| sounds_wrong(&without_names(k)))
}

/// "{refused} not sent" has a name in it that sounds wrong, only the words around it count
fn without_names(key: &str) -> String {
    key.split('{').enumerate().map(|(i, s)| if i == 0 { s } else { s.split_once('}').map_or(s, |(_, t)| t) }).collect()
}

fn sounds_wrong(n: &str) -> bool {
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

/// The app logo, the png is in the binary.
pub(crate) fn logo() -> Arc<gpui::Image> {
    static LOGO: std::sync::LazyLock<Arc<gpui::Image>> = std::sync::LazyLock::new(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../../../../assets/icons/kopermail-64.png").to_vec(),
        ))
    });
    LOGO.clone()
}

impl Shell {
    pub(super) fn status_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (label, color) = match &self.session {
            _ if self.demo => (tr!("Demo mode, made-up data").to_string(), p.muted),
            SessionState::Idle if self.no_account() => (tr!("No account yet").to_string(), p.muted),
            SessionState::Idle => (
                tr!("Not signed in, showing the local cache").to_string(),
                p.muted,
            ),
            SessionState::Starting => (tr!("Starting session").to_string(), p.muted),
            SessionState::OpeningSignIn => (tr!("Opening the sign-in window").to_string(), p.accent),
            SessionState::NeedsSignIn => match self.gateway_name(&self.active_id) {
                Some(gw) => (super::super::status_accounts::waiting_on_gateway(&gw), p.accent),
                None => (tr!("Waiting for sign-in in the browser").to_string(), p.accent),
            },
            SessionState::Ready { .. } => (
                match &self.account {
                    Some((name, addr)) if !addr.is_empty() => {
                        tr!("Signed in as {name} <{addr}>", name = name, addr = addr)
                    }
                    _ => tr!("Signed in").to_string(),
                },
                p.text,
            ),
            // the raw reason in the tooltip and the log (record_status), not in the bar
            SessionState::Failed(_) => (
                tr!("The connection stopped, point here to see why").to_string(),
                p.danger,
            ),
        };
        let why = match &self.session {
            SessionState::Failed(e) if !self.demo => {
                Some(gpui::SharedString::from(super::super::status_accounts::full_error(e)))
            }
            _ => None,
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
            // a long message next to it gets shorter, not this one
            Some(all) => bar.child(div().flex_1().min_w(crate::theme::spx(180.)).child(all)),
            None => {
                let text = div()
                    .id("session-label")
                    .flex_1()
                    .truncate()
                    .text_color(color)
                    .child(label);
                match why {
                    Some(why) => bar.child(text.tooltip(move |window, cx| {
                        super::super::status_accounts::long_tooltip(why.clone(), window, cx)
                    })),
                    None => bar.child(text),
                }
            }
        };
        // the real target of a protected link, its host in full colour
        bar = bar.children(self.hover_link.as_deref().map(|u| super::super::link_unwrap::status_link(u, p)));
        // mails that wait for their account: they are saved, not lost
        if !self.outbox.is_empty() {
            let n = self.outbox.len();
            let refused = self.outbox_refused();
            let raised = p.raised;
            let label = if refused > 0 {
                tr!("Local outbox ({n}), {refused} not sent", n = n, refused = refused)
            } else {
                tr!("Local outbox ({n})", n = n)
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
                            tr!("Mail that waits in the Local outbox. Click to see it, open it again, send it now or delete it"),
                        )
                        .build(window, cx)
                    }),
            );
        }
        // a mail merge on its way, with the way to stop it
        let left = self.merge_left();
        if left > 0 || self.merge_busy() {
            let state = match left {
                0 => tr!("the last one goes now").to_owned(),
                _ if self.merge_paused() => tr!("{n} to go, it waits for the server", n = left),
                _ => tr!("{n} to go", n = left),
            };
            bar = bar
                .child(div().flex_none().text_color(p.text).child(tr!("Mail merge: {state}", state = state)))
                .child(
                    Button::new("stop-merge")
                        .label(tr!("Stop"))
                        .xsmall()
                        .primary()
                        .tooltip(tr!("The mails that did not go yet are not sent"))
                        .on_click(cx.listener(|this, _, _, cx| this.stop_merge(cx))),
                );
        }
        // changes made offline that wait for the server
        bar = bar.children(self.pending_status(p, cx));
        if let Some(ps) = &self.pending_send {
            bar = bar
                .child(div().text_color(p.text).child(tr!(
                    "Sending {subject} in {seconds}s",
                    subject = ps.subject,
                    seconds = ps.seconds_left()
                )))
                .child(
                    Button::new("undo-send")
                        .label(tr!("Undo"))
                        .xsmall()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.undo_send(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("send-now")
                        .label(tr!("Send now"))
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
                    .tooltip(tr!("Local server for other apps: on")),
            );
        }
        // the AI of the open mail, also with its panel closed
        bar = bar.children(self.ai_status_button(p, cx));
        if matches!(self.session, SessionState::Ready { .. }) && self.sync != SyncStatus::Running {
            bar = bar.child(
                Button::new("sync-now")
                    .label(tr!("Sync"))
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.start_sync(Duration::ZERO, cx))),
            );
        }
        // no button on the empty first account: there is nothing to sign in to, the
        // welcome popup asks wich account to add
        // after a first sign-in that failed or was closed there is something to try again
        let retry = !self.removing_first && matches!(self.session, SessionState::Failed(_));
        if !self.demo && (retry || !self.hidden_account(&self.active_id)) {
            // an imap or pop account connects to its server, it has no sign-in page
            let offline = if self.kind_of(&self.active_id).is_mail_server() {
                tr!("Connect")
            } else {
                tr!("Sign in")
            };
            let action = if running { tr!("Go offline") } else { offline };
            bar = bar.child(
                Button::new("session-toggle")
                    .label(action)
                    .xsmall()
                    .when(!running, |b| b.primary())
                    .when(running, |b| {
                        b.ghost()
                            .tooltip(tr!("Stop talking to the server, the cached mail stays"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if running {
                            // ends the session, so ask first
                            this.ask(
                                tr!("Go offline?"),
                                tr!("Syncing and sending stop until you sign in again. \
                                 Your cached mail stays readable."),
                                tr!("Go offline"),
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
            .tooltip(tr!("Other apps, they open in the browser"))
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

    pub(super) fn top_bar(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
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
            let avatar = super::super::avatar::avatar(face, self.account_photo.clone(), 28., self.scale);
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
                .tooltip(tr!("Account"))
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
                    .tooltip(tr!("Settings"))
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
            let on_close: crate::chrome::OnClose = std::rc::Rc::new(move |window, cx| {
                crate::close_main_window(close_to_tray, window, cx)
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
                    .tooltip(tr!("Notifications: new mail and meeting reminders"))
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
