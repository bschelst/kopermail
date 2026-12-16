// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Counts what kopermail itself asks from the server, per kind, for one line in the log
//! each few minutes. So you can see what is fetched without opening something. Only the
//! kind of request: no id, no address, no name of a file.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::{FetchRequest, redact_path};

const EVERY: Duration = Duration::from_secs(60);
/// more kinds then this go together as "more"
const MAX_KINDS: usize = 40;

static NEXT: AtomicU32 = AtomicU32::new(1);

pub(super) struct OurRequests {
    /// the number of the session in the log, the first one that started is 1
    session: u32,
    counts: Mutex<(BTreeMap<String, u32>, Option<Instant>)>,
}

impl OurRequests {
    pub(super) fn new() -> Self {
        Self {
            session: NEXT.fetch_add(1, Ordering::Relaxed),
            counts: Mutex::default(),
        }
    }

    pub(super) fn count(&self, req: &FetchRequest) {
        let mut c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        let (kinds, since) = &mut *c;
        let start = *since.get_or_insert_with(Instant::now);
        // before this one is added: a quiet time ends with the request after it
        if start.elapsed() >= EVERY {
            let secs = start.elapsed().as_secs();
            tracing::debug!("session {} asked in the last {secs} s: {}", self.session, line(kinds));
            kinds.clear();
            *since = Some(Instant::now());
        }
        let mut kind = format!("{:?} {}", req.method, kind_of(&req.path));
        if !kinds.contains_key(&kind) && kinds.len() >= MAX_KINDS {
            kind = "more".into();
        }
        *kinds.entry(kind).or_insert(0) += 1;
    }
}

fn line(kinds: &BTreeMap<String, u32>) -> String {
    let parts: Vec<String> = kinds.iter().map(|(k, n)| format!("{k} x{n}")).collect();
    parts.join(", ")
}

/// The path without its query, ids out. A onedrive path has the names of the files
/// after "root:", those go too.
fn kind_of(path: &str) -> String {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let (host, path) = match path.strip_prefix("https://") {
        Some(rest) => rest.split_at(rest.find('/').unwrap_or(rest.len())),
        None => ("", path),
    };
    // the host of a sharepoint or onedrive has the name of the company in it
    let host = match host {
        "" | "graph.microsoft.com" | "loki.delve.office.com" => host,
        _ => return "other host".into(),
    };
    // service.svc does everything, the action says what. Only plain letters
    let action = query
        .split('&')
        .find_map(|q| q.strip_prefix("action="))
        .filter(|a| a.len() <= 40 && a.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(|a| format!(" {a}"))
        .unwrap_or_default();
    let path = path.split_once(":/").map_or(path, |(a, _)| a);
    format!("{host}{}{action}", redact_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_has_no_ids_no_query_and_no_file_names() {
        assert_eq!(
            kind_of("/api/beta/me/mailfolders/AAMkAGI2TG93AAA=/messages?$top=50&$filter=x"),
            "/api/beta/me/mailfolders/:id/messages"
        );
        assert_eq!(kind_of("/me/drive/root:/Salary/jan.pdf:/content"), "/me/drive/root");
        assert_eq!(
            kind_of("https://graph.microsoft.com/v1.0/me/drive/root:/Salary"),
            "graph.microsoft.com/v1.0/me/drive/root"
        );
        assert_eq!(kind_of("https://acme-my.sharepoint.com/x/y?token=1"), "other host");
        assert_eq!(kind_of("/owa/service.svc?action=FindItem&x=1"), "/owa/service.svc FindItem");
        assert_eq!(kind_of("/users/ann@example.com/photo"), "/users/:id/photo");
    }

    #[test]
    fn the_line_counts_per_kind() {
        let r = OurRequests::new();
        for _ in 0..2 {
            r.count(&FetchRequest::get("/api/beta/me/messages/AAMkAGI2TG93AAA="));
        }
        let c = r.counts.lock().unwrap();
        assert_eq!(line(&c.0), "Get /api/beta/me/messages/:id x2");
    }
}
