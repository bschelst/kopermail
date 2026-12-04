//! Run an api request with fetch() inside the Outlook page. The request then has the
//! same cookies and goes through the same proxy as the web app itself, nothing is bypassed.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::cdp::Cdp;

/// the page cuts the body here, a mail list page is far below this
pub const MAX_BODY_CHARS: usize = 8 * 1024 * 1024;
/// a big folder through the company proxy can be slow, the page aborts first
const PAGE_ABORT_MS: u64 = 75_000;
const RUST_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone)]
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
}

/// A picture to send as the body: only PUT to the photo of a contact, see `fetch_in_page`.
#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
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

/// the owa service.svc actions a personal outlook.com account is changed with, nothing
/// else goes to that route
const OWA_ACTIONS: &[&str] = &[
    "CreateItem",
    "UpdateItem",
    "SendItem",
    "MoveItem",
    "DeleteItem",
    "CreateAttachment",
];
const OWA_PREFIX: &str = "/owa/service.svc?action=";

/// The action of a owa path ("/owa/service.svc?action=CreateItem&app=Mail"), None for
/// any other path, or a action that is not in the list.
pub fn owa_action(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(OWA_PREFIX)?;
    let action = rest.strip_suffix("&app=Mail")?;
    OWA_ACTIONS.contains(&action).then_some(action)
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
    Ok(())
}

/// The arguments go in as one json literal, so no value can break out of the script.
/// `host` is the outlook host the token belongs to: when the page moved on to another
/// site meanwhile, the script stops before the token goes anywhere.
fn script(req: &FetchRequest, bearer: &str, host: &str) -> String {
    // a graph request: its own host, its own path, no cookies (the token is enough)
    let graph = graph_path(&req.path).map(|p| (graph_host(host), p.to_owned()));
    let args = json!({
        "owa": owa_action(&req.path),
        "host": host,
        "graph": graph.as_ref().map(|g| g.0.clone()),
        "path": graph.as_ref().map_or(req.path.clone(), |g| g.1.clone()),
        "method": req.method.as_str(),
        "bearer": bearer,
        "body": match (&req.body, req.text_body) {
            (Some(Value::String(t)), true) => Some(t.clone()),
            (b, _) => b.as_ref().map(Value::to_string),
        },
        "textBody": req.text_body,
        "max": MAX_BODY_CHARS,
        "abortMs": PAGE_ABORT_MS,
        "prefer": req.prefer,
        "binary": req.binary,
        "chunk": req.chunk.as_ref().map(|c| json!({"data": c.data, "range": c.range})),
        "image": req.image.as_ref().map(|i| json!({"data": i.data, "type": i.content_type})),
    });
    format!(
        r#"(async (a) => {{
  if (location.hostname.toLowerCase() !== a.host) return {{ status: 0, body: "", moved: true }};
  let url = a.graph !== null ? "https://" + a.graph + a.path : a.path;
  const credentials = a.graph !== null ? "omit" : "include";
  // a personal outlook.com token is the whole header value (MSAuth1.0), the rest Bearer
  const auth = a.bearer.startsWith("MSAuth1.0 ") ? a.bearer : "Bearer " + a.bearer;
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
  }} else {{
    if (a.body !== null) headers["Content-Type"] = a.textBody ? "text/plain" : "application/json";
    if (a.prefer !== null) headers["Prefer"] = a.prefer;
  }}
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), a.abortMs);
  try {{
    const r = await fetch(url, {{ method: a.method, headers, body, credentials, signal: ctl.signal }});
    // graph may redirect (308, the archive does it): the browser follows, but the answer
    // only counts when it ended on https at the same graph host
    if (a.graph !== null && r.redirected) {{
      const f = new URL(r.url);
      if (f.protocol !== "https:" || f.hostname.toLowerCase() !== a.graph) return {{ status: 0, body: "", offsite: true }};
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
) -> Result<FetchResponse> {
    match &req.chunk {
        // an upload address is a whole url, the page only sends it to its own host
        Some(c) => {
            if !valid_upload_url(&req.path) || !valid_range(&c.range) || req.method != Method::Put {
                bail!("not a valid upload piece");
            }
        }
        // graph: only reading, and the rest of the path checked like any other
        None if req.path.starts_with("/owa/") => {
            if owa_action(&req.path).is_none() || req.method != Method::Post || req.body.is_none() {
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
    if let Some(img) = &req.image
        && (req.method != Method::Put
            || !is_contact_photo(&req.path)
            || !valid_image(img)
            || req.chunk.is_some())
    {
        bail!("a picture only goes to the photo of a contact");
    }
    validate_prefer(req.prefer.as_deref())?;
    let params = json!({
        "expression": script(req, bearer, host),
        "awaitPromise": true,
        "returnByValue": true,
    });
    let out = cdp
        .call_with_timeout("Runtime.evaluate", params, Some(session), RUST_TIMEOUT)
        .await?;
    parse_result(&out)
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
        bail!("graph redirected to another host, the answer was dropped");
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
        let s = script(&req, "tok\"en", "outlook.office.com");
        assert!(s.contains("location.hostname.toLowerCase() !== a.host"));
        assert!(s.contains("r.redirected"));
        // the quotes are escaped inside the json literal, not raw in the code
        assert!(s.contains(r#""path":"/api/x\"); alert(1); (\"""#));
        assert!(s.contains(r#""bearer":"tok\"en""#));
        assert!(s.trim_end().ends_with("})"));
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
        let js = script(&req, "t", "outlook.office.com");
        assert!(js.contains("\"graph\":\"graph.microsoft.com\""));
        assert!(js.contains("\"path\":\"/v1.0/me/drive/recent\""));
        assert!(js.contains("\"omit\""));
        // any other whole url is still refused
        assert!(validate_path("https://evil.example/x").is_err());
    }
}
