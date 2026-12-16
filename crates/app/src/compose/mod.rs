// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The compose window: new mail, reply, reply all, forward and drafts, each in its own
//! window. Html (markdown) or plain text, signatures, templates, address suggestions,
//! scheduled send, autosave to Drafts and undo send through the shell.

mod people;
mod pictures;
mod saving;
mod attach_part;
mod open;

pub(crate) use people::{cached_suggestions, contact_matches, demo_matches, last_token, merge_found, server_suggestions, suggest_token, with_suggestion};
use people::cached_recipients;
use pictures::{big_original, no_effect_note, picture_of, pictures_of, with_baked};
pub(crate) use open::open_window_for;

mod ai;
pub(crate) mod att_open;
mod auto_copies;
mod bar;
mod checks;
mod closing;
pub(crate) mod emoji_part;
mod from_outside;
mod local_keep;
pub(crate) mod orig_files;
mod remind_part;
mod send_bar;
mod smime_part;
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
mod focus_field;
mod format;
mod from_part;
mod hours_calc;
pub(crate) mod layout;
mod mention;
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
    AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement, PathPromptOptions,
    Render, SharedString, Styled, Subscription, Task, WeakEntity, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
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
    /// the original mail is in the editor, outlook's quote is not added on send
    own_quote: bool,
    /// to and cc show the reply recipients, they go out exactly like this
    exact_recipients: bool,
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
    /// the field an emoji or variable goes in, see focus_field.rs
    focus_memo: focus_field::FocusMemo,
    /// files being read or sent up, see uploads.rs
    uploads: uploads::Uploads,
    /// the text page: scroll along a drag, the link under the mouse
    page: page_scroll::PageScroll,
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
    account: String,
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
    /// the spelling language was picked for this mail, the To line does not change it
    spell_touched: bool,
    /// kept on this computer (the server could not take it), see local_keep.rs
    local_row: Option<i64>,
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
    /// the automatic Cc and Bcc of the account, empty for a saved draft
    pub auto_copies: (Vec<String>, Vec<String>),
    /// the reader shows the web pictures of the original: they come along in the quote
    pub web_pictures: bool,
    /// :) to an emoji while typing (Settings > Mail)
    pub emoticons: bool,
    /// the emoji picked last, for the top of the picker
    pub emoji_recent: Vec<String>,
    /// opened from the local drafts: its row there, autosave updates that one
    pub local_row: Option<i64>,
    /// the caches of all accounts, names for bare addresses in To and Cc
    pub name_stores: Vec<Arc<Mutex<Store>>>,
}

/// widest chip of a file, a longer name is cut
const FILE_CHIP_W: f32 = 420.;
/// the mail as one group, for the hint while something is dragged over it
const DROP_GROUP: &str = "compose-drop";

const SAVE_TIMEOUT: Duration = Duration::from_secs(60);

fn kind_title(kind: &ComposeKind, editing: bool) -> &'static str {
    match kind {
        ComposeKind::New if editing => "Draft",
        ComposeKind::New => "New mail",
        ComposeKind::Reply(_) => "Reply",
        ComposeKind::ReplyAll(_) => "Reply all",
        ComposeKind::Forward(_) => "Forward",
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
    h.finish()
}

/// A contact group in the suggestions starts with this, a pick of it adds the members.
pub(crate) const GROUP_MARK: &str = "Group · ";

fn input(
    window: &mut Window,
    cx: &mut Context<ComposeView>,
    ph: impl Into<SharedString>,
    value: &str,
) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(ph);
        if !value.is_empty() {
            s.set_value(value, window, cx);
        }
        s
    })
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
    field("From", &from);
    field("Sent", &crate::views::full_date(m.received, fmt));
    field("To", &b.to.join("; "));
    field("Cc", &b.cc.join("; "));
    field("Subject", &m.subject);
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
    pub fn new(init: ComposeInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fresh = init.prefill.is_none();
        let quote = match &init.original {
            Some((m, Some(b))) if fresh => Some(quote_html(m, b, init.time_fmt)),
            _ => None,
        };
        let sig_html = init.signature.as_deref().map(format::snippet_html);
        // what the template part is now, a template from the menu replaces it
        let mut applied = tpl_part::Applied {
            subject: Some(init.subject.trim().to_owned()),
            ..Default::default()
        };
        let (mut draft, dref) = init.prefill.unwrap_or_else(|| {
            // an empty line to type on (or the template), the signature, then the original mail
            let part = match (&init.template, &init.intro) {
                (Some(t), _) => t.html.clone(),
                (None, Some(intro)) => tpl_part::part_html(Some(intro), sig_html.as_deref()),
                (None, None) => tpl_part::part_html(None, sig_html.as_deref()),
            };
            let mut body = part.clone();
            let holds = init.template.as_ref().is_some_and(|t| t.holds_quote);
            if !holds && let Some(q) = &quote {
                body.push_str(q);
            }
            if init.intro.is_none() || init.template.is_some() {
                applied.part = tpl_part::flat_of(&part);
                applied.holds_quote = holds;
            }
            let d = Draft {
                subject: init.subject.clone(),
                body,
                html: init.html,
                attachments: if quote.is_some() {
                    big_original(init.original.as_ref())
                } else {
                    Vec::new()
                },
                read_receipt: init.read_receipt,
                ..Draft::default()
            };
            (d, None)
        });
        // set only on a mail back from the outbox, see the fetch at the end
        let reopen = draft.originals.take().map(|o| (o, draft.body.clone()));
        let join = |l: &[String]| l.join("; ");
        // the people become tokens, the inputs are for typing more
        // a bare address gets the name we know from earlier mail, like outlook does
        let (to_n, cc_n, bcc_n) = (
            recips::with_names(&draft.to, &init.name_stores),
            recips::with_names(&draft.cc, &init.name_stores),
            recips::with_names(&draft.bcc, &init.name_stores),
        );
        let mut recips = recips::Recipients::from_lists(&to_n, &cc_n, &bcc_n);
        let auto_keys =
            auto_copies::add_copies(&mut recips, &init.auto_copies.0, &init.auto_copies.1);
        let recips_bcc_empty = recips.bcc.is_empty();
        let to = input(window, cx, "", "");
        let cc = input(window, cx, "", "");
        let bcc = input(window, cx, "", "");
        let reply_to = input(window, cx, "Replies go to", &join(&draft.reply_to));
        let subject = input(window, cx, "Add a subject", &draft.subject);
        let example = SharedString::from(crate::mailbox_ui::tomorrow_example());
        let schedule = input(window, cx, example.clone(), "");
        let remind_input = input(window, cx, example, "");
        let link_url = input(
            window,
            cx,
            "https://... (OneDrive or SharePoint share link)",
            "",
        );
        let link_name = input(window, cx, "Name (optional)", "");
        let hyperlink = input(window, cx, "https://... or name@example.com", "");
        let table_rows = input(window, cx, "Rows", "3");
        let table_cols = input(window, cx, "Columns", "3");
        let emoji_search = input(window, cx, "Search emoji (english name)", "");
        // web pictures of the quote: a content id now, the files come in the background
        let web_plan = match &init.original {
            Some((_, Some(b))) if fresh && draft.html && init.web_pictures => b
                .html
                .as_deref()
                .map(|h| quote_web::plan(h, chrono::Utc::now().timestamp_millis()))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        // the body: html goes into the editor as it is, plain text line by line
        let t = std::time::Instant::now();
        let doc = if draft.html {
            richtext::from_html_with(&draft.body, &quote_web::ids(&web_plan))
        } else {
            richtext::Doc::from_text(&draft.body)
        };
        tracing::info!(
            "compose body read in {} ms ({} bytes)",
            t.elapsed().as_millis(),
            draft.body.len()
        );
        // an imported outlook signature shows as its drawn picture
        if draft.html {
            sig_exact::adopt_body(&draft.body, &mut draft.attachments, &init.signatures);
        }
        let pictures = pictures_of(&draft.attachments);
        let editor = cx.new(|cx| {
            let mut e = crate::editor::RichEditor::new(cx);
            e.emoticons = init.emoticons;
            for (cid, pic) in pictures {
                e.add_picture(&cid, pic);
            }
            e.set_doc(doc, cx);
            e
        });
        // a forward has no one in To yet: the cursor goes there first, like outlook
        if matches!(init.kind, ComposeKind::New | ComposeKind::Forward(_)) && draft.to.is_empty() {
            to.update(cx, |s, cx| s.focus(window, cx));
        } else {
            let focus = editor.read(cx).focus.clone();
            window.focus(&focus, cx);
        }
        let mut subs = Vec::new();
        for (field, state) in [
            (AddressField::To, &to),
            (AddressField::Cc, &cc),
            (AddressField::Bcc, &bcc),
        ] {
            subs.push(cx.subscribe_in(
                state,
                window,
                move |this, st, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = st.read(cx).value().to_string();
                        // a ; or a pasted list: the finished part turns into tokens
                        let text = this.take_finished(field, &text, window, cx);
                        this.tok_sel = None;
                        if field == AddressField::To {
                            this.follow_spell_memory(cx);
                        }
                        this.suggest(field, &text, window, cx);
                        this.recipients_changed(cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        this.enter_in_field(field, window, cx);
                    }
                    InputEvent::Blur => {
                        this._lookup = None;
                        this.suggestions.clear();
                        cx.notify();
                    }
                    _ => {}
                },
            ));
        }
        // a picture clicked in the text: the picture bar comes up
        subs.push(
            cx.subscribe(&editor, |_, _, _: &crate::editor::PictureSelection, cx| {
                cx.notify()
            }),
        );
        // a picture pasted in the text becomes an inline attachment
        subs.push(
            cx.subscribe(&editor, |this, _, ev: &crate::editor::PastedPicture, cx| {
                this.paste_picture(&ev.0, cx)
            }),
        );
        // a typed {{ word: the list of variables follows it
        subs.push(cx.observe(&editor, |this, _, cx| {
            this.follow_vars(cx);
            // an @ at a word start: the people list
            this.follow_mention(cx);
            // a signature from outlook that came in (template, other From): its picture
            this.adopt_signatures(cx);
        }));
        // "Language: ..." in the right click menu of a word
        subs.push(cx.subscribe(
            &editor,
            |this, _, ev: &crate::editor::SpellLangPicked, cx| {
                this.pick_spell_lang(ev.0.clone(), cx)
            },
        ));
        subs.push(
            cx.subscribe(&editor, |this, _, ev: &crate::editor::PopupKey, cx| {
                if !this.mention_key(ev.0, cx) {
                    crate::tvars::ui::auto_key(this, ev.0, cx);
                }
            }),
        );
        // the picker list follows the search line
        subs.push(cx.subscribe(&emoji_search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        let border_picker = picture_bar::border_picker(&mut subs, window, cx);
        let editing = dref.is_some();
        let saved_print = editing.then(|| fingerprint(&draft));
        let from_label = init.me.clone();
        // a saved mail keeps its From, a reply starts from the address the mail came to
        let picked_from =
            from_part::known_sender(&init.senders, draft.from.as_deref()).or_else(|| {
                let body = init.original.as_ref().and_then(|(_, b)| b.as_ref());
                body.filter(|_| !matches!(init.kind, ComposeKind::New))
                    .and_then(|b| from_part::sender_for_reply(&init.senders, &b.to, &b.cc))
            });
        let mut view = Self {
            embedded: init.embedded,
            pgp: init.pgp_default.filter(|_| draft.smime.is_none()),
            // both on by default: PGP wins, as before there was S/MIME
            smime: draft
                .smime
                .or(init.smime_default.filter(|_| init.pgp_default.is_none())),
            smime_book: init.smime_book.clone(),
            smime_warn: None,
            from_label,
            senders: init.senders.clone(),
            from: picked_from,
            auto_keys,
            draw: draw::DrawState::opened(
                // the demo can show the Draw tab without a click
                init.demo && std::env::args().any(|a| a == "--demo-open=compose-draw"),
            ),
            kind: init.kind,
            own_quote: draft.own_quote || (fresh && matches!(init.original, Some((_, Some(_))))),
            exact_recipients: draft.exact_recipients,
            to,
            cc,
            bcc,
            recips,
            tok_sel: None,
            card: None,
            mention: None,
            hours: Default::default(),
            reply_to,
            subject,
            editor,
            hyperlink,
            show_hyperlink: false,
            table_rows,
            table_cols,
            show_table_form: false,
            table_hover: std::rc::Rc::default(),
            schedule,
            show_bcc: !recips_bcc_empty,
            send_warn: None,
            tab: if init.demo && std::env::args().any(|a| a == "--demo-open=compose-draw") {
                ribbon::Tab::Draw
            } else if init.demo && std::env::args().any(|a| a == "--demo-open=compose-table") {
                ribbon::Tab::Insert
            } else {
                ribbon::Tab::Message
            },
            show_reply_to: !draft.reply_to.is_empty(),
            show_schedule_input: false,
            importance: draft.importance,
            sensitivity: draft.sensitivity,
            read_receipt: draft.read_receipt,
            delivery_receipt: draft.delivery_receipt,
            html: draft.html,
            categories: draft.categories.clone(),
            all_categories: init.categories,
            send_at: draft.send_at,
            remind: remind_part::Remind::new(draft.remind_at, remind_input),
            attachments: draft.attachments,
            links: draft.links,
            link_url,
            link_name,
            show_link_input: false,
            preview: None,
            preview_size: (0., 0.),
            preview_on: false,
            renderer: init.renderer,
            browser: init.browser,
            scale: window.scale_factor(),
            dref,
            error: None,
            status: None,
            busy: false,
            discard_armed: false,
            discard_after_save: false,
            close_after_save: false,
            sending: false,
            saving: false,
            baked: None,
            send_gen: 0,
            emoji_search,
            focus_memo: Default::default(),
            uploads: Default::default(),
            page: Default::default(),
            emoji_group: emojis::Group::SmileysAndEmotion,
            emoji_lines: None,
            emoji_scroll: gpui::UniformListScrollHandle::new(),
            emoji_warm: 0,
            emoji_recent: init.emoji_recent.clone(),
            saved_print,
            suggestions: Vec::new(),
            suggest_for: None,
            _lookup: None,
            signatures: init.signatures,
            templates: init.templates,
            store: init.store,
            handle: init.handle,
            originals_need: None,
            originals_to_outbox: false,
            originals_body: None,
            account: init.account.clone(),
            rt: init.rt,
            demo: init.demo,
            shell: init.shell,
            ai: Default::default(),
            _subs: subs,
            border_picker,
            _autosave: None,
            vars: Default::default(),
            applied,
            quote_html: quote,
            default_sig: init.signature.clone(),
            spell_touched: false,
            local_row: init.local_row,
            viewers: att_open::Viewers::default(),
            name_stores: init.name_stores.clone(),
        };
        view.register_local_row(cx);
        if let Some(t) = &init.template {
            if let Some(p) = t.priority {
                view.take_priority(Some(p));
            }
            if t.cursor {
                view.editor.update(cx, |e, cx| {
                    e.take_marker(crate::tvars::CURSOR, cx);
                });
            }
        }
        view.start_autosave(window, cx);
        // a moment after the window is up: the emoji of the picker are made unseen
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.emoji_warm = 1;
                cx.notify();
            });
        })
        .detach();
        // a new reply, or one that came with text (from the AI panel) but no people yet
        let no_people = view.recips.to.is_empty() && view.dref.is_none();
        if fresh || no_people {
            let cached = cached_recipients(init.original.as_ref(), &view.kind, &init.me);
            view.fill_reply_recipients(&init.me, cached, window, cx);
        }
        // the quote of a reply or forward: its pictures (cid:) were grey boxes
        if fresh
            && let Some((m, Some(b))) = &init.original
            && b.html.as_deref().is_some_and(|h| h.contains("cid:"))
        {
            view.load_quote_pictures(m.id.clone(), cx);
        }
        view.load_web_pictures(web_plan, cx);
        // back from the outbox or a draft: pictures that are only on the server draft
        if !fresh {
            view.load_draft_pictures(cx);
        }
        // a reply or a draft: the language of that person, when one was kept. later,
        // the shell is busy making this window (or tab) right now
        cx.defer_in(window, |v, _, cx| {
            v.follow_spell_memory(cx);
            v.follow_hours(cx);
        });
        // the AI panel open for the layout task, the demo answers it with a fixed text
        if init.demo && std::env::args().any(|a| a == "--demo-open=compose-layout") {
            view.ai.open = true;
        }
        // a reply made from a template with variables, filled in
        if init.demo && std::env::args().any(|a| a == "--demo-open=compose-template") {
            // later: the main window is still busy opening this one
            cx.defer_in(window, |v, window, cx| {
                v.use_template(Some(crate::demo_more::demo_template()), window, cx)
            });
        }
        if init.preview {
            view.preview_on = true;
            view.refresh_preview(cx);
        }
        // a new reply or forward: the pictures of the quote, a forward also its files.
        // A mail back from the outbox that never got them: fetch them again here, else
        // a plain Send now sends it without
        if let Some((o, body)) = reopen {
            view.originals_body = Some(body);
            view.fetch_original_files(o.message_id, o.files_too, cx);
        } else if fresh {
            match view.kind.clone() {
                ComposeKind::Forward(id) => view.fetch_original_files(id, true, cx),
                ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) => {
                    view.fetch_original_files(id, false, cx)
                }
                ComposeKind::New => {}
            }
        }
        view
    }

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
            "(no subject)".into()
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

impl ComposeView {
    fn link_row(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        if !self.show_link_input {
            return h_flex();
        }
        h_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.muted).child("Link"))
            .child(div().flex_1().child(Input::new(&self.link_url).small()))
            .child(div().w(crate::theme::spx(180.)).child(Input::new(&self.link_name).small()))
            .child(
                Button::new("link-add")
                    .label("Add")
                    .small()
                    .primary()
                    .on_click(cx.listener(|v, _, window, cx| v.add_link(window, cx))),
            )
    }
}

impl ComposeView {
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // the compose ribbon is short, it only loses its labels in a really small window
        crate::ribbon::set_compact(f32::from(window.viewport_size().width) < 700.);
        let p = theme::palette(cx);
        let has_files = !self.attachments.is_empty()
            || !self.links.is_empty()
            || self.has_upload_chips()
            || self.dref.as_ref().is_some_and(|r| !r.uploaded.is_empty());
        // like outlook: ribbon, send row and addresses stay, the text fills the rest of
        // the window down to the bottom and scrolls on its own
        // dark mode: a dark page too when the setting says so, only on screen
        let dark_page = p.bg.l < 0.5 && send_bar::dark_page();
        let popup =
            self.vars.auto.is_some() || self.mention.as_ref().is_some_and(|m| !m.hits.is_empty());
        self.editor.update(cx, |e, cx| {
            e.set_dark(dark_page, cx);
            e.popup_open = popup;
        });
        let page = div()
            .id("compose-page")
            .on_hover(cx.listener(|v, over: &bool, _, cx| {
                if !*over {
                    v.editor.update(cx, |e, cx| e.leave_link(cx));
                }
            }))
            .flex_1()
            .min_h_0()
            .mx_4()
            .mb_3()
            .bg(if dark_page {
                gpui::rgb(0x1e1e1e).into()
            } else {
                gpui::white()
            })
            .border_1()
            .border_color(p.border)
            .overflow_y_scrollbar()
            .track_scroll(&self.page.handle)
            // PgUp and PgDn: the page scrolls and the cursor goes along, like in outlook
            .on_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, _, cx| {
                let m = &ev.keystroke.modifiers;
                let key = ev.keystroke.key.as_str();
                if v.preview_on || m.control || m.alt || m.platform {
                    return;
                }
                if v.page_key(key, m.shift, cx) {
                    cx.stop_propagation();
                }
            }))
            .when(self.preview_on, |d| d.child(self.preview_panel(&p, cx)))
            .when(!self.preview_on, |d| {
                let editor = self.editor.clone();
                // a click below the text puts the cursor at its end
                d.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    editor.update(cx, |e, cx| e.focus_end(window, cx));
                })
                .child(self.editor.clone())
            });
        let embedded = self.embedded;
        let strip = (!embedded).then(|| self.title_strip(&p, window, cx));
        let card_bg = p.surface;
        let border = p.border;
        let warm = self.emoji_warm_layer(window, cx);
        let viewers = self.viewer_layers(cx);
        let body = v_flex()
            .relative()
            .size_full()
            .bg(p.bg)
            .when(embedded, |d| d.bg(card_bg))
            // first, so everything else is drawn over it
            .children(warm)
            .child(crate::views::drag_scroll::follower(self, cx))
            .text_color(p.text)
            .group(DROP_GROUP)
            // files dragged from the file manager become attachments
            .on_drop(cx.listener(|v, paths: &gpui::ExternalPaths, _, cx| {
                v.add_files(paths.paths().to_vec(), cx);
            }))
            // mails from the list come in as .eml, the shell fetches them
            .on_drop(cx.listener(|v, d: &crate::views::drag::DraggedMails, _, cx| {
                v.drop_mails(&d.ids, cx);
            }))
            // a window of its own: the quick buttons and the title on top, like outlook
            .children(strip)
            // in a tab of the main window the ribbon is up there, with Home and View
            .when(!self.embedded, |d| d.child(self.ribbon_view(&p, cx)))
            .child(self.action_row(&p, cx))
            .children(self.send_warn_bar(&p, cx))
            .children(self.smime_warn_bar(&p, cx))
            .children(self.error.clone().map(|e| {
                // its own line over the whole width, a long message is readable
                div()
                    .px_4()
                    .pb_1()
                    .text_sm()
                    .text_color(p.danger)
                    .child(SharedString::from(e))
            }))
            .child(self.address_block(&p, cx))
            .child(
                v_flex()
                    .gap_2()
                    .px_4()
                    .py_1()
                    .when(self.show_schedule_input, |d| {
                        d.child(self.schedule_row(&p, cx))
                    })
                    .when(self.remind.show_input, |d| d.child(self.remind_row(&p, cx)))
                    .when(self.show_hyperlink, |d| d.child(self.hyperlink_row(&p, cx)))
                    .when(self.show_table_form && self.html, |d| {
                        d.child(self.table_row(&p, cx))
                    })
                    .when(self.show_link_input, |d| d.child(self.link_row(&p, cx)))
                    .when(has_files, |d| d.child(self.files_row(&p, cx))),
            )
            .children(
                self.picture_bar(&p, cx)
                    .map(|bar| div().px_4().pb_1().child(bar)),
            )
            .children(self.draw_canvas(&p, cx))
            .child(
                // the text, with the AI panel at its right when that is open
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            // the autocomplete gets the arrows, Enter, Tab and Escape first
                            .capture_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, _, cx| {
                                let key = ev.keystroke.key.as_str();
                                if v.mention_key(key, cx) || crate::tvars::ui::auto_key(v, key, cx)
                                {
                                    cx.stop_propagation();
                                }
                            }))
                            .child(page)
                            .children(self.link_status(&p, cx))
                            .children(crate::tvars::ui::layer(&self.vars))
                            .children(self.mention_layer(&p, window, cx)),
                    )
                    .children(self.ai_panel(&p, cx)),
            )
            .children(self.spell_lang_chip(cx))
            .children(self.card_layer(&p, cx))
            .children(
                self.card
                    .is_none()
                    .then(|| {
                        // the hover card of the to, cc and bcc names, same as in the reader
                        let place = self.hover_place(cx);
                        let shell = self.shell.clone();
                        crate::hover_card::layer(
                            &place,
                            &place,
                            |a, cx| {
                                shell
                                    .upgrade()
                                    .map(|s| crate::hover_card::known_of(s.read(cx), a))
                                    .unwrap_or_default()
                            },
                            self.shell.clone(),
                            self.scale,
                            &p,
                            cx,
                        )
                    })
                    .flatten(),
            )
            // Esc closes the contact card, also when an input has the focus
            .capture_key_down(cx.listener(|v, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && v.card.is_some() {
                    v.close_card(cx);
                    cx.stop_propagation();
                } else if v.quick_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(
                cx.listener(|v, _: &gpui_kit::component::input::Escape, _, cx| {
                    if v.card.is_some() {
                        v.close_card(cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(Self::drop_hint(&p))
            .children(viewers);
        // in the main window: a card with a border on the grey, like outlook
        div()
            .size_full()
            .when(embedded, |d| d.p_3().bg(p.bg))
            .child(
                div()
                    .size_full()
                    .when(embedded, |d| {
                        d.rounded_lg()
                            .border_1()
                            .border_color(border)
                            .shadow_md()
                            .overflow_hidden()
                    })
                    .child(body),
            )
    }
}

impl Render for ComposeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::lock::is_locked(&self.shell, cx) {
            return crate::lock::locked_window(&crate::theme::palette(cx));
        }
        self.track_focus(window, cx);
        self.flush_uploads(window, cx);
        self.page_follow(cx);
        // timed from the key or click to the frame that shows it
        gpui::div()
            .size_full()
            .capture_any_mouse_down(|_, _, _| crate::perf::mark("click"))
            .on_action(cx.listener(|v, _: &crate::editor::InsertLink, window, cx| {
                v.toggle_link_box(window, cx)
            }))
            .child(self.render_main(window, cx))
            .child(crate::perf::probe())
            .into_any_element()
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
    }
}
