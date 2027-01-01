// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use lang::tr;
use gpui::{ClipboardItem, Context, Div, ParentElement, SharedString, Styled, div, prelude::*};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    pub(super) fn page_mcp(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mcp;
        let mut page = div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Local server (MCP)"), p))
            .child(div().text_color(p.muted).pb_4().child(tr!("A local server for coding agents. Only on 127.0.0.1, only with a token, only the folders you allow. Agents can propose replies but never send.")))
            .child(self.toggle("mcp-on", tr!("Enable MCP server"), None, m.enabled, |s| s.mcp.enabled = !s.mcp.enabled, p, cx))
            // dimmed while the server is off: then it does nothing, it only keeps the choise
            .child(
                div()
                    .when(!m.enabled, |d| d.opacity(0.5))
                    .child(self.toggle("mcp-drafts", tr!("Allow reply proposals"), Some(tr!("They show up above the message, you discard or use them")), m.allow_draft_proposals, |s| s.mcp.allow_draft_proposals = !s.mcp.allow_draft_proposals, p, cx)),
            );
        let address = match &self.mcp {
            Some(h) => h.url(),
            None if m.enabled => tr!("starting (or the port is in use)").into(),
            None => tr!("Off").into(),
        };
        let addr_color = if self.mcp.is_some() { p.text } else { p.muted };
        page = page
            .child(ui::row(
                tr!("Server address"),
                Some(tr!("Agents connect here, with a token")),
                div().text_color(addr_color).child(address),
                p,
            ))
            .child(ui::row(
                tr!("Port"),
                Some(tr!("When another program uses it, pick another; agent configs need the new address then")),
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(p.text).child(m.port.to_string()))
                    .child(ui::button("mcp-port", tr!("Change"), false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.ask_text(
                                tr!("MCP port"),
                                tr!("A number from 1024 to 65535, on 127.0.0.1 only."),
                                "8765",
                                tr!("Use this port"),
                                |s, text, cx| s.set_mcp_port(text.trim().parse().ok(), cx),
                                window,
                                cx,
                            );
                        },
                    )))
                    .child(ui::button("mcp-free-port", tr!("Free port"), false).on_click(
                        cx.listener(|this, _, _, cx| {
                            // the system gives a port nobody uses right now
                            let free = std::net::TcpListener::bind(("127.0.0.1", 0))
                                .and_then(|l| l.local_addr())
                                .map(|a| a.port())
                                .ok();
                            this.set_mcp_port(free, cx);
                        }),
                    )),
                p,
            ));
        page =
            page.child(ui::section_title_with(
                tr!("Access tokens"),
                tr!("One per agent, with a name, so you can take one away without the others"),
                p,
            ));
        let url = self.mcp.as_ref().map(|h| h.url());
        for (i, t) in self.mcp_tokens.iter().enumerate() {
            let made = if t.created > 0 {
                chrono::DateTime::from_timestamp(t.created, 0)
                    .map(|d| {
                        tr!(
                                "made {date}",
                                date = d.with_timezone(&chrono::Local).format_localized(lang::date("%-d %b %Y"), lang::locale())
                        )
                    })
                    .unwrap_or_default()
            } else {
                tr!("from before").into()
            };
            let config = url.as_ref().map(|u| {
                format!(
                    r#"{{"type":"http","url":"{u}","headers":{{"Authorization":"Bearer {}"}}}}"#,
                    t.token.as_str()
                )
            });
            let (name, created) = (t.name.clone(), t.created);
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_color(p.text).child(t.name.clone()))
                            .child(div().text_xs().text_color(p.muted).child(made)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .children(config.map(|c| {
                                ui::button(("mcp-copy", i), tr!("Copy config"), false).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(c.clone()));
                                        this.notice =
                                            Some(tr!("Config copied, it has the token in it").into());
                                        cx.notify();
                                    }),
                                )
                            }))
                            .child(ui::danger_button(("mcp-del", i), tr!("Delete")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let name = name.clone();
                                    this.ask(
                                        tr!("Delete the token \"{name}\"?", name = name),
                                        tr!("The agent that uses it gets no access anymore."),
                                        tr!("Delete"),
                                        true,
                                        move |s, cx| s.delete_mcp_token(&name, created, cx),
                                        cx,
                                    );
                                    cx.notify();
                                }),
                            )),
                    ),
            );
        }
        // flex: else the button stretches over the whole width of the page
        page = page.child(div().pt_2().flex().child(
            ui::button("mcp-new-token", tr!("New token"), true).on_click(cx.listener(
                |this, _, window, cx| {
                    this.ask_text(
                        tr!("New MCP token"),
                        tr!("A name, so you know later which agent has it (editor, laptop...)."),
                        tr!("Name of the agent"),
                        tr!("Make token"),
                        |s, name, cx| {
                            if s.add_mcp_token(name).is_some() {
                                s.notice = Some(tr!("Token made: copy its config below").into());
                            }
                            cx.notify();
                        },
                        window,
                        cx,
                    );
                },
            )),
        ));
        page = page
            .child(ui::section_title_with(
                tr!("Folders agents may read"),
                tr!("Per account. An account without allowed folders stays out of sight"),
                p,
            ));
        for (acct, label, folders) in self.mcp_account_folders() {
            page = page.child(self.mcp_folder_list(&acct, &label, &folders, p, cx));
        }
        page
    }

    /// Every account with its folders: the open one and the others.
    fn mcp_account_folders(&self) -> Vec<(String, String, Vec<outlook_core::Folder>)> {
        let mine = self
            .account
            .as_ref()
            .map(|a| a.1.clone())
            .unwrap_or_else(|| self.mailbox_title());
        let mut out = vec![(self.active_id.clone(), mine, self.folders.clone())];
        out.extend(
            self.others
                .iter()
                .map(|o| (o.id.clone(), o.label(), o.folders.clone())),
        );
        out
    }

    /// The folders of one account to allow one by one, in pages of 15.
    fn mcp_folder_list(
        &self,
        acct: &str,
        label: &str,
        folders: &[outlook_core::Folder],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        const PER_PAGE: usize = 15;
        let allowed = self.settings.mcp.folders_of(acct).to_vec();
        let pages = folders.len().div_ceil(PER_PAGE).max(1);
        let page_no = self
            .mcp_folder_page
            .get(acct)
            .copied()
            .unwrap_or(0)
            .min(pages - 1);
        let key = SharedString::from(format!("mcp-{acct}"));
        let mut col = div().flex().flex_col().pb_4().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .py_2()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(label.to_owned()),
                )
                .child(ui::caption(
                    if pages > 1 {
                        tr!("{n} allowed, page {page} of {pages}", n = allowed.len(), page = page_no + 1, pages = pages)
                    } else {
                        tr!("{n} allowed", n = allowed.len())
                    },
                    p,
                )),
        );
        if folders.is_empty() {
            return col.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("No folders cached yet. They appear after the first sync.")),
            );
        }
        for (i, f) in folders
            .iter()
            .enumerate()
            .skip(page_no * PER_PAGE)
            .take(PER_PAGE)
        {
            let (a, id) = (acct.to_owned(), f.id.clone());
            col = col.child(
                ui::toggle_row(
                    (SharedString::from(format!("{key}-f")), i),
                    &crate::views::path_in(folders, &f.id),
                    None,
                    allowed.contains(&f.id),
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (a, id) = (a.clone(), id.clone());
                    this.update_settings(move |s| s.mcp.toggle_folder(&a, &id), cx)
                })),
            );
        }
        if pages > 1 {
            let (a1, a2) = (acct.to_owned(), acct.to_owned());
            col = col.child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .py_2()
                    .child(
                        ui::button(
                            (SharedString::from(format!("{key}-prev")), 0usize),
                            tr!("Previous"),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mcp_folder_page
                                .insert(a1.clone(), page_no.saturating_sub(1));
                            cx.notify();
                        })),
                    )
                    .child(
                        ui::button(
                            (SharedString::from(format!("{key}-next")), 1usize),
                            tr!("Next"),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mcp_folder_page
                                .insert(a2.clone(), (page_no + 1).min(pages - 1));
                            cx.notify();
                        })),
                    ),
            );
        }
        col
    }

    pub(super) fn page_account(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::button::ButtonVariants as _;
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Accounts"), p))
            .child(self.accounts_list(p, cx))
            .child(self.groups_section(p, cx))
            // with one account there is nothing to combine, the rows only confused
            .when(self.has_accounts_to_combine(), |d| {
                d.child(self.toggle(
                    "combined-inbox",
                    tr!("Combined inbox"),
                    Some(tr!("All inboxes in the folder pane, the mail of every account in one list")),
                    self.settings.general.combined_inbox,
                    |s| s.general.combined_inbox = !s.general.combined_inbox,
                    p,
                    cx,
                ))
                // the setting itself lives on the calendar page, here only the way to it
                .child(ui::row(
                    tr!("Combined calendar"),
                    Some(tr!("The meetings of all accounts in one calendar")),
                    gpui_kit::component::button::Button::new("goto-calendar-settings")
                        .label(tr!("Calendar settings"))
                        .link()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_section(super::Section::Calendar, window, cx);
                            cx.notify();
                        })),
                    p,
                ))
            })
            // what goes per account sits together below one picker, the page was
            // a long mix of all-accounts and one-account rows before
            .when(!self.no_account(), |d| {
                d.child(ui::section_title(tr!("Settings per account"), p))
                    .child(self.account_picker_row(super::Section::Account, false, p, cx))
                    .child(self.send_from_section(p, cx))
                    .child(self.auto_copies_section(p, cx))
                    .child(self.hidden_folders_section(p, cx))
            })
            .child(self.google_section_view(p, cx))
            // the profile is the one of the first account, say so in stead of "This
            // account" wich was not clear with more accounts open
            // without the first (microsoft) account there is no profile to show
            .when(!self.primary_unused(), |d| {
                d.child(ui::section_title(
                    tr!("Browser of {account}", account = self.account_name(crate::accounts::PRIMARY)),
                    p,
                ))
                .child(ui::row(
                    tr!("Browser profile"),
                    Some(tr!("Cookies of the sign-in live here, tokens are only kept in memory")),
                    // a long path squeezed the label to a word per line, now cut in the middle
                    ui::path_text("profile-path", &self.profile_path_shown(), 44, p),
                    p,
                ))
            })
        // the Sign out row that stood here is gone: the account list above has the
        // same button for every account
    }

    /// The path of the browser profile, in the demo a made up one: screenshots of the
    /// demo showed the real home folder.
    fn profile_path_shown(&self) -> String {
        if self.demo {
            "~/.local/share/kopermail/profile".to_owned()
        } else {
            self.paths.profile.display().to_string()
        }
    }

    /// What the web client calls. Ids are redacted, used to build the mail client.
    pub(super) fn endpoint_list(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        use gpui_kit::assets::IconName;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::{Disableable as _, Sizable as _};
        const PER_PAGE: usize = 20;
        let mut list = div().flex().flex_col().text_xs();
        let total = self.endpoints.len();
        if total == 0 {
            return list.child(
                div()
                    .text_color(p.muted)
                    .child(tr!("Sign in to see which server endpoints are used.")),
            );
        }
        let pages = total.div_ceil(PER_PAGE);
        // the list can shrink after a switch of account: stay on a page that exists
        let page = self.endpoint_page.min(pages - 1);
        let from = page * PER_PAGE;
        for ep in self.endpoints.iter().skip(from).take(PER_PAGE) {
            list = list.child(div().text_color(p.muted).child(SharedString::from(format!(
                "{} {}{}",
                ep.method, ep.host, ep.path
            ))));
        }
        let pager = div()
            .flex()
            .items_center()
            .gap_2()
            .pt_2()
            .child(
                Button::new("ep-prev")
                    .icon(IconName::ChevronLeft)
                    .xsmall()
                    .ghost()
                    .disabled(page == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.endpoint_page = page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(div().text_color(p.muted).child(tr!("{first}-{last} of {total}", first = from + 1, last = (from + PER_PAGE).min(total), total = total)))
            .child(
                Button::new("ep-next")
                    .icon(IconName::ChevronRight)
                    .xsmall()
                    .ghost()
                    .disabled(page + 1 >= pages)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.endpoint_page = (page + 1).min(pages - 1);
                        cx.notify();
                    })),
            );
        list.child(pager)
    }

    pub(super) fn page_help(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Help"), p))
            .child(self.shortcuts_overview(p, cx))
            .child(ui::row(tr!("Sign-in does not start"), Some(tr!("Check Settings > General for a browser. Turn Hidden browser off to see what happens.")), div(), p))
            .child(ui::row(tr!("Company blocks the session"), Some(tr!("Some tenants use Conditional Access that blocks a session outside a managed browser. Nothing to do here, ask your admin.")), div(), p))
    }

    pub(super) fn page_about(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("About"), p))
            .child(
                gpui_kit::component::h_flex()
                    .gap_4()
                    .items_center()
                    .pb_6()
                    .child(gpui::img(crate::views::logo()).size(gpui::px(64.)))
                    .child(
                        gpui_kit::component::v_flex()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(::settings::DISPLAY_NAME),
                            )
                            .child(
                                div()
                                    .text_color(p.muted)
                                    .child(tr!("Version {version}", version = env!("CARGO_PKG_VERSION"))),
                            ),
                    ),
            )
            .child(ui::row(
                ::settings::DISPLAY_NAME,
                Some(tr!("A native mail client for Microsoft 365, personal Microsoft accounts (outlook.com, hotmail.com, live.com), Gmail and other IMAP or POP3 mail")),
                div().text_color(p.muted).child(env!("CARGO_PKG_VERSION")),
                p,
            ))
            // from Cargo.toml, so the page can not say another license than the code has
            .child(ui::row(
                tr!("License"),
                Some(tr!("Free software, see the LICENSE file")),
                div().text_color(p.muted).child(license_name(env!("CARGO_PKG_LICENSE"))),
                p,
            ))
            .child(ui::row(
                tr!("Source code"),
                None,
                div()
                    .id("about-repo")
                    .text_color(p.accent)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://"))
                    .on_click(|_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY"))),
                p,
            ))
            .child(self.update_row(p, cx))
            .child(self.toggle(
                "check-updates",
                tr!("Check for updates automatically"),
                Some(tr!("Once a day Kopermail asks GitHub for the newest release. No account data or id goes along, GitHub only sees your IP address and the Kopermail version. Installed with the Windows installer, the new version downloads and goes in when you close Kopermail; else you get a link. A new version also shows as a desktop notification, when those are on")),
                self.settings.general.check_updates,
                |s| s.general.check_updates = !s.general.check_updates,
                p,
                cx,
            ))
    }

    /// The outcome of the last check, a Check now button, and the page of a newer release.
    fn update_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        use crate::update_check::Status;
        let ready = matches!(self.update.status, Status::Ready { .. });
        let (text, link) = match &self.update.status {
            Status::NotChecked => (tr!("Not checked yet").to_owned(), None),
            Status::Checking => (tr!("Checking...").to_owned(), None),
            Status::Downloading { version } => (tr!("Downloading Kopermail {version}...", version = version), None),
            Status::Ready { version } => (
                tr!("Kopermail {version} is downloaded, it goes in when you close Kopermail", version = version),
                None,
            ),
            Status::UpToDate => (tr!("You have the newest version").to_owned(), None),
            Status::Newer { version, url } => {
                (tr!("Kopermail {version} is out", version = version), Some(url.clone()))
            }
            Status::Failed(e) => (tr!("Could not check: {e}", e = e), None),
        };
        let newer = link.is_some() || ready;
        let right = gpui_kit::component::h_flex()
            .gap_3()
            .items_center()
            .child(
                div()
                    .text_color(if newer { p.accent } else { p.muted })
                    .child(text),
            )
            .when(ready, |d| {
                d.child(
                    ui::button(("update-restart", 0usize), tr!("Restart now"), true)
                        .on_click(cx.listener(|this, _, _, cx| this.restart_into_update(cx))),
                )
            })
            .when_some(link, |d, url| {
                d.child(
                    ui::button(("update-get", 0usize), tr!("Download"), true)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .child(
                ui::button(("update-check", 0usize), tr!("Check now"), false)
                    .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(true, cx))),
            );
        ui::row(tr!("Updates"), None, right, p)
    }
}

/// The license id of Cargo.toml as people know it, the id itself when it is another one.
fn license_name(id: &str) -> &str {
    match id {
        "GPL-3.0-only" => "GNU GPL v3.0",
        "GPL-3.0-or-later" => "GNU GPL v3.0 or later",
        other => other,
    }
}

#[cfg(test)]
mod license_tests {
    #[test]
    fn the_license_of_cargo_toml_is_shown() {
        assert_eq!(env!("CARGO_PKG_LICENSE"), "GPL-3.0-only");
        assert_eq!(
            super::license_name(env!("CARGO_PKG_LICENSE")),
            "GNU GPL v3.0"
        );
        assert!(env!("CARGO_PKG_REPOSITORY").starts_with("https://github.com/"));
    }
}
