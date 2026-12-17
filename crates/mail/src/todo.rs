// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Microsoft To Do through graph: the lists, their tasks, a new task, done or not,
//! important or not, gone. Only the title, the due day and the star, no notes or steps.

use anyhow::{Context as _, Result, bail};
use chrono::NaiveDate;
use serde_json::{Value, json};
use session::{FetchRequest, Method};

use crate::api::{MailApi, http_status};

/// at most this many tasks of one list (pages of 100)
const MAX_TASKS: usize = 500;
/// a title longer than this is cut, to do itself allows 255
pub const MAX_TITLE: usize = 255;
/// a list name longer than this is cut
pub const MAX_LIST_NAME: usize = 120;

/// Graph said no: the session has no right on to do (the token outlook on the web got
/// does not cover it), or this account has no to do.
#[derive(Debug)]
pub struct TodoUnavailable;

impl std::fmt::Display for TodoUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("To Do can not be reached from this session")
    }
}

impl std::error::Error for TodoUnavailable {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ListKind {
    /// the built in "Tasks"
    Tasks,
    /// the built in "Flagged email"
    Flagged,
    /// one you made
    Own,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskList {
    pub id: String,
    pub name: String,
    pub kind: ListKind,
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub done: bool,
    pub important: bool,
    pub due: Option<NaiveDate>,
    /// unix seconds, 0 when unknown
    pub created: i64,
}

fn text(v: &Value, key: &str, max: usize) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(max)
        .collect()
}

/// An id as one path segment: only the base64 characters graph uses, and those
/// percent encoded, so a '/' in it can never leave the segment.
fn safe_id(id: &str) -> Result<String> {
    let ok = !id.is_empty()
        && id.len() <= 512
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_=+/".contains(c));
    if !ok {
        bail!("not a to do id");
    }
    Ok(crate::sync::encode_segment(id))
}

fn base() -> String {
    format!("{}v1.0/me/todo/lists", session::GRAPH)
}

fn req(method: Method, path: String, body: Option<Value>) -> FetchRequest {
    FetchRequest {
        method,
        body,
        ..FetchRequest::get(path)
    }
}

/// 401/403 become TodoUnavailable, the page can say so plainly.
fn unavailable(e: anyhow::Error) -> anyhow::Error {
    match http_status(&e) {
        Some(401 | 403) => {
            tracing::info!("to do: graph said {:?}", http_status(&e));
            anyhow::Error::new(TodoUnavailable)
        }
        // this account gets no graph token, the outlook tasks need none
        _ if format!("{e:#}").contains("no graph token") => {
            tracing::info!("to do: no graph token, trying outlook");
            anyhow::Error::new(TodoUnavailable)
        }
        _ => e,
    }
}

pub(crate) fn parse_lists(v: &Value) -> Vec<TaskList> {
    let Some(items) = v.get("value").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut lists: Vec<TaskList> = items
        .iter()
        .filter_map(|it| {
            let id = text(it, "id", 512);
            let name = text(it, "displayName", 200);
            if safe_id(&id).is_err() || name.is_empty() {
                return None;
            }
            let kind = match it.get("wellknownListName").and_then(Value::as_str) {
                Some("defaultList") => ListKind::Tasks,
                Some("flaggedEmails") => ListKind::Flagged,
                _ => ListKind::Own,
            };
            let shared = it.get("isShared").and_then(Value::as_bool).unwrap_or(false);
            Some(TaskList {
                id,
                name,
                kind,
                shared,
            })
        })
        .collect();
    // like to do: tasks, flagged email, then yours by name
    lists.sort_by_key(|l| {
        let rank = match l.kind {
            ListKind::Tasks => 0,
            ListKind::Flagged => 1,
            ListKind::Own => 2,
        };
        (rank, l.name.to_lowercase())
    });
    lists
}

pub(crate) fn parse_task(it: &Value) -> Option<Task> {
    let id = text(it, "id", 512);
    if safe_id(&id).is_err() {
        return None;
    }
    // "2026-11-30T00:00:00.0000000": the day is what counts
    let due = it
        .pointer("/dueDateTime/dateTime")
        .and_then(Value::as_str)
        .and_then(|s| s.get(..10))
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let created = it
        .get("createdDateTime")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map_or(0, |t| t.timestamp());
    Some(Task {
        id,
        // a pasted table has line breaks in the title: one line, like to do shows it
        title: text(it, "title", MAX_TITLE)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        done: it.get("status").and_then(Value::as_str) == Some("completed"),
        important: it.get("importance").and_then(Value::as_str) == Some("high"),
        due,
        created,
    })
}

/// Open first (due soonest, then newest), the done ones after.
pub fn sort_tasks(tasks: &mut [Task]) {
    sort_tasks_with(tasks, false, true);
}

/// Like to do with its settings: the done ones last, then (when asked) the starred ones
/// on top, then by due day, then the newest (or the oldest) first.
pub fn sort_tasks_with(tasks: &mut [Task], starred_on_top: bool, new_on_top: bool) {
    tasks.sort_by(|a, b| {
        a.done
            .cmp(&b.done)
            .then_with(|| {
                if starred_on_top {
                    b.important.cmp(&a.important)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| match (a.due, b.due) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| {
                if new_on_top {
                    b.created.cmp(&a.created)
                } else {
                    a.created.cmp(&b.created)
                }
            })
    });
}

/// The way to to do: graph, or the old outlook rest task api on the outlook token
/// (used when graph says no to this session).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Route {
    #[default]
    Graph,
    Outlook,
}

const OUTLOOK: &str = "/api/beta/me";

/// An outlook task folder in the shape of a graph list, so one parser reads both.
fn folder_as_graph(it: &Value) -> Value {
    let default = it.get("IsDefaultFolder").and_then(Value::as_bool) == Some(true);
    json!({
        "id": it.get("Id"),
        "displayName": it.get("Name"),
        "wellknownListName": if default { "defaultList" } else { "none" },
    })
}

/// An outlook task in the shape of a graph task.
fn task_as_graph(it: &Value) -> Value {
    let lower_first = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .map(|s| {
                let mut c = s.chars();
                c.next()
                    .map(|f| f.to_lowercase().chain(c).collect::<String>())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    };
    json!({
        "id": it.get("Id"),
        "title": it.get("Subject"),
        "status": lower_first(it.get("Status")),
        "importance": lower_first(it.get("Importance")),
        "createdDateTime": it.get("CreatedDateTime"),
        "dueDateTime": { "dateTime": it.pointer("/DueDateTime/DateTime") },
    })
}

fn outlook_items(v: &Value, map: fn(&Value) -> Value) -> Value {
    let items: Vec<Value> = v
        .get("value")
        .and_then(Value::as_array)
        .map(|l| l.iter().map(map).collect())
        .unwrap_or_default();
    json!({ "value": items })
}

/// Your lists, and the route that gave them: graph first, outlook when graph says no.
pub async fn lists(api: &impl MailApi) -> Result<(Vec<TaskList>, Route)> {
    match api
        .request(FetchRequest::get(base()))
        .await
        .map_err(unavailable)
    {
        Ok(v) => {
            let lists = parse_lists(&v.context("to do gave an empty answer")?);
            tracing::info!("to do over graph: {} lists", lists.len());
            Ok((lists, Route::Graph))
        }
        Err(e) if e.downcast_ref::<TodoUnavailable>().is_some() => {
            let v = api
                .request(FetchRequest::get(format!("{OUTLOOK}/taskfolders?$top=100")))
                .await
                .map_err(|e| {
                    tracing::info!("to do over outlook: {e:#}");
                    anyhow::Error::new(TodoUnavailable)
                })?
                .context("to do gave an empty answer")?;
            let lists = parse_lists(&outlook_items(&v, folder_as_graph));
            tracing::info!("to do over outlook: {} lists", lists.len());
            Ok((lists, Route::Outlook))
        }
        Err(e) => Err(e),
    }
}

/// The tasks of a list, all pages up to MAX_TASKS (outlook: one page), sorted.
pub async fn tasks(api: &impl MailApi, route: Route, list: &str) -> Result<Vec<Task>> {
    let mut url = match route {
        Route::Graph => format!("{}/{}/tasks?$top=100", base(), safe_id(list)?),
        Route::Outlook => format!("{OUTLOOK}/taskfolders/{}/tasks?$top=200", safe_id(list)?),
    };
    let mut out = Vec::new();
    loop {
        let v = api
            .request(FetchRequest::get(url.clone()))
            .await
            .map_err(unavailable)?
            .context("to do gave an empty answer")?;
        let v = match route {
            Route::Graph => v,
            Route::Outlook => outlook_items(&v, task_as_graph),
        };
        if let Some(items) = v.get("value").and_then(Value::as_array) {
            out.extend(items.iter().filter_map(parse_task));
        }
        // the next page only when it stays on to do of graph
        let next = v
            .get("@odata.nextLink")
            .and_then(Value::as_str)
            .filter(|n| n.starts_with(&format!("{}v1.0/me/todo/", session::GRAPH)));
        match next {
            Some(n) if route == Route::Graph && out.len() < MAX_TASKS => url = n.to_owned(),
            _ => break,
        }
    }
    out.truncate(MAX_TASKS);
    sort_tasks(&mut out);
    Ok(out)
}

/// A new task in a list. The title is trimmed and cut, empty is refused.
pub async fn add(
    api: &impl MailApi,
    route: Route,
    list: &str,
    title: &str,
    due: Option<NaiveDate>,
) -> Result<Option<Task>> {
    let title: String = title.trim().chars().take(MAX_TITLE).collect();
    if title.is_empty() {
        bail!("a task needs a title");
    }
    let day = due.map(|d| format!("{}T00:00:00", d.format("%Y-%m-%d")));
    let (path, body) = match route {
        Route::Graph => {
            let mut body = json!({ "title": title });
            if let Some(d) = &day {
                body["dueDateTime"] = json!({ "dateTime": d, "timeZone": "UTC" });
            }
            (format!("{}/{}/tasks", base(), safe_id(list)?), body)
        }
        Route::Outlook => {
            let mut body = json!({ "Subject": title });
            if let Some(d) = &day {
                body["DueDateTime"] = json!({ "DateTime": d, "TimeZone": "UTC" });
            }
            (
                format!("{OUTLOOK}/taskfolders/{}/tasks", safe_id(list)?),
                body,
            )
        }
    };
    let answer = api
        .request(req(Method::Post, path, Some(body)))
        .await
        .map_err(unavailable)?;
    tracing::info!("to do: task added over {route:?}");
    // an empty answer is no failure: the task is there, the list shows it when asked again
    let Some(v) = answer else {
        return Ok(None);
    };
    let v = match route {
        Route::Graph => v,
        Route::Outlook => task_as_graph(&v),
    };
    Ok(parse_task(&v))
}

/// A new list. The name is trimmed and cut, empty is refused.
pub async fn add_list(api: &impl MailApi, route: Route, name: &str) -> Result<TaskList> {
    let name: String = name.trim().chars().take(MAX_LIST_NAME).collect();
    if name.is_empty() {
        bail!("a list needs a name");
    }
    let (path, body) = match route {
        Route::Graph => (base(), json!({ "displayName": name })),
        Route::Outlook => (format!("{OUTLOOK}/taskfolders"), json!({ "Name": name })),
    };
    let v = api
        .request(req(Method::Post, path, Some(body)))
        .await
        .map_err(unavailable)?
        .context("to do gave no new list back")?;
    let v = match route {
        Route::Graph => v,
        Route::Outlook => folder_as_graph(&v),
    };
    parse_lists(&json!({ "value": [v] }))
        .pop()
        .context("to do gave a list that can not be read")
}

fn task_path(route: Route, list: &str, task: &str) -> Result<String> {
    Ok(match route {
        Route::Graph => format!("{}/{}/tasks/{}", base(), safe_id(list)?, safe_id(task)?),
        Route::Outlook => format!("{OUTLOOK}/tasks/{}", safe_id(task)?),
    })
}

async fn patch(
    api: &impl MailApi,
    route: Route,
    list: &str,
    task: &str,
    body: Value,
) -> Result<()> {
    let path = task_path(route, list, task)?;
    api.request(req(Method::Patch, path, Some(body)))
        .await
        .map_err(unavailable)?;
    Ok(())
}

pub async fn set_done(
    api: &impl MailApi,
    route: Route,
    list: &str,
    task: &str,
    done: bool,
) -> Result<()> {
    let body = match (route, done) {
        (Route::Graph, true) => json!({ "status": "completed" }),
        (Route::Graph, false) => json!({ "status": "notStarted" }),
        (Route::Outlook, true) => json!({ "Status": "Completed" }),
        (Route::Outlook, false) => json!({ "Status": "NotStarted" }),
    };
    patch(api, route, list, task, body).await
}

pub async fn set_important(
    api: &impl MailApi,
    route: Route,
    list: &str,
    task: &str,
    important: bool,
) -> Result<()> {
    let body = match (route, important) {
        (Route::Graph, true) => json!({ "importance": "high" }),
        (Route::Graph, false) => json!({ "importance": "normal" }),
        (Route::Outlook, true) => json!({ "Importance": "High" }),
        (Route::Outlook, false) => json!({ "Importance": "Normal" }),
    };
    patch(api, route, list, task, body).await
}

/// The due day of a task, None takes it away.
pub async fn set_due(
    api: &impl MailApi,
    route: Route,
    list: &str,
    task: &str,
    due: Option<NaiveDate>,
) -> Result<()> {
    let day = due.map(|d| format!("{}T00:00:00", d.format("%Y-%m-%d")));
    let body = match (route, day) {
        (Route::Graph, Some(d)) => json!({ "dueDateTime": { "dateTime": d, "timeZone": "UTC" } }),
        (Route::Graph, None) => json!({ "dueDateTime": null }),
        (Route::Outlook, Some(d)) => json!({ "DueDateTime": { "DateTime": d, "TimeZone": "UTC" } }),
        (Route::Outlook, None) => json!({ "DueDateTime": null }),
    };
    patch(api, route, list, task, body).await
}

pub async fn delete(api: &impl MailApi, route: Route, list: &str, task: &str) -> Result<()> {
    let path = task_path(route, list, task)?;
    api.request(req(Method::Delete, path, None))
        .await
        .map_err(unavailable)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn lists_parse_in_to_do_order() {
        let v = json!({"value": [
            {"id": "c", "displayName": "Zoo", "wellknownListName": "none", "isShared": true},
            {"id": "a", "displayName": "Tasks", "wellknownListName": "defaultList"},
            {"id": "b", "displayName": "Flagged email", "wellknownListName": "flaggedEmails"},
            {"id": "d", "displayName": "Apples", "wellknownListName": "none"},
            {"id": "x y", "displayName": "Bad id"},
            {"id": "e", "displayName": ""}
        ]});
        let l = parse_lists(&v);
        let names: Vec<&str> = l.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Tasks", "Flagged email", "Apples", "Zoo"]);
        assert_eq!(l[1].kind, ListKind::Flagged);
        assert!(l[3].shared);
    }

    #[test]
    fn tasks_parse_and_sort() {
        let mk = |id: &str, status: &str, due: Option<&str>, created: &str| {
            let mut t = json!({"id": id, "title": id, "status": status, "importance": "normal",
                               "createdDateTime": created});
            if let Some(d) = due {
                t["dueDateTime"] = json!({"dateTime": d, "timeZone": "UTC"});
            }
            parse_task(&t).unwrap()
        };
        let mut l = vec![
            mk("done", "completed", None, "2026-11-01T10:00:00Z"),
            mk("nodue-old", "notStarted", None, "2026-11-01T10:00:00Z"),
            mk(
                "late",
                "notStarted",
                Some("2026-12-05T00:00:00.0000000"),
                "2026-11-01T10:00:00Z",
            ),
            mk(
                "soon",
                "inProgress",
                Some("2026-11-30T00:00:00.0000000"),
                "2026-11-01T10:00:00Z",
            ),
            mk("nodue-new", "notStarted", None, "2026-11-20T10:00:00Z"),
        ];
        sort_tasks(&mut l);
        let ids: Vec<&str> = l.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["soon", "late", "nodue-new", "nodue-old", "done"]);
        assert_eq!(l[0].due, Some(ymd(2026, 11, 30)));
        assert!(l[4].done);
        // starred on top and the oldest first, when the settings say so
        let mut l2 = l.clone();
        l2[3].important = true;
        sort_tasks_with(&mut l2, true, false);
        assert_eq!(l2[0].id, "nodue-old", "the star goes first");
        assert_eq!(l2[4].id, "done", "done stays last");
        let star = parse_task(&json!({"id": "s", "title": "x", "importance": "high"})).unwrap();
        let multi =
            parse_task(&json!({"id": "m", "title": "App  Secret\n08789-mdp\r\n9d80"})).unwrap();
        assert_eq!(multi.title, "App Secret 08789-mdp 9d80");
        assert!(star.important);
        assert!(parse_task(&json!({"id": "a b", "title": "x"})).is_none());
        // a '/' of base64 stays inside its segment
        assert_eq!(safe_id("a/b+c=").unwrap(), "a%2Fb%2Bc%3D");
    }

    #[test]
    fn add_sends_title_and_day_and_refuses_empty() {
        let api = Routes::new(vec![(
            "https://graph.microsoft.com/v1.0/me/todo/lists/L/tasks",
            Ok(json!({"id": "T", "title": "Buy milk", "status": "notStarted"})),
        )]);
        let t = block_on(add(
            &api,
            Route::Graph,
            "L",
            "  Buy milk  ",
            Some(ymd(2026, 12, 1)),
        ))
        .unwrap()
        .unwrap();
        assert_eq!(t.title, "Buy milk");
        let calls = api.calls.lock().unwrap();
        assert_eq!(calls[0].method, Method::Post);
        let body = calls[0].body.clone().unwrap();
        assert_eq!(body["title"], "Buy milk");
        assert_eq!(body["dueDateTime"]["dateTime"], "2026-12-01T00:00:00");
        drop(calls);
        assert!(block_on(add(&api, Route::Graph, "L", "   ", None)).is_err());
        assert!(block_on(add(&api, Route::Graph, "L L", "x", None)).is_err());
    }

    #[test]
    fn forbidden_says_unavailable() {
        // graph and outlook both say no
        let api = Routes::new(vec![("https://graph.microsoft.com/", Err(403))]);
        let e = block_on(lists(&api)).unwrap_err();
        assert!(e.downcast_ref::<TodoUnavailable>().is_some(), "{e:#}");
    }

    #[test]
    fn graph_no_then_outlook_tasks() {
        let api = Routes::new(vec![
            ("https://graph.microsoft.com/", Err(403)),
            (
                "/api/beta/me/taskfolders?",
                Ok(json!({"value": [
                    {"Id": "F1", "Name": "Tasks", "IsDefaultFolder": true},
                    {"Id": "F2", "Name": "Home", "IsDefaultFolder": false}
                ]})),
            ),
            (
                "/api/beta/me/taskfolders/F1/tasks",
                Ok(json!({"value": [
                    {"Id": "T1", "Subject": "Call Ann", "Status": "Completed", "Importance": "High",
                     "DueDateTime": {"DateTime": "2026-12-01T00:00:00.0000000", "TimeZone": "UTC"}},
                    {"Id": "T2", "Subject": "Pay bill", "Status": "NotStarted", "Importance": "Normal"}
                ]})),
            ),
            ("/api/beta/me/tasks/", Ok(json!({}))),
        ]);
        let (lists, route) = block_on(lists(&api)).unwrap();
        assert_eq!(route, Route::Outlook);
        assert_eq!(lists[0].kind, ListKind::Tasks);
        assert_eq!(lists[1].name, "Home");
        let t = block_on(tasks(&api, route, "F1")).unwrap();
        assert_eq!(t[0].title, "Pay bill", "open ones first");
        assert!(t[1].done && t[1].important);
        assert_eq!(t[1].due, Some(ymd(2026, 12, 1)));
        block_on(set_done(&api, route, "F1", "T2", true)).unwrap();
        assert!(block_on(add_list(&api, route, "  ")).is_err());
        let calls = api.calls.lock().unwrap();
        let last = calls.last().unwrap();
        assert_eq!(last.path, "/api/beta/me/tasks/T2");
        assert_eq!(last.body.clone().unwrap()["Status"], "Completed");
    }

    #[test]
    fn done_and_star_patch_the_task() {
        let api = Routes::new(vec![("https://graph.microsoft.com/", Ok(json!({})))]);
        block_on(set_done(&api, Route::Graph, "L", "T", true)).unwrap();
        block_on(set_important(&api, Route::Graph, "L", "T", false)).unwrap();
        block_on(delete(&api, Route::Graph, "L", "T")).unwrap();
        let calls = api.calls.lock().unwrap();
        assert_eq!(calls[0].body.clone().unwrap()["status"], "completed");
        assert_eq!(calls[1].body.clone().unwrap()["importance"], "normal");
        assert_eq!(calls[2].method, Method::Delete);
        assert!(calls[2].path.ends_with("/lists/L/tasks/T"));
    }

    #[test]
    fn due_day_is_set_and_taken_away() {
        let api = Routes::new(vec![
            ("https://graph.microsoft.com/", Ok(json!({}))),
            ("/api/beta/me/", Ok(json!({}))),
        ]);
        let day = NaiveDate::from_ymd_opt(2026, 12, 24);
        block_on(set_due(&api, Route::Graph, "L", "T", day)).unwrap();
        block_on(set_due(&api, Route::Graph, "L", "T", None)).unwrap();
        block_on(set_due(&api, Route::Outlook, "L", "T", day)).unwrap();
        let calls = api.calls.lock().unwrap();
        let b = |i: usize| calls[i].body.clone().unwrap();
        assert_eq!(calls[0].method, Method::Patch);
        assert_eq!(b(0)["dueDateTime"]["dateTime"], "2026-12-24T00:00:00");
        assert!(b(1)["dueDateTime"].is_null());
        assert_eq!(b(2)["DueDateTime"]["DateTime"], "2026-12-24T00:00:00");
    }
}
