// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The account lines of Settings > Account: who, its state, edit, sign in or out,
//! remove, up and down, and the add buttons under them.

use lang::tr;
use gpui::{Context, Div, ParentElement, Styled, div, prelude::*, px};

use crate::state::Shell;
use crate::theme::Palette;

/// the columns of an account line, so the buttons stand under each other
const SIGN_W: f32 = 112.;
const REMOVE_W: f32 = 112.;
const ARROW_W: f32 = 28.;
const EDIT_W: f32 = 96.;

impl Shell {
    /// "Add shared mailbox": with more microsoft 365 accounts a list "Through ..." to
    /// pick the account whose session opens it (an other tenant does not know it).
    fn add_shared_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use gpui_kit::component::Sizable as _;
        use gpui_kit::component::button::Button;
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let owners: Vec<(String, String)> = self
            .m365_accounts()
            .into_iter()
            .map(|(id, _)| {
                let name = self.account_name(&id);
                (id, name)
            })
            .collect();
        let button = Button::new("acct-add-shared")
            .icon(gpui_kit::assets::IconName::Users)
            .label(tr!("Add shared mailbox"))
            .small()
            .outline()
            .tooltip(tr!("A mailbox you have full access to, opened through one of your Microsoft 365 accounts"));
        if owners.len() < 2 {
            return button
                .on_click(
                    cx.listener(|this, _, window, cx| this.ask_shared_mailbox(None, window, cx)),
                )
                .into_any_element();
        }
        let this = cx.entity().downgrade();
        button
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = crate::ui::long_menu(menu);
                for (id, name) in &owners {
                    let (t, id) = (this.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(tr!("Through {name}", name = name)).on_click(
                        move |_, window, cx| {
                            let id = id.clone();
                            let _ =
                                t.update(cx, |s, cx| s.ask_shared_mailbox(Some(id), window, cx));
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    /// The state of an account in words, the same for the open one and the others.
    fn sign_in_state(&self, id: &str, session: &outlook_core::SessionState) -> String {
        use outlook_core::SessionState as S;
        match session {
            S::Ready { .. } => tr!("Signed in").to_owned(),
            S::NeedsSignIn => match self.gateway_name(id) {
                Some(gw) => crate::views::status_accounts::waiting_on_gateway(&gw),
                None => tr!("Waiting for sign-in in the browser window").to_owned(),
            },
            S::Starting => tr!("Starting").to_owned(),
            S::OpeningSignIn => tr!("Opening the sign-in window").to_owned(),
            S::Failed(_) => tr!("Stopped, see the log").to_owned(),
            _ if self.kind_of(id).is_mail_server() => tr!("Not connected").to_owned(),
            _ => tr!("Not signed in").to_owned(),
        }
    }

    /// Every account on one line in the order of the folder pane: who, its state, up and
    /// down, sign in or out, Remove. Add at the end.
    pub(super) fn accounts_list(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::Sizable as _;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let name = self.account.as_ref().map(|a| a.0.clone()).unwrap_or_default();
        // signed out it still has its address
        let addr = self.active_address();
        let line = |kind: &settings::AccountKind,
                    who: String,
                    state: String,
                    group: Option<gpui::AnyElement>| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .py_2()
                .border_b_1()
                .border_color(p.border)
                .child(kind_badge(kind, p))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        // at 800 px the buttons squeezed this to one letter per line
                        .min_w(crate::theme::spx(120.))
                        .child({
                            // the name is cut off in a narrow pane; hover shows it whole
                            let full = who.clone();
                            div()
                                .id(gpui::SharedString::from(format!("acct-who-{who}")))
                                .truncate()
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(
                                        gpui::SharedString::from(full.clone()),
                                    )
                                    .build(window, cx)
                                })
                                .child(who)
                        })
                        .child(div().text_sm().text_color(p.muted).truncate().child(state)),
                )
                // the group it is in, only when there are groups
                .children(group)
        };
        // a new account has no name or address until its sign-in is done
        let who = match (name.is_empty(), addr.is_empty()) {
            (true, true) => tr!("New account").to_owned(),
            // the inside address of a personal account says nothing
            _ if mail::is_internal_alias(&addr) => {
                format!(
                    "{} (Outlook.com)",
                    if name.is_empty() { tr!("Account") } else { &name }
                )
            }
            (true, false) => addr.clone(),
            (false, true) => name.clone(),
            _ => format!("{name}  <{addr}>"),
        };
        let open_kind = self
            .settings
            .accounts
            .iter()
            .find(|a| a.id == self.active_id)
            .map(|a| a.kind.clone())
            .unwrap_or_default();
        // the open one has no sign in or out: an empty place keeps the columns in line
        let edit = |bid: gpui::ElementId, id: String, cx: &mut Context<Self>| {
            Button::new(bid)
                .label(tr!("Edit"))
                .small()
                .outline()
                .w(crate::theme::spx(EDIT_W))
                .tooltip(tr!("Change the name, the colour or the server settings"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_account_edit(id.clone(), window, cx)
                }))
        };
        let who = match self.custom_label(&self.active_id) {
            Some(own) => format!("{own}  ({who})"),
            None => who,
        };
        let open_group = self.group_pick(&self.active_id, cx);
        // "Open now" stood here, it read like a button that did nothing
        let mut state = if self.demo {
            tr!("Signed in").to_owned()
        } else {
            self.sign_in_state(&self.active_id, &self.session)
        };
        if self.others.iter().any(|o| !self.hidden_account(&o.id)) {
            state.push_str(" · ");
            state.push_str(tr!("selected in the folder list"));
        }
        let signed_out = !self.demo && needs_sign_in(&self.session);
        let open_line = line(&open_kind, who, state, open_group).child(edit(
            "acct-edit-open".into(),
            self.active_id.clone(),
            cx,
        ));
        // fixed slots like the other rows: sign in or out, then remove
        let has_sign_in = matches!(
            open_kind,
            settings::AccountKind::Microsoft | settings::AccountKind::Personal
        );
        let sign = if !has_sign_in {
            div().w(crate::theme::spx(SIGN_W)).flex_none().into_any_element()
        } else if signed_out {
            Button::new("acct-sign-in-open")
                .label(tr!("Sign in"))
                .small()
                .primary()
                .w(crate::theme::spx(SIGN_W))
                .tooltip(tr!("Opens a browser window to sign in with this account"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let id = this.active_id.clone();
                    this.sign_in_now(&id, cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            Button::new("acct-sign-out-open")
                .label(tr!("Sign out"))
                .small()
                .danger().outline()
                .w(crate::theme::spx(SIGN_W))
                .tooltip(tr!("Sign out: the sign-in of this account goes from this computer"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sign_out();
                    cx.notify();
                }))
                .into_any_element()
        };
        let open_line = open_line.child(sign).child(
            Button::new("acct-remove-open")
                .label(tr!("Remove"))
                .small()
                .danger().outline()
                .w(crate::theme::spx(REMOVE_W))
                .tooltip(tr!("Remove this account and its cache from this computer"))
                .on_click(cx.listener(|this, _, _, cx| this.ask_remove_active(cx))),
        );
        // the empty first account (new install, or just removed) is no account to show
        let mut rows: Vec<(String, Div)> = Vec::new();
        if !self.hidden_account(&self.active_id) {
            rows.push((self.active_id.clone(), open_line));
        }
        for (i, o) in self.others.iter().enumerate() {
            if self.hidden_account(&o.id) {
                continue;
            }
            let state = self.sign_in_state(&o.id, &o.session);
            // a shared mailbox opens with the session of an other account: say which
            let state = match &o.kind {
                settings::AccountKind::Shared { owner, .. } => {
                    format!("{state} · {}", tr!("via {account}", account = self.account_name(owner)))
                }
                _ => state,
            };
            let rm = o.id.clone();
            // the own name from Edit, else what the account says
            let label = self.custom_label(&o.id).unwrap_or_else(|| o.label());
            let group = self.group_pick(&o.id, cx);
            rows.push((
                o.id.clone(),
                line(&o.kind, label.clone(), state, group)
                    .child(edit(("acct-edit", i).into(), o.id.clone(), cx))
                    // a microsoft 365 account signs in and out on its own
                    .when(
                        !matches!(
                            o.kind,
                            settings::AccountKind::Microsoft | settings::AccountKind::Personal
                        ),
                        |row| row.child(div().w(crate::theme::spx(SIGN_W)).flex_none()),
                    )
                    .when(
                        matches!(
                            o.kind,
                            settings::AccountKind::Microsoft | settings::AccountKind::Personal
                        ),
                        |row| {
                            let id = o.id.clone();
                            let signed_in =
                                matches!(o.session, outlook_core::SessionState::Ready { .. });
                            row.child(
                                Button::new(("acct-sign", i))
                                    .w(crate::theme::spx(SIGN_W))
                                    .label(if signed_in { tr!("Sign out") } else { tr!("Sign in") })
                                    .small()
                                    .when(signed_in, |b| b.danger().outline())
                                    .when(needs_sign_in(&o.session), |b| b.primary())
                                    .when(!signed_in && !needs_sign_in(&o.session), |b| b.outline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if signed_in {
                                            this.sign_out_other(&id, cx);
                                        } else {
                                            this.sign_in_again(&id, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    .child(
                        Button::new(("acct-remove", i))
                            .label(tr!("Remove"))
                            .small()
                            .w(crate::theme::spx(REMOVE_W))
                            .danger().outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = rm.clone();
                                // waiting mail goes with its cache, the question says so
                                let text = this.remove_account_question(&id, cx);
                                this.ask(
                                    tr!("Remove {label}?", label = label),
                                    text,
                                    tr!("Remove"),
                                    true,
                                    move |s, cx| s.remove_account(id, cx),
                                    cx,
                                );
                                cx.notify();
                            })),
                    ),
            ));
        }
        // in the order of the folder pane, with up and down to change it
        let order = self.ordered_accounts();
        rows.sort_by_key(|(id, _)| order.iter().position(|a| a == id).unwrap_or(usize::MAX));
        let last = rows.len().saturating_sub(1);
        let mut list = div().flex().flex_col().pb_4();
        if rows.is_empty() {
            list = list.child(div().py_2().text_color(p.muted).child(tr!("No account yet, add one here.")));
        }
        let editing = self.account_edit.as_ref().map(|f| f.id.clone());
        for (k, (id, row)) in rows.into_iter().enumerate() {
            let in_edit = editing.as_deref() == Some(id.as_str());
            let (up_id, down_id) = (id.clone(), id);
            list =
                list.child(
                    row.child(if k > 0 {
                        Button::new(("acct-up", k))
                            .icon(gpui_kit::assets::IconName::ChevronUp)
                            .xsmall()
                            .ghost()
                            .w(px(ARROW_W))
                            .tooltip(tr!("Move up"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.move_account(&up_id, true, cx)
                            }))
                            .into_any_element()
                    } else {
                        // the first has no up: an empty place keeps the arrows in line
                        div().w(px(ARROW_W)).flex_none().into_any_element()
                    })
                    .child(if k < last {
                        Button::new(("acct-down", k))
                            .icon(gpui_kit::assets::IconName::ChevronDown)
                            .xsmall()
                            .ghost()
                            .w(px(ARROW_W))
                            .tooltip(tr!("Move down"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.move_account(&down_id, false, cx)
                            }))
                            .into_any_element()
                    } else {
                        div().w(px(ARROW_W)).flex_none().into_any_element()
                    }),
                );
            // the edit form right under its account, at the end of the page it was not seen
            if in_edit {
                list = list.children(self.account_edit_view(p, cx));
            }
        }
        // two normal buttons next to each other, not stretched over the page
        list.child(
            // they wrap within the list, not past its edge
            gpui_kit::component::h_flex()
                .flex_wrap()
                .pt_3()
                .gap_2()
                .child(
                    Button::new("acct-add")
                        .child(logo_label(tr!("Add Microsoft 365 account")))
                        .small()
                        .outline()
                        .tooltip(
                            tr!("Sign in with another Microsoft 365 account, in a window of its own"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.add_account_asking(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("acct-add-personal")
                        .child(logo_label(tr!("Add Outlook.com account")))
                        .small()
                        .outline()
                        .tooltip(
                            tr!("A personal Microsoft account: outlook.com, hotmail, live (try out)"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.add_personal_account(cx);
                            cx.notify();
                        })),
                )
                .when(self.shared_owner().is_some(), |d| {
                    d.child(self.add_shared_button(cx))
                })
                .child(
                    Button::new("acct-add-gmail")
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(gmail_logo())
                                .child(tr!("Add Gmail account")),
                        )
                        .small()
                        .outline()
                        .tooltip(tr!("Gmail over IMAP, the servers of Google filled in. Sign in with Google or an app password"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_gmail_form(window, cx)),
                        ),
                )
                .child(
                    Button::new("acct-add-yahoo")
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(yahoo_logo())
                                .child(tr!("Add Yahoo account")),
                        )
                        .small()
                        .outline()
                        .tooltip(tr!("Yahoo over IMAP, the servers filled in. Needs a app password of your Yahoo account"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_yahoo_form(window, cx)),
                        ),
                )
                .child(
                    Button::new("acct-add-imap")
                        .icon(gpui_kit::assets::IconName::Mail)
                        .label(tr!("Add other account (iCloud, IMAP, POP3)"))
                        .small()
                        .outline()
                        .tooltip(tr!("An account on any IMAP or POP3 server"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_imap_form(window, cx)),
                        ),
                ),
        )
        .child(div().pt_2().child(self.new_account_ahead_row(p, cx)))
        .child(div().pt_2().child(self.new_account_gateway_row(p, cx)))
        .children(self.imap_form_view(p, cx))
    }
}

/// The kind of an account as a small badge: the four squares for microsoft 365, the
/// provider for an imap account (from its server).
fn kind_badge(kind: &settings::AccountKind, p: &Palette) -> Div {
    let (label, squares) = match kind {
        settings::AccountKind::Microsoft => (tr!("Microsoft 365").to_owned(), true),
        settings::AccountKind::Personal => (tr!("Outlook.com").to_owned(), true),
        settings::AccountKind::Shared { .. } => (tr!("Shared mailbox").to_owned(), true),
        settings::AccountKind::Pop { pop_host, .. } => {
            (format!("POP3 · {}", pop_host.to_ascii_lowercase()), false)
        }
        settings::AccountKind::Imap { imap_host, .. } => {
            let h = imap_host.to_ascii_lowercase();
            let name = if h.ends_with("gmail.com") {
                tr!("Gmail").to_owned()
            } else if h.ends_with("me.com") {
                "iCloud".to_owned()
            } else if h.contains("yahoo") {
                tr!("Yahoo").to_owned()
            } else if h.ends_with("aol.com") {
                "AOL".to_owned()
            } else if h.ends_with("fastmail.com") {
                tr!("Fastmail").to_owned()
            } else {
                format!("IMAP · {h}")
            };
            (name, false)
        }
    };
    // the same marks as the Add buttons under the list: gmail and yahoo their own
    let logo = if squares {
        ms_logo()
    } else if label == "Gmail" {
        div().flex().items_center().child(gmail_logo())
    } else if label == "Yahoo" {
        div().flex().items_center().child(yahoo_logo())
    } else {
        div()
            .text_color(p.accent)
            .child(gpui_kit::assets::IconName::Mail)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .w(crate::theme::spx(150.))
        .px_2()
        .py_0p5()
        .rounded_sm()
        .border_1()
        .border_color(p.border)
        .text_xs()
        .text_color(p.muted)
        .child(logo)
        .child(div().truncate().child(label))
}

type Logo = std::sync::LazyLock<std::sync::Arc<gpui::Image>>;

/// A svg logo for a add button. The svg has a small size of its own, else it is
/// drawn at the size of its view box.
fn svg_logo(bytes: &'static [u8]) -> std::sync::Arc<gpui::Image> {
    std::sync::Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Svg,
        bytes.to_vec(),
    ))
}

/// The mark of gmail on its button, like the squares of microsoft on theirs.
pub(crate) fn gmail_logo() -> gpui::Img {
    static LOGO: Logo =
        Logo::new(|| svg_logo(include_bytes!("../../../../assets/icons/gmail.svg")));
    gpui::img(LOGO.clone()).w(px(16.)).h(px(12.)).flex_none()
}

/// The "Y!" of yahoo on its button.
fn yahoo_logo() -> gpui::Img {
    static LOGO: Logo =
        Logo::new(|| svg_logo(include_bytes!("../../../../assets/icons/yahoo.svg")));
    gpui::img(LOGO.clone()).size(px(14.)).flex_none()
}

/// The four squares of microsoft, small, for the badges and the add buttons.
fn ms_logo() -> Div {
    let sq = |c: u32| div().size(px(6.)).bg(gpui::rgb(c));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(1.))
        .child(
            div()
                .flex()
                .gap(px(1.))
                .child(sq(0xf25022))
                .child(sq(0x7fba00)),
        )
        .child(
            div()
                .flex()
                .gap(px(1.))
                .child(sq(0x00a4ef))
                .child(sq(0xffb900)),
        )
}

/// What an add button shows: the logo, then the words.
fn logo_label(text: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(ms_logo())
        .child(text)
}

/// Nothing goes on till the user signs in.
fn needs_sign_in(session: &outlook_core::SessionState) -> bool {
    use outlook_core::SessionState as S;
    matches!(session, S::Idle | S::NeedsSignIn | S::Failed(_))
}
