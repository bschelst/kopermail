// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Colour rules: mails that fit get their sender and subject in a colour
//! in the message list, like the conditional formatting of outlook.

use lang::tr;
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use settings::{ColourRule, RuleColour, colour_rule_words};

use crate::colour_rules::hsla_of;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

const SWATCH: f32 = 26.;
const DOT: f32 = 12.;

/// The open editor of one rule. A new rule has a new id, saving puts it at the end.
pub(crate) struct ColourEdit {
    id: String,
    name: Entity<InputState>,
    from: Entity<InputState>,
    sender: Entity<InputState>,
    subject: Entity<InputState>,
    to: Entity<InputState>,
    colour: RuleColour,
    account: Option<String>,
    unread_only: bool,
    important_only: bool,
    error: Option<&'static str>,
}

fn field(window: &mut Window, cx: &mut gpui::App, ph: &str, value: &str) -> Entity<InputState> {
    let ph = ph.to_owned();
    let value = value.to_owned();
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(ph);
        if !value.is_empty() {
            s.set_value(value, window, cx);
        }
        s
    })
}

fn new_id() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("c{t:x}")
}

/// one line of what the rule looks at, for the list
fn summary(r: &ColourRule, account: Option<String>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let list = |l: &[String]| l.join(", ");
    if !r.from.is_empty() {
        parts.push(tr!("From {words}", words = list(&r.from)));
    }
    if !r.sender_contains.is_empty() {
        parts.push(tr!("Sender has {words}", words = list(&r.sender_contains)));
    }
    if !r.subject_contains.is_empty() {
        parts.push(tr!("Subject has {words}", words = list(&r.subject_contains)));
    }
    if !r.recipient_contains.is_empty() {
        parts.push(tr!("To has {words}", words = list(&r.recipient_contains)));
    }
    if r.unread_only {
        parts.push(tr!("only unread").into());
    }
    if r.important_only {
        parts.push(tr!("only high importance").into());
    }
    parts.push(account.unwrap_or_else(|| tr!("all accounts").into()));
    ui::middle_ellipsis(&parts.join(" · "), 160)
}

impl Shell {
    pub(super) fn open_colour_rules(&mut self, cx: &mut Context<Self>) {
        self.colour_edit = None;
        cx.notify();
    }

    /// The editor for a rule, a new one when `id` is None. `from` fills the sender
    /// address of a new rule, for "Colour mails from this sender".
    pub(crate) fn edit_colour_rule(
        &mut self,
        id: Option<&str>,
        from: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = id.and_then(|id| {
            self.settings
                .mail
                .colour_rules
                .iter()
                .find(|r| r.id == id)
                .cloned()
        });
        let r = old.unwrap_or_else(|| ColourRule {
            id: new_id(),
            enabled: true,
            from: from.map(|f| vec![f.to_owned()]).unwrap_or_default(),
            ..Default::default()
        });
        let join = |l: &[String]| l.join(", ");
        self.colour_edit = Some(ColourEdit {
            id: r.id.clone(),
            name: field(window, cx, tr!("Name, like Boss or Invoices"), &r.name),
            from: field(window, cx, "ana@example.com, bob@example.com", &join(&r.from)),
            sender: field(window, cx, tr!("Words in the sender name or address"), &join(&r.sender_contains)),
            subject: field(window, cx, tr!("Words in the subject"), &join(&r.subject_contains)),
            to: field(window, cx, tr!("Words in the To names or addresses"), &join(&r.recipient_contains)),
            colour: r.colour,
            account: r.account.clone(),
            unread_only: r.unread_only,
            important_only: r.important_only,
            error: None,
        });
        cx.notify();
    }

    /// right click > Colour mails from this sender: the editor with its address in
    pub(crate) fn colour_rule_from_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            self.notice = Some(tr!("Open a mail first").into());
            cx.notify();
            return;
        };
        let from = mail::bare_address(&m.from_address)
            .or_else(|| mail::bare_address(&m.from))
            .map(str::to_ascii_lowercase);
        self.open_section(super::Section::ColourRules, window, cx);
        self.edit_colour_rule(None, from.as_deref(), window, cx);
        if let (Some(e), false) = (self.colour_edit.as_ref(), m.from.is_empty()) {
            let name = m.from.clone();
            e.name.update(cx, |s, cx| s.set_value(name, window, cx));
        }
    }

    fn save_colour_rule(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.colour_edit else {
            return;
        };
        let words = |s: &Entity<InputState>| colour_rule_words(&s.read(cx).value());
        let name = e.name.read(cx).value().trim().to_owned();
        let rule = ColourRule {
            id: e.id.clone(),
            name: if name.is_empty() { tr!("Colour rule").into() } else { name },
            enabled: true,
            account: e.account.clone(),
            colour: e.colour,
            from: words(&e.from),
            sender_contains: words(&e.sender),
            subject_contains: words(&e.subject),
            recipient_contains: words(&e.to),
            unread_only: e.unread_only,
            important_only: e.important_only,
        };
        if !rule.has_condition() {
            if let Some(e) = self.colour_edit.as_mut() {
                e.error = Some(tr!("Fill in at least one condition, else every mail gets the colour."));
            }
            cx.notify();
            return;
        }
        if !rule.from.is_empty() && rule.from.iter().any(|a| !a.contains('@')) {
            if let Some(e) = self.colour_edit.as_mut() {
                e.error = Some(tr!("From takes whole addresses, use Sender has for a part of it."));
            }
            cx.notify();
            return;
        }
        let name = rule.name.clone();
        self.update_settings(
            move |st| {
                let list = &mut st.mail.colour_rules;
                match list.iter_mut().find(|r| r.id == rule.id) {
                    // the on/off of the list stays as it was
                    Some(r) => *r = ColourRule { enabled: r.enabled, ..rule },
                    None => list.push(rule),
                }
            },
            cx,
        );
        self.colour_edit = None;
        self.notice = Some(tr!("Colour rule \"{name}\" saved", name = name));
        cx.notify();
    }

    fn change_colour_rules(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Vec<ColourRule>)) {
        self.update_settings(move |st| change(&mut st.mail.colour_rules), cx);
        cx.notify();
    }

    pub(super) fn page_colour_rules(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let rules = &self.settings.mail.colour_rules;
        let mut page = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .max_w(crate::theme::spx(680.))
                            .gap_1()
                            .child(ui::heading(tr!("Colour rules"), p).pb_0())
                            .child(ui::caption(
                                tr!("Mails that fit a rule get their sender and subject in its \
                                 colour in the message list, also in All inboxes. The first \
                                 rule that fits wins. Only the look changes, the mail stays \
                                 where it is."),
                                p,
                            )),
                    )
                    .when(self.colour_edit.is_none(), |d| {
                        d.child(div().flex_none().child(
                            Button::new("colour-new")
                                .label(tr!("New rule"))
                                .icon(IconName::Plus)
                                .small()
                                .primary()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit_colour_rule(None, None, window, cx)
                                })),
                        ))
                    }),
            );
        if let Some(e) = &self.colour_edit {
            page = page.child(self.colour_editor(e, p, cx));
        }
        if rules.is_empty() && self.colour_edit.is_none() {
            return page.child(ui::empty_state(
                IconName::Palette,
                tr!("No colour rules yet. Make one for your manager, a customer or invoices, \
                 or right-click a mail and pick Colour mails from this sender."),
                p,
            ));
        }
        if rules.is_empty() {
            return page;
        }
        let n = rules.len();
        let mut list = v_flex().border_1().border_color(p.border).bg(p.surface);
        for (ix, r) in rules.iter().enumerate() {
            list = list.child(self.colour_rule_line(ix, n, r, p, cx));
        }
        page.child(list)
    }

    fn colour_rule_line(
        &self,
        ix: usize,
        n: usize,
        r: &ColourRule,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ink = hsla_of(r.colour, p.bg.l < 0.5);
        let account = r.account.as_deref().map(|a| self.account_name_short(a));
        let id = SharedString::from(r.id.clone());
        let (id_on, id_edit, id_del, id_up, id_down) =
            (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        let on = r.enabled;
        let raised = p.raised;
        h_flex()
            .id(("colour-rule", ix))
            .gap_3()
            .px_4()
            .py_3()
            .items_center()
            .when(ix > 0, |d| d.border_t_1().border_color(p.border))
            .hover(move |s| s.bg(raised))
            .when(!on, |d| d.opacity(0.55))
            .child(div().flex_none().size(px(DOT)).rounded_full().bg(ink))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(SharedString::from(r.name.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(p.muted)
                            .child(SharedString::from(summary(r, account))),
                    ),
            )
            .child(
                div()
                    .id(("colour-on", ix))
                    .flex_none()
                    .cursor_pointer()
                    .child(ui::switch(on, p))
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(if on { tr!("On") } else { tr!("Off") })
                            .build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id_on.clone();
                        this.change_colour_rules(cx, move |l| {
                            if let Some(r) = l.iter_mut().find(|r| *r.id == *id) {
                                r.enabled = !r.enabled;
                            }
                        });
                    })),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_0p5()
                    .child(
                        Button::new(("colour-up", ix))
                            .icon(IconName::ChevronUp)
                            .ghost()
                            .xsmall()
                            .tooltip(tr!("Higher, it wins over the ones below"))
                            .when(ix == 0, |b| b.invisible())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = id_up.clone();
                                this.change_colour_rules(cx, move |l| {
                                    if let Some(i) = l.iter().position(|r| *r.id == *id)
                                        && i > 0
                                    {
                                        l.swap(i, i - 1);
                                    }
                                });
                            })),
                    )
                    .child(
                        Button::new(("colour-down", ix))
                            .icon(IconName::ChevronDown)
                            .ghost()
                            .xsmall()
                            .tooltip(tr!("Lower"))
                            .when(ix + 1 >= n, |b| b.invisible())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = id_down.clone();
                                this.change_colour_rules(cx, move |l| {
                                    if let Some(i) = l.iter().position(|r| *r.id == *id)
                                        && i + 1 < l.len()
                                    {
                                        l.swap(i, i + 1);
                                    }
                                });
                            })),
                    )
                    .child(
                        Button::new(("colour-edit", ix))
                            .icon(IconName::Pencil)
                            .ghost()
                            .xsmall()
                            .tooltip(tr!("Edit"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_colour_rule(Some(&id_edit), None, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("colour-del", ix))
                            .icon(IconName::Trash)
                            .ghost()
                            .xsmall()
                            .tooltip(tr!("Remove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = id_del.clone();
                                if this.colour_edit.as_ref().is_some_and(|e| *e.id == *id) {
                                    this.colour_edit = None;
                                }
                                this.change_colour_rules(cx, move |l| l.retain(|r| *r.id != *id));
                            })),
                    ),
            )
    }

    fn colour_editor(&self, e: &ColourEdit, p: &Palette, cx: &mut Context<Self>) -> Div {
        let dark = p.bg.l < 0.5;
        let ink = hsla_of(e.colour, dark);
        let label = |t: &'static str| {
            div()
                .w(crate::theme::spx(130.))
                .flex_none()
                .pt(px(6.))
                .text_sm()
                .text_color(p.muted)
                .child(t)
        };
        let line = |t: &'static str, input: &Entity<InputState>| {
            h_flex()
                .items_start()
                .gap_3()
                .child(label(t))
                .child(div().flex_1().min_w_0().child(Input::new(input).small()))
        };
        // the colours as round swatches, the picked one with a ring
        let mut swatches = h_flex().gap_2().flex_wrap();
        for c in RuleColour::ALL {
            let picked = c == e.colour;
            let ring = if picked { p.text } else { gpui::transparent_black() };
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("swatch-{}", c.label())))
                    .size(px(SWATCH))
                    .rounded_full()
                    .border_2()
                    .border_color(ring)
                    .p(px(2.))
                    .cursor_pointer()
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(c.label()).build(w, cx)
                    })
                    .child(div().size_full().rounded_full().bg(hsla_of(c, dark)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(e) = this.colour_edit.as_mut() {
                            e.colour = c;
                        }
                        cx.notify();
                    })),
            );
        }
        // all accounts, or one of them
        let mut accounts = h_flex().gap_1().flex_wrap().child(
            ui::segment("colour-acct-all", tr!("All accounts"), p, e.account.is_none()).on_click(
                cx.listener(|this, _, _, cx| {
                    if let Some(e) = this.colour_edit.as_mut() {
                        e.account = None;
                    }
                    cx.notify();
                }),
            ),
        );
        for (i, a) in self.ordered_accounts().into_iter().enumerate() {
            let picked = e.account.as_deref() == Some(a.as_str());
            let name = self.account_name_short(&a);
            accounts = accounts.child(
                ui::segment(("colour-acct", i), name, p, picked).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(e) = this.colour_edit.as_mut() {
                            e.account = Some(a.clone());
                        }
                        cx.notify();
                    },
                )),
            );
        }
        // how a mail looks with it, on the real list colours
        let preview = v_flex()
            .gap_0p5()
            .px_3()
            .py_2()
            .bg(p.bg)
            .border_l_4()
            .border_color(ink)
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(ink)
                    .child(tr!("Dana Smit")),
            )
            .child(div().text_sm().text_color(ink).child(tr!("Quarterly numbers, please check")))
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("Hi, the numbers for this quarter are in the sheet...")),
            );
        v_flex()
            .gap_3()
            .p_4()
            .border_1()
            .border_color(p.accent)
            .bg(p.surface)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(if self.settings.mail.colour_rules.iter().any(|r| r.id == e.id) {
                        tr!("Edit colour rule")
                    } else {
                        tr!("New colour rule")
                    }),
            )
            .child(line(tr!("Name"), &e.name))
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(label(tr!("Colour")))
                    .child(
                        h_flex()
                            .flex_1()
                            .gap_4()
                            .items_center()
                            .flex_wrap()
                            .child(swatches)
                            .child(div().w(crate::theme::spx(260.)).child(preview)),
                    ),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(label(tr!("Account")))
                    .child(div().flex_1().child(accounts)),
            )
            .child(ui::section_title(tr!("When the mail"), p).pt_2())
            .child(line(tr!("Is from"), &e.from))
            .child(line(tr!("Sender has"), &e.sender))
            .child(line(tr!("Subject has"), &e.subject))
            .child(line(tr!("To has"), &e.to))
            .child(
                h_flex()
                    .gap_3()
                    .child(label(""))
                    .child(
                        ui::checkbox("colour-unread", tr!("Only while unread"), e.unread_only, p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(e) = this.colour_edit.as_mut() {
                                    e.unread_only = !e.unread_only;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::checkbox("colour-important", tr!("Only high importance"), e.important_only, p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(e) = this.colour_edit.as_mut() {
                                    e.important_only = !e.important_only;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(ui::caption(
                tr!("Words and addresses split by commas, one of them is enough. All filled in \
                 lines must fit."),
                p,
            ))
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .when_some(e.error, |d, err| {
                        d.child(div().flex_1().text_sm().text_color(p.danger).child(err))
                    })
                    .child(
                        Button::new("colour-cancel")
                            .label(tr!("Cancel"))
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.colour_edit = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("colour-save")
                            .label(tr!("Save rule"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_colour_rule(cx))),
                    ),
            )
    }
}
