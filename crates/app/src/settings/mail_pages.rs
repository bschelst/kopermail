// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings pages for signatures and templates and automatic replies, the rules are in rules_page.rs.

use lang::tr;
use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::mailbox::{Audience, AutoReplyStatus};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

pub(super) fn snippet_preview(text: &str) -> String {
    // new snippets are html, old ones markdown
    let text = if text.trim_start().starts_with('<') {
        mail::format::html_to_text(text)
    } else {
        text.to_owned()
    };
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 90 {
        format!("{}…", flat.chars().take(90).collect::<String>())
    } else {
        flat
    }
}

impl Shell {
    pub(super) fn page_signatures(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mail;
        let mut page = v_flex()
            .gap_2()
            .child(ui::heading(tr!("Signatures & templates"), p))
            .child(ui::caption(
                tr!("Saved on this computer, they do not sync to Outlook on the web or other devices."),
                p,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        gpui_kit::component::button::Button::new("new-sig")
                            .outline()
                            .label(tr!("New signature"))
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_snippet(super::SnippetKind::Signature, None, window, cx)
                            })),
                    )
                    .child(
                        gpui_kit::component::button::Button::new("import-sig")
                            .outline()
                            .label(tr!("Import signature..."))
                            .small()
                            .tooltip(tr!("A signature of Outlook (.htm), with its pictures and layout"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import_signature(window, cx)
                            })),
                    )
                    .child(
                        gpui_kit::component::button::Button::new("new-tpl")
                            .outline()
                            .label(tr!("New template"))
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_snippet(super::SnippetKind::Template, None, window, cx)
                            })),
                    ),
            )
            .children(self.snippet_editor(p, cx));
        page = page.child(ui::section_title(tr!("Signatures"), p));
        if m.signatures.is_empty() {
            page = page.child(ui::caption(tr!("None yet."), p));
        }
        for (i, s) in m.signatures.iter().enumerate() {
            let name = s.name.clone();
            let (n1, n2, n3, n4) = (name.clone(), name.clone(), name.clone(), name.clone());
            let is_new = m.signature_is_default(&name, false);
            let is_reply = m.signature_is_default(&name, true);
            page = page.child(
                v_flex()
                    .gap_1()
                    .p_3()
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(SharedString::from(name.clone())),
                    )
                    .child(ui::caption(snippet_preview(&s.text), p))
                    .child(ui::caption(self.snippet_for_text(&s.accounts), p))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                ui::checkbox(("sig-new", i), tr!("For new mail"), is_new, p).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let n = n1.clone();
                                        this.update_settings(
                                            move |st| {
                                                st.mail.set_signature_default(&n, false, !is_new)
                                            },
                                            cx,
                                        )
                                    }),
                                ),
                            )
                            .child(
                                ui::checkbox(("sig-reply", i), tr!("For replies"), is_reply, p)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let n = n2.clone();
                                        this.update_settings(
                                            move |st| {
                                                st.mail.set_signature_default(&n, true, !is_reply)
                                            },
                                            cx,
                                        )
                                    })),
                            )
                            .child(div().flex_1())
                            .child(ui::button(("sig-edit", i), tr!("Edit"), false).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.edit_snippet(
                                        super::SnippetKind::Signature,
                                        Some(n4.clone()),
                                        window,
                                        cx,
                                    )
                                }),
                            ))
                            .child(ui::danger_button(("sig-del", i), tr!("Delete")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let n = n3.clone();
                                    this.update_settings(
                                        move |st| st.mail.signatures.retain(|s| s.name != n),
                                        cx,
                                    )
                                }),
                            )),
                    ),
            );
        }
        page = page.child(self.signatures_per_account(p, cx));
        page = page.child(self.templates_section(p, cx));
        page.child(self.quotes_section(p, cx))
    }

    pub(super) fn page_auto_replies(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut page = v_flex()
            .gap_3()
            .child(ui::heading(tr!("Automatic replies"), p))
            .child(self.account_picker_row(super::Section::AutoReplies, false, p, cx))
            .child(ui::caption(
                tr!("Out of office. Stored on the server, so it works with this app closed."),
                p,
            ));
        // imap and pop have no out-of-office on the server: it stood on "Loading..."
        // or "Sign in" for ever, now it says why
        if !self.demo && self.is_local_account(&self.active_id) {
            return page.child(ui::caption(
                tr!(
                    "Not available for {account}: IMAP and POP servers have no automatic replies. Set them in the webmail of your provider.",
                    account = self.account_name(&self.active_id)
                ),
                p,
            ));
        }
        let Some(f) = &self.forms.auto else {
            return page.child(ui::caption(tr!("Loading..."), p));
        };
        if !f.loaded && !self.demo {
            page = page.child(ui::caption(
                if matches!(self.session, outlook_core::SessionState::Ready { .. }) {
                    tr!("Loading...")
                } else {
                    tr!("Sign in to see and change these")
                },
                p,
            ));
        }
        let status_chip = |id: &'static str,
                           label: &'static str,
                           v: AutoReplyStatus,
                           cx: &mut Context<Self>| {
            ui::segment(id, label, p, f.status == v).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(f) = this.forms.auto.as_mut() {
                    f.status = v;
                }
                cx.notify();
            }))
        };
        let audience_chip =
            |id: &'static str, label: &'static str, v: Audience, cx: &mut Context<Self>| {
                ui::segment(id, label, p, f.audience == v).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(f) = this.forms.auto.as_mut() {
                            f.audience = v;
                        }
                        cx.notify();
                    },
                ))
            };
        page = page
            .child(ui::row(
                tr!("Status"),
                None,
                h_flex()
                    .gap_1()
                    .child(status_chip("ar-off", tr!("Off"), AutoReplyStatus::Disabled, cx))
                    .child(status_chip(
                        "ar-on",
                        tr!("On"),
                        AutoReplyStatus::AlwaysEnabled,
                        cx,
                    ))
                    .child(status_chip(
                        "ar-sched",
                        tr!("Only in a time range"),
                        AutoReplyStatus::Scheduled,
                        cx,
                    )),
                p,
            ))
            .when(f.status == AutoReplyStatus::Scheduled, |d| {
                d.child(ui::row(
                    tr!("From / until"),
                    Some(tr!("Local time, like 2026-12-01 08:00")),
                    h_flex()
                        .gap_2()
                        .child(div().w(crate::theme::spx(170.)).child(Input::new(&f.start).small()))
                        .child(div().w(crate::theme::spx(170.)).child(Input::new(&f.end).small())),
                    p,
                ))
            })
            // a row like Outside under it, the two titles looked different before
            .child(ui::row(tr!("Inside your organisation"), None, div(), p))
            .child(Textarea::new(&f.internal))
            .child(ui::row(
                tr!("Outside your organisation"),
                None,
                h_flex()
                    .gap_1()
                    .child(audience_chip("aud-none", tr!("Nobody"), Audience::None, cx))
                    .child(audience_chip(
                        "aud-contacts",
                        tr!("My contacts"),
                        Audience::ContactsOnly,
                        cx,
                    ))
                    .child(audience_chip("aud-all", tr!("Everyone"), Audience::All, cx)),
                p,
            ))
            .when(f.audience != Audience::None, |d| {
                d.child(Textarea::new(&f.external))
            })
            .child(
                h_flex().justify_end().gap_2().child(
                    Button::new("ar-save")
                        .label(if f.busy { tr!("Saving...") } else { tr!("Save") })
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_auto_replies(cx);
                            cx.notify();
                        })),
                ),
            );
        page
    }
}

impl Shell {
    /// "For all accounts" or the names of the ones a signature or template is for.
    pub(super) fn snippet_for_text(&self, accounts: &[String]) -> String {
        if accounts.is_empty() || self.ordered_accounts().len() < 2 {
            return tr!("For all accounts").into();
        }
        let names: Vec<String> = accounts.iter().map(|a| self.account_name(a)).collect();
        tr!("For {who}", who = names.join(", "))
    }

    /// Per account: the signature for new mail and for replies, over the general one.
    fn signatures_per_account(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let ids = self.ordered_accounts();
        let m = &self.settings.mail;
        if ids.len() < 2 || m.signatures.is_empty() {
            return div();
        }
        let mut out = v_flex().gap_2().child(
            div()
                .pt_4()
                .text_sm()
                .text_color(p.muted)
                .child(tr!("Per account")),
        );
        for (i, id) in ids.into_iter().enumerate() {
            let own = m.signature_defaults.iter().find(|d| d.account == id);
            let choices: Vec<String> = m.signatures_for(&id).into_iter().map(|s| s.name).collect();
            let mut row = h_flex().gap_3().items_center().child(
                div()
                    .w(crate::theme::spx(260.))
                    .truncate()
                    .child(self.account_name(&id)),
            );
            for (k, reply) in [(0usize, false), (1usize, true)] {
                let current = own.and_then(|d| {
                    if reply {
                        d.reply.clone()
                    } else {
                        d.new.clone()
                    }
                });
                let label = format!(
                    "{}: {}",
                    if reply { tr!("Replies") } else { tr!("New mail") },
                    current.clone().unwrap_or_else(|| tr!("general").into())
                );
                let this = cx.entity().downgrade();
                let (choices, acct) = (choices.clone(), id.clone());
                row = row.child(
                    Button::new(("sig-acct", i * 2 + k))
                        .outline()
                        .label(label)
                        .small()
                        .dropdown_caret(true)
                        .dropdown_menu(move |menu, _, _| {
                            let mut menu = crate::ui::long_menu(menu);
                            let options =
                                std::iter::once(None).chain(choices.iter().cloned().map(Some));
                            for name in options {
                                let (t, acct) = (this.clone(), acct.clone());
                                let shown =
                                    name.clone().unwrap_or_else(|| tr!("Use the general one").into());
                                let on = name == current;
                                menu = menu.item(PopupMenuItem::new(shown).checked(on).on_click(
                                    move |_, _, cx| {
                                        let (acct, name) = (acct.clone(), name.clone());
                                        let _ = t.update(cx, |s, cx| {
                                            s.update_settings(
                                                move |st| {
                                                    st.mail.set_account_signature(acct, reply, name)
                                                },
                                                cx,
                                            )
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                );
            }
            out = out.child(row);
        }
        out.child(ui::caption(
            tr!("An account without its own choice uses the general one (For new mail / For replies above)."),
            p,
        ))
    }
}
