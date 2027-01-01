// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The meeting card on top of an invite mail: when, where, who, and the answer buttons.
//! The event is asked once per mail (cached here), an ordinary mail gives None.

use lang::tr;
use chrono::Local;
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, Div, FontWeight, ParentElement as _, SharedString, Styled as _, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::calendar::{Event, Response};

use crate::state::Shell;
use crate::theme::Palette;

/// mails remembered, the cache starts over when it is bigger
const MAX_CACHED: usize = 300;

/// seconds to wait before a lookup that failed is tried again
const TRY_AGAIN: [u64; 2] = [3, 12];

fn when_text(e: &Event) -> String {
    span_text(e.start, e.end, e.all_day)
}

/// "Wednesday 23 December 2026 11:30-12:00" in local time, also for a proposed time.
pub(crate) fn span_text(start: i64, end: i64, all_day: bool) -> String {
    let at = |t: i64| chrono::DateTime::from_timestamp(t, 0).map(|t| t.with_timezone(&Local));
    let (Some(s), Some(end)) = (at(start), at(end)) else {
        return String::new();
    };
    if all_day {
        return tr!("{day} (all day)", day = s.format_localized(lang::date("%A %-d %B %Y"), lang::locale()));
    }
    if s.date_naive() == end.date_naive() {
        format!(
            "{} {}-{}",
            s.format_localized(lang::date("%A %-d %B %Y"), lang::locale()),
            s.format("%H:%M"),
            end.format("%H:%M")
        )
    } else {
        format!(
            "{} - {}",
            s.format_localized(lang::date("%a %-d %b %H:%M"), lang::locale()),
            end.format_localized(lang::date("%a %-d %b %H:%M"), lang::locale())
        )
    }
}

fn answer_text(r: Response) -> Option<&'static str> {
    match r {
        Response::Accepted => Some(tr!("You accepted")),
        Response::TentativelyAccepted => Some(tr!("You answered maybe")),
        Response::Declined => Some(tr!("You declined")),
        _ => None,
    }
}

impl Shell {
    /// Look up the meeting of the open mail, quietly: an ordinary mail is no error.
    pub(crate) fn load_invite(&mut self, id: &str, cx: &mut Context<Self>) {
        self.propose_forget(Some(id));
        self.look_up_invite(id, cx);
    }

    /// The lookup only, for a mail in its own window (a form in the main one stays).
    pub(crate) fn look_up_invite(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.demo || self.invites.get(id).is_some_and(|x| !x.ask_again) {
            return;
        }
        let Some(h) = self.handle.clone() else {
            return;
        };
        if self.invites.len() > MAX_CACHED {
            self.invites.clear();
        }
        let mid = id.to_owned();
        let reactions = self.reactions_possible();
        let job = self.rt.spawn(async move {
            mail::extras::mail_extras(&h, &mid, reactions).await
        });
        self.invite_arrives(id, job, TRY_AGAIN.to_vec(), cx);
    }

    /// The answer of a lookup. One that failed is tried again as long as the mail is open,
    /// the session can just be waking up.
    fn invite_arrives(
        &mut self,
        id: &str,
        job: tokio::task::JoinHandle<anyhow::Result<mail::extras::MailExtras>>,
        waits: Vec<u64>,
        cx: &mut Context<Self>,
    ) {
        let mid = id.to_owned();
        let generation = self.account_gen;
        cx.spawn(async move |this, cx| {
            let unknown = || mail::extras::MailExtras { ask_again: true, ..Default::default() };
            let (found, failed) = match job.await {
                Ok(Ok(x)) => (x, false),
                Ok(Err(e)) => {
                    tracing::warn!("invite lookup failed, {} tries left: {e:#}", waits.len());
                    (unknown(), true)
                }
                Err(_) => (unknown(), true),
            };
            let _ = this.update(cx, |s, cx| {
                // an other account is open now, there this id can be a other mail
                if s.account_gen != generation {
                    return;
                }
                s.invites.insert(mid.clone(), found);
                s.receipt_arrived(&mid, cx);
                // a trusted sender passed the check: now the pictures may come
                let open = s.body.as_ref().is_some_and(|b| b.id == mid);
                if open && s.sender_trusted(&mid) {
                    s.render_mail(false, cx);
                }
                cx.notify();
            });
            let Some((wait, later)) = waits.split_first().filter(|_| failed) else {
                return;
            };
            cx.background_executor()
                .timer(std::time::Duration::from_secs(*wait))
                .await;
            let _ = this.update(cx, |s, cx| {
                let open = s.body.as_ref().is_some_and(|b| b.id == mid);
                // the open mail belongs to the account that is on now
                let Some(h) = s.handle.clone().filter(|_| open) else {
                    return;
                };
                let (ask, reactions) = (mid.clone(), s.reactions_possible());
                let job = s.rt.spawn(async move {
                    mail::extras::mail_extras(&h, &ask, reactions).await
                });
                s.invite_arrives(&mid, job, later.to_vec(), cx);
            });
        })
        .detach();
    }

    fn invite_answer(&mut self, mail: &str, answer: Response, cx: &mut Context<Self>) {
        let Some(e) = self.invites.get_mut(mail).and_then(|x| x.event.as_mut()) else {
            return;
        };
        // shown at once, the calendar reloads when the server said yes
        e.response = answer;
        let (id, cal) = (e.id.clone(), e.calendar_id.clone());
        self.cal_respond(id, &cal, answer, cx);
        cx.notify();
    }

    fn invite_in_calendar(&mut self, mail: &str, cx: &mut Context<Self>) {
        let Some(e) = self.invites.get(mail).and_then(|x| x.event.as_ref()) else {
            return;
        };
        let (id, start) = (e.id.clone(), e.start);
        self.cal.anchor = chrono::DateTime::from_timestamp(start, 0)
            .map(|t| t.with_timezone(&Local).date_naive());
        self.open_calendar(cx);
        self.cal.open = (!id.is_empty()).then_some(id);
        cx.notify();
    }

    /// The card, None when the open mail is no invite (or not known yet).
    pub(crate) fn invite_card(
        &self,
        mail: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let e = self.invites.get(mail)?.event.as_ref()?;
        let gone = e.is_cancelled;
        // a canceled meeting: a red label on top, the time struck through and grey
        let mut info = v_flex().gap_1().min_w_0().flex_1().when(gone, |v| {
            v.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.danger)
                    .child(tr!("Canceled")),
            )
        });
        info = info.child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .when(gone, |d| d.line_through().text_color(p.muted))
                .child(SharedString::from(when_text(e))),
        );
        if !e.location.is_empty() {
            info = info.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(e.location.clone()),
            );
        }
        if !e.organizer.is_empty() {
            info = info.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Organizer: {organizer}", organizer = e.organizer)),
            );
        }
        let tone = if gone { p.danger } else { p.accent };
        let mut buttons = self.invite_buttons(mail, e, p, cx);
        // organizer: a answer that proposes a other time
        if let Some(pr) = self.invites.get(mail).and_then(|x| x.proposal).filter(|_| e.is_organizer && !gone) {
            info = info.child(self.proposal_row(mail, e, pr, p, cx));
        }
        if let Some(panel) = self.propose_panel(mail, p, cx) {
            buttons = h_flex().w_full().child(v_flex().w_full().child(buttons).child(panel));
        }
        Some(
            h_flex()
                .items_stretch()
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .overflow_hidden()
                .bg(p.raised)
                // a small stripe on the left in the colour of the state
                .child(div().flex_none().w(gpui::px(3.)).bg(tone))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .p_3()
                        .items_start()
                        .child(div().pt(gpui::px(2.)).text_color(tone).child(IconName::Calendar))
                        // the buttons under the text, not under the icon
                        .child(info.child(buttons)),
                ),
        )
    }

    /// Answer, join and calendar buttons of the card. A canceled meeting only gets
    /// remove and show, joining it has no sense anymore.
    fn invite_buttons(&self, mail: &str, e: &Event, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut buttons = h_flex().w_full().gap_2().flex_wrap().pt_2();
        if e.is_cancelled {
            if !e.id.is_empty() {
                let ev = e.clone();
                buttons = buttons.child(
                    Button::new("inv-remove")
                        .outline()
                        .icon(IconName::Trash)
                        .label(tr!("Remove from calendar"))
                        .small()
                        .tooltip(tr!("The organizer canceled it, take it out of your calendar"))
                        .on_click(cx.listener(move |this, _, _, cx| this.cal_delete(&ev, cx))),
                );
            }
        } else if e.id.is_empty() {
            // times out of the mail itself, there is no calendar item to answer on
            buttons = buttons.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("This meeting is not in your calendar yet")),
            );
        } else if !e.is_organizer {
            if let Some(t) = answer_text(e.response) {
                buttons = buttons.child(div().text_sm().text_color(p.muted).child(t));
            }
            for (key, label, icon, answer) in [
                ("inv-yes", tr!("Accept"), IconName::Check, Response::Accepted),
                (
                    "inv-maybe",
                    tr!("Tentative"),
                    IconName::CircleQuestionMark,
                    Response::TentativelyAccepted,
                ),
                ("inv-no", tr!("Decline"), IconName::Close, Response::Declined),
            ] {
                let m = mail.to_owned();
                buttons = buttons.child(
                    Button::new(key)
                        .icon(icon)
                        .label(label)
                        .small()
                        .when(e.response == answer, |b| b.primary())
                        .when(e.response != answer, |b| b.outline())
                        .tooltip(tr!("{label} and let the organizer know", label = label))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.invite_answer(&m, answer, cx)),
                        ),
                );
            }
            // like outlook: only when the organizer allows other times, and not for a
            // meeting that is over, all day or the whole series
            let m = mail.to_owned();
            let off = e.new_times_off;
            let can = e.can_propose(chrono::Utc::now().timestamp());
            buttons = buttons.when(can, |b| b.child(
                Button::new("inv-propose")
                    .outline()
                    .icon(IconName::Clock)
                    .label(tr!("Propose new time"))
                    .small()
                    .disabled(off)
                    .tooltip(if off {
                        tr!("The organizer does not allow new time proposals")
                    } else {
                        tr!("Answer tentative or decline and propose another time")
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.propose_open(&m, window, cx))),
            ));
        }
        if let Some(url) = e.online_meeting_url.clone().filter(|_| !e.is_cancelled) {
            buttons = buttons.child(
                Button::new("inv-join")
                    .outline()
                    .icon(IconName::ExternalLink)
                    .label(tr!("Join"))
                    .small()
                    .tooltip(tr!("Join the online meeting, Settings > Calendar says where"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_link(&url, cx))),
            );
        }
        let m = mail.to_owned();
        buttons = buttons.child(
            // on the right side, apart from the answers. Also when it wraps to a own line
            div().ml_auto().child(
                // without a calendar item it opens on the day, to see if you are free
                Button::new("inv-cal")
                    .outline()
                    .icon(IconName::Calendar)
                    .label(tr!("Show in calendar"))
                    .small()
                    .tooltip(tr!("Open this meeting in the calendar"))
                    .on_click(cx.listener(move |this, _, _, cx| this.invite_in_calendar(&m, cx))),
            ),
        );
        buttons
    }

    /// The server could not confirm the sender and the user did not mark it as real.
    /// The warning box and the Unverified badge in the header both ask this
    pub(crate) fn sender_warned(&self, mail: &str, from: &str) -> bool {
        let failed = self
            .invites
            .get(mail)
            .is_some_and(|x| matches!(x.sender, mail::extras::SenderCheck::Failed { .. }));
        if !failed {
            return false;
        }
        let addr = from.trim().to_ascii_lowercase();
        // the user said this sender is real (issue 5: internal alert mails without
        // spf or dkim). In Junk the warning stays, there it is a reason more. A
        // unknown folder counts as junk here, maybe_junk, like the pictures
        addr.is_empty()
            || self.maybe_junk(mail)
            || !self.settings.mail.verified_senders.contains(&addr)
    }

    /// The warning on top of a mail whose sender the server could not verify.
    pub(crate) fn sender_warning(
        &self,
        mail: &str,
        from: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.sender_warned(mail, from) {
            return None;
        }
        let mail::extras::SenderCheck::Failed { reason } = &self.invites.get(mail)?.sender else {
            return None;
        };
        let addr = from.trim().to_ascii_lowercase();
        let junk = self.in_junk(mail);
        let mut col = v_flex().gap_1().min_w_0().child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr!("Unverified sender")),
        );
        col = col.child(div().text_sm().child(
            tr!("The mail server could not confirm this mail comes from who it says. \
             Be careful with links, attachments and requests for money or passwords."),
        ));
        // the open details show the checks one by one
        if !reason.is_empty() && self.verify_open.as_deref() != Some(mail) {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("Why: {reason}", reason = crate::sender_verify::plain_reason(reason))),
            );
        }
        if !junk {
            // where the folder is unknown a mark would not help, maybe_junk keeps the warning
            let open = self.verify_open.as_deref() == Some(mail) || self.maybe_junk(mail);
            col = col.child(
                h_flex()
                    .pt_1()
                    .gap_2()
                    .child(
                    Button::new("warn-report")
                        .outline()
                        .icon(IconName::ShieldAlert)
                        .label(tr!("Report junk"))
                        .small()
                        .tooltip(tr!("Move this mail to Junk, the server learns from it"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.move_targets(mail::MoveTarget::Junk, cx)
                        })),
                    )
                    .when(!addr.is_empty() && !open, |row| {
                        let mail = mail.to_owned();
                        row.child(
                            Button::new("warn-verify")
                                .outline()
                                .icon(IconName::BadgeCheck)
                                .label(tr!("Verify sender…"))
                                .small()
                                .tooltip(tr!("See what the server checked, then mark the sender as verified"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_verify(&mail, cx)
                                })),
                        )
                    }),
            );
            if let Some(details) = self.sender_details(mail, &addr, p, cx) {
                col = col.child(details);
            }
        }
        Some(
            h_flex()
                .gap_3()
                .items_start()
                .p_3()
                .border_1()
                .border_color(p.danger)
                .rounded_md()
                .child(div().text_color(p.danger).child(IconName::TriangleAlert))
                .child(col),
        )
    }

    /// The mail is in the Junk folder of its account. Also for a mail that is not open,
    /// drawing ahead asks it for the ones around it.
    pub(crate) fn in_junk(&self, mail: &str) -> bool {
        self.folder_of_mail(mail).is_some_and(|f| self.junk_folder(f))
    }

    /// Like `in_junk`, a mail that is nowhere on the screen any more counts as junk: no
    /// pictures from the internet when we do not know where it is.
    pub(crate) fn maybe_junk(&self, mail: &str) -> bool {
        self.folder_of_mail(mail).is_none_or(|f| self.junk_folder(f))
    }

    fn folder_of_mail(&self, mail: &str) -> Option<&str> {
        self.selected()
            .filter(|m| m.id == mail)
            .or_else(|| self.visible_messages().iter().find(|m| m.id == mail))
            .or_else(|| self.thread.iter().find(|m| m.id == mail))
            .or_else(|| self.outside.as_ref().filter(|m| m.id == mail))
            .map(|m| m.folder_id.as_str())
    }

    pub(crate) fn junk_folder(&self, folder: &str) -> bool {
        is_junk(folder, std::iter::once(&self.folder_ranks).chain(self.others.iter().map(|o| &o.ranks)))
    }

    /// The bar on a mail in Junk: links and pictures stay off, and a way back.
    pub(crate) fn junk_bar(&self, mail: &str, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.in_junk(mail) {
            return None;
        }
        Some(
            h_flex()
                .gap_3()
                .items_center()
                .flex_wrap()
                .px_3()
                .py_2()
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .text_sm()
                .child(div().text_color(p.muted).child(IconName::ShieldAlert))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(tr!("This mail is in Junk. Pictures from the internet stay blocked.")),
                )
                .child(
                    Button::new("not-junk")
                        .outline()
                        .label(tr!("It's not junk"))
                        .small()
                        .tooltip(tr!("Move it back to the Inbox"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.move_targets(mail::MoveTarget::Inbox, cx)
                        })),
                ),
        )
    }

    /// Pictures of this mail may load without asking: a trusted sender, and only when
    /// the server did not flag the sender (a faked address must not get through).
    pub(crate) fn sender_trusted(&self, mail: &str) -> bool {
        let Some(m) = self.selected().filter(|m| m.id == mail) else {
            return false;
        };
        // the check must be in first, before that a faked address could pass
        let Some(x) = self.invites.get(mail) else {
            return false;
        };
        let flagged = matches!(x.sender, mail::extras::SenderCheck::Failed { .. });
        let addr = m.from_address.to_ascii_lowercase();
        !flagged
            && !addr.is_empty()
            && !self.in_junk(mail)
            && self.settings.mail.trusted_senders.contains(&addr)
    }

    /// No "Unverified sender" warning anymore for this address.
    pub(crate) fn verify_sender(&mut self, addr: &str, cx: &mut Context<Self>) {
        let addr = addr.trim().to_ascii_lowercase();
        if addr.is_empty() {
            return;
        }
        let (shown, add) = (addr.clone(), addr);
        self.update_settings(
            move |s| {
                if !s.mail.verified_senders.contains(&add) {
                    s.mail.verified_senders.push(add);
                }
            },
            cx,
        );
        // the settings keep only real looking addresses, say it when this one is not
        self.notice = Some(if self.settings.mail.verified_senders.contains(&shown) {
            tr!("No more unverified warning for {shown}", shown = shown)
        } else {
            tr!("{shown} is not a full address, the warning stays", shown = shown)
        });
        cx.notify();
    }

    /// Always load pictures from the sender of the open mail.
    pub(crate) fn trust_sender(&mut self, cx: &mut Context<Self>) {
        let Some(addr) = self.selected().map(|m| m.from_address.to_ascii_lowercase()) else {
            return;
        };
        if addr.is_empty() {
            return;
        }
        let shown = addr.clone();
        self.update_settings(
            move |s| {
                if !s.mail.trusted_senders.contains(&addr) {
                    s.mail.trusted_senders.push(addr);
                }
            },
            cx,
        );
        self.notice = Some(tr!("Pictures from {shown} now always load", shown = shown));
        self.render_mail(true, cx);
    }
}

/// Junk is rank 4 of the well-known folders, each account has its own list.
fn is_junk<'a>(folder: &str, mut ranks: impl Iterator<Item = &'a std::collections::HashMap<String, u32>>) -> bool {
    ranks.any(|r| r.get(folder) == Some(&4))
}

#[cfg(test)]
mod junk_tests {
    use super::is_junk;

    #[test]
    fn junk_of_every_account_counts() {
        let one = std::collections::HashMap::from([("inbox".to_owned(), 0), ("spam".to_owned(), 4)]);
        let two = std::collections::HashMap::from([("other-spam".to_owned(), 4)]);
        let junk = |f| is_junk(f, [&one, &two].into_iter());
        assert!(junk("spam") && junk("other-spam"));
        assert!(!junk("inbox") && !junk("unknown"));
    }
}
