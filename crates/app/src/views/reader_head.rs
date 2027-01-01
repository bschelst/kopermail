// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The header of an opened mail in the reading pane, like outlook: the picture, then
//! row 1 the sender with the action buttons at the right (what does not fit goes into
//! "..." from the right, never a second row), row 2 the To and Cc lines over the whole
//! width with the date at the right.

use lang::{tr, trc};
use std::cell::Cell;
use std::rc::Rc;

use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::ComposeKind;

use super::reader::{category_color, pickable, short_full_date, split_name};
use crate::state::Shell;
use crate::theme::Palette;

/// the name keeps at least this much next to the buttons, the address goes first
const SENDER_KEEP: f32 = 150.;
/// with less than this for the name the buttons take a line of their own
const SENDER_LEAST: f32 = 100.;
/// a draft has one button there, that one stays next to the name
const DRAFT_LEAST: f32 = 60.;
/// a date with its time on one line needs this much
const DATE_W: f32 = 170.;
/// a normal ghost icon button
const BTN_W: f32 = 32.;
/// the gap between the buttons (gap_0p5)
const BTN_GAP: f32 = 2.;
/// the thin line between reply and the rest, with its margins
const DIVIDER_W: f32 = 17.;
/// the AI button: icon, label and caret
const AI_W: f32 = 66.;

/// How many of the buttons go into "...": 0 none, 1 the AI one (when there is one),
/// then archive, then delete. `avail` is what the buttons may take.
pub(crate) fn actions_hidden(avail: f32, ai_on: bool) -> usize {
    let width = |hidden: usize| {
        // reply, reply all, forward, "..." always
        let mut n = 4;
        let mut w = 4. * BTN_W;
        let ai = ai_on && hidden < 1;
        let shown_tools = 2usize.saturating_sub(hidden.saturating_sub(usize::from(ai_on)));
        if ai {
            n += 1;
            w += AI_W;
        }
        n += shown_tools;
        w += shown_tools as f32 * BTN_W;
        if shown_tools > 0 || ai {
            w += DIVIDER_W;
        }
        w + BTN_GAP * (n - 1) as f32
    };
    let most = 2 + usize::from(ai_on);
    (0..=most).find(|&h| width(h) <= avail).unwrap_or(most)
}

/// No room for the date on one line. 0 is a box without a size, that says nothing.
fn date_is_tight(column: f32) -> bool {
    column > 0. && column < DATE_W
}

/// The name on top of a draft, never the sender: that is you.
fn draft_name(to: &str) -> String {
    let names = crate::list_view::names_of(to);
    if names.is_empty() { crate::list_view::no_recipients().to_owned() } else { names }
}

/// Same for an open mail: a draft has only "...", you go on writing it and don't answer it.
fn head_hidden(is_draft: bool, avail: f32, ai_on: bool) -> usize {
    actions_hidden(if is_draft { 0. } else { avail }, ai_on)
}

/// Which header buttons went into "...".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hidden {
    pub ai: bool,
    pub archive: bool,
    pub delete: bool,
}

impl Hidden {
    /// `n` from actions_hidden: the AI button first (when on), then archive, delete.
    pub(crate) fn of(n: usize, ai_on: bool) -> Self {
        let tools = n.saturating_sub(usize::from(ai_on));
        Self {
            ai: ai_on && n >= 1,
            archive: tools >= 1,
            delete: tools >= 2,
        }
    }

    fn any(self) -> bool {
        self.ai || self.archive || self.delete
    }
}

/// The width of the box it sits in, measured each paint, a change draws again.
pub(super) fn probe(cell: Rc<Cell<f32>>, cx: &mut Context<Shell>) -> impl IntoElement {
    let this = cx.entity().downgrade();
    gpui::canvas(
        move |b, _, cx| {
            let w = f32::from(b.size.width);
            if (cell.get() - w).abs() > 0.5 {
                cell.set(w);
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// A language in the AI menu: the open mail goes in it, None asks which one first.
fn translate_pick(shell: gpui::WeakEntity<Shell>) -> crate::langs::picker::PickLang {
    Rc::new(move |idx, window, cx| {
        let _ = shell.update(cx, |s, cx| match idx {
            Some(i) => s.ai_run_shown(crate::ai::AiTask::Translate(i), window, cx),
            None => {
                if !s.ai.open || s.ai.dismissed || s.ai_small() {
                    s.toggle_ai(window, cx);
                }
                s.open_lang_pick(window, cx);
            }
        });
    })
}

impl Shell {
    /// Reply, reply all and forward at the top of the mail, like outlook.
    /// The buttons above a mail, like the reading pane of outlook: reply, reply all,
    /// forward, then delete, archive, unread, flag, and open in its own window.
    /// `hidden` of them sit in "..." (see actions_hidden), one row always.
    fn quick_actions(
        &self,
        m: &outlook_core::MessageSummary,
        hidden: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let gone = Hidden::of(hidden, self.ai_on());
        let reply = |id: &'static str,
                     icon: IconName,
                     tip: &'static str,
                     kind: fn(String) -> ComposeKind| {
            let mid = m.id.clone();
            // the normal size: about 32 px, easier to hit than the small ones
            Button::new(id).icon(icon).ghost().tooltip(tip).on_click(
                cx.listener(move |this, _, _, cx| this.open_compose(kind(mid.clone()), cx)),
            )
        };
        let tool = |id: &'static str,
                    icon: IconName,
                    tip: &'static str,
                    f: fn(&mut Shell, &mut Context<Shell>)| {
            Button::new(id)
                .icon(icon)
                .ghost()
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    f(this, cx);
                    cx.notify();
                }))
        };
        h_flex()
            .flex_none()
            // one row, only in a pane that is too narrow for these four it is two
            .max_w_full()
            .flex_wrap()
            .justify_end()
            .gap_0p5()
            .when(!m.is_draft, |d| {
                d.child(reply(
                    "qa-reply",
                    IconName::Reply,
                    tr!("Reply"),
                    ComposeKind::Reply,
                ))
                .child(reply(
                    "qa-reply-all",
                    IconName::ReplyAll,
                    tr!("Reply all"),
                    ComposeKind::ReplyAll,
                ))
                .child(reply(
                    "qa-forward",
                    IconName::Forward,
                    tr!("Forward"),
                    ComposeKind::Forward,
                ))
            })
            .when(!gone.delete || !gone.archive || (self.ai_on() && !gone.ai), |d| {
                d.child(div().w_px().h_5().mx_2().bg(p.border))
            })
            .when(!gone.delete, |d| {
                d.child(tool("qa-delete", IconName::Trash, tr!("Delete"), |s, cx| {
                    s.delete_targets(false, cx)
                }))
            })
            .when(!gone.archive, |d| {
                d.child(tool("qa-archive", IconName::Archive, tr!("Archive"), |s, cx| {
                    s.move_targets(mail::MoveTarget::Archive, cx)
                }))
            })
            .when(self.ai_on() && !gone.ai, |d| d.child(self.mail_ai_menu(cx)))
            .child(self.header_more(m, gone, cx))
    }

    /// "AI" on an open mail: the tasks for this mail, they start at once and the panel
    /// opens with the answer. Opening and closing the panel only is the status bar button.
    /// Short list (3 tasks and at most 5 languages), no scrolling needed
    fn mail_ai_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::ai::AiTask;
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let this = cx.entity().downgrade();
        let langs = self.settings.agents.translate_into.clone();
        Button::new("qa-ai")
            .icon(IconName::Sparkles)
            .label(tr!("AI"))
            .ghost()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for (task, icon) in [
                    (AiTask::Summarize, IconName::FileText),
                    (AiTask::DraftReply, IconName::Reply),
                    (AiTask::Actions, IconName::SquareCheck),
                ] {
                    let t = this.clone();
                    menu = menu.item(PopupMenuItem::new(task.label()).icon(icon).on_click(
                        move |_, window, cx| {
                            let _ = t.update(cx, |s, cx| s.ai_run_shown(task, window, cx));
                        },
                    ));
                }
                crate::langs::picker::translate_menu(menu.separator(), &langs, translate_pick(this.clone()))
            })
    }

    /// The "..." of the reader header: what is used less, so the sender keeps room.
    fn header_more(
        &self,
        m: &outlook_core::MessageSummary,
        gone: Hidden,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let this = cx.entity().downgrade();
        let mid = m.id.clone();
        let is_draft = m.is_draft;
        let read = if m.is_read {
            tr!("Mark as unread")
        } else {
            tr!("Mark as read")
        };
        let flag = if m.flagged { tr!("Clear flag") } else { tr!("Flag") };
        // only with a translation service set, nothing goes out before the click
        let mt = self.mt_ready().then(|| self.mt_label());
        let langs = self.settings.agents.translate_into.clone();
        let plain = if self.mail_view.text_only {
            tr!("Show formatted")
        } else {
            tr!("Show as plain text")
        };
        Button::new("qa-more")
            .icon(IconName::Ellipsis)
            .ghost()
            .tooltip(tr!("More: read, flag, find, plain text, print, PDF, new window"))
            .dropdown_menu(move |menu, window, cx| {
                let item = |label: &'static str,
                            icon: IconName,
                            f: fn(&mut Shell, &mut gpui::Window, &mut Context<Shell>)| {
                    let t = this.clone();
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, window, cx| {
                            let _ = t.update(cx, |s, cx| {
                                f(s, window, cx);
                                cx.notify();
                            });
                        })
                };
                let t = this.clone();
                let id = mid.clone();
                // the buttons that did not fit in the header come first
                let mut menu = menu;
                if gone.delete {
                    menu = menu.item(item(tr!("Delete"), IconName::Trash, |s, _, cx| {
                        s.delete_targets(false, cx)
                    }));
                }
                if gone.archive {
                    menu = menu.item(item(tr!("Archive"), IconName::Archive, |s, _, cx| {
                        s.move_targets(mail::MoveTarget::Archive, cx)
                    }));
                }
                if gone.ai {
                    use crate::ai::AiTask;
                    menu = menu
                        .item(item(tr!("AI: summarize"), IconName::Sparkles, |s, w, cx| {
                            s.ai_run_shown(AiTask::Summarize, w, cx)
                        }));
                    if !is_draft {
                        menu = menu.item(item(tr!("AI: draft a reply"), IconName::Sparkles, |s, w, cx| {
                            s.ai_run_shown(AiTask::DraftReply, w, cx)
                        }));
                    }
                    let (langs, t) = (langs.clone(), this.clone());
                    menu = menu
                        .item(item(tr!("AI: action points"), IconName::Sparkles, |s, w, cx| {
                            s.ai_run_shown(AiTask::Actions, w, cx)
                        }))
                        .submenu_with_icon(Some(IconName::Languages.into()), tr!("AI: translate"), window, cx, move |m, _, _| {
                            crate::langs::picker::translate_menu(m, &langs, translate_pick(t.clone()))
                        });
                }
                if gone.any() {
                    menu = menu.separator();
                }
                if let Some(label) = mt {
                    menu = menu
                        .item(item(label, IconName::Languages, |s, _, cx| s.mt_translate(cx)))
                        .separator();
                }
                menu.item(item(read, IconName::MailOpen, |s, _, cx| s.toggle_read(cx)))
                    .item(item(flag, IconName::Flag, |s, _, cx| s.toggle_flag(cx)))
                    .separator()
                    .item(item(
                        tr!("Find in this mail (F4)"),
                        IconName::Search,
                        |s, w, cx| s.open_find(w, cx),
                    ))
                    .item(item(plain, IconName::FileText, |s, _, _| {
                        s.mail_view.text_only = !s.mail_view.text_only
                    }))
                    .separator()
                    .item(item(tr!("Forward as attachment"), IconName::Paperclip, |s, _, cx| {
                        if let Some(id) = s.selected_message.clone() {
                            s.forward_as_attachment(id, cx);
                        }
                    }))
                    .item(item(tr!("Create rule..."), IconName::ListFilter, |s, w, cx| {
                        s.create_rule_from_selected(w, cx)
                    }))
                    .separator()
                    .item(item(tr!("Print (Ctrl+P)"), IconName::Printer, |s, _, cx| {
                        s.print_mail(cx)
                    }))
                    .item(item(tr!("Save as PDF..."), IconName::Download, |s, _, cx| {
                        s.save_mail_pdf(cx)
                    }))
                    .separator()
                    .item(
                        PopupMenuItem::new(tr!("Open in a new window"))
                            .icon(IconName::ExternalLink)
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                let _ = t.update(cx, |s, cx| s.open_mail_window(id, cx));
                            }),
                    )
            })
    }

    pub(super) fn header(&self, m: &outlook_core::MessageSummary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let full_from = self
            .body
            .as_ref()
            .map(|b| b.from.clone())
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| m.from.clone());
        let (name, addr) = split_name(&full_from);
        // a draft has often no sender yet, or it is yourself: who it goes to
        let (name, addr) = if m.is_draft {
            (draft_name(&m.to), String::new())
        } else if name.is_empty() {
            (m.from.clone(), addr)
        } else {
            (name, addr)
        };
        let avatar = super::avatar::avatar(&name, self.photos.get(&addr), 40., self.scale);
        // the teams status of the sender in the corner of the photo, like outlook
        let dot = self.dot_rgb(&addr);
        let avatar = crate::presence_dots::with_dot(avatar, dot, crate::theme::palette(cx).surface);
        self.ask_dots(&addr, cx);
        // the same as the warning box: a sender marked as verified gets no badge either
        let unverified = self.sender_warned(&m.id, &m.from_address);
        let who = super::sender::Sender {
            place: "r",
            mail_id: &m.id,
            name: &name,
            addr: &addr,
            unverified,
            shell: cx.entity().downgrade(),
        };
        let card = crate::hover_card::layer("r", &m.id, |a, _| crate::hover_card::known_of(self, a), cx.entity().downgrade(), self.scale, p, cx);
        let addr_row = who.addr_row(p, dot);
        // Unsubscribe right after the address, like the big mail sites; on the name line
        // when there is no address line
        let unsub = self.unsubscribe_link(&m.id, p, cx).map(IntoElement::into_any_element);
        let (unsub_line, unsub_addr) = if addr_row.is_some() { (None, unsub) } else { (unsub, None) };
        // no contact card on the name of a draft, the To line has one for each person
        let name_line = if m.is_draft {
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .truncate()
                .child(SharedString::from(name.clone()))
                .into_any_element()
        } else {
            who.line(p, false, cx)
        };
        let sender = h_flex()
            .flex_1()
            // in a very narrow pane the buttons go under the name, only "Te" was left of it
            .min_w(crate::theme::spx(if m.is_draft { DRAFT_LEAST } else { SENDER_LEAST }))
            .gap_2()
            .items_start()
            // the line takes what the badge leaves, its address wraps inside that
            .child(div().flex_1().min_w_0().overflow_hidden().child(name_line))
            .when(unverified, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .text_xs()
                        .border_1()
                        .border_color(p.danger)
                        .rounded_sm()
                        .text_color(p.danger)
                        .child(tr!("Unverified")),
                )
            })
            .children(unsub_line);
        let narrow = date_is_tight(self.head_w.get() / crate::theme::text_scale());
        let hidden = {
            // the buttons grow with the font size, so count in normal size pixels
            let w = self.head_w.get() / crate::theme::text_scale();
            head_hidden(m.is_draft, w - SENDER_KEEP, self.ai_on())
        };
        let date = div()
            .flex_none()
            // in a very narrow pane it takes two lines, before it ran out of the card
            .when(narrow, |d| d.w(gpui::px(self.head_w.get())).text_right())
            .text_xs()
            .text_color(p.muted)
            .child(pickable(
                "mail-date",
                &short_full_date(
                    m.received,
                    self.settings.regional.time_format,
                    self.settings.regional.date_style,
                ),
            ));
        let column = v_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(probe(self.head_w.clone(), cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_x_2()
                    .items_center()
                    .child(sender)
                    .child(self.quick_actions(m, hidden, p, cx)),
            )
            // the address under the name over the whole width, its domain always whole
            .children(addr_row.map(|a| {
                // Unsubscribe at the right end, above the date, out of the way of the address
                h_flex()
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(a))
                    .children(unsub_addr)
            }))
            .child(
                // narrow the date goes under To, else To: ran over the date
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .items_start()
                    .justify_end()
                    .children(self.people_block(cx).map(|people| {
                        div()
                            .flex_1()
                            .min_w(if narrow { gpui::px(0.) } else { crate::theme::spx(120.) })
                            .when(narrow, |d| d.flex_basis(gpui::relative(1.)))
                            .text_sm()
                            .text_color(p.muted)
                            .child(people)
                    }))
                    // the reactions under the date, like outlook
                    .child(
                        v_flex()
                            .flex_none()
                            .items_end()
                            .gap_1()
                            .child(date)
                            .children(self.reactions_line(&m.id, p, cx)),
                    ),
            );
        // the subject is above the card, see reader_body
        let header = v_flex()
            .gap_3()
            .pb_3()
            .border_b_1()
            .border_color(p.border)
            .child(h_flex().gap_3().items_start().child(avatar).child(column))
            .children(card);
        // on the right, like the date above it: the left side is for the text
        let mut marks = h_flex().gap_3().flex_wrap().justify_end().text_sm();
        if m.high_importance {
            marks = marks.child(
                h_flex()
                    .gap_1()
                    .text_color(p.danger)
                    .child(IconName::CircleAlert)
                    .child(tr!("High importance")),
            );
        }
        if m.flagged {
            marks = marks.child(
                h_flex()
                    .gap_1()
                    .text_color(p.flag)
                    .child(IconName::Flag)
                    .child(trc!("mail|Flagged")),
            );
        }
        if m.pinned {
            marks = marks.child(
                h_flex()
                    .gap_1()
                    .text_color(p.muted)
                    .child(IconName::Pin)
                    .child(tr!("Pinned")),
            );
        }
        for c in &m.categories {
            let color = category_color(c, &self.categories, p);
            marks = marks.child(
                h_flex()
                    .gap_1()
                    .px_2()
                    .border_1()
                    .border_color(color)
                    .child(div().size_2().bg(color))
                    .child(SharedString::from(c.clone())),
            );
        }
        header.child(marks)
    }


    /// Ask the teams dots after this draw (the draw itself may not change the shell).
    fn ask_dots_of(&self, addrs: Vec<String>, cx: &mut Context<Self>) {
        if !self.presence_on() || addrs.is_empty() {
            return;
        }
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = this.update(cx, |s, cx| s.want_dots(&addrs, cx));
        });
    }

    fn ask_dots(&self, addr: &str, cx: &mut Context<Self>) {
        self.ask_dots_of(vec![addr.to_owned()], cx);
    }

    /// To, Cc and Bcc: as many names as fit on a line, the chevron right after the
    /// first line. Open: all of them in a box that scrolls.
    fn people_block(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let lines: Vec<super::people_fit::PeopleLine> = self
            .body
            .as_ref()
            .map(|b| {
                [(tr!("To"), &b.to), (tr!("Cc"), &b.cc), (tr!("Bcc"), &b.bcc)]
                    .into_iter()
                    .filter_map(|(label, list)| super::people_fit::PeopleLine::new(label, list))
                    .map(|l| l.with_dots(|a| self.dot_rgb(a)))
                    .collect()
            })
            .unwrap_or_default();
        if lines.is_empty() {
            return None;
        }
        // the teams status of the people on the lines, the first ones (what shows)
        let addrs: Vec<String> = lines
            .iter()
            .flat_map(|l| l.addrs.iter().take(crate::presence_dots::MAX_PER_LINE).cloned())
            .collect();
        self.ask_dots_of(addrs, cx);
        let expanded = self.header_expanded;
        let chevron = Button::new("hdr-expand")
            .icon(if expanded {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .xsmall()
            .ghost()
            .tooltip(if expanded {
                tr!("Show less")
            } else {
                tr!("Show all recipients")
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.header_expanded = !this.header_expanded;
                cx.notify();
            }))
            .into_any_element();
        let p = crate::theme::palette(cx);
        Some(super::people_fit::people_lines(
            "mail-people",
            &lines,
            expanded,
            &self.people_fit,
            &p,
            chevron,
            |s: &mut Shell, _| s.header_expanded = true,
            &super::people_fit::Hover {
                place: "r".into(),
                mail: self.selected_message.clone().unwrap_or_default(),
            },
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_go_into_more_from_the_right() {
        // everything fits in a wide pane
        assert_eq!(actions_hidden(1000., true), 0);
        assert_eq!(actions_hidden(1000., false), 0);
        // the AI button goes first, then archive, then delete
        let all = actions_hidden(f32::MAX, true);
        assert_eq!(all, 0);
        let mut last = 0;
        for w in (0..400).rev().step_by(4) {
            let h = actions_hidden(w as f32, true);
            assert!(h >= last, "less room never shows more buttons");
            last = h;
        }
        assert_eq!(actions_hidden(0., true), 3);
        assert_eq!(actions_hidden(0., false), 2);
    }

    #[test]
    fn a_draft_has_all_its_buttons_in_more() {
        for ai in [true, false] {
            let gone = Hidden::of(head_hidden(true, 1000., ai), ai);
            assert_eq!(gone, Hidden { ai, archive: true, delete: true });
            assert_eq!(head_hidden(false, 1000., ai), 0);
        }
    }

    #[test]
    fn a_draft_shows_who_it_goes_to() {
        assert_eq!(draft_name("Ann <ann@x.be>; <bob@x.be>"), "Ann; bob@x.be");
        assert_eq!(draft_name(""), crate::list_view::no_recipients());
    }

    #[test]
    fn only_a_very_narrow_pane_breaks_the_date() {
        assert!(!date_is_tight(0.));
        assert!(date_is_tight(116.));
        assert!(!date_is_tight(DATE_W));
    }

    #[test]
    fn hidden_order_ai_archive_delete() {
        assert_eq!(Hidden::of(0, true), Hidden::default());
        assert_eq!(Hidden::of(1, true), Hidden { ai: true, ..Default::default() });
        assert_eq!(
            Hidden::of(2, true),
            Hidden { ai: true, archive: true, delete: false }
        );
        assert_eq!(Hidden::of(1, false), Hidden { archive: true, ..Default::default() });
        assert_eq!(
            Hidden::of(2, false),
            Hidden { ai: false, archive: true, delete: true }
        );
    }

    #[test]
    fn the_shown_buttons_fit() {
        // reply, reply all, forward, more: 4 buttons, 3 gaps
        let min = 4. * BTN_W + 3. * BTN_GAP;
        assert_eq!(actions_hidden(min, false), 2);
        assert_eq!(actions_hidden(min - 1., false), 2);
        // with delete and archive and the line
        let tools = min + 2. * (BTN_W + BTN_GAP) + DIVIDER_W;
        assert_eq!(actions_hidden(tools, false), 0);
        assert_eq!(actions_hidden(tools + AI_W + BTN_GAP, true), 0);
        assert_eq!(actions_hidden(tools, true), 1);
    }
}
