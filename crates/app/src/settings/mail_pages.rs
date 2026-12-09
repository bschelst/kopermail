// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings pages for signatures and templates, automatic replies and inbox rules.

use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::mailbox::{Audience, AutoReplyStatus, SentMe};

use crate::mailbox_ui::RuleAddress;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// the text fields of a rule, at the right edge like every settings row
const RULE_FIELD_W: f32 = 480.;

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
            .child(ui::heading("Signatures & templates", p))
            .child(ui::caption(
                "Saved on this computer, they do not sync to Outlook on the web or other devices.",
                p,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        gpui_kit::component::button::Button::new("new-sig")
                            .outline()
                            .label("New signature")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_snippet(super::SnippetKind::Signature, None, window, cx)
                            })),
                    )
                    .child(
                        gpui_kit::component::button::Button::new("new-tpl")
                            .outline()
                            .label("New template")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_snippet(super::SnippetKind::Template, None, window, cx)
                            })),
                    ),
            )
            .children(self.snippet_editor(p, cx));
        page = page.child(
            div()
                .pt_4()
                .text_sm()
                .text_color(p.muted)
                .child("Signatures"),
        );
        if m.signatures.is_empty() {
            page = page.child(ui::caption("None yet.", p));
        }
        for (i, s) in m.signatures.iter().enumerate() {
            let name = s.name.clone();
            let (n1, n2, n3, n4) = (name.clone(), name.clone(), name.clone(), name.clone());
            let is_new = m.signature_new.as_deref() == Some(name.as_str());
            let is_reply = m.signature_reply.as_deref() == Some(name.as_str());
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
                                ui::checkbox(("sig-new", i), "For new mail", is_new, p).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let n = n1.clone();
                                        this.update_settings(
                                            move |st| {
                                                st.mail.signature_new =
                                                    if is_new { None } else { Some(n) }
                                            },
                                            cx,
                                        )
                                    }),
                                ),
                            )
                            .child(
                                ui::checkbox(("sig-reply", i), "For replies", is_reply, p)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let n = n2.clone();
                                        this.update_settings(
                                            move |st| {
                                                st.mail.signature_reply =
                                                    if is_reply { None } else { Some(n) }
                                            },
                                            cx,
                                        )
                                    })),
                            )
                            .child(div().flex_1())
                            .child(ui::button(("sig-edit", i), "Edit", p, false).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.edit_snippet(
                                        super::SnippetKind::Signature,
                                        Some(n4.clone()),
                                        window,
                                        cx,
                                    )
                                }),
                            ))
                            .child(ui::danger_button(("sig-del", i), "Delete", p).on_click(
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
            .child(ui::heading("Automatic replies", p))
            .child(ui::caption(
                "Out of office. Stored on the server, so it works with this app closed.",
                p,
            ));
        let Some(f) = &self.forms.auto else {
            return page.child(ui::caption("Loading...", p));
        };
        if !f.loaded && !self.demo {
            page = page.child(ui::caption(
                if matches!(self.session, outlook_core::SessionState::Ready { .. }) {
                    "Loading..."
                } else {
                    "Sign in to see and change these"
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
                "Status",
                None,
                h_flex()
                    .gap_1()
                    .child(status_chip("ar-off", "Off", AutoReplyStatus::Disabled, cx))
                    .child(status_chip(
                        "ar-on",
                        "On",
                        AutoReplyStatus::AlwaysEnabled,
                        cx,
                    ))
                    .child(status_chip(
                        "ar-sched",
                        "Only in a time range",
                        AutoReplyStatus::Scheduled,
                        cx,
                    )),
                p,
            ))
            .when(f.status == AutoReplyStatus::Scheduled, |d| {
                d.child(ui::row(
                    "From / until",
                    Some("Local time, like 2026-12-01 08:00"),
                    h_flex()
                        .gap_2()
                        .child(div().w(gpui::px(170.)).child(Input::new(&f.start).small()))
                        .child(div().w(gpui::px(170.)).child(Input::new(&f.end).small())),
                    p,
                ))
            })
            // a row like Outside under it, the two titles looked different before
            .child(ui::row("Inside your organization", None, div(), p))
            .child(Textarea::new(&f.internal))
            .child(ui::row(
                "Outside your organization",
                None,
                h_flex()
                    .gap_1()
                    .child(audience_chip("aud-none", "Nobody", Audience::None, cx))
                    .child(audience_chip(
                        "aud-contacts",
                        "My contacts",
                        Audience::ContactsOnly,
                        cx,
                    ))
                    .child(audience_chip("aud-all", "Everyone", Audience::All, cx)),
                p,
            ))
            .when(f.audience != Audience::None, |d| {
                d.child(Textarea::new(&f.external))
            })
            .child(
                h_flex().justify_end().gap_2().child(
                    Button::new("ar-save")
                        .label(if f.busy { "Saving..." } else { "Save" })
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_auto_replies(cx);
                            cx.notify();
                        })),
                ),
            );
        page
    }

    pub(super) fn page_rules(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let local = self.forms.rules.as_ref().is_some_and(|f| f.local);
        let mut page = v_flex()
            .gap_2()
            .child(ui::heading("Rules", p))
            .child(ui::caption(
                if local {
                    "These rules run in Kopermail, only while it is open. They sort new mail in the Inbox, in this order."
                } else {
                    "Inbox rules run on the server. Rules with parts this app does not know are shown, but only Microsoft 365 on the web can change them."
                },
                p,
            ));
        let Some(form) = &self.forms.rules else {
            return page.child(ui::caption("Loading...", p));
        };
        if !form.loaded && !self.demo && !local {
            page = page.child(ui::caption(
                if matches!(self.session, outlook_core::SessionState::Ready { .. }) {
                    "Loading..."
                } else {
                    "Sign in to see and change these"
                },
                p,
            ));
        }
        // while a rule is open in the editor there is no second new one
        page = page.when(form.edit.is_none(), |page| {
            page.child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .when(local && !form.list.is_empty(), |d| {
                        d.child(
                            Button::new("rule-run")
                                .label("Run rules now")
                                .small()
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ask_run_rules_in(None, None, cx);
                                    cx.notify();
                                })),
                        )
                        .child(self.run_on_folder_menu(cx))
                    })
                    .child(
                        Button::new("rule-new")
                            .label("New rule")
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_rule(None, window, cx);
                                cx.notify();
                            })),
                    ),
            )
        });
        if let Some(e) = &form.edit {
            page = page.child(self.rule_editor(e, p, cx));
        }
        for (i, r) in form.list.iter().enumerate() {
            let (id, id2, rule) = (r.id.clone(), r.id.clone(), r.clone());
            let enabled = r.enabled;
            let mut what = Vec::new();
            if !r.from.is_empty() {
                what.push(format!("from {}", r.from.join(", ")));
            }
            if !r.sender_contains.is_empty() {
                what.push(format!("sender has {}", r.sender_contains.join(", ")));
            }
            if !r.subject_contains.is_empty() {
                what.push(format!("subject has {}", r.subject_contains.join(", ")));
            }
            if !r.body_contains.is_empty() {
                what.push(format!("body has {}", r.body_contains.join(", ")));
            }
            if !r.sent_to.is_empty() {
                what.push(format!("sent to {}", r.sent_to.join(", ")));
            }
            if !r.recipient_contains.is_empty() {
                what.push(format!("to or cc has {}", r.recipient_contains.join(", ")));
            }
            if r.me != mail::mailbox::SentMe::Any {
                what.push(format!("I'm in {}", r.me.label()));
            }
            if let Some(n) = r.size_over_kb {
                what.push(format!("bigger than {n} KB"));
            }
            if let Some(n) = r.size_under_kb {
                what.push(format!("smaller than {n} KB"));
            }
            if r.regex {
                what.push("(regex)".into());
            }
            let target = r.move_to.as_ref().map(|f| {
                self.folders
                    .iter()
                    .find(|x| &x.id == f)
                    .map_or("a folder".to_string(), |x| x.name.clone())
            });
            let mut does = Vec::new();
            if let Some(t) = target {
                does.push(format!("move to {t}"));
            }
            if r.delete {
                does.push("delete".into());
            }
            if r.mark_read {
                does.push("mark read".into());
            }
            if r.flag {
                does.push(if local { "flag" } else { "high importance" }.into());
            }
            if !r.categories.is_empty() {
                does.push(format!("category {}", r.categories.join(", ")));
            }
            match r.focus {
                Some(true) => does.push("to Focused".into()),
                Some(false) => does.push("to Other".into()),
                None => {}
            }
            if r.stop && local {
                does.push("stop".into());
            }
            if !r.forward_to.is_empty() {
                does.push(format!("forward to {}", r.forward_to.join(", ")));
            }
            page =
                page.child(
                    h_flex()
                        .gap_3()
                        .p_3()
                        .border_1()
                        .border_color(p.border)
                        .child(
                            div()
                                .id(("rule-toggle", i))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_rule(id.clone(), !enabled, cx);
                                    cx.notify();
                                }))
                                .child(ui::switch(enabled, p)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(SharedString::from(r.name.clone())),
                                )
                                .child(ui::caption(
                                    format!("When {}: {}", what.join(" and "), does.join(", ")),
                                    p,
                                ))
                                .when(r.complex, |d| {
                                    d.child(ui::caption(
                                        "Has more conditions, edit it in Microsoft 365 on the web",
                                        p,
                                    ))
                                }),
                        )
                        .when(local && enabled, |d| {
                            let id = r.id.clone();
                            d.child(ui::button(("rule-run-one", i), "Run", p, false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.ask_run_rules_in(None, Some(id.clone()), cx);
                                    cx.notify();
                                }),
                            ))
                        })
                        .when(local && i > 0, |d| {
                            let id = r.id.clone();
                            d.child(ui::button(("rule-up", i), "Up", p, false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.move_local_rule_up(id.clone(), cx);
                                    cx.notify();
                                }),
                            ))
                        })
                        // the first rule has no Up, an empty spot as wide keeps Run in its column
                        .when(local && i == 0, |d| {
                            d.child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .border_1()
                                    .border_color(gpui::transparent_black())
                                    .text_color(gpui::transparent_black())
                                    .child("Up"),
                            )
                        })
                        .when(!r.complex, |d| {
                            d.child(ui::button(("rule-edit", i), "Edit", p, false).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.edit_rule(Some(rule.clone()), window, cx);
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(ui::button(("rule-del", i), "Delete", p, false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.delete_rule(id2.clone(), cx);
                                cx.notify();
                            }),
                        )),
                );
        }
        page
    }

    fn rule_editor(
        &self,
        e: &crate::mailbox_ui::RuleEdit,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let flag = |id: &'static str,
                    label: &'static str,
                    on: bool,
                    set: fn(&mut crate::mailbox_ui::RuleEdit),
                    cx: &mut Context<Self>| {
            ui::checkbox(id, label, on, p).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(e) = this.forms.rules.as_mut().and_then(|f| f.edit.as_mut()) {
                    set(e);
                }
                cx.notify();
            }))
        };
        let folders: Vec<(String, String)> = self
            .folders
            .iter()
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect();
        let target_name = e
            .move_to
            .as_ref()
            .and_then(|id| folders.iter().find(|(f, _)| f == id))
            .map_or("Do not move".to_string(), |(_, n)| format!("Move to {n}"));
        let this = cx.entity().downgrade();
        let move_menu = Button::new("rule-move")
            .label(target_name)
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let menu =
                    menu.item(PopupMenuItem::new("Do not move").on_click(move |_, _, cx| {
                        let _ = t.update(cx, |s, cx| {
                            if let Some(e) = s.forms.rules.as_mut().and_then(|f| f.edit.as_mut()) {
                                e.move_to = None;
                            }
                            cx.notify();
                        });
                    }));
                folders
                    .iter()
                    .fold(crate::ui::long_menu(menu), |menu, (id, name)| {
                        let (t, id) = (this.clone(), id.clone());
                        menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                            let id = id.clone();
                            let _ = t.update(cx, |s, cx| {
                                if let Some(e) =
                                    s.forms.rules.as_mut().and_then(|f| f.edit.as_mut())
                                {
                                    e.move_to = Some(id);
                                }
                                cx.notify();
                            });
                        }))
                    })
            });
        let field =
            |label: &'static str, input: &gpui::Entity<gpui_kit::component::input::InputState>| {
                ui::row(
                    label,
                    None,
                    // wider: at 360 half of the row was empty next to a short field
                    div()
                        .w(gpui::px(RULE_FIELD_W))
                        .max_w_full()
                        .child(Input::new(input).small()),
                    p,
                )
            };
        // an address field, with the suggestion list under it while typing
        let address = |label: &'static str, f: RuleAddress, cx: &mut Context<Self>| {
            let list = (e.suggest_for == Some(f) && !e.suggestions.is_empty())
                .then(|| self.rule_suggestion_list(&e.suggestions, p, cx));
            ui::row(
                label,
                None,
                v_flex()
                    .w(gpui::px(RULE_FIELD_W))
                    .max_w_full()
                    .child(Input::new(e.address_field(f)).small())
                    .children(list),
                p,
            )
        };
        let local = self.forms.rules.as_ref().is_some_and(|f| f.local);
        let focus = e.focus;
        let focus_label = |f: Option<bool>| match f {
            None => "Leave Focused or Other",
            Some(true) => "Move to Focused",
            Some(false) => "Move to Other",
        };
        let this = cx.entity().downgrade();
        let focus_menu = Button::new("rule-focus")
            .label(focus_label(focus))
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                [None, Some(true), Some(false)]
                    .into_iter()
                    .fold(menu, |menu, f| {
                        let t = this.clone();
                        menu.item(
                            PopupMenuItem::new(focus_label(f))
                                .checked(f == focus)
                                .on_click(move |_, _, cx| {
                                    let _ = t.update(cx, |s, cx| {
                                        if let Some(e) =
                                            s.forms.rules.as_mut().and_then(|f| f.edit.as_mut())
                                        {
                                            e.focus = f;
                                        }
                                        cx.notify();
                                    });
                                }),
                        )
                    })
            });
        // a bad pattern shows here while typing, saving refuses it too. The check is
        // kept until a text changes
        let texts: Vec<String> = [
            &e.sender_contains,
            &e.subject_contains,
            &e.body_contains,
            &e.recipient_contains,
        ]
        .into_iter()
        .map(|x| x.read(cx).value().to_string())
        .collect();
        let rx = local && e.regex;
        // with regex a comma is part of the pattern, not a split
        let comma_hint = (rx && texts.iter().any(|t| t.contains(',')))
            .then_some("With regex the whole field is one pattern, use | for or");
        let regex_error = rx.then(|| e.pattern_check.error(texts)).flatten();
        // a refused save, not shown twice when the live check says the same
        let save_error = e.inline_error(cx).filter(|why| Some(why) != regex_error.as_ref());
        // with regex there is no comma split, so the top line should not tell it
        let how = if rx {
            "When all filled in fields match (AND). Each contains field is one regex pattern."
        } else {
            "When all filled in fields match (AND). Inside one field, any of the comma separated values is enough (OR)."
        };
        let this = cx.entity().downgrade();
        let me = e.me;
        let me_menu = Button::new("rule-me")
            .label(me.label())
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                SentMe::ALL.into_iter().fold(menu, |menu, m| {
                    let t = this.clone();
                    menu.item(PopupMenuItem::new(m.label()).checked(m == me).on_click(
                        move |_, _, cx| {
                            let _ = t.update(cx, |s, cx| {
                                if let Some(e) =
                                    s.forms.rules.as_mut().and_then(|f| f.edit.as_mut())
                                {
                                    e.me = m;
                                }
                                cx.notify();
                            });
                        },
                    ))
                })
            });
        v_flex()
            .gap_1()
            .p_4()
            .border_1()
            .border_color(p.accent)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(if e.id.is_empty() {
                        "New rule"
                    } else {
                        "Edit rule"
                    }),
            )
            .child(field("Name", &e.name))
            .child(ui::caption(how, p))
            .child(address("From", RuleAddress::From, cx))
            .child(field("Sender contains", &e.sender_contains))
            .child(address("Sent to", RuleAddress::SentTo, cx))
            .child(field("To or Cc contains", &e.recipient_contains))
            .child(ui::row("I'm in", None, me_menu, p))
            .child(field("Subject contains", &e.subject_contains))
            .child(field("Body contains", &e.body_contains))
            .when(local, |d| {
                d.child(field("Bigger than (KB)", &e.size_over))
                    .child(field("Smaller than (KB)", &e.size_under))
                    .child(flag(
                        "rule-regex",
                        "Treat the 'contains' fields as regex (one pattern per field, use | for or)",
                        e.regex,
                        |e| e.regex = !e.regex,
                        cx,
                    ))
                    .children(comma_hint.map(|h| ui::caption(h, p)))
                    .children(regex_error.map(|why| ui::caption(why, p).text_color(p.danger)))
                    .children(save_error.map(|why| ui::caption(why, p).text_color(p.danger)))
            })
            // same as the rows above: name left, control at the right edge
            .child(ui::row("Then", None, move_menu, p))
            .child(
                v_flex()
                    .gap_1()
                    .child(flag(
                        "rule-read",
                        "Mark as read",
                        e.mark_read,
                        |e| e.mark_read = !e.mark_read,
                        cx,
                    ))
                    .child(flag(
                        "rule-imp",
                        if local { "Flag it" } else { "Set high importance" },
                        e.flag,
                        |e| e.flag = !e.flag,
                        cx,
                    ))
                    .child(flag(
                        "rule-delete",
                        if local { "Delete it (to Deleted Items)" } else { "Delete it" },
                        e.delete,
                        |e| e.delete = !e.delete,
                        cx,
                    ))
                    .child(flag(
                        "rule-stop",
                        "Stop processing more rules",
                        e.stop,
                        |e| e.stop = !e.stop,
                        cx,
                    )),
            )
            .when(local, |d| {
                d.child(field("Categories", &e.categories))
                    .child(ui::row("Focused Inbox", None, focus_menu, p))
            })
            // forwarding needs the server, a local rule does not send mail
            .when(!local, |d| d.child(address("Forward to", RuleAddress::ForwardTo, cx)))
            // on or off is about the whole rule, not one of the actions
            .child(
                ui::toggle_row(
                    "rule-on",
                    "Enabled",
                    Some("Off keeps the rule but it does not run"),
                    e.enabled,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(e) = this.forms.rules.as_mut().and_then(|f| f.edit.as_mut()) {
                        e.enabled = !e.enabled;
                    }
                    cx.notify();
                })),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("rule-save")
                            .label("Save rule")
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_rule(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rule-cancel")
                            .label("Cancel")
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(f) = this.forms.rules.as_mut() {
                                    f.edit = None;
                                }
                                cx.notify();
                            })),
                    ),
            )
    }
}

impl Shell {
    /// The suggestions under an address field of the rule editor.
    fn rule_suggestion_list(&self, list: &[String], p: &Palette, cx: &mut Context<Self>) -> Div {
        let hover = p.selected;
        list.iter().enumerate().fold(
            v_flex().border_1().border_color(p.border).bg(p.raised),
            |out, (i, s)| {
                let pick = s.clone();
                out.child(
                    div()
                        .id(("rule-suggestion", i))
                        .px_3()
                        .py_1()
                        .text_sm()
                        .cursor_pointer()
                        .hover(move |st| st.bg(hover))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.rule_pick(&pick, window, cx);
                            }),
                        )
                        .child(SharedString::from(s.clone())),
                )
            },
        )
    }

    /// "For all accounts" or the names of the ones a signature or template is for.
    pub(super) fn snippet_for_text(&self, accounts: &[String]) -> String {
        if accounts.is_empty() || self.ordered_accounts().len() < 2 {
            return "For all accounts".into();
        }
        let names: Vec<String> = accounts.iter().map(|a| self.account_name(a)).collect();
        format!("For {}", names.join(", "))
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
                .child("Per account"),
        );
        for (i, id) in ids.into_iter().enumerate() {
            let own = m.signature_defaults.iter().find(|d| d.account == id);
            let choices: Vec<String> = m.signatures_for(&id).into_iter().map(|s| s.name).collect();
            let mut row = h_flex().gap_3().items_center().child(
                div()
                    .w(gpui::px(260.))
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
                    if reply { "Replies" } else { "New mail" },
                    current.clone().unwrap_or_else(|| "general".into())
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
                                    name.clone().unwrap_or_else(|| "Use the general one".into());
                                let on = name == current;
                                menu = menu.item(PopupMenuItem::new(shown).checked(on).on_click(
                                    move |_, _, cx| {
                                        let (acct, name) = (acct.clone(), name.clone());
                                        let _ = t.update(cx, |s, cx| {
                                            s.update_settings(
                                                move |st| {
                                                    set_account_signature(st, acct, reply, name)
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
            "An account without its own choice uses the general one (For new mail / For replies above).",
            p,
        ))
    }
}

/// Set (or clear with None) the signature of one account for new mail or replies.
fn set_account_signature(
    st: &mut settings::Settings,
    account: String,
    reply: bool,
    name: Option<String>,
) {
    let list = &mut st.mail.signature_defaults;
    let i = match list.iter().position(|d| d.account == account) {
        Some(i) => i,
        None => {
            list.push(settings::SignatureDefault {
                account,
                ..Default::default()
            });
            list.len() - 1
        }
    };
    if reply {
        list[i].reply = name;
    } else {
        list[i].new = name;
    }
    // nothing set any more: the line goes
    if list[i].new.is_none() && list[i].reply.is_none() {
        list.remove(i);
    }
}
