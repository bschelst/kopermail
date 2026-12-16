// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The compose window: new mail, reply, reply all, forward and drafts, each in its own
//! window. Html (markdown) or plain text, signatures, templates, address suggestions,
//! scheduled send, autosave to Drafts and undo send through the shell.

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

/// The part after the last , or ; is what the suggestions are for.
pub(crate) fn last_token(text: &str) -> &str {
    text.rsplit([',', ';']).next().unwrap_or("").trim()
}

/// The last typed part, when it is worth looking up: 2 signs or more and not a
/// finished address.
pub(crate) fn suggest_token(text: &str) -> Option<String> {
    let token = last_token(text);
    let done = token.contains('@') && token.contains('.') && text.ends_with(' ');
    (token.chars().count() >= 2 && !done).then(|| token.to_owned())
}

/// A contact group in the suggestions starts with this, a pick of it adds the members.
pub(crate) const GROUP_MARK: &str = "Group · ";

/// The contact groups whose name fits the typed part, as suggestion lines.
pub(crate) fn group_matches(groups: &[settings::ContactGroup], token: &str) -> Vec<String> {
    let t = token.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    groups
        .iter()
        .filter(|g| g.name.to_lowercase().contains(&t))
        .take(SUGGESTIONS as usize)
        .map(|g| format!("{GROUP_MARK}{} ({})", g.name, g.members.len()))
        .collect()
}

/// The members of the group a suggestion line stands for, None for a normal line.
pub(crate) fn group_members(groups: &[settings::ContactGroup], line: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix(GROUP_MARK)?;
    let name = rest.rsplit_once(" (").map_or(rest, |(n, _)| n);
    groups
        .iter()
        .find(|g| g.name == name)
        .map(|g| g.members.clone())
}

/// The people of a group in one short line: the names, else the addresses.
pub(crate) fn group_line(members: &[String]) -> String {
    let names: Vec<String> = members
        .iter()
        .take(4)
        .map(|m| recips::shown_name(m))
        .collect();
    match members.len().saturating_sub(names.len()) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

/// The finds of the server after the own ones, no address two times.
pub(crate) fn merge_found(list: &mut Vec<String>, found: Vec<String>) {
    let key = |r: &str| mail::bare_address(r).unwrap_or(r).to_ascii_lowercase();
    let mut seen: std::collections::HashSet<String> = list.iter().map(|r| key(r)).collect();
    for r in found {
        if seen.insert(key(&r)) {
            list.push(r);
        }
    }
    list.truncate(SUGGESTIONS as usize * 2);
}

/// The loaded contacts of the main window that fit the typed part, "Name <address>".
/// They help offline and in the demo, where the cache of addresses is empty.
pub(crate) fn contact_matches(list: &[mail::contacts::Contact], token: &str) -> Vec<String> {
    let t = token.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    list.iter()
        .filter(|c| {
            c.display_name.to_lowercase().contains(&t)
                || c.emails.iter().any(|e| e.to_lowercase().contains(&t))
        })
        .filter_map(|c| {
            let a = c.emails.first()?;
            Some(if c.display_name.is_empty() {
                a.clone()
            } else {
                format!("{} <{a}>", c.display_name)
            })
        })
        .take(SUGGESTIONS as usize)
        .collect()
}

/// "Name <address>" lines that fit the typed part, at most SUGGESTIONS.
pub(crate) fn line_matches(list: &[String], token: &str) -> Vec<String> {
    let t = token.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    list.iter()
        .filter(|l| l.to_lowercase().contains(&t))
        .take(SUGGESTIONS as usize)
        .cloned()
        .collect()
}

/// The made-up people of the demo, it has no address book.
pub(crate) fn demo_matches(demo: bool, token: &str) -> Vec<String> {
    if !demo {
        return Vec::new();
    }
    let (to, cc) = crate::demo::many_recipients();
    let all: Vec<String> = to.into_iter().chain(cc).collect();
    line_matches(&all, token)
}

/// What the own cache knows for the typed part, right away.
pub(crate) fn cached_suggestions(store: &Mutex<Store>, token: &str) -> Vec<String> {
    store
        .lock()
        .ok()
        .and_then(|s| s.suggest_addresses(token, SUGGESTIONS).ok())
        .unwrap_or_default()
}

/// The address book of the server, after a short pause so not every key does a call.
/// None when the lookup failed.
pub(crate) async fn server_suggestions(
    timer: gpui::BackgroundExecutor,
    rt: Arc<Runtime>,
    h: SessionHandle,
    token: String,
) -> Option<Vec<String>> {
    // wait for the typing to stop, not one request per key
    timer.timer(Duration::from_millis(300)).await;
    let task = rt.spawn(async move { mail::people::search_people(&h, &token, SUGGESTIONS).await });
    match task.await {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            tracing::debug!("address book: {e:#}");
            None
        }
        Err(_) => None,
    }
}

pub(crate) fn with_suggestion(text: &str, pick: &str) -> String {
    let keep = match text.rfind([',', ';']) {
        Some(i) => &text[..=i],
        None => "",
    };
    let keep = keep.trim_end();
    if keep.is_empty() {
        format!("{pick}; ")
    } else {
        format!("{keep} {pick}; ")
    }
}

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

/// The whole original as a file when the quote has only the first part of it.
fn big_original(
    original: Option<&(MessageSummary, Option<outlook_core::MessageBody>)>,
) -> Vec<Attachment> {
    let Some((_, Some(b))) = original else {
        return Vec::new();
    };
    let page = match &b.html {
        Some(html) if mail::format::trim_html(html, QUOTE_MAX).1 => html.clone(),
        None if b.text.len() > QUOTE_MAX => format!(
            "<html><body><div style=\"white-space:pre-wrap\">{}</div></body></html>",
            mail::format::text_to_html(&b.text)
        ),
        _ => return Vec::new(),
    };
    vec![Attachment {
        name: "original-mail.html".into(),
        content_type: "text/html".into(),
        bytes: page.into_bytes(),
        inline_id: None,
    }]
}

/// Size and pixels of a picture file, None when it is no picture we can read.
fn picture_of(a: &Attachment) -> Option<crate::editor::layout::Picture> {
    let format = match a.content_type.as_str() {
        "image/png" => gpui::ImageFormat::Png,
        "image/jpeg" => gpui::ImageFormat::Jpeg,
        "image/gif" => gpui::ImageFormat::Gif,
        _ => return None,
    };
    // the size after the exif turn, gpui draws it turned too
    let (w, h) = crate::editor::picfx::oriented_size(&a.bytes)?;
    // a drawn outlook signature is drawn at twice its size
    let div = if a.inline_id.as_deref().is_some_and(sig_exact::is_sig_cid) {
        sig_exact::SCALE
    } else {
        1.
    };
    Some(crate::editor::layout::Picture {
        image: Arc::new(gpui::Image::from_bytes(format, a.bytes.clone())),
        width: w as f32 / div,
        height: h as f32 / div,
    })
}

/// The draft with the baked pictures in, see `ComposeView::sent_draft`.
fn with_baked(mut d: Draft, baked: crate::editor::BakedMail) -> Draft {
    if baked.files.is_empty() && d.body == baked.html {
        return d;
    }
    d.body = baked.html;
    let mut files: Vec<Attachment> = Vec::new();
    for (cid, from, b) in baked.files {
        let stem = d
            .attachments
            .iter()
            .find(|a| a.inline_id.as_deref() == Some(from.as_str()))
            .map(|a| {
                a.name
                    .rsplit_once('.')
                    .map_or(a.name.as_str(), |(s, _)| s)
                    .to_owned()
            })
            .unwrap_or_else(|| "picture".into());
        files.push(Attachment {
            name: format!("{stem}.{}", b.ext),
            content_type: b.content_type.into(),
            bytes: b.bytes,
            inline_id: Some(cid),
        });
    }
    d.attachments.retain(|a| {
        a.inline_id
            .as_ref()
            .is_none_or(|id| baked.used.contains(id))
    });
    d.attachments.extend(files);
    d
}

/// shown when a picture went without its effect
fn no_effect_note(n: usize, goes: &str) -> String {
    if n == 1 {
        format!("A picture effect could not be drawn, that picture {goes} without it")
    } else {
        format!("{n} picture effects could not be drawn, those pictures {goes} without")
    }
}

fn pictures_of(list: &[Attachment]) -> Vec<(String, crate::editor::layout::Picture)> {
    list.iter()
        .filter_map(|a| Some((a.inline_id.clone()?, picture_of(a)?)))
        .collect()
}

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

    /// Addresses from the own cache at once, the address book of the server a moment
    /// later on top of it.
    fn suggest(
        &mut self,
        field: AddressField,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suggest_for = Some(field);
        self._lookup = None;
        let Some(token) = suggest_token(text) else {
            self.suggestions = Vec::new();
            return;
        };
        // the contact groups first, then the people
        self.suggestions = Vec::new();
        if let Some(shell) = self.shell.upgrade() {
            let s = shell.read(cx);
            self.suggestions = group_matches(&s.settings.mail.contact_groups, &token);
            merge_found(
                &mut self.suggestions,
                cached_suggestions(&self.store, &token),
            );
            let mine = contact_matches(&s.people.list, &token);
            merge_found(&mut self.suggestions, mine);
        } else {
            self.suggestions = cached_suggestions(&self.store, &token);
        }
        merge_found(&mut self.suggestions, demo_matches(self.demo, &token));
        let (Some(h), false) = (self.handle.clone(), self.demo) else {
            return;
        };
        let rt = self.rt.clone();
        self._lookup = Some(cx.spawn_in(window, async move |this, cx| {
            let timer = cx.background_executor().clone();
            let Some(found) = server_suggestions(timer, rt, h, token).await else {
                return;
            };
            let _ = this.update_in(cx, |view, _, cx| {
                if view.suggest_for != Some(field) {
                    return;
                }
                merge_found(&mut view.suggestions, found);
                cx.notify();
            });
        }));
    }

    /// Add an address from the address book to a field, after what is there.
    pub(super) fn add_address(
        &mut self,
        field: AddressField,
        address: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = window;
        self.recips.add(field, &address);
        self.recipients_changed(cx);
        cx.notify();
    }

    /// The contacts of the main window, "Name <address>", for the address book menu.
    pub(super) fn address_book(&self, cx: &mut gpui::App) -> Vec<String> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let list: Vec<String> = shell
            .read(cx)
            .people
            .list
            .iter()
            .filter_map(|c| {
                let a = c.emails.first()?;
                Some(if c.display_name.is_empty() {
                    a.clone()
                } else {
                    format!("{} <{a}>", c.display_name)
                })
            })
            .collect();
        if list.is_empty() {
            // not loaded yet: ask it now, the next open of the menu has them
            shell.update(cx, |s, cx| {
                if !s.people.loaded && !s.people.loading {
                    s.load_people(cx);
                }
            });
        }
        list
    }

    /// A picked suggestion as recipient. A group: all its people, by click and by Enter.
    pub(super) fn add_picked(&mut self, field: AddressField, pick: &str, cx: &mut Context<Self>) {
        let members = self
            .shell
            .upgrade()
            .and_then(|s| group_members(&s.read(cx).settings.mail.contact_groups, pick));
        match members {
            Some(list) => {
                for m in list {
                    self.recips.add(field, &m);
                }
            }
            // a group line that is no group anymore (changed in between): add nothing
            None if pick.starts_with(GROUP_MARK) => {}
            None => {
                self.recips.add(field, pick);
            }
        }
    }

    fn pick_suggestion(&mut self, pick: String, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.suggest_for.unwrap_or(AddressField::To);
        let state = self.field_input(field);
        // the typed part goes, the picked person is a token
        self.add_picked(field, &pick, cx);
        state.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.suggestions.clear();
        self.recipients_changed(cx);
        cx.notify();
    }

    /// A reply shows who it goes to, like outlook. The cached mail fills To and Cc at
    /// once, the server answer (reply-to, the exact lists) replaces them when it comes.
    /// That took up to 30 seconds on a slow session, with a empty To all that time.
    /// Until the answer is there the server fills the recipients itself, so a failed
    /// lookup still sends to the sender.
    fn fill_reply_recipients(
        &mut self,
        me: &str,
        cached: (Vec<String>, Vec<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, all) = match &self.kind {
            ComposeKind::Reply(id) => (id.clone(), false),
            ComposeKind::ReplyAll(id) => (id.clone(), true),
            _ => return,
        };
        // the cached people now, remembered so the server answer can take their place
        let early = self.put_reply_people(cached, &[], cx);
        let h = self.handle.clone();
        let me = me.to_owned();
        let task = self.rt.spawn(async move {
            match h {
                Some(h) => mail::reply_recipients(&h, &id, all, &me).await,
                None => Err(anyhow::anyhow!("no session")),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = match task.await {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    tracing::warn!("reply recipients not found, the cached mail stays: {e:#}");
                    return;
                }
                Err(e) => {
                    tracing::warn!("reply recipients task: {e}");
                    return;
                }
            };
            if found.0.is_empty() && found.1.is_empty() {
                return;
            }
            let _ = this.update(cx, |view, cx| {
                view.put_reply_people(found, &early, cx);
                view.exact_recipients = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the people of a reply in To and Cc, first. `replaces` are the keys of people
    /// put there before by this (the cached ones): those go, what the user typed stays.
    /// Gives the keys of the people it put.
    fn put_reply_people(
        &mut self,
        (to, cc): (Vec<String>, Vec<String>),
        replaces: &[String],
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        if to.is_empty() && cc.is_empty() {
            return Vec::new();
        }
        // a reply all leaves out the other addresses of the account too, but
        // not the one it answers to (a reply on an own mail sent from an alias)
        let all = matches!(self.kind, ComposeKind::ReplyAll(_));
        let own: Vec<String> = self
            .senders
            .iter()
            .map(|s| settings::sender_address(s))
            .collect();
        let mine = |r: &String| all && own.contains(&settings::sender_address(r));
        let to: Vec<String> = to
            .into_iter()
            .enumerate()
            .filter(|(i, r)| *i == 0 || !mine(r))
            .map(|(_, r)| r)
            .collect();
        let cc: Vec<String> = cc.into_iter().filter(|r| !mine(r)).collect();
        let (to, cc) = (
            recips::with_names(&to, &self.name_stores),
            recips::with_names(&cc, &self.name_stores),
        );
        let put: Vec<String> = to.iter().chain(&cc).map(|r| recips::key_of(r)).collect();
        let join = |a: Vec<String>, b: &[String]| {
            let mut seen = std::collections::HashSet::new();
            a.into_iter()
                .chain(
                    b.iter()
                        .filter(|r| !replaces.contains(&recips::key_of(r)))
                        .cloned(),
                )
                .filter(|r| seen.insert(recips::key_of(r)))
                .collect::<Vec<_>>()
        };
        self.recips.to = join(to, &self.recips.to);
        self.recips.cc = join(cc, &self.recips.cc);
        auto_copies::drop_doubles(&mut self.recips, &self.auto_keys);
        self.recipients_changed(cx);
        cx.notify();
        put
    }

    /// The pictures of the quoted mail: shown in the editor and, for a reply, sent along
    /// as pictures in the text (a forward gets the attachments of the original from the
    /// server already, there it would be twice).
    fn load_quote_pictures(&mut self, original: String, cx: &mut Context<Self>) {
        let (Some(h), false) = (self.handle.clone(), self.demo) else {
            return;
        };
        let send_along = matches!(self.kind, ComposeKind::Reply(_) | ComposeKind::ReplyAll(_));
        let job = self.rt.spawn(async move {
            let list = mail::attachments::list(&h, &original).await?;
            anyhow::Ok(mail::attachments::inline_files(&h, &original, &list).await)
        });
        cx.spawn(async move |this, cx| {
            let files = match job.await {
                Ok(Ok(f)) => f,
                Ok(Err(e)) => {
                    tracing::warn!("pictures of the quoted mail not loaded: {e:#}");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update(cx, |v, cx| {
                for f in files {
                    let att = Attachment {
                        name: f.name,
                        content_type: f.content_type,
                        bytes: f.bytes,
                        inline_id: Some(f.cid.clone()),
                    };
                    let Some(pic) = picture_of(&att) else {
                        continue;
                    };
                    v.editor.update(cx, |e, cx| {
                        e.add_picture(&f.cid, pic);
                        cx.notify();
                    });
                    let known = v
                        .attachments
                        .iter()
                        .any(|a| a.inline_id.as_deref() == Some(f.cid.as_str()));
                    if send_along && !known {
                        v.attachments.push(att);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn draft(&self, cx: &gpui::App) -> Draft {
        let read = |e: &Entity<InputState>| e.read(cx).value().to_string();
        Draft {
            to: split_addresses(&self.field_text(AddressField::To, cx)),
            cc: split_addresses(&self.field_text(AddressField::Cc, cx)),
            bcc: split_addresses(&self.field_text(AddressField::Bcc, cx)),
            reply_to: split_addresses(&read(&self.reply_to)),
            subject: read(&self.subject),
            body: if self.html {
                self.editor.read(cx).html()
            } else {
                self.editor.read(cx).text()
            },
            html: self.html,
            importance: self.importance,
            sensitivity: self.sensitivity,
            read_receipt: self.read_receipt,
            delivery_receipt: self.delivery_receipt,
            categories: self.categories.clone(),
            send_at: self.send_at,
            remind_at: self.remind.at,
            pgp: self.pgp,
            smime: self.smime.and_then(|m| m.some()),
            // the outbox gives a new mark when it goes out, this mail was not sent yet
            outbox_id: None,
            // with other addresses the account itself is written out too: a draft saved
            // with an alias before goes back to the account then, the server and the
            // imap draft keep a From that is left out
            from: self.from.clone().or_else(|| {
                (!self.senders.is_empty() && !self.from_label.is_empty())
                    .then(|| self.from_label.clone())
            }),
            // a picture deleted from the text is no attachment anymore
            attachments: {
                let used = self.editor.read(cx).picture_ids();
                self.attachments
                    .iter()
                    .filter(|a| a.inline_id.as_ref().is_none_or(|id| used.contains(id)))
                    .cloned()
                    .collect()
            },
            links: self.links.clone(),
            own_quote: self.own_quote,
            exact_recipients: self.exact_recipients,
            // the one place: every copy of this mail (outbox, local draft, quit, a
            // reopen) knows the files of the original are still coming. A server draft
            // can not hold it, there it falls off by itself
            originals: if self.originals_pending() {
                self.originals_need.clone()
            } else {
                None
            },
        }
    }

    /// The mail as it goes out: pictures with a border, shadow or frame get it drawn in
    /// their pixels, many mail programs skip that css. The originals stay in
    /// `self.attachments`, so a change later starts from them. A saved draft keeps the
    /// originals with the format in the html, it opens again as it was.
    /// The drawing is heavy with big photos, so it runs in the background. Gives the
    /// draft and how many pictures went without their effect.
    fn sent_draft(&self, d: Draft, cx: &gpui::App) -> Task<(Draft, usize)> {
        if !d.html {
            return Task::ready((d, 0));
        }
        let (doc, pictures, avail) = self.editor.read(cx).bake_input();
        let sigs = self.signatures.clone();
        cx.background_executor().spawn(async move {
            let baked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::editor::bake_doc(&doc, &pictures, avail)
            }));
            let (d, failed) = match baked {
                Ok(b) => {
                    let failed = b.failed;
                    (with_baked(d, b), failed)
                }
                Err(_) => {
                    // the mail is not lost: as it is in the editor, the format as css
                    tracing::warn!("drawing the picture effects crashed, sending without");
                    (d, 1)
                }
            };
            // the drawn outlook signature goes out as its real html
            let (body, attachments) = sig_exact::expand(d.body, d.attachments, &sigs);
            (Draft { body, attachments, ..d }, failed)
        })
    }

    /// Pictures go in the text where the cursor is, sent as inline attachments.
    fn insert_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.html {
            self.error = Some("Pictures in the text need HTML, turn HTML on".into());
            cx.notify();
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let already: u64 = self.attachments.iter().map(|a| a.bytes.len() as u64).sum();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let read = cx
                .background_executor()
                .spawn(async move { files::read_attachments(paths, already) })
                .await;
            let _ = this.update_in(cx, |v, _window, cx| {
                match read {
                    Ok(files) => {
                        for mut f in files {
                            if !f.content_type.starts_with("image/") {
                                v.error = Some(format!("{} is no picture, use Attach", f.name));
                                continue;
                            }
                            let n = v.attachments.len() + 1;
                            let cid = format!(
                                "img{n}.{}@kopermail",
                                chrono::Utc::now().timestamp_millis()
                            );
                            let Some(pic) = picture_of(&f) else {
                                v.error =
                                    Some(format!("{} could not be read as a picture", f.name));
                                continue;
                            };
                            v.editor.update(cx, |e, cx| e.insert_picture(&cid, pic, cx));
                            f.inline_id = Some(cid);
                            v.attachments.push(f);
                        }
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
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

    /// Draw the mail like the receiver will see it, through the render browser.
    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        let bake = self.sent_draft(self.draft(cx), cx);
        cx.spawn(async move |this, cx| {
            let (d, failed) = bake.await;
            let _ = this.update(cx, |v, cx| {
                if failed > 0 {
                    v.status = Some(no_effect_note(failed, "shows"));
                }
                v.draw_preview(d, cx);
            });
        })
        .detach();
    }

    fn draw_preview(&mut self, d: Draft, cx: &mut Context<Self>) {
        let body = if d.html {
            mail::format::mail_font(&d.body)
        } else {
            mail::format::text_to_html(&d.body)
        };
        let inline: Vec<(String, String)> = d
            .attachments
            .iter()
            .filter_map(|a| {
                use base64::Engine as _;
                let cid = a.inline_id.clone()?;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&a.bytes);
                Some((cid, format!("data:{};base64,{b64}", a.content_type)))
            })
            .collect();
        let page = mail::format::for_render(Some(&body), "", &inline);
        let opts = session::RenderOptions {
            width: crate::mail_view::MAIL_WIDTH.min(720),
            scale: self.scale,
            allow_remote: false,
        };
        let (cell, browser) = (self.renderer.clone(), self.browser.clone());
        let task = self
            .rt
            .spawn(crate::mail_view::draw(cell, browser, page, opts));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |v, cx| {
                match outcome {
                    Ok(Ok(m)) => {
                        v.preview_size = (m.width as f32, m.height as f32);
                        v.preview = Some(Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            m.png,
                        )));
                    }
                    Ok(Err(e)) => v.error = Some(format!("Preview: {e:#}")),
                    Err(e) => v.error = Some(format!("Preview crashed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Quick checks so a typo shows here and not as a failed send later.
    fn check(&self, d: &Draft) -> Result<(), String> {
        for (field, list) in [
            ("To", &d.to),
            ("Cc", &d.cc),
            ("Bcc", &d.bcc),
            ("Reply to", &d.reply_to),
        ] {
            if let Some(bad) = list.iter().find(|a| mail::bare_address(a).is_none()) {
                return Err(format!("Not a mail address in {field}: {bad}"));
            }
        }
        let nobody = d.to.is_empty() && d.cc.is_empty() && d.bcc.is_empty();
        match self.kind {
            ComposeKind::New if nobody => return Err("Add at least one recipient".into()),
            ComposeKind::Forward(_) if d.to.is_empty() => {
                return Err("A forward needs at least one To recipient".into());
            }
            _ => {}
        }
        if let Some(at) = d.send_at
            && at <= chrono::Utc::now().timestamp() + 60
        {
            return Err("The send time is in the past".into());
        }
        Ok(())
    }

    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |v, cx| v.add_files(paths, cx));
        })
        .detach();
    }

    /// Files from the picker or dropped from the file manager, read off the ui thread
    /// with the same size checks.
    fn add_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        // a chip at once, read off the ui thread with a bar, see uploads.rs
        self.start_uploads(paths, cx);
    }

    /// Files made somewhere else (dragged mails as .eml), same checks as picked ones.
    pub(crate) fn attach_paths(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.add_files(paths, cx);
    }

    /// Mails dragged on this mail: the shell gets them and gives them back as files.
    pub(crate) fn drop_mails(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let me = cx.entity().downgrade();
        let ids = ids.to_vec();
        // later, never inside a update of this view (the shell may read it)
        cx.defer(move |cx| shell.update(cx, |s, cx| s.attach_mails(&ids, me, cx)));
    }

    /// Files on the server draft that are not one of our local files.
    fn existing_attachments(&self) -> impl Iterator<Item = &mail::UploadedAttachment> {
        let local: Vec<(String, u64)> = self
            .attachments
            .iter()
            .map(|a| (a.name.clone(), a.bytes.len() as u64))
            .collect();
        self.dref
            .iter()
            .flat_map(|r| r.uploaded.iter())
            .filter(move |u| !local.iter().any(|(n, s)| n == &u.name && *s == u.size))
    }

    fn remove_local(&mut self, i: usize) {
        if i >= self.attachments.len() {
            return;
        }
        let a = self.attachments.remove(i);
        // already uploaded by an autosave: remove it on the server too
        if let Some(r) = self.dref.as_mut()
            && let Some(u) = r
                .uploaded
                .iter()
                .find(|u| u.name == a.name && u.size == a.bytes.len() as u64)
        {
            let id = u.id.clone();
            r.remove.push(id);
        }
    }

    fn remove_existing(&mut self, id: &str) {
        if let Some(r) = self.dref.as_mut() {
            r.uploaded.retain(|u| u.id != id);
            r.remove.push(id.to_owned());
        }
    }

    fn start_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        self._autosave = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSAVE_EVERY).await;
                let go = this.update_in(cx, |v, window, cx| {
                    let d = v.draft(cx);
                    let empty =
                        d.body.trim().is_empty() && d.subject.trim().is_empty() && d.to.is_empty();
                    let changed = v.saved_print != Some(fingerprint(&d));
                    // only here on this computer: try the server again when it is there
                    let to_server = v.local_row.is_some() && {
                        v.refresh_handle(cx);
                        v.handle.is_some()
                    };
                    if !v.busy && !empty && (changed || to_server) {
                        v.save(false, window, cx);
                    }
                });
                if go.is_err() {
                    return;
                }
            }
        }));
    }

    /// Save to Drafts. `close` shuts the window after a good save.
    /// Gone after send, discard or close: the tab in the main window, or the window.
    pub(crate) fn close_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.embedded {
            window.remove_window();
            return;
        }
        self.close_tab(cx);
    }

    /// The tab in the main window goes.
    fn close_tab(&mut self, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        if let Some(shell) = self.shell.upgrade() {
            // later, never while the main window is in an update of its own
            cx.defer(move |cx| shell.update(cx, |s, cx| s.close_compose_tab(id, cx)));
        }
    }

    /// The x on its tab: save what was typed, then close. Nothing to save: close.
    pub(crate) fn close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // opened offline and signed in after: the old handle said "not signed in"
        self.refresh_handle(cx);
        let d = self.draft(cx);
        let saved = self.saved_print == Some(fingerprint(&d));
        let empty = d.body.trim().is_empty() && d.subject.trim().is_empty() && d.to.is_empty();
        // demo saves nothing by design, the status line says so already
        if self.sending {
            // the pictures are still drawn for a send, ask if that one stops
            self.ask_stop_send(window, cx);
        } else if self.demo || saved || empty {
            self.close_view(window, cx);
        } else if self.busy {
            // a autosave is running, close when that one is done
            self.close_after_save = true;
        } else {
            self.close_keeping_here(window, cx);
        }
    }

    /// Close at once: the draft is kept on this computer and goes to Drafts in the
    /// background. Before the window stayed open until the server answered, on a slow
    /// session that was up to a minute. Keeping here fails: the old way, save then close
    fn close_keeping_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.keep_local(cx) {
            tracing::warn!("draft not kept here on close ({e}), saving to the server first");
            self.save(true, window, cx);
            return;
        }
        tracing::info!("draft kept on this computer on close, it goes to Drafts in the background");
        self.close_view(window, cx);
        let (shell, account) = (self.shell.clone(), self.account.clone());
        let Some(row) = self.local_row else {
            return;
        };
        // later, never inside a update of the shell. The row is marked closed there
        // first: a separate window can still live a moment and then it was skipped
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.local_draft_closed(&account, row, cx));
        });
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

    fn save(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.sending {
            return;
        }
        self.refresh_handle(cx);
        if self.demo {
            self.status = Some("Demo mode: drafts are not saved".into());
            cx.notify();
            return;
        }
        let Some(handle) = self.handle.clone() else {
            // no session: kept on this computer, it goes to Drafts later
            self.save_failed("not signed in".into(), close, window, cx);
            return;
        };
        let draft = self.draft(cx);
        // the print of what is on screen, so a later change is still seen
        let print = fingerprint(&draft);
        let draft = draft.for_saving();
        let (kind, dref) = (self.kind.clone(), self.dref.clone());
        self.busy = true;
        self.saving = true;
        self.status = Some("Saving...".into());
        let task = self.rt.spawn(async move {
            // a session that does not answer may not keep the save (and Send) blocked
            match tokio::time::timeout(SAVE_TIMEOUT, mail::save(&handle, &kind, &draft, dref)).await
            {
                Ok(r) => r,
                Err(_) => Err(anyhow::anyhow!("the server did not answer in time")),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match task.await {
                Ok(r) => r.map_err(|e| format!("{e:#}")),
                Err(e) => Err(format!("crashed: {e}")),
            };
            let _ = this.update_in(cx, |v, window, cx| {
                v.saving = false;
                if v.sending {
                    // Send came during this save: only its draft counts, the send goes on
                    if let Ok(r) = outcome {
                        v.dref = Some(r);
                        v.drop_local_row(cx);
                    }
                    // the send was waiting on this save, now it can go
                    if let Some((draft, failed)) = v.baked.take() {
                        v.busy = false;
                        v.sending = false;
                        v.status = None;
                        v.queue_baked(draft, failed, window, cx);
                    }
                    return;
                }
                v.busy = false;
                match outcome {
                    Ok(r) => {
                        v.dref = Some(r);
                        v.saved_print = Some(print);
                        v.drop_local_row(cx);
                        v.status = Some(format!(
                            "Saved to Drafts {}",
                            chrono::Local::now().format("%H:%M")
                        ));
                        v.error = None;
                        if v.discard_after_save {
                            // Discard was clicked during the save: the new draft goes too
                            v.discard_after_save = false;
                            v.discard_confirmed(Some(window), cx);
                            return;
                        }
                        if std::mem::take(&mut v.close_after_save) {
                            // the x came during this save, check again (maybe save once more)
                            v.close_request(window, cx);
                            cx.notify();
                            return;
                        }
                        // typed on during the save: keep the window, that text is not saved yet
                        let changed = fingerprint(&v.draft(cx)) != print;
                        if close && !changed {
                            v.close_view(window, cx);
                        } else if close {
                            v.status =
                                Some("Saved, but you changed it meanwhile, save again".into());
                        }
                    }
                    Err(e) => {
                        if v.discard_after_save {
                            // Discard came during a save that failed: nothing to keep
                            v.discard_after_save = false;
                            v.discard_confirmed(Some(window), cx);
                            return;
                        }
                        let closing = std::mem::take(&mut v.close_after_save) || close;
                        v.save_failed(e, closing, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a save that runs does not hold Send: the outbox sends it, with the draft of
        // the save when that one is back before the pictures are done
        if self.sending || self.send_waits_for_uploads(false, cx) {
            return;
        }
        self.refresh_handle(cx);
        let draft = self.draft(cx);
        if let Err(e) = self.check(&draft) {
            self.error = Some(e);
            cx.notify();
            return;
        }
        // no subject or a forgotten file: ask first, the bar under Send has Send anyway
        let own_text = self.editor.read(cx).text();
        // a forward has the files of the original with it
        let has_files = !draft.attachments.is_empty()
            || !draft.links.is_empty()
            || self.dref.as_ref().is_some_and(|r| !r.uploaded.is_empty())
            || matches!(self.kind, ComposeKind::Forward(_));
        if self.smime_missing_before_send(&draft, cx) {
            return;
        }
        let warn = checks::send_warnings(&draft.subject, &own_text, has_files);
        if !warn.is_empty() {
            self.send_warn = Some(warn);
            cx.notify();
            return;
        }
        self.send_now(window, cx);
    }

    /// Send without the questions, after Send anyway.
    pub(super) fn send_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Send anyway comes here direct: also that one waits for files still coming
        self.originals_to_outbox = false;
        if self.sending || self.send_waits_for_uploads(true, cx) {
            return;
        }
        let to_outbox =
            std::mem::take(&mut self.originals_to_outbox) && self.originals_pending();
        self.send_warn = None;
        // a drawing left on the canvas goes along, also without "Insert drawing"
        self.draw_flush(cx);
        let mut draft = self.draft(cx);
        // the files of the original still coming: the outbox gets them and the window
        // closes now. Not for a sealed mail or "Send anyway": that one goes without
        if to_outbox && draft.originals.is_some() {
            tracing::info!("send: the files of the original are not in yet, the outbox gets them");
        } else {
            draft.originals = None;
        }
        // a picture that went missing on the way out is easy to see in the log then
        tracing::info!(
            "send: {} files kept of {}, {} pictures in the text",
            draft.attachments.len(),
            self.attachments.len(),
            self.editor.read(cx).picture_ids().len()
        );
        if let Err(e) = self.check(&draft) {
            self.error = Some(e);
            cx.notify();
            return;
        }
        // the To line is final now: keep the language for that person
        self.remember_spell_lang(cx);
        // busy while the pictures are drawn: a second click does nothing
        self.busy = true;
        self.sending = true;
        self.send_gen += 1;
        let gen_now = self.send_gen;
        self.status = Some("Sending...".into());
        cx.notify();
        let bake = self.sent_draft(draft, cx);
        cx.spawn_in(window, async move |this, cx| {
            let (draft, failed) = bake.await;
            let _ = this.update_in(cx, |v, window, cx| {
                if v.send_gen != gen_now || !v.sending {
                    // stopped with the x meanwhile, this one does not go
                    return;
                }
                if v.saving {
                    // a autosave is still on the way, wait for its draft
                    v.baked = Some((draft, failed));
                    return;
                }
                v.busy = false;
                v.sending = false;
                v.status = None;
                if std::mem::take(&mut v.discard_after_save) {
                    // Discard came during the drawing: that wins, nothing goes out
                    v.discard_confirmed(Some(window), cx);
                    return;
                }
                v.queue_baked(draft, failed, window, cx);
            });
        })
        .detach();
    }

    fn queue_baked(
        &mut self,
        draft: Draft,
        failed: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if failed > 0 {
            let _ = self.shell.update(cx, |s, cx| {
                s.notice = Some(no_effect_note(failed, "went"));
                cx.notify();
            });
        }
        let (kind, dref) = (self.kind.clone(), self.dref.clone());
        // it goes out through the account it was written from, not the open one
        let account = self.account.clone();
        let _ = self.shell.update(cx, |s, cx| {
            s.queue_send(account, kind, draft, dref, cx);
            cx.notify();
        });
        // it is in the outbox now, the local copy may not go to Drafts after
        self.drop_local_row(cx);
        self._autosave = None;
        self.close_view(window, cx);
    }

    /// Ask first: the dialog of the main window for a tab there, the own prompt of the
    /// window for a mail in a window of its own.
    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Discard this mail?";
        const TEXT: &str = "What you wrote is thrown away, the draft too. This can not be undone.";
        let me = cx.entity().downgrade();
        if self.embedded {
            if let Some(shell) = self.shell.upgrade() {
                shell.update(cx, |s, cx| {
                    s.ask(
                        TITLE,
                        TEXT,
                        "Discard",
                        true,
                        move |_, cx| {
                            let _ = me.update(cx, |v, cx| v.discard_confirmed(None, cx));
                        },
                        cx,
                    )
                });
            }
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            TITLE,
            Some(TEXT),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update_in(cx, |v, window, cx| v.discard_confirmed(Some(window), cx));
            }
        })
        .detach();
    }

    /// After the yes. `window` is None from the dialog of the main window (a tab).
    fn discard_confirmed(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.discard_armed = true;
        if self.sending {
            // a send that still draws its pictures stops, the discard wins
            self.stop_send();
        }
        if self.busy {
            // a save is running, without its result the server draft would stay
            self.discard_after_save = true;
            self.status = Some("Discarding after the save...".into());
            cx.notify();
            return;
        }
        self._autosave = None;
        self.drop_local_row(cx);
        if let (Some(r), Some(h), false) = (self.dref.clone(), self.handle.clone(), self.demo) {
            let task = self.rt.spawn(async move { mail::discard(&h, &r.id).await });
            let shell = self.shell.clone();
            cx.spawn(async move |_, cx| {
                if let Ok(Err(e)) = task.await {
                    let _ = shell.update(cx, |s, cx| {
                        s.notice = Some(format!("The draft could not be removed: {e:#}"));
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        match window {
            Some(window) => self.close_view(window, cx),
            None => self.close_tab(cx),
        }
    }

    /// The people for the typed part, like the @ list: avatar, name, address.
    fn suggestion_list(
        &self,
        p: &theme::Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut list = v_flex()
            .id("suggestions")
            .occlude()
            .w(crate::theme::spx(360.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .border_1()
            .border_color(p.border)
            .bg(p.raised)
            .text_color(p.text)
            .shadow_md();
        let groups = self
            .shell
            .upgrade()
            .map(|sh| sh.read(cx).settings.mail.contact_groups.clone())
            .unwrap_or_default();
        for (i, s) in self.suggestions.iter().enumerate() {
            let pick = s.clone();
            let hover = p.selected;
            // a group: under its name who is in it, not the name two times
            let (name, addr, photo) = match group_members(&groups, s) {
                Some(members) => (s.clone(), group_line(&members), None),
                None => {
                    let addr = recips::address_of(s);
                    let photo = self.photo_of(&addr, cx);
                    (recips::shown_name(s), addr, photo)
                }
            };
            list = list.child(
                div()
                    .id(("suggestion", i))
                    .cursor_pointer()
                    .hover(move |st| st.bg(hover))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |v, _, window, cx| {
                            v.pick_suggestion(pick.clone(), window, cx);
                        }),
                    )
                    .child(recip_field::person_row(
                        &name,
                        &addr,
                        photo,
                        self.scale,
                        i == 0,
                        p,
                    )),
            );
        }
        list
    }

    /// Over the whole mail while files are dragged on it: the colour under the fields was
    /// hidden by them, you could not see that you can drop here.
    fn drop_hint(p: &theme::Palette) -> gpui::Div {
        div()
            .absolute()
            .inset_0()
            .p_4()
            .invisible()
            .group_drag_over::<gpui::ExternalPaths>(DROP_GROUP, |s| s.visible())
            .group_drag_over::<crate::views::drag::DraggedMails>(DROP_GROUP, |s| s.visible())
            .child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded_lg()
                    .border_2()
                    .border_dashed()
                    .border_color(p.accent)
                    .bg(p.surface.opacity(0.9))
                    .text_color(p.accent)
                    .text_lg()
                    .child(IconName::Paperclip)
                    .child("Drop to attach"),
            )
    }

    fn files_row(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        let hover = p.selected;
        // a click opens the file. A long name is cut, two of them fit on a row then
        let chip = |id: (&'static str, usize), label: String| {
            h_flex()
                .id(id)
                .max_w(crate::theme::spx(FILE_CHIP_W))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .tooltip({
                    let tip = format!("Open {label}");
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .gap_1()
                .px_2()
                .py_0p5()
                .border_1()
                .border_color(p.border)
                .text_sm()
                .child(div().flex_none().child(IconName::Paperclip))
                .child(div().min_w_0().truncate().child(label))
        };
        let mut files = h_flex().gap_2().flex_wrap();
        // a picture in the text has no chip, like outlook: it is there in the text, and
        // deleting it there takes it out of the mail too
        for (i, a) in self
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, a)| a.inline_id.is_none())
        {
            files = files.child(
                chip(
                    ("open-att", i),
                    format!("{} ({})", a.name, uploads::size_label(a.bytes.len() as u64)),
                )
                .relative()
                .on_click(cx.listener(move |v, _, window, cx| v.open_local(i, window, cx)))
                .children(uploads::server_bar(&a.name, a.bytes.len() as u64, p))
                .child(
                    Button::new(("remove-att", i))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.remove_local(i);
                            cx.notify();
                        })),
                ),
            );
        }
        for (i, l) in self.links.iter().enumerate() {
            files = files.child(
                h_flex()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .border_1()
                    .border_color(p.accent)
                    .text_sm()
                    .child(IconName::Link)
                    .child(format!("{} (link)", l.name))
                    .child(
                        Button::new(("remove-link", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if i < v.links.len() {
                                    v.links.remove(i);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let existing: Vec<(String, String, u64)> = self
            .existing_attachments()
            .map(|u| (u.id.clone(), u.name.clone(), u.size))
            .collect();
        for (i, (id, name, size)) in existing.into_iter().enumerate() {
            let open = id.clone();
            files = files.child(
                chip(("open-existing", i), format!("{name} ({} KB)", size.div_ceil(1024)))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.open_on_server(open.clone(), window, cx);
                    }))
                    .child(
                    Button::new(("remove-existing", i))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.remove_existing(&id);
                            cx.notify();
                        })),
                ),
            );
        }
        files.children(self.upload_chips(p, cx))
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

    fn preview_panel(&self, p: &theme::Palette, _cx: &mut Context<Self>) -> gpui::Div {
        let mut col = v_flex().gap_2();
        if self.preview_on
            && let Some(img) = &self.preview
        {
            let (w, h) = self.preview_size;
            col = col.child(
                div()
                    .w(px(w))
                    .h(px(h))
                    .bg(gpui::white())
                    .border_1()
                    .border_color(p.border)
                    .child(gpui::img(img.clone()).size_full()),
            );
        }
        col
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

impl Shell {
    pub fn open_compose(&mut self, kind: ComposeKind, cx: &mut Context<Self>) {
        self.open_compose_with(kind, None, cx);
    }

    /// From a mail in its own window: the compose is a tab of the main window, that one
    /// comes to the front, else the reply opened behind the mail and nothing seemed to happen.
    pub fn open_compose_front(&mut self, kind: ComposeKind, cx: &mut Context<Self>) {
        self.open_compose(kind, cx);
        if self.settings.mail.compose_in_window {
            return;
        }
        let main = self.main_window;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, _| window.activate_window());
        });
    }

    /// `prefill` is a draft from Drafts, or a mail back from Undo send.
    pub fn open_compose_with(
        &mut self,
        kind: ComposeKind,
        prefill: Option<(Draft, Option<DraftRef>)>,
        cx: &mut Context<Self>,
    ) {
        self.open_compose_full(kind, prefill, None, None, cx);
    }

    /// Same, but written from `account` (a mail of the outbox back for a fix).
    pub(crate) fn open_compose_from(
        &mut self,
        account: String,
        kind: ComposeKind,
        prefill: Option<(Draft, Option<DraftRef>)>,
        cx: &mut Context<Self>,
    ) {
        self.open_compose_full(kind, prefill, None, Some(account), cx);
    }

    /// A reply with a text on top already (from the assistant): subject, signature and
    /// the quoted mail like a normal reply.
    pub fn open_reply_with_text(
        &mut self,
        kind: ComposeKind,
        html: String,
        cx: &mut Context<Self>,
    ) {
        self.open_compose_full(kind, None, Some(html), None, cx);
    }

    fn open_compose_full(
        &mut self,
        kind: ComposeKind,
        prefill: Option<(Draft, Option<DraftRef>)>,
        intro: Option<String>,
        from: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // the automatic Cc/Bcc: a new mail, reply or forward (also one with people in it
        // already, like mailto), not a saved draft or a mail back from the outbox
        let auto = from.is_none() && prefill.as_ref().is_none_or(|(_, r)| r.is_none());
        // the account it is written from, the open one when nothing else is said
        let from = from
            .filter(|a| a == &self.active_id || self.others.iter().any(|o| &o.id == a))
            .unwrap_or_else(|| self.active_id.clone());
        // the open account first, then the account the mail is answered from: a mail of
        // an other account in the folder pane is not in the open store, the reply came
        // without subject and without the quote
        let stores: Vec<_> = std::iter::once(self.store.clone())
            .chain(
                self.store_for(&from)
                    .filter(|s| !std::sync::Arc::ptr_eq(s, &self.store)),
            )
            .collect();
        let original = match &kind {
            ComposeKind::New => None,
            ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) | ComposeKind::Forward(id) => self
                .visible_messages()
                .iter()
                .find(|m| &m.id == id)
                .cloned()
                // the mail open in the reader, also when its list is an other one
                .or_else(|| self.selected().filter(|m| &m.id == id).cloned())
                .or_else(|| {
                    stores
                        .iter()
                        .find_map(|st| st.lock().ok().and_then(|s| s.message(id).ok().flatten()))
                }),
        };
        // the text the reader has open first: it is not always in the cache (the demo,
        // a mail that was never kept offline), and then the reply had no quote at all
        let quoted_body = original.as_ref().and_then(|m| {
            self.body.clone().filter(|b| b.id == m.id).or_else(|| {
                stores
                    .iter()
                    .find_map(|st| st.lock().ok().and_then(|s| s.body(&m.id).ok().flatten()))
            })
        });
        if !matches!(kind, ComposeKind::New) && (original.is_none() || quoted_body.is_none()) {
            tracing::warn!(
                "compose: the original mail is not cached (found {}, body {}), the quote stays out",
                original.is_some(),
                quoted_body.is_some()
            );
        }
        let subject = original
            .as_ref()
            .map(|m| {
                let prefix = if matches!(kind, ComposeKind::Forward(_)) {
                    "FW: "
                } else {
                    "RE: "
                };
                let lower = m.subject.to_ascii_lowercase();
                // "FW: x" answered is "RE: FW: x", outlook does the same
                let has_prefix = if matches!(kind, ComposeKind::Forward(_)) {
                    lower.starts_with("fw:") || lower.starts_with("fwd:")
                } else {
                    lower.starts_with("re:")
                };
                if has_prefix {
                    m.subject.clone()
                } else {
                    format!("{prefix}{}", m.subject)
                }
            })
            .unwrap_or_default();
        // the signature of the account it is written from, else the general one
        let reply = !matches!(kind, ComposeKind::New);
        let signature = self
            .settings
            .mail
            .default_signature(&from, reply)
            .map(|s| s.text.clone());
        let editing = prefill.as_ref().is_some_and(|(_, r)| r.is_some());
        let me = if from == self.active_id {
            // the main account also before its session is there (offline, demo)
            let saved = (from == crate::accounts::PRIMARY)
                .then(|| self.settings.general.account.clone())
                .flatten();
            self.account
                .as_ref()
                .map(|(_, a)| a.clone())
                .or(saved)
                .unwrap_or_default()
        } else {
            self.others
                .iter()
                .find(|o| o.id == from)
                .map(|o| o.address.clone())
                .unwrap_or_default()
        };
        let original = original.map(|m| (m, quoted_body));
        // the default template of the account, not for a draft or a text that came along
        let template = if prefill.is_none() && intro.is_none() {
            self.start_template(&kind, &from, original.as_ref(), &subject, &me, cx)
        } else {
            None
        };
        let subject = template
            .as_ref()
            .and_then(|t| t.subject.clone())
            .unwrap_or(subject);
        let mail_settings = &self.settings.mail;
        let title = kind_title(&kind, editing);
        let in_window = self.settings.mail.compose_in_window;
        // signed by default per account, only with a key of its own (or its owner's)
        let pgp_default = (self.settings.pgp.signs(&from) && self.pgp_key_account(&from).is_some())
            .then_some(mail::PgpMode::Sign);
        let (smime_default, smime_book) = self.smime_compose_init(&from);
        // the web pictures of the quote only when the reader shows them for that mail
        // (the setting or a trusted sender), never from Junk
        let web_pictures = original.as_ref().is_some_and(|(m, _)| {
            self.folder_ranks.get(&m.folder_id) != Some(&4) && self.reader_allows_remote(&m.id)
        });
        let init = ComposeInit {
            read_receipt: mail_settings.ask_read_receipt,
            embedded: !in_window,
            pgp_default,
            smime_default,
            smime_book,
            kind,
            original,
            time_fmt: self.settings.regional.time_format,
            prefill,
            intro,
            subject,
            signature,
            template,
            html: mail_settings.compose_html,
            signatures: mail_settings.signatures_for(&from),
            templates: mail_settings.templates_for(&from),
            categories: self.categories.clone(),
            renderer: self.renderer.clone(),
            browser: self.settings.general.browser.clone(),
            preview: self.demo && std::env::args().any(|a| a == "--demo-open=compose-preview"),
            store: self.store_for(&from).unwrap_or_else(|| self.store.clone()),
            handle: self.handle_for(&from),
            rt: self.rt.clone(),
            demo: self.demo,
            shell: cx.entity().downgrade(),
            me,
            // only over smtp (imap, pop3, Gmail): outlook sends from the mailbox itself
            senders: if self.is_local_account(&from) {
                mail_settings
                    .send_from
                    .get(&from)
                    .cloned()
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            auto_copies: if auto {
                auto_copies::copies_for(&mail_settings.auto_copies, &from)
            } else {
                Default::default()
            },
            account: from,
            web_pictures,
            emoticons: mail_settings.emoticons,
            emoji_recent: mail_settings.emoji_recent.clone(),
            local_row: self.local.opening.take(),
            name_stores: self.name_stores(),
        };
        if !in_window {
            // a tab in the main window, made in the next frame (that needs the window)
            self.pending_compose.push(init);
            self.view = crate::state::View::Mail;
            cx.notify();
            return;
        }
        // after this update: the new window draws at once and may read the shell
        let me = cx.entity().downgrade();
        let title = title.to_string();
        let system_bar = self.settings.appearance.system_title_bar;
        cx.defer(move |cx| {
            if let Err(e) = open_compose_window(title, init, system_bar, cx) {
                let _ = me.update(cx, |s, cx| {
                    s.notice = Some(format!("Cannot open the compose window: {e}"));
                    cx.notify();
                });
            }
        });
    }
}

/// A window of its own for a mail being written (new, or popped out of its tab).
pub(crate) fn open_compose_window(
    title: String,
    init: ComposeInit,
    system_bar: bool,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    open_window_for(title, system_bar, cx, move |window, cx| {
        cx.new(|cx| ComposeView::new(init, window, cx))
    })
}

pub(crate) fn open_window_for(
    title: String,
    system_bar: bool,
    cx: &mut gpui::App,
    build: impl FnOnce(&mut Window, &mut gpui::App) -> Entity<ComposeView> + 'static,
) -> anyhow::Result<()> {
    {
        let bounds = Bounds::centered(None, size(px(820.), px(760.)), cx);
        // our own title bar like the main window, it holds the quick buttons
        let options = crate::chrome::window_options(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // the desktop entry (and its icon) is found through the app id
                app_id: Some(settings::APP_NAME.into()),
                ..Default::default()
            },
            title.into(),
            system_bar,
        );
        gpui_kit::open_window(options, cx, build).map(|_| ())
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

/// Who a reply goes to from what is in the cache: the sender, and for reply all also
/// the To and Cc of the mail, without me.
fn cached_recipients(
    original: Option<&(MessageSummary, Option<outlook_core::MessageBody>)>,
    kind: &ComposeKind,
    me: &str,
) -> (Vec<String>, Vec<String>) {
    let Some((m, body)) = original else {
        return (Vec::new(), Vec::new());
    };
    let all = matches!(kind, ComposeKind::ReplyAll(_));
    let mine =
        |r: &String| !me.is_empty() && mail::bare_address(r).unwrap_or(r).eq_ignore_ascii_case(me);
    let sender = match (m.from.trim(), m.from_address.trim()) {
        (_, "") => None,
        ("", a) => Some(a.to_owned()),
        (n, a) if n.eq_ignore_ascii_case(a) => Some(a.to_owned()),
        (n, a) => Some(format!("{n} <{a}>")),
    };
    let mut to: Vec<String> = sender.into_iter().collect();
    let mut cc = Vec::new();
    if all && let Some(b) = body {
        to.extend(b.to.iter().filter(|r| !mine(r)).cloned());
        cc.extend(b.cc.iter().filter(|r| !mine(r)).cloned());
    }
    (to, cc)
}

#[cfg(test)]
mod cached_tests {
    use super::*;

    fn original(from: &str, addr: &str) -> (MessageSummary, Option<outlook_core::MessageBody>) {
        let m: MessageSummary = serde_json::from_value(serde_json::json!({
            "id": "m1", "folder_id": "f", "subject": "s", "from": from, "preview": "",
            "received": 0, "is_read": true, "flagged": false, "has_attachments": false,
            "from_address": addr,
        }))
        .unwrap();
        let body = outlook_core::MessageBody {
            to: vec!["Me <me@x.com>".into(), "Ann <ann@x.com>".into()],
            cc: vec!["bob@x.com".into(), "ME@X.COM".into()],
            ..Default::default()
        };
        (m, Some(body))
    }

    #[test]
    fn reply_goes_to_the_sender_only() {
        let o = original("Team Lead", "lead@x.com");
        let (to, cc) = cached_recipients(Some(&o), &ComposeKind::Reply("m1".into()), "me@x.com");
        assert_eq!(to, ["Team Lead <lead@x.com>"]);
        assert!(cc.is_empty());
    }

    #[test]
    fn reply_all_adds_the_others_without_me() {
        let o = original("Last, First", "lead@x.com");
        let (to, cc) = cached_recipients(Some(&o), &ComposeKind::ReplyAll("m1".into()), "me@x.com");
        assert_eq!(to, ["Last, First <lead@x.com>", "Ann <ann@x.com>"]);
        assert_eq!(cc, ["bob@x.com"]);
    }

    #[test]
    fn no_address_or_no_mail_gives_nothing() {
        let o = original("Someone", "");
        let kind = ComposeKind::Reply("m1".into());
        assert_eq!(cached_recipients(Some(&o), &kind, "me@x.com").0.len(), 0);
        assert_eq!(cached_recipients(None, &kind, "me@x.com"), (vec![], vec![]));
        // name same as the address: no "a <a>"
        let o = original("lead@x.com", "lead@x.com");
        assert_eq!(cached_recipients(Some(&o), &kind, "").0, ["lead@x.com"]);
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;

    #[test]
    fn the_line_under_a_group_names_its_people() {
        let few = vec!["Ana <a@x.com>".to_owned(), "b@x.com".to_owned()];
        assert_eq!(group_line(&few), "Ana, b@x.com");
        let many: Vec<String> = (0..6).map(|i| format!("p{i}@x.com")).collect();
        assert_eq!(
            group_line(&many),
            "p0@x.com, p1@x.com, p2@x.com, p3@x.com and 2 more"
        );
    }

    #[test]
    fn a_group_is_suggested_and_gives_its_people() {
        let groups = vec![settings::ContactGroup {
            name: "Team (old)".into(),
            members: vec!["ana@x.com".into(), "Bob <bob@x.com>".into()],
        }];
        let lines = group_matches(&groups, "tea");
        assert_eq!(lines, ["Group · Team (old) (2)"]);
        assert_eq!(group_members(&groups, &lines[0]).unwrap().len(), 2);
        // a normal person is no group
        assert_eq!(group_members(&groups, "Ana <ana@x.com>"), None);
        assert!(group_matches(&groups, "zzz").is_empty());
    }
}
