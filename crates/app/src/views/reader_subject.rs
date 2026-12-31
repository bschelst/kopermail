// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The subject on top of the reader. Its text view clamps at 2 lines but draws
//! no "..." itself, so we keep the state and look if the last frame was cut.

use lang::tr;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{Context, Entity, ParentElement as _, Styled as _, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{Sizable as _, h_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// state of the reader subject plus if its last frame was cut at 2 lines
pub struct SubjectView {
    text: String,
    state: Entity<TextViewState>,
    clamped: Rc<Cell<bool>>,
}

impl Shell {
    /// The text state of the subject and if it is cut now. Made once and only
    /// fed new text after, so a selection in it survives a re-render.
    pub(super) fn subject_state(
        &self,
        subject: &str,
        cx: &mut Context<Self>,
    ) -> (Entity<TextViewState>, bool) {
        let shown = if subject.is_empty() { "(no subject)" } else { subject };
        let md = crate::people::view::md_escape(shown);
        let mut slot = self.mail_view.subject.borrow_mut();
        if let Some(sv) = slot.as_mut() {
            if sv.text != md {
                sv.text = md.to_string();
                sv.state.update(cx, |st, cx| st.set_text(&md, cx));
            }
            // read from the state itself, its notify does not always reach the observer
            let cut = sv.state.read(cx).is_clamped();
            sv.clamped.set(cut);
            return (sv.state.clone(), cut);
        }
        let state = cx.new(|cx| TextViewState::markdown(&md, cx));
        let clamped = Rc::new(Cell::new(false));
        // only a change of the cut re-renders the shell, not every selection move
        let seen = clamped.clone();
        cx.observe(&state, move |_, st, cx| {
            let now = st.read(cx).is_clamped();
            if seen.get() != now {
                seen.set(now);
                cx.notify();
            }
        })
        .detach();
        *slot = Some(SubjectView { text: md.to_string(), state: state.clone(), clamped });
        (state, false)
    }
}

impl Shell {
    /// "Show pictures" and "Always from this sender" as one group, so they wrap
    /// together in a narrow reader
    pub(super) fn picture_buttons(&self, can_trust: bool, cx: &mut Context<Self>) -> gpui::Div {
        // wrap when even the two together dont fit, flex_none ran them out of the card
        h_flex()
            .flex_wrap()
            .max_w_full()
            .gap_1()
            .child(
                Button::new("show-pictures")
                    .label(tr!("Show pictures"))
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.render_mail(true, cx);
                        cx.notify();
                    })),
            )
            .when(can_trust, |b| {
                b.child(
                    Button::new("trust-sender")
                        .label(tr!("Always from this sender"))
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Load pictures from the internet for every mail of this sender"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trust_sender(cx);
                            cx.notify();
                        })),
                )
            })
    }
}

/// most hosts named in the tooltip, more makes it a wall of text
const SHOWN_HOSTS: usize = 8;

impl Shell {
    /// "3 trackers blocked" above the mail, the hosts in the tooltip.
    pub(super) fn trackers_line(
        &self,
        b: &mail::trackers::Blocked,
        p: &Palette,
    ) -> gpui::Stateful<gpui::Div> {
        let text = match b.count {
            1 => "1 tracker blocked in this mail".to_owned(),
            n => format!("{n} trackers blocked in this mail"),
        };
        let mut hosts = b.hosts.iter().take(SHOWN_HOSTS).cloned().collect::<Vec<_>>().join(", ");
        if b.hosts.len() > SHOWN_HOSTS {
            hosts.push_str(", ...");
        }
        let tip = gpui::SharedString::from(tr!("Spy pictures from {hosts}, they were not loaded", hosts = hosts));
        h_flex()
            .id("trackers-blocked")
            .gap_1()
            .items_center()
            .text_xs()
            .text_color(p.muted)
            .child(gpui_kit::assets::IconName::ShieldBan)
            .child(text)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
    }
}
