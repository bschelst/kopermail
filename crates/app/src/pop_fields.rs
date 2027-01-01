// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The leave-on-server options of a pop3 account, the same in the add and the edit
//! form: keep a copy, remove after some days, remove when deleted here.

use lang::tr;
use gpui::{AppContext as _, Context, Div, Entity, ParentElement as _, Styled as _, Window, div};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use settings::PopLeave;

use crate::state::Shell;
use crate::theme::Palette;

pub struct LeaveFields {
    pub keep: bool,
    /// days, empty or 0: never
    pub days: Entity<InputState>,
    pub when_deleted: bool,
}

/// finds the fields of the form they are in, for the click handlers
pub type FindLeave = fn(&mut Shell) -> Option<&mut LeaveFields>;

/// Days as typed: empty is 0 (never), else 0 up to the max.
pub(crate) fn parse_days(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return Some(0);
    }
    s.parse::<u32>().ok().filter(|d| *d <= settings::MAX_POP_KEEP_DAYS)
}

impl LeaveFields {
    pub fn new(from: PopLeave, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let days = if from.remove_after_days == 0 {
            String::new()
        } else {
            from.remove_after_days.to_string()
        };
        Self {
            keep: from.keep,
            days: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr!("never"))
                    .default_value(days)
            }),
            when_deleted: from.remove_when_deleted,
        }
    }

    /// What the fields say, checked.
    pub fn read(&self, cx: &Context<Shell>) -> Result<PopLeave, &'static str> {
        let days = parse_days(&self.days.read(cx).value())
            .ok_or(tr!("The days are a number from 0 (never) to 3650"))?;
        Ok(PopLeave {
            keep: self.keep,
            remove_after_days: if self.keep { days } else { 0 },
            remove_when_deleted: self.keep && self.when_deleted,
        })
    }
}

/// The rows of the options. `ids` keeps the ids of the two forms apart.
pub(crate) fn leave_view(
    f: &LeaveFields,
    ids: [&'static str; 2],
    find: FindLeave,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> Div {
    let mut col = div().flex().flex_col().gap_2().child(
        Checkbox::new(ids[0])
            .label(tr!("Leave a copy of the mails on the server"))
            .checked(f.keep)
            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                if let Some(l) = find(this) {
                    l.keep = *on;
                }
                cx.notify();
            })),
    );
    if f.keep {
        col = col
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_6()
                    .text_sm()
                    .child(tr!("Remove from the server after"))
                    .child(div().w(crate::theme::spx(70.)).child(Input::new(&f.days).small()))
                    .child(tr!("days")),
            )
            .child(
                div().pl_6().child(
                    Checkbox::new(ids[1])
                        .label(tr!("Remove from the server when deleted from Deleted Items"))
                        .checked(f.when_deleted)
                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                            if let Some(l) = find(this) {
                                l.when_deleted = *on;
                            }
                            cx.notify();
                        })),
                ),
            );
    }
    col.child(div().text_xs().text_color(p.muted).child(
        tr!("POP3 keeps the mails only on this computer, in the encrypted local mailbox. \
         Folders other than the Inbox exist only here."),
    ))
}

#[cfg(test)]
mod tests {
    use super::parse_days;

    #[test]
    fn days_as_typed() {
        assert_eq!(parse_days(""), Some(0));
        assert_eq!(parse_days(" 14 "), Some(14));
        assert_eq!(parse_days("3651"), None);
        assert_eq!(parse_days("-1"), None);
        assert_eq!(parse_days("x"), None);
    }
}
