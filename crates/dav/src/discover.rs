// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Finding the calendars and address books (RFC 6764, 4791, 6352): from the url the
//! user typed, or from the mail address (known providers, then /.well-known/ on the
//! domain and on the mail server), to current-user-principal, the home set and the
//! collections in it. SRV records are not looked up (no dns resolver in the app).

use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::DavClient;
use crate::link::{as_dir, join};
use crate::xml::{self, APPLE, CALDAV, CARDDAV, CS, DAV, Multistatus};
use crate::{DavError, MAX_COLLECTIONS, Result};

const MAX_CANDIDATES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Cal,
    Card,
}

impl Kind {
    fn well_known(self) -> &'static str {
        match self {
            Kind::Cal => "/.well-known/caldav",
            Kind::Card => "/.well-known/carddav",
        }
    }

    fn home_set(self) -> (&'static str, &'static str) {
        match self {
            Kind::Cal => (CALDAV, "calendar-home-set"),
            Kind::Card => (CARDDAV, "addressbook-home-set"),
        }
    }

    fn resource(self) -> (&'static str, &'static str) {
        match self {
            Kind::Cal => (CALDAV, "calendar"),
            Kind::Card => (CARDDAV, "addressbook"),
        }
    }
}

/// A calendar or address book on the server.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Collection {
    /// absolute, ends in a slash
    pub url: String,
    pub kind: Kind,
    pub name: String,
    /// "#rrggbb" when the server has one
    pub color: Option<String>,
    pub description: String,
    pub ctag: Option<String>,
    pub sync_token: Option<String>,
    /// we may write in it (no privilege set from the server: we try)
    pub can_write: bool,
}

/// Where to start looking.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// typed by the user, the best hint
    pub url: Option<Url>,
    pub email: Option<String>,
    /// the imap or smtp server of a linked mail account
    pub mail_host: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub calendars: Vec<Collection>,
    pub address_books: Vec<Collection>,
}

/// the dav servers of providers that do not answer on their mail domain
fn provider(domain: &str, kind: Kind) -> Option<&'static str> {
    let (cal, card) = match domain {
        "icloud.com" | "me.com" | "mac.com" => ("https://caldav.icloud.com/", "https://contacts.icloud.com/"),
        "fastmail.com" | "fastmail.fm" => (
            "https://caldav.fastmail.com/dav/calendars/",
            "https://carddav.fastmail.com/dav/addressbooks/",
        ),
        "mailbox.org" => ("https://dav.mailbox.org/", "https://dav.mailbox.org/"),
        "posteo.de" | "posteo.net" => ("https://posteo.de:8443/", "https://posteo.de:8443/"),
        "yahoo.com" | "ymail.com" => (
            "https://caldav.calendar.yahoo.com/",
            "https://carddav.address.yahoo.com/",
        ),
        _ => return None,
    };
    Some(match kind {
        Kind::Cal => cal,
        Kind::Card => card,
    })
}

fn domain_of(email: &str) -> Option<String> {
    let (_, d) = email.trim().rsplit_once('@')?;
    let d = d.to_ascii_lowercase();
    let ok = d.contains('.')
        && d.len() <= 253
        && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then_some(d)
}

fn https(host: &str, path: &str) -> Option<Url> {
    Url::parse(&format!("https://{host}{path}")).ok()
}

/// The places to try, best first.
pub fn candidates(kind: Kind, start: &Start) -> Vec<Url> {
    let mut out: Vec<Url> = Vec::new();
    if let Some(u) = &start.url {
        out.push(u.clone());
        let mut root = u.clone();
        root.set_path(kind.well_known());
        root.set_query(None);
        out.push(root);
    }
    if let Some(d) = start.email.as_deref().and_then(domain_of) {
        if let Some(p) = provider(&d, kind).and_then(|p| Url::parse(p).ok()) {
            out.push(p);
        }
        out.extend(https(&d, kind.well_known()));
    }
    if let Some(h) = start.mail_host.as_deref().map(str::to_ascii_lowercase) {
        let bare = ["imap.", "mail.", "pop.", "pop3.", "smtp."]
            .iter()
            .find_map(|p| h.strip_prefix(p))
            .unwrap_or(&h)
            .to_owned();
        if let Some(p) = provider(&bare, kind).and_then(|p| Url::parse(p).ok()) {
            out.push(p);
        }
        out.extend(https(&bare, kind.well_known()));
        out.extend(https(&h, kind.well_known()));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|u| crate::link::check(u).is_ok() && seen.insert(u.as_str().to_owned()));
    out.truncate(MAX_CANDIDATES);
    out
}

/// "#FF8800FF" or "#ff8800" -> "#ff8800"; anything else is no colour
pub fn clean_color(s: &str) -> Option<String> {
    let hex = s.trim().strip_prefix('#')?;
    let ok = (hex.len() == 6 || hex.len() == 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
    ok.then(|| format!("#{}", hex[..6].to_ascii_lowercase()))
}

fn last_segment(u: &Url) -> String {
    u.path_segments()
        .and_then(|mut s| s.rfind(|x| !x.is_empty()).map(str::to_owned))
        .unwrap_or_default()
}

/// The collections of the kind in a PROPFIND answer (depth 1 on a home, or depth 0 on
/// one collection).
pub fn collections_from(kind: Kind, base: &Url, ms: &Multistatus) -> Vec<Collection> {
    let (rns, rlocal) = kind.resource();
    let mut out = Vec::new();
    for r in &ms.responses {
        let Some(rt) = r.prop(DAV, "resourcetype") else { continue };
        if !rt.has_child(rns, rlocal) {
            continue;
        }
        if kind == Kind::Cal
            && let Some(comps) = r.prop(CALDAV, "supported-calendar-component-set")
            && !comps.names.is_empty()
            && !comps.names.iter().any(|n| n.eq_ignore_ascii_case("VEVENT"))
        {
            // a task list (VTODO only), not for the calendar
            continue;
        }
        let Ok(url) = join(base, &r.href).map(|u| as_dir(&u)) else { continue };
        let name = r
            .text(DAV, "displayname")
            .map(|n| n.chars().filter(|c| !c.is_control()).take(200).collect::<String>())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| last_segment(&url));
        let can_write = r.prop(DAV, "current-user-privilege-set").is_none_or(|p| {
            p.deep.iter().any(|d| matches!(d.as_str(), "write" | "write-content" | "all" | "bind"))
        });
        let description = r
            .text(CALDAV, "calendar-description")
            .or_else(|| r.text(CARDDAV, "addressbook-description"))
            .unwrap_or_default()
            .chars()
            .take(500)
            .collect();
        out.push(Collection {
            url: url.to_string(),
            kind,
            name,
            color: r.text(APPLE, "calendar-color").and_then(clean_color),
            description,
            ctag: r.text(CS, "getctag").map(str::to_owned),
            sync_token: r.text(DAV, "sync-token").map(str::to_owned),
            can_write,
        });
        if out.len() >= MAX_COLLECTIONS {
            break;
        }
    }
    out
}

/// What a place gave: a home with collections, or it is a collection itself.
enum Hit {
    Home(Url),
    Single(Url),
}

/// Errors that mean "not here, try the next place".
fn try_next(e: &DavError) -> bool {
    !matches!(e, DavError::Auth)
}

async fn find_home(client: &DavClient, kind: Kind, at: &Url) -> Result<Option<Hit>> {
    let (url, ms) = client.propfind(at, "0", xml::propfind_principal()).await?;
    let (hns, hlocal) = kind.home_set();
    let Some(r) = ms.responses.first() else { return Ok(None) };
    if let Some(home) = r.prop(hns, hlocal).and_then(|p| p.hrefs.first()) {
        return Ok(Some(Hit::Home(as_dir(&join(&url, home)?))));
    }
    if let Some(principal) = r.prop(DAV, "current-user-principal").and_then(|p| p.hrefs.first()) {
        let p = join(&url, principal)?;
        let (purl, pms) = client.propfind(&p, "0", xml::propfind_principal()).await?;
        if let Some(home) = pms
            .responses
            .first()
            .and_then(|r| r.prop(hns, hlocal))
            .and_then(|p| p.hrefs.first())
        {
            return Ok(Some(Hit::Home(as_dir(&join(&purl, home)?))));
        }
    }
    let (rns, rlocal) = kind.resource();
    if r.prop(DAV, "resourcetype").is_some_and(|t| t.has_child(rns, rlocal)) {
        return Ok(Some(Hit::Single(url)));
    }
    Ok(None)
}

/// The collections in a home (depth 1).
pub async fn list_collections(client: &DavClient, kind: Kind, home: &Url) -> Result<Vec<Collection>> {
    let (url, ms) = client.propfind(home, "1", xml::propfind_collections()).await?;
    Ok(collections_from(kind, &url, &ms))
}

async fn discover_kind(client: &DavClient, kind: Kind, start: &Start) -> Result<Vec<Collection>> {
    let mut last: Option<DavError> = None;
    for at in candidates(kind, start) {
        let hit = match find_home(client, kind, &at).await {
            Ok(h) => h,
            Err(e) if try_next(&e) => {
                tracing::debug!("dav: nothing at {} ({e})", at.host_str().unwrap_or_default());
                last = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        };
        let found = match hit {
            Some(Hit::Home(home)) => list_collections(client, kind, &home).await,
            Some(Hit::Single(u)) => client
                .propfind(&u, "0", xml::propfind_collections())
                .await
                .map(|(url, ms)| collections_from(kind, &url, &ms)),
            // a plain folder (radicale /user/): its members can still be collections
            None => list_collections(client, kind, &as_dir(&at)).await,
        };
        match found {
            Ok(list) if !list.is_empty() => return Ok(list),
            Ok(_) => {}
            Err(e) if try_next(&e) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    match last {
        Some(DavError::Net(e)) => Err(DavError::Net(e)),
        _ => Ok(Vec::new()),
    }
}

/// Look for both calendars and address books. One of the two may be missing (a server
/// with only calendars), but not both.
pub async fn discover(client: &DavClient, start: &Start) -> Result<Found> {
    let calendars = discover_kind(client, Kind::Cal, start).await;
    let address_books = discover_kind(client, Kind::Card, start).await;
    match (calendars, address_books) {
        (Err(DavError::Auth), _) | (_, Err(DavError::Auth)) => Err(DavError::Auth),
        (Ok(c), Ok(a)) if c.is_empty() && a.is_empty() => Err(DavError::NothingFound),
        (Err(e), Ok(a)) if a.is_empty() => Err(e),
        (Ok(c), Err(e)) if c.is_empty() => Err(e),
        (Err(e), Err(_)) => Err(e),
        (c, a) => Ok(Found {
            calendars: c.unwrap_or_default(),
            address_books: a.unwrap_or_default(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_in_order() {
        let s = Start {
            url: None,
            email: Some("me@icloud.com".into()),
            mail_host: Some("imap.mail.me.com".into()),
        };
        let c: Vec<String> = candidates(Kind::Cal, &s).iter().map(|u| u.to_string()).collect();
        assert_eq!(c[0], "https://caldav.icloud.com/");
        assert_eq!(c[1], "https://icloud.com/.well-known/caldav");
        assert!(c.contains(&"https://mail.me.com/.well-known/caldav".to_owned()));
        let typed = Start {
            url: Url::parse("https://cloud.example.org/remote.php/dav/").ok(),
            ..Start::default()
        };
        let c: Vec<String> = candidates(Kind::Card, &typed).iter().map(|u| u.to_string()).collect();
        assert_eq!(
            c,
            vec![
                "https://cloud.example.org/remote.php/dav/",
                "https://cloud.example.org/.well-known/carddav"
            ]
        );
        assert!(candidates(Kind::Cal, &Start { email: Some("x@bad domain".into()), ..Start::default() }).is_empty());
    }

    #[test]
    fn colors_are_cleaned() {
        assert_eq!(clean_color("#FF8800FF").as_deref(), Some("#ff8800"));
        assert_eq!(clean_color("#123abc").as_deref(), Some("#123abc"));
        assert_eq!(clean_color("red"), None);
        assert_eq!(clean_color("#12"), None);
    }

    #[test]
    fn collections_from_a_home() {
        let x = r#"<d:multistatus xmlns:d="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
          <d:response><d:href>/cal/me/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/cal/me/home/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><C:calendar/></d:resourcetype><d:displayname>Home</d:displayname>
            <d:current-user-privilege-set><d:privilege><d:read/></d:privilege></d:current-user-privilege-set></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/cal/me/tasks/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><C:calendar/></d:resourcetype>
            <C:supported-calendar-component-set><C:comp name="VTODO"/></C:supported-calendar-component-set></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/cal/me/work</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><C:calendar/></d:resourcetype>
            <d:current-user-privilege-set><d:privilege><d:write/></d:privilege></d:current-user-privilege-set></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>https://evil.example/x/</d:href><d:propstat><d:prop><d:resourcetype><C:calendar/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#;
        let ms = crate::xml::parse_multistatus(x).unwrap();
        let base = Url::parse("https://dav.example.org/cal/me/").unwrap();
        let list = collections_from(Kind::Cal, &base, &ms);
        assert_eq!(list.len(), 2, "{list:?}");
        assert_eq!(list[0].name, "Home");
        assert!(!list[0].can_write);
        assert_eq!(list[1].url, "https://dav.example.org/cal/me/work/");
        assert_eq!(list[1].name, "work");
        assert!(list[1].can_write);
        assert!(collections_from(Kind::Card, &base, &ms).is_empty());
    }
}
