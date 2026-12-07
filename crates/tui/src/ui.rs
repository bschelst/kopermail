// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Draws the screen: a status bar, three panes (folders, mails, the mail) and the keys.

use outlook_core::SessionState;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Wrap};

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
    status(f, app, top);
    folders(f, app, left);
    messages(f, app, list);
    reading(f, app, reader);
    keys(f, bottom);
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
            } else if a.gateway.is_some() {
                "gateway"
            } else {
                "local browser"
            },
        ),
        None => ("no account".into(), ""),
    };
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

fn keys(f: &mut Frame, area: Rect) {
    let hints = [
        ("j/k", "move"),
        ("enter", "open"),
        ("tab", "next pane"),
        ("esc", "back"),
        ("s", "sync"),
        ("1-9", "account"),
        ("q", "quit"),
    ];
    let mut spans = Vec::new();
    for (key, what) in hints {
        spans.push(Span::styled(format!(" {key}"), Style::default().fg(ACCENT)));
        spans.push(Span::styled(format!(" {what} "), Style::default().fg(DIM)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}
