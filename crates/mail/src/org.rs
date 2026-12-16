// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Org chart: the managers above someone, the peers and the direct reports.
//! Not sure the outlook api has the directory at all, when it says 403 / 404 we give
//! OrgUnavailable and the ui can open the web Org Explorer instead.

use std::collections::HashSet;
use std::fmt;

use anyhow::{Result, bail};
use serde_json::Value;
use session::FetchRequest;

use crate::api::{MailApi, http_status};
use crate::parse::{clean_field, field};
use crate::sync::{API, encode_segment};

const MAX_TEXT: usize = 500;
const MAX_KEY: usize = 320;
const MAX_LEVELS: usize = 10;
const MAX_PEOPLE: usize = 500;
/// Where the directory is asked: the outlook api, or microsoft graph when outlook has
/// no org data for this tenant (that one is tried second).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Outlook,
    Graph,
}

impl Route {
    fn me(self) -> String {
        match self {
            Self::Outlook => API.to_owned(),
            Self::Graph => format!("{}v1.0/me", session::GRAPH),
        }
    }

    fn users(self) -> String {
        match self {
            Self::Outlook => "/api/beta/users".to_owned(),
            Self::Graph => format!("{}v1.0/users", session::GRAPH),
        }
    }

    fn fields(self) -> &'static str {
        match self {
            // never sent, see person()
            Self::Outlook => "",
            Self::Graph => {
                "id,displayName,jobTitle,department,officeLocation,mail,userPrincipalName,\
                 businessPhones,mobilePhone,companyName,city,country"
            }
        }
    }

    fn reports(self) -> &'static str {
        match self {
            Self::Outlook => "directreports",
            Self::Graph => "directReports",
        }
    }
}

/// The server has no org data for us (endpoint missing or not allowed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrgUnavailable {
    pub status: u16,
}

impl fmt::Display for OrgUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the org chart is not available here (http {})",
            self.status
        )
    }
}

impl std::error::Error for OrgUnavailable {}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub title: String,
    pub department: String,
    pub office: String,
    pub address: String,
    /// work and mobile numbers (graph only), cleaned
    #[serde(default)]
    pub phones: Vec<String>,
    #[serde(default)]
    pub company: String,
    /// city and country (graph only)
    #[serde(default)]
    pub location: String,
}

impl Person {
    /// what we use in a /users/{..} path: the id, else the address
    fn key(&self) -> &str {
        if self.id.is_empty() {
            &self.address
        } else {
            &self.id
        }
    }

    fn same(&self, other: &Person) -> bool {
        let eq = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
        eq(&self.id, &other.id) || eq(&self.address, &other.address)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct OrgView {
    /// closest manager first
    pub managers: Vec<Person>,
    pub person: Person,
    /// the other direct reports of the first manager
    pub peers: Vec<Person>,
    pub reports: Vec<Person>,
}

/// Graph and outlook names both, the /me of outlook has EmailAddress, Graph has Mail.
pub(crate) fn parse_person(v: &Value) -> Option<Person> {
    let address = ["Mail", "EmailAddress", "UserPrincipalName"]
        .iter()
        .map(|k| clean_field(v, k, MAX_TEXT))
        .find(|a| !a.is_empty())
        .unwrap_or_default();
    let p = Person {
        id: clean_field(v, "Id", MAX_KEY),
        name: clean_field(v, "DisplayName", MAX_TEXT),
        title: clean_field(v, "JobTitle", MAX_TEXT),
        department: clean_field(v, "Department", MAX_TEXT),
        office: clean_field(v, "OfficeLocation", MAX_TEXT),
        address,
        phones: {
            let mut l = crate::parse::clean_list(v, "BusinessPhones", MAX_TEXT, 4);
            let mobile = clean_field(v, "MobilePhone", MAX_TEXT);
            if !mobile.is_empty() && !l.contains(&mobile) {
                l.push(mobile);
            }
            l
        },
        company: clean_field(v, "CompanyName", MAX_TEXT),
        location: [
            clean_field(v, "City", MAX_TEXT),
            clean_field(v, "Country", MAX_TEXT),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", "),
    };
    (!p.id.is_empty() || !p.address.is_empty()).then_some(p)
}

fn parse_people(v: &Value) -> Vec<Person> {
    field(v, "value")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(parse_person).take(MAX_PEOPLE).collect())
        .unwrap_or_default()
}

/// The base of a user in the path. A key with path or query signs is refused, the rest
/// is encoded.
#[cfg(test)]
pub(crate) fn user_base(who: Option<&str>) -> Result<String> {
    base_on(Route::Outlook, who)
}

fn base_on(route: Route, who: Option<&str>) -> Result<String> {
    let Some(who) = who else {
        return Ok(route.me());
    };
    let who = who.trim();
    let bad = who.is_empty()
        || who.len() > MAX_KEY
        || who.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\\' | '%')
        })
        || who == "."
        || who == "..";
    if bad {
        bail!("not a valid user id or address");
    }
    Ok(format!("{}/{}", route.users(), encode_segment(who)))
}

/// statuses that mean: this api has no org data for us
fn unavailable(status: Option<u16>) -> Option<OrgUnavailable> {
    match status {
        Some(s @ (400 | 401 | 403 | 404 | 405 | 501)) => Some(OrgUnavailable { status: s }),
        _ => None,
    }
}

async fn get(api: &impl MailApi, path: String) -> Result<Value> {
    Ok(api
        .request(FetchRequest::get(path))
        .await?
        .unwrap_or(Value::Null))
}

/// A failed call that means no org data becomes OrgUnavailable, the rest stays.
fn typed(e: anyhow::Error) -> anyhow::Error {
    match unavailable(http_status(&e)) {
        Some(u) => anyhow::Error::new(u).context(format!("{e:#}")),
        None => e,
    }
}

async fn person(api: &impl MailApi, route: Route, base: &str) -> Result<Person> {
    // the outlook api has no JobTitle and co on its user type, a $select with them gives
    // http 400 ("Could not find a property named 'JobTitle'"), on /me and on /users the
    // same. Without $select it gives what it has, parse_person takes what is there
    let path = if route == Route::Outlook {
        base.to_owned()
    } else {
        format!("{base}?$select={}", route.fields())
    };
    let v = get(api, path).await.map_err(typed)?;
    match parse_person(&v) {
        Some(p) => Ok(p),
        None => bail!("the server gave no usable person"),
    }
}

async fn reports_of(api: &impl MailApi, route: Route, base: &str) -> Result<Vec<Person>> {
    let v = get(api, format!("{base}/{}", route.reports())).await?;
    Ok(parse_people(&v))
}

/// The manager, None at the top (Graph answers 404 when there is no manager).
async fn manager_of(api: &impl MailApi, base: &str) -> Result<Option<Person>> {
    match get(api, format!("{base}/manager")).await {
        Ok(v) => Ok(parse_person(&v)),
        Err(e) if http_status(&e) == Some(404) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Only the entra object id of one address, one request over graph. For the teams
/// dots of the reading pane, where the whole org chain per person is far too much.
/// Ok(None): graph knows no such person (a outside address).
pub async fn object_id(api: &impl MailApi, who: &str) -> Result<Option<String>> {
    let base = base_on(Route::Graph, Some(who))?;
    match get(api, format!("{base}?$select=id")).await {
        Ok(v) => {
            let id = clean_field(&v, "id", 64);
            Ok((!id.is_empty()).then_some(id))
        }
        Err(e) if http_status(&e) == Some(404) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The org around `who` (None is the user self): managers up to 10 levels, peers and
/// reports. Downcast the error to OrgUnavailable to know the api can not do it.
pub async fn chain(api: &impl MailApi, who: Option<&str>) -> Result<OrgView> {
    chain_via(api, who, false).await.map(|(v, _)| v)
}

/// The same, with the route that worked before first (graph: true), so a click on a
/// person does not wait for outlook to say no again. Gives which route answered.
pub async fn chain_via(
    api: &impl MailApi,
    who: Option<&str>,
    graph_first: bool,
) -> Result<(OrgView, bool)> {
    if graph_first {
        match chain_on(api, Route::Graph, who, true).await {
            Ok(v) => return Ok((v, true)),
            Err(e) => tracing::info!("org chart over graph first: {e:#}"),
        }
    }
    chain_both(api, who).await
}

async fn chain_both(api: &impl MailApi, who: Option<&str>) -> Result<(OrgView, bool)> {
    match chain_on(api, Route::Outlook, who, true).await {
        Err(e) if e.downcast_ref::<OrgUnavailable>().is_some() => {
            // the outlook api has no directory here: graph, with the token the web app
            // has for it; still nothing, then the first answer stays
            tracing::info!("org chart: outlook has none, trying graph");
            match chain_on(api, Route::Graph, who, true).await {
                Ok(v) => {
                    tracing::info!(
                        "org chart over graph: {} managers, {} peers, {} reports",
                        v.managers.len(),
                        v.peers.len(),
                        v.reports.len()
                    );
                    Ok((v, true))
                }
                Err(g) => {
                    tracing::info!("org chart over graph: {g:#}");
                    Err(e)
                }
            }
        }
        other => other.map(|v| (v, false)),
    }
}

/// Only the person and the first manager, for a contact card. The whole chain with
/// everybody under that manager was a dozen requests for one line on the card.
pub async fn card(api: &impl MailApi, who: &str) -> Result<OrgView> {
    match chain_on(api, Route::Outlook, Some(who), false).await {
        Err(e) if e.downcast_ref::<OrgUnavailable>().is_some() => {
            chain_on(api, Route::Graph, Some(who), false).await.map_err(|g| {
                tracing::debug!("contact card over graph: {g:#}");
                e
            })
        }
        other => other,
    }
}

/// `wide`: all managers, the peers and the reports too, else only the first manager.
async fn chain_on(api: &impl MailApi, route: Route, who: Option<&str>, wide: bool) -> Result<OrgView> {
    let base = base_on(route, who)?;
    let person = person(api, route, &base)
        .await
        .map_err(typed)?;
    // directreports first: an empty list when it exists, so after this a 404 on the
    // manager means top of the org and not "no such endpoint"
    // (graph always has it, so a card does not ask it there)
    let reports = if wide || route == Route::Outlook {
        reports_of(api, route, &base).await.map_err(typed)?
    } else {
        Vec::new()
    };

    let mut managers: Vec<Person> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(person.key().to_ascii_lowercase());
    let mut current = base;
    for level in 0..if wide { MAX_LEVELS } else { 1 } {
        let found = match manager_of(api, &current).await {
            Ok(m) => m,
            Err(e) if level == 0 => return Err(typed(e)),
            Err(e) => {
                // a higher level we can not see, what we have is still usefull
                tracing::debug!("org chain stops at level {level}: {e:#}");
                None
            }
        };
        let Some(m) = found else { break };
        if !seen.insert(m.key().to_ascii_lowercase()) {
            tracing::debug!("org chain has a loop, stopped");
            break;
        }
        let next = base_on(route, Some(m.key()));
        managers.push(m);
        match next {
            Ok(n) => current = n,
            Err(_) => break,
        }
    }

    let peers = match managers.first().filter(|_| wide) {
        Some(m) => match base_on(route, Some(m.key())) {
            Ok(b) => reports_of(api, route, &b).await.unwrap_or_else(|e| {
                tracing::debug!("no peers: {e:#}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        },
        None => Vec::new(),
    }
    .into_iter()
    .filter(|p| !p.same(&person))
    .collect();

    Ok(OrgView {
        managers,
        person,
        peers,
        reports,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;
    use serde_json::json;

    fn p(id: &str, name: &str) -> Value {
        json!({"Id": id, "DisplayName": name, "Mail": format!("{id}@x.com"), "JobTitle": "Dev"})
    }

    #[test]
    fn chain_of_me() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/directreports",
                Ok(json!({"value": [p("r1", "Rik")]})),
            ),
            ("/api/beta/me/manager", Ok(p("m1", "Mia"))),
            ("/api/beta/users/m1/manager", Ok(p("m2", "Max"))),
            ("/api/beta/users/m2/manager", Err(404)),
            (
                "/api/beta/users/m1/directreports",
                Ok(json!({"value": [
                    {"Id": "ME@tenant", "DisplayName": "Me"}, p("peer", "Piet"), {"DisplayName": "no id"}
                ]})),
            ),
            (
                "/api/beta/me",
                Ok(json!({"Id": "me@tenant", "DisplayName": "Me", "EmailAddress": "me@x.com"})),
            ),
        ]);
        let v = block_on(chain(&api, None)).unwrap();
        assert_eq!(v.person.address, "me@x.com");
        let names: Vec<_> = v.managers.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Mia", "Max"]);
        assert_eq!(v.peers.len(), 1);
        assert_eq!(v.peers[0].name, "Piet");
        assert_eq!(v.reports[0].title, "Dev");
        // the /me itself without $select
        assert_eq!(api.paths()[0], "/api/beta/me");
    }

    #[test]
    fn loops_and_depth_are_bounded() {
        let api = Routes::new(vec![
            (
                "/api/beta/users/a%40x.com/directreports",
                Ok(json!({"value": []})),
            ),
            ("/api/beta/users/a%40x.com/manager", Ok(p("b", "B"))),
            ("/api/beta/users/b/manager", Ok(p("a", "A again"))),
            ("/api/beta/users/b/directreports", Err(500)),
            // last: a prefix of the two above, the first match wins
            ("/api/beta/users/a%40x.com", Ok(p("a", "A"))),
        ]);
        let v = block_on(chain(&api, Some("a@x.com"))).unwrap();
        // the outlook api has no JobTitle, a $select with it gave http 400
        assert!(api.paths().iter().all(|p| !p.contains("$select")), "{:?}", api.paths());
        assert_eq!(v.managers.len(), 1);
        assert!(v.peers.is_empty());

        // a manager every level, a new one each time: stops at 10
        struct Endless(std::sync::atomic::AtomicUsize);
        impl MailApi for Endless {
            async fn get_json(&self, _: &str) -> Result<Value> {
                unreachable!()
            }
            async fn request(&self, r: FetchRequest) -> Result<Option<Value>> {
                if r.path.ends_with("/directreports") {
                    return Ok(Some(json!({"value": []})));
                }
                let n = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(Some(json!({"Id": format!("u{n}"), "DisplayName": "x"})))
            }
        }
        let v = block_on(chain(&Endless(Default::default()), None)).unwrap();
        assert_eq!(v.managers.len(), MAX_LEVELS);
    }

    #[test]
    fn missing_endpoints_give_org_unavailable() {
        let api = Routes::new(vec![
            ("/api/beta/me/directreports", Err(404)),
            ("/api/beta/me", Ok(json!({"Id": "me", "DisplayName": "Me"}))),
        ]);
        let e = block_on(chain(&api, None)).unwrap_err();
        assert_eq!(
            e.downcast_ref::<OrgUnavailable>(),
            Some(&OrgUnavailable { status: 404 })
        );

        let api = Routes::new(vec![("/api/beta/users/", Err(403))]);
        let e = block_on(chain(&api, Some("someone"))).unwrap_err();
        assert_eq!(
            e.downcast_ref::<OrgUnavailable>().map(|u| u.status),
            Some(403)
        );

        // a server error is no "unavailable"
        let api = Routes::new(vec![("/api/beta/me", Err(503))]);
        let e = block_on(chain(&api, None)).unwrap_err();
        assert!(e.downcast_ref::<OrgUnavailable>().is_none());
    }

    #[test]
    fn top_of_org_has_no_managers() {
        let api = Routes::new(vec![
            ("/api/beta/me/directreports", Ok(json!({"value": []}))),
            ("/api/beta/me/manager", Err(404)),
            ("/api/beta/me", Ok(json!({"Id": "ceo"}))),
        ]);
        let v = block_on(chain(&api, None)).unwrap();
        assert!(v.managers.is_empty() && v.peers.is_empty());
    }

    #[test]
    fn a_card_asks_the_person_and_one_manager() {
        let p = |id: &str, name: &str| json!({"Id": id, "DisplayName": name, "Mail": format!("{id}@x.com")});
        let api = Routes::new(vec![
            ("/api/beta/users/", Err(404)),
            ("https://graph.microsoft.com/v1.0/users/a%40x.com/manager", Ok(p("m1", "Mia"))),
            ("https://graph.microsoft.com/v1.0/users/a%40x.com", Ok(p("a", "Ann"))),
        ]);
        let v = block_on(card(&api, "a@x.com")).unwrap();
        assert_eq!((v.person.name.as_str(), v.managers.len()), ("Ann", 1));
        assert!(v.peers.is_empty() && v.reports.is_empty());
        let graph = api.paths().iter().filter(|p| p.contains("/v1.0/")).count();
        assert_eq!(graph, 2, "{:?}", api.paths());
    }

    #[test]
    fn user_ids_are_checked() {
        for bad in [
            "",
            "a/b",
            "a?b",
            "a#b",
            "a b",
            "a\u{0}b",
            "..",
            "a%2Fb",
            &"x".repeat(400),
        ] {
            assert!(user_base(Some(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(
            user_base(Some("ann@x.com")).unwrap(),
            "/api/beta/users/ann%40x.com"
        );
        assert_eq!(user_base(None).unwrap(), "/api/beta/me");
        // the second route: graph, same checks on the key
        assert_eq!(
            base_on(Route::Graph, None).unwrap(),
            "https://graph.microsoft.com/v1.0/me"
        );
        assert_eq!(
            base_on(Route::Graph, Some("ann@x.com")).unwrap(),
            "https://graph.microsoft.com/v1.0/users/ann%40x.com"
        );
        assert!(base_on(Route::Graph, Some("../x")).is_err());
    }

    #[test]
    fn graph_person_has_phones_company_and_place() {
        let v = serde_json::json!({
            "id": "u1", "displayName": "Ann", "mail": "ann@contoso.com",
            "businessPhones": ["+32 2 555 01 01"], "mobilePhone": "+32 470 00 00 00",
            "companyName": "Contoso", "city": "Brussels", "country": "Belgium"
        });
        let p = parse_person(&v).unwrap();
        assert_eq!(p.phones, ["+32 2 555 01 01", "+32 470 00 00 00"]);
        assert_eq!(p.company, "Contoso");
        assert_eq!(p.location, "Brussels, Belgium");
        // an old cache without the new fields still reads
        let old: Person = serde_json::from_str(
            r#"{"id":"x","name":"B","title":"","department":"","office":"","address":"b@c.com"}"#,
        )
        .unwrap();
        assert!(old.phones.is_empty());
    }
}
