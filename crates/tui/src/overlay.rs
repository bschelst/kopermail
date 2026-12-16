// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The boxes over the panes: help (?), delete for good (D), move to a folder (v), the
//! address book (b), and the search line (/). Each takes the keys while it is open.

use mail::ComposeKind;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, List, ListItem, ListState, Paragraph, Wrap};

use crate::app::{App, Overlay, Search, Then};
use crate::text;
use crate::ui::{ACCENT, DIM, Hint, SELECTED, STRONG, centered, pane};

/// the longest search or filter that is typed
const MAX_TYPED: usize = 200;
/// people at most in the address book list
const BOOK_SIZE: u32 = 50;

/// b: the people of the cache that match `filter`, and the ones picked already.
#[derive(Default)]
pub struct Book {
    pub filter: String,
    pub found: Vec<String>,
    pub state: ListState,
    pub picked: Vec<String>,
}

/// Every key, for the help box. (keys, what)
const HELP: &[(&str, &str)] = &[
    ("j k g G", "move in a list or scroll the mail, first, last"),
    ("enter l →", "open the folder or the mail"),
    ("tab esc h", "next pane, back"),
    ("F", "fold the folders to a small strip, or open them again"),
    ("c", "new mail: tab next field, ↓ enter picks a person, ctrl+s send, ctrl+e $EDITOR"),
    ("r R f", "reply, reply all, forward"),
    ("d D", "delete (in Deleted Items: for good), D for good (asks y)"),
    ("a", "archive"),
    ("v", "move to a folder"),
    ("u *", "read or unread, flag on or off"),
    ("/", "search the mail on this computer, esc ends it"),
    ("b", "address book: type a name, the card shows, enter picks, tab writes"),
    ("s", "sync now"),
    ("space", "mark the mail, d a v u * J then work on all marked"),
    ("z", "undo the last delete or move"),
    ("t", "conversations together or by date"),
    ("J", "to Junk"),
    ("B", "block the sender: a rule sends their mail to Junk"),
    ("A", "attachments of the open mail: save or open"),
    ("e", "in Drafts: go on with the draft"),
    ("n N e x", "in the folders: new folder (under, at top), rename, delete"),
    ("H O", "html or plain text, the mail in the browser"),
    ("i", "AI: summary, draft reply, actions, translate, a question"),
    ("K P T", "calendar (v week, day, list), contacts, To Do"),
    ("C Y X M", "in the calendar: all calendars, accept, decline or maybe for a whole series"),
    ("w", "gateways"),
    ("m", "mouse on or off: a click opens a link, a mail or a event"),
    (".", "more keys at the bottom"),
    ("1-9", "other account"),
    ("q ctrl-c", "quit"),
    ("To: jan", "a name in To, Cc or Bcc becomes the person when one matches"),
];

impl App {
    pub fn open_search(&mut self) {
        self.search = Some(Search { query: String::new(), typing: true });
        self.status = "type what to search, enter searches, esc stops".into();
    }

    /// The photo and presence of who is selected in the address book.
    fn book_face(&mut self) {
        let addr = match &self.overlay {
            Some(Overlay::Book(b)) => b.state.selected().and_then(|i| b.found.get(i)).and_then(|p| mail::bare_address(p)).map(str::to_owned),
            _ => None,
        };
        if let Some(a) = addr {
            self.want_face(&a);
        }
    }

    pub fn open_book(&mut self) {
        self.overlay = Some(Overlay::Book(Book::default()));
        self.status = "type a name or address".into();
        // for the card next to the list
        if !self.people.loaded && !self.people.loading && self.can(crate::accounts::Feature::Contacts) {
            self.load_contacts();
        }
    }

    fn refilter(&mut self) {
        let found = match &self.overlay {
            Some(Overlay::Book(b)) => self.suggest_many(&b.filter),
            _ => return,
        };
        if let Some(Overlay::Book(b)) = self.overlay.as_mut() {
            b.state.select((!found.is_empty()).then_some(0));
            b.found = found;
        }
        self.book_face();
    }

    fn suggest_many(&self, prefix: &str) -> Vec<String> {
        self.store
            .as_ref()
            .and_then(|s| s.lock().ok()?.suggest_addresses(prefix, BOOK_SIZE).ok())
            .unwrap_or_default()
    }

    /// Keys while the search line is typed. False when no search is typed.
    pub fn search_key(&mut self, code: KeyCode) -> bool {
        let Some(s) = self.search.as_mut().filter(|s| s.typing) else { return false };
        match code {
            KeyCode::Enter => {
                if s.query.trim().is_empty() {
                    self.search = None;
                    self.reload_messages();
                    self.status.clear();
                    return true;
                }
                s.typing = false;
                self.msg_state.select(None);
                self.reading = None;
                self.reload_messages();
                self.focus = crate::app::Focus::Messages;
                self.status = format!("{} found, esc ends the search", self.messages.len());
            }
            KeyCode::Esc => {
                self.search = None;
                self.reload_messages();
                self.status.clear();
            }
            KeyCode::Backspace => {
                s.query.pop();
            }
            KeyCode::Char(c) if s.query.chars().count() < MAX_TYPED => s.query.push(c),
            _ => {}
        }
        true
    }

    /// Esc with search results on screen: back to the folder.
    pub fn end_search(&mut self) -> bool {
        if self.search.take().is_none() {
            return false;
        }
        self.reading = None;
        self.msg_state.select(None);
        self.reload_messages();
        self.status.clear();
        true
    }

    /// Keys while a box is open. False when there is none.
    pub fn overlay_key(&mut self, code: KeyCode) -> bool {
        let Some(o) = self.overlay.take() else { return false };
        self.overlay = match o {
            Overlay::Help => None,
            Overlay::Event { scroll } => self.event_key(code, scroll),
            Overlay::Forever { ids, .. } => {
                if code == KeyCode::Char('y') {
                    self.forever_confirmed(&ids);
                } else {
                    self.status = "kept".into();
                }
                None
            }
            Overlay::Ask { then, .. } => {
                match (code, then) {
                    (KeyCode::Char('y'), then) => self.delete_confirmed(then),
                    (KeyCode::Char('s'), Then::DeleteEvent(r)) if r.series.is_some() => {
                        self.delete_confirmed(Then::DeleteEvent(r.whole()));
                    }
                    _ => self.status = "kept".into(),
                }
                // what y did can open a next box (the AI after its yes)
                self.overlay.take()
            }
            Overlay::Input { purpose, mut text } => match code {
                KeyCode::Enter => {
                    self.input_done(purpose, &text);
                    self.overlay.take()
                }
                KeyCode::Esc => {
                    self.status = "stopped".into();
                    None
                }
                KeyCode::Backspace => {
                    text.pop();
                    Some(Overlay::Input { purpose, text })
                }
                KeyCode::Char(c) if text.chars().count() < MAX_TYPED => {
                    text.push(c);
                    Some(Overlay::Input { purpose, text })
                }
                _ => Some(Overlay::Input { purpose, text }),
            },
            Overlay::Files { mut state } => {
                let len = self.files.as_ref().map_or(0, |f| f.list.len());
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => None,
                    KeyCode::Enter | KeyCode::Char('o') => {
                        if let Some(i) = state.selected() {
                            self.take_file(i, code == KeyCode::Char('o'));
                        }
                        None
                    }
                    _ => {
                        if let Some(i) = crate::keys::moved(code, state.selected(), len) {
                            state.select(Some(i));
                        }
                        Some(Overlay::Files { state })
                    }
                }
            }
            Overlay::Move { state } => self.move_key(code, state),
            Overlay::Book(b) => return self.book_key(code, b),
            Overlay::Ai => return self.ai_key(code),
        };
        true
    }

    fn move_key(&mut self, code: KeyCode, mut state: ListState) -> Option<Overlay> {
        let len = self.folders.len();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.status = "not moved".into();
                None
            }
            KeyCode::Enter => {
                if let Some(i) = state.selected() {
                    self.move_to_folder(i);
                }
                None
            }
            _ => {
                if let Some(i) = crate::keys::moved(code, state.selected(), len) {
                    state.select(Some(i));
                }
                Some(Overlay::Move { state })
            }
        }
    }

    /// Typing filters, up/down moves, enter picks or drops, tab writes, esc closes.
    fn book_key(&mut self, code: KeyCode, mut b: Book) -> bool {
        let len = b.found.len();
        match code {
            KeyCode::Esc => return true,
            KeyCode::Tab => {
                let to = if b.picked.is_empty() {
                    b.state.selected().and_then(|i| b.found.get(i)).cloned().into_iter().collect()
                } else {
                    b.picked
                };
                if to.is_empty() {
                    self.status = "pick somebody first".into();
                    self.overlay = Some(Overlay::Book(Book { picked: to, ..b }));
                } else {
                    self.prepared(ComposeKind::New, Ok((to, Vec::new())));
                }
                return true;
            }
            KeyCode::Enter => {
                if let Some(p) = b.state.selected().and_then(|i| b.found.get(i)).cloned() {
                    match b.picked.iter().position(|x| *x == p) {
                        Some(i) => {
                            b.picked.remove(i);
                        }
                        None => b.picked.push(p),
                    }
                }
            }
            KeyCode::Down | KeyCode::Up | KeyCode::PageDown | KeyCode::PageUp => {
                if let Some(i) = crate::keys::moved(code, b.state.selected(), len) {
                    b.state.select(Some(i));
                }
                self.overlay = Some(Overlay::Book(b));
                self.book_face();
                return true;
            }
            KeyCode::Backspace => {
                b.filter.pop();
                self.overlay = Some(Overlay::Book(b));
                self.refilter();
                return true;
            }
            KeyCode::Char(c) if b.filter.chars().count() < MAX_TYPED => {
                b.filter.push(c);
                self.overlay = Some(Overlay::Book(b));
                self.refilter();
                return true;
            }
            _ => {}
        }
        self.overlay = Some(Overlay::Book(b));
        true
    }
}

/// The open box, over `area`.
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let folders: Vec<String> = app
        .folders
        .iter()
        .map(|(x, d)| format!("{}{}", "  ".repeat(*d), text::one_line(&x.name)))
        .collect();
    match app.overlay.as_mut() {
        Some(Overlay::Help) => help(f, area),
        Some(Overlay::Forever { subject, .. }) => {
            let lines = vec![
                Line::raw(text::one_line(subject)),
                Line::raw(""),
                Line::styled("This mail goes away for good, also from Deleted Items.", Style::default().fg(DIM)),
            ];
            app.areas.box_keys = boxed(f, area, "delete for good?", lines, 70, YES_NO);
        }
        Some(Overlay::Move { state }) => {
            let r = centered(area, 50, folders.len() as u16 + 2);
            f.render_widget(Clear, r);
            let items: Vec<ListItem> = folders.into_iter().map(ListItem::new).collect();
            let list = List::new(items).block(pane("move to", true)).highlight_style(picked_style());
            f.render_stateful_widget(list, r, state);
        }
        Some(Overlay::Book(_)) => book(f, app, area),
        Some(Overlay::Ai) => crate::assist::draw(f, app, area),
        Some(Overlay::Event { .. }) => crate::cal::draw_event(f, app, area),
        Some(Overlay::Ask { question, then }) => {
            let lines = vec![Line::raw(question.clone())];
            let keys = match then {
                Then::DeleteEvent(r) if r.series.is_some() => SERIES_KEYS,
                _ => YES_NO,
            };
            app.areas.box_keys = boxed(f, area, "sure?", lines, 70, keys);
        }
        Some(Overlay::Input { text, .. }) => {
            let line = Line::from(vec![
                Span::styled(format!("{text}▏"), Style::default().fg(STRONG)),
            ]);
            const TYPE_KEYS: &[Hint] = &[("enter", "keep it", Some(KeyCode::Enter)), ("esc", "stop", Some(KeyCode::Esc))];
            app.areas.box_keys = boxed(f, area, "type", vec![line], 60, TYPE_KEYS);
        }
        Some(Overlay::Files { state }) => {
            let names: Vec<String> = app_files(&app.files);
            let r = centered(area, 70, names.len() as u16 + 2);
            f.render_widget(Clear, r);
            let items: Vec<ListItem> = names.into_iter().map(ListItem::new).collect();
            let title = "attachments: enter saves, o opens";
            let list = List::new(items).block(pane(title, true)).highlight_style(picked_style());
            f.render_stateful_widget(list, r, state);
        }
        None => {}
    }
}

/// "name   120 KB" for each file of the open mail
fn app_files(files: &Option<crate::attach::Files>) -> Vec<String> {
    files
        .as_ref()
        .map(|f| f.list.iter().map(|a| format!("{}   {}", text::one_line(&a.name), size(a.size))).collect())
        .unwrap_or_default()
}

pub fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / 1024.0 / 1024.0),
        b if b >= 1024 => format!("{} KB", b / 1024),
        b => format!("{b} B"),
    }
}

fn picked_style() -> Style {
    Style::default().bg(SELECTED).fg(STRONG).add_modifier(Modifier::BOLD)
}

/// A box with text, as high as the text needs after wrapping, and the keys it takes
/// at the bottom as clickable buttons. Gives where those buttons are.
fn boxed(f: &mut Frame, area: Rect, title: &str, lines: Vec<Line>, w: u16, keys: &[Hint]) -> Vec<(Rect, KeyCode)> {
    let w = w.min(area.width);
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    let rows = u16::try_from(text.line_count(w.saturating_sub(2))).unwrap_or(u16::MAX);
    let extra = if keys.is_empty() { 0 } else { 2 };
    let r = centered(area, w, rows.saturating_add(2 + extra));
    f.render_widget(Clear, r);
    f.render_widget(pane(title, true), r);
    let inner = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2));
    f.render_widget(text, Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(extra)));
    if keys.is_empty() || inner.height == 0 {
        return Vec::new();
    }
    let bar = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
    crate::ui::keys(f, bar, keys, 0).0
}

/// the keys when the event to delete repeats
const SERIES_KEYS: &[Hint] = &[
    ("y", "only this one", Some(KeyCode::Char('y'))),
    ("s", "the whole series", Some(KeyCode::Char('s'))),
    ("n", "no, keep it", Some(KeyCode::Char('n'))),
];

/// the keys of a yes or no question
const YES_NO: &[Hint] = &[("y", "yes", Some(KeyCode::Char('y'))), ("n", "no, keep it", Some(KeyCode::Char('n')))];

fn help(f: &mut Frame, area: Rect) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(k, what)| {
            Line::from(vec![
                Span::styled(format!("{k:<11}"), Style::default().fg(ACCENT)),
                Span::raw(*what),
            ])
        })
        .chain([Line::raw(""), Line::styled("any key closes this", Style::default().fg(DIM))])
        .collect();
    boxed(f, area, "keys", lines, 76, &[]);
}

fn book(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(Overlay::Book(mut b)) = app.overlay.take() else { return };
    // wide: the card of the selected one next to the list
    let wide = area.width >= 110;
    let r = centered(area, if wide { 120 } else { 70 }, area.height.saturating_sub(2).max(8));
    f.render_widget(Clear, r);
    f.render_widget(pane("address book", true), r);
    let all = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2));
    let inner = if wide {
        let [list, line, right] =
            Layout::horizontal([Constraint::Length(66), Constraint::Length(1), Constraint::Min(20)]).areas(all);
        let rule: Vec<Line> = (0..line.height).map(|_| Line::styled("│", Style::default().fg(DIM))).collect();
        f.render_widget(Paragraph::new(rule), line);
        let card = Rect::new(right.x + 1, right.y, right.width.saturating_sub(1), right.height);
        if let Some(p) = b.state.selected().and_then(|i| b.found.get(i)) {
            let addr = mail::bare_address(p).unwrap_or(p);
            let name = p.rfind('<').map_or("", |i| p[..i].trim());
            let contact = crate::people::contact_of(&app.people.all, addr);
            crate::people::card(f, app, card, addr, name, contact);
        }
        list
    } else {
        all
    };
    draw_book(f, inner, &mut b);
    app.overlay = Some(Overlay::Book(b));
}

fn draw_book(f: &mut Frame, inner: Rect, b: &mut Book) {
    if inner.height < 4 {
        return;
    }
    let width = inner.width as usize;
    let picked = if b.picked.is_empty() { "nobody yet".to_owned() } else { b.picked.join(", ") };
    let head = vec![
        Line::from(vec![
            Span::styled("find  ", Style::default().fg(DIM)),
            Span::styled(format!("{}▏", b.filter), Style::default().fg(STRONG)),
        ]),
        Line::from(vec![
            Span::styled("to    ", Style::default().fg(DIM)),
            Span::styled(text::fit(&text::one_line(&picked), width.saturating_sub(6)), Style::default().fg(ACCENT)),
        ]),
    ];
    f.render_widget(Paragraph::new(head), Rect::new(inner.x, inner.y, inner.width, 2));
    let list_area = Rect::new(inner.x, inner.y + 3, inner.width, inner.height.saturating_sub(4));
    if b.found.is_empty() {
        let hint = if b.filter.trim().is_empty() {
            "type the start of a name or address"
        } else {
            "nobody in the cache matches"
        };
        f.render_widget(Paragraph::new(Line::styled(hint, Style::default().fg(DIM))), list_area);
    } else {
        let items: Vec<ListItem> = b
            .found
            .iter()
            .map(|p| {
                let mark = if b.picked.contains(p) { "✓ " } else { "  " };
                ListItem::new(Line::from(vec![
                    Span::styled(mark, Style::default().fg(ACCENT)),
                    Span::raw(text::fit(&text::one_line(p), width.saturating_sub(2))),
                ]))
            })
            .collect();
        f.render_stateful_widget(List::new(items).highlight_style(picked_style()), list_area, &mut b.state);
    }
    let keys = Line::styled("↑↓ move   enter pick   tab write to them   esc close", Style::default().fg(DIM));
    f.render_widget(
        Paragraph::new(keys),
        Rect::new(inner.x, inner.y + inner.height.saturating_sub(1), inner.width, 1),
    );
}

/// The line under the list while a search is typed or shown.
pub fn search_line(app: &App) -> Option<Line<'static>> {
    let s = app.search.as_ref()?;
    let cursor = if s.typing { "▏" } else { "" };
    Some(Line::from(vec![
        Span::styled(" search ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{}{cursor}", text::one_line(&s.query)), Style::default().fg(STRONG)),
    ]))
}
