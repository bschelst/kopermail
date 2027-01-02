// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The compose window: new mail, reply, reply all, forward and drafts, each in its own
//! window. Html (markdown) or plain text, signatures, templates, address suggestions,
//! scheduled send, autosave to Drafts and undo send through the shell.

mod create;
mod dictate_bar;
mod dictate_fix;
mod strip_scroll;
mod switch_account;
mod page;


mod people;
mod pictures;
mod saving;
mod attach_part;
mod open;

use lang::{tr, trc};
pub(crate) use people::{cached_suggestions, contact_matches, demo_matches, last_token, merge_found, server_suggestions, suggest_token, with_suggestion};
use people::cached_recipients;
use pictures::{big_original, no_effect_note, pictures_of, with_baked};
pub(crate) use pictures::picture_of;
pub(crate) use open::open_window_for;

mod ai;
pub(crate) mod att_open;
mod auto_copies;
mod bar;
mod book_picker;
mod checks;
mod closing;
pub(crate) mod emoji_part;
mod from_outside;
mod local_keep;
pub(crate) use local_keep::stays_here;
pub(crate) mod orig_files;
pub(crate) mod orig_plan;
mod remind_part;
mod send_bar;
mod smime_part;
pub(crate) use smime_part::Seal;
mod spell_lang;
mod tpl_part;
pub(crate) use send_bar::{dark_page, set_dark_page};
mod color_pick;
pub(crate) mod contact_card;
mod draft_pics;
mod draft_reply;
mod draw;
mod draw_pens;
mod files;
mod find;
mod focus_field;
mod format;
mod from_part;
mod hours_calc;
pub(crate) mod layout;
mod mention;
mod merge_part;
mod page_scroll;
mod picture_bar;
mod quick_bar;
mod quote_web;
pub(crate) mod sig_exact;
pub(crate) mod sig_import;
pub(crate) mod recip_field;
pub(crate) mod recips;
mod ribbon;
mod table_part;
mod uploads;
mod vars;
mod work_hours;

pub(crate) use bar::tomorrow_morning;
pub(crate) use format::{format_parts_for, snippet_doc, snippet_html};
pub(crate) use remind_part::MAX_REMIND_AHEAD;
pub(crate) use tpl_part::build as build_template;
pub(crate) use from_outside::eml_name as eml_file_name;

use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, PathPromptOptions,
    Render, SharedString, Styled, Subscription, Task, WeakEntity, Window,
    WindowOptions, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::mailbox::Category;
use mail::{
    Attachment, ComposeKind, Draft, DraftRef, Importance, LinkAttachment, Sensitivity,
    split_addresses,
};
use outlook_core::MessageSummary;
use session::SessionHandle;
use settings::{Signature, Template};
use store::Store;
use tokio::runtime::Runtime;

use crate::state::Shell;
use crate::theme;

const AUTOSAVE_EVERY: Duration = Duration::from_secs(30);
pub(crate) const SUGGESTIONS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AddressField {
    To,
    Cc,
    Bcc,
}

pub struct ComposeView {
    /// shown as a tab in the main window, not in a window of its own
    pub(crate) embedded: bool,
    /// the address the mail goes out from, shown next to Send
    from_label: String,
    /// the other From addresses of the account (Settings > Account, Send from)
    senders: Vec<String>,
    /// one of `senders` picked as From, None is the account itself
    from: Option<String>,
    /// the keys of the automatic Cc/Bcc put in at the start, see auto_copies.rs
    auto_keys: Vec<String>,
    /// the Draw tab: pens and the canvas
    draw: draw::DrawState,
    /// signed or encrypted with PGP (Options tab)
    pub(crate) pgp: Option<mail::PgpMode>,
    /// S/MIME sign and encrypt (Options tab), never together with pgp
    pub(crate) smime: Option<mail::SmimeMode>,
    /// the S/MIME certs we know, copied in at the start: the lock per recipient is
    /// drawn from this, the main window is not read while drawing
    pub(super) smime_book: std::sync::Arc<smime_part::SmimeBook>,
    /// the recipients without a certificate, asked before an encrypted Send
    pub(super) smime_warn: Option<Vec<String>>,
    kind: ComposeKind,
    /// a reply or forward that goes from an other account now: the account the original is
    /// in and what it was there, see switch_account.rs
    home: Option<(String, ComposeKind)>,
    /// the original mail is in the editor, outlook's quote is not added on send
    own_quote: bool,
    /// to and cc show the reply recipients, they go out exactly like this
    exact_recipients: bool,
    /// the keys of the people of the cached mail in to and cc, till the server answers
    reply_put: Vec<String>,
    /// the key of the sender of the original, out of the cached mail
    reply_sender: Option<String>,
    /// who was taken off before that answer, out of a draft that is opened again
    recipients_off: Vec<String>,
    to: Entity<InputState>,
    cc: Entity<InputState>,
    bcc: Entity<InputState>,
    /// the people on To, Cc and Bcc as tokens, the inputs above only hold the typing
    recips: recips::Recipients,
    /// a clicked token: Delete and the arrows work on it
    tok_sel: Option<(AddressField, usize)>,
    /// the contact card of a token (double click)
    card: Option<contact_card::Card>,
    /// the @ list in the text
    mention: Option<mention::MentionUi>,
    /// the work hours of the recipients, for the "send during work hours" bar
    hours: work_hours::Hours,
    reply_to: Entity<InputState>,
    subject: Entity<InputState>,
    editor: Entity<crate::editor::RichEditor>,
    hyperlink: Entity<InputState>,
    show_hyperlink: bool,
    /// the Insert table... row: rows and columns
    table_rows: Entity<InputState>,
    table_cols: Entity<InputState>,
    show_table_form: bool,
    /// the size under the mouse in the table picker, kept over renders
    table_hover: std::rc::Rc<std::cell::Cell<(usize, usize)>>,
    schedule: Entity<InputState>,
    show_bcc: bool,
    /// the warnings of the last Send click (no subject, no file), Send again goes
    pub(super) send_warn: Option<Vec<&'static str>>,
    /// the list of a mail merge
    merge: merge_part::Merge,
    tab: ribbon::Tab,
    show_reply_to: bool,
    show_schedule_input: bool,
    importance: Importance,
    sensitivity: Sensitivity,
    read_receipt: bool,
    delivery_receipt: bool,
    html: bool,
    categories: Vec<String>,
    all_categories: Vec<Category>,
    send_at: Option<i64>,
    /// "Remind me if no reply", see remind_part.rs
    remind: remind_part::Remind,
    attachments: Vec<Attachment>,
    links: Vec<LinkAttachment>,
    link_url: Entity<InputState>,
    link_name: Entity<InputState>,
    show_link_input: bool,
    /// the mail drawn like the receiver sees it, when Preview is on
    preview: Option<Arc<gpui::Image>>,
    preview_size: (f32, f32),
    preview_on: bool,
    renderer: crate::mail_view::SharedRenderer,
    browser: Option<std::path::PathBuf>,
    scale: f32,
    dref: Option<DraftRef>,
    error: Option<String>,
    status: Option<String>,
    busy: bool,
    discard_armed: bool,
    discard_after_save: bool,
    /// the x was clicked while a save ran: close once that save is in
    close_after_save: bool,
    /// Send was clicked and the pictures are still drawn, the x asks to stop it
    sending: bool,
    /// a save to Drafts runs now (the autosave too)
    saving: bool,
    /// the send is ready but a save still runs: it goes with the draft of that save,
    /// else the outbox makes a second draft and the first one stays in Drafts
    baked: Option<(Draft, usize)>,
    /// the search line of the emoji picker, its open group and the recent ones
    emoji_search: Entity<InputState>,
    /// the contacts behind the To, Cc and Bcc buttons
    book: book_picker::BookPicker,
    /// the field an emoji or variable goes in, see focus_field.rs
    focus_memo: focus_field::FocusMemo,
    /// Dictate runs, see dictate_bar.rs
    dictate: Option<dictate_bar::Bar>,
    /// what was said and still has to be corrected
    fixes: dictate_fix::Fixes,
    /// how far the ribbon is scrolled in a narrow window
    strip_scroll: gpui::ScrollHandle,
    /// files being read or sent up, see uploads.rs
    uploads: uploads::Uploads,
    /// the text page: scroll along a drag, the link under the mouse
    page: page_scroll::PageScroll,
    /// find in the text, see find.rs
    find: find::ComposeFind,
    emoji_group: emojis::Group,
    /// the picker lines for the search, group and recent ones they were made for
    emoji_lines: Option<(emoji_part::PickKey, std::rc::Rc<Vec<emoji_part::PickLine>>)>,
    emoji_scroll: gpui::UniformListScrollHandle,
    /// 0 not yet, 1 the emoji are drawn unseen this frame, 2 done
    emoji_warm: u8,
    emoji_recent: Vec<String>,
    /// goes up when a send is stopped, the late result of that one is dropped then
    send_gen: u64,
    saved_print: Option<u64>,
    suggestions: Vec<String>,
    suggest_for: Option<AddressField>,
    /// the running address book lookup, a newer key press drops it
    _lookup: Option<Task<()>>,
    signatures: Vec<Signature>,
    templates: Vec<Template>,
    store: Arc<Mutex<Store>>,
    /// the caches of all accounts, for the names of bare addresses
    name_stores: Vec<Arc<Mutex<Store>>>,
    handle: Option<SessionHandle>,
    /// the original a reply or forward takes files of, while they are fetched
    originals_need: Option<mail::OriginalFiles>,
    /// Send went before those were in: the draft tells the outbox to get them
    originals_to_outbox: bool,
    /// the text of a mail back from the outbox, its pictures that are out of it stay out
    originals_body: Option<String>,
    /// files of the original that can not go along, with the reason: Send asks first
    originals_missing: Vec<orig_plan::Missing>,
    /// the question about those is shown above Send
    missing_ask: bool,
    /// the user said to send without them
    missing_ok: bool,
    /// taken back from the outbox after a try that may have worked, see Draft::maybe_sent
    maybe_sent: Option<String>,
    /// content keys of the .eml and .ics files made of attached mails and events of the
    /// original, see `mail::Draft::item_copies`
    item_copies: Vec<u64>,
    /// the same for the other files of the original, see `mail::Draft::file_copies`
    file_copies: Option<Vec<u64>>,
    /// files of the original the user took off, see `mail::Draft::taken_off`
    taken_off: Vec<mail::LocalFile>,
    pub(crate) account: String,
    rt: Arc<Runtime>,
    demo: bool,
    shell: WeakEntity<Shell>,
    ai: ai::ComposeAi,
    _subs: Vec<Subscription>,
    /// "More colours" of the picture bar, any colour for the border
    border_picker: Entity<gpui_kit::component::color_picker::ColorPickerState>,
    _autosave: Option<Task<()>>,
    /// "Insert variable" and the {{ autocomplete
    vars: crate::tvars::ui::VarUi,
    /// what the last template wrote, a next one goes in its place
    applied: tpl_part::Applied,
    /// the quoted original as it went in, for a template that dropped it
    quote_html: Option<String>,
    /// the signature of the account (text), for "No template"
    default_sig: Option<String>,
    /// the signatures we put in the text ourselves. None for a mail that was opened again,
    /// that one can have any
    sigs_put: Option<Vec<String>>,
    /// the server is asked who a reply goes to
    people_coming: bool,
    /// the spelling language was picked for this mail, the To line does not change it
    spell_touched: bool,
    /// kept on this computer (the server could not take it), see local_keep.rs
    local_row: Option<i64>,
    /// readable drafts that have to go off the server, see `mail::Draft::leaving`
    leaving: Vec<String>,
    /// the quote came in encrypted, see `mail::Draft::sealed_quote`
    pub(super) sealed_quote: bool,
    /// that is running now
    retracting: bool,
    /// an open file of this mail, see att_open.rs
    viewers: att_open::Viewers,
}

pub struct ComposeInit {
    /// a new mail asks a read receipt (Settings > Mail)
    pub read_receipt: bool,
    /// a tab in the main window (the default), else its own window
    pub embedded: bool,
    /// new mail is signed by default (Settings > PGP), when there is a key
    pub pgp_default: Option<mail::PgpMode>,
    /// S/MIME on by default (Settings > S/MIME), when the account has a certificate
    pub smime_default: Option<mail::SmimeMode>,
    pub smime_book: std::sync::Arc<smime_part::SmimeBook>,
    /// the original came in encrypted
    pub sealed: bool,
    pub kind: ComposeKind,
    /// the original mail for a reply or forward, it goes below the text in the editor
    pub original: Option<(MessageSummary, Option<outlook_core::MessageBody>)>,
    pub time_fmt: settings::TimeFormat,
    pub prefill: Option<(Draft, Option<DraftRef>)>,
    /// html for the top of a fresh mail (an AI reply), the quote stays under it
    pub intro: Option<String>,
    pub subject: String,
    pub signature: Option<String>,
    /// the default template of the account, filled in already
    pub template: Option<tpl_part::Built>,
    pub html: bool,
    pub signatures: Vec<Signature>,
    pub templates: Vec<Template>,
    pub categories: Vec<Category>,
    pub renderer: crate::mail_view::SharedRenderer,
    pub browser: Option<std::path::PathBuf>,
    /// open with the preview shown (demo screenshots)
    pub preview: bool,
    pub store: Arc<Mutex<Store>>,
    pub handle: Option<SessionHandle>,
    pub rt: Arc<Runtime>,
    pub demo: bool,
    pub shell: WeakEntity<Shell>,
    /// address of the signed in account, a reply all leaves it out
    pub me: String,
    /// the account it is written from, its session is looked up again before a save
    pub account: String,
    /// its other From addresses (aliases, send as)
    pub senders: Vec<String>,
    /// the automatic Cc and Bcc of the account
    pub auto_copies: (Vec<String>, Vec<String>),
    /// put them in, not for a saved draft: that one has what it had
    pub auto_add: bool,
    /// the reader shows the web pictures of the original: they come along in the quote
    pub web_pictures: bool,
    /// tracking pictures are blocked (Settings > Privacy), also in the quote
    pub no_trackers: bool,
    /// :) to an emoji while typing (Settings > Mail)
    pub emoticons: bool,
    /// the emoji picked last, for the top of the picker
    pub emoji_recent: Vec<String>,
    /// opened from the local drafts: its row there, autosave updates that one
    pub local_row: Option<i64>,
    /// the caches of all accounts, names for bare addresses in To and Cc
    pub name_stores: Vec<Arc<Mutex<Store>>>,
}

/// the mail as one group, for the hint while something is dragged over it
const DROP_GROUP: &str = "compose-drop";

const SAVE_TIMEOUT: Duration = Duration::from_secs(60);

fn kind_title(kind: &ComposeKind, editing: bool) -> &'static str {
    match kind {
        ComposeKind::New if editing => tr!("Draft"),
        ComposeKind::New => tr!("New mail"),
        ComposeKind::Reply(_) => tr!("Reply"),
        ComposeKind::ReplyAll(_) => tr!("Reply all"),
        ComposeKind::Forward(_) => tr!("Forward"),
    }
}

/// Cheap fingerprint for "did anything change since the last save". Files by name and size.
fn fingerprint(d: &Draft) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        &d.to,
        &d.cc,
        &d.bcc,
        &d.reply_to,
        &d.subject,
        &d.body,
        &d.from,
    )
        .hash(&mut h);
    (
        d.html,
        d.read_receipt,
        d.delivery_receipt,
        &d.categories,
        d.send_at,
    )
        .hash(&mut h);
    (d.importance as u8, d.sensitivity as u8).hash(&mut h);
    for a in &d.attachments {
        (&a.name, a.bytes.len(), &a.inline_id).hash(&mut h);
    }
    for l in &d.links {
        (&l.name, &l.url).hash(&mut h);
    }
    // Encrypt, Sign and the reminder: without these a click on only one of them was no
    // change, and it was not saved
    format!("{:?} {:?} {:?}", d.pgp, d.smime, d.remind_at).hash(&mut h);
    d.taken_off.len().hash(&mut h);
    h.finish()
}

/// A contact group in the suggestions starts with this, a pick of it adds the members.
pub(crate) fn group_mark() -> &'static str {
    tr!("Group · ")
}

/// The original mail under a reply or forward, like outlook writes it: a line, From,
/// Sent, To, Cc, Subject, then the mail itself. It is plain editor text, so it can be
/// copied and changed.
fn quote_html(
    m: &MessageSummary,
    b: &outlook_core::MessageBody,
    fmt: settings::TimeFormat,
) -> String {
    use mail::format::text_to_html as esc;
    let from = if b.from.is_empty() {
        m.from.clone()
    } else {
        b.from.clone()
    };
    let mut h = String::from("<div><br></div><div>________________________________</div>");
    let mut field = |label: &str, value: &str| {
        if !value.is_empty() {
            h.push_str(&format!("<div><b>{label}:</b> {}</div>", esc(value)));
        }
    };
    field(tr!("From"), &from);
    field(trc!("date|Sent"), &crate::views::full_date_sent(m.received, fmt));
    field(tr!("To"), &b.to.join("; "));
    field(tr!("Cc"), &b.cc.join("; "));
    field(tr!("Subject"), &m.subject);
    h.push_str("<div><br></div>");
    // a huge original (5 MB) made the editor lay out for seconds on every change: the
    // first part is quoted, all of it goes along as a file (see big_original)
    match &b.html {
        Some(html) => {
            let (part, cut) = mail::format::trim_html(html, QUOTE_MAX);
            h.push_str(part);
            if cut {
                h.push_str(&mail::format::close_tables(part));
                h.push_str(QUOTE_CUT_NOTE);
            }
        }
        None if b.text.len() > QUOTE_MAX => {
            let mut end = QUOTE_MAX;
            while end > 0 && !b.text.is_char_boundary(end) {
                end -= 1;
            }
            h.push_str(&format!(
                "<div>{}</div>{QUOTE_CUT_NOTE}",
                esc(&b.text[..end])
            ));
        }
        None => h.push_str(&format!("<div>{}</div>", esc(&b.text))),
    }
    h
}

/// bytes of the original that go in the editor as the quote
const QUOTE_MAX: usize = 200_000;
const QUOTE_CUT_NOTE: &str = "<div><br></div><div><i>The original mail is too big to quote in \
    full here, all of it is attached as original-mail.html.</i></div>";

impl ComposeView {
    fn add_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.link_url.read(cx).value().to_string();
        let name = self.link_name.read(cx).value().to_string();
        match LinkAttachment::new(&url, &name) {
            Ok(l) => {
                self.links.push(l);
                self.show_link_input = false;
                self.error = None;
                self.link_url
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.link_name
                    .update(cx, |s, cx| s.set_value("", window, cx));
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        cx.notify();
    }

    /// The name on the tab: the subject, or what kind of mail it is.
    pub(crate) fn tab_title(&self, cx: &gpui::App) -> String {
        let subject = self.subject.read(cx).value().trim().to_owned();
        if subject.is_empty() {
            tr!("(no subject)").into()
        } else {
            subject.chars().take(60).collect()
        }
    }

    /// The session of the account as it is now: one taken when the compose opened can be
    /// dead (opened offline, signed in after) and then a save waited for ever.
    /// Never call this from inside an update of the shell.
    fn refresh_handle(&mut self, cx: &gpui::App) {
        if self.demo {
            return;
        }
        if let Some(shell) = self.shell.upgrade() {
            self.handle = shell.read(cx).handle_for(&self.account);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestion_tokens() {
        assert_eq!(last_token("ann@x.com; bo"), "bo");
        assert_eq!(last_token("bo"), "bo");
        assert_eq!(
            with_suggestion("ann@x.com; bo", "Bob <bob@x.com>"),
            "ann@x.com; Bob <bob@x.com>; "
        );
        assert_eq!(
            with_suggestion("bo", "Bob <bob@x.com>"),
            "Bob <bob@x.com>; "
        );
    }

    #[test]
    fn fingerprint_sees_changes() {
        let a = Draft::default();
        let b = Draft {
            body: "x".into(),
            ..Draft::default()
        };
        assert_ne!(fingerprint(&a), fingerprint(&b));
        assert_eq!(fingerprint(&a), fingerprint(&Draft::default()));
        let smime = mail::SmimeMode { sign: false, encrypt: true };
        for only in [
            Draft { pgp: Some(mail::PgpMode::Sign), ..Draft::default() },
            Draft { smime: Some(smime), ..Draft::default() },
            Draft { remind_at: Some(1_900_000_000), ..Draft::default() },
        ] {
            assert_ne!(fingerprint(&a), fingerprint(&only));
        }
    }
}
