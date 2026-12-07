// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Draws the screen: a status bar, three panes (folders, mails, the mail) and the keys.

use outlook_core::SessionState;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};

use ratatui::crossterm::event::KeyCode;

use crate::app::{App, Focus};
use crate::text;

/// the copper of kopermail
const ACCENT: Color = Color::Rgb(217, 138, 78);
const DIM: Color = Color::Rgb(138, 143, 152);
const SELECTED: Color = Color::Rgb(42, 46, 54);
/// bold text gets its own color: some terminals make bold a bright blue
const STRONG: Color = Color::Rgb(242, 239, 232);

pub fn draw(f: &mut Frame, app: &mut App) {
    let [top, middle, bottom] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let [left, list, reader] = Layout::horizontal([
        Constraint::Length(28),
        Constraint::Percentage(40),
        Constraint::Min(20),
    ])
    .areas(middle);
    app.areas.folders = left;
    app.areas.list = list;
    app.areas.reader = reader;
    app.areas.gateways = Rect::default();
    status(f, app, top);
    let hints = if app.gateways.is_some() {
        gateway_screen(f, app, middle);
        GATEWAY_KEYS
    } else {
        folders(f, app, left);
        messages(f, app, list);
        reading(f, app, reader);
        if app.confirm.is_some() {
            confirm(f, app, middle);
            CONFIRM_KEYS
        } else {
            MAIL_KEYS
        }
    };
    app.areas.hints = keys(f, bottom, hints);
}

/// (key, what it does, the key a click on it presses: none for a hint only)
type Hint = (&'static str, &'static str, Option<KeyCode>);

const MAIL_KEYS: &[Hint] = &[
    ("j/k", "move", None),
    ("enter", "open", Some(KeyCode::Enter)),
    ("tab", "pane", Some(KeyCode::Tab)),
    ("r", "reply", Some(KeyCode::Char('r'))),
    ("R", "all", Some(KeyCode::Char('R'))),
    ("f", "forward", Some(KeyCode::Char('f'))),
    ("c", "new", Some(KeyCode::Char('c'))),
    ("s", "sync", Some(KeyCode::Char('s'))),
    ("w", "gateways", Some(KeyCode::Char('w'))),
    ("m", "mouse", Some(KeyCode::Char('m'))),
    ("1-9", "account", None),
    ("q", "quit", Some(KeyCode::Char('q'))),
];
const CONFIRM_KEYS: &[Hint] = &[
    ("y", "send", Some(KeyCode::Char('y'))),
    ("e", "edit again", Some(KeyCode::Char('e'))),
    ("d", "drop", Some(KeyCode::Char('d'))),
];
const GATEWAY_KEYS: &[Hint] = &[
    ("j/k", "move", None),
    ("e", "edit", Some(KeyCode::Char('e'))),
    ("n", "new", Some(KeyCode::Char('n'))),
    ("p", "password", Some(KeyCode::Char('p'))),
    ("t", "test", Some(KeyCode::Char('t'))),
    ("a", "this account on/off", Some(KeyCode::Char('a'))),
    ("d d", "delete", Some(KeyCode::Char('d'))),
    ("esc", "back", Some(KeyCode::Esc)),
];

/// A box in the middle of `area`, `w` by `h` at most.
fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

fn label(name: &str) -> Span<'static> {
    Span::styled(format!("{name:<13}"), Style::default().fg(DIM))
}

fn value(v: &str) -> Span<'static> {
    let v = if v.trim().is_empty() { "-".to_owned() } else { text::one_line(v) };
    Span::styled(v, Style::default().fg(STRONG))
}

fn confirm(f: &mut Frame, app: &App, area: Rect) {
    let Some(c) = &app.confirm else { return };
    let title = format!("{}: send it?", crate::compose::kind_name(&c.kind));
    let mut lines: Vec<Line> = Vec::new();
    if let Some(w) = &c.written {
        for (name, list) in [("To", &w.to), ("Cc", &w.cc), ("Bcc", &w.bcc)] {
            if !list.is_empty() {
                lines.push(Line::from(vec![label(name), value(&list.join(", "))]));
            }
        }
        lines.push(Line::from(vec![label("Subject"), value(&w.subject)]));
        lines.push(Line::raw(""));
        lines.extend(w.body.lines().take(8).map(|l| Line::raw(text::one_line(l))));
        if matches!(c.kind, mail::ComposeKind::Reply(_) | mail::ComposeKind::ReplyAll(_) | mail::ComposeKind::Forward(_)) {
            lines.push(Line::styled("(the original goes along under it)", Style::default().fg(DIM)));
        }
    }
    if let Some(p) = &c.problem {
        lines.push(Line::raw(""));
        lines.push(Line::styled(text::one_line(p), Style::default().fg(ACCENT)));
    }
    lines.push(Line::raw(""));
    let hint = match (&c.written, c.sending) {
        (_, true) => "sending…",
        (Some(_), false) => "y send   e edit again   d drop",
        (None, false) => "e edit again   d drop",
    };
    lines.push(Line::styled(hint, Style::default().fg(ACCENT)));
    let r = centered(area, 80, lines.len() as u16 + 2);
    f.render_widget(Clear, r);
    let p = Paragraph::new(lines).block(pane(&title, true)).wrap(Wrap { trim: false });
    f.render_widget(p, r);
}

fn gateway_screen(f: &mut Frame, app: &mut App, area: Rect) {
    let current = app.account().map(|a| a.id.clone()).unwrap_or_default();
    let Some(s) = app.gateways.as_mut() else { return };
    let [left, right] =
        Layout::horizontal([Constraint::Length(34), Constraint::Min(20)]).areas(area);
    let items: Vec<ListItem> = s
        .list
        .iter()
        .map(|g| {
            let mark = if g.accounts.contains(&current) { "● " } else { "  " };
            ListItem::new(Line::from(vec![
                Span::styled(mark, Style::default().fg(ACCENT)),
                Span::raw(text::fit(&text::one_line(&g.shown_name()), 28)),
            ]))
        })
        .collect();
    let title = if s.list.is_empty() { "gateways (none, n adds one)" } else { "gateways" };
    let list = List::new(items)
        .block(pane(title, true))
        .highlight_style(Style::default().bg(SELECTED).fg(STRONG).add_modifier(Modifier::BOLD));
    f.render_stateful_widget(list, left, &mut s.state);
    app.areas.gateways = left;

    let mut lines = vec![
        Line::styled(
            "The same list as Settings > Gateway in the app. Close the app before a change,",
            Style::default().fg(DIM),
        ),
        Line::styled("else it can write its own list over it.", Style::default().fg(DIM)),
        Line::raw(""),
    ];
    if let Some(g) = s.selected() {
        let pw = if s.has_password.get(&g.id).copied().unwrap_or(false) {
            "in the keyring"
        } else {
            "missing (p)"
        };
        let default = if s.default.as_deref() == Some(g.id.as_str()) { "yes" } else { "no" };
        let test = match s.tested.get(&g.id) {
            Some(Ok(())) => "ok: address, certificate and password are right".to_owned(),
            Some(Err(e)) => format!("failed: {e}"),
            None => "not tested (t)".to_owned(),
        };
        for (name, v) in [
            ("id", g.id.clone()),
            ("name", g.name.clone()),
            ("address", g.address.clone()),
            ("user", g.user.clone()),
            ("fingerprint", g.fingerprint.clone()),
            ("password", pw.to_owned()),
            ("default", default.to_owned()),
            ("accounts", g.accounts.join(", ")),
            ("test", test),
        ] {
            lines.push(Line::from(vec![label(name), value(&v)]));
        }
        if !g.is_set_up() {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                "Not in use yet: address, fingerprint and user are all needed (e).",
                Style::default().fg(ACCENT),
            ));
        }
        lines.push(Line::raw(""));
        let on = g.accounts.contains(&current);
        lines.push(Line::styled(
            format!(
                "The account on screen ({current}) {} this gateway. a changes that.",
                if on { "goes through" } else { "does not use" }
            ),
            Style::default().fg(DIM),
        ));
    }
    if let Some((_, pw)) = &s.password {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            label("password"),
            Span::styled(format!("{}▏", "•".repeat(pw.chars().count())), Style::default().fg(ACCENT)),
        ]));
    }
    let p = Paragraph::new(lines).block(pane("gateway", false)).wrap(Wrap { trim: false });
    f.render_widget(p, right);
}

fn pane(title: &str, focused: bool) -> Block<'_> {
    let color = if focused { ACCENT } else { DIM };
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(color))
        .title(Span::styled(format!(" {title} "), Style::default().fg(color)))
}

fn status(f: &mut Frame, app: &App, area: Rect) {
    let bar = Style::default().bg(ACCENT).fg(Color::Black);
    let (label, via) = match app.account() {
        Some(a) => (
            format!("{} ({})", a.label, a.kind_name()),
            if app.demo {
                "demo"
            } else if app.via_app {
                "via the app"
            } else if a.gateway.is_some() {
                "gateway"
            } else {
                "local browser"
            },
        ),
        None => ("no account".into(), ""),
    };
    let via = if app.mouse { format!("{via} · mouse") } else { via.to_owned() };
    let dot = match app.session {
        SessionState::Ready { .. } => "●",
        SessionState::Failed(_) | SessionState::NeedsSignIn => "✕",
        _ => "○",
    };
    let line = Line::from(vec![
        Span::styled(" kopermail ", bar.add_modifier(Modifier::BOLD)),
        Span::styled(format!("│ {} │ {via} {dot} │ ", text::one_line(&label)), bar),
        Span::styled(text::one_line(&app.status), bar),
    ]);
    f.render_widget(Paragraph::new(line).style(bar), area);
}

fn folders(f: &mut Frame, app: &mut App, area: Rect) {
    let width = area.width.saturating_sub(4) as usize;
    let items: Vec<ListItem> = app
        .folders
        .iter()
        .map(|(folder, depth)| {
            let count = if folder.unread > 0 {
                folder.unread.to_string()
            } else {
                String::new()
            };
            let indent = "  ".repeat(*depth);
            let room = width.saturating_sub(count.chars().count() + 1);
            let name = text::fit(&format!("{indent}{}", text::one_line(&folder.name)), room);
            ListItem::new(Line::from(vec![
                Span::raw(name),
                Span::raw(" "),
                Span::styled(count, Style::default().fg(ACCENT)),
            ]))
        })
        .collect();
    let hint = if app.folders.is_empty() { "folders (none yet)" } else { "folders" };
    let list = List::new(items)
        .block(pane(hint, app.focus == Focus::Folders))
        .highlight_style(Style::default().bg(SELECTED).fg(STRONG).add_modifier(Modifier::BOLD));
    f.render_stateful_widget(list, area, &mut app.folder_state);
}

fn messages(f: &mut Frame, app: &mut App, area: Rect) {
    let width = area.width.saturating_sub(2) as usize;
    let now = chrono::Local::now();
    let from_w = (width / 3).clamp(8, 22);
    let items: Vec<ListItem> = app
        .messages
        .iter()
        .map(|m| {
            let mark = if !m.is_read {
                "●"
            } else if m.flagged {
                "★"
            } else if m.has_attachments {
                "+"
            } else {
                " "
            };
            let date = text::short_date(m.received, now);
            let subject_w = width.saturating_sub(from_w + date.chars().count() + 4);
            let style = if m.is_read {
                Style::default()
            } else {
                Style::default().fg(STRONG).add_modifier(Modifier::BOLD)
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{mark} "), Style::default().fg(ACCENT)),
                Span::styled(text::fit(&text::one_line(&m.from), from_w), style),
                Span::raw(" "),
                Span::styled(text::fit(&text::one_line(&m.subject), subject_w), style),
                Span::styled(format!(" {date}"), Style::default().fg(DIM)),
            ]))
        })
        .collect();
    let list = List::new(items)
        .block(pane("mail", app.focus == Focus::Messages))
        .highlight_style(Style::default().bg(SELECTED));
    f.render_stateful_widget(list, area, &mut app.msg_state);
}

fn reading(f: &mut Frame, app: &App, area: Rect) {
    let block = pane("read", app.focus == Focus::Reader);
    let Some(r) = &app.reading else {
        let hint = Paragraph::new(Line::styled("enter on a mail opens it here", Style::default().fg(DIM)))
            .block(block);
        f.render_widget(hint, area);
        return;
    };
    let mut lines: Vec<Line> = r
        .header
        .iter()
        .map(|(name, value)| {
            Line::from(vec![
                Span::styled(format!("{name:<8}"), Style::default().fg(DIM)),
                Span::styled(value.clone(), Style::default().fg(STRONG).add_modifier(Modifier::BOLD)),
            ])
        })
        .collect();
    lines.push(Line::raw(""));
    match &r.text {
        Some(t) => lines.extend(t.lines().map(|l| Line::raw(l.to_owned()))),
        None => lines.push(Line::styled("loading…", Style::default().fg(DIM))),
    }
    let body = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false })
        .scroll((app.scroll, 0));
    f.render_widget(body, area);
}

/// The keys at the bottom. Gives where each clickable one landed, for the mouse.
fn keys(f: &mut Frame, area: Rect, hints: &[Hint]) -> Vec<(Rect, KeyCode)> {
    let mut spans = Vec::new();
    let mut spots = Vec::new();
    let mut x = area.x;
    for (key, what, code) in hints {
        let (k, w) = (format!(" {key}"), format!(" {what} "));
        let width = (k.chars().count() + w.chars().count()) as u16;
        let fits = x.saturating_add(width) <= area.x + area.width;
        if let Some(code) = code.filter(|_| fits) {
            spots.push((Rect::new(x, area.y, width, 1), code));
        }
        x = x.saturating_add(width);
        spans.push(Span::styled(k, Style::default().fg(ACCENT)));
        spans.push(Span::styled(w, Style::default().fg(DIM)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
    spots
}
