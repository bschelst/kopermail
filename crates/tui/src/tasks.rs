// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! To Do (T): the lists left, the tasks of the selected list right. a adds a task,
//! L a list, space or x marks it done, i important, d deletes.

use mail::todo::{ListKind, Route, Task, TaskList};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use crate::accounts::Feature;
use crate::app::{App, InputFor, Overlay, Then, View};
use crate::jobs::{Out, Reload, shown};
use crate::text;
use crate::ui::{ACCENT, DIM, Hint, SELECTED, STRONG, pane};

#[derive(Default)]
pub struct Tasks {
    pub lists: Vec<TaskList>,
    pub route: Route,
    pub list_state: ListState,
    pub tasks: Vec<Task>,
    pub task_state: ListState,
    /// true: the keys go to the tasks, false: to the lists
    pub in_tasks: bool,
    pub loading: bool,
    pub loaded: bool,
}

impl Tasks {
    fn list_id(&self) -> Option<String> {
        self.list_state.selected().and_then(|i| self.lists.get(i)).map(|l| l.id.clone())
    }

    fn task(&self) -> Option<&Task> {
        self.task_state.selected().and_then(|i| self.tasks.get(i))
    }
}

impl App {
    pub fn open_tasks(&mut self) {
        if !self.allowed(Feature::Tasks) {
            return;
        }
        self.view = View::Tasks;
        if !self.tasks.loaded {
            self.load_tasks();
        }
    }

    /// The lists, and after them the tasks of the selected list.
    pub fn load_tasks(&mut self) {
        if self.demo {
            if !self.tasks.loaded {
                let (lists, tasks) = demo_tasks();
                self.tasks.lists = lists;
                self.tasks.tasks = tasks;
                self.tasks.loaded = true;
                self.tasks.list_state.select(Some(0));
                self.tasks.task_state.select(Some(0));
            }
            return;
        }
        self.tasks.loading = self.run(|api| async move { Out::Lists(shown(mail::todo::lists(&api).await)) });
    }

    pub fn got_lists(&mut self, result: Result<(Vec<TaskList>, Route), String>) {
        self.tasks.loading = false;
        match result {
            Ok((lists, route)) => {
                let keep = self.tasks.list_id();
                self.tasks.route = route;
                self.tasks.lists = lists;
                self.tasks.loaded = true;
                let at = keep
                    .and_then(|id| self.tasks.lists.iter().position(|l| l.id == id))
                    .or((!self.tasks.lists.is_empty()).then_some(0));
                self.tasks.list_state.select(at);
                self.load_list();
            }
            Err(e) => self.status = format!("To Do not loaded: {}", text::one_line(&e)),
        }
    }

    /// the tasks of the selected list
    fn load_list(&mut self) {
        let Some(list) = self.tasks.list_id() else {
            self.tasks.tasks.clear();
            return;
        };
        if self.demo {
            return;
        }
        let route = self.tasks.route;
        self.tasks.loading = self.run(move |api| async move {
            let result = shown(mail::todo::tasks(&api, route, &list).await);
            Out::Tasks { list, result }
        });
    }

    pub fn got_tasks(&mut self, list: &str, result: Result<Vec<Task>, String>) {
        if self.tasks.list_id().as_deref() != Some(list) {
            return;
        }
        self.tasks.loading = false;
        match result {
            Ok(mut tasks) => {
                // open ones first, the important ones on top
                tasks.sort_by_key(|t| (t.done, !t.important, std::cmp::Reverse(t.created)));
                let keep = self.tasks.task().map(|t| t.id.clone());
                self.tasks.tasks = tasks;
                let at = keep
                    .and_then(|id| self.tasks.tasks.iter().position(|t| t.id == id))
                    .or((!self.tasks.tasks.is_empty()).then_some(0));
                self.tasks.task_state.select(at);
            }
            Err(e) => self.status = format!("tasks not loaded: {}", text::one_line(&e)),
        }
    }

    pub fn tasks_key(&mut self, code: KeyCode) {
        if self.tasks.in_tasks {
            if let Some(i) = crate::keys::moved(code, self.tasks.task_state.selected(), self.tasks.tasks.len()) {
                self.tasks.task_state.select(Some(i));
                return;
            }
        } else if let Some(i) = crate::keys::moved(code, self.tasks.list_state.selected(), self.tasks.lists.len()) {
            if self.tasks.list_state.selected() != Some(i) {
                self.tasks.list_state.select(Some(i));
                self.tasks.tasks.clear();
                self.tasks.task_state.select(None);
                self.load_list();
            }
            return;
        }
        match code {
            KeyCode::Esc if self.tasks.in_tasks => self.tasks.in_tasks = false,
            KeyCode::Esc | KeyCode::Char('q') => self.view = View::Mail,
            KeyCode::Tab | KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') if !self.tasks.in_tasks => {
                self.tasks.in_tasks = true;
            }
            KeyCode::Tab | KeyCode::Left | KeyCode::Char('h') => self.tasks.in_tasks = false,
            KeyCode::Char('s') => self.load_tasks(),
            KeyCode::Char('a') | KeyCode::Char('c') => {
                if self.tasks.list_id().is_none() {
                    self.status = "no list to add to".into();
                    return;
                }
                self.status = "the new task, enter keeps it, esc stops".into();
                self.overlay = Some(Overlay::Input { purpose: InputFor::NewTask, text: String::new() });
            }
            KeyCode::Char('L') => {
                self.status = "name of the new list, enter keeps it, esc stops".into();
                self.overlay = Some(Overlay::Input { purpose: InputFor::NewList, text: String::new() });
            }
            KeyCode::Char(' ') | KeyCode::Char('x') if self.tasks.in_tasks => self.task_change(true),
            KeyCode::Char('i') if self.tasks.in_tasks => self.task_change(false),
            KeyCode::Char('d') if self.tasks.in_tasks => {
                let (Some(list), Some(t)) = (self.tasks.list_id(), self.tasks.task()) else { return };
                let question = format!("Delete the task \"{}\"?", text::one_line(&t.title));
                self.overlay = Some(Overlay::Ask { question, then: Then::DeleteTask { list, id: t.id.clone() } });
            }
            _ => {}
        }
    }

    /// done (true) or important (false) turned around, here at once and on the server
    fn task_change(&mut self, done: bool) {
        let Some(list) = self.tasks.list_id() else { return };
        let Some(i) = self.tasks.task_state.selected() else { return };
        let Some(t) = self.tasks.tasks.get_mut(i) else { return };
        let (id, on) = if done {
            t.done = !t.done;
            (t.id.clone(), t.done)
        } else {
            t.important = !t.important;
            (t.id.clone(), t.important)
        };
        let what = match (done, on) {
            (true, true) => "done",
            (true, false) => "open again",
            (false, true) => "important",
            (false, false) => "not important",
        };
        if self.demo {
            self.status = format!("demo: {what}, only here");
            return;
        }
        let route = self.tasks.route;
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = if done {
                mail::todo::set_done(&api, route, &list, &id, on).await
            } else {
                mail::todo::set_important(&api, route, &list, &id, on).await
            };
            Out::Done { what: what.into(), result: shown(result), reload: Reload::Tasks }
        });
    }

    pub fn add_task(&mut self, title: String) {
        let Some(list) = self.tasks.list_id() else { return };
        if self.demo {
            self.tasks.tasks.insert(
                0,
                Task { id: format!("demo-{}", self.tasks.tasks.len()), title, done: false, important: false, due: None, created: 0 },
            );
            self.tasks.task_state.select(Some(0));
            self.status = "demo: added, only here".into();
            return;
        }
        let route = self.tasks.route;
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::todo::add(&api, route, &list, &title, None).await.map(|_| ()));
            Out::Done { what: "task added".into(), result, reload: Reload::Tasks }
        });
    }

    pub fn add_list(&mut self, name: String) {
        if self.demo {
            self.tasks.lists.push(TaskList { id: format!("demo-l{}", self.tasks.lists.len()), name, kind: ListKind::Own, shared: false });
            self.status = "demo: list made, only here".into();
            return;
        }
        let route = self.tasks.route;
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::todo::add_list(&api, route, &name).await.map(|_| ()));
            Out::Done { what: "list made".into(), result, reload: Reload::Tasks }
        });
    }

    pub fn delete_task(&mut self, list: String, id: String) {
        if self.demo {
            self.tasks.tasks.retain(|t| t.id != id);
            self.status = "demo: deleted, only here".into();
            return;
        }
        let route = self.tasks.route;
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::todo::delete(&api, route, &list, &id).await);
            Out::Done { what: "task deleted".into(), result, reload: Reload::Tasks }
        });
    }
}

fn demo_tasks() -> (Vec<TaskList>, Vec<Task>) {
    let lists = vec![
        TaskList { id: "l1".into(), name: "Tasks".into(), kind: ListKind::Tasks, shared: false },
        TaskList { id: "l2".into(), name: "Shopping".into(), kind: ListKind::Own, shared: false },
    ];
    let task = |id: &str, title: &str, done: bool, important: bool| Task {
        id: id.into(),
        title: title.into(),
        done,
        important,
        due: None,
        created: 0,
    };
    let tasks = vec![
        task("t1", "Send the Q1 budget to Lena", false, true),
        task("t2", "Book the room for the standup", false, false),
        task("t3", "Renew the parking card", true, false),
    ];
    (lists, tasks)
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let [left, right] = Layout::horizontal([Constraint::Percentage(30), Constraint::Min(20)]).areas(area);
    let t = &app.tasks;
    let lists: Vec<ListItem> = t.lists.iter().map(|l| ListItem::new(text::one_line(&l.name))).collect();
    let list_title = if t.loading { "lists (loading)" } else { "lists" };
    let list = List::new(lists)
        .block(pane(list_title, !t.in_tasks))
        .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
    f.render_stateful_widget(list, left, &mut app.tasks.list_state);

    let t = &app.tasks;
    let title = t.list_state.selected().and_then(|i| t.lists.get(i)).map_or("tasks".to_owned(), |l| text::one_line(&l.name));
    if t.tasks.is_empty() {
        let hint = if t.loading { "loading…" } else { "no tasks (a adds one)" };
        f.render_widget(Paragraph::new(Line::styled(hint, Style::default().fg(DIM))).block(pane(&title, t.in_tasks)), right);
        return;
    }
    let items: Vec<ListItem> = t
        .tasks
        .iter()
        .map(|task| {
            let check = if task.done { "[x] " } else { "[ ] " };
            let star = if task.important { "★ " } else { "  " };
            let style = if task.done {
                Style::default().fg(DIM).add_modifier(Modifier::CROSSED_OUT)
            } else {
                Style::default().fg(STRONG)
            };
            let due = task.due.map(|d| format!("  {}", d.format("%a %-d %b"))).unwrap_or_default();
            ListItem::new(Line::from(vec![
                Span::styled(check, Style::default().fg(ACCENT)),
                Span::styled(star, Style::default().fg(ACCENT)),
                Span::styled(text::one_line(&task.title), style),
                Span::styled(due, Style::default().fg(DIM)),
            ]))
        })
        .collect();
    let block = pane(&title, t.in_tasks);
    let list = List::new(items).block(block).highlight_style(Style::default().bg(SELECTED));
    f.render_stateful_widget(list, right, &mut app.tasks.task_state);
}

/// keys at the bottom of To Do
pub const KEYS: &[Hint] = &[
    ("j/k", "move", None),
    ("tab", "lists/tasks", Some(KeyCode::Tab)),
    ("a", "add", Some(KeyCode::Char('a'))),
    ("x", "done", Some(KeyCode::Char('x'))),
    ("i", "important", Some(KeyCode::Char('i'))),
    ("d", "delete", Some(KeyCode::Char('d'))),
    ("L", "new list", Some(KeyCode::Char('L'))),
    ("esc", "mail", Some(KeyCode::Esc)),
];
