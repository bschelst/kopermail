// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Microsoft To Do in the app, like to do on the web: important and planned over all
//! lists, the lists with their count, a line to add a task, a circle to tick it off, a
//! star. The state and the loading; how it looks is in todo_view.rs. Through graph, or
//! the outlook task api when graph says no.

use lang::tr;
use std::collections::HashMap;

use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use gpui_kit::component::calendar::Date;
use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use mail::todo::{ListKind, Route, Task, TaskList};

use crate::account_pick::Page;
use crate::state::Shell;

pub(crate) const TODO_WEB: &str = "https://to-do.office.com/tasks/";
pub(crate) const TODO_WEB_PERSONAL: &str = "https://to-do.live.com/tasks/";
/// at most this many flagged mails in "Flagged mail"
const MAX_FLAGGED: u32 = 500;
/// at most this many lists get their tasks loaded (each list is a request)
const MAX_LISTS_LOADED: usize = 40;
/// how long after a lost call the second try comes: outlook loads again in that time
const TODO_RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(4);

/// What the page says when to do did not load: plain words for the session troubles
/// (no graph token, outlook still loading), else the error itself, cut short.
pub(crate) fn todo_error_text(raw: &str) -> String {
    if ["no graph token", "did not finish loading", "the token is over"]
        .iter()
        .any(|m| raw.contains(m))
    {
        return tr!("Your tasks could not be loaded right now. Try Refresh in a minute.").into();
    }
    raw.chars().take(200).collect()
}

/// The lists and tasks of an account, kept in its encrypted store: to do shows at
/// once on the next open, the server is asked again behind it.
#[derive(serde::Serialize, serde::Deserialize)]
struct TodoCache {
    lists: Vec<TaskList>,
    tasks: HashMap<String, Vec<Task>>,
    route: Route,
}

fn cache_key(acct: &str) -> String {
    format!("todo:{acct}")
}

/// What the right side shows: one list, or a view over all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoSel {
    Important,
    Planned,
    /// the flagged mails of the local store (the outlook route has no such list)
    Flagged,
    List(String),
}

#[derive(Default)]
pub struct TodoState {
    pub lists: Vec<TaskList>,
    /// the tasks per list id
    pub tasks: HashMap<String, Vec<Task>>,
    pub sel: Option<TodoSel>,
    pub loading: bool,
    pub error: Option<String>,
    /// graph and outlook both said no: the page shows the way to the web
    pub unavailable: bool,
    /// the account picked in the header, None: the open one
    pub account: Option<String>,
    /// the account the lists are of
    pub shown: Option<String>,
    pub input: Option<Entity<InputState>>,
    pub input_sub: Option<Subscription>,
    /// the done tasks unfolded
    pub show_done: bool,
    /// graph or the outlook task api, whichever gave the lists
    pub route: Route,
    /// the flagged mails of the shown account, from its store
    pub flagged: Vec<outlook_core::MessageSummary>,
    /// the due day of a task still to add
    pub due_new: Option<Entity<DatePickerState>>,
    /// "Pick a date" of a task in the list: the picker shows in that row
    pub due_row: Option<Entity<DatePickerState>>,
    pub due_task: Option<String>,
    pub due_subs: Vec<Subscription>,
}

impl TodoState {
    pub(crate) fn open_list(&self) -> Option<&TaskList> {
        match &self.sel {
            Some(TodoSel::List(id)) => self.lists.iter().find(|l| &l.id == id),
            _ => None,
        }
    }

    /// The list a task is in.
    fn list_of(&self, task: &str) -> Option<String> {
        self.tasks
            .iter()
            .find(|(_, l)| l.iter().any(|t| t.id == task))
            .map(|(id, _)| id.clone())
    }

    /// The tasks on screen, sorted like to do (with its settings).
    pub(crate) fn shown_tasks(&self, set: &settings::Todo) -> Vec<Task> {
        let all = || self.tasks.values().flatten().cloned();
        let mut out: Vec<Task> = match &self.sel {
            Some(TodoSel::List(id)) => self.tasks.get(id).cloned().unwrap_or_default(),
            Some(TodoSel::Important) => all().filter(|t| t.important && !t.done).collect(),
            Some(TodoSel::Planned) => all().filter(|t| t.due.is_some() && !t.done).collect(),
            Some(TodoSel::Flagged) | None => Vec::new(),
        };
        mail::todo::sort_tasks_with(&mut out, set.starred_on_top, set.new_on_top);
        out
    }

    /// How many open tasks a view has, for the number in the list on the left.
    pub(crate) fn count(&self, sel: &TodoSel) -> usize {
        let open = self.tasks.values().flatten().filter(|t| !t.done);
        match sel {
            TodoSel::Important => open.filter(|t| t.important).count(),
            TodoSel::Planned => open.filter(|t| t.due.is_some()).count(),
            TodoSel::Flagged => self.flagged.len(),
            TodoSel::List(id) => self
                .tasks
                .get(id)
                .map_or(0, |ts| ts.iter().filter(|t| !t.done).count()),
        }
    }
}

impl Shell {
    pub fn open_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = crate::state::View::Todo;
        if self.todo.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Add a task")));
            self.todo.input_sub =
                Some(
                    cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
                        if matches!(ev, InputEvent::PressEnter { .. }) {
                            this.add_todo(window, cx);
                        }
                    }),
                );
            self.todo.input = Some(input);
        }
        if self.todo.due_new.is_none() {
            let new = cx.new(|cx| DatePickerState::new(window, cx));
            let row = cx.new(|cx| DatePickerState::new(window, cx));
            // a day picked for a task in the list goes to the server right away
            let sub = cx.subscribe_in(&row, window, |this, _, ev: &DatePickerEvent, _, cx| {
                let DatePickerEvent::Change(v) = ev;
                if let (Some(id), Some(day)) = (this.todo.due_task.take(), v.start()) {
                    this.change_todo(id, None, None, Some(Some(day.date())), cx);
                }
            });
            self.todo.due_subs = vec![sub];
            self.todo.due_new = Some(new);
            self.todo.due_row = Some(row);
        }
        // the demo has no server: made-up tasks
        if self.demo {
            crate::demo_todo::fill(self);
            cx.notify();
            return;
        }
        let want = self.shown_account(Page::Todo, self.todo.account.as_deref());
        if (self.todo.lists.is_empty() || self.todo.shown != want)
            && !self.todo.loading
            && !self.todo.unavailable
        {
            self.load_todo(cx);
        }
        cx.notify();
    }

    /// The store of an account, open or in the background.
    pub(crate) fn store_of(
        &self,
        acct: &str,
    ) -> Option<std::sync::Arc<std::sync::Mutex<store::Store>>> {
        if acct == self.active_id {
            return Some(self.store.clone());
        }
        self.others
            .iter()
            .find(|o| o.id == acct)
            .map(|o| o.store.clone())
    }

    /// The cached lists of the shown account on screen, before the server answers.
    fn read_todo_cache(&mut self, acct: &str) {
        let Some(store) = self.store_of(acct) else {
            return;
        };
        let blob = match store.lock() {
            Ok(st) => st.get_kv(&cache_key(acct)),
            Err(_) => return,
        };
        let cache = match blob {
            Ok(Some((b, _))) => serde_json::from_slice::<TodoCache>(&b).ok(),
            Ok(None) => None,
            Err(e) => {
                tracing::debug!("to do cache not read: {e}");
                None
            }
        };
        if let Some(c) = cache {
            self.todo.lists = c.lists;
            self.todo.tasks = c.tasks;
            self.todo.route = c.route;
        }
    }

    /// The flagged mails of an account out of its store (no server, they are synced).
    fn read_flagged(&mut self, acct: &str) {
        let list = self
            .store_of(acct)
            .and_then(|st| st.lock().ok().map(|st| st.flagged(MAX_FLAGGED)));
        match list {
            Some(Ok(l)) => self.todo.flagged = l,
            Some(Err(e)) => tracing::debug!("flagged mails not read: {e}"),
            None => {}
        }
    }

    /// Tick off a flagged mail: its flag is complete, like to do does it.
    pub(crate) fn complete_flagged(&mut self, id: String, cx: &mut Context<Self>) {
        let Some((acct, h)) = self.todo_handle() else {
            return;
        };
        self.todo.flagged.retain(|m| m.id != id);
        let cleared = self
            .store_of(&acct)
            .and_then(|st| st.lock().ok().map(|mut st| st.set_flagged(&id, false)));
        if let Some(Err(e)) = cleared {
            tracing::debug!("flag not cleared in the store: {e}");
        }
        cx.notify();
        let mail = id.clone();
        let task = self
            .rt
            .spawn(async move { mail::set_flag(&h, &id, mail::FlagState::Complete).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                let failed = match out {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(format!("{e:#}")),
                    Err(e) => Some(e.to_string()),
                };
                if let Some(e) = failed {
                    s.notice = Some(tr!("Flag not completed: {e}", e = e));
                } else {
                    s.hits_follow(&acct, &[crate::pending::Change::new(&mail, store::PendingOp::Flag(false))]);
                }
                s.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Keep what is on screen for the next open. Best effort, a failure costs a wait.
    fn save_todo_cache(&self) {
        let Some(acct) = self.todo.shown.clone() else {
            return;
        };
        let Some(store) = self.store_of(&acct) else {
            return;
        };
        let cache = TodoCache {
            lists: self.todo.lists.clone(),
            tasks: self.todo.tasks.clone(),
            route: self.todo.route,
        };
        let out = serde_json::to_vec(&cache)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                let now = chrono::Utc::now().timestamp();
                store
                    .lock()
                    .map_err(|_| "store busy".to_owned())?
                    .put_kv(&cache_key(&acct), &b, now)
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = out {
            tracing::debug!("to do cache not written: {e}");
        }
    }

    pub(crate) fn todo_handle(&self) -> Option<(String, session::SessionHandle)> {
        let acct = self.shown_account(Page::Todo, self.todo.account.as_deref())?;
        let h = self.handle_for(&acct)?;
        Some((acct, h))
    }

    /// The session of the account the lists on screen are of. A change goes there, also
    /// when an other account was opened and its lists are not loaded yet.
    fn todo_shown_handle(&self) -> Option<(String, session::SessionHandle)> {
        let acct = self.todo.shown.clone()?;
        let h = self.handle_for(&acct)?;
        Some((acct, h))
    }

    /// Are the lists on screen still the ones of this account?
    fn todo_shows(&self, acct: &str) -> bool {
        self.todo.shown.as_deref() == Some(acct)
    }

    /// The lists and the tasks of all of them (for the counts and the views).
    pub(crate) fn load_todo(&mut self, cx: &mut Context<Self>) {
        self.load_todo_try(false, cx);
    }

    /// `again`: the second try after the session loaded outlook again for a new token.
    fn load_todo_try(&mut self, again: bool, cx: &mut Context<Self>) {
        let Some((acct, h)) = self.todo_handle() else {
            // an account that has To Do but is not signed in is no "needs a account"
            self.todo.error = Some(
                match self.shown_account(Page::Todo, self.todo.account.as_deref()) {
                    Some(a) => tr!("Sign in to {a} to see your tasks", a = self.account_name(&a)),
                    None => Page::Todo.needs().into(),
                },
            );
            return;
        };
        // another account: its own lists, nothing of the one before
        if self.todo.shown.as_deref() != Some(acct.as_str()) {
            self.todo.lists.clear();
            self.todo.tasks.clear();
            self.todo.sel = None;
            // what was there last time, at once; the server below brings it up to date
            self.read_todo_cache(&acct);
            if let Some(l) = self
                .todo
                .lists
                .iter()
                .find(|l| l.kind == ListKind::Tasks)
                .or(self.todo.lists.first())
            {
                self.todo.sel = Some(TodoSel::List(l.id.clone()));
            }
        }
        self.read_flagged(&acct);
        self.todo.shown = Some(acct.clone());
        self.todo.loading = true;
        self.todo.error = None;
        self.todo.unavailable = false;
        let task = self.rt.spawn(async move {
            let (lists, route) = mail::todo::lists(&h).await?;
            let mut tasks = HashMap::new();
            for l in lists.iter().take(MAX_LISTS_LOADED) {
                match mail::todo::tasks(&h, route, &l.id).await {
                    Ok(ts) => {
                        tasks.insert(l.id.clone(), ts);
                    }
                    // one list that fails (a shared one gone) does not hide the rest
                    Err(e) => tracing::warn!("to do list not loaded: {e:#}"),
                }
            }
            anyhow::Ok((lists, route, tasks))
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                // an other account is shown by now, that one has its own answer to come
                if !s.todo_shows(&acct) {
                    return;
                }
                s.todo.loading = false;
                match out {
                    Ok(Ok((lists, route, tasks))) => {
                        s.todo.route = route;
                        let still = match &s.todo.sel {
                            Some(TodoSel::List(id)) => lists.iter().any(|l| &l.id == id),
                            Some(_) => true,
                            None => false,
                        };
                        if !still {
                            // like to do: the built in tasks list first
                            s.todo.sel = lists
                                .iter()
                                .find(|l| l.kind == ListKind::Tasks)
                                .or(lists.first())
                                .map(|l| TodoSel::List(l.id.clone()));
                        }
                        s.todo.lists = lists;
                        s.todo.tasks = tasks;
                        s.save_todo_cache();
                    }
                    // the token was over and outlook loads again in the session: the
                    // call got lost in that reload, so once more when it is back
                    Ok(Err(e)) if !again && crate::session_lost::session_reloading(&e) => {
                        tracing::info!("to do: the session loads again, trying once more: {e:#}");
                        s.todo.loading = true;
                        s.retry_todo(acct, cx);
                    }
                    Ok(Err(e)) => s.todo_failed(e),
                    Err(e) => s.todo.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The second try a little later, only when the same account is still shown.
    fn retry_todo(&mut self, acct: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TODO_RETRY_AFTER).await;
            let _ = this.update(cx, |s, cx| {
                if s.todo.shown.as_deref() == Some(acct.as_str()) {
                    s.load_todo_try(true, cx);
                } else {
                    s.todo.loading = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn todo_failed(&mut self, e: anyhow::Error) {
        if e.downcast_ref::<mail::todo::TodoUnavailable>().is_some() {
            self.todo.unavailable = true;
        } else {
            tracing::warn!("to do: {e:#}");
            self.todo.error = Some(todo_error_text(&format!("{e:#}")));
        }
    }

    pub(crate) fn pick_todo(&mut self, sel: TodoSel, cx: &mut Context<Self>) {
        self.todo.sel = Some(sel);
        self.todo.show_done = false;
        cx.notify();
    }

    /// A new task: in the open list, or in "Tasks" from a view (important: with a star,
    /// like to do does).
    pub(crate) fn add_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.todo.input.clone() else {
            return;
        };
        let title = input.read(cx).value().trim().to_owned();
        if title.is_empty() {
            return;
        }
        let list = match &self.todo.sel {
            Some(TodoSel::List(id)) => Some(id.clone()),
            _ => self
                .todo
                .lists
                .iter()
                .find(|l| l.kind == ListKind::Tasks)
                .map(|l| l.id.clone()),
        };
        let star = self.todo.sel == Some(TodoSel::Important);
        let (Some(list), Some((acct, h))) = (list, self.todo_shown_handle()) else {
            self.notice = Some(tr!("Sign in to that account first").into());
            return;
        };
        input.update(cx, |s, cx| s.set_value("", window, cx));
        // the picked day goes with it, the picker is empty again for the next one
        let due = self.todo.due_new.clone().and_then(|d| {
            let day = match d.read(cx).date() {
                Date::Single(day) => day,
                _ => None,
            };
            d.update(cx, |s, cx| s.set_date(Date::Single(None), window, cx));
            day
        });
        let route = self.todo.route;
        let into = list.clone();
        let task = self.rt.spawn(async move {
            let t = mail::todo::add(&h, route, &list, &title, due).await?;
            if let (true, Some(t)) = (star, &t) {
                mail::todo::set_important(&h, route, &list, &t.id, true).await?;
            }
            // the list as the server has it now, with the new task in it
            mail::todo::tasks(&h, route, &list).await
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                match out {
                    // added, but an other account is shown now
                    Ok(Ok(_)) if !s.todo_shows(&acct) => {}
                    Ok(Ok(list)) => {
                        s.todo.tasks.insert(into, list);
                        s.save_todo_cache();
                    }
                    Ok(Err(e)) => {
                        tracing::warn!("to do: task not added: {e:#}");
                        s.notice = Some(tr!("Task not added: {e}", e = format!("{:#}", e)));
                    }
                    Err(e) => {
                        tracing::warn!("to do: task not added: {e}");
                        s.notice = Some(tr!("Task not added: {e}", e = e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Done or not, important or not: at once on screen, back when the server says no.
    pub(crate) fn change_todo(
        &mut self,
        id: String,
        done: Option<bool>,
        star: Option<bool>,
        due: Option<Option<chrono::NaiveDate>>,
        cx: &mut Context<Self>,
    ) {
        let (Some(list), Some((acct, h))) = (self.todo.list_of(&id), self.todo_shown_handle()) else {
            return;
        };
        let route = self.todo.route;
        let Some(t) = self
            .todo
            .tasks
            .get_mut(&list)
            .and_then(|ts| ts.iter_mut().find(|t| t.id == id))
        else {
            return;
        };
        let before = t.clone();
        if let Some(d) = done {
            t.done = d;
        }
        if let Some(i) = star {
            t.important = i;
        }
        if let Some(d) = due {
            t.due = d;
        }
        cx.notify();
        let back = list.clone();
        let task = self.rt.spawn(async move {
            if let Some(d) = done {
                mail::todo::set_done(&h, route, &list, &id, d).await?;
            }
            if let Some(i) = star {
                mail::todo::set_important(&h, route, &list, &id, i).await?;
            }
            if let Some(d) = due {
                mail::todo::set_due(&h, route, &list, &id, d).await?;
            }
            anyhow::Ok(())
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                let failed = match out {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(format!("{e:#}")),
                    Err(e) => Some(e.to_string()),
                };
                if failed.is_none() && s.todo_shows(&acct) {
                    s.save_todo_cache();
                }
                if let Some(e) = failed {
                    if s.todo_shows(&acct)
                        && let Some(t) = s
                        .todo
                        .tasks
                        .get_mut(&back)
                        .and_then(|ts| ts.iter_mut().find(|t| t.id == before.id))
                    {
                        *t = before;
                    }
                    tracing::warn!("to do: task not changed: {e}");
                    s.notice = Some(tr!("Task not changed: {e}", e = e));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Delete, first asked when the setting says so (like to do).
    pub(crate) fn ask_delete_todo(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.settings.todo.confirm_delete {
            self.delete_todo(id, cx);
            return;
        }
        let title = self
            .todo
            .tasks
            .values()
            .flatten()
            .find(|t| t.id == id)
            .map(|t| t.title.chars().take(80).collect::<String>())
            .unwrap_or_default();
        self.ask(
            tr!("Delete task"),
            tr!("\"{title}\" will be deleted for good.", title = title),
            tr!("Delete"),
            true,
            move |s, cx| s.delete_todo(id, cx),
            cx,
        );
    }

    pub(crate) fn delete_todo(&mut self, id: String, cx: &mut Context<Self>) {
        let (Some(list), Some((acct, h))) = (self.todo.list_of(&id), self.todo_shown_handle()) else {
            return;
        };
        let route = self.todo.route;
        if let Some(ts) = self.todo.tasks.get_mut(&list) {
            ts.retain(|t| t.id != id);
        }
        cx.notify();
        let task = self
            .rt
            .spawn(async move { mail::todo::delete(&h, route, &list, &id).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |s, cx| {
                let failed = match out {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(format!("{e:#}")),
                    Err(e) => Some(e.to_string()),
                };
                if failed.is_none() && s.todo_shows(&acct) {
                    s.save_todo_cache();
                }
                // not removed after all: everything again from the server
                if let Some(e) = failed {
                    tracing::warn!("to do: task not deleted: {e}");
                    s.notice = Some(tr!("Task not deleted: {e}", e = e));
                    if s.todo_shows(&acct) {
                        s.load_todo(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "New list": asks the name, makes it, opens it.
    pub(crate) fn new_todo_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_text(
            tr!("New list"),
            tr!("The name of the list."),
            tr!("Name"),
            tr!("Create"),
            |s, name, cx| {
                let Some((acct, h)) = s.todo_shown_handle() else {
                    return;
                };
                let route = s.todo.route;
                let task =
                    s.rt.spawn(async move { mail::todo::add_list(&h, route, &name).await });
                cx.spawn(async move |this, cx| {
                    let out = task.await;
                    let _ = this.update(cx, |s, cx| {
                        match out {
                            // made, but an other account is shown now
                            Ok(Ok(_)) if !s.todo_shows(&acct) => {}
                            Ok(Ok(l)) => {
                                s.todo.sel = Some(TodoSel::List(l.id.clone()));
                                s.todo.tasks.insert(l.id.clone(), Vec::new());
                                s.todo.lists.push(l);
                                s.save_todo_cache();
                            }
                            Ok(Err(e)) => s.notice = Some(tr!("List not made: {e}", e = format!("{:#}", e))),
                            Err(e) => s.notice = Some(tr!("List not made: {e}", e = e)),
                        }
                        cx.notify();
                    });
                })
                .detach();
            },
            window,
            cx,
        );
    }

    pub(crate) fn todo_web(&self) -> &'static str {
        let personal = self
            .todo
            .shown
            .as_deref()
            .map(|a| self.kind_of(a))
            .is_some_and(|k| matches!(k, settings::AccountKind::Personal));
        if personal {
            TODO_WEB_PERSONAL
        } else {
            TODO_WEB
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn todo_error_text_says_session_troubles_plain() {
        let raw = "no graph token in this session, outlook did not finish loading the parts that use graph";
        assert!(super::todo_error_text(raw).starts_with("Your tasks could not be loaded"));
        assert_eq!(super::todo_error_text("http 403 forbidden"), "http 403 forbidden");
        // a long one is cut, also on a multi byte char
        let long = "é".repeat(300);
        assert_eq!(super::todo_error_text(&long).chars().count(), 200);
    }

    use super::*;

    fn task(id: &str, important: bool, due: bool, done: bool) -> Task {
        Task {
            id: id.into(),
            title: id.into(),
            done,
            important,
            due: due.then(|| chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap_or_default()),
            created: 0,
        }
    }

    #[test]
    fn views_count_open_tasks_over_all_lists() {
        let mut s = TodoState::default();
        s.tasks.insert(
            "a".into(),
            vec![task("1", true, false, false), task("2", false, true, false)],
        );
        s.tasks.insert(
            "b".into(),
            vec![task("3", true, true, false), task("4", true, true, true)],
        );
        assert_eq!(
            s.count(&TodoSel::Important),
            2,
            "the done one does not count"
        );
        assert_eq!(s.count(&TodoSel::Planned), 2);
        assert_eq!(s.count(&TodoSel::List("b".into())), 1);
        s.sel = Some(TodoSel::Important);
        assert_eq!(s.shown_tasks(&settings::Todo::default()).len(), 2);
        assert_eq!(s.list_of("3").as_deref(), Some("b"));
    }
}
