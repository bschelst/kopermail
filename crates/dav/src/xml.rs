// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The xml of webdav: the request bodies we send and the multistatus that comes back.
//! Parsed with namespaces, no DTD: a DOCTYPE is refused, so no entity tricks (billion
//! laughs, external files) can happen. Only the five xml entities and &#..; are known.

use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

use crate::{DavError, Result};

pub const DAV: &str = "DAV:";
pub const CALDAV: &str = "urn:ietf:params:xml:ns:caldav";
pub const CARDDAV: &str = "urn:ietf:params:xml:ns:carddav";
pub const CS: &str = "http://calendarserver.org/ns/";
pub const APPLE: &str = "http://apple.com/ns/ical/";

const MAX_DEPTH: usize = 64;
const MAX_RESPONSES: usize = 50_000;
const MAX_HREFS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Name {
    pub ns: String,
    pub local: String,
}

impl Name {
    pub fn is(&self, ns: &str, local: &str) -> bool {
        self.ns == ns && self.local == local
    }
}

/// One property as it came: its own text, the hrefs below it, the names of the
/// elements right in it (resourcetype) and their name= attributes (supported comps).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prop {
    pub name: Name,
    pub text: String,
    pub hrefs: Vec<String>,
    pub children: Vec<Name>,
    pub names: Vec<String>,
    /// local names of everything below it (the privileges in a privilege set)
    pub deep: Vec<String>,
}

impl Prop {
    pub fn has_child(&self, ns: &str, local: &str) -> bool {
        self.children.iter().any(|c| c.is(ns, local))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub href: String,
    /// a status for the whole response (a removed member in a sync report)
    pub status: Option<u16>,
    /// (status of the propstat, property)
    pub props: Vec<(u16, Prop)>,
}

impl Response {
    /// A property the server has (status 2xx), not one it said 404 for.
    pub fn prop(&self, ns: &str, local: &str) -> Option<&Prop> {
        self.props
            .iter()
            .find(|(st, p)| (200..300).contains(st) && p.name.is(ns, local))
            .map(|(_, p)| p)
    }

    pub fn text(&self, ns: &str, local: &str) -> Option<&str> {
        self.prop(ns, local)
            .map(|p| p.text.trim())
            .filter(|t| !t.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Multistatus {
    pub responses: Vec<Response>,
    /// the new token of a sync-collection report
    pub sync_token: Option<String>,
}

/// "HTTP/1.1 404 Not Found" -> 404
fn status_code(s: &str) -> Option<u16> {
    s.split_whitespace().nth(1)?.parse().ok()
}

fn entity(name: &[u8]) -> Option<char> {
    Some(match name {
        b"amp" => '&',
        b"lt" => '<',
        b"gt" => '>',
        b"quot" => '"',
        b"apos" => '\'',
        _ => return None,
    })
}

/// The open property while its xml is read.
struct Open {
    depth: usize,
    status_at: usize,
    prop: Prop,
}

#[derive(Default)]
struct State {
    out: Multistatus,
    response: Option<Response>,
    /// status, props of the open propstat
    propstat: Option<(u16, Vec<Prop>)>,
    open: Option<Open>,
}

impl State {
    /// A start or empty element, with what it sits in.
    fn start(&mut self, name: &Name, parent: Option<&Name>, depth: usize, names: Option<String>) {
        if let Some(o) = self.open.as_mut() {
            if depth == o.depth + 1 && o.prop.children.len() < MAX_HREFS {
                o.prop.children.push(name.clone());
            }
            if o.prop.deep.len() < MAX_HREFS {
                o.prop.deep.push(name.local.clone());
            }
            if let Some(n) = names
                && o.prop.names.len() < MAX_HREFS
            {
                o.prop.names.push(n);
            }
            return;
        }
        if parent.is_some_and(|p| p.is(DAV, "prop")) && self.propstat.is_some() {
            self.open = Some(Open {
                depth,
                status_at: depth,
                prop: Prop {
                    name: name.clone(),
                    ..Prop::default()
                },
            });
        } else if name.is(DAV, "response") {
            self.response = Some(Response::default());
        } else if name.is(DAV, "propstat") {
            self.propstat = Some((200, Vec::new()));
        }
    }

    fn end(&mut self, name: &Name, parent: Option<&Name>, depth: usize, text: String) -> Result<()> {
        if let Some(o) = self.open.as_mut() {
            if depth > o.status_at {
                if name.is(DAV, "href") && o.prop.hrefs.len() < MAX_HREFS {
                    o.prop.hrefs.push(text.trim().to_owned());
                }
                return Ok(());
            }
            let mut done = self.open.take().map(|o| o.prop).unwrap_or_default();
            done.text = text;
            if let Some((_, list)) = self.propstat.as_mut() {
                list.push(done);
            }
            return Ok(());
        }
        let parent_is = |local: &str| parent.is_some_and(|p| p.is(DAV, local));
        if name.is(DAV, "href") && parent_is("response") {
            if let Some(r) = self.response.as_mut() {
                r.href = text.trim().to_owned();
            }
        } else if name.is(DAV, "status") && parent_is("response") {
            if let Some(r) = self.response.as_mut() {
                r.status = status_code(&text);
            }
        } else if name.is(DAV, "status") && parent_is("propstat") {
            if let Some(ps) = self.propstat.as_mut() {
                ps.0 = status_code(&text).unwrap_or(500);
            }
        } else if name.is(DAV, "sync-token") && parent_is("multistatus") {
            self.out.sync_token = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        } else if name.is(DAV, "propstat") {
            if let (Some((st, list)), Some(r)) = (self.propstat.take(), self.response.as_mut()) {
                r.props.extend(list.into_iter().map(|p| (st, p)));
            }
        } else if name.is(DAV, "response")
            && let Some(r) = self.response.take()
        {
            if self.out.responses.len() >= MAX_RESPONSES {
                return Err(DavError::TooBig);
            }
            self.out.responses.push(r);
        }
        Ok(())
    }
}

fn name_of(ns: &ResolveResult<'_>, local: &[u8]) -> Name {
    let ns = match ns {
        ResolveResult::Bound(n) => String::from_utf8_lossy(n.as_ref()).into_owned(),
        _ => String::new(),
    };
    Name {
        ns,
        local: String::from_utf8_lossy(local).into_owned(),
    }
}

fn bad(e: impl std::fmt::Display) -> DavError {
    DavError::Invalid(format!("xml: {e}"))
}

/// Parse a 207 multistatus answer.
pub fn parse_multistatus(body: &str) -> Result<Multistatus> {
    let mut reader = NsReader::from_str(body);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<(Name, String)> = Vec::new();
    let mut st = State::default();
    let mut seen_root = false;
    loop {
        let (ns, ev) = reader.read_resolved_event().map_err(bad)?;
        match ev {
            Event::DocType(_) => return Err(DavError::Invalid("a DOCTYPE is not allowed".into())),
            Event::Start(_) | Event::Empty(_) if stack.len() >= MAX_DEPTH => {
                return Err(DavError::Invalid("xml too deep".into()));
            }
            Event::Start(e) => {
                let name = name_of(&ns, e.local_name().as_ref());
                let comp_name = attr_name(&e);
                if !seen_root {
                    if !name.is(DAV, "multistatus") {
                        return Err(DavError::Invalid("no multistatus".into()));
                    }
                    seen_root = true;
                }
                st.start(&name, stack.last().map(|s| &s.0), stack.len() + 1, comp_name);
                stack.push((name, String::new()));
            }
            Event::Empty(e) => {
                let name = name_of(&ns, e.local_name().as_ref());
                if !seen_root {
                    return Err(DavError::Invalid("no multistatus".into()));
                }
                let comp_name = attr_name(&e);
                let depth = stack.len() + 1;
                st.start(&name, stack.last().map(|s| &s.0), depth, comp_name);
                let parent = stack.last().map(|s| s.0.clone());
                st.end(&name, parent.as_ref(), depth, String::new())?;
            }
            Event::End(_) => {
                let Some((name, text)) = stack.pop() else {
                    return Err(DavError::Invalid("xml: end without start".into()));
                };
                let depth = stack.len() + 1;
                let parent = stack.last().map(|s| s.0.clone());
                st.end(&name, parent.as_ref(), depth, text)?;
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.1.push_str(&t.decode().map_err(bad)?);
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.1.push_str(&t.decode().map_err(bad)?);
                }
            }
            Event::GeneralRef(r) => {
                let c = if r.is_char_ref() {
                    r.resolve_char_ref().map_err(bad)?
                } else {
                    entity(&r)
                };
                if let (Some(top), Some(c)) = (stack.last_mut(), c) {
                    top.1.push(c);
                }
            }
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
        }
    }
    if !seen_root {
        return Err(DavError::Invalid("empty answer".into()));
    }
    Ok(st.out)
}

/// the name="VEVENT" of a <C:comp>
fn attr_name(e: &quick_xml::events::BytesStart<'_>) -> Option<String> {
    let a = e.try_get_attribute("name").ok().flatten()?;
    let raw = String::from_utf8_lossy(&a.value).into_owned();
    quick_xml::escape::unescape(&raw).ok().map(|v| v.into_owned())
}

/// Text for in an xml element.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

const HEAD: &str = r#"<?xml version="1.0" encoding="utf-8"?>"#;

/// The principal and home sets in one go, some servers answer them on any url.
pub fn propfind_principal() -> String {
    format!(
        r#"{HEAD}<d:propfind xmlns:d="DAV:" xmlns:c="{CALDAV}" xmlns:k="{CARDDAV}"><d:prop><d:current-user-principal/><d:resourcetype/><c:calendar-home-set/><k:addressbook-home-set/></d:prop></d:propfind>"#
    )
}

/// What a home tells of its collections.
pub fn propfind_collections() -> String {
    format!(
        r#"{HEAD}<d:propfind xmlns:d="DAV:" xmlns:c="{CALDAV}" xmlns:k="{CARDDAV}" xmlns:cs="{CS}" xmlns:a="{APPLE}"><d:prop><d:resourcetype/><d:displayname/><a:calendar-color/><c:supported-calendar-component-set/><c:calendar-description/><k:addressbook-description/><cs:getctag/><d:sync-token/><d:current-user-privilege-set/></d:prop></d:propfind>"#
    )
}

/// ctag and token of one collection (depth 0).
pub fn propfind_ctag() -> String {
    format!(
        r#"{HEAD}<d:propfind xmlns:d="DAV:" xmlns:cs="{CS}"><d:prop><cs:getctag/><d:sync-token/></d:prop></d:propfind>"#
    )
}

/// The etags of all members (depth 1).
pub fn propfind_etags() -> String {
    format!(r#"{HEAD}<d:propfind xmlns:d="DAV:"><d:prop><d:getetag/><d:resourcetype/></d:prop></d:propfind>"#)
}

/// The etags of all members by a calendar-query or addressbook-query, for servers that
/// break on a PROPFIND with depth 1.
pub fn query_etags(card: bool) -> String {
    if card {
        format!(
            r#"{HEAD}<c:addressbook-query xmlns:d="DAV:" xmlns:c="{CARDDAV}"><d:prop><d:getetag/></d:prop><c:filter/></c:addressbook-query>"#
        )
    } else {
        format!(
            r#"{HEAD}<c:calendar-query xmlns:d="DAV:" xmlns:c="{CALDAV}"><d:prop><d:getetag/></d:prop><c:filter><c:comp-filter name="VCALENDAR"/></c:filter></c:calendar-query>"#
        )
    }
}

/// RFC 6578: what changed since the token (empty token: everything).
pub fn sync_collection(token: &str) -> String {
    format!(
        r#"{HEAD}<d:sync-collection xmlns:d="DAV:"><d:sync-token>{}</d:sync-token><d:sync-level>1</d:sync-level><d:prop><d:getetag/></d:prop></d:sync-collection>"#,
        escape(token)
    )
}

/// calendar-multiget or addressbook-multiget for these hrefs (paths as the server gave).
pub fn multiget(card: bool, hrefs: &[String]) -> String {
    let (root, ns, data) = if card {
        ("addressbook-multiget", CARDDAV, "address-data")
    } else {
        ("calendar-multiget", CALDAV, "calendar-data")
    };
    let list: String = hrefs
        .iter()
        .map(|h| format!("<d:href>{}</d:href>", escape(h)))
        .collect();
    format!(
        r#"{HEAD}<x:{root} xmlns:d="DAV:" xmlns:x="{ns}"><d:prop><d:getetag/><x:{data}/></d:prop>{list}</x:{root}>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = r##"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:CS="http://calendarserver.org/ns/" xmlns:A="http://apple.com/ns/ical/">
 <d:response>
  <d:href>/dav/cal/me/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/dav/cal/me/work/</d:href>
  <d:propstat>
   <d:prop>
    <d:resourcetype><d:collection/><C:calendar/></d:resourcetype>
    <d:displayname>Work &amp; more &#233;</d:displayname>
    <A:calendar-color>#FF8800FF</A:calendar-color>
    <C:supported-calendar-component-set><C:comp name="VEVENT"/><C:comp name="VTODO"/></C:supported-calendar-component-set>
    <CS:getctag>"ctag-1"</CS:getctag>
    <d:sync-token><![CDATA[http://x/sync/5]]></d:sync-token>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
  <d:propstat><d:prop><d:current-user-privilege-set/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
</d:multistatus>"##;

    #[test]
    fn home_listing_is_read() {
        let m = parse_multistatus(HOME).unwrap();
        assert_eq!(m.responses.len(), 2);
        let r = &m.responses[1];
        assert_eq!(r.href, "/dav/cal/me/work/");
        let rt = r.prop(DAV, "resourcetype").unwrap();
        assert!(rt.has_child(CALDAV, "calendar"));
        assert_eq!(r.text(DAV, "displayname"), Some("Work & more é"));
        assert_eq!(r.text(APPLE, "calendar-color"), Some("#FF8800FF"));
        let comps = r.prop(CALDAV, "supported-calendar-component-set").unwrap();
        assert_eq!(comps.names, vec!["VEVENT", "VTODO"]);
        assert_eq!(r.text(CS, "getctag"), Some("\"ctag-1\""));
        assert_eq!(r.text(DAV, "sync-token"), Some("http://x/sync/5"));
        // a 404 propstat is no property
        assert!(r.prop(DAV, "current-user-privilege-set").is_none());
        assert!(!m.responses[0].prop(DAV, "resourcetype").unwrap().has_child(CALDAV, "calendar"));
    }

    #[test]
    fn principal_and_home_hrefs() {
        let x = r#"<multistatus xmlns="DAV:"><response><href>/</href><propstat><prop>
            <current-user-principal><href>/principals/me/</href></current-user-principal>
            <C:calendar-home-set xmlns:C="urn:ietf:params:xml:ns:caldav"><href>https://p1-caldav.icloud.com/1/calendars/</href></C:calendar-home-set>
            </prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"#;
        let m = parse_multistatus(x).unwrap();
        let r = &m.responses[0];
        assert_eq!(r.prop(DAV, "current-user-principal").unwrap().hrefs, vec!["/principals/me/"]);
        assert_eq!(
            r.prop(CALDAV, "calendar-home-set").unwrap().hrefs,
            vec!["https://p1-caldav.icloud.com/1/calendars/"]
        );
    }

    #[test]
    fn sync_report_with_removed_and_token() {
        let x = r#"<d:multistatus xmlns:d="DAV:">
          <d:response><d:href>/c/a.ics</d:href><d:propstat><d:prop><d:getetag>"e1"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/c/gone.ics</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>
          <d:sync-token>tok-2</d:sync-token></d:multistatus>"#;
        let m = parse_multistatus(x).unwrap();
        assert_eq!(m.sync_token.as_deref(), Some("tok-2"));
        assert_eq!(m.responses[1].status, Some(404));
        assert_eq!(m.responses[0].text(DAV, "getetag"), Some("\"e1\""));
    }

    #[test]
    fn multiget_data_keeps_its_text() {
        let x = "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><d:response><d:href>/c/a.ics</d:href><d:propstat><d:prop><d:getetag>\"1\"</d:getetag><c:calendar-data>BEGIN:VCALENDAR\r\nSUMMARY:a &lt;b&gt;\r\nEND:VCALENDAR\r\n</c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>";
        let m = parse_multistatus(x).unwrap();
        let data = &m.responses[0].prop(CALDAV, "calendar-data").unwrap().text;
        assert!(data.contains("SUMMARY:a <b>\r\n"));
    }

    #[test]
    fn entities_and_junk_are_refused() {
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;">]><d:multistatus xmlns:d="DAV:">&b;</d:multistatus>"#;
        assert!(parse_multistatus(bomb).is_err());
        let ext = r#"<!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><d:multistatus xmlns:d="DAV:"><d:response><d:href>&e;</d:href></d:response></d:multistatus>"#;
        assert!(parse_multistatus(ext).is_err());
        assert!(parse_multistatus("").is_err());
        assert!(parse_multistatus("<html><body>login</body></html>").is_err());
        let deep = format!("<d:multistatus xmlns:d=\"DAV:\">{}", "<x>".repeat(100));
        assert!(parse_multistatus(&deep).is_err());
    }

    #[test]
    fn queries_ask_only_the_etags() {
        let c = query_etags(false);
        assert!(c.contains("<c:calendar-query") && c.contains("<d:getetag/>") && c.contains(r#"name="VCALENDAR""#));
        assert!(c.contains(CALDAV));
        let a = query_etags(true);
        assert!(a.contains("<c:addressbook-query") && a.contains(CARDDAV) && !a.contains("calendar-data"));
        // rfc 6352: the filter is required, a empty one matches all cards
        assert!(a.contains("<c:filter/>"));
    }

    #[test]
    fn bodies_escape_hrefs() {
        let b = multiget(false, &["/c/a&b.ics".into()]);
        assert!(b.contains("<d:href>/c/a&amp;b.ics</d:href>"));
        assert!(b.contains("calendar-multiget"));
        assert!(multiget(true, &[]).contains("addressbook-multiget"));
        assert!(sync_collection("x<y").contains("x&lt;y"));
        assert!(parse_multistatus(&propfind_principal()).is_err());
    }
}
