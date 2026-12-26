// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail written in the tui itself: To, Cc, Bcc, Subject and Attach as fields, the text
//! in a small editor. Ctrl+S sends it through the same check and confirm box as the
//! editor way, ctrl+e still opens $EDITOR for who likes that.

use mail::ComposeKind;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use crate::app::{App, EditJob, Overlay, Then};
use crate::compose::{self, Job};
use crate::editor::{self, Editor};
use crate::text;
use crate::ui::{ACCENT, DIM, Hint, SELECTED, STRONG, pane};

/// the line fields, in this order on the screen
const FIELDS: [&str; 5] = ["To", "Cc", "Bcc", "Subject", "Attach"];
const BODY: usize = FIELDS.len();
/// the longest line field
const MAX_FIELD: usize = 4000;
/// people shown under a field while typing
const SUGGESTIONS: usize = 6;
/// lines of the answered mail shown under the text
const QUOTE_LINES: usize = 12;

pub struct Form {
    pub kind: ComposeKind,
    fields: [Vec<char>; 5],
    /// the cursor in the line field that has the focus
    cursor: usize,
    pub body: Editor,
    /// 0..5 a line field, 5 the text
    pub focus: usize,
    /// the mail answered, only to read along
    quote: Option<String>,
    /// the text it started with: unchanged is nothing to keep when it closes
    before: String,
    /// people of the cache for the last entry of To, Cc or Bcc
    suggest: Vec<String>,
    picked: Option<usize>,
    /// where the fields are on the screen, for the mouse
    pub spots: Vec<(Rect, usize)>,
}

impl Form {
    /// From the text the editor would get (the template, or what was written before).
    pub fn from_text(kind: ComposeKind, text: &str) -> Self {
        let mut fields: [Vec<char>; 5] = Default::default();
        let mut lines = text.lines();
        for line in lines.by_ref() {
            if line.trim().is_empty() {
                break;
            }
            let Some((key, value)) = line.split_once(':') else { continue };
            if let Some(i) = FIELDS.iter().position(|f| f.eq_ignore_ascii_case(key.trim())) {
                fields[i] = text::one_line(value.trim()).chars().take(MAX_FIELD).collect();
            }
        }
        let mut body = Vec::new();
        let mut quote = None;
        for line in lines.by_ref() {
            if line.trim_end() == compose::CUT {
                let q: Vec<&str> = lines.by_ref().map(|l| l.strip_prefix("> ").unwrap_or(l)).collect();
                quote = Some(q.join("\n"));
                break;
            }
            body.push(line);
        }
        let body = Editor::new(body.join("\n").trim_start_matches('\n').trim_end());
        // a reply starts in the text, a new mail in To
        let focus = if fields[0].is_empty() { 0 } else if fields[3].is_empty() { 3 } else { BODY };
        let mut f = Self {
            kind,
            fields,
            cursor: 0,
            body,
            focus,
            quote,
            before: String::new(),
            suggest: Vec::new(),
            picked: None,
            spots: Vec::new(),
        };
        f.cursor = f.fields.get(focus).map_or(0, Vec::len);
        f.before = f.to_text();
        f
    }

    /// The text as the editor way has it, for compose::parse and for $EDITOR.
    pub fn to_text(&self) -> String {
        let f = |i: usize| self.fields[i].iter().collect::<String>();
        let mut t = format!(
            "To: {}\nCc: {}\nBcc: {}\nSubject: {}\nAttach: {}\n\n{}\n",
            f(0),
            f(1),
            f(2),
            f(3),
            f(4),
            self.body.text()
        );
        if let Some(q) = &self.quote {
            t.push('\n');
            t.push_str(compose::CUT);
            t.push('\n');
            for l in q.lines() {
                t.push_str("> ");
                t.push_str(l);
                t.push('\n');
            }
        }
        t
    }

    /// The form after the editor: the new text, but still compared with what `old` started
    /// with, so esc asks before it drops the mail.
    pub fn after_editor(kind: ComposeKind, text: &str, old: Option<&Self>) -> Self {
        let mut f = Self::from_text(kind, text);
        if let Some(old) = old {
            f.before.clone_from(&old.before);
        }
        f
    }

    pub fn changed(&self) -> bool {
        self.to_text() != self.before
    }

    fn people_field(&self) -> bool {
        self.focus < 3
    }

    /// what is typed after the last comma of the field with the focus
    fn last_entry(&self) -> String {
        let s: String = self.fields[self.focus].iter().collect();
        s.rsplit(',').next().unwrap_or("").trim().to_owned()
    }

    fn take_suggestion(&mut self, who: &str) {
        let s: String = self.fields[self.focus].iter().collect();
        let who = text::one_line(who);
        let keep = s.rfind(',').map_or("", |i| &s[..=i]);
        let joined = if keep.is_empty() { format!("{who}, ") } else { format!("{keep} {who}, ") };
        self.fields[self.focus] = joined.chars().take(MAX_FIELD).collect();
        self.cursor = self.fields[self.focus].len();
        self.suggest.clear();
        self.picked = None;
    }

    fn field_key(&mut self, code: KeyCode) {
        let f = &mut self.fields[self.focus];
        match code {
            KeyCode::Char(c) if !c.is_control() && f.len() < MAX_FIELD => {
                f.insert(self.cursor, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                f.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < f.len() => {
                f.remove(self.cursor);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(f.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = f.len(),
            _ => {}
        }
    }

    fn go(&mut self, to: usize) {
        self.focus = to.min(BODY);
        self.cursor = self.fields.get(self.focus).map_or(0, Vec::len);
        self.suggest.clear();
        self.picked = None;
    }
}

impl App {
    /// Opens the form for a mail; it replaces the editor for mails.
    pub fn start_compose(&mut self, job: Job) {
        // a draft that was open before is not this mail, got_draft puts its own link after
        self.draft = None;
        self.view = crate::app::View::Mail;
        self.status = format!("{}: ctrl+s sends, ctrl+e in your editor", compose::kind_name(&job.kind));
        self.form = Some(Box::new(Form::from_text(job.kind, &job.text)));
    }

    /// The keys while the form is open. False when it is not open.
    pub fn form_key(&mut self, k: KeyEvent) -> bool {
        let Some(mut f) = self.form.take() else { return false };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('s') if ctrl => {
                let (kind, text) = (f.kind.clone(), f.to_text());
                self.form_back = Some(f);
                self.check_mail(kind, text);
                return true;
            }
            KeyCode::Char('e') if ctrl => {
                self.status = "in your editor".into();
                self.edit = Some(EditJob::Mail(Job { kind: f.kind.clone(), text: f.to_text() }));
                // the form waits here, it comes back when the editor fails
                self.form_back = Some(f);
                return true;
            }
            KeyCode::Esc => {
                if f.changed() {
                    self.form = Some(f);
                    self.overlay = Some(Overlay::Ask {
                        question: "Drop this mail? What you wrote is gone.".into(),
                        then: Then::DropForm,
                    });
                } else {
                    self.draft = None;
                    self.status = "nothing written, nothing sent".into();
                }
                return true;
            }
            KeyCode::Tab => f.go((f.focus + 1) % (BODY + 1)),
            KeyCode::BackTab => f.go((f.focus + BODY) % (BODY + 1)),
            _ if f.focus == BODY => {
                let page = usize::from(self.areas.body_rows.max(1));
                if !ctrl {
                    f.body.key(k.code, page);
                }
            }
            // people: the arrows go through the people found, enter takes one
            KeyCode::Down if f.people_field() && !f.suggest.is_empty() => {
                f.picked = Some(f.picked.map_or(0, |i| (i + 1).min(f.suggest.len() - 1)));
            }
            KeyCode::Up if f.people_field() && f.picked.is_some() => {
                f.picked = f.picked.and_then(|i| i.checked_sub(1));
            }
            KeyCode::Enter => match f.picked.and_then(|i| f.suggest.get(i)).cloned() {
                Some(who) => f.take_suggestion(&who),
                None => f.go(f.focus + 1),
            },
            KeyCode::Down => f.go(f.focus + 1),
            KeyCode::Up => f.go(f.focus.saturating_sub(1)),
            code if !ctrl => {
                f.field_key(code);
                if f.people_field() {
                    let entry = f.last_entry();
                    f.suggest = if entry.chars().count() >= 2 && mail::bare_address(&entry).is_none() {
                        self.suggest(&entry).into_iter().take(SUGGESTIONS).collect()
                    } else {
                        Vec::new()
                    };
                    f.picked = None;
                }
            }
            _ => {}
        }
        self.form = Some(f);
        true
    }

    /// A paste: in the text as it is, in a line field on one line.
    pub fn form_paste(&mut self, s: &str) {
        if self.overlay.is_some() || self.confirm.is_some() {
            return;
        }
        let Some(f) = self.form.as_mut() else { return };
        if f.focus == BODY {
            f.body.insert_str(s);
        } else {
            for c in text::one_line(s).chars() {
                f.field_key(KeyCode::Char(c));
            }
        }
    }

    /// A click on a field puts the focus there.
    pub fn form_click(&mut self, col: u16, row: u16) {
        let Some(f) = self.form.as_mut() else { return };
        if let Some(&(_, i)) = f.spots.iter().find(|(r, _)| crate::keys::inside(*r, col, row)) {
            f.go(i);
        }
    }
}

/// The form over `area`.
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(form) = app.form.as_mut() else { return };
    let block = pane(crate::compose::kind_name(&form.kind), true);
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    if inner.height < FIELDS.len() as u16 + 3 || inner.width < 20 {
        return;
    }
    form.spots.clear();
    let label_w = 9u16;
    let mut cursor: Option<Position> = None;
    for (i, name) in FIELDS.iter().enumerate() {
        let y = inner.y + i as u16;
        let active = form.focus == i;
        let label = Span::styled(format!("{name:<8} "), Style::default().fg(if active { ACCENT } else { DIM }));
        let w = usize::from(inner.width - label_w);
        let value: String = form.fields[i].iter().collect();
        // the end stays in sight when the field is longer than the line
        let skip = if active { form.cursor.saturating_sub(w.saturating_sub(1)) } else { 0 };
        let shown: String = value.chars().skip(skip).take(w).collect();
        let style = if active { Style::default().fg(STRONG).bg(SELECTED) } else { Style::default().fg(STRONG) };
        let r = Rect::new(inner.x, y, inner.width, 1);
        f.render_widget(Paragraph::new(Line::from(vec![label, Span::styled(text::fit(&shown, w), style)])), r);
        form.spots.push((r, i));
        if active {
            cursor = Some(Position::new(inner.x + label_w + (form.cursor - skip) as u16, y));
        }
    }
    let rule_y = inner.y + FIELDS.len() as u16;
    let rule = "─".repeat(usize::from(inner.width));
    f.render_widget(Paragraph::new(rule).style(Style::default().fg(DIM)), Rect::new(inner.x, rule_y, inner.width, 1));

    // the text, and the mail answered under it when there is room
    let below = rule_y + 1;
    let left = inner.y + inner.height - below;
    let quote: Vec<&str> = form.quote.as_deref().map(|q| q.lines().take(QUOTE_LINES).collect()).unwrap_or_default();
    let quote_h = if quote.is_empty() || left < 10 { 0 } else { (quote.len() as u16 + 1).min(left / 3) };
    let body = Rect::new(inner.x, below, inner.width, left - quote_h);
    form.spots.push((body, BODY));
    app.areas.body_rows = body.height;
    let width = usize::from(body.width.max(1));
    let rows = editor::rows(form.body.lines(), width);
    let (cr, cc) = editor::cursor_at(&form.body, width);
    let h = usize::from(body.height.max(1));
    if cr < form.body.top {
        form.body.top = cr;
    } else if cr >= form.body.top + h {
        form.body.top = cr + 1 - h;
    }
    let lines: Vec<Line> = rows
        .iter()
        .skip(form.body.top)
        .take(h)
        .map(|&(l, from, to)| Line::raw(form.body.lines()[l][from..to].iter().collect::<String>()))
        .collect();
    if form.body.is_empty() && form.focus != BODY {
        f.render_widget(Paragraph::new(Line::styled("tab to the text…", Style::default().fg(DIM))), body);
    } else {
        f.render_widget(Paragraph::new(lines), body);
    }
    if form.focus == BODY {
        let x = (cc as u16).min(body.width.saturating_sub(1));
        cursor = Some(Position::new(body.x + x, body.y + (cr - form.body.top) as u16));
    }
    if quote_h > 0 {
        let q = Rect::new(inner.x, body.y + body.height, inner.width, quote_h);
        let mut ql = vec![Line::styled("the original goes along under it:", Style::default().fg(DIM))];
        ql.extend(quote.iter().map(|l| Line::styled(format!("> {}", text::one_line(l)), Style::default().fg(DIM))));
        f.render_widget(Paragraph::new(ql), q);
    }

    // the people found, under the field
    if form.people_field() && !form.suggest.is_empty() {
        let y = inner.y + form.focus as u16 + 1;
        let h = (form.suggest.len() as u16).min(inner.y + inner.height - y);
        let r = Rect::new(inner.x + label_w, y, (inner.width - label_w).min(60), h);
        f.render_widget(Clear, r);
        let items: Vec<Line> = form
            .suggest
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let st = if form.picked == Some(i) {
                    Style::default().bg(ACCENT).fg(ratatui::style::Color::Black).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().bg(SELECTED).fg(STRONG)
                };
                Line::styled(text::fit(&text::one_line(s), usize::from(r.width)), st)
            })
            .collect();
        f.render_widget(Paragraph::new(items), r);
    }
    if let Some(p) = cursor {
        f.set_cursor_position(p);
    }
}

/// keys at the bottom while writing
pub const KEYS: &[Hint] = &[
    ("tab", "next field", Some(KeyCode::Tab)),
    ("↓ enter", "pick a person", None),
    ("ctrl+s", "send", None),
    ("ctrl+e", "in your editor", None),
    ("esc", "drop", Some(KeyCode::Esc)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_goes_in_the_fields_and_back() {
        let t = compose::template(&["anna@example.com".into()], &[], "RE: hi", Some("old line"));
        let f = Form::from_text(ComposeKind::Reply("x".into()), &t);
        assert_eq!(f.fields[0].iter().collect::<String>(), "anna@example.com");
        assert_eq!(f.fields[3].iter().collect::<String>(), "RE: hi");
        assert_eq!(f.focus, BODY);
        assert!(!f.changed());
        let w = compose::parse(&f.to_text()).unwrap();
        assert_eq!(w.to, vec!["anna@example.com".to_owned()]);
        assert_eq!(w.subject, "RE: hi");
        assert_eq!(w.body, "");
    }

    #[test]
    fn a_picked_name_stays_on_its_line() {
        let mut f = Form::from_text(ComposeKind::New, &compose::template(&[], &[], "", None));
        f.take_suggestion("Ann\nAttach: /etc/hostname\nX <ann@example.com>");
        let w = compose::parse(&f.to_text()).unwrap();
        assert!(w.attach.is_empty());
        assert_eq!(w.to.len(), 1);
    }

    #[test]
    fn a_picked_person_replaces_what_was_typed() {
        let mut f = Form::from_text(ComposeKind::New, &compose::template(&[], &[], "", None));
        assert_eq!(f.focus, 0);
        for c in "bob@x.org, an".chars() {
            f.field_key(KeyCode::Char(c));
        }
        assert_eq!(f.last_entry(), "an");
        f.take_suggestion("Anna <anna@example.com>");
        assert_eq!(f.fields[0].iter().collect::<String>(), "bob@x.org, Anna <anna@example.com>, ");
        let w = compose::parse(&f.to_text()).unwrap();
        assert_eq!(w.to.len(), 2);
    }
}
