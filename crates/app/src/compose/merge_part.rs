// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mail merge: one mail with {{fields}} in it, sent to each person of a CSV file apart.
//! The outbox sends them one by one, see outbox/merge.rs.

use lang::{tr, trc, trn};
use std::io::Read as _;
use std::path::Path;

use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement as _, PathPromptOptions, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::merge::{MAX_FILE_BYTES, MergeList, TOO_LONG, Text, fields, fill};
use mail::{ComposeKind, Draft};

use super::focus_field::Field;
use super::{ComposeView, checks};
use crate::theme::Palette;

/// the files of the mail go with every copy, and all copies wait on this computer
const MAX_ALL_FILES: usize = 50 * 1024 * 1024;
/// buttons of a wide list do not push the text off the screen
const MAX_BUTTONS: usize = 12;
const PREVIEW: usize = 160;

#[derive(Default)]
pub(super) struct Merge {
    list: Option<(String, MergeList)>,
    /// the question before it goes, one line each, with the fingerprint of the mail it is
    /// about
    ask: Option<(Vec<String>, u64)>,
    /// the mails are being made
    working: bool,
    /// counts the picked files, only the last one counts
    pick: u32,
    /// what came of it, after the list is done
    done: Option<String>,
}

/// The text and the files, every mail has them.
fn files_size(d: &Draft) -> usize {
    d.attachments.iter().map(|a| a.bytes.len()).sum::<usize>() + d.body.len()
}

/// Why this mail can not go as a mail merge.
fn cannot(d: &Draft, people: usize) -> Option<&'static str> {
    if !(d.to.is_empty() && d.cc.is_empty() && d.bcc.is_empty()) {
        return Some(tr!("The list says who gets this mail. Take the people out of To, Cc and Bcc first"));
    }
    if d.pgp.is_some() || d.smime.is_some() || d.sealed_quote {
        return Some(tr!("A mail merge can not be signed or encrypted. Switch that off first"));
    }
    if d.send_at.is_some() {
        return Some(tr!("A mail merge can not be scheduled. Take the send time off first"));
    }
    if d.remind_at.is_some() {
        return Some(tr!("A mail merge can not have a reminder. Take it off first"));
    }
    if files_size(d).saturating_mul(people) > MAX_ALL_FILES {
        return Some(tr!("The files are too big to send to this many people. Send them as a link, or make them smaller"));
    }
    None
}

/// The mail of person `i`.
fn mail_for(d: &Draft, list: &MergeList, i: usize) -> Result<Draft, String> {
    let to = list.address(i).ok_or(tr!("A person in the list has no mail address"))?;
    let value = |name: &str| list.value(i, name).map(str::to_owned);
    let kind = if d.html { Text::Html } else { Text::Plain };
    // looked at for all before the first one goes, else the list is sent for a part
    let long = || tr!("The mail to {to} gets too long with the text of the list", to = to);
    let which = |e: String| if e == TOO_LONG { long() } else { e };
    // a character is 4 bytes at most
    let subject = fill(&d.subject, Text::Line, mail::MAX_SUBJECT_CHARS * 4, value).map_err(which)?;
    let body = fill(&d.body, kind, mail::MAX_BODY_BYTES, value).map_err(which)?;
    if subject.chars().count() > mail::MAX_SUBJECT_CHARS {
        return Err(long());
    }
    Ok(Draft {
        to: vec![to.to_owned()],
        subject,
        body,
        // these are of the one mail it was made from
        outbox_id: None,
        maybe_sent: None,
        leaving: Vec::new(),
        ..d.clone()
    })
}

/// One for each person. The text of the list makes them bigger, so `max` is counted again.
fn all_mails(d: &Draft, list: &MergeList, max: usize) -> Result<Vec<Draft>, String> {
    let mut total = 0;
    let mut out = Vec::with_capacity(list.len());
    for i in 0..list.len() {
        let mail = mail_for(d, list, i)?;
        total += files_size(&mail);
        if total > max {
            return Err(tr!("The mails get too big together with the text of the list. Make the mail or the list smaller").into());
        }
        out.push(mail);
    }
    Ok(out)
}

/// What to know before a yes: who gets it, the first mail, and what looks forgotten.
fn question(d: &Draft, text: &str, list: &MergeList, warn: &[&str]) -> Result<Vec<String>, String> {
    let first = mail_for(d, list, 0)?;
    let text = fill(text, Text::Plain, mail::MAX_BODY_BYTES, |n| list.value(0, n).map(str::to_owned))?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let more = if text.chars().count() > PREVIEW { "..." } else { "" };
    let short: String = text.chars().take(PREVIEW).collect();
    let mut out = vec![
        tr!("Send {n} mails, one to each person of the list?", n = list.len()),
        tr!("The first one, to {to}: \"{subject}\" {short}{more}", to = first.to.join(", "), subject = first.subject, short = short, more = more),
        tr!("The addresses come from the column \"{column}\".", column = list.email_column()),
    ];
    let mut used = fields(&d.subject, Text::Line)?;
    used.extend(fields(&d.body, if d.html { Text::Html } else { Text::Plain })?);
    if used.is_empty() {
        out.push(tr!("There is no field in this mail: everybody gets the same text.").into());
    }
    let mut told: Vec<String> = Vec::new();
    for f in used {
        let empty = (0..list.len()).filter(|&i| list.value(i, &f).is_none_or(str::is_empty)).count();
        if empty > 0 && !told.contains(&f) {
            out.push(tr!("\"{f}\" is empty for {empty} of them, there it stays blank.", f = f, empty = empty));
            told.push(f);
        }
    }
    out.extend(warn.iter().map(|w| (*w).to_owned()));
    Ok(out)
}

fn read_file(path: &Path) -> Result<MergeList, String> {
    let broken = |e: std::io::Error| {
        tracing::info!("mail merge: the list was not read: {e}");
        tr!("This file could not be read").to_owned()
    };
    let mut bytes = Vec::new();
    // one more than allowed: read_list then says it is too big
    std::fs::File::open(path)
        .map_err(broken)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(broken)?;
    mail::merge::read_list(&bytes)
}

fn people(n: usize) -> String {
    trn!(n, "{n} person", "{n} people")
}

fn left_out(list: &MergeList) -> Option<String> {
    let bad = (list.bad > 0).then(|| tr!("{bad} without a valid address", bad = list.bad));
    let doubles = (list.doubles > 0).then(|| tr!("{doubles} double", doubles = list.doubles));
    let all: Vec<String> = bad.into_iter().chain(doubles).collect();
    (!all.is_empty()).then(|| tr!("left out: {all}", all = all.join(", ")))
}

impl ComposeView {
    /// "Mail merge" in the ribbon, only on a new mail.
    pub(super) fn merge_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.started_as(), ComposeKind::New) {
            return None;
        }
        Some(
            Button::new("compose-merge")
                .icon(IconName::Users)
                .label(tr!("Mail merge"))
                .small()
                .ghost()
                .tooltip(tr!("Send this mail to each person of a list (a CSV file), with their own name in it"))
                .on_click(cx.listener(|v, _, window, cx| v.pick_merge(window, cx)))
                .into_any_element(),
        )
    }

    /// The mails are being made: closing now would throw them away without a word.
    pub(super) fn merge_keeps_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.merge.working {
            self.status = Some(tr!("The mails are being made, a moment...").into());
            cx.notify();
        }
        self.merge.working
    }

    pub(super) fn merge_working(&self) -> bool {
        self.merge.working
    }

    pub(super) fn merging(&self) -> bool {
        self.merge.list.is_some()
    }

    fn pick_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.merge.working {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let name = file_name(&path);
            let Ok(pick) = this.update(cx, |v, _| {
                v.merge.pick += 1;
                v.merge.pick
            }) else {
                return;
            };
            let read = cx.background_executor().spawn(async move { read_file(&path) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.merge.pick == pick {
                    v.set_merge(name, read, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn set_merge(&mut self, name: String, read: Result<MergeList, String>, cx: &mut Context<Self>) {
        // the mails of the list before are being made now
        if self.merge.working {
            return;
        }
        match read {
            Ok(list) => {
                self.error = None;
                self.merge = Merge { list: Some((name, list)), pick: self.merge.pick, ..Merge::default() };
            }
            Err(e) => self.error = Some(format!("{name}: {e}")),
        }
        cx.notify();
    }

    fn insert_field(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let field = format!("{{{{{name}}}}}");
        // the cursor of a new mail is in To: never there, the list says who gets it
        if self.focus_memo.last != Field::Subject || !self.insert_at_focus(&field, Some(window), cx) {
            let text = self.editor.read(cx).focus.clone();
            window.focus(&text, cx);
            self.editor.update(cx, |e, cx| e.insert_text(&field, cx));
        }
        self.merge.ask = None;
        cx.notify();
    }

    /// Send with a list: look if it can go, then the question.
    pub(super) fn merge_ask(&mut self, cx: &mut Context<Self>) {
        // also not while it goes out as a normal mail, that closes this window
        if self.merge.working || self.sending {
            return;
        }
        self.merge.ask = None;
        self.error = None;
        // a drawing left on the canvas goes along, like with a normal Send
        self.draw_flush(cx);
        match self.merge_question(cx) {
            Ok(ask) => self.merge.ask = Some(ask),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// Everything that has to be right, also looked at again after the yes.
    fn merge_question(&self, cx: &Context<Self>) -> Result<(Vec<String>, u64), String> {
        let Some((_, list)) = &self.merge.list else { return Err(tr!("Pick the list again").into()) };
        if self.uploads_busy() > 0 {
            return Err(tr!("A file is still being added. Wait for that, then Send again").into());
        }
        if self.uploads_failed() {
            return Err(tr!("A file did not upload. Retry it or remove it first.").into());
        }
        let draft = self.draft(cx);
        if let Some(why) = cannot(&draft, list.len()) {
            return Err(why.into());
        }
        if self.dref.as_ref().is_some_and(|r| !mail::can_leave_server(&draft, r)) {
            return Err(tr!("A file of this mail is only in the draft on the server, a mail merge can not take it along. Take it off first").into());
        }
        // Reply to and the rest, like any other mail
        self.check(&mail_for(&draft, list, 0)?)?;
        let text = self.editor.read(cx).text();
        let has_files = !draft.attachments.is_empty() || !draft.links.is_empty();
        let warn = checks::send_warnings(&draft.subject, &text, has_files);
        Ok((question(&draft, &text, list, &warn)?, super::fingerprint(&draft)))
    }

    /// The yes: a mail for each person into the outbox. This one stays open, it is the text
    /// they were made from.
    fn merge_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.merge.working || self.sending {
            return;
        }
        let asked = self.merge.ask.take();
        self.draw_flush(cx);
        // changed after the question: ask again with how it is now
        match self.merge_question(cx) {
            Ok(now) if Some(&now) == asked.as_ref() => {}
            Ok(now) => {
                self.merge.ask = Some(now);
                cx.notify();
                return;
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        }
        if self.waits_for_account(cx) {
            return;
        }
        let Some((_, list)) = self.merge.list.clone() else { return };
        self.merge.working = true;
        cx.notify();
        let bake = self.sent_draft(self.draft(cx), cx);
        let account = self.account.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (draft, failed) = bake.await;
            let made = cx
                .background_executor()
                .spawn(async move {
                    // with the pictures of the signature in it now
                    if let Some(why) = cannot(&draft, list.len()) {
                        return Err(why.into());
                    }
                    all_mails(&draft, &list, MAX_ALL_FILES)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.merge.working = false;
                // Discard came first
                if v.discard_armed {
                    return;
                }
                let queued = made.and_then(|mails| {
                    let n = mails.len();
                    v.shell
                        .update(cx, |s, cx| s.queue_merge(&account, mails, cx))
                        .map_err(|_| tr!("The main window is closed, nothing was sent").to_owned())?
                        .map(|()| n)
                });
                match queued {
                    Ok(n) => {
                        let pictures = if failed > 0 { tr!(" The effects of some pictures could not be drawn, they went without.") } else { "" };
                        v.merge = Merge {
                            done: Some(tr!(
                                "{n} mails are in the Local outbox and go out one by one, Stop is in the status bar. \
                                 This mail stays open: it is your text, it is not sent itself.{pictures}", n = n, pictures = pictures)),
                            pick: v.merge.pick,
                            ..Merge::default()
                        };
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The list, its fields, and the question when Send was pressed.
    pub(super) fn merge_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let frame = |d: Div| {
            d.mx_4().mb_1().px_3().py_2().gap_2().border_1().rounded_md().text_sm()
        };
        if let Some(done) = &self.merge.done {
            return Some(
                frame(h_flex()).border_color(p.border).bg(p.selected).items_center().child(div().flex_1().min_w_0().child(done.clone())).child(
                    Button::new("merge-done").label("OK").small().outline().on_click(cx.listener(|v, _, _, cx| {
                        v.merge.done = None;
                        cx.notify();
                    })),
                ),
            );
        }
        let (name, list) = self.merge.list.as_ref()?;
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(tr!("Mail merge: {n}, {name}", n = people(list.len()), name = name)),
            )
            .children(left_out(list).map(|t| div().flex_none().text_color(p.muted).child(t)))
            .child(
                Button::new("merge-off")
                    .label(tr!("Remove list"))
                    .small()
                    .ghost()
                    .disabled(self.merge.working)
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.merge = Merge { pick: v.merge.pick + 1, ..Merge::default() };
                        cx.notify();
                    })),
            );
        let columns = h_flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .child(div().text_color(p.muted).child(tr!("Put in the mail:")))
            .children(list.columns.iter().take(MAX_BUTTONS).enumerate().map(|(i, c)| {
                let col = c.clone();
                Button::new(("merge-field", i))
                    .label(short(c))
                    .xsmall()
                    .outline()
                    .on_click(cx.listener(move |v, _, window, cx| v.insert_field(&col, window, cx)))
            }))
            .when(list.columns.len() > MAX_BUTTONS, |d| {
                d.child(div().text_color(p.muted).child(tr!("or type {field}", field = format!("{{{{{}}}}}", tr!("the name of a column")))))
            });
        // it stands out only when it asks something
        let (line, back) = if self.merge.ask.is_some() { (p.accent, p.selected) } else { (p.border, p.surface) };
        let bar = frame(v_flex()).border_color(line).bg(back).child(head).child(columns);
        if self.merge.working {
            return Some(bar.child(div().text_color(p.muted).child(tr!("Making the mails..."))));
        }
        Some(bar.children(self.merge.ask.as_ref().map(|(lines, _)| {
            h_flex()
                .gap_3()
                .items_center()
                .pt_2()
                .border_t_1()
                .border_color(p.border)
                .child(v_flex().flex_1().min_w_0().children(lines.iter().enumerate().map(|(i, l)| {
                    div().when(i > 0, |d| d.text_color(p.muted)).child(l.clone())
                })))
                .child(
                    Button::new("merge-go")
                        .label(tr!("Send {n}", n = list.len()))
                        .small()
                        .primary()
                        .on_click(cx.listener(|v, _, window, cx| v.merge_go(window, cx))),
                )
                .child(Button::new("merge-no").label(trc!("send|Cancel")).small().outline().on_click(cx.listener(|v, _, _, cx| {
                    v.merge.ask = None;
                    cx.notify();
                })))
        })))
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| tr!("The list").into(), |n| n.to_string_lossy().into_owned())
}

fn short(column: &str) -> String {
    let more = if column.chars().count() > 30 { "..." } else { "" };
    format!("{}{more}", column.chars().take(30).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> MergeList {
        mail::merge::read_list("Name;Mail;Town\nAnn;ann@example.com;Gent\nBob & co;bob@example.com;\n".as_bytes()).unwrap()
    }

    fn draft() -> Draft {
        Draft {
            subject: "Hi {{name}}".into(),
            body: "<div>Dear {{Name}} of {{Town}}</div>".into(),
            html: true,
            leaving: vec!["old".into()],
            maybe_sent: Some("mark".into()),
            ..Draft::default()
        }
    }

    #[test]
    fn each_person_gets_the_own_mail() {
        let m = mail_for(&draft(), &list(), 1).unwrap();
        assert_eq!(m.to, ["bob@example.com"]);
        assert_eq!((m.subject.as_str(), m.body.as_str()), ("Hi Bob & co", "<div>Dear Bob &amp; co of </div>"));
        assert!(m.leaving.is_empty() && m.maybe_sent.is_none());
        let wrong = Draft { body: "{{Nmae}}".into(), ..draft() };
        assert!(mail_for(&wrong, &list(), 0).unwrap_err().contains("Nmae"));
        assert!(mail_for(&draft(), &list(), 2).is_err());
        let long = Draft { subject: format!("{{{{Name}}}}{}", "x".repeat(mail::MAX_SUBJECT_CHARS)), ..draft() };
        assert!(mail_for(&long, &list(), 0).unwrap_err().contains("too long"));
    }

    #[test]
    fn all_together_have_a_limit() {
        let mails = all_mails(&draft(), &list(), MAX_ALL_FILES).unwrap();
        assert_eq!(mails.len(), 2);
        let size = mails.iter().map(files_size).sum::<usize>();
        assert!(all_mails(&draft(), &list(), size).is_ok());
        assert!(all_mails(&draft(), &list(), size - 1).unwrap_err().contains("too big"));
    }

    #[test]
    fn the_question_tells_what_will_go() {
        let q = question(&draft(), "Dear {{Name}}\nof {{Town}}", &list(), &["No subject"]).unwrap();
        assert_eq!(q[0], "Send 2 mails, one to each person of the list?");
        assert_eq!(q[1], "The first one, to ann@example.com: \"Hi Ann\" Dear Ann of Gent");
        assert_eq!(q[2], "The addresses come from the column \"Mail\".");
        assert_eq!(q[3], "\"Town\" is empty for 1 of them, there it stays blank.");
        assert_eq!(q[4], "No subject");
        let same = Draft { subject: "Hi".into(), body: "all".into(), ..draft() };
        assert!(question(&same, "all", &list(), &[]).unwrap()[3].contains("same text"));
    }

    #[test]
    fn what_does_not_go_together() {
        assert!(cannot(&draft(), 2).is_none());
        let no = |d: Draft| cannot(&d, 2).is_some();
        assert!(no(Draft { to: vec!["a@example.com".into()], ..draft() }));
        assert!(no(Draft { bcc: vec!["a@example.com".into()], ..draft() }));
        assert!(no(Draft { send_at: Some(1), ..draft() }));
        assert!(no(Draft { remind_at: Some(1), ..draft() }));
        assert!(no(Draft { sealed_quote: true, ..draft() }));
        let file = mail::Attachment {
            name: "a.pdf".into(),
            content_type: "application/pdf".into(),
            bytes: vec![0; 1024 * 1024],
            inline_id: None,
        };
        let with = Draft { attachments: vec![file], ..draft() };
        // 50 MB, and the text counts too
        assert!(cannot(&with, 49).is_none());
        assert!(cannot(&with, 50).is_some());
    }

    #[test]
    fn says_who_is_left_out() {
        assert_eq!(left_out(&list()), None);
        let l = mail::merge::read_list(b"Mail\na@example.com\na@example.com\nx\n").unwrap();
        assert_eq!(left_out(&l).unwrap(), "left out: 1 without a valid address, 1 double");
    }
}
