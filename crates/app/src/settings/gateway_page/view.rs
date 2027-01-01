// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The gateway page itself.

use lang::{tr, trn};
use super::*;

impl Shell {
    /// Under the add buttons and in the welcome popup: the choice to run a new
    /// microsoft account through the default gateway, or the way to set one up first.
    pub(crate) fn new_account_gateway_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let default = self
            .settings
            .general
            .default_gateway()
            .filter(|g| !g.address.is_empty());
        let Some(gw) = default else {
            return h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr!("Mail server only lets a certain system in (a Windows VM)?")),
                )
                .child(
                    Button::new("new-gateway-setup")
                        .label(tr!("Set up a gateway"))
                        .xsmall()
                        // a link in a line of text, the ghost button read as plain bold text
                        .link()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.onboarding = false;
                            this.open_section(super::super::Section::Gateway, window, cx);
                            cx.notify();
                        })),
                );
        };
        let desc = tr!(
            "On {name}: their sign-in window and connection run on that machine. Not for Gmail, IMAP or POP3.",
            name = gw.shown_name()
        );
        let row = ui::toggle_row(
            "new-via-gateway",
            tr!("Run new Microsoft accounts through the default gateway"),
            Some(&desc),
            self.new_via_gateway,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.new_via_gateway = !this.new_via_gateway;
            cx.notify();
        }));
        div().child(row)
    }

    /// Under the add buttons and in the welcome popup: download ahead or not, so the
    /// choice is there before the first sync of a work account.
    pub(crate) fn new_account_ahead_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let row = ui::toggle_row(
            "new-fetch-ahead",
            tr!("Download mail ahead for work accounts"),
            Some(
                tr!("Mail opens faster. Some companies lock an account that downloads a lot of mail, \
                 so leave this off unless your IT department is fine with it."),
            ),
            self.settings.mail.fetch_ahead,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.update_settings(|s| s.mail.fetch_ahead = !s.mail.fetch_ahead, cx);
        }));
        div().child(row)
    }

    pub(in crate::settings) fn page_gateway(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let general = &self.settings.general;
        let mut page = v_flex()
            .child(ui::heading(tr!("Gateways"), p))
            .child(div().text_sm().text_color(p.muted).pb_4().child(
                tr!("For a mail server that only lets a browser on a certain system in: \
                         kopermail-gateway runs on that system (a Windows VM, say) and the \
                         browser of the accounts below runs there. Start it with \
                         \"kopermail-gateway init\" and \"user add\", then fill this in. \
                         You can have up to five gateways, each account picks one."),
            ))
            .child(div().text_sm().text_color(p.muted).pb_4().child(
                tr!("Note: when an account must sign in again, its sign-in window opens on \
                     the gateway machine, not here. Sign in there (in the VM)."),
            ));
        if let Some(f) = &self.gateway_form {
            for (i, sec) in f.sections.iter().enumerate() {
                if let Some(g) = general.gateways.iter().find(|g| g.id == sec.id) {
                    page = page.child(self.gateway_section_view(i, sec, g, p, cx));
                }
            }
            let count = general.gateways.len();
            let full = count >= MAX_GATEWAYS;
            page = page.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .pt_1()
                    .pb_4()
                    .child(
                        Button::new("gateway-add")
                            .label(tr!("Add gateway"))
                            .small()
                            .outline()
                            .disabled(full)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_gateway(window, cx)),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(if full {
                        tr!("That is the most, {n} gateways", n = MAX_GATEWAYS)
                    } else {
                        tr!("{n} of {total}", n = count, total = MAX_GATEWAYS)
                    }))
                    .children(
                        f.error
                            .clone()
                            .map(|e| div().text_sm().text_color(p.danger).child(e)),
                    ),
            );
        }
        page.child(self.client_name_row(p, cx))
            .child(self.gateway_accounts(p, cx))
            .child(div().pt_4().child(self.gateway_connections(p, cx)))
    }

    /// One gateway: a header line that folds it open, under it the fields and buttons.
    fn gateway_section_view(
        &self,
        i: usize,
        sec: &GatewaySection,
        g: &Gateway,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_default = self.settings.general.default_gateway.as_deref() == Some(g.id.as_str());
        let summary = if g.address.is_empty() {
            tr!("Not set up yet").to_owned()
        } else {
            format!("{}, {}", g.address, trn!(g.accounts.len(), "{n} account", "{n} accounts"))
        };
        let head_id = sec.id.clone();
        let head = h_flex()
            .id(("gateway-head", i))
            .gap_2()
            .items_center()
            .py_2()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_gateway_open(&head_id, cx)))
            .child(div().text_color(p.muted).child(if sec.open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(g.shown_name()),
            )
            .when(is_default, |d| {
                d.child(
                    div()
                        .text_xs()
                        .px_2()
                        .border_1()
                        .border_color(p.accent)
                        .text_color(p.accent)
                        .rounded_sm()
                        .child(tr!("Default")),
                )
            })
            .child(div().text_xs().text_color(p.muted).child(summary));
        let mut out = v_flex()
            .mb_3()
            .px_3()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .child(head);
        if sec.open {
            out = out.child(self.gateway_fields(i, sec, g, is_default, p, cx));
        }
        out
    }

    fn gateway_fields(
        &self,
        i: usize,
        sec: &GatewaySection,
        g: &Gateway,
        is_default: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = typed(sec, cx);
        let changed = form_changed(g, &t);
        // nothing to save: say it is saved when it is filled in, else just grey
        let save_label = if changed || g.address.is_empty() {
            tr!("Save")
        } else {
            tr!("Saved ✓")
        };
        // the old result is stale as soon as someone types
        let ok = sec.ok.clone().filter(|_| !changed);
        let muted = p.muted;
        let label = move |text: &'static str| div().text_xs().text_color(muted).child(text);
        let (test_id, remove_id, save_id, default_id) = (
            sec.id.clone(),
            sec.id.clone(),
            sec.id.clone(),
            sec.id.clone(),
        );
        v_flex()
            .gap_2()
            .pb_3()
            .child(label(tr!("Name")))
            .child(Input::new(&sec.name).small())
            .child(label(tr!("Address (host:port)")))
            .child(Input::new(&sec.address).small())
            .child(label(tr!("Certificate fingerprint")))
            .child(Input::new(&sec.fingerprint).small())
            .child(label(tr!("User")))
            .child(Input::new(&sec.user).small())
            .child(label(tr!("Password")))
            .child(Input::new(&sec.password).small().mask_toggle())
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    // the result goes left of the buttons, where the eye is after a click
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .children(
                                sec.error
                                    .clone()
                                    .map(|e| div().text_color(p.danger).child(e)),
                            )
                            .children(
                                ok.filter(|_| sec.error.is_none())
                                    .map(|t| div().text_color(p.success).child(t)),
                            ),
                    )
                    .when(!is_default && !g.address.is_empty(), |d| {
                        d.child(
                            Button::new(("gateway-default", i))
                                .label(tr!("Make default"))
                                .small()
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_default_gateway(default_id.clone(), cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(("gateway-test", i))
                            .label(if sec.testing {
                                tr!("Testing…")
                            } else {
                                tr!("Test connection")
                            })
                            .small()
                            .outline()
                            .disabled(sec.testing)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.test_gateway(&test_id, cx)),
                            ),
                    )
                    .child(
                        Button::new(("gateway-remove", i))
                            .label(tr!("Remove gateway"))
                            .small()
                            .outline()
                            .disabled(sec.testing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_gateway(&remove_id, cx)
                            })),
                    )
                    .child(
                        Button::new(("gateway-save", i))
                            .label(save_label)
                            .small()
                            .primary()
                            .disabled(!changed || sec.testing)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.save_gateway(&save_id, window, cx)
                            })),
                    ),
            )
    }

    /// Every Microsoft account with a pick of the gateway it runs on, or this computer.
    fn gateway_accounts(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let general = &self.settings.general;
        let ready: Vec<(String, String)> = general
            .gateways
            .iter()
            .filter(|g| g.is_set_up())
            .map(|g| (g.id.clone(), g.shown_name()))
            .collect();
        let mut out = v_flex().child(ui::section_title(tr!("Accounts and their gateway"), p));
        if ready.is_empty() {
            return out.child(div().pt_2().text_sm().text_color(p.muted).child(
                tr!("Save a gateway first, then pick here which accounts run their browser on it."),
            ));
        }
        for (i, (acc, name)) in self.gateway_candidates().into_iter().enumerate() {
            let current = general
                .gateway_of(&acc)
                .map(|g| g.shown_name())
                .unwrap_or_else(|| tr!("On this computer").to_owned());
            let this = cx.entity().downgrade();
            let choices = ready.clone();
            let pick = Button::new(("gateway-acc", i))
                .label(current)
                .small()
                .outline()
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let (t, a) = (this.clone(), acc.clone());
                    let menu = menu.item(PopupMenuItem::new(tr!("On this computer")).on_click(
                        move |_, _, cx| {
                            let a = a.clone();
                            let _ = t.update(cx, |s, cx| s.set_account_gateway(a, None, cx));
                        },
                    ));
                    choices.iter().fold(menu, |menu, (gid, gname)| {
                        let (t, a, gid) = (this.clone(), acc.clone(), gid.clone());
                        menu.item(PopupMenuItem::new(gname.clone()).on_click(move |_, _, cx| {
                            let (a, gid) = (a.clone(), gid.clone());
                            let _ = t.update(cx, |s, cx| s.set_account_gateway(a, Some(gid), cx));
                        }))
                    })
                });
            out = out.child(ui::row(name, None, pick, p));
        }
        out
    }
}
