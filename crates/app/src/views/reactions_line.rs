// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The outlook reactions of the open mail, under the date like outlook ("👍 2 ❤️ 1").
//! A hover on one shows who, "Like reaction" and the names. Read only: setting a
//! reaction has no api yet. The emoji are plain text, so they come in the emoji font
//! of Settings > Appearance like everywhere else (colour or black and white).

use gpui::{AnyElement, Context, FontWeight, Hsla, ParentElement as _, SharedString, Styled as _, div, prelude::*};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use mail::reactions::{ReactionKind, Reactions};

use crate::state::Shell;
use crate::theme::Palette;

/// names on a card, the rest as "and 4 more"
const MAX_NAMES: usize = 12;

/// The lines of the card for one kind: the names, "You" for me.
pub(crate) fn card_lines(r: &Reactions, kind: ReactionKind, me: &str) -> Vec<String> {
    let mut names: Vec<String> = r
        .of_kind(kind)
        .map(|p| {
            if !me.is_empty() && p.address.eq_ignore_ascii_case(me) {
                "You".to_owned()
            } else if p.name.trim().is_empty() {
                p.address.clone()
            } else {
                p.name.clone()
            }
        })
        .collect();
    // me without the summary: still say so
    if r.mine == Some(kind) && !names.iter().any(|n| n == "You") {
        names.insert(0, "You".to_owned());
    }
    let count = r
        .counts
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(0, |(_, n)| *n as usize);
    let more = count.max(names.len()).saturating_sub(names.len().min(MAX_NAMES));
    names.truncate(MAX_NAMES);
    if more > 0 {
        let who = match (names.is_empty(), more) {
            (false, _) => "more",
            (true, 1) => "person",
            (true, _) => "people",
        };
        names.push(format!("{more} {who}"));
    }
    names
}

fn card(kind: ReactionKind, lines: Vec<String>, muted: Hsla) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .child(
            h_flex()
                .gap_1p5()
                // the emoji not bold: a bold face has no black and white emoji, it
                // would fall back to the colour ones
                .child(div().font_weight(FontWeight::NORMAL).child(kind.emoji()))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} reaction", kind.name())),
                ),
        )
        .children(
            lines
                .into_iter()
                .map(move |l| div().text_sm().text_color(muted).child(SharedString::from(l))),
        )
}

impl Shell {
    /// Reactions are asked for work accounts only: outlook.com, imap and pop have none.
    pub(crate) fn reactions_possible(&self) -> bool {
        matches!(
            self.kind_of(&self.active_id),
            settings::AccountKind::Microsoft | settings::AccountKind::Shared { .. }
        )
    }

    /// The line of reactions, None when the mail has none.
    pub(crate) fn reactions_line(&self, mail_id: &str, p: &Palette, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.invites.get(mail_id)?.reactions.as_ref()?;
        let me = self.active_address();
        let mut row = h_flex().id("mail-reactions").gap_1().justify_end().flex_wrap();
        if r.counts.is_empty() {
            // only the total is known (no summary): the count, the hover says so
            let total = r.total;
            return Some(
                row.child(
                    div()
                        .id("reaction-total")
                        .px_1p5()
                        .border_1()
                        .border_color(p.border)
                        .rounded_md()
                        .text_xs()
                        .child(format!("{} {total}", r.mine.unwrap_or(ReactionKind::Like).emoji()))
                        .tooltip(move |window, cx| {
                            Tooltip::new(format!("{total} reactions")).build(window, cx)
                        }),
                )
                .into_any_element(),
            );
        }
        for (kind, n) in &r.counts {
            let kind = *kind;
            let lines = card_lines(r, kind, &me);
            let muted = p.muted;
            let mine = r.mine == Some(kind);
            row = row.child(
                h_flex()
                    .id(SharedString::from(format!("reaction-{}", kind.name())))
                    .gap_1()
                    .px_1p5()
                    .border_1()
                    .border_color(if mine { p.accent } else { p.border })
                    .rounded_md()
                    .text_xs()
                    .text_color(p.text)
                    .child(kind.emoji())
                    .child(n.to_string())
                    .tooltip(move |window, cx| {
                        let lines = lines.clone();
                        Tooltip::element(move |_, _| card(kind, lines.clone(), muted)).build(window, cx)
                    }),
            );
        }
        Some(row.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail::reactions::Reactor;

    fn who(name: &str, addr: &str, kind: ReactionKind) -> Reactor {
        Reactor { name: name.into(), address: addr.into(), kind, at: None }
    }

    #[test]
    fn names_on_the_card() {
        let r = Reactions {
            total: 3,
            counts: vec![(ReactionKind::Like, 2), (ReactionKind::Heart, 1)],
            mine: Some(ReactionKind::Like),
            who: vec![
                who("Ann", "ann@x", ReactionKind::Like),
                who("Me", "me@x", ReactionKind::Like),
                who("", "bob@x", ReactionKind::Heart),
            ],
        };
        assert_eq!(card_lines(&r, ReactionKind::Like, "ME@x"), ["Ann", "You"]);
        assert_eq!(card_lines(&r, ReactionKind::Heart, "me@x"), ["bob@x"]);
        // no summary: my own and a count
        let bare = Reactions { who: vec![], ..r };
        assert_eq!(card_lines(&bare, ReactionKind::Like, "me@x"), ["You", "1 more"]);
        assert_eq!(card_lines(&bare, ReactionKind::Heart, "me@x"), ["1 person"]);
    }

    #[test]
    fn long_lists_are_cut() {
        let many: Vec<Reactor> = (0..30).map(|i| who(&format!("P{i}"), &format!("p{i}@x"), ReactionKind::Sad)).collect();
        let r = Reactions { total: 30, counts: vec![(ReactionKind::Sad, 30)], mine: None, who: many };
        let lines = card_lines(&r, ReactionKind::Sad, "");
        assert_eq!(lines.len(), MAX_NAMES + 1);
        assert_eq!(lines.last().unwrap(), "18 more");
    }
}
