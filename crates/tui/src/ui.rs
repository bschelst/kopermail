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

use crate::doc::{self, Piece, Row};
use crate::app::{App, Focus, View};
use crate::text;

/// the copper of kopermail
pub(crate) const ACCENT: Color = Color::Rgb(217, 138, 78);
pub(crate) const DIM: Color = Color::Rgb(138, 143, 152);
pub(crate) const SELECTED: Color = Color::Rgb(42, 46, 54);
/// bold text gets its own color: some terminals make bold a bright blue
pub(crate) const STRONG: Color = Color::Rgb(242, 239, 232);
/// below this width only the pane with the focus is shown, else the list got no room
const NARROW: u16 = 70;
/// from this width the folders get their full width
const WIDE: u16 = 110;

pub fn draw(f: &mut Frame, app: &mut App) {
    let [top, middle, bottom] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let [left, list, reader] = panes(middle, app.focus, app.folders_small);
    app.areas.folders = left;
    app.areas.list = list;
    app.areas.reader = reader;
    app.areas.gateways = Rect::default();
    app.areas.links.clear();
    app.areas.events.clear();
    app.areas.box_keys.clear();
    status(f, app, top);
    // the mail keys without the ones the open account does not have
    let mail_keys: Vec<Hint> = MAIL_KEYS.iter().copied().filter(|h| key_feature(h.0).is_none_or(|x| app.can(x))).collect();
    let hints: &[Hint] = if app.gateways.is_some() {
        gateway_screen(f, app, middle);
        GATEWAY_KEYS
    } else if app.view != View::Mail {
        app.areas.folders = Rect::default();
        app.areas.list = Rect::default();
        app.areas.reader = Rect::default();
        let keys = match app.view {
            View::Calendar => {
                crate::cal::draw(f, app, middle);
                crate::cal::KEYS
            }
            View::People => {
                crate::people::draw(f, app, middle);
                crate::people::KEYS
            }
            _ => {
                crate::tasks::draw(f, app, middle);
                crate::tasks::KEYS
            }
        };
        if app.overlay.is_some() {
            // links under a box can not be clicked
            app.areas.links.clear();
            app.areas.events.clear();
        }
        crate::overlay::draw(f, app, middle);
        match app.overlay {
            Some(crate::app::Overlay::Event { .. }) => crate::cal::EVENT_KEYS,
            Some(_) => &[],
            None => keys,
        }
    } else if app.form.is_some() {
        crate::form::draw(f, app, middle);
        if app.overlay.is_some() {
            app.areas.links.clear();
        }
        crate::overlay::draw(f, app, middle);
        if app.overlay.is_some() { &[] } else { crate::form::KEYS }
    } else {
        if left.width > 0 && app.folders_small && left.width == FOLDED {
            folded(f, left);
        } else if left.width > 0 {
            folders(f, app, left);
        }
        if list.width > 0 {
            messages(f, app, list);
        }
        if reader.width > 0 {
            reading(f, app, reader);
        }
        if app.overlay.is_some() {
            app.areas.links.clear();
        }
        crate::overlay::draw(f, app, middle);
        if app.confirm.is_some() {
            confirm(f, app, middle);
            CONFIRM_KEYS
        } else if app.overlay.is_some() {
            &[]
        } else {
            &mail_keys
        }
    };
    if app.hint_view != Some(app.view) {
        app.hint_view = Some(app.view);
        app.hint_page = 0;
    }
    let (spots, page) = keys(f, bottom, hints, app.hint_page);
    app.areas.hints = spots;
    app.hint_page = page;
}

/// Folders, list and reader side by side. Narrow: only the pane with the focus, wide
/// enough for it alone. A pane that is not shown gets width 0.
fn panes(area: Rect, focus: Focus, small: bool) -> [Rect; 3] {
    if area.width < NARROW {
        let none = Rect::new(area.x, area.y, 0, area.height);
        return match focus {
            Focus::Folders => [area, none, none],
            Focus::Messages => [none, area, none],
            Focus::Reader => [none, none, area],
        };
    }
    let folders = if small {
        FOLDED
    } else if area.width >= WIDE {
        28
    } else {
        area.width / 5
    };
    Layout::horizontal([
        Constraint::Length(folders),
        Constraint::Percentage(40),
        Constraint::Min(20),
    ])
    .areas(area)
}

/// width of the folders pane when it is folded (F)
const FOLDED: u16 = 3;

/// The folded folders pane: a strip with a arrow, a click or F opens it again.
fn folded(f: &mut Frame, area: Rect) {
    let lines = vec![Line::styled("»", Style::default().fg(ACCENT)), Line::styled("F", Style::default().fg(DIM))];
    f.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(DIM))), area);
}

/// (key, what it does, the key a click on it presses: none for a hint only)
pub(crate) type Hint = (&'static str, &'static str, Option<KeyCode>);

const MAIL_KEYS: &[Hint] = &[
    ("j/k", "move", None),
    ("enter", "open", Some(KeyCode::Enter)),
    ("tab", "pane", Some(KeyCode::Tab)),
    ("F", "fold folders", Some(KeyCode::Char('F'))),
    ("r", "reply", Some(KeyCode::Char('r'))),
    ("R", "all", Some(KeyCode::Char('R'))),
    ("f", "forward", Some(KeyCode::Char('f'))),
    ("c", "new", Some(KeyCode::Char('c'))),
    ("d", "delete", Some(KeyCode::Char('d'))),
    ("a", "archive", Some(KeyCode::Char('a'))),
    ("/", "search", Some(KeyCode::Char('/'))),
    ("K", "calendar", Some(KeyCode::Char('K'))),
    ("P", "contacts", Some(KeyCode::Char('P'))),
    ("T", "tasks", Some(KeyCode::Char('T'))),
    ("b", "address book", Some(KeyCode::Char('b'))),
    ("i", "AI", Some(KeyCode::Char('i'))),
    ("s", "sync", Some(KeyCode::Char('s'))),
    ("u", "read/unread", Some(KeyCode::Char('u'))),
    ("*", "flag", Some(KeyCode::Char('*'))),
    ("v", "move", Some(KeyCode::Char('v'))),
    ("A", "attachments", Some(KeyCode::Char('A'))),
    ("H", "plain/html", Some(KeyCode::Char('H'))),
    ("O", "browser", Some(KeyCode::Char('O'))),
    ("z", "undo", Some(KeyCode::Char('z'))),
    ("w", "gateways", Some(KeyCode::Char('w'))),
    ("m", "mouse", Some(KeyCode::Char('m'))),
    ("?", "all keys", Some(KeyCode::Char('?'))),
    ("q", "quit", Some(KeyCode::Char('q'))),
];
/// The part of the account a key at the bottom needs, none: every account has it.
pub(crate) fn key_feature(key: &str) -> Option<crate::accounts::Feature> {
    use crate::accounts::Feature;
    match key {
        "K" => Some(Feature::Calendar),
        "P" => Some(Feature::Contacts),
        "T" => Some(Feature::Tasks),
        _ => None,
    }
}

/// the key that shows the next part of the keys at the bottom
pub(crate) const MORE: KeyCode = KeyCode::Char('.');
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
pub(crate) fn centered(area: Rect, w: u16, h: u16) -> Rect {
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

/// More would push the people and the keys out of the box
const MAX_SHOWN_FILES: usize = 6;

/// The files that go along, with the full path so a wrong one is seen before y
fn attach_lines(files: &[std::path::PathBuf]) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = files
        .iter()
        .take(MAX_SHOWN_FILES)
        .enumerate()
        .map(|(i, p)| {
            let name = if i == 0 { format!("Attach ({})", files.len()) } else { String::new() };
            Line::from(vec![label(&name), value(&p.display().to_string())])
        })
        .collect();
    let more = files.len().saturating_sub(MAX_SHOWN_FILES);
    if more > 0 {
        lines.push(Line::from(vec![label(""), value(&format!("and {more} more, e shows them all"))]));
    }
    lines
}

fn confirm(f: &mut Frame, app: &App, area: Rect) {
    let Some(c) = &app.confirm else { return };
    let title = format!("{}: send it?", crate::compose::kind_name(&c.kind));
    let mut lines: Vec<Line> = Vec::new();
    if let Some(w) = &c.written {
        // first, a long To line can push the rest out of the box
        lines.extend(attach_lines(&w.attach));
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
    let r = centered(area, 80, wrapped_rows(&lines, 80.min(area.width).saturating_sub(2)) + 2);
    f.render_widget(Clear, r);
    let p = Paragraph::new(lines).block(pane(&title, true)).wrap(Wrap { trim: false });
    f.render_widget(p, r);
}

/// The rows these lines take in a box of that width, else the hint under a long line of
/// people or files falls off. A row more per wrapped line, it breaks between words
fn wrapped_rows(lines: &[Line], width: u16) -> u16 {
    let width = usize::from(width.max(1));
    let rows: usize = lines
        .iter()
        .map(|l| l.width().div_ceil(width).max(1) + usize::from(l.width() > width))
        .sum();
    u16::try_from(rows).unwrap_or(u16::MAX - 2).min(u16::MAX - 2)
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

pub(crate) fn pane(title: &str, focused: bool) -> Block<'_> {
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
            let mark = if app.marked.contains(&m.id) {
                "✓"
            } else if !m.is_read {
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
    let title = match &app.search {
        Some(s) if !s.typing => format!("found: {}", text::one_line(&s.query)),
        _ if !app.marked.is_empty() => format!("mail, {} marked", app.marked.len()),
        _ if app.threads => "mail, by conversation".to_owned(),
        _ => "mail".to_owned(),
    };
    // folded folders: the list says which folder it is
    let title = match app.folder_state.selected().and_then(|i| app.folders.get(i)) {
        Some((folder, _)) if app.folders_small => format!("{} · {title}", text::one_line(&folder.name)),
        _ => title,
    };
    let block = pane(&title, app.focus == Focus::Messages);
    // the search line takes the last row inside the box
    let search = crate::overlay::search_line(app);
    let inner_bottom = area.y + area.height.saturating_sub(2);
    if app.messages.is_empty() {
        let empty = match &app.search {
            Some(s) if !s.typing => "nothing found",
            _ if app.folders.is_empty() => "",
            _ => "no mail in this folder",
        };
        let p = Paragraph::new(Line::styled(empty, Style::default().fg(DIM))).block(block);
        f.render_widget(p, area);
    } else {
        let list = List::new(items).block(block).highlight_style(Style::default().bg(SELECTED));
        f.render_stateful_widget(list, area, &mut app.msg_state);
    }
    if let Some(line) = search
        && area.height > 3
    {
        let r = Rect::new(area.x + 1, inner_bottom, area.width.saturating_sub(2), 1);
        f.render_widget(Clear, r);
        f.render_widget(Paragraph::new(line).style(Style::default().bg(SELECTED)), r);
    }
}

fn reading(f: &mut Frame, app: &mut App, area: Rect) {
    let block = pane("read", app.focus == Focus::Reader);
    let Some(r) = &app.reading else {
        let hint = Paragraph::new(Line::styled("enter on a mail opens it here", Style::default().fg(DIM)))
            .block(block);
        f.render_widget(hint, area);
        return;
    };
    let mut rows: Vec<Row> = r
        .header
        .iter()
        .map(|(name, value)| {
            vec![
                Piece::new(format!("{name:<8}"), Style::default().fg(DIM)),
                Piece::new(value.clone(), Style::default().fg(STRONG).add_modifier(Modifier::BOLD)),
            ]
        })
        .collect();
    if let Some(files) = app.files.as_ref().filter(|f| f.mail == r.id) {
        let names: Vec<String> = files
            .list
            .iter()
            .map(|a| format!("{} ({})", text::one_line(&a.name), crate::overlay::size(a.size)))
            .collect();
        rows.push(vec![
            Piece::new(format!("{:<8}", "Files"), Style::default().fg(DIM)),
            Piece::new(names.join(", "), Style::default().fg(ACCENT)),
            Piece::new("  (A)", Style::default().fg(DIM)),
        ]);
    }
    rows.push(Vec::new());
    match (&r.rich, &r.text) {
        (Some(rich), _) if !app.plain => rows.extend(rich.iter().map(rich_row)),
        (_, Some(t)) => rows.extend(t.lines().map(|l| doc::linkify(l, Style::default()))),
        _ => rows.push(vec![Piece::new("loading…", Style::default().fg(DIM))]),
    }
    let mut scroll = app.scroll;
    app.areas.links = doc::draw(f, area, block, &rows, &mut scroll);
    app.scroll = scroll;
}

/// One line of a html mail with its styles: bold, italic, struck, code, links.
fn rich_row(line: &mail::format::RichLine) -> Row {
    line.iter()
        .map(|s| {
            let mut st = Style::default();
            if s.bold {
                st = st.add_modifier(Modifier::BOLD).fg(STRONG);
            }
            if s.italic {
                st = st.add_modifier(Modifier::ITALIC);
            }
            if s.strike {
                st = st.add_modifier(Modifier::CROSSED_OUT);
            }
            if s.mono {
                st = st.fg(DIM);
            }
            if s.image {
                // a picture we do not load: its alt text, dim
                return Piece::new(format!("[{}]", s.text.trim()), Style::default().fg(DIM));
            }
            // only links we would open get the look of a link
            let link = s.link.clone().filter(|l| doc::target(l).is_some());
            if link.is_some() {
                st = st.patch(doc::link_style());
            }
            Piece { text: s.text.clone(), style: st, link }
        })
        .collect()
}

/// The keys at the bottom. Gives where each clickable one landed, for the mouse.
/// The keys at the bottom. When they do not fit in one line, they come in parts, each
/// ends with ". more" that shows the next part. Gives the clickable spots and the part
/// that is shown (`page` wraps around).
pub(crate) fn keys(f: &mut Frame, area: Rect, hints: &[Hint], page: usize) -> (Vec<(Rect, KeyCode)>, usize) {
    const MORE_HINT: Hint = (".", "more", Some(MORE));
    let pages = split_pages(hints, area.width as usize, width_of(&MORE_HINT));
    let page = page % pages.len().max(1);
    let mut shown: Vec<Hint> = pages.get(page).cloned().unwrap_or_default();
    if pages.len() > 1 {
        shown.push(MORE_HINT);
    }
    let mut spans = Vec::new();
    let mut spots = Vec::new();
    let mut x = area.x;
    for (key, what, code) in &shown {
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
    (spots, page)
}

fn width_of(h: &Hint) -> usize {
    h.0.chars().count() + h.1.chars().count() + 3
}

/// The hints in parts that fit in `width`, room kept for the more key when there is
/// more than one part.
fn split_pages(hints: &[Hint], width: usize, more: usize) -> Vec<Vec<Hint>> {
    if hints.iter().map(width_of).sum::<usize>() <= width {
        return vec![hints.to_vec()];
    }
    let room = width.saturating_sub(more).max(1);
    let mut pages: Vec<Vec<Hint>> = Vec::new();
    let mut used = 0;
    for h in hints {
        let w = width_of(h);
        match pages.last_mut() {
            Some(p) if used + w <= room || p.is_empty() => {
                p.push(*h);
                used += w;
            }
            // none yet or full: a new part
            _ => {
                pages.push(vec![*h]);
                used = w;
            }
        }
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Feature;

    #[test]
    fn the_send_question_shows_the_files() {
        let lines = attach_lines(&["/home/a/plan.pdf".into(), "/home/a/b.txt".into()]);
        let shown: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        assert!(shown[0].starts_with("Attach") && shown[0].ends_with("/home/a/plan.pdf"));
        assert!(shown[1].ends_with("/home/a/b.txt"));
        assert!(attach_lines(&[]).is_empty());
        let many = attach_lines(&vec!["/a".into(); 40]);
        assert_eq!(many.len(), MAX_SHOWN_FILES + 1);
        assert!(many[0].to_string().contains("(40)") && many[6].to_string().contains("34 more"));
        assert_eq!(wrapped_rows(&[Line::raw("a"), Line::raw("")], 10), 2);
        assert_eq!(wrapped_rows(&[Line::raw("a".repeat(25))], 10), 4);
    }

    #[test]
    fn only_the_outlook_pages_have_a_feature() {
        assert_eq!(key_feature("K"), Some(Feature::Calendar));
        assert_eq!(key_feature("P"), Some(Feature::Contacts));
        assert_eq!(key_feature("T"), Some(Feature::Tasks));
        // mail keys work on every account
        for k in ["r", "c", "d", "/", "v", "*", "s", "b"] {
            assert_eq!(key_feature(k), None, "{k}");
        }
        // every key with a feature is in the list, else the filter does nothing
        for k in ["K", "P", "T"] {
            assert!(MAIL_KEYS.iter().any(|h| h.0 == k), "{k}");
        }
    }
}
