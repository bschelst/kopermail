// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Run an api request with fetch() inside the Outlook page. The request then has the
//! same cookies and goes through the same proxy as the web app itself, nothing is bypassed.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::cdp::Cdp;

/// the page cuts the body here, a mail list page is far below this. A meeting with
/// pictures in its html went over 8 MiB. The cdp pipe takes 96 MiB and json escapes it
/// twice on the way, quotes can make it 4 times bigger: 16 stays under it
/// The memory it can take stays limited: the queue of a session (browser.rs, the
/// slots) lets only a few requests out at once, so not more than a few of those bodies
/// are in memory per account.
pub const MAX_BODY_CHARS: usize = 16 * 1024 * 1024;
/// a big folder through the company proxy can be slow, the page aborts first
const PAGE_ABORT_MS: u64 = 75_000;
const RUST_TIMEOUT: Duration = Duration::from_secs(90);
/// the first piece of a big attachment loads the whole file in the page: 150 MB is
/// ~200 MB of json, that needs more then the normal abort. The page aborts first
const PIECE_ABORT_MS: u64 = 280_000;
const PIECE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Method {
    Get,
    Post,
    Patch,
    Delete,
    /// a piece of a file for an upload session
    Put,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Put => "PUT",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FetchRequest {
    pub method: Method,
    /// path on the page origin, like `/api/beta/me/mailfolders?$top=50`
    pub path: String,
    pub body: Option<Value>,
    /// value for the Prefer header, like `outlook.body-content-type="text"`
    pub prefer: Option<String>,
    /// the answer is a file (a photo): the body comes back as base64
    pub binary: bool,
    /// a piece of a big file: sent as bytes to the upload address in `path`, without
    /// the token (the address carries its own), only to the host of the page
    pub chunk: Option<Chunk>,
    /// the body is plain text (a string value), not json: a mime mail in base64
    pub text_body: bool,
    /// the body is a picture (a contact photo), with the token like any other request
    pub image: Option<ImageBody>,
    /// a slice of the ContentBytes of a big attachment, see `Piece`
    #[serde(default)]
    pub piece: Option<Piece>,
}

/// A slice of a big attachment. The page asks the attachment once, keeps its
/// ContentBytes (base64) and hands them back a slice per call, so no one answer goes
/// over MAX_BODY_CHARS. The answer is {"PieceTotal": n, "PieceData": "..."}, a api that
/// does not know pieces (imap) just gives the whole attachment
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Piece {
    /// in base64 characters, a multiple of 4
    pub offset: u64,
    /// in base64 characters, a multiple of 4, at most MAX_PIECE_CHARS
    pub len: u64,
}

/// the biggest slice, far under MAX_BODY_CHARS
pub const MAX_PIECE_CHARS: u64 = 4 * 1024 * 1024;
/// how long the page keeps a attachment after the last slice was asked
const PIECE_KEEP_MS: u64 = 120_000;

/// Parts the browser or the server could read as a other place: dots, backslash,
/// `;` and `#`, also as %-escape. A `%` itself stays allowed, ids come %-encoded
/// (encode_segment) and a id with a `/` in it has `%2F`, the browser keeps that as is
fn sneaky_path(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    ["..", "\\", ";", "#", "%2e", "%5c"].iter().any(|s| low.contains(s))
}

/// A piece goes only for a plain GET of one attachment of a mail on the page host
fn valid_piece(req: &FetchRequest, p: &Piece) -> bool {
    let path = req.path.split('?').next().unwrap_or_default();
    let one_segment = |s: &str| !s.is_empty() && !s.contains('/');
    let attachment = path.rsplit_once("/attachments/").is_some_and(|(head, id)| {
        one_segment(id) && head.rsplit_once("/messages/").is_some_and(|(_, m)| one_segment(m))
    });
    req.method == Method::Get
        && !sneaky_path(&req.path)
        && req.body.is_none()
        && !req.binary
        && !req.text_body
        && req.chunk.is_none()
        && req.image.is_none()
        && req.path.starts_with("/api/")
        && attachment
        && p.len > 0
        && p.len <= MAX_PIECE_CHARS
        && p.offset.is_multiple_of(4)
        && p.len.is_multiple_of(4)
}

/// A picture to send as the body: only PUT to the photo of a contact, see `fetch_in_page`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImageBody {
    /// the bytes, base64
    pub data: String,
    /// image/jpeg, image/png or image/gif
    pub content_type: String,
}

/// the biggest picture we put, outlook itself takes up to 4 MB
const MAX_IMAGE_B64: usize = 6 * 1024 * 1024;

fn valid_image(img: &ImageBody) -> bool {
    matches!(img.content_type.as_str(), "image/jpeg" | "image/png" | "image/gif")
        && !img.data.is_empty()
        && img.data.len() <= MAX_IMAGE_B64
        && img
            .data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// "/api/beta/me/contacts/<id>/photo/$value", or the same in a contact folder: the
/// only place a picture may go
fn is_contact_photo(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/beta/me/") else {
        return false;
    };
    let Some(id_part) = rest.strip_suffix("/photo/$value") else {
        return false;
    };
    let parts: Vec<&str> = id_part.split('/').collect();
    let ok_id = |id: &str| !id.is_empty() && id.len() <= 512 && !id.contains(['?', '#', '&']);
    match parts.as_slice() {
        ["contacts", id] => ok_id(id),
        ["contactfolders", f, "contacts", id] => ok_id(f) && ok_id(id),
        _ => false,
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Chunk {
    /// the bytes, base64
    pub data: String,
    /// "bytes 0-1999/5000"
    pub range: String,
}

/// "bytes a-b/total" with a <= b < total, nothing else.
fn valid_range(r: &str) -> bool {
    let Some(rest) = r.strip_prefix("bytes ") else {
        return false;
    };
    let Some((span, total)) = rest.split_once('/') else {
        return false;
    };
    let Some((a, b)) = span.split_once('-') else {
        return false;
    };
    match (a.parse::<u64>(), b.parse::<u64>(), total.parse::<u64>()) {
        (Ok(a), Ok(b), Ok(t)) => a <= b && b < t,
        _ => false,
    }
}

/// An upload address: https, no user part, no spaces. The page checks the host.
fn valid_upload_url(u: &str) -> bool {
    url::Url::parse(u).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.host_str().is_some()
    })
}

/// A path that starts like this goes to microsoft graph (onedrive), not to outlook.
pub const GRAPH: &str = "https://graph.microsoft.com/";

/// The graph host next to the page: behind defender for cloud apps it is proxied too.
pub fn graph_host(page_host: &str) -> String {
    if page_host.ends_with(".mcas.ms") {
        "graph.microsoft.com.mcas.ms".into()
    } else {
        "graph.microsoft.com".into()
    }
}

/// Graph is only read, except microsoft to do: its tasks are made, changed and
/// removed here. Nothing else on graph gets written through the page. The search
/// query is a POST too but only reads (onedrive files, sites). Search folders are
/// made under "searchfolders" and removed by their id, nothing else of the mail
/// folders.
/// "/v1.0/me/mailFolders/<id>": one folder by its id, no deeper path and no query
fn is_one_mail_folder(graph_path: &str) -> bool {
    graph_path
        .strip_prefix("/v1.0/me/mailFolders/")
        .is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 512
                && !id.contains(['/', '?', '#', '&'])
                && id != "searchfolders"
        })
}

fn graph_method_allowed(graph_path: &str, method: Method) -> bool {
    const SEARCH_FOLDERS: &str = "/v1.0/me/mailFolders/searchfolders/childFolders";
    match method {
        Method::Get => true,
        Method::Post if graph_path == "/v1.0/search/query" => true,
        Method::Post if graph_path == SEARCH_FOLDERS => true,
        Method::Delete if is_one_mail_folder(graph_path) => true,
        Method::Post | Method::Patch | Method::Delete => graph_path.starts_with("/v1.0/me/todo/"),
        Method::Put => false,
    }
}

/// The graph part of a path ("/v1.0/me/drive/recent"), None when it is no graph path.
pub fn graph_path(path: &str) -> Option<&str> {
    path.strip_prefix(GRAPH)
        .map(|rest| &path[GRAPH.len() - 1..GRAPH.len() + rest.len()])
}

/// The photo of somebody over graph: ".../v1.0/users/<address>/photos/96x96/$value".
pub(crate) fn is_graph_photo(path: &str) -> bool {
    let person = graph_path(path).and_then(|p| p.strip_prefix("/v1.0/users/"));
    person.is_some_and(|p| matches!(p.split('/').collect::<Vec<_>>()[..], [_, "photos", _, "$value"]))
}

/// A path that starts like this is a teams presence question to loki (delve). Only
/// this one path, the query is built by the mail crate and checked here again.
pub const LOKI: &str = "https://loki.delve.office.com/api/v2/presence?";
const LOKI_PATH: &str = "/api/v2/presence?";
const LOKI_ORIGIN: &str = "https://loki.delve.office.com";
/// the persona card config, asked on the host without region: it names the region
pub const LOKI_CONFIG: &str = "https://loki.delve.office.com/api/v1/livepersonacard/configuration";
/// the error of loki when presence goes to the host without region
pub const LOKI_NEEDS_REGION: &str = "DisallowedPathOnTopLevelDomain";
const LOKI_PARAMS: &[&str] = &[
    "userPrincipalName",
    "smtp",
    "personaType",
    "aadObjectId",
    "displayName",
    "recipientType",
];
const LOKI_MAX_QUERY: usize = 2048;

/// only unreserved characters and %XX, so nothing can leave the query value
fn plain_query_value(v: &str) -> bool {
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            c if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~') => i += 1,
            b'%' if b
                .get(i + 1..i + 3)
                .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) =>
            {
                i += 3
            }
            _ => return false,
        }
    }
    true
}

/// The loki part of a path ("/api/v2/presence?smtp=.."), None when it is no presence
/// path or the query has something we did not put there.
pub fn loki_path(path: &str) -> Option<&str> {
    // the config of the persona card, it says the regional host. Only on the host
    // without region, check_loki makes sure of that
    if path == LOKI_CONFIG {
        return Some(&path[LOKI_ORIGIN.len()..]);
    }
    let query = path.strip_prefix(LOKI)?;
    if query.is_empty() || query.len() > LOKI_MAX_QUERY {
        return None;
    }
    let ok = query.split('&').all(|pair| {
        pair.split_once('=')
            .is_some_and(|(k, v)| LOKI_PARAMS.contains(&k) && plain_query_value(v))
    });
    ok.then(|| &path[LOKI.len() - LOKI_PATH.len()..])
}

/// "<region>.loki.delve.office.com", also behind the cloud app proxy (".mcas.ms").
/// The region is 2 to 5 small letters (gbr, eur, nam ..), nothing else.
pub fn valid_loki_host(host: &str) -> bool {
    let base = host.strip_suffix(".mcas.ms").unwrap_or(host);
    // the host without region, the one the page talks to mostly
    base == LOKI_BASE
        || base.strip_suffix(".loki.delve.office.com").is_some_and(|region| {
            (2..=5).contains(&region.len()) && region.bytes().all(|b| b.is_ascii_lowercase())
        })
}

const LOKI_BASE: &str = "loki.delve.office.com";

/// "gbr.loki.delve.office.com(.mcas.ms)", not the host without region
pub fn is_regional_loki(host: &str) -> bool {
    valid_loki_host(host) && host.strip_suffix(".mcas.ms").unwrap_or(host) != LOKI_BASE
}

/// The regional loki host named in the answer of the persona card config, on the same
/// side of the proxy as the page. The answer is only searched for the host name, so a
/// other shape of it does not matter.
pub fn regional_loki_in(answer: &str, page_host: &str) -> Option<String> {
    const TAIL: &str = ".loki.delve.office.com";
    let text = answer.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = text[from..].find(TAIL).map(|i| i + from) {
        from = i + TAIL.len();
        // on bytes: a letter outside ascii before it may not cut a char in two
        let start = text.as_bytes()[..i]
            .iter()
            .rposition(|b| !b.is_ascii_lowercase())
            .map_or(0, |j| j + 1);
        let host = format!("{}{TAIL}", &text[start..i]);
        let host = if page_host.ends_with(".mcas.ms") { format!("{host}.mcas.ms") } else { host };
        if is_regional_loki(&host) {
            return Some(host);
        }
    }
    None
}

/// The loki host without region on the same side of the proxy as the page.
pub fn loki_base_host(page_host: &str) -> String {
    if page_host.ends_with(".mcas.ms") {
        format!("{LOKI_BASE}.mcas.ms")
    } else {
        LOKI_BASE.to_owned()
    }
}

/// The loki host may only be used from a page on the same side of the proxy.
pub fn loki_host_fits(loki: &str, page_host: &str) -> bool {
    valid_loki_host(loki) && loki.ends_with(".mcas.ms") == page_host.ends_with(".mcas.ms")
}

/// The hosts whose harvested tokens are loki tokens for this regional host: the host
/// itself and the same without region (the page takes its loki token mostly there).
pub fn loki_token_hosts(regional: &str) -> Vec<String> {
    let mut hosts = vec![regional.to_owned()];
    // only a regional one has a base host behind it
    let bare = regional.strip_suffix(".mcas.ms").unwrap_or(regional);
    if bare != LOKI_BASE
        && let Some((_, base)) = regional.split_once('.')
    {
        hosts.push(base.to_owned());
    }
    hosts
}

/// The regional loki host the page itself used, learned from its traffic. Each
/// browser start begins empty.
#[derive(Clone, Default)]
pub(crate) struct LokiHost(std::sync::Arc<std::sync::RwLock<Option<String>>>);

impl LokiHost {
    /// true when the host is new, so it gets logged once
    pub fn learn(&self, host: &str) -> bool {
        if !valid_loki_host(host) {
            return false;
        }
        let mut cur = self.0.write().unwrap_or_else(|e| e.into_inner());
        // the first regional one stays: a later request of the page to some other
        // region may not move the token there. The host without region only until a
        // regional one is known. A new browser start learns again.
        if cur.as_deref().is_some_and(|c| is_regional_loki(c) || !is_regional_loki(host)) {
            return false;
        }
        *cur = Some(host.to_owned());
        true
    }

    /// The learned host when it fits the page, else None
    pub fn for_page(&self, page_host: &str) -> Option<String> {
        let cur = self.0.read().unwrap_or_else(|e| e.into_inner());
        // no regional one seen (mostly so): the host without region, where the token is
        cur.clone()
            .filter(|h| loki_host_fits(h, page_host))
            .or_else(|| Some(loki_base_host(page_host)))
    }
}

impl FetchRequest {
    /// A GET for a file, the body of the answer is base64.
    pub fn get_binary(path: impl Into<String>) -> Self {
        Self {
            binary: true,
            ..Self::get(path)
        }
    }

    pub fn get(path: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            path: path.into(),
            body: None,
            prefer: None,
            binary: false,
            chunk: None,
            text_body: false,
            image: None,
            piece: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub status: u16,
    pub body: String,
}

impl FetchResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Result<Value> {
        serde_json::from_str(&self.body).context("response is not json")
    }
}

/// the owa service.svc actions a personal outlook.com account is changed with, and
/// GetFolder and GetItem that only read (the permissions of a folder, the text of a
/// encrypted mail that only owa opens). Nothing else goes to that route
const OWA_ACTIONS: &[&str] = &[
    "CreateItem",
    "UpdateItem",
    "SendItem",
    "MoveItem",
    "DeleteItem",
    "CreateAttachment",
    "GetFolder",
    "GetItem",
];
const OWA_PREFIX: &str = "/owa/service.svc?action=";

/// The action of a owa path ("/owa/service.svc?action=CreateItem&app=Mail"), None for
/// any other path, or a action that is not in the list.
pub fn owa_action(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(OWA_PREFIX)?;
    let action = rest.strip_suffix("&app=Mail")?;
    OWA_ACTIONS.contains(&action).then_some(action)
}

/// The body says the same action as the path, so a change can not travel under the name
/// of a action that only reads.
fn owa_body_fits(action: &str, body: Option<&Value>) -> bool {
    let Some(b) = body else { return false };
    if b["__type"].as_str() != Some(format!("{action}JsonRequest:#Exchange").as_str()) {
        return false;
    }
    action != "GetItem" || get_item_is_one_body(&b["Body"])
}

/// the fields the encrypted mail may ask, the body in its forms and the rights state
const GET_ITEM_FIELDS: &[&str] = &["Body", "NormalizedBody", "UniqueBody", "RightsManagementLicenseData"];

/// GetItem only as the encrypted mail needs it: one mail, its id and its body. Not a
/// whole mailbox in one go, not as MIME
fn get_item_is_one_body(body: &Value) -> bool {
    let shape = &body["ItemShape"];
    let props = shape["AdditionalProperties"].as_array();
    let known = |p: &Value| {
        p["FieldURI"].as_str().is_some_and(|f| GET_ITEM_FIELDS.contains(&f))
            && only_keys(p, &["__type", "FieldURI"])
            && p.get("__type").is_none_or(|t| t == "PropertyUri:#Exchange")
    };
    // no other key: a named shape or a extended property could ask more then the body
    only_keys(body, &["__type", "ItemShape", "ItemIds"])
        && only_keys(shape, &["__type", "BaseShape", "BodyType", "IncludeMimeContent", "ClientSupportsIrm", "AdditionalProperties"])
        && shape.get("ClientSupportsIrm").is_none_or(Value::is_boolean)
        && body["ItemIds"].as_array().is_some_and(|ids| ids.len() == 1)
        && shape["BaseShape"] == "IdOnly"
        && shape.get("IncludeMimeContent").is_none_or(|m| m == &Value::Bool(false))
        && props.is_some_and(|p| !p.is_empty() && p.len() <= GET_ITEM_FIELDS.len() && p.iter().all(known))
}

/// A object with no key outside the list.
fn only_keys(v: &Value, allowed: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
}

/// The owa path of a action, the same shape the web app uses.
pub fn owa_path(action: &str) -> String {
    format!("{OWA_PREFIX}{action}&app=Mail")
}

/// Only same-origin paths. `//host` or a full url would send our token somewhere else.
/// The prefer value goes in a header, so no line breaks.
fn validate_prefer(prefer: Option<&str>) -> Result<()> {
    match prefer {
        Some(p) if p.len() > 200 || p.chars().any(|c| c.is_control()) => bail!("bad prefer header"),
        _ => Ok(()),
    }
}

pub fn validate_path(path: &str) -> Result<()> {
    if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
        bail!("only a path on the page origin is allowed");
    }
    if path.chars().any(|c| c.is_control() || c == ' ') {
        bail!("path has control characters or spaces");
    }
    if has_dot_segment(path) {
        bail!("path goes up a folder");
    }
    Ok(())
}

/// A "." or ".." part, also written as %2e. The browser resolves those before it sends,
/// so "/me/todo/../messages" would pass the check on its start and land somewhere else.
fn has_dot_segment(path: &str) -> bool {
    path.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .replace("%2e", ".")
        .replace("%2f", "/")
        .replace("%5c", "/")
        .split('/')
        .any(|part| part == "." || part == "..")
}

/// Where the bytes of a onedrive file are: graph gives a short lived download address
/// (@microsoft.graph.downloadUrl) on one of these. Only those hosts, only for a /content
/// request, and the script asks it without token and without cookies.
const FILE_HOSTS: [&str; 3] = ["sharepoint.com", "files.1drv.com", "livefilestore.com"];

/// A GET of the bytes of a drive item, the only graph request that may end on a file host.
fn drive_content(req: &FetchRequest, graph_path: &str) -> bool {
    let path = graph_path.split('?').next().unwrap_or_default();
    req.method == Method::Get && req.binary && req.body.is_none() && path.ends_with("/content")
}

/// The arguments go in as one json literal, so no value can break out of the script.
/// `host` is the outlook host the token belongs to: when the page moved on to another
/// site meanwhile, the script stops before the token goes anywhere.
/// `loki` is the regional loki host, only used for a presence path.
fn script(req: &FetchRequest, bearer: &str, host: &str, loki: Option<&str>) -> String {
    // a graph request: its own host, its own path, no cookies (the token is enough)
    let graph = graph_path(&req.path).map(|p| (graph_host(host), p.to_owned()));
    // the same for loki, but only to the host the page used itself
    let loki = loki_path(&req.path)
        .zip(loki)
        .map(|(p, h)| (h.to_owned(), p.to_owned()));
    let file_hosts = graph
        .as_ref()
        .is_some_and(|g| drive_content(req, &g.1))
        .then_some(FILE_HOSTS);
    let remote_path = graph.as_ref().or(loki.as_ref()).map(|g| g.1.clone());
    let args = json!({
        "owa": owa_action(&req.path),
        "host": host,
        "graph": graph.as_ref().map(|g| g.0.clone()),
        "loki": loki.as_ref().map(|l| l.0.clone()),
        "path": remote_path.unwrap_or_else(|| req.path.clone()),
        "method": req.method.as_str(),
        "bearer": bearer,
        "body": match (&req.body, req.text_body) {
            (Some(Value::String(t)), true) => Some(t.clone()),
            (b, _) => b.as_ref().map(Value::to_string),
        },
        "textBody": req.text_body,
        "max": MAX_BODY_CHARS,
        "abortMs": if req.piece.is_some() { PIECE_ABORT_MS } else { PAGE_ABORT_MS },
        "prefer": req.prefer,
        "binary": req.binary,
        "fileHosts": file_hosts,
        "chunk": req.chunk.as_ref().map(|c| json!({"data": c.data, "range": c.range})),
        "image": req.image.as_ref().map(|i| json!({"data": i.data, "type": i.content_type})),
        "piece": req.piece.map(|p| json!({"offset": p.offset, "len": p.len})),
        "keepMs": PIECE_KEEP_MS,
    });
    format!(
        r#"(async (a) => {{
  if (location.hostname.toLowerCase() !== a.host) return {{ status: 0, body: "", moved: true }};
  const remote = a.graph ?? a.loki;
  let url = remote !== null ? "https://" + remote + a.path : a.path;
  const credentials = remote !== null ? "omit" : "include";
  // a personal outlook.com token is the whole header value (MSAuth1.0), the rest Bearer
  const auth = a.loki === null && a.bearer.startsWith("MSAuth1.0 ") ? a.bearer : "Bearer " + a.bearer;
  let headers = {{ "Authorization": auth, "Accept": "application/json" }};
  let body = a.body ?? undefined;
  if (a.chunk !== null) {{
    // a piece of a big file: only to the host of this page, never with the token
    const u = new URL(a.path, location.href);
    if (u.protocol !== "https:" || u.hostname.toLowerCase() !== location.hostname.toLowerCase()) return {{ status: 0, body: "", moved: true }};
    url = u.href;
    headers = {{ "Content-Range": a.chunk.range, "Content-Type": "application/octet-stream" }};
    const bin = atob(a.chunk.data);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    body = bytes;
  }} else if (a.image !== null) {{
    // a contact photo: the bytes as the body, with the token like any request
    headers["Content-Type"] = a.image.type;
    const bin = atob(a.image.data);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    body = bytes;
  }} else if (a.owa !== null) {{
    // the route of the outlook.com web app: its canary cookie goes in a header, the
    // action too, like the page does it itself
    const m = document.cookie.match(/(?:^|;\s*)X-OWA-CANARY=([^;]*)/i);
    if (m) headers["X-OWA-CANARY"] = decodeURIComponent(m[1]);
    else a.noCanary = true;
    headers["Action"] = a.owa;
    headers["X-Req-Source"] = "Mail";
    headers["Content-Type"] = "application/json; charset=utf-8";
  }} else if (a.loki !== null) {{
    // presence: the same client headers the persona card of the web app sends
    headers["X-ClientType"] = "OneOutlook";
    headers["X-ClientFeature"] = "LivePersonaCard";
    headers["X-ClientScenario"] = "RichPresence";
    headers["X-ClientArchitectureVersion"] = "v2";
  }} else {{
    if (a.body !== null) headers["Content-Type"] = a.textBody ? "text/plain" : "application/json";
    if (a.prefer !== null) headers["Prefer"] = a.prefer;
  }}
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), a.abortMs);
  try {{
    // loki never redirects: one that does is not followed, with the token or without
    const redirect = a.loki !== null ? "error" : "follow";
    let target = url;
    let opts = {{ method: a.method, headers, body, credentials, redirect, signal: ctl.signal }};
    if (a.fileHosts !== null) {{
      // a onedrive file: /content redirects and that is not allowed from a page with the
      // token (cors). Graph gives the short lived download address, that one is asked
      // without token and without cookies, and only when it is on a known file host
      const meta = await fetch(url.replace(/\/content$/, "?select=id,@microsoft.graph.downloadUrl"),
        {{ method: "GET", headers, credentials, redirect: "error", signal: ctl.signal }});
      if (!meta.ok) return {{ status: meta.status, body: (await meta.text()).slice(0, a.max) }};
      const dl = (await meta.json())["@microsoft.graph.downloadUrl"];
      if (typeof dl !== "string") return {{ status: 0, body: "", offsite: true }};
      const f = new URL(dl);
      // behind the company proxy the address is proxied too, that stays so
      const h = f.hostname.toLowerCase().replace(/\.mcas\.ms$/, "");
      const known = a.fileHosts.some((d) => h === d || h.endsWith("." + d));
      if (f.protocol !== "https:" || f.username !== "" || f.password !== "" || !known) return {{ status: 0, body: "", offsite: true }};
      target = f.href;
      opts = {{ method: "GET", credentials: "omit", redirect: "error", signal: ctl.signal }};
    }}
    if (a.piece !== null) {{
      // a big attachment: asked once, then handed back in slices. Kept a short while
      // only, and not more then 2 at once, a big one takes a lot of memory
      const box = (window.__koPieces ??= new Map());
      let e = box.get(url);
      // a later slice of a file the page let go: say so, Rust starts over once in
      // stead of fetching the whole file again for every slice
      if (e === undefined && a.piece.offset > 0) return {{ status: 200, body: JSON.stringify({{ PieceGone: true }}) }};
      if (e === undefined || a.piece.offset === 0) {{
        const r = await fetch(target, opts);
        if (!r.ok) return {{ status: r.status, body: (await r.text()).slice(0, a.max) }};
        const j = await r.json();
        const b = j.ContentBytes ?? j.contentBytes;
        if (typeof b !== "string") return {{ status: 502, body: "" }};
        if (e !== undefined) clearTimeout(e.timer);
        box.delete(url);
        while (box.size >= 2) {{
          const k = box.keys().next().value;
          clearTimeout(box.get(k).timer);
          box.delete(k);
        }}
        e = {{ b, timer: 0 }};
        box.set(url, e);
      }}
      clearTimeout(e.timer);
      const part = e.b.slice(a.piece.offset, a.piece.offset + a.piece.len);
      const total = e.b.length;
      if (a.piece.offset + part.length >= total) box.delete(url);
      else e.timer = setTimeout(() => box.delete(url), a.keepMs);
      return {{ status: 200, body: JSON.stringify({{ PieceTotal: total, PieceData: part }}) }};
    }}
    const r = await fetch(target, opts);
    // graph may redirect (308, the archive does it): the browser follows, but the answer
    // only counts when it ended on https at the same graph host
    if (remote !== null && r.redirected) {{
      const f = new URL(r.url);
      if (f.protocol !== "https:" || f.hostname.toLowerCase() !== remote) return {{ status: 0, body: "", offsite: true }};
    }}
    if (a.binary) {{
      const buf = new Uint8Array(await r.arrayBuffer());
      // a file bigger than the limit is cut, base64 grows it by a third
      if (buf.length * 4 / 3 > a.max) return {{ status: 413, body: "" }};
      let bin = "";
      for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode.apply(null, buf.subarray(i, i + 0x8000));
      return {{ status: r.status, body: btoa(bin) }};
    }}
    const text = await r.text();
    return {{ status: r.status, body: text.slice(0, a.max), noCanary: a.noCanary === true }};
  }} finally {{
    clearTimeout(timer);
  }}
}})({args})"#
    )
}

pub(crate) async fn fetch_in_page(
    cdp: &Cdp,
    session: &str,
    req: &FetchRequest,
    bearer: &str,
    host: &str,
    loki: Option<&str>,
) -> Result<FetchResponse> {
    match &req.chunk {
        // an upload address is a whole url, the page only sends it to its own host
        Some(c) => {
            if !valid_upload_url(&req.path) || !valid_range(&c.range) || req.method != Method::Put {
                bail!("not a valid upload piece");
            }
        }
        // loki: only a plain GET of presence, to the regional host the page used
        None if req.path.starts_with(LOKI) || req.path == LOKI_CONFIG => {
            check_loki(req, host, loki)?
        }
        // graph: only reading, and the rest of the path checked like any other
        None if req.path.starts_with("/owa/") => {
            let fits = owa_action(&req.path).is_some_and(|a| owa_body_fits(a, req.body.as_ref()));
            if !fits || req.method != Method::Post {
                bail!("only the known owa changes go to service.svc");
            }
        }
        None => match graph_path(&req.path) {
            Some(g) => {
                if !graph_method_allowed(g, req.method) {
                    bail!("graph is only read, writing only to to do");
                }
                validate_path(g)?
            }
            None => validate_path(&req.path)?,
        },
    }
    if let Some(p) = &req.piece
        && !valid_piece(req, p)
    {
        bail!("a piece only of one attachment of a mail");
    }
    if let Some(img) = &req.image
        && (req.method != Method::Put
            || !is_contact_photo(&req.path)
            || !valid_image(img)
            || req.chunk.is_some())
    {
        bail!("a picture only goes to the photo of a contact");
    }
    validate_prefer(req.prefer.as_deref())?;
    // a loki host goes into the script only for a presence path
    let loki = loki.filter(|_| req.chunk.is_none() && loki_path(&req.path).is_some());
    let timeout = if req.piece.is_some() { PIECE_TIMEOUT } else { RUST_TIMEOUT };
    let params = json!({
        "expression": script(req, bearer, host, loki),
        "awaitPromise": true,
        "returnByValue": true,
    });
    let out = cdp
        .call_with_timeout("Runtime.evaluate", params, Some(session), timeout)
        .await?;
    parse_result(&out)
}

/// A presence request: GET, no body or extras, a query we know and a loki host that
/// was learned from the page and fits it.
fn check_loki(req: &FetchRequest, page_host: &str, loki: Option<&str>) -> Result<()> {
    if loki_path(&req.path).is_none() {
        bail!("only the presence path goes to loki");
    }
    if req.method != Method::Get
        || req.body.is_some()
        || req.text_body
        || req.binary
        || req.prefer.is_some()
        || req.image.is_some()
    {
        bail!("loki is only read, a plain GET");
    }
    // the config only on the host without region, where the page asks it too
    if req.path == LOKI_CONFIG && loki.is_some_and(is_regional_loki) {
        bail!("the persona card config is only asked without region");
    }
    match loki {
        Some(h) if loki_host_fits(h, page_host) => Ok(()),
        _ => bail!("presence not available yet"),
    }
}

fn parse_result(out: &Value) -> Result<FetchResponse> {
    if let Some(ex) = out.get("exceptionDetails") {
        // the exception text is from fetch(), a network or cors error, no mail data in it
        let text = ex["exception"]["description"]
            .as_str()
            .or_else(|| ex["text"].as_str())
            .unwrap_or("unknown error");
        bail!(
            "fetch in page failed: {}",
            text.lines().next().unwrap_or(text)
        );
    }
    let value = &out["result"]["value"];
    if value["moved"].as_bool() == Some(true) {
        bail!("the outlook page went to another site, nothing was sent");
    }
    if value["offsite"].as_bool() == Some(true) {
        bail!("graph or loki redirected to another host, the answer was dropped");
    }
    if value["noCanary"].as_bool() == Some(true) {
        // the request went without it, the answer says if the server wanted it
        tracing::info!("owa: no X-OWA-CANARY cookie readable in the page, sent without");
    }
    let status = value["status"]
        .as_u64()
        .and_then(|s| u16::try_from(s).ok())
        .context("fetch gave no status")?;
    let body = value["body"].as_str().unwrap_or_default().to_owned();
    Ok(FetchResponse { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_pieces_are_checked() {
        assert!(valid_range("bytes 0-1999/5000"));
        assert!(!valid_range("bytes 10-5/50"));
        assert!(!valid_range("bytes 0-50/50"));
        assert!(!valid_range("bytes 0-1\r\nX: y/9"));
        assert!(valid_upload_url(
            "https://outlook.office.com/api/v2.0/x?authtoken=1"
        ));
        assert!(!valid_upload_url("http://outlook.office.com/x"));
        assert!(!valid_upload_url("https://user:pw@evil.example/x"));
        assert!(!valid_upload_url("/api/beta/me"));
    }

    #[test]
    fn owa_paths_are_only_the_known_actions() {
        assert_eq!(owa_action(&owa_path("CreateItem")), Some("CreateItem"));
        assert_eq!(owa_action("/owa/service.svc?action=UpdateItem&app=Mail"), Some("UpdateItem"));
        assert_eq!(owa_action("/owa/service.svc?action=FindItem&app=Mail"), None);
        assert_eq!(owa_action("/owa/service.svc?action=GetItem&app=Mail"), Some("GetItem"));
        let get = |ids: Value, shape: Value| {
            json!({"__type": "GetItemJsonRequest:#Exchange", "Body": {"ItemIds": ids, "ItemShape": shape}})
        };
        let body_only = json!({"BaseShape": "IdOnly", "AdditionalProperties": [{"FieldURI": "Body"}]});
        assert!(owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), body_only.clone()))));
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}, {"Id": "b"}]), body_only))));
        let mime = json!({"BaseShape": "IdOnly", "IncludeMimeContent": true, "AdditionalProperties": [{"FieldURI": "Body"}]});
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), mime))));
        let all = json!({"BaseShape": "AllProperties", "AdditionalProperties": [{"FieldURI": "Body"}]});
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), all))));
        let irm = json!({"BaseShape": "IdOnly", "ClientSupportsIrm": true, "AdditionalProperties": [
            {"FieldURI": "NormalizedBody"}, {"FieldURI": "RightsManagementLicenseData"}]});
        assert!(owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), irm))));
        let other = json!({"BaseShape": "IdOnly", "AdditionalProperties": [{"FieldURI": "Body"}, {"FieldURI": "Attachments"}]});
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), other))));
        let named = json!({"BaseShape": "IdOnly", "ShapeName": "ItemNormalizedBody", "AdditionalProperties": [{"FieldURI": "Body"}]});
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), named))));
        let extended = json!({"BaseShape": "IdOnly", "AdditionalProperties": [
            {"__type": "ExtendedPropertyUri:#Exchange", "FieldURI": "Body", "PropertyTag": "0x1000"}]});
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), extended))));
        let none = json!({"BaseShape": "IdOnly", "AdditionalProperties": []});
        assert!(!owa_body_fits("GetItem", Some(&get(json!([{"Id": "a"}]), none))));
        assert_eq!(owa_action("/owa/service.svc?action=GetFolder&app=Mail"), Some("GetFolder"));
        let body = json!({ "__type": "UpdateFolderJsonRequest:#Exchange" });
        assert!(!owa_body_fits("GetFolder", Some(&body)));
        assert!(owa_body_fits("UpdateFolder", Some(&body)));
        assert!(!owa_body_fits("GetFolder", None));
        // changing a permission is not there on purpose
        assert_eq!(owa_action("/owa/service.svc?action=UpdateFolder&app=Mail"), None);
        assert_eq!(owa_action("/owa/service.svc?action=CreateItem&app=Mail&x=1"), None);
        assert_eq!(owa_action("/api/beta/me"), None);
        assert!(validate_path(&owa_path("SendItem")).is_ok());
    }

    #[test]
    fn path_validation() {
        assert!(validate_path("/api/beta/me/mailfolders?$top=10").is_ok());
        assert!(validate_path("https://evil.example/x").is_err());
        assert!(validate_path("//evil.example/x").is_err());
        assert!(validate_path("/\\evil").is_err());
        assert!(validate_path("/a b").is_err());
        assert!(validate_path("/a\nb").is_err());
        assert!(validate_path("api/x").is_err());
        for up in [
            "/v1.0/me/todo/../messages/x",
            "/v1.0/me/todo/%2e%2E/messages/x",
            "/v1.0/me/todo/.%2e/messages/x",
            "/v1.0/me/todo/a%2f..%2Fb",
            "/v1.0/me/todo/..%5cmessages",
            "/v1.0/me/todo/./x",
            "/v1.0/me/todo/..?a=1",
            "/..",
        ] {
            assert!(validate_path(up).is_err(), "{up}");
        }
        // dots in a name or in the query are fine
        assert!(validate_path("/v1.0/me/todo/lists/a..b/tasks").is_ok());
        assert!(validate_path("/v1.0/sites/x.sharepoint.com").is_ok());
        assert!(validate_path("/api/beta/me/messages?$search=a/../b").is_ok());
    }

    #[test]
    fn prefer_header_validation() {
        assert!(validate_prefer(Some("outlook.body-content-type=\"text\"")).is_ok());
        assert!(validate_prefer(Some("a\r\nX-Evil: 1")).is_err());
        assert!(validate_prefer(None).is_ok());
    }

    #[test]
    fn script_embeds_args_as_json() {
        let req = FetchRequest::get("/api/x\"); alert(1); (\"");
        let s = script(&req, "tok\"en", "outlook.office.com", None);
        assert!(s.contains("location.hostname.toLowerCase() !== a.host"));
        assert!(s.contains("r.redirected"));
        // the quotes are escaped inside the json literal, not raw in the code
        assert!(s.contains(r#""path":"/api/x\"); alert(1); (\"""#));
        assert!(s.contains(r#""bearer":"tok\"en""#));
        assert!(s.trim_end().ends_with("})"));
    }

    #[test]
    fn a_piece_only_for_one_attachment_of_a_mail() {
        let p = Piece { offset: 0, len: MAX_PIECE_CHARS };
        let req = |path: &str| FetchRequest { piece: Some(p), ..FetchRequest::get(path) };
        let ok = req("/api/beta/me/messages/m1/attachments/a1");
        assert!(valid_piece(&ok, &p));
        assert!(script(&ok, "t", "outlook.office.com", None).contains("__koPieces"));
        for bad in [
            "/api/beta/me/messages/m1",
            "/api/beta/me/messages/m1/attachments/",
            "/api/beta/me/messages/m1/attachments/a1/$value",
            "/api/beta/me/events/e1/attachments/a1",
            "/owa/service.svc?action=GetItem&app=Mail",
            "/api/beta/me/messages/m1/x/attachments/a1",
            "/api/beta/me/messages//attachments/a1",
            "/api/beta/me/messages/m1/attachments/..",
            "/api/beta/me/messages/../attachments/a1",
            "/api/beta/me/messages/m1/attachments/%2e%2e",
            "/api/beta/me/messages/m1/attachments/%2E.",
            "/api/beta/me/messages/m1/attachments/a1%5c..",
            "/api/beta/me/messages/m1\\..\\x/attachments/a1",
            "/api/beta/me/messages/m1/attachments/a1;x",
            "/api/beta/me/messages/m1/attachments/a1#x",
        ] {
            assert!(!valid_piece(&req(bad), &p), "{bad}");
        }
        // real ids: base64 with = - _ and %-encoded / + =, in a folder too
        for good in [
            "/api/beta/me/messages/AAMkAGI2-x_y=/attachments/AAMkAGI2-AQ_z=",
            "/api/beta/me/messages/AAMk%2Fx%2By%3D/attachments/AAMk%2Fa%2Bb%3D",
            "/api/beta/me/mailfolders/inbox/messages/m1/attachments/a1",
        ] {
            assert!(valid_piece(&req(good), &p), "{good}");
        }
        let s = script(&ok, "t", "outlook.office.com", None);
        assert!(s.contains("PieceGone"));
        let post = FetchRequest { method: Method::Post, ..ok.clone() };
        assert!(!valid_piece(&post, &p));
        for q in [
            Piece { offset: 2, len: 4 },
            Piece { offset: 0, len: 6 },
            Piece { offset: 0, len: 0 },
            Piece { offset: 0, len: MAX_PIECE_CHARS + 4 },
        ] {
            assert!(!valid_piece(&ok, &q), "{q:?}");
        }
        // a old request without the field still reads
        let old: FetchRequest = serde_json::from_value(json!({
            "method": "Get", "path": "/api/x", "body": null, "prefer": null,
            "binary": false, "chunk": null, "text_body": false, "image": null
        }))
        .unwrap();
        assert!(old.piece.is_none());
    }

    #[test]
    fn only_the_bytes_of_a_drive_file_may_come_from_a_file_host() {
        let content = format!("{GRAPH}v1.0/drives/b!x/items/01AB/content");
        let s = script(&FetchRequest::get_binary(content.clone()), "t", "outlook.office.com", None);
        assert!(s.contains(r#""fileHosts":["sharepoint.com","files.1drv.com","livefilestore.com"]"#));
        // the same path as text, a list or a write: graph host only, like before
        for req in [
            FetchRequest::get(content),
            FetchRequest::get_binary(format!("{GRAPH}v1.0/me/drive/root/children")),
            FetchRequest::get_binary(format!("{GRAPH}v1.0/me/messages/1/$value")),
        ] {
            let s = script(&req, "t", "outlook.office.com", None);
            assert!(s.contains(r#""fileHosts":null"#), "{}", req.path);
        }
    }

    #[test]
    fn parses_results_and_exceptions() {
        let ok = json!({"result": {"type": "object", "value": {"status": 200, "body": "{}"}}});
        let r = parse_result(&ok).unwrap();
        assert!(r.is_success());
        let moved = json!({"result": {"value": {"status": 0, "body": "", "moved": true}}});
        assert!(parse_result(&moved).is_err());
        let off = json!({"result": {"value": {"status": 0, "body": "", "offsite": true}}});
        assert!(parse_result(&off).is_err());
        assert!(r.json().unwrap().is_object());

        let err = json!({"exceptionDetails": {"text": "Uncaught", "exception": {"description": "TypeError: Failed to fetch\n    at x"}}});
        let e = parse_result(&err).unwrap_err().to_string();
        assert!(e.contains("Failed to fetch") && !e.contains("at x"));

        assert!(parse_result(&json!({"result": {"value": {}}})).is_err());
    }

    #[test]
    fn graph_writes_only_to_todo() {
        assert!(graph_method_allowed("/v1.0/me/drive/recent", Method::Get));
        assert!(graph_method_allowed(
            "/v1.0/me/todo/lists/x/tasks",
            Method::Post
        ));
        assert!(graph_method_allowed(
            "/v1.0/me/todo/lists/x/tasks/y",
            Method::Patch
        ));
        assert!(graph_method_allowed(
            "/v1.0/me/todo/lists/x/tasks/y",
            Method::Delete
        ));
        assert!(!graph_method_allowed("/v1.0/me/sendMail", Method::Post));
        assert!(!graph_method_allowed(
            "/v1.0/me/drive/items/x",
            Method::Delete
        ));
        assert!(!graph_method_allowed("/v1.0/me/todo/lists", Method::Put));
        assert!(!graph_method_allowed("/v1.0/me/todox/lists", Method::Post));
        assert!(graph_method_allowed("/v1.0/search/query", Method::Post));
        assert!(!graph_method_allowed("/v1.0/search/query", Method::Patch));
        assert!(!graph_method_allowed("/v1.0/search/queryx", Method::Post));
        // search folders: made under searchfolders, removed one by one
        assert!(graph_method_allowed(
            "/v1.0/me/mailFolders/searchfolders/childFolders",
            Method::Post
        ));
        assert!(graph_method_allowed("/v1.0/me/mailFolders/AAMkSF1", Method::Delete));
        assert!(!graph_method_allowed("/v1.0/me/mailFolders/inbox/childFolders", Method::Post));
        assert!(!graph_method_allowed("/v1.0/me/mailFolders/a/messages/b", Method::Delete));
        assert!(!graph_method_allowed("/v1.0/me/mailFolders/searchfolders", Method::Delete));
        assert!(!graph_method_allowed("/v1.0/me/mailFolders/AAMk", Method::Patch));
    }

    #[test]
    fn a_graph_photo_is_only_the_photo_of_a_person() {
        let on = |rest: &str| is_graph_photo(&format!("{GRAPH}v1.0/{rest}"));
        assert!(on("users/a%40b.be/photos/96x96/$value"));
        assert!(!on("users/a%40b.be/photos/96x96"));
        assert!(!on("users/a%40b.be/manager"));
        assert!(!on("me/drive/root:/photos/96x96/$value"));
        assert!(!is_graph_photo("/api/beta/users/a%40b.be/photos/96x96/$value"));
    }

    #[test]
    fn pictures_only_go_to_a_contact_photo() {
        assert!(is_contact_photo("/api/beta/me/contacts/AAMk1/photo/$value"));
        assert!(is_contact_photo(
            "/api/beta/me/contactfolders/F1/contacts/AAMk1/photo/$value"
        ));
        assert!(!is_contact_photo("/api/beta/me/photo/$value"));
        assert!(!is_contact_photo("/api/beta/me/contacts//photo/$value"));
        assert!(!is_contact_photo("/api/beta/me/messages/x/photo/$value"));
        assert!(!is_contact_photo("/api/beta/users/x/contacts/a/photo/$value"));
        let img = |t: &str, d: &str| ImageBody {
            data: d.into(),
            content_type: t.into(),
        };
        assert!(valid_image(&img("image/jpeg", "/9j/4AAQ==")));
        assert!(!valid_image(&img("text/html", "PGh0bWw+")));
        assert!(!valid_image(&img("image/png", "")));
        assert!(!valid_image(&img("image/png", "ab\"cd")));
    }

    #[test]
    fn graph_requests_stay_on_graph() {
        assert_eq!(
            graph_path("https://graph.microsoft.com/v1.0/me/drive/recent"),
            Some("/v1.0/me/drive/recent")
        );
        assert_eq!(graph_path("/api/beta/me"), None);
        assert_eq!(
            graph_path("https://graph.microsoft.com.evil.example/x"),
            None
        );
        assert_eq!(
            graph_host("outlook.cloud.microsoft.mcas.ms"),
            "graph.microsoft.com.mcas.ms"
        );
        assert_eq!(graph_host("outlook.office.com"), "graph.microsoft.com");
        // the script goes to graph without cookies, and only there
        let req = FetchRequest::get("https://graph.microsoft.com/v1.0/me/drive/recent");
        let js = script(&req, "t", "outlook.office.com", None);
        assert!(js.contains("\"graph\":\"graph.microsoft.com\""));
        assert!(js.contains("\"path\":\"/v1.0/me/drive/recent\""));
        assert!(js.contains("\"omit\""));
        // any other whole url is still refused
        assert!(validate_path("https://evil.example/x").is_err());
    }

    const Q: &str = "userPrincipalName=a%40x.com&smtp=a%40x.com&personaType=User";

    #[test]
    fn the_region_comes_from_the_config_answer() {
        let answer = r#"{"x":1,"LokiUrl":"https://GBR.loki.delve.office.com/","y":"loki.delve.office.com"}"#;
        assert_eq!(
            regional_loki_in(answer, "outlook.office.com").as_deref(),
            Some("gbr.loki.delve.office.com")
        );
        assert_eq!(
            regional_loki_in(answer, "outlook.office.com.mcas.ms").as_deref(),
            Some("gbr.loki.delve.office.com.mcas.ms")
        );
        // no region in it, or a region that is no region
        assert_eq!(regional_loki_in(r#"{"u":"https://loki.delve.office.com"}"#, "outlook.office.com"), None);
        assert_eq!(regional_loki_in("toolongregion.loki.delve.office.com", "outlook.office.com"), None);
        // a non ascii letter in front is no panic, only no region
        assert_eq!(regional_loki_in("é.loki.delve.office.com éabc.loki.delve.office.com", "outlook.office.com").as_deref(), Some("abc.loki.delve.office.com"));
        // the config only goes to the path we know
        assert!(loki_path(LOKI_CONFIG).is_some());
        assert!(loki_path(&format!("{LOKI_CONFIG}?x=1")).is_none());
    }

    #[test]
    fn a_regional_loki_host_replaces_the_base_one() {
        let l = LokiHost::default();
        assert!(l.learn("loki.delve.office.com"));
        assert!(l.learn("gbr.loki.delve.office.com"));
        // the first regional one stays
        assert!(!l.learn("nam.loki.delve.office.com"));
        assert!(!l.learn("loki.delve.office.com"));
        assert_eq!(l.for_page("outlook.office.com").as_deref(), Some("gbr.loki.delve.office.com"));
    }

    #[test]
    fn loki_path_is_only_presence() {
        assert!(LOKI.ends_with(LOKI_PATH));
        let ok = format!("{LOKI}{Q}");
        assert_eq!(loki_path(&ok), Some(format!("/api/v2/presence?{Q}").as_str()));
        // other loki paths, other hosts
        assert_eq!(loki_path("https://loki.delve.office.com/api/v1/files"), None);
        assert_eq!(loki_path(&format!("https://loki.delve.office.com/api/v2/presence/x?{Q}")), None);
        assert_eq!(loki_path(&format!("https://loki.delve.office.com.evil.example/api/v2/presence?{Q}")), None);
        assert_eq!(loki_path(&format!("https://evil.example/api/v2/presence?{Q}")), None);
        assert_eq!(loki_path(&format!("/api/v2/presence?{Q}")), None);
        assert_eq!(loki_path(LOKI), None);
        // tricks in the query
        for bad in [
            "smtp=a@x.com",
            "smtp=a%40x.com#frag",
            "smtp=//evil.example",
            "smtp=a%2",
            "smtp=a%zz",
            "smtp=a b",
            "smtp=a\r\nX: y",
            "smtp=a%40x.com&evil=1",
            "smtp",
            "smtp=a/../../x",
            "smtp=a\\b",
            "smtp=a?b",
        ] {
            assert_eq!(loki_path(&format!("{LOKI}{bad}")), None, "{bad}");
        }
        assert_eq!(loki_path(&format!("{LOKI}smtp={}", "a".repeat(3000))), None);
        // encoded stays encoded and is fine
        assert!(loki_path(&format!("{LOKI}smtp=a%2F..%2Fx")).is_some());
    }

    #[test]
    fn loki_host_is_strict() {
        assert!(valid_loki_host("gbr.loki.delve.office.com"));
        assert!(valid_loki_host("gbr.loki.delve.office.com.mcas.ms"));
        assert!(valid_loki_host("eur.loki.delve.office.com"));
        for bad in [
            "evil.loki.delve.office.com.attacker.com",
            "gbr.loki.delve.office.com.attacker.com",
            "a.b.loki.delve.office.com",
            "toolong.loki.delve.office.com",
            "g.loki.delve.office.com",
            "GBR.loki.delve.office.com",
            "gb1.loki.delve.office.com",
            "gbr.loki.delve.office.com.mcas.ms.mcas.ms",
            "gbr-loki.delve.office.com",
            ".loki.delve.office.com",
            "",
        ] {
            assert!(!valid_loki_host(bad), "{bad}");
        }
        // the proxy side has to fit the page
        assert!(loki_host_fits("gbr.loki.delve.office.com.mcas.ms", "outlook.cloud.microsoft.mcas.ms"));
        assert!(!loki_host_fits("gbr.loki.delve.office.com", "outlook.cloud.microsoft.mcas.ms"));
        assert!(!loki_host_fits("gbr.loki.delve.office.com.mcas.ms", "outlook.office.com"));
        assert_eq!(
            loki_token_hosts("gbr.loki.delve.office.com.mcas.ms"),
            ["gbr.loki.delve.office.com.mcas.ms", "loki.delve.office.com.mcas.ms"]
        );
        let learned = LokiHost::default();
        assert!(!learned.learn("evil.loki.delve.office.com.attacker.com"));
        // nothing learned: the host without region on the side of the page
        assert_eq!(learned.for_page("outlook.office.com").as_deref(), Some("loki.delve.office.com"));
        assert!(learned.learn("gbr.loki.delve.office.com"));
        assert!(!learned.learn("gbr.loki.delve.office.com"));
        // a later other region does not move it
        assert!(!learned.learn("zzz.loki.delve.office.com"));
        assert_eq!(learned.for_page("outlook.office.com").as_deref(), Some("gbr.loki.delve.office.com"));
        assert_eq!(
            learned.for_page("outlook.cloud.microsoft.mcas.ms").as_deref(),
            Some("loki.delve.office.com.mcas.ms")
        );
        assert!(valid_loki_host("loki.delve.office.com.mcas.ms"));
        assert!(!valid_loki_host("xloki.delve.office.com"));
        assert_eq!(loki_token_hosts("loki.delve.office.com"), ["loki.delve.office.com"]);
    }

    #[test]
    fn loki_requests_are_checked() {
        let path = format!("{LOKI}{Q}");
        let page = "outlook.office.com";
        let host = Some("gbr.loki.delve.office.com");
        assert!(check_loki(&FetchRequest::get(&path), page, host).is_ok());
        let e = check_loki(&FetchRequest::get(&path), page, None).unwrap_err();
        assert!(e.to_string().contains("presence not available yet"));
        assert!(check_loki(&FetchRequest::get(&path), page, Some("evil.example")).is_err());
        assert!(check_loki(&FetchRequest::get(&path), "outlook.cloud.microsoft.mcas.ms", host).is_err());
        let post = FetchRequest {
            method: Method::Post,
            body: Some(json!({})),
            ..FetchRequest::get(&path)
        };
        assert!(check_loki(&post, page, host).is_err());
        let other = "https://loki.delve.office.com/api/v1/livepersonacard/configuration";
        assert!(check_loki(&FetchRequest::get(other), page, host).is_err());
        // the script goes to the regional host, without cookies, with the client headers
        let js = script(&FetchRequest::get(&path), "t", page, host);
        assert!(js.contains("\"loki\":\"gbr.loki.delve.office.com\""));
        assert!(js.contains(&format!("\"path\":\"/api/v2/presence?{Q}\"")));
        assert!(js.contains("\"graph\":null"));
        assert!(js.contains("X-ClientFeature"));
        // no loki host for any other path, even when one is given
        let js = script(&FetchRequest::get("/api/beta/me"), "t", page, host);
        assert!(js.contains("\"loki\":null"));
    }
}
