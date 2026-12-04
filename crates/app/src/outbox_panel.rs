//! The local Outbox: a click on "Outbox (n)" in the status bar shows what waits,
//! with why, and lets you open it again, send it now or delete it. Before there was
//! only the count and no place to see the mails behind it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::outbox::Queued;
use crate::state::Shell;
use crate::theme::Palette;

const PANEL_W: f32 = 460.;
const PANEL_MAX_H: f32 = 420.;

/// What a waiting mail is: a refused one waits for you, the rest for the account.
pub(crate) fn status_text(q: &Queued) -> String {
    match (&q.refused, q.tries) {
        (Some(why), _) => format!("Not sent: {why}"),
        (None, 0) => "Waits until the account is online".to_owned(),
        (None, 1) => "Tried once, tries again soon".to_owned(),
        (None, n) => format!("Tried {n} times, tries again soon"),
    }
}

/// who it goes to, short: the first one and how many more
pub(crate) fn to_text(q: &Queued) -> String {
    recipients_text(&q.draft)
}

/// the same for any draft (the local drafts panel uses it too)
pub(crate) fn recipients_text(d: &mail::Draft) -> String {
    let all: Vec<&String> = d.to.iter().chain(&d.cc).chain(&d.bcc).collect();
    match all.split_first() {
        None => "(no recipients)".to_owned(),
        Some((first, [])) => (*first).clone(),
        Some((first, rest)) => format!("{first} +{} more", rest.len()),
    }
}

/// the same mail as when the button was drawn, also when others went out since
fn find(list: &[Queued], account: &str, row: Option<i64>, subject: &str) -> Option<usize> {
    list.iter()
        .position(|q| q.account == account && q.row == row && q.draft.subject == subject)
}

impl Shell {
    fn outbox_take(&mut self, account: &str, row: Option<i64>, subject: &str) -> Option<Queued> {
        let i = find(&self.outbox, account, row, subject)?;
        let q = self.outbox.remove(i);
        self.forget_row(&q.account, q.row);
        Some(q)
    }

    /// back into a compose to change it, it leaves the Outbox
    fn outbox_open(&mut self, account: String, row: Option<i64>, subject: String, cx: &mut Context<Self>) {
        if let Some(q) = self.outbox_take(&account, row, &subject) {
            self.outbox_panel = false;
            self.open_compose_from(q.account, q.kind, Some((q.draft, q.dref)), cx);
        }
        cx.notify();
    }

    fn outbox_delete(&mut self, account: String, row: Option<i64>, subject: String, cx: &mut Context<Self>) {
        let shown = if subject.trim().is_empty() { "(no subject)".to_owned() } else { subject.clone() };
        // ask, not ask_choice: that one gave Cancel and Keep side by side
        self.ask(
            "Delete this mail?",
            format!("\"{shown}\" is deleted from the Outbox and is not sent."),
            "Delete",
            true,
            move |s, cx| {
                if s.outbox_take(&account, row, &subject).is_some() {
                    s.notice = Some("Mail deleted from the Outbox".into());
                    if s.outbox.is_empty() {
                        s.outbox_panel = false;
                    }
                    cx.notify();
                }
            },
            cx,
        );
    }

    fn outbox_send_now(&mut self, account: String, cx: &mut Context<Self>) {
        if self.ready_handle(&account).is_none() {
            self.notice = Some(format!(
                "{} is not online yet, the mail goes as soon as it is",
                self.account_name(&account)
            ));
            cx.notify();
            return;
        }
        self.flush_outbox_for(&account, cx);
    }

    fn outbox_row(&self, i: usize, q: &Queued, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let subject = if q.draft.subject.trim().is_empty() {
            "(no subject)".to_owned()
        } else {
            q.draft.subject.clone()
        };
        let (acct, row, subj) = (q.account.clone(), q.row, q.draft.subject.clone());
        let (a2, s2) = (acct.clone(), subj.clone());
        let a3 = acct.clone();
        let refused = q.refused.is_some();
        let actions = h_flex()
            .gap_1()
            .child(
                Button::new(("ob-open", i))
                    .label("Open")
                    .small()
                    .tooltip("Open it again to change it, it leaves the Outbox")
                    .on_click(cx.listener(move |s, _, _, cx| s.outbox_open(acct.clone(), row, subj.clone(), cx))),
            )
            .when(!refused, |d| {
                d.child(
                    Button::new(("ob-send", i))
                        .label("Send now")
                        .small()
                        .on_click(cx.listener(move |s, _, _, cx| s.outbox_send_now(a3.clone(), cx))),
                )
            })
            .child(
                Button::new(("ob-del", i))
                    .icon(IconName::Trash)
                    .small()
                    .ghost()
                    .tooltip("Delete, it is not sent")
                    .on_click(cx.listener(move |s, _, _, cx| s.outbox_delete(a2.clone(), row, s2.clone(), cx))),
            );
        v_flex()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(subject))
                            .child(div().truncate().text_sm().text_color(p.muted).child(to_text(q)))
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(self.account_name(&q.account)),
                            ),
                    )
                    .child(actions),
            )
            // the reason may be long: it wraps, it is the thing you need to read
            .child(
                div()
                    .text_xs()
                    .text_color(if refused { p.danger } else { p.muted })
                    .child(status_text(q)),
            )
            .into_any_element()
    }

    /// "Outbox  n" at the top of the folder tree while mail waits, it opens the panel
    pub(crate) fn outbox_folder_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.outbox.is_empty() {
            return None;
        }
        let refused = self.outbox_refused() > 0;
        let color = if refused { p.danger } else { p.accent };
        Some(
            count_row("outbox-folder", IconName::Send, "Outbox", self.outbox.len(), color, self.outbox_panel, p)
                .on_click(cx.listener(|s, _, _, cx| {
                    s.outbox_panel = !s.outbox_panel;
                    // one panel at a time, they stand on the same place
                    s.local.panel = false;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// above the status bar on the right, under the count it opened from
    pub(crate) fn outbox_panel_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.outbox_panel || self.outbox.is_empty() {
            return None;
        }
        let rows: Vec<AnyElement> =
            self.outbox.iter().enumerate().map(|(i, q)| self.outbox_row(i, q, p, cx)).collect();
        let close = Button::new("ob-close")
            .icon(IconName::Close)
            .small()
            .ghost()
            .on_click(cx.listener(|s, _, _, cx| {
                s.outbox_panel = false;
                cx.notify();
            }));
        Some(panel_frame(
            ("outbox-panel", "outbox-list"),
            format!("Outbox ({})", self.outbox.len()),
            close,
            rows,
            "Kept on this computer. A waiting mail goes out by itself when its account is online.",
            p,
        ))
    }
}

/// A row in the folder pane for mail that only lives here: icon, name, count.
pub(crate) fn count_row(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    n: usize,
    count_color: gpui::Hsla,
    selected: bool,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let hover = p.raised;
    h_flex()
        .id(id)
        .mx_2()
        .px_2()
        .py_1()
        .gap_2()
        .items_center()
        .rounded_sm()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .when(selected, |d| d.bg(p.selected))
        .child(div().text_color(p.muted).child(icon))
        .child(div().flex_1().child(label))
        .child(div().text_sm().text_color(count_color).child(n.to_string()))
}

/// The panel over the status bar on the right: a head with close, the rows that
/// scroll, a line under them.
pub(crate) fn panel_frame(
    ids: (&'static str, &'static str),
    title: String,
    close: Button,
    rows: Vec<AnyElement>,
    footer: &'static str,
    p: &Palette,
) -> AnyElement {
    let head = h_flex()
        .items_center()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(p.border)
        .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
        .child(close);
    div()
        .absolute()
        .right(px(12.))
        .bottom(px(34.))
        .w(px(PANEL_W))
        .child(
            v_flex()
                .id(ids.0)
                .occlude()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .shadow_lg()
                .child(head)
                .child(
                    div()
                        .id(ids.1)
                        .max_h(px(PANEL_MAX_H))
                        .overflow_y_scroll()
                        .children(rows),
                )
                .child(div().px_3().py_2().text_xs().text_color(p.muted).child(footer)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(to: &[&str], tries: u32, refused: Option<&str>) -> Queued {
        Queued {
            account: "a".into(),
            kind: mail::ComposeKind::New,
            draft: mail::Draft {
                to: to.iter().map(|s| s.to_string()).collect(),
                subject: "Hi".into(),
                ..Default::default()
            },
            dref: None,
            row: Some(1),
            tries,
            check: false,
            refused: refused.map(str::to_owned),
        }
    }

    #[test]
    fn status_and_recipients_say_what_waits() {
        assert_eq!(status_text(&q(&[], 0, None)), "Waits until the account is online");
        assert_eq!(status_text(&q(&[], 3, None)), "Tried 3 times, tries again soon");
        assert_eq!(status_text(&q(&[], 0, Some("mailbox full"))), "Not sent: mailbox full");
        assert_eq!(to_text(&q(&[], 0, None)), "(no recipients)");
        assert_eq!(to_text(&q(&["x@example.com"], 0, None)), "x@example.com");
        assert_eq!(to_text(&q(&["x@example.com", "y@example.com"], 0, None)), "x@example.com +1 more");
    }

    #[test]
    fn the_same_mail_is_found_after_others_went() {
        let list = vec![q(&[], 0, None)];
        assert_eq!(find(&list, "a", Some(1), "Hi"), Some(0));
        assert_eq!(find(&list, "a", Some(2), "Hi"), None);
        assert_eq!(find(&list, "b", Some(1), "Hi"), None);
    }
}
