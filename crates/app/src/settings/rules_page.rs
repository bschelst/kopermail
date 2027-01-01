// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Rules: the inbox rules and the editor for one rule.

use lang::tr;
use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::mailbox::SentMe;

use crate::mailbox_ui::RuleAddress;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// the text fields of a rule, at the right edge like every settings row
const RULE_FIELD_W: f32 = 480.;

/// Where my address is in the mail, for the screen.
fn me_name(me: mail::mailbox::SentMe) -> &'static str {
    use mail::mailbox::SentMe;
    match me {
        SentMe::Any => tr!("Anywhere"),
        SentMe::To => tr!("To"),
        SentMe::Cc => tr!("Cc"),
        SentMe::ToOrCc => tr!("To or Cc"),
        SentMe::OnlyMe => tr!("Only me"),
    }
}

impl Shell {
    pub(super) fn page_rules(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let local = self.forms.rules.as_ref().is_some_and(|f| f.local);
        let mut page = v_flex()
            .gap_2()
            .child(ui::heading(tr!("Rules"), p))
            .child(self.account_picker_row(super::Section::Rules, false, p, cx))
            .child(ui::caption(
                if local {
                    tr!("These rules run in Kopermail, only while it is open. They sort new mail in the Inbox, in this order.")
                } else {
                    tr!("Inbox rules run on the server. Rules with parts this app does not know are shown, but only Microsoft 365 on the web can change them.")
                },
                p,
            ));
        let Some(form) = &self.forms.rules else {
            return page.child(ui::caption(tr!("Loading..."), p));
        };
        if !form.loaded && !self.demo && !local {
            page = page.child(ui::caption(
                if matches!(self.session, outlook_core::SessionState::Ready { .. }) {
                    tr!("Loading...")
                } else {
                    tr!("Sign in to see and change these")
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
                    .when(!form.list.is_empty(), |d| {
                        d.child(
                            Button::new("rule-run")
                                .label(tr!("Run rules now"))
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
                            .label(tr!("New rule"))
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
                what.push(tr!("from {who}", who = r.from.join(", ")));
            }
            if !r.sender_contains.is_empty() {
                what.push(tr!("sender has {words}", words = r.sender_contains.join(", ")));
            }
            if !r.subject_contains.is_empty() {
                what.push(tr!("subject has {words}", words = r.subject_contains.join(", ")));
            }
            if !r.body_contains.is_empty() {
                what.push(tr!("body has {words}", words = r.body_contains.join(", ")));
            }
            if !r.sent_to.is_empty() {
                what.push(tr!("sent to {who}", who = r.sent_to.join(", ")));
            }
            if !r.recipient_contains.is_empty() {
                what.push(tr!("to or cc has {words}", words = r.recipient_contains.join(", ")));
            }
            if r.me != mail::mailbox::SentMe::Any {
                what.push(tr!("I'm in {field}", field = me_name(r.me)));
            }
            if let Some(n) = r.size_over_kb {
                what.push(tr!("bigger than {n} KB", n = n));
            }
            if let Some(n) = r.size_under_kb {
                what.push(tr!("smaller than {n} KB", n = n));
            }
            if r.regex {
                what.push("(regex)".into());
            }
            let target = r.move_to.as_ref().map(|f| {
                self.folders
                    .iter()
                    .find(|x| &x.id == f)
                    .map_or(tr!("a folder").to_string(), |x| x.name.clone())
            });
            let mut does = Vec::new();
            if let Some(t) = target {
                does.push(tr!("move to {folder}", folder = t));
            }
            if r.delete {
                does.push(tr!("delete").into());
            }
            if r.mark_read {
                does.push(tr!("mark read").into());
            }
            if r.flag {
                does.push(if local { tr!("flag") } else { tr!("high importance") }.into());
            }
            if !r.categories.is_empty() {
                does.push(tr!("category {names}", names = r.categories.join(", ")));
            }
            match r.focus {
                Some(true) => does.push(tr!("to Focused").into()),
                Some(false) => does.push(tr!("to Other").into()),
                None => {}
            }
            if r.stop && local {
                does.push(tr!("stop").into());
            }
            if !r.forward_to.is_empty() {
                does.push(tr!("forward to {who}", who = r.forward_to.join(", ")));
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
                                    tr!("When {what}: {does}", what = what.join(tr!(" and ")), does = does.join(", ")),
                                    p,
                                ))
                                .when(r.complex, |d| {
                                    d.child(ui::caption(
                                        tr!("Has more conditions, edit it in Microsoft 365 on the web"),
                                        p,
                                    ))
                                }),
                        )
                        // a server rule runs here too, not one with parts this app
                        // does not know
                        .when(enabled && (local || !r.complex), |d| {
                            let id = r.id.clone();
                            d.child(ui::button(("rule-run-one", i), tr!("Run now"), false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.ask_run_rules_in(None, Some(id.clone()), cx);
                                    cx.notify();
                                }),
                            ))
                        })
                        // the first one can not go up, greyed it keeps the others in their column
                        .when(local, |d| {
                            let id = r.id.clone();
                            d.child(
                                ui::button(("rule-up", i), tr!("Up"), false)
                                    .disabled(i == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.move_local_rule_up(id.clone(), cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(!r.complex, |d| {
                            d.child(ui::button(("rule-edit", i), tr!("Edit"), false).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.edit_rule(Some(rule.clone()), window, cx);
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(ui::danger_button(("rule-del", i), tr!("Delete")).on_click(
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
        let move_menu = self.rule_folder_menu(e, cx);
        // a dropdown starts at the left of the field column, like the text fields, not
        // at the right edge of the row
        let pick = |label: &'static str, menu: gpui::AnyElement| {
            ui::row(
                label,
                None,
                div().w(crate::theme::spx(RULE_FIELD_W)).max_w_full().child(menu),
                p,
            )
        };
        let field =
            |label: &'static str, input: &gpui::Entity<gpui_kit::component::input::InputState>| {
                ui::row(
                    label,
                    None,
                    // wider: at 360 half of the row was empty next to a short field
                    div()
                        .w(crate::theme::spx(RULE_FIELD_W))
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
                    .w(crate::theme::spx(RULE_FIELD_W))
                    .max_w_full()
                    .child(Input::new(e.address_field(f)).small())
                    .children(list),
                p,
            )
        };
        let local = self.forms.rules.as_ref().is_some_and(|f| f.local);
        let focus = e.focus;
        let focus_label = |f: Option<bool>| match f {
            None => tr!("Leave Focused or Other"),
            Some(true) => tr!("Move to Focused"),
            Some(false) => tr!("Move to Other"),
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
            .then_some(tr!("With regex the whole field is one pattern, use | for or"));
        let regex_error = rx.then(|| e.pattern_check.error(texts)).flatten();
        // a refused save, not shown twice when the live check says the same
        let save_error = e.inline_error(cx).filter(|why| Some(why) != regex_error.as_ref());
        // with regex there is no comma split, so the top line should not tell it
        let how = if rx {
            tr!("When all filled in fields match (AND). Each contains field is one regex pattern.")
        } else {
            tr!("When all filled in fields match (AND). Inside one field, any of the comma separated values is enough (OR).")
        };
        let this = cx.entity().downgrade();
        let me = e.me;
        let me_menu = Button::new("rule-me")
            .label(me_name(me))
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                SentMe::ALL.into_iter().fold(menu, |menu, m| {
                    let t = this.clone();
                    menu.item(PopupMenuItem::new(me_name(m)).checked(m == me).on_click(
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
            .border_color(p.border)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(if e.id.is_empty() {
                        tr!("New rule")
                    } else {
                        tr!("Edit rule")
                    }),
            )
            .child(field(tr!("Name"), &e.name))
            .child(ui::caption(how, p))
            .child(address(tr!("From"), RuleAddress::From, cx))
            .child(field(tr!("Sender contains"), &e.sender_contains))
            .child(address(tr!("Sent to"), RuleAddress::SentTo, cx))
            .child(field(tr!("To or Cc contains"), &e.recipient_contains))
            .child(pick(tr!("I'm in"), me_menu.into_any_element()))
            .child(field(tr!("Subject contains"), &e.subject_contains))
            .child(field(tr!("Body contains"), &e.body_contains))
            .when(local, |d| {
                d.child(field(tr!("Bigger than (KB)"), &e.size_over))
                    .child(field(tr!("Smaller than (KB)"), &e.size_under))
                    .child(flag(
                        "rule-regex",
                        tr!("Treat the 'contains' fields as regex (one pattern per field, use | for or)"),
                        e.regex,
                        |e| e.regex = !e.regex,
                        cx,
                    ))
                    .children(comma_hint.map(|h| ui::caption(h, p)))
                    .children(regex_error.map(|why| ui::caption(why, p).text_color(p.danger)))
                    .children(save_error.map(|why| ui::caption(why, p).text_color(p.danger)))
            })
            .child(pick(tr!("Then"), move_menu))
            .when(e.naming_folder, |d| d.child(self.rule_new_folder_row(e, p, cx)))
            .child(
                v_flex()
                    .gap_1()
                    .child(flag(
                        "rule-read",
                        tr!("Mark as read"),
                        e.mark_read,
                        |e| e.mark_read = !e.mark_read,
                        cx,
                    ))
                    .child(flag(
                        "rule-imp",
                        if local { tr!("Flag it") } else { tr!("Set high importance") },
                        e.flag,
                        |e| e.flag = !e.flag,
                        cx,
                    ))
                    .child(flag(
                        "rule-delete",
                        if local { tr!("Delete it (to Deleted Items)") } else { tr!("Delete it") },
                        e.delete,
                        |e| e.delete = !e.delete,
                        cx,
                    ))
                    .child(flag(
                        "rule-stop",
                        tr!("Stop processing more rules"),
                        e.stop,
                        |e| e.stop = !e.stop,
                        cx,
                    )),
            )
            .when(local, |d| {
                d.child(field(tr!("Categories"), &e.categories))
                    .child(pick(tr!("Focused Inbox"), focus_menu.into_any_element()))
            })
            // forwarding needs the server, a local rule does not send mail
            .when(!local, |d| d.child(address(tr!("Forward to"), RuleAddress::ForwardTo, cx)))
            // on or off is about the whole rule, not one of the actions
            .child(
                ui::toggle_row(
                    "rule-on",
                    tr!("Enabled"),
                    Some(tr!("Off keeps the rule but it does not run")),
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
                            .label(tr!("Save rule"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_rule(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rule-cancel")
                            .label(tr!("Cancel"))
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
}
