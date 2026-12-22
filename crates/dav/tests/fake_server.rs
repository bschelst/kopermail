// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small fake dav server on a local socket: discovery, sync (with and without sync
//! tokens), multiget, writes with If-Match and the conflicts they give.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use dav::client::Cond;
use dav::{CollState, DavClient, DavError, Kind, Login, Start};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const AUTH: &str = "Basic bWU6c2VjcmV0"; // me:secret

#[derive(Default)]
struct Srv {
    /// path -> (etag, data)
    objects: BTreeMap<String, (String, String)>,
    version: u64,
    /// (version, path, removed)
    log: Vec<(u64, String, bool)>,
    tokens: bool,
    /// requests that came with a login before the server asked for one
    early_auth: usize,
    asked: bool,
    multigets: usize,
    /// steps that answer 500, like the server of a issue: "sync", "ctag", "list", "multiget"
    broken: Vec<&'static str>,
    /// a calendar-query that lists nothing (a server that mishandles the filter)
    empty_query: bool,
    /// the status the broken steps give, 0 is a 500
    broken_code: u16,
    /// objects that give a 500 on GET
    bad_get: Vec<String>,
    /// GET without a ETag header
    get_no_etag: bool,
    /// a listing (query or depth 1 propfind) that stops after this many objects
    list_limit: Option<usize>,
    queries: usize,
    lists: usize,
    gets: usize,
}

impl Srv {
    fn bump(&mut self, path: &str, removed: bool) {
        self.version += 1;
        self.log.push((self.version, path.to_owned(), removed));
    }
    fn put(&mut self, path: &str, data: &str) -> String {
        let etag = format!("\"e{}\"", self.version + 1);
        self.objects.insert(path.to_owned(), (etag.clone(), data.to_owned()));
        self.bump(path, false);
        etag
    }
    fn remove(&mut self, path: &str) {
        self.objects.remove(path);
        self.bump(path, true);
    }
}

type Shared = Arc<Mutex<Srv>>;

fn ms(inner: &str) -> String {
    format!(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:k="urn:ietf:params:xml:ns:carddav" xmlns:cs="http://calendarserver.org/ns/" xmlns:a="http://apple.com/ns/ical/">{inner}</d:multistatus>"#)
}

fn resp(href: &str, props: &str) -> String {
    format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
}

fn coll_props(s: &Srv, cal: bool) -> String {
    let rt = if cal { "<c:calendar/>" } else { "<k:addressbook/>" };
    let token = if s.tokens { format!("<d:sync-token>v{}</d:sync-token>", s.version) } else { String::new() };
    format!("<d:resourcetype><d:collection/>{rt}</d:resourcetype><d:displayname>{}</d:displayname><a:calendar-color>#3366CCFF</a:calendar-color><cs:getctag>c{}</cs:getctag>{token}",
        if cal { "Work" } else { "People" }, s.version)
}

fn handle(s: &mut Srv, method: &str, path: &str, headers: &BTreeMap<String, String>, body: &str) -> (u16, Vec<(String, String)>, String) {
    let auth = headers.get("authorization").cloned();
    if auth.is_some() && !s.asked {
        s.early_auth += 1;
    }
    if auth.as_deref() != Some(AUTH) {
        s.asked = true;
        return (401, vec![("WWW-Authenticate".into(), "Basic realm=\"fake\"".into())], String::new());
    }
    let depth = headers.get("depth").cloned().unwrap_or_default();
    let in_coll = |p: &str| p.starts_with("/dav/cal/work/") || p.starts_with("/dav/card/people/");
    let broken = |step: &str| s.broken.contains(&step);
    let coll = path == "/dav/cal/work/" || path == "/dav/card/people/";
    if method == "REPORT" && body.contains("multiget") {
        s.multigets += 1;
    }
    if method == "REPORT" && body.contains("-query") {
        s.queries += 1;
    }
    if method == "PROPFIND" && coll && depth == "1" {
        s.lists += 1;
    }
    if method == "GET" {
        s.gets += 1;
    }
    if (method == "PROPFIND" && coll && broken(if depth == "1" { "list" } else { "ctag" }))
        || (method == "REPORT" && broken("sync") && body.contains("sync-collection"))
        || (method == "REPORT" && broken("multiget") && body.contains("multiget"))
    {
        let code = if s.broken_code == 0 { 500 } else { s.broken_code };
        return (code, vec![], String::new());
    }
    match (method, path) {
        ("PROPFIND", "/.well-known/caldav" | "/.well-known/carddav") => {
            (301, vec![("Location".into(), "/dav/".into())], String::new())
        }
        ("PROPFIND", "/dav/") => (207, vec![], ms(&resp("/dav/", "<d:current-user-principal><d:href>/dav/principals/me/</d:href></d:current-user-principal><d:resourcetype><d:collection/></d:resourcetype>"))),
        ("PROPFIND", "/dav/principals/me/") => (207, vec![], ms(&resp("/dav/principals/me/", "<c:calendar-home-set><d:href>/dav/cal/</d:href></c:calendar-home-set><k:addressbook-home-set><d:href>/dav/card/</d:href></k:addressbook-home-set>"))),
        ("PROPFIND", "/dav/cal/" | "/dav/card/") => {
            let cal = path == "/dav/cal/";
            let child = if cal { "/dav/cal/work/" } else { "/dav/card/people/" };
            let body = resp(path, "<d:resourcetype><d:collection/></d:resourcetype>") + &resp(child, &coll_props(s, cal));
            (207, vec![], ms(&body))
        }
        ("PROPFIND", p) if p == "/dav/cal/work/" || p == "/dav/card/people/" => {
            let cal = p.starts_with("/dav/cal/");
            let mut body = resp(p, &coll_props(s, cal));
            if depth == "1" {
                let limit = s.list_limit.unwrap_or(usize::MAX);
                for (k, (etag, _)) in s.objects.iter().filter(|(k, _)| k.starts_with(p)).take(limit) {
                    body += &resp(k, &format!("<d:getetag>{etag}</d:getetag><d:resourcetype/>"));
                }
            }
            (207, vec![], ms(&body))
        }
        ("REPORT", p) if in_coll(p) && body.contains("sync-collection") => {
            if !s.tokens {
                return (403, vec![], String::new());
            }
            let token = body.split("<d:sync-token>").nth(1).and_then(|t| t.split('<').next()).unwrap_or("");
            let since = if token.is_empty() { Some(0) } else { token.strip_prefix('v').and_then(|v| v.parse::<u64>().ok()) };
            let Some(since) = since else {
                return (403, vec![], "<d:error xmlns:d=\"DAV:\"><d:valid-sync-token/></d:error>".into());
            };
            let mut seen = std::collections::HashSet::new();
            let mut out = String::new();
            for (_, path, _) in s.log.iter().rev().filter(|(v, path, _)| *v > since && path.starts_with(p)) {
                if !seen.insert(path.clone()) {
                    continue;
                }
                match s.objects.get(path) {
                    Some((etag, _)) => out += &resp(path, &format!("<d:getetag>{etag}</d:getetag>")),
                    None => out += &format!("<d:response><d:href>{path}</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>"),
                }
            }
            out += &format!("<d:sync-token>v{}</d:sync-token>", s.version);
            (207, vec![], ms(&out))
        }
        ("REPORT", p) if in_coll(p) && body.contains("multiget") => {
            let tag = if body.contains("addressbook-multiget") { "k:address-data" } else { "c:calendar-data" };
            let mut out = String::new();
            for h in body.split("<d:href>").skip(1).filter_map(|x| x.split("</d:href>").next()) {
                if let Some((etag, data)) = s.objects.get(h) {
                    let esc = data.replace('&', "&amp;").replace('<', "&lt;");
                    out += &resp(h, &format!("<d:getetag>{etag}</d:getetag><{tag}>{esc}</{tag}>"));
                }
            }
            (207, vec![], ms(&out))
        }
        ("REPORT", p) if in_coll(p) && body.contains("-query") => {
            let mut out = String::new();
            if !s.empty_query {
                let limit = s.list_limit.unwrap_or(usize::MAX);
                for (k, (etag, _)) in s.objects.iter().filter(|(k, _)| k.starts_with(p)).take(limit) {
                    out += &resp(k, &format!("<d:getetag>{etag}</d:getetag>"));
                }
            }
            (207, vec![], ms(&out))
        }
        ("GET", p) if in_coll(p) && s.bad_get.iter().any(|b| b == p) => (500, vec![], String::new()),
        ("GET", p) if in_coll(p) => match s.objects.get(p) {
            Some((_, data)) if s.get_no_etag => (200, vec![], data.clone()),
            Some((etag, data)) => (200, vec![("ETag".into(), etag.clone())], data.clone()),
            None => (404, vec![], String::new()),
        },
        ("PUT", p) if in_coll(p) => {
            let existing = s.objects.get(p).map(|o| o.0.clone());
            if headers.get("if-none-match").is_some_and(|v| v == "*") && existing.is_some() {
                return (412, vec![], String::new());
            }
            if let Some(m) = headers.get("if-match")
                && existing.as_deref() != Some(m.as_str())
            {
                return (412, vec![], String::new());
            }
            let etag = s.put(p, body);
            (201, vec![("ETag".into(), etag)], String::new())
        }
        ("DELETE", p) if in_coll(p) => {
            let existing = s.objects.get(p).map(|o| o.0.clone());
            if let Some(m) = headers.get("if-match")
                && existing.as_deref() != Some(m.as_str())
            {
                return (412, vec![], String::new());
            }
            s.remove(p);
            (204, vec![], String::new())
        }
        _ => (404, vec![], String::new()),
    }
}

async fn serve(shared: Shared) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let shared = shared.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 8192];
                let head_end = loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let mut lines = head.split("\r\n");
                let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
                let headers: BTreeMap<String, String> = lines
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                    .collect();
                let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                while buf.len() < head_end + 4 + len {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body = String::from_utf8_lossy(&buf[head_end + 4..]).to_string();
                let (status, extra, out) = {
                    let mut s = shared.lock().unwrap();
                    handle(&mut s, first[0], first.get(1).copied().unwrap_or("/"), &headers, &body)
                };
                let mut r = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/xml\r\n", out.len());
                for (k, v) in extra {
                    r += &format!("{k}: {v}\r\n");
                }
                r += "\r\n";
                r += &out;
                let _ = sock.write_all(r.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()
}

fn ev(uid: &str, summary: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20260701T100000Z\r\nDTEND:20260701T110000Z\r\nSUMMARY:{summary}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

fn client(pw: &str) -> DavClient {
    DavClient::new(Login::new("me", pw)).unwrap()
}

#[tokio::test]
async fn discovery_through_well_known_and_principal() {
    let shared = Shared::default();
    let base = serve(shared.clone()).await;
    let c = client("secret");
    let found = dav::discover::discover(&c, &Start { url: Some(base.join("/somewhere/").unwrap()), ..Start::default() })
        .await
        .unwrap();
    assert_eq!(found.calendars.len(), 1);
    assert_eq!(found.address_books.len(), 1);
    let cal = &found.calendars[0];
    assert_eq!(cal.name, "Work");
    assert_eq!(cal.color.as_deref(), Some("#3366cc"));
    assert!(cal.url.ends_with("/dav/cal/work/"));
    assert_eq!(found.address_books[0].kind, Kind::Card);
    // the password went only after the server asked for it
    assert_eq!(shared.lock().unwrap().early_auth, 0);
}

#[tokio::test]
async fn a_wrong_password_is_said() {
    let base = serve(Shared::default()).await;
    let r = dav::discover::discover(&client("nope"), &Start { url: Some(base), ..Start::default() }).await;
    assert!(matches!(r, Err(DavError::Auth)), "{r:?}");
}

async fn sync_round(tokens: bool) {
    let shared = Shared::default();
    {
        let mut s = shared.lock().unwrap();
        s.tokens = tokens;
        for i in 0..120 {
            let p = format!("/dav/cal/work/{i}.ics");
            s.put(&p, &ev(&i.to_string(), &format!("Event {i}")));
        }
    }
    let base = serve(shared.clone()).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let c = client("secret");
    let (st, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &CollState::default(), tokens).await.unwrap();
    assert_eq!(st.items.len(), 120);
    assert_eq!(rep.fetched, 120);
    assert_eq!(rep.by_token, tokens);
    // 120 in batches of 50
    assert_eq!(shared.lock().unwrap().multigets, 3);
    assert!(st.items.values().any(|i| i.data.contains("SUMMARY:Event 7\r\n")));

    // nothing changed
    let (st2, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &st, tokens).await.unwrap();
    assert!(rep.unchanged, "{rep:?}");
    assert_eq!(st2.items.len(), 120);

    // one changed, one gone on the server
    {
        let mut s = shared.lock().unwrap();
        s.put("/dav/cal/work/5.ics", &ev("5", "Changed"));
        s.remove("/dav/cal/work/6.ics");
    }
    let (st3, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &st2, tokens).await.unwrap();
    assert_eq!((rep.fetched, rep.removed), (1, 1), "{rep:?}");
    assert_eq!(st3.items.len(), 119);
    let five = st3.items.iter().find(|(k, _)| k.ends_with("/5.ics")).unwrap().1;
    assert!(five.data.contains("Changed"));
}

#[tokio::test]
async fn sync_with_ctag_and_etags() {
    sync_round(false).await;
}

#[tokio::test]
async fn sync_with_tokens() {
    sync_round(true).await;
}

#[tokio::test]
async fn a_forgotten_token_falls_back() {
    let shared = Shared::default();
    {
        let mut s = shared.lock().unwrap();
        s.tokens = true;
        s.put("/dav/cal/work/a.ics", &ev("a", "A"));
    }
    let base = serve(shared).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let old = CollState {
        sync_token: Some("garbage".into()),
        ..CollState::default()
    };
    let (st, rep) = dav::sync::sync(&client("secret"), &coll, Kind::Cal, &old, true).await.unwrap();
    assert!(!rep.by_token);
    assert_eq!(st.items.len(), 1);
}

/// the server of issue 14: finds the calendar, but every way to read it gives a 500
/// except a calendar-query and a plain GET
#[tokio::test]
async fn a_server_that_breaks_with_500_is_still_read() {
    let shared = Shared::default();
    {
        let mut s = shared.lock().unwrap();
        s.tokens = true;
        s.broken = vec!["sync", "ctag", "list", "multiget"];
        s.put("/dav/cal/work/a.ics", &ev("a", "A"));
        s.put("/dav/cal/work/b.ics", &ev("b", "B"));
    }
    let base = serve(shared.clone()).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let c = client("secret");
    let (st, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &CollState::default(), true).await.unwrap();
    assert!(!rep.by_token);
    assert_eq!(st.items.len(), 2);
    assert!(st.items.values().any(|i| i.data.contains("SUMMARY:B\r\n")));

    // a query that suddenly lists nothing does not wipe the local copy
    shared.lock().unwrap().empty_query = true;
    let r = dav::sync::sync(&c, &coll, Kind::Cal, &st, false).await;
    assert!(matches!(r, Err(DavError::Invalid(_))), "{r:?}");

    // a wrong password is never taken for a broken server
    let r = dav::sync::sync(&client("nope"), &coll, Kind::Cal, &st, true).await;
    assert!(matches!(r, Err(DavError::Auth)), "{r:?}");
}

#[tokio::test]
async fn writes_with_conflicts() {
    let shared = Shared::default();
    let base = serve(shared.clone()).await;
    let c = client("secret");
    let url = base.join("/dav/cal/work/new.ics").unwrap();
    let etag = c.put(&url, "text/calendar; charset=utf-8", ev("n", "New"), &Cond::New).await.unwrap().unwrap();
    // made again: the server has it already
    let again = c.put(&url, "text/calendar; charset=utf-8", ev("n", "Again"), &Cond::New).await;
    assert!(matches!(again, Err(DavError::Conflict)));
    // someone else changed it: our etag is old
    shared.lock().unwrap().put("/dav/cal/work/new.ics", &ev("n", "Other device"));
    let stale = c.put(&url, "text/calendar; charset=utf-8", ev("n", "Mine"), &Cond::Match(etag.clone())).await;
    assert!(matches!(stale, Err(DavError::Conflict)));
    assert!(matches!(c.delete(&url, Some(&etag)).await, Err(DavError::Conflict)));
    // after a refetch the right etag works
    let now = shared.lock().unwrap().objects["/dav/cal/work/new.ics"].0.clone();
    let etag2 = c.put(&url, "text/calendar; charset=utf-8", ev("n", "Mine"), &Cond::Match(now)).await.unwrap().unwrap();
    c.delete(&url, Some(&etag2)).await.unwrap();
    assert!(shared.lock().unwrap().objects.is_empty());
}

#[tokio::test]
async fn contacts_sync_too() {
    let shared = Shared::default();
    shared.lock().unwrap().put(
        "/dav/card/people/jan.vcf",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Jan & Co\r\nEMAIL:jan@x.org\r\nEND:VCARD\r\n",
    );
    let base = serve(shared).await;
    let coll = base.join("/dav/card/people/").unwrap();
    let (st, _) = dav::sync::sync(&client("secret"), &coll, Kind::Card, &CollState::default(), false).await.unwrap();
    let card = dav::vcard::parse(&st.items.values().next().unwrap().data).unwrap();
    assert_eq!(card.full_name, "Jan & Co");
}

fn srv_with(n: usize, f: impl FnOnce(&mut Srv)) -> Shared {
    let shared = Shared::default();
    {
        let mut s = shared.lock().unwrap();
        for i in 0..n {
            s.put(&format!("/dav/cal/work/{i}.ics"), &ev(&i.to_string(), &format!("Event {i}")));
        }
        f(&mut s);
    }
    shared
}

/// busy or rate limited is no broken server: a error, and no heavier plan b
#[tokio::test]
async fn busy_does_not_fall_back() {
    for code in [429, 503] {
        let cases: [(&'static str, bool); 4] = [("sync", true), ("ctag", false), ("list", false), ("multiget", false)];
        for (step, tokens) in cases {
            let shared = srv_with(3, |s| {
                s.tokens = tokens;
                s.broken = vec![step];
                s.broken_code = code;
            });
            let base = serve(shared.clone()).await;
            let coll = base.join("/dav/cal/work/").unwrap();
            let r = dav::sync::sync(&client("secret"), &coll, Kind::Cal, &CollState::default(), tokens).await;
            assert!(matches!(r, Err(DavError::Status(c)) if c == code), "{step} {code}: {r:?}");
            let s = shared.lock().unwrap();
            assert_eq!((s.queries, s.gets), (0, 0), "{step} {code}");
            // a busy ctag or sync-collection does not go on to the full list
            if step == "sync" || step == "ctag" {
                assert_eq!(s.lists, 0, "{step} {code}");
            }
        }
    }
}

/// a 500 on sync-collection only: the etags are compared, no query needed
#[tokio::test]
async fn a_broken_sync_collection_only_falls_back() {
    let shared = srv_with(2, |s| {
        s.tokens = true;
        s.broken = vec!["sync"];
    });
    let base = serve(shared.clone()).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let (st, rep) = dav::sync::sync(&client("secret"), &coll, Kind::Cal, &CollState::default(), true).await.unwrap();
    assert!(!rep.by_token);
    assert_eq!(st.items.len(), 2);
    let s = shared.lock().unwrap();
    assert_eq!((s.queries, s.gets, s.multigets), (0, 0, 1));
}

/// one object the server can not give does not block the others, the next sync gets it
#[tokio::test]
async fn one_bad_object_is_skipped() {
    let shared = srv_with(120, |s| {
        s.broken = vec!["multiget"];
        s.bad_get = vec!["/dav/cal/work/7.ics".into()];
    });
    let base = serve(shared.clone()).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let c = client("secret");
    let (st, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &CollState::default(), false).await.unwrap();
    assert_eq!((st.items.len(), rep.fetched), (119, 119));
    assert!(st.ctag.is_none(), "not all came, no ctag");
    // the failing multiget is asked once, not for every batch
    assert_eq!(shared.lock().unwrap().multigets, 1);

    shared.lock().unwrap().bad_get.clear();
    let (st, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &st, false).await.unwrap();
    assert_eq!((st.items.len(), rep.fetched), (120, 1));
    assert!(st.ctag.is_some());
}

/// a GET without ETag keeps the etag of the listing, so the next sync sees no change
#[tokio::test]
async fn get_without_etag_keeps_the_listed_one() {
    let shared = srv_with(2, |s| {
        s.broken = vec!["multiget", "ctag"];
        s.get_no_etag = true;
    });
    let base = serve(shared.clone()).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let c = client("secret");
    let (st, _) = dav::sync::sync(&c, &coll, Kind::Cal, &CollState::default(), false).await.unwrap();
    {
        let s = shared.lock().unwrap();
        for (k, i) in &st.items {
            let path = Url::parse(k).unwrap().path().to_owned();
            assert_eq!(i.etag, s.objects[&path].0);
        }
    }
    let gets = shared.lock().unwrap().gets;
    let (_, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &st, false).await.unwrap();
    assert_eq!(rep.fetched, 0, "{rep:?}");
    assert_eq!(shared.lock().unwrap().gets, gets);
}

/// a listing that stops half way (still a 207) does not wipe the local events
#[tokio::test]
async fn a_partial_listing_keeps_the_local_copy() {
    for broken in [vec!["sync", "ctag", "list", "multiget"], vec!["ctag"]] {
        let shared = srv_with(6, |s| s.broken = broken.clone());
        let base = serve(shared.clone()).await;
        let coll = base.join("/dav/cal/work/").unwrap();
        let c = client("secret");
        let (st, _) = dav::sync::sync(&c, &coll, Kind::Cal, &CollState::default(), false).await.unwrap();
        assert_eq!(st.items.len(), 6);
        // a short listing that changes every time keeps being refused
        let mut held = st.clone();
        for limit in [1, 2, 1] {
            shared.lock().unwrap().list_limit = Some(limit);
            let (next, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &held, false).await.unwrap();
            assert_eq!(next.items, st.items, "{broken:?} {limit}");
            assert!(rep.unchanged && next.pending_remove.is_some());
            held = next;
        }
        // a few gone is still fine
        shared.lock().unwrap().list_limit = Some(4);
        let (st2, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &st, false).await.unwrap();
        assert_eq!((st2.items.len(), rep.removed), (4, 2));
    }
}

/// the user really deleted most events: the first sync holds back, the second with the
/// same listing removes them
#[tokio::test]
async fn a_real_mass_delete_goes_through_on_the_second_sync() {
    let shared = srv_with(6, |_| {});
    let base = serve(shared.clone()).await;
    let coll = base.join("/dav/cal/work/").unwrap();
    let c = client("secret");
    let (st, _) = dav::sync::sync(&c, &coll, Kind::Cal, &CollState::default(), false).await.unwrap();
    {
        let mut s = shared.lock().unwrap();
        for i in 1..6 {
            s.remove(&format!("/dav/cal/work/{i}.ics"));
        }
    }
    let (held, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &st, false).await.unwrap();
    assert_eq!(held.items, st.items);
    assert!(rep.unchanged && held.pending_remove.is_some() && held.ctag.is_none());
    // also through serde, like the app keeps it
    let held: CollState = serde_json::from_str(&serde_json::to_string(&held).unwrap()).unwrap();
    // a state saved before the marker existed still loads
    let old: CollState = serde_json::from_str(r#"{"ctag":"c1","sync_token":null,"items":{}}"#).unwrap();
    assert!(old.pending_remove.is_none());
    let (done, rep) = dav::sync::sync(&c, &coll, Kind::Cal, &held, false).await.unwrap();
    assert_eq!((done.items.len(), rep.removed), (1, 5));
    assert!(done.pending_remove.is_none() && done.ctag.is_some());
}
