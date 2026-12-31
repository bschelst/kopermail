// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "3 changes waiting" in the status bar: what waits for the server, a click opens
//! the list of them (pending_panel).

use std::collections::BTreeMap;

use gpui::{Context, IntoElement, Styled as _};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use store::PendingRow;

use lang::{tr, trn};

use crate::pending_panel::what_text;
use crate::state::Shell;
use crate::theme::Palette;

/// lines in the tooltip, the rest is "and more"
const MAX_LINES: usize = 6;

/// "3 changes waiting"
pub(crate) fn count_label(n: usize) -> String {
    trn!(n, "{n} change waiting", "{n} changes waiting")
}

/// Short, per sort of change: "Mark as read: 2", "Move to Archive: 1"... and the last error.
pub(crate) fn summary(rows: &[PendingRow]) -> String {
    let mut by_label: BTreeMap<&str, usize> = BTreeMap::new();
    for r in rows {
        let label = r.op().map(|o| what_text(o.label())).unwrap_or(tr!("Unknown change"));
        *by_label.entry(label).or_default() += 1;
    }
    let mut lines: Vec<String> = by_label
        .iter()
        .take(MAX_LINES)
        .map(|(label, n)| format!("{label}: {n}"))
        .collect();
    if by_label.len() > MAX_LINES {
        lines.push(trn!(by_label.len() - MAX_LINES, "and {n} more sort", "and {n} more sorts"));
    }
    let mut text = format!(
        "{}\n{}",
        tr!("Made without a connection, they go to the server when the account is online."),
        lines.join("\n")
    );
    if let Some(e) = rows.iter().rev().find_map(|r| r.last_error.as_deref()) {
        let short: String = e.chars().take(120).collect();
        text.push('\n');
        text.push_str(&tr!("Last try: {short}", short = short));
    }
    text
}

impl Shell {
    pub(crate) fn pending_status(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.pending_ops.is_empty() {
            return None;
        }
        let n = self.pending_ops.len();
        let busy = !self.pending_replaying.is_empty();
        // failed while its account is online: say so, a calm count hid it before
        let failed = self
            .pending_ops
            .iter()
            .filter(|r| r.last_error.is_some() && self.ready_handle(&r.account).is_some())
            .count();
        let (label, warn) = if busy {
            (trn!(n, "Sending {n} change", "Sending {n} changes"), false)
        } else {
            crate::pending_panel::bar_label(n, failed, failed > 0)
        };
        let rows = self.pending_views();
        let this = cx.entity().downgrade();
        let pal = *p;
        Some(
            Popover::new("pending-pop")
                // it sits in the status bar: open upwards
                .anchor(gpui::Anchor::BottomLeft)
                .trigger(
                    Button::new("pending-ops")
                        .label(label)
                        .xsmall()
                        .ghost()
                        .text_color(if warn { p.warning_text() } else { p.accent })
                        .tooltip(summary(&self.pending_ops)),
                )
                .content(move |_, _, _| crate::pending_panel::panel(&rows, &this, &pal))
                .into_any_element(),
        )
    }

    pub(crate) fn ask_discard_pending(&mut self, cx: &mut Context<Self>) {
        let n = self.pending_ops.len();
        self.ask(
            trn!(n, "Drop {n} change?", "Drop {n} changes?"),
            tr!("No mail is deleted. Only these changes are not sent, so the mails stay as the server has them, the next sync shows that."),
            tr!("Drop all"),
            true,
            |s, cx| {
                s.discard_pending(cx);
                cx.notify();
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::{PendingOp, Place};

    fn row(op: &PendingOp, err: Option<&str>) -> PendingRow {
        PendingRow {
            id: 1,
            account: "a".into(),
            kind: op.kind().into(),
            target: "m".into(),
            params: match op {
                PendingOp::Read(b) => format!("{{\"on\":{b}}}"),
                PendingOp::Move(_) => "{\"place\":{\"to\":\"archive\"}}".into(),
                _ => "{}".into(),
            },
            created: 0,
            attempts: 0,
            last_error: err.map(str::to_owned),
        }
    }

    #[test]
    fn the_summary_groups_and_says_the_last_error() {
        let rows = [
            row(&PendingOp::Read(true), None),
            row(&PendingOp::Read(true), None),
            row(&PendingOp::Move(Place::Archive), Some("timed out")),
        ];
        let text = summary(&rows);
        assert!(text.contains("Mark as read: 2"), "{text}");
        assert!(text.contains("Move to Archive: 1"), "{text}");
        assert!(text.contains("Last try: timed out"), "{text}");
        assert_eq!(count_label(1), "1 change waiting");
        assert_eq!(count_label(3), "3 changes waiting");
    }
}
