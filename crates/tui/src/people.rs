// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The contacts (P): a list with a filter that is typed (/), the selected one next to
//! it. c makes one and e changes one in the editor, d deletes, w writes a mail to it.

use mail::contacts::{Contact, NewContact, Phone, PhoneKind};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use crate::accounts::Feature;
use crate::app::{App, EditJob, Overlay, Then, View};
use crate::jobs::{Out, Reload, shown};
use crate::text;
use crate::ui::{ACCENT, DIM, Hint, SELECTED, STRONG, pane};

/// the longest filter typed
const MAX_FILTER: usize = 100;

#[derive(Default)]
pub struct People {
    pub all: Vec<Contact>,
    /// what is typed after /, the list shows only who matches
    pub filter: String,
    pub typing: bool,
    pub state: ListState,
    pub loading: bool,
    pub loaded: bool,
}

/// What the editor gives for a contact: the id when it is a change.
pub struct ContactJob {
    pub id: Option<String>,
    pub before: String,
    /// the text that was refused and is open again
    pub refused: Option<String>,
}

impl People {
    /// the contacts that the filter lets through
    pub fn shown(&self) -> Vec<&Contact> {
        let f = self.filter.to_lowercase();
        self.all
            .iter()
            .filter(|c| {
                f.is_empty()
                    || c.display_name.to_lowercase().contains(&f)
                    || c.company.to_lowercase().contains(&f)
                    || c.emails.iter().any(|e| e.to_lowercase().contains(&f))
            })
            .collect()
    }

    fn selected(&self) -> Option<&Contact> {
        self.state.selected().and_then(|i| self.shown().get(i).copied())
    }
}

impl App {
    pub fn open_people(&mut self) {
        if !self.allowed(Feature::Contacts) {
            return;
        }
        self.view = View::People;
        if !self.people.loaded {
            self.load_contacts();
        }
    }

    pub fn load_contacts(&mut self) {
        if self.demo {
            if !self.people.loaded {
                self.people.all = demo_contacts();
                self.people.loaded = true;
                self.people.state.select(Some(0));
                self.face_of_selected();
            }
            return;
        }
        self.people.loading =
            self.run(|api| async move { Out::Contacts(shown(everyone(&api).await)) });
    }

    pub fn got_contacts(&mut self, result: Result<Vec<Contact>, String>) {
        self.people.loading = false;
        match result {
            Ok(mut list) => {
                list.sort_by_key(|c| c.display_name.to_lowercase());
                let keep = self.people.selected().map(|c| c.id.clone());
                self.people.all = list;
                self.people.loaded = true;
                let shown = self.people.shown();
                let at = keep
                    .and_then(|id| shown.iter().position(|c| c.id == id))
                    .or((!shown.is_empty()).then_some(0));
                self.people.state.select(at);
                self.face_of_selected();
            }
            Err(e) => self.status = format!("contacts not loaded: {}", text::one_line(&e)),
        }
    }

    /// The photo and presence of the selected contact, when not known yet.
    fn face_of_selected(&mut self) {
        let addr = self.people.selected().and_then(|c| c.emails.first().cloned());
        if let Some(a) = addr {
            self.want_face(&a);
        }
    }

    pub fn people_key(&mut self, code: KeyCode) {
        self.people_key_inner(code);
        self.face_of_selected();
    }

    fn people_key_inner(&mut self, code: KeyCode) {
        if self.people.typing {
            match code {
                KeyCode::Enter => self.people.typing = false,
                KeyCode::Esc => {
                    self.people.typing = false;
                    self.people.filter.clear();
                }
                KeyCode::Backspace => {
                    self.people.filter.pop();
                }
                KeyCode::Char(c) if self.people.filter.chars().count() < MAX_FILTER => self.people.filter.push(c),
                _ => {}
            }
            let n = self.people.shown().len();
            self.people.state.select((n > 0).then_some(0));
            return;
        }
        let n = self.people.shown().len();
        if let Some(i) = crate::keys::moved(code, self.people.state.selected(), n) {
            self.people.state.select(Some(i));
            return;
        }
        match code {
            KeyCode::Esc if !self.people.filter.is_empty() => {
                self.people.filter.clear();
                self.people.state.select((!self.people.all.is_empty()).then_some(0));
            }
            KeyCode::Esc | KeyCode::Char('q') => self.view = View::Mail,
            KeyCode::Char('/') => {
                self.people.typing = true;
                self.status = "type a name, enter keeps the filter, esc clears it".into();
            }
            KeyCode::Char('s') => self.load_contacts(),
            KeyCode::Char('c') => self.write_contact(None),
            KeyCode::Char('e') | KeyCode::Enter => {
                let c = self.people.selected().cloned();
                if c.is_some() {
                    self.write_contact(c);
                }
            }
            KeyCode::Char('d') => {
                if let Some(c) = self.people.selected() {
                    let question = format!("Delete the contact \"{}\"?", text::one_line(&c.display_name));
                    self.overlay = Some(Overlay::Ask { question, then: Then::DeleteContact(c.id.clone()) });
                }
            }
            KeyCode::Char('w') => self.mail_contact(),
            _ => {}
        }
    }

    /// w: a new mail to the first address of the contact.
    fn mail_contact(&mut self) {
        let Some(c) = self.people.selected() else { return };
        let Some(addr) = c.emails.first() else {
            self.status = "this contact has no mail address".into();
            return;
        };
        let to = outlook_core::address_line(&c.display_name, addr);
        self.mail_to(to);
    }

    pub fn delete_contact(&mut self, id: String) {
        if self.demo {
            self.people.all.retain(|c| c.id != id);
            self.status = "demo: deleted, only here".into();
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::contacts::delete_contact(&api, &id).await);
            Out::Done { what: "contact deleted".into(), result, reload: Reload::Contacts }
        });
    }

    fn write_contact(&mut self, c: Option<Contact>) {
        let text = contact_text(&c.as_ref().map(NewContact::from).unwrap_or_default());
        self.status = "contact in the editor".into();
        let job = ContactJob { id: c.map(|c| c.id), before: text.clone(), refused: None };
        self.edit = Some(EditJob::Contact { job, text });
    }

    pub fn contact_edited(&mut self, job: ContactJob, text: &str) {
        let text = text::without_problem(text);
        if text == job.before {
            self.status = "nothing changed".into();
            return;
        }
        // closed again without a repair: the way out
        if job.refused.as_deref() == Some(text) {
            self.status = "contact not saved".into();
            return;
        }
        let new = match parse_contact(text) {
            Ok(n) => n,
            Err(e) => {
                // the editor opens again with what was typed and the reason on top
                let why = format!("{e:#}");
                self.status = format!("not saved: {}", text::one_line(&why));
                let job = ContactJob { refused: Some(text.to_owned()), ..job };
                self.edit = Some(EditJob::Contact { job, text: text::with_problem(text, &why) });
                return;
            }
        };
        if self.demo {
            self.status = "demo: saved, only here".into();
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let (what, result) = match &job.id {
                Some(id) => ("contact changed", mail::contacts::update_contact(&api, id, &new).await),
                None => ("contact made", mail::contacts::create_contact(&api, &new, None).await.map(|_| ())),
            };
            Out::Done { what: what.into(), result: shown(result), reload: Reload::Contacts }
        });
    }
}

/// The contacts of the main folder and of the folders next to it. A folder that fails
/// does not hide the others.
async fn everyone(api: &impl mail::MailApi) -> anyhow::Result<Vec<Contact>> {
    let mut all = mail::contacts::contacts(api, None).await?;
    let folders = mail::contacts::contact_folders(api).await.unwrap_or_else(|e| {
        tracing::warn!("contact folders not loaded: {e:#}");
        Vec::new()
    });
    for f in folders {
        match mail::contacts::contacts(api, Some(&f.id)).await {
            Ok(list) => all.extend(list),
            Err(e) => tracing::warn!("contact folder not loaded: {e:#}"),
        }
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|c| seen.insert(c.id.clone()));
    Ok(all)
}

fn kind_name(k: PhoneKind) -> &'static str {
    match k {
        PhoneKind::Business => "work",
        PhoneKind::Home => "home",
        PhoneKind::Mobile => "mobile",
    }
}

fn contact_text(c: &NewContact) -> String {
    let phone = |k: PhoneKind| {
        c.phones.iter().filter(|p| p.kind == k).map(|p| p.number.clone()).collect::<Vec<_>>().join(", ")
    };
    format!(
        "Name: {}\nGiven name: {}\nSurname: {}\nMail: {}\nMobile: {}\nWork phone: {}\nHome phone: {}\nCompany: {}\nJob title: {}\nDepartment: {}\nCategories: {}\n",
        c.display_name,
        c.given_name,
        c.surname,
        c.emails.join(", "),
        phone(PhoneKind::Mobile),
        phone(PhoneKind::Business),
        phone(PhoneKind::Home),
        c.company,
        c.job_title,
        c.department,
        c.categories.join(", "),
    )
}

fn parse_contact(text: &str) -> anyhow::Result<NewContact> {
    let mut c = NewContact::default();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let (k, v) = line.split_once(':').ok_or_else(|| anyhow::anyhow!("no colon in {line:?}"))?;
        let v = v.trim().to_owned();
        let list = |v: &str| -> Vec<String> {
            v.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
        };
        let phones = |kind: PhoneKind, v: &str| list(v).into_iter().map(move |number| Phone { kind, number });
        match k.trim().to_lowercase().as_str() {
            "name" => c.display_name = v,
            "given name" => c.given_name = v,
            "surname" => c.surname = v,
            "mail" => c.emails = list(&v),
            "mobile" => c.phones.extend(phones(PhoneKind::Mobile, &v)),
            "work phone" => c.phones.extend(phones(PhoneKind::Business, &v)),
            "home phone" => c.phones.extend(phones(PhoneKind::Home, &v)),
            "company" => c.company = v,
            "job title" => c.job_title = v,
            "department" => c.department = v,
            "categories" => c.categories = list(&v),
            other => anyhow::bail!("unknown line {other:?}"),
        }
    }
    for e in &c.emails {
        if mail::bare_address(e).is_none() {
            anyhow::bail!("not a mail address: {e}");
        }
    }
    if c.display_name.is_empty() {
        // like the app: the name from the parts, else the address
        let parts = format!("{} {}", c.given_name, c.surname).trim().to_owned();
        c.display_name = if parts.is_empty() { c.emails.first().cloned().unwrap_or_default() } else { parts };
    }
    if c.display_name.is_empty() {
        anyhow::bail!("a contact needs a name or a mail address");
    }
    Ok(c)
}

fn demo_contacts() -> Vec<Contact> {
    let make = |id: &str, name: &str, mail: &str, company: &str| Contact {
        id: id.into(),
        display_name: name.into(),
        emails: vec![mail.into()],
        company: company.into(),
        phones: vec![Phone { kind: PhoneKind::Mobile, number: "+32 470 00 00 00".into() }],
        ..Contact::default()
    };
    vec![
        make("p1", "Anna Peeters", "anna@example.com", "Example NV"),
        make("p2", "Lena Vos", "lena@example.org", "Vos & Co"),
        make("p3", "Tom Jansen", "tom@example.net", ""),
    ]
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let [left, right] = Layout::horizontal([Constraint::Percentage(45), Constraint::Min(20)]).areas(area);
    let p = &app.people;
    let title = if p.typing || !p.filter.is_empty() {
        format!("people: {}{}", p.filter, if p.typing { "▏" } else { "" })
    } else if p.loading {
        "people (loading)".to_owned()
    } else {
        format!("people ({})", p.all.len())
    };
    let faces = &app.faces;
    let items: Vec<ListItem> = p
        .shown()
        .iter()
        .map(|c| {
            let presence = c.emails.first().and_then(|a| faces.presence.get(&a.to_lowercase())).and_then(|(p, _)| p.as_ref());
            let dot = match presence {
                Some(p) => Span::styled("● ", Style::default().fg(crate::faces::dot_color(p))),
                None => Span::raw("  "),
            };
            ListItem::new(Line::from(vec![
                dot,
                Span::styled(text::one_line(&c.display_name), Style::default().fg(STRONG)),
                Span::styled(
                    format!("  {}", c.emails.first().map(String::as_str).unwrap_or("")),
                    Style::default().fg(DIM),
                ),
            ]))
        })
        .collect();
    if items.is_empty() {
        let hint = if p.loading { "loading…" } else { "nobody here (c makes one)" };
        f.render_widget(Paragraph::new(Line::styled(hint, Style::default().fg(DIM))).block(pane(&title, true)), left);
    } else {
        let list = List::new(items).block(pane(&title, true)).highlight_style(Style::default().bg(SELECTED));
        f.render_stateful_widget(list, left, &mut app.people.state);
    }
    let block = pane("contact", false);
    let inner = block.inner(right);
    f.render_widget(block, right);
    let Some(c) = app.people.selected() else { return };
    let addr = c.emails.first().cloned().unwrap_or_default();
    card(f, app, inner, &addr, &c.display_name, Some(c));
}

/// The card of a person: photo, presence and what the contact has (or only the name and
/// address when there is no contact). Also used by the address book.
pub(crate) fn card(f: &mut Frame, app: &App, inner: Rect, addr: &str, name: &str, contact: Option<&Contact>) {
    let key = addr.trim().to_lowercase();
    let mut lines = Vec::new();
    if let Some((Some(p), _)) = app.faces.presence.get(&key) {
        let mut what = crate::faces::presence_word(p).to_owned();
        if p.out_of_office {
            what.push_str(", out of office");
        }
        lines.push(Line::from(vec![
            Span::styled("● ", Style::default().fg(crate::faces::dot_color(p))),
            Span::styled(what, Style::default().fg(crate::faces::dot_color(p))),
        ]));
    }
    match contact {
        Some(c) => lines.extend(detail_lines(c)),
        None => {
            let shown = if name.trim().is_empty() { addr } else { name };
            lines.push(Line::styled(text::one_line(shown), Style::default().fg(STRONG).add_modifier(Modifier::BOLD)));
            lines.push(Line::from(vec![
                Span::styled(format!("{:<11}", "mail"), Style::default().fg(DIM)),
                Span::styled(text::one_line(addr), Style::default().fg(ACCENT)),
            ]));
            lines.push(Line::raw(""));
            lines.push(Line::styled("not in your contacts, only seen in mail", Style::default().fg(DIM)));
        }
    }
    // the photo left on top, the details next to it
    let photo = match app.faces.photos.get(&key) {
        Some(crate::faces::Photo::Shown(p)) => Some(p),
        _ => None,
    };
    let text_area = match photo {
        Some(p) if inner.width > crate::faces::PHOTO_W + 20 && inner.height > crate::faces::PHOTO_H => {
            let r = Rect::new(inner.x, inner.y, crate::faces::PHOTO_W, crate::faces::PHOTO_H);
            f.render_widget(ratatui_image::Image::new(p), r);
            let gap = crate::faces::PHOTO_W + 2;
            Rect::new(inner.x + gap, inner.y, inner.width - gap, inner.height)
        }
        _ => inner,
    };
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), text_area);
}

/// The contact with this address, when the contacts are loaded.
pub(crate) fn contact_of<'a>(all: &'a [Contact], addr: &str) -> Option<&'a Contact> {
    all.iter().find(|c| c.emails.iter().any(|e| e.eq_ignore_ascii_case(addr.trim())))
}

fn detail_lines(c: &Contact) -> Vec<Line<'static>> {
    let label = |k: &str| Span::styled(format!("{k:<11}"), Style::default().fg(DIM));
    let mut out = vec![Line::styled(
        text::one_line(&c.display_name),
        Style::default().fg(STRONG).add_modifier(Modifier::BOLD),
    )];
    for e in &c.emails {
        out.push(Line::from(vec![label("mail"), Span::styled(e.clone(), Style::default().fg(ACCENT))]));
    }
    for p in &c.phones {
        out.push(Line::from(vec![label(kind_name(p.kind)), Span::raw(p.number.clone())]));
    }
    for (k, v) in [("company", &c.company), ("job", &c.job_title), ("department", &c.department)] {
        if !v.trim().is_empty() {
            out.push(Line::from(vec![label(k), Span::raw(text::one_line(v))]));
        }
    }
    out
}

/// keys at the bottom of the contacts
pub const KEYS: &[Hint] = &[
    ("j/k", "move", None),
    ("/", "filter", Some(KeyCode::Char('/'))),
    ("c", "new", Some(KeyCode::Char('c'))),
    ("e", "change", Some(KeyCode::Char('e'))),
    ("d", "delete", Some(KeyCode::Char('d'))),
    ("w", "write a mail", Some(KeyCode::Char('w'))),
    ("esc", "mail", Some(KeyCode::Esc)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_goes_to_text_and_back() {
        let c = NewContact {
            display_name: "Anna Peeters".into(),
            emails: vec!["anna@example.com".into(), "a@b.be".into()],
            phones: vec![Phone { kind: PhoneKind::Mobile, number: "0470".into() }],
            company: "X".into(),
            ..NewContact::default()
        };
        assert_eq!(parse_contact(&contact_text(&c)).unwrap(), c);
    }

    #[test]
    fn the_name_comes_from_the_parts_or_the_address() {
        let c = parse_contact("Given name: Jan\nSurname: Smit\n").unwrap();
        assert_eq!(c.display_name, "Jan Smit");
        let c = parse_contact("Mail: x@y.com\n").unwrap();
        assert_eq!(c.display_name, "x@y.com");
        assert!(parse_contact("Mail: nope\n").is_err());
        assert!(parse_contact("Company: X\n").is_err());
    }
}
