// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The templates part of Settings > Signatures & templates: the list per kind (new
//! mail, reply, forward), the default ones per account, and the kind and signature
//! pickers of the template editor.

use lang::{tk, tr, trn};
use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use settings::TemplateKind;

use super::mail_pages::snippet_preview;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// the most quotes kept, so the box and the settings file do not grow without end
const MAX_QUOTES: usize = 200;
/// the longest a single quote may be
const MAX_QUOTE_LEN: usize = 500;

/// One cleaned quote: no control characters and no angle brackets (so a quote can not
/// carry html into a mail), trimmed and cut to MAX_QUOTE_LEN.
fn clean_quote(line: &str) -> String {
    line.chars()
        .filter(|c| !c.is_control() && *c != '<' && *c != '>')
        .take(MAX_QUOTE_LEN)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The quote list as it is kept: one cleaned quote per line, no empty lines, at most
/// MAX_QUOTES of them.
fn tidy_quotes(text: &str) -> String {
    text.lines()
        .map(clean_quote)
        .filter(|l| !l.is_empty())
        .take(MAX_QUOTES)
        .collect::<Vec<_>>()
        .join("\n")
}

/// shown for None in the dropdowns
const NO_TEMPLATE: &str = tk!("No template");
const LIKE_ALL: &str = tk!("Same as all");
/// the columns of the default templates table
const ACCOUNT_COL_W: f32 = 170.;
const PICK_COL_W: f32 = 158.;
/// the dropdowns with templates or signatures scroll above this
const MENU_MAX_H: f32 = 320.;

fn kind_title(k: TemplateKind) -> &'static str {
    match k {
        TemplateKind::New => tr!("Templates for new mail"),
        TemplateKind::Reply => tr!("Templates for replies (and reply all)"),
        TemplateKind::Forward => tr!("Templates for forwards"),
    }
}

/// The text of the default box in the editor, after the kind.
pub(super) fn start_every(k: TemplateKind) -> &'static str {
    match k {
        TemplateKind::New => tr!("Start every new mail with it"),
        TemplateKind::Reply => tr!("Start every reply with it"),
        TemplateKind::Forward => tr!("Start every forward with it"),
    }
}

/// Set (or clear with None) the default template of one account ("" = all accounts).
fn set_account_template(
    st: &mut settings::Settings,
    account: String,
    kind: TemplateKind,
    name: Option<String>,
) {
    st.mail.set_template_default(&account, kind, name);
}

impl Shell {
    /// The quotes field of {{KM_Cookie}}, filled with what is saved.
    pub(crate) fn open_quotes(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let saved = self.settings.mail.cookies.clone();
        let area = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .placeholder(tr!("One quote per line, {{KM_Cookie}} picks one at random"))
        });
        area.update(cx, |st, cx| st.set_value(saved, window, cx));
        self.quotes_area = Some(area);
    }

    pub(crate) fn save_quotes(&mut self, cx: &mut Context<Self>) {
        let Some(area) = &self.quotes_area else {
            return;
        };
        // empty lines and spaces around a quote count not, the list stays tidy
        let text = tidy_quotes(&area.read(cx).value());
        let n = text.lines().count();
        self.update_settings(move |st| st.mail.cookies = text, cx);
        let note = match n {
            0 => tr!("Quotes cleared").to_owned(),
            n => trn!(n, "{n} quote saved", "{n} quotes saved"),
        };
        self.quotes_note = Some(note.clone());
        self.notice = Some(note);
        cx.notify();
    }

    /// "Your quotes" for {{KM_Cookie}}, one per line.
    pub(super) fn quotes_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(area) = &self.quotes_area else {
            return div();
        };
        v_flex()
            .gap_2()
            .child(ui::section_title(tr!("Your quotes"), p))
            .child(ui::caption(
                tr!("One quote per line, up to 200. {{KM_Cookie}} in a template or signature \
                 puts a random one of them in."),
                p,
            ))
            .child(gpui_kit::component::input::Textarea::new(area))
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_3()
                    // echo the "N quotes saved" notice here: the status bar that normally
                    // shows it sits behind the settings overlay
                    .children(
                        self.notice
                            .clone()
                            .filter(|n| self.quotes_note.as_ref() == Some(n))
                            .map(|n| {
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(SharedString::from(n))
                            }),
                    )
                    .child(
                        Button::new("quotes-save")
                            .label(tr!("Save quotes"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_quotes(cx))),
                    ),
            )
    }

    pub(super) fn templates_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mail;
        let mut out = v_flex()
            .gap_2()
            .child(ui::section_title(tr!("Templates"), p));
        if m.templates.is_empty() {
            return out.child(ui::caption(tr!("None yet."), p));
        }
        for kind in TemplateKind::ALL {
            out = out.child(
                div()
                    .pt_2()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(kind_title(kind)),
            );
            let mut any = false;
            for (i, t) in m
                .templates
                .iter()
                .enumerate()
                .filter(|(_, t)| t.kind == kind)
            {
                any = true;
                out = out.child(self.template_row(i, t, p, cx));
            }
            if !any {
                out = out.child(ui::caption(tr!("None of this kind."), p));
            }
        }
        out.child(self.template_defaults(p, cx))
    }

    fn template_row(
        &self,
        i: usize,
        t: &settings::Template,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = t.name.clone();
        let sig = match &t.signature {
            Some(s) => tr!("Signature: {name}", name = s),
            None => tr!("Signature of the account").to_owned(),
        };
        h_flex()
            .gap_3()
            .p_3()
            .border_1()
            .border_color(p.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(SharedString::from(name.clone())),
                    )
                    .child(ui::caption(snippet_preview(&t.body), p))
                    .child(ui::caption(
                        format!("{}. {sig}", self.snippet_for_text(&t.accounts)),
                        p,
                    )),
            )
            .child({
                let n = name.clone();
                ui::button(("tpl-edit", i), tr!("Edit"), false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.edit_snippet(super::SnippetKind::Template, Some(n.clone()), window, cx)
                    },
                ))
            })
            .child(
                ui::danger_button(("tpl-del", i), tr!("Delete")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let n = name.clone();
                        this.update_settings(
                            move |st| st.mail.templates.retain(|t| t.name != n),
                            cx,
                        )
                    },
                )),
            )
    }

    /// The template each kind of mail starts with: for all accounts, and per account
    /// when there are more of them.
    fn template_defaults(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut ids = vec![String::new()];
        let accounts = self.ordered_accounts();
        if accounts.len() > 1 {
            ids.extend(accounts);
        }
        // a table: one line per account, a column per kind, the kind only in the head
        // (before it was "New mail: ..." on every button and the rows wrapped)
        let head = |text: &'static str, w: f32| {
            div()
                .w(gpui::px(w))
                .flex_none()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(text)
        };
        let mut head_row = h_flex()
            .gap_3()
            .py_1()
            .border_b_1()
            .border_color(p.border)
            .child(head(tr!("Account"), ACCOUNT_COL_W));
        for kind in TemplateKind::ALL {
            head_row = head_row.child(head(kind.label(), PICK_COL_W));
        }
        let mut table = v_flex()
            .border_1()
            .border_color(p.border)
            .px_3()
            .child(head_row);
        for (i, id) in ids.into_iter().enumerate() {
            let all = id.is_empty();
            let shown = if all {
                tr!("All accounts").to_owned()
            } else {
                self.account_name(&id)
            };
            let mut row = h_flex()
                .gap_3()
                .py_1p5()
                .items_center()
                .when(i > 0, |r| r.border_t_1().border_color(p.border))
                .child(
                    div()
                        .w(crate::theme::spx(ACCOUNT_COL_W))
                        .flex_none()
                        .truncate()
                        .when(all, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                        .child(shown),
                );
            for (k, kind) in TemplateKind::ALL.into_iter().enumerate() {
                row = row.child(
                    div()
                        .w(crate::theme::spx(PICK_COL_W))
                        .flex_none()
                        .overflow_hidden()
                        .child(self.default_pick(i * 3 + k, &id, kind, cx)),
                );
            }
            table = table.child(row);
        }
        v_flex()
            .gap_2()
            .child(
                div()
                    .pt_4()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Default templates")),
            )
            .child(table)
            .child(ui::caption(
                tr!("A new mail, reply or forward starts with it, filled in. In the mail window the \
             Templates menu swaps it for another one. An account without its own choice \
             uses the one of all accounts."),
                p,
            ))
    }

    fn default_pick(
        &self,
        ix: usize,
        account: &str,
        kind: TemplateKind,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let m = &self.settings.mail;
        let all = account.is_empty();
        let current = m
            .template_defaults
            .iter()
            .find(|d| d.account == account)
            .and_then(|d| d.get(kind).cloned());
        let shown = match current.as_deref() {
            None if all => lang::text(NO_TEMPLATE),
            None => lang::text(LIKE_ALL),
            Some("") => lang::text(NO_TEMPLATE),
            Some(n) => n,
        };
        let names: Vec<String> = m
            .templates
            .iter()
            .filter(|t| t.kind == kind && (all || settings::snippet_for(&t.accounts, account)))
            .map(|t| t.name.clone())
            .collect();
        // all accounts: None is "no template". One account: None follows all accounts
        let mut options: Vec<(String, Option<String>)> = Vec::new();
        if all {
            options.push((lang::text(NO_TEMPLATE).into(), None));
        } else {
            options.push((lang::text(LIKE_ALL).into(), None));
            options.push((lang::text(NO_TEMPLATE).into(), Some(String::new())));
        }
        options.extend(names.into_iter().map(|n| (n.clone(), Some(n))));
        let this = cx.entity().downgrade();
        let acct = account.to_owned();
        Button::new(("tpl-default", ix))
            .outline()
            .label(shown.to_owned())
            .small()
            .w_full()
            .tooltip(shown.to_owned())
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                // many templates: the list gets a max height and scrolls
                let mut menu = menu.max_h(gpui::px(MENU_MAX_H)).scrollable(true);
                for (label, value) in options.iter().cloned() {
                    let (t, acct) = (this.clone(), acct.clone());
                    let on = value == current;
                    menu = menu.item(PopupMenuItem::new(label).checked(on).on_click(
                        move |_, _, cx| {
                            let (acct, value) = (acct.clone(), value.clone());
                            let _ = t.update(cx, |s, cx| {
                                s.update_settings(
                                    move |st| set_account_template(st, acct, kind, value),
                                    cx,
                                )
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    /// Kind and signature of the template that is being edited.
    pub(super) fn template_options(&self, cx: &mut Context<Self>) -> Div {
        let Some(e) = self.snippet_edit.as_ref() else {
            return div();
        };
        let this = cx.entity().downgrade();
        let kind_now = e.tkind;
        let kind_pick = {
            let this = this.clone();
            Button::new("tpl-kind")
                .outline()
                .small()
                .label(tr!("Used for: {what}", what = kind_now.label()))
                .dropdown_caret(true)
                .dropdown_menu(move |mut menu, _, _| {
                    for k in TemplateKind::ALL {
                        let t = this.clone();
                        menu = menu.item(
                            PopupMenuItem::new(k.label())
                                .checked(k == kind_now)
                                .on_click(move |_, _, cx| {
                                    let _ = t.update(cx, |s, cx| {
                                        let has = s.settings.mail.kind_has_default(k);
                                        if let Some(e) = s.snippet_edit.as_mut() {
                                            e.tkind = k;
                                            // a new one not clicked yet: on when that kind has none
                                            if e.original.is_none() && !e.tdefault_touched {
                                                e.tdefault = !has;
                                            }
                                        }
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                })
        };
        let sig_now = e.tsig.clone();
        let sigs: Vec<String> = self
            .settings
            .mail
            .signatures
            .iter()
            .map(|s| s.name.clone())
            .collect();
        let sig_label = tr!(
            "Signature: {name}",
            name = sig_now.as_deref().unwrap_or(tr!("of the account"))
        );
        let sig_pick = Button::new("tpl-sig")
            .outline()
            .small()
            .max_w(crate::theme::spx(260.))
            .label(sig_label)
            .tooltip(tr!("Its signature goes in place of the one of the account"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.max_h(gpui::px(MENU_MAX_H)).scrollable(true);
                let options = std::iter::once(None).chain(sigs.iter().cloned().map(Some));
                for name in options {
                    let t = this.clone();
                    let label = name
                        .clone()
                        .unwrap_or_else(|| tr!("The one of the account").into());
                    let on = name == sig_now;
                    menu = menu.item(PopupMenuItem::new(label).checked(on).on_click(
                        move |_, _, cx| {
                            let name = name.clone();
                            let _ = t.update(cx, |s, cx| {
                                if let Some(e) = s.snippet_edit.as_mut() {
                                    e.tsig = name;
                                }
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        let default_box = gpui_kit::component::checkbox::Checkbox::new("tpl-default-box")
            .label(start_every(kind_now))
            .checked(e.tdefault)
            .tooltip(tr!("Then it is the default in the table below, for the accounts it is for"))
            .on_click(cx.listener(|this, on: &bool, _, cx| {
                if let Some(e) = this.snippet_edit.as_mut() {
                    e.tdefault = *on;
                    e.tdefault_touched = true;
                }
                cx.notify();
            }));
        h_flex()
            .gap_3()
            .items_center()
            .flex_wrap()
            .child(kind_pick)
            .child(default_box)
            .child(sig_pick)
    }
}

#[cfg(test)]
mod tests {
    use super::tidy_quotes;

    #[test]
    fn quotes_lose_empty_lines_and_spaces() {
        assert_eq!(
            tidy_quotes("  Carpe diem \n\n\r\nLess is more\n"),
            "Carpe diem\nLess is more"
        );
        assert_eq!(tidy_quotes(" \n "), "");
    }
}
