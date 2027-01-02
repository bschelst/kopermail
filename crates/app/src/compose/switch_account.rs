// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! An other account for a mail that is being written. The signature, templates, signing and
//! automatic copies of the new account come along, what was typed stays.

use gpui::{App, Context};
use lang::tr;
use mail::ComposeKind;
use richtext::Doc;

use super::format::snippet_html;
use super::tpl_part::quote_start;
use super::{ComposeView, auto_copies, from_part, smime_part};
use crate::state::Shell;

/// PGP and S/MIME of a mail, never both
type Seals = (Option<mail::PgpMode>, Option<mail::SmimeMode>);

/// The signature in the editor: where it is in the flat text, as bytes.
type Range = (usize, usize);

/// A stored signature like it is in the editor.
fn sig_doc(text: &str) -> Doc {
    richtext::from_html(&snippet_html(text))
}

/// The pictures in the bytes `a..b` of the flat text. Two pictures are the same character
/// there, only the id tells them apart.
fn pictures_in(doc: &Doc, (a, b): Range) -> Vec<&str> {
    let mut at = 0;
    let mut out = Vec::new();
    for block in &doc.blocks {
        for run in &block.runs {
            if at >= a && at < b && let Some(id) = &run.style.image {
                out.push(id.as_str());
            }
            at += run.text.len();
        }
        at += 1;
    }
    out
}

/// Where this signature is above the quoted mail: whole lines, the last one counts.
fn find_sig(doc: &Doc, sig: &Doc) -> Option<Range> {
    let flat = doc.flat_text();
    let end = quote_start(&flat).unwrap_or(flat.len());
    let all = sig.flat_text();
    // a draft that was saved can have lost the empty lines around it
    let was = all.trim_matches('\n');
    if was.trim().is_empty() {
        return None;
    }
    let want = pictures_in(sig, (0, all.len()));
    flat[..end]
        .rmatch_indices(was)
        .map(|(a, m)| (a, a + m.len()))
        .find(|&(a, b)| {
            (a == 0 || flat[..a].ends_with('\n'))
                && (b == flat.len() || flat[b..].starts_with('\n'))
                && pictures_in(doc, (a, b)) == want
        })
}

/// Where the signature to replace is.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    At(usize, usize),
    /// there is none
    Nowhere,
    /// there should be one, but not like we know it
    Changed,
}

/// `put` are the ones we put in this mail. Not known for a mail that was opened again: then
/// one of the account (`defaults`), and with an other one of `all` in it the text stays.
fn sig_place(doc: &Doc, put: Option<&[String]>, defaults: &[String], all: &[settings::Signature]) -> Place {
    let known = put.unwrap_or(defaults);
    let mut known: Vec<&String> = known.iter().collect();
    if put.is_none() {
        // a short one can be the last line of a long one
        known.sort_by_key(|t| std::cmp::Reverse(t.len()));
    }
    if let Some((a, b)) = known.iter().find_map(|t| find_sig(doc, &sig_doc(t))) {
        return Place::At(a, b);
    }
    let other = put.is_none() && all.iter().any(|s| find_sig(doc, &sig_doc(&s.text)).is_some());
    if other || !known.is_empty() { Place::Changed } else { Place::Nowhere }
}

/// What goes out of the text and what comes in its place. `new` None: the account has no
/// signature, the empty line above the old one goes too then.
fn sig_change(flat: &str, old: Option<Range>, new: Option<&str>) -> (Range, Option<Doc>) {
    match (old, new) {
        (Some(r), Some(n)) => (r, Some(sig_doc(n))),
        (Some((a, b)), None) => {
            let above = flat[..a].len() - flat[..a].trim_end_matches('\n').len();
            ((a - above.min(2), b), None)
        }
        (None, _) => {
            let at = quote_start(flat).unwrap_or(flat.len());
            let doc = new.map(|n| richtext::from_html(&format!("<div><br></div><div><br></div>{}", snippet_html(n))));
            ((at, at), doc)
        }
    }
}

/// An account in the menu of From.
pub(super) struct SendAccount {
    pub id: String,
    /// its own address
    pub me: String,
    /// its other From addresses
    pub senders: Vec<String>,
    /// the colour it has in the rest of the app
    pub color: gpui::Hsla,
}

impl Shell {
    /// The accounts a mail can go from, the open one first.
    pub(super) fn accounts_to_send_from(&self) -> Vec<SendAccount> {
        std::iter::once(&self.active_id)
            .chain(self.others.iter().map(|o| &o.id))
            .filter(|id| !self.hidden_account(id))
            .map(|id| {
                let (me, senders) = self.from_choices(id);
                let me = if me.is_empty() { self.account_name(id) } else { me };
                SendAccount { id: id.clone(), me, senders, color: self.account_mark_color(id) }
            })
            .collect()
    }

    /// Signing and encrypting a new mail of this account starts with.
    fn start_seals(&self, account: &str) -> (Seals, std::sync::Arc<smime_part::SmimeBook>) {
        let pgp = (self.settings.pgp.signs(account) && self.pgp_key_account(account).is_some())
            .then_some(mail::PgpMode::Sign);
        let (smime, book) = self.smime_compose_init(account);
        ((pgp, smime.filter(|_| pgp.is_none())), book)
    }
}

impl ComposeView {
    /// New, reply or forward as the user started it, also when it goes from an other
    /// account now.
    pub(super) fn started_as(&self) -> &ComposeKind {
        self.home.as_ref().map_or(&self.kind, |(_, kind)| kind)
    }

    /// Why this mail can not go to an other account now, None when it can.
    fn stays_with_account(&self, cx: &App) -> Option<String> {
        // a save or send on its way is of the old account
        if self.busy || self.sending || self.saving || self.retracting || self.merge_working()
            || self.people_coming || self.originals_pending()
        {
            return Some(tr!("The mail is still being saved or its files are coming in. Choose the account again in a moment").into());
        }
        let reply = !matches!(self.kind, ComposeKind::New);
        let d = self.draft(cx);
        if let Some(r) = &self.dref {
            let left = mail::only_on_server(&d, r);
            if !left.is_empty() {
                return Some(tr!(
                    "These files are only in the draft on the mail server. Attach them here again, then choose the account: {names}",
                    names = left.join(", ")));
            }
        }
        // the server would put the quote under it, and only the old one has that mail
        let quote_there = self.dref.as_ref().is_some_and(|r| !mail::can_leave_server(&d, r));
        if quote_there || (reply && !self.own_quote) {
            return Some(tr!("The text of the original mail is not here, so this mail can only go from the account it came to").into());
        }
        None
    }

    /// Write this mail from `next`, with `from` one of its other addresses.
    pub(super) fn switch_account(&mut self, next: String, from: Option<String>, cx: &mut Context<Self>) {
        if next == self.account {
            self.from = from;
            cx.notify();
            return;
        }
        self.error = None;
        self.status = None;
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        if let Some(why) = self.stays_with_account(cx) {
            self.error = Some(why);
            cx.notify();
            return;
        }
        let old = self.account.clone();
        // first: a mail that gets encrypted may not be saved readable on the way
        let seals = (self.pgp, self.smime, self.smime_book.clone());
        self.swap_seals(&next, shell.read(cx));
        if let Err(e) = self.change_mailbox(next, cx) {
            (self.pgp, self.smime, self.smime_book) = seals;
            self.error = Some(tr!("Not saved on this computer: {e}", e = e));
            cx.notify();
            return;
        }
        self.from = from_part::known_sender(&self.senders, from.as_deref());
        // a reply that was saved comes back as a new mail, its quote says what it is
        let reply = !matches!(self.started_as(), ComposeKind::New)
            || self.own_quote
            || quote_start(&self.editor.read(cx).doc().flat_text()).is_some();
        let (old_sigs, sig, copies) = {
            let s = shell.read(cx);
            let m = &s.settings.mail;
            if let Some(st) = s.store_for(&self.account) {
                self.store = st;
            }
            self.templates = m.templates_for(&self.account);
            (
                [true, false]
                    .iter()
                    .filter_map(|r| m.default_signature(&old, *r).map(|s| s.text.clone()))
                    .collect(),
                (m.default_signature(&self.account, reply).map(|s| s.text.clone()), m.signatures_for(&self.account)),
                auto_copies::copies_for(&m.auto_copies, &self.account),
            )
        };
        self.swap_copies(&copies, cx);
        self.swap_signature(old_sigs, sig.0, cx);
        self.signatures = sig.1;
        // the people lookup of before asked the old mailbox
        self._lookup = None;
        self.suggestions.clear();
        // the copy here was made before the signature changed
        if self.local_row.is_some() {
            let said = self.status.take();
            if let Err(e) = self.keep_local(cx) {
                tracing::warn!("local draft not updated: {e}");
            }
            self.status = said;
        }
        // the next autosave puts it in the Drafts of this account
        self.saved_print = None;
        tracing::info!("compose: the mail goes from an other account now");
        cx.notify();
    }

    /// Signing and encrypting like a new mail of `next`. Picked by hand or encrypted: that
    /// is for this mail, it stays.
    fn swap_seals(&mut self, next: &str, s: &Shell) {
        let was = s.start_seals(&self.account).0;
        let (now, book) = s.start_seals(next);
        let encrypts = self.pgp == Some(mail::PgpMode::Encrypt) || self.smime.is_some_and(|m| m.encrypt);
        if !encrypts && !self.sealed_quote && (self.pgp, self.smime) == was {
            (self.pgp, self.smime) = now;
        }
        self.smime_book = book;
    }

    /// The mail with its saved copies goes over. An error: nothing changed.
    fn change_mailbox(&mut self, next: String, cx: &mut Context<Self>) -> Result<(), String> {
        let old = self.account.clone();
        let before = (self.kind.clone(), self.home.clone(), self.leaving.clone());
        // the id of the original only means something in its own mailbox. Back there it is
        // a real reply again
        match self.home.take() {
            Some((account, kind)) if account == next => self.kind = kind,
            Some(home) => self.home = Some(home),
            None if matches!(self.kind, ComposeKind::New) => {}
            None => self.home = Some((old.clone(), std::mem::replace(&mut self.kind, ComposeKind::New))),
        }
        let mut leaving = std::mem::take(&mut self.leaving);
        let mut dref = self.dref.clone();
        if !self.demo && (self.local_row.is_some() || dref.is_some()) {
            if let Err(e) = self.move_to_account(next, cx) {
                (self.kind, self.home, self.leaving) = before;
                return Err(e);
            }
            // that says it goes to Drafts later, with a session it goes in a moment
            self.status = None;
        } else {
            self.account = next;
            self.refresh_handle(cx);
            self.take_from_choices(cx);
        }
        // the copy in the old mailbox goes, now that there is one here
        if self.draft(cx).encrypts() && let Some(r) = dref.take() {
            leaving.extend(r.ids());
        }
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| {
                s.erase_leaving(&old, leaving, cx);
                if let Some(r) = dref {
                    s.discard_server_draft(&old, r.ids(), cx);
                }
            });
        });
        Ok(())
    }

    /// The automatic Cc and Bcc of the old account out, the ones of the new in.
    fn swap_copies(&mut self, (cc, bcc): &(Vec<String>, Vec<String>), cx: &mut Context<Self>) {
        let old = std::mem::take(&mut self.auto_keys);
        self.recips.cc.retain(|a| !auto_copies::is_auto(a, &old));
        let many = self.recips.bcc.len();
        self.recips.bcc.retain(|a| !auto_copies::is_auto(a, &old));
        if self.recips.bcc.len() < many {
            // the line was only there for those
            self.show_bcc = !self.recips.bcc.is_empty();
        }
        self.auto_keys = auto_copies::add_copies(&mut self.recips, cc, bcc);
        self.show_bcc |= !self.recips.bcc.is_empty();
        self.recipients_changed(cx);
    }

    /// The signature of the new account in place of the one in the text. `old` are the
    /// default ones of the account before.
    fn swap_signature(&mut self, old: Vec<String>, new: Option<String>, cx: &mut Context<Self>) {
        self.default_sig = new.clone();
        let (flat, place) = {
            let doc = self.editor.read(cx).doc();
            (doc.flat_text(), sig_place(doc, self.sigs_put.as_deref(), &old, &self.signatures))
        };
        let found = match place {
            Place::At(a, b) => Some((a, b)),
            Place::Nowhere => None,
            Place::Changed => {
                self.status = Some(tr!("The signature in the text was changed by hand, so it stays as it is").into());
                return;
            }
        };
        self.sigs_put = Some(new.clone().into_iter().collect());
        let ((a, b), doc) = sig_change(&flat, found, new.as_deref());
        if a == b && doc.is_none() {
            return;
        }
        let was = flat[a..b].to_owned();
        let doc = doc.unwrap_or_default();
        // what the template wrote has the signature in it, the next template looks for that
        let part = self.applied.part.clone();
        let place = flat.find(&part).filter(|_| !part.is_empty()).map(|at| (at, at + part.len()));
        match place {
            Some((at, end)) if a >= at && b <= end => {
                self.applied.part = format!("{}{}{}", &flat[at..a], doc.flat_text(), &flat[b..end]);
            }
            // no template part known: the next one takes the place of this signature
            None if new.is_some() => self.applied.part = doc.flat_text(),
            _ => {}
        }
        self.editor.update(cx, |e, cx| e.swap_doc(a, &was, &doc, cx));
        // the pictures of a signature follow by themself, see adopt_signatures
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::tpl_part::QUOTE_LINE;

    const WORK: &str = "<div>Alex Morgan</div><div>Example Ltd</div>";
    const HOME: &str = "<div>Alex</div>";

    /// the text of a mail after the switch
    fn switched(body: &str, old: &str, new: Option<&str>) -> String {
        let mut doc = richtext::from_html(body);
        let flat = doc.flat_text();
        let ((a, b), part) = sig_change(&flat, find_sig(&doc, &sig_doc(old)), new);
        let (from, to) = (doc.from_flat(a), doc.from_flat(b));
        let at = doc.delete(from, to);
        if let Some(p) = part {
            doc.insert_doc(at, &p);
        }
        doc.flat_text()
    }

    fn mail(typed: &str, sig: &str) -> String {
        format!("<div>{typed}</div><div><br></div>{sig}<div><br></div><div>{QUOTE_LINE}</div><div>From: Ann</div><div>Alex</div>")
    }

    #[test]
    fn the_signature_changes_and_the_typed_text_stays() {
        let got = switched(&mail("Hi Ann", WORK), WORK, Some(HOME));
        assert_eq!(got, format!("Hi Ann\n\nAlex\n\n{QUOTE_LINE}\nFrom: Ann\nAlex"));
    }

    #[test]
    fn there_and_back_gives_the_same_mail() {
        let before = richtext::from_html(&mail("Hi Ann", WORK)).flat_text();
        let without = switched(&mail("Hi Ann", WORK), WORK, None);
        assert_eq!(without, format!("Hi Ann\n\n{QUOTE_LINE}\nFrom: Ann\nAlex"));
        let html = richtext::to_html(&Doc::from_text(&without));
        assert_eq!(switched(&html, "", Some(WORK)), before);
    }

    #[test]
    fn a_new_mail_without_signature_gets_one_under_the_text() {
        assert_eq!(switched("<div>Hi</div>", "", Some(HOME)), "Hi\n\nAlex");
    }

    #[test]
    fn a_signature_of_the_quoted_mail_or_in_a_line_is_not_ours() {
        let doc = richtext::from_html(&mail("Alex wrote this", "<div>Somebody</div>"));
        assert_eq!(find_sig(&doc, &sig_doc(HOME)), None);
        assert_eq!(find_sig(&doc, &sig_doc("")), None);
    }

    #[test]
    fn only_a_signature_we_put_in_is_replaced() {
        let doc = richtext::from_html(&format!("<div>Hi</div>{HOME}<div><br></div>{WORK}"));
        let all = [WORK, HOME].map(|t| settings::Signature { name: String::new(), text: t.into(), accounts: Vec::new() });
        let (work, home) = (vec![WORK.to_owned()], vec![HOME.to_owned()]);
        let flat = doc.flat_text();
        let at = flat.find("Alex Morgan").unwrap();
        // a typed "Alex" is not the signature, also when the account has such a one
        assert_eq!(sig_place(&doc, Some(&work), &home, &all), Place::At(at, flat.len()));
        assert_eq!(sig_place(&doc, Some(&[]), &home, &all), Place::Nowhere);
        // opened again: the default new or reply one of the account, else hands off
        assert_eq!(sig_place(&doc, None, &[home[0].clone(), work[0].clone()], &all), Place::At(at, flat.len()));
        assert_eq!(sig_place(&doc, None, &[], &all), Place::Changed);
        assert_eq!(sig_place(&doc, None, &[], &[]), Place::Nowhere);
        // changed by hand
        let doc = richtext::from_html("<div>Hi</div><div>Alex M.</div>");
        assert_eq!(sig_place(&doc, Some(&work), &[], &all), Place::Changed);
    }

    #[test]
    fn a_picture_is_only_the_signature_with_the_same_id() {
        let sig = "<div><img src=\"cid:logo\"></div>";
        let doc = richtext::from_html("<div><img src=\"cid:photo\"></div><div>x</div>");
        assert_eq!(find_sig(&doc, &richtext::from_html(sig)), None);
        let doc = richtext::from_html(&format!("<div>x</div>{sig}"));
        assert!(find_sig(&doc, &richtext::from_html(sig)).is_some());
    }
}
