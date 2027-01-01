// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! State behind the Automatic replies and Rules pages: the input fields and the calls.

use lang::tk;
use lang::tr;
use chrono::{Local, NaiveDateTime, TimeZone as _};
use gpui::{AppContext as _, Context, Entity, Subscription, Task, Window};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use mail::mailbox::{Audience, AutoReplies, AutoReplyStatus, Rule, SentMe};

use crate::compose::{cached_suggestions, last_token, server_suggestions, with_suggestion};

use crate::state::Shell;

const TIME_FORMAT: &str = "%Y-%m-%d %H:%M";

#[derive(Default)]
pub struct Forms {
    pub auto: Option<AutoForm>,
    pub rules: Option<RulesForm>,
}

pub struct AutoForm {
    pub status: AutoReplyStatus,
    pub audience: Audience,
    pub internal: Entity<TextareaState>,
    pub external: Entity<TextareaState>,
    pub start: Entity<InputState>,
    pub end: Entity<InputState>,
    pub loaded: bool,
    pub busy: bool,
    /// the account these replies are of
    pub account: String,
}

pub struct RulesForm {
    pub list: Vec<Rule>,
    pub loaded: bool,
    pub edit: Option<RuleEdit>,
    /// imap or pop: the rules are kept and run in this app, not on a server
    pub local: bool,
    /// the account the list is of
    pub account: String,
}

pub struct RuleEdit {
    pub id: String,
    pub sequence: u32,
    pub enabled: bool,
    pub name: Entity<InputState>,
    pub from: Entity<InputState>,
    pub sender_contains: Entity<InputState>,
    pub subject_contains: Entity<InputState>,
    pub body_contains: Entity<InputState>,
    pub sent_to: Entity<InputState>,
    pub recipient_contains: Entity<InputState>,
    pub me: SentMe,
    pub forward_to: Entity<InputState>,
    pub move_to: Option<String>,
    /// the name field of "New folder..." under Then, shown while `naming_folder`
    pub folder_name: Entity<InputState>,
    pub naming_folder: bool,
    /// a folder made from this form (id, name): the list has it only after the sync
    pub made_folder: Option<(String, String)>,
    pub delete: bool,
    pub mark_read: bool,
    pub flag: bool,
    pub stop: bool,
    /// only local rules: to Focused (true) or Other (false)
    pub focus: Option<bool>,
    pub categories: Entity<InputState>,
    /// only local rules: size in KB, empty is no condition
    pub size_over: Entity<InputState>,
    pub size_under: Entity<InputState>,
    /// only local rules: the "contains" fields are one regex pattern each
    pub regex: bool,
    /// the last checked patterns and their error, for the editor
    pub pattern_check: PatternCheck,
    /// a refused save of the size or regex fields, shown under them as long as
    /// those fields are as they were then
    pub save_error: Option<(Vec<String>, String)>,
    /// addresses for the field that has the focus, like the To of a mail
    pub suggestions: Vec<String>,
    pub suggest_for: Option<RuleAddress>,
    lookup: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// The texts of the "contains" fields with their first bad pattern. Patterns are only
/// build again when a text changes, not on every frame of the editor.
#[derive(Default)]
pub struct PatternCheck(std::cell::RefCell<Option<(Vec<String>, Option<String>)>>);

impl PatternCheck {
    pub fn error(&self, texts: Vec<String>) -> Option<String> {
        let Ok(mut last) = self.0.try_borrow_mut() else {
            return first_bad_pattern(&texts);
        };
        if let Some((t, e)) = last.as_ref()
            && *t == texts
        {
            return e.clone();
        }
        let e = first_bad_pattern(&texts);
        *last = Some((texts, e.clone()));
        e
    }
}

/// The "contains" fields in the order of the editor, for the name in an error.
pub const CONTAINS_FIELDS: [&str; 4] = [
    tk!("Sender contains"),
    tk!("Subject contains"),
    tk!("Body contains"),
    tk!("To or Cc contains"),
];

/// A bad pattern with the field in front: "Sender contains: unclosed group".
pub fn pattern_error(field: &'static str, why: &str) -> String {
    // the reason comes in the language of the screen, so its start too
    let start = lang::tr!("Bad regex pattern: {why}", why = "");
    format!("{}: {}", lang::text(field), why.strip_prefix(start.as_str()).unwrap_or(why))
}

/// The first bad one of the field texts, each as one pattern. Empty ones are skipped.
fn first_bad_pattern(texts: &[String]) -> Option<String> {
    texts
        .iter()
        .zip(CONTAINS_FIELDS)
        .map(|(t, f)| (t.trim(), f))
        .filter(|(t, _)| !t.is_empty())
        .find_map(|(t, f)| {
            mail::local_rules::build_pattern(t)
                .err()
                .map(|why| pattern_error(f, &why))
        })
}

/// The address fields of a rule that get suggestions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleAddress {
    From,
    SentTo,
    ForwardTo,
}

impl RuleEdit {
    /// The size and contains fields and the regex flag, what a save error is about.
    pub fn checked_texts(&self, cx: &gpui::App) -> Vec<String> {
        [
            &self.size_over,
            &self.size_under,
            &self.sender_contains,
            &self.subject_contains,
            &self.body_contains,
            &self.recipient_contains,
        ]
        .into_iter()
        .map(|x| x.read(cx).value().to_string())
        .chain(std::iter::once(self.regex.to_string()))
        .collect()
    }

    /// The save error for under the fields, gone once one of them changed.
    pub fn inline_error(&self, cx: &gpui::App) -> Option<String> {
        let (texts, why) = self.save_error.as_ref()?;
        (*texts == self.checked_texts(cx)).then(|| why.clone())
    }

    pub fn address_field(&self, f: RuleAddress) -> &Entity<InputState> {
        match f {
            RuleAddress::From => &self.from,
            RuleAddress::SentTo => &self.sent_to,
            RuleAddress::ForwardTo => &self.forward_to,
        }
    }
}

fn kb_text(n: Option<u32>) -> String {
    n.map(|n| n.to_string()).unwrap_or_default()
}

/// "2026-12-01 08:00" in local time to unix seconds.
pub fn parse_local(text: &str) -> Option<i64> {
    let t = NaiveDateTime::parse_from_str(text.trim(), TIME_FORMAT).ok()?;
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.timestamp())
}

pub fn format_local(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|t| t.format(TIME_FORMAT).to_string())
        .unwrap_or_default()
}

/// Tomorrow 08:00 in the same form, as example in a time field. A fixed date gets old.
pub fn tomorrow_example() -> String {
    let day = Local::now().date_naive() + chrono::Duration::days(1);
    format!("{} 08:00", day.format("%Y-%m-%d"))
}

/// A new rule from a mail: the sender and the subject without Re:/Fw:. The form has no
/// on/off per condition, so Sent to stays empty (both filled would be an AND).
/// `from` is the From text ("Name <addr>" or a name), `address` the bare address.
pub fn rule_from_mail(from: &str, address: &str, subject: &str, sequence: u32) -> Rule {
    let addr = if address.trim().is_empty() {
        mail::bare_address(from).unwrap_or_default().to_owned()
    } else {
        address.trim().to_owned()
    };
    let subject = crate::list_view::subject_without_prefixes(subject).to_owned();
    let name = match from.split('<').next().map(str::trim) {
        Some(n) if !n.is_empty() => n.to_owned(),
        _ => addr.clone(),
    };
    Rule {
        name,
        enabled: true,
        stop: true,
        sequence,
        from: [addr].into_iter().filter(|a| !a.is_empty()).collect(),
        subject_contains: [subject].into_iter().filter(|s| !s.is_empty()).collect(),
        ..Rule::default()
    }
}

/// A size field of the rule editor: empty is no condition, else whole KB.
pub fn parse_kb(text: &str) -> Result<Option<u32>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<u32>()
        .ok()
        .filter(|n| (1..=settings::MAX_RULE_KB).contains(n))
        .map(Some)
        .ok_or_else(|| {
            tr!(
                "A size is a whole number of KB, 1 to {max}", max = settings::MAX_RULE_KB)
        })
}

/// A "contains" field: words split on , and ; or, for a regex rule, one pattern as
/// typed (a pattern has commas of its own, use | for or).
fn text_field(text: &str, regex: bool) -> Vec<String> {
    if regex {
        let t = text.trim();
        if t.is_empty() {
            Vec::new()
        } else {
            vec![t.to_owned()]
        }
    } else {
        words(text)
    }
}

fn words(text: &str) -> Vec<String> {
    text.split([',', ';'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn line(
    window: &mut Window,
    cx: &mut Context<Shell>,
    placeholder: &'static str,
    value: String,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        s.set_value(value, window, cx);
        s
    })
}

impl Shell {
    /// An other account is open: the automatic replies and rules of the old one go, else
    /// they could be saved in the wrong mailbox. The page that shows them loads again.
    pub(crate) fn reset_mailbox_forms(&mut self, cx: &mut Context<Self>) {
        use crate::settings::Section;
        self.forms.auto = None;
        self.forms.rules = None;
        match self.view {
            crate::state::View::Settings(Section::Rules) => self.open_rules(cx),
            crate::state::View::Settings(Section::AutoReplies) => {
                // the fields need the window, that is only free after this update
                let (this, handle) = (cx.entity(), self.main_window);
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        this.update(cx, |s, cx| s.open_auto_replies(window, cx));
                    });
                });
            }
            _ => {}
        }
    }

    pub fn open_auto_replies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.active_id.clone();
        if self.forms.auto.is_none() {
            let area = |window: &mut Window, cx: &mut Context<Self>, ph: &'static str| {
                cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(4, 12)
                        .placeholder(ph)
                })
            };
            self.forms.auto = Some(AutoForm {
                status: AutoReplyStatus::Disabled,
                audience: Audience::All,
                internal: area(window, cx, tr!("Reply to people in your organisation")),
                external: area(window, cx, tr!("Reply to people outside your organisation")),
                start: line(window, cx, "2026-12-01 08:00", String::new()),
                end: line(window, cx, "2026-12-05 17:00", String::new()),
                loaded: false,
                busy: false,
                account: account.clone(),
            });
        }
        if self.demo || self.forms.auto.as_ref().is_some_and(|f| f.loaded) {
            return;
        }
        self.server(
            tr!("Loading automatic replies"),
            |h| async move { mail::mailbox::auto_replies(&h).await },
            move |shell, a: AutoReplies, cx| shell.fill_auto_form(&account, a, cx),
            cx,
        );
    }

    fn fill_auto_form(&mut self, account: &str, a: AutoReplies, cx: &mut Context<Self>) {
        // a late answer of the account that was open before is not for this form, and a
        // second answer may not write over what is typed by now
        let Some(f) = self.forms.auto.as_mut().filter(|f| f.account == account && !f.loaded) else {
            return;
        };
        f.status = a.status;
        f.audience = a.audience;
        f.loaded = true;
        let (internal, external) = (f.internal.clone(), f.external.clone());
        let (start, end) = (f.start.clone(), f.end.clone());
        // outlook stores html, edit it as plain text
        let as_text = |h: &str| mail::format::html_to_text(h).trim_end().to_owned();
        let (i, e) = (as_text(&a.internal), as_text(&a.external));
        let (s, en) = (
            a.start.map(format_local).unwrap_or_default(),
            a.end.map(format_local).unwrap_or_default(),
        );
        // set_value needs the window, done after this update so nothing is borrowed twice
        let handle = self.main_window;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                internal.update(cx, |st, cx| st.set_value(i, window, cx));
                external.update(cx, |st, cx| st.set_value(e, window, cx));
                start.update(cx, |st, cx| st.set_value(s, window, cx));
                end.update(cx, |st, cx| st.set_value(en, window, cx));
            });
        });
    }

    pub fn save_auto_replies(&mut self, cx: &mut Context<Self>) {
        let demo = self.demo;
        if self.no_account() {
            self.notice = Some(tr!("Automatic replies: add an account first, in Settings > Accounts").into());
            return;
        }
        if !demo && self.forms.auto.as_ref().is_some_and(|f| !f.loaded) {
            self.notice = Some(tr!("The automatic replies are not loaded yet, open this page again").into());
            return;
        }
        let Some(f) = self
            .forms
            .auto
            .as_mut()
            .filter(|f| f.account == self.active_id && !f.busy && (f.loaded || demo))
        else {
            return;
        };
        let read_area = |e: &Entity<TextareaState>| e.read(cx).value().to_string();
        let read = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let start_text = read(&f.start);
        let end_text = read(&f.end);
        let a = AutoReplies {
            status: f.status,
            audience: f.audience,
            internal: mail::format::text_to_html(&read_area(&f.internal)),
            external: mail::format::text_to_html(&read_area(&f.external)),
            start: parse_local(&start_text),
            end: parse_local(&end_text),
        };
        if a.status == AutoReplyStatus::Scheduled && (a.start.is_none() || a.end.is_none()) {
            self.notice = Some(tr!("Start and end are like 2026-12-01 08:00").into());
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Demo mode: not saved on a server").into());
            return;
        }
        if self.handle.is_none() {
            self.notice = Some(tr!("Automatic replies are not saved, sign in first").into());
            return;
        }
        f.busy = true;
        let account = f.account.clone();
        let account2 = account.clone();
        self.server_or(
            tr!("Saving automatic replies"),
            move |h| async move { mail::mailbox::set_auto_replies(&h, &a).await },
            move |shell, _, _| {
                shell.auto_form_saved(&account);
                shell.notice = Some(tr!("Automatic replies saved").into());
            },
            move |shell, _| shell.auto_form_saved(&account2),
            cx,
        );
    }

    /// The save is over, good or not: the button works again.
    fn auto_form_saved(&mut self, account: &str) {
        if let Some(f) = self.forms.auto.as_mut().filter(|f| f.account == account) {
            f.busy = false;
        }
    }

    pub fn open_rules(&mut self, cx: &mut Context<Self>) {
        let local = self.is_local_account(&self.active_id);
        let account = self.active_id.clone();
        // an other account was opened since: its own list
        if self
            .forms
            .rules
            .as_ref()
            .is_some_and(|f| f.account != account)
        {
            self.forms.rules = None;
        }
        let form = self.forms.rules.get_or_insert(RulesForm {
            list: Vec::new(),
            loaded: false,
            edit: None,
            local,
            account,
        });
        if local {
            self.reload_rules(cx);
            return;
        }
        if form.loaded || self.demo {
            return;
        }
        self.reload_rules(cx);
    }

    pub fn reload_rules(&mut self, cx: &mut Context<Self>) {
        if self.forms.rules.as_ref().is_some_and(|f| f.local) {
            let list: Vec<Rule> = self
                .settings
                .local_mail
                .rules_of(&self.active_id)
                .iter()
                .enumerate()
                .map(|(i, r)| crate::local_rules::to_rule(r, i))
                .collect();
            if let Some(f) = self.forms.rules.as_mut() {
                f.list = list;
                f.loaded = true;
            }
            return;
        }
        let account = self.active_id.clone();
        self.server(
            tr!("Loading rules"),
            |h| async move { mail::mailbox::rules(&h).await },
            move |shell, list: Vec<Rule>, _| {
                // not of the account that was open before
                if let Some(f) = shell.forms.rules.as_mut().filter(|f| f.account == account) {
                    f.list = list;
                    f.loaded = true;
                }
            },
            cx,
        );
    }

    /// Open the rule editor, empty for a new rule.
    pub fn edit_rule(&mut self, rule: Option<Rule>, window: &mut Window, cx: &mut Context<Self>) {
        let r = rule.unwrap_or_else(|| Rule {
            enabled: true,
            stop: true,
            sequence: self
                .forms
                .rules
                .as_ref()
                .map_or(1, |f| f.list.len() as u32 + 1),
            ..Rule::default()
        });
        let edit = RuleEdit {
            id: r.id.clone(),
            sequence: r.sequence,
            enabled: r.enabled,
            name: line(window, cx, tr!("e.g. Newsletters"), r.name.clone()),
            from: line(window, cx, tr!("e.g. newsletter@shop.com"), r.from.join(", ")),
            sender_contains: line(window, cx, tr!("e.g. shop.com"), r.sender_contains.join(", ")),
            subject_contains: line(
                window,
                cx,
                tr!("e.g. invoice, receipt"),
                r.subject_contains.join(", "),
            ),
            body_contains: line(window, cx, tr!("e.g. unsubscribe"), r.body_contains.join(", ")),
            sent_to: line(window, cx, tr!("e.g. team@example.com"), r.sent_to.join(", ")),
            recipient_contains: line(
                window,
                cx,
                tr!("e.g. example.com"),
                r.recipient_contains.join(", "),
            ),
            me: r.me,
            forward_to: line(
                window,
                cx,
                tr!("e.g. colleague@example.com"),
                r.forward_to.join(", "),
            ),
            move_to: r.move_to.clone(),
            folder_name: line(window, cx, tr!("Name of the new folder"), String::new()),
            naming_folder: false,
            made_folder: None,
            delete: r.delete,
            mark_read: r.mark_read,
            flag: r.flag,
            stop: r.stop,
            focus: r.focus,
            categories: line(window, cx, tr!("e.g. Shops, Bills"), r.categories.join(", ")),
            size_over: line(window, cx, tr!("KB, e.g. 5000"), kb_text(r.size_over_kb)),
            size_under: line(window, cx, tr!("KB, e.g. 20"), kb_text(r.size_under_kb)),
            regex: r.regex,
            pattern_check: PatternCheck::default(),
            save_error: None,
            suggestions: Vec::new(),
            suggest_for: None,
            lookup: None,
            _subs: Vec::new(),
        };
        let subs = [
            RuleAddress::From,
            RuleAddress::SentTo,
            RuleAddress::ForwardTo,
        ]
        .into_iter()
        .map(|f| {
            cx.subscribe_in(
                edit.address_field(f),
                window,
                move |this, st, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = st.read(cx).value().to_string();
                        this.rule_suggest(f, &text, window, cx);
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        this.rule_suggest_clear();
                        cx.notify();
                    }
                    _ => {}
                },
            )
        })
        .collect();
        let edit = RuleEdit {
            _subs: subs,
            ..edit
        };
        if let Some(f) = self.forms.rules.as_mut() {
            f.edit = Some(edit);
        }
    }

    pub fn save_rule(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.forms.rules.as_ref().and_then(|f| f.edit.as_ref()) else {
            return;
        };
        let read = |x: &Entity<InputState>| x.read(cx).value().to_string();
        let local = self.forms.rules.as_ref().is_some_and(|f| f.local);
        let sizes = if local {
            parse_kb(&read(&e.size_over))
                .and_then(|o| parse_kb(&read(&e.size_under)).map(|u| (o, u)))
        } else {
            Ok((None, None))
        };
        let (size_over_kb, size_under_kb) = match sizes {
            Ok(s) => s,
            Err(why) => {
                self.rule_save_error(why, cx);
                return;
            }
        };
        let regex = local && e.regex;
        let rule = Rule {
            id: e.id.clone(),
            name: read(&e.name),
            enabled: e.enabled,
            sequence: e.sequence,
            from: words(&read(&e.from)),
            sender_contains: text_field(&read(&e.sender_contains), regex),
            subject_contains: text_field(&read(&e.subject_contains), regex),
            body_contains: text_field(&read(&e.body_contains), regex),
            sent_to: words(&read(&e.sent_to)),
            recipient_contains: text_field(&read(&e.recipient_contains), regex),
            me: e.me,
            forward_to: words(&read(&e.forward_to)),
            move_to: e.move_to.clone(),
            delete: e.delete,
            mark_read: e.mark_read,
            flag: e.flag,
            categories: words(&read(&e.categories)),
            stop: e.stop,
            complex: false,
            focus: e.focus,
            size_over_kb,
            size_under_kb,
            regex,
        };
        if local {
            // size and regex problems show under those fields, the rest as a notice
            if let Err(why) = crate::local_rules::check_local_fields(&rule) {
                self.rule_save_error(why, cx);
                return;
            }
            self.save_local_rule(rule, cx);
            return;
        }
        // check here so a bad rule gives a message before any call
        if let Err(err) = mail::mailbox::check_rule(&rule) {
            self.notice = Some(format!("{err:#}"));
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Demo mode: not saved on a server").into());
            return;
        }
        let account = self.active_id.clone();
        self.server(
            tr!("Saving the rule"),
            move |h| async move { mail::mailbox::save_rule(&h, &rule).await },
            move |shell, _, cx| {
                if let Some(f) = shell.forms.rules.as_mut().filter(|f| f.account == account) {
                    f.edit = None;
                }
                shell.notice = Some(tr!("Rule saved").into());
                shell.reload_rules(cx);
            },
            cx,
        );
    }

    /// A refused save, kept on the editor for under the size and regex fields.
    fn rule_save_error(&mut self, why: String, cx: &mut Context<Self>) {
        if let Some(e) = self.forms.rules.as_mut().and_then(|f| f.edit.as_mut()) {
            e.save_error = Some((e.checked_texts(cx), why));
        }
        cx.notify();
    }

    pub fn toggle_rule(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.forms.rules.as_ref().is_some_and(|f| f.local) {
            self.change_local_rules(
                move |list| {
                    if let Some(r) = list.iter_mut().find(|r| r.id == id) {
                        r.enabled = enabled;
                    }
                },
                cx,
            );
            return;
        }
        if let Some(r) = self
            .forms
            .rules
            .as_mut()
            .and_then(|f| f.list.iter_mut().find(|r| r.id == id))
        {
            r.enabled = enabled;
        }
        self.server(
            tr!("Changing the rule"),
            move |h| async move { mail::mailbox::enable_rule(&h, &id, enabled).await },
            |_, _, _| {},
            cx,
        );
    }

    pub fn delete_rule(&mut self, id: String, cx: &mut Context<Self>) {
        self.ask(
            tr!("Delete this rule?"),
            tr!("New mail is not sorted by it anymore."),
            tr!("Delete"),
            true,
            move |s, cx| s.delete_rule_now(id, cx),
            cx,
        );
    }

    fn delete_rule_now(&mut self, id: String, cx: &mut Context<Self>) {
        if self.forms.rules.as_ref().is_some_and(|f| f.local) {
            self.change_local_rules(move |list| list.retain(|r| r.id != id), cx);
            return;
        }
        self.server(
            tr!("Deleting the rule"),
            move |h| async move { mail::mailbox::delete_rule(&h, &id).await },
            |shell, _, cx| shell.reload_rules(cx),
            cx,
        );
    }

    /// "Create rule..." on the open or picked mail: the Rules page with a new rule
    /// filled in from it. Rules go trough the open account, the one of this mail.
    pub fn create_rule_from_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            self.notice = Some(tr!("Open a mail first").into());
            return;
        };
        self.create_rule_from_mail(&m, window, cx);
    }

    /// The Rules page with a new rule from this mail (also from a mail window).
    pub(crate) fn create_rule_from_mail(
        &mut self,
        m: &outlook_core::MessageSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self
            .forms
            .rules
            .as_ref()
            .map_or(1, |f| f.list.len() as u32 + 1);
        let rule = rule_from_mail(&m.from, &m.from_address, &m.subject, next);
        self.open_section(crate::settings::Section::Rules, window, cx);
        self.edit_rule(Some(rule), window, cx);
        cx.notify();
    }

    fn rule_edit_mut(&mut self) -> Option<&mut RuleEdit> {
        self.forms.rules.as_mut().and_then(|f| f.edit.as_mut())
    }

    /// Same suggestions as the To of a mail: own cache at once, server after a pause.
    fn rule_suggest(
        &mut self,
        field: RuleAddress,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found =
            crate::compose::suggest_token(text).map(|t| (cached_suggestions(&self.store, &t), t));
        let server = (self.handle.clone(), self.demo, self.rt.clone());
        let Some(e) = self.rule_edit_mut() else {
            return;
        };
        e.suggest_for = Some(field);
        e.lookup = None;
        let Some((cached, token)) = found else {
            e.suggestions.clear();
            return;
        };
        e.suggestions = cached;
        let (Some(h), false, rt) = server else {
            return;
        };
        e.lookup = Some(cx.spawn_in(window, async move |this, cx| {
            let timer = cx.background_executor().clone();
            let Some(found) = server_suggestions(timer, rt, h, token.clone()).await else {
                return;
            };
            let _ = this.update_in(cx, |s, _, cx| {
                let Some(e) = s.rule_edit_mut() else {
                    return;
                };
                // typed on in the mean time or an other field, these are old
                let now = e.address_field(field).read(cx).value().to_string();
                if e.suggest_for != Some(field) || last_token(&now) != token {
                    return;
                }
                crate::compose::merge_found(&mut e.suggestions, found);
                cx.notify();
            });
        }));
    }

    pub fn rule_suggest_clear(&mut self) {
        if let Some(e) = self.rule_edit_mut() {
            e.lookup = None;
            e.suggestions.clear();
        }
    }

    /// The picked address in place of the last typed part.
    pub fn rule_pick(&mut self, pick: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self
            .forms
            .rules
            .as_ref()
            .and_then(|f| f.edit.as_ref())
            .and_then(|e| e.suggest_for.map(|f| e.address_field(f).clone()))
        else {
            return;
        };
        let next = with_suggestion(state.read(cx).value().as_ref(), pick);
        state.update(cx, |s, cx| {
            s.set_value(next, window, cx);
            s.focus(window, cx);
        });
        self.rule_suggest_clear();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pattern_check_follows_the_text() {
        let c = PatternCheck::default();
        let t = |s: &str| vec![s.to_owned(), String::new()];
        assert_eq!(c.error(t("shop")), None);
        let e = c.error(t("(shop"));
        assert!(
            e.as_deref().is_some_and(|e| e.starts_with("Sender contains: ")),
            "{e:?}"
        );
        // same text again: the kept answer
        assert_eq!(c.error(t("(shop")), e);
        assert!(c.error(t(".*")).is_some_and(|e| e.contains("every mail")));
        assert_eq!(c.error(t("  ")), None);
    }

    #[test]
    fn local_times_round_trip() {
        let ts = parse_local("2026-12-01 08:00").unwrap();
        assert_eq!(format_local(ts), "2026-12-01 08:00");
        assert!(parse_local("tomorrow").is_none());
        assert_eq!(words("a, b;; c"), ["a", "b", "c"]);
    }

    #[test]
    fn size_fields_and_pattern_fields() {
        assert_eq!(parse_kb(" "), Ok(None));
        assert_eq!(parse_kb(" 250 "), Ok(Some(250)));
        assert!(parse_kb("0").is_err());
        assert!(parse_kb("-5").is_err());
        assert!(parse_kb("1.5").is_err());
        assert!(parse_kb("lots").is_err());
        assert!(parse_kb(&(settings::MAX_RULE_KB + 1).to_string()).is_err());
        // a pattern keeps its commas, words are split
        assert_eq!(text_field(" a{1,3}|b ", true), ["a{1,3}|b"]);
        assert!(text_field("  ", true).is_empty());
        assert_eq!(text_field("a{1,3}", false), ["a{1", "3}"]);
    }

    #[test]
    fn a_rule_from_a_mail() {
        let r = rule_from_mail("Shop News", "news@shop.com", "RE: Fw: aw: Your order", 3);
        assert_eq!(r.from, ["news@shop.com"]);
        assert_eq!(r.subject_contains, ["Your order"]);
        assert!(r.sent_to.is_empty() && r.id.is_empty());
        assert_eq!((r.name.as_str(), r.sequence), ("Shop News", 3));
        // no address field: taken from the From text
        let r = rule_from_mail("Ann <ann@example.com>", "", "Re:", 1);
        assert_eq!(r.from, ["ann@example.com"]);
        assert_eq!(r.name, "Ann");
        assert!(r.subject_contains.is_empty());
    }
}
