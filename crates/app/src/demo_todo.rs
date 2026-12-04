// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A few made-up tasks for the demo, To Do was an empty page there.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};
use mail::todo::{ListKind, Task, TaskList};

use crate::account_pick::Page;
use crate::state::Shell;
use crate::todo::TodoSel;

fn task(id: &str, title: &str, important: bool, due: Option<NaiveDate>, done: bool) -> Task {
    Task {
        id: id.into(),
        title: title.into(),
        done,
        important,
        due,
        created: 0,
    }
}

fn list(id: &str, name: &str, kind: ListKind) -> TaskList {
    TaskList {
        id: id.into(),
        name: name.into(),
        kind,
        shared: false,
    }
}

/// The lists and their tasks, due dates from `today` on.
pub(crate) fn lists(today: NaiveDate) -> (Vec<TaskList>, HashMap<String, Vec<Task>>) {
    let day = |n: u64| today.checked_add_days(Days::new(n));
    let lists = vec![
        list("demo-tasks", "Tasks", ListKind::Tasks),
        list("demo-berth", "Berth planning", ListKind::Own),
        list("demo-home", "Home", ListKind::Own),
    ];
    let mut tasks = HashMap::new();
    tasks.insert(
        "demo-tasks".to_owned(),
        vec![
            task("t1", "Send the crane schedule to the night shift", true, day(0), false),
            task("t2", "Book the meeting room for the sprint review", false, day(2), false),
            task("t3", "Answer the customs desk about the late container", true, None, false),
            task("t4", "Read the safety notes of week 48", false, None, true),
        ],
    );
    tasks.insert(
        "demo-berth".to_owned(),
        vec![
            task("b1", "Check the winter tide table", false, day(5), false),
            task("b2", "Ask finance for the new tug rates", false, None, false),
        ],
    );
    tasks.insert(
        "demo-home".to_owned(),
        vec![task("h1", "Buy a birthday present", true, day(3), false)],
    );
    (lists, tasks)
}

/// Fill To Do once with the made-up lists, the demo has no server to ask.
pub(crate) fn fill(s: &mut Shell) {
    if !s.todo.lists.is_empty() {
        return;
    }
    let (l, t) = lists(chrono::Local::now().date_naive());
    s.todo.sel = Some(TodoSel::List(l[0].id.clone()));
    s.todo.lists = l;
    s.todo.tasks = t;
    s.todo.shown = s.shown_account(Page::Todo, s.todo.account.as_deref());
    s.todo.error = None;
    s.todo.loading = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_list_has_tasks_and_one_is_done() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        let (l, t) = lists(today);
        assert!(l.iter().all(|x| t.get(&x.id).is_some_and(|v| !v.is_empty())));
        assert!(t.values().flatten().any(|x| x.done));
        assert!(t.values().flatten().any(|x| x.due == Some(today)));
    }
}
