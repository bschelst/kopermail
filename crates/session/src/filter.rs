// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Pure helpers that decide which requests we look at. Kept small so they are easy to test.

const OUTLOOK_SUFFIXES: &[&str] = &[
    ".office.com",
    ".office365.com",
    ".cloud.microsoft",
    "graph.microsoft.com",
    // outlook.com of a personal account; only this host, not all of live.com
    "outlook.live.com",
];
const LOGIN_HOSTS: &[&str] = &[
    "login.microsoftonline.com",
    "login.live.com",
    "login.microsoft.com",
];

/// The host of outlook for a personal microsoft account.
pub fn is_personal_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("outlook.live.com")
}

fn host_matches(host: &str, suffix: &str) -> bool {
    let host = host.to_ascii_lowercase();
    match suffix.strip_prefix('.') {
        Some(bare) => host == bare || host.ends_with(suffix),
        None => host == suffix,
    }
}

pub fn is_outlook_host(host: &str) -> bool {
    let direct = |h: &str| !is_login_host(h) && OUTLOOK_SUFFIXES.iter().any(|s| host_matches(h, s));
    direct(host) || behind_cloud_app_proxy(host).is_some_and(direct)
}

/// Defender for Cloud Apps session control rewrites every host, outlook.cloud.microsoft
/// becomes outlook.cloud.microsoft.mcas.ms (older tenants: <host>.<region>.cas.ms).
/// Gives the real host back, or None when the host is not proxied.
pub fn behind_cloud_app_proxy(host: &str) -> Option<&str> {
    if let Some(base) = host.strip_suffix(".mcas.ms") {
        return Some(base).filter(|b| !b.is_empty());
    }
    let rest = host.strip_suffix(".cas.ms")?;
    let (base, region) = rest.rsplit_once('.')?;
    let is_region =
        (2..=4).contains(&region.len()) && region.bytes().all(|b| b.is_ascii_alphanumeric());
    is_region.then_some(base).filter(|b| !b.is_empty())
}

pub fn is_login_host(host: &str) -> bool {
    LOGIN_HOSTS.iter().any(|h| host.eq_ignore_ascii_case(h))
}

/// Path segments that look like ids or addresses become `:id`, so a probe dump holds no mail data.
pub fn redact_path(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            // exchange ids are base64, so mixed case with digits or a '=' padding is enough
            let mixed = seg.chars().any(|c| c.is_ascii_uppercase())
                && seg.chars().any(|c| c.is_ascii_lowercase())
                && seg.chars().any(|c| c.is_ascii_digit());
            let looks_like_id = seg.len() > 24
                || seg.contains('@')
                || seg.contains('%')
                || seg.ends_with('=')
                || (seg.len() >= 12 && mixed)
                || (seg.len() > 8 && seg.chars().filter(|c| c.is_ascii_digit()).count() > 4);
            if looks_like_id { ":id" } else { seg }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The scheme a personal outlook.com uses in stead of Bearer: the whole header value is
/// kept and send back as it is.
pub const MSAUTH: &str = "MSAuth1.0 ";

/// The token of an `Authorization` header in a CDP headers object, any casing:
/// `Bearer x` gives x, `MSAuth1.0 usertoken="..."` gives the whole value (it is send
/// back like that). Anything else is None.
pub fn bearer_from_headers(headers: &serde_json::Value) -> Option<String> {
    let v = auth_header(headers)?;
    if let Some(p) = v.get(..7).filter(|p| p.eq_ignore_ascii_case("bearer ")) {
        let rest = v[p.len()..].trim();
        return (!rest.is_empty()).then(|| rest.to_owned());
    }
    let msauth = v
        .get(..MSAUTH.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(MSAUTH));
    (msauth && v.len() > MSAUTH.len() + 8 && !v.contains(['\r', '\n']))
        .then(|| format!("{MSAUTH}{}", v[MSAUTH.len()..].trim()))
}

/// The first word of the Authorization header ("Bearer", "MSAuth1.0"), never the token.
pub fn auth_scheme(headers: &serde_json::Value) -> Option<String> {
    let v = auth_header(headers)?;
    let word = v.split_whitespace().next()?;
    (word.len() <= 20).then(|| word.to_owned())
}

fn auth_header(headers: &serde_json::Value) -> Option<String> {
    headers.as_object()?.iter().find_map(|(k, v)| {
        k.eq_ignore_ascii_case("authorization")
            .then(|| v.as_str().map(|s| s.trim().to_owned()))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn msauth_is_kept_whole_and_bearer_without_its_word() {
        let b = json!({"authorization": "Bearer abc.def"});
        assert_eq!(bearer_from_headers(&b).as_deref(), Some("abc.def"));
        let m = json!({"Authorization": "MSAuth1.0 usertoken=\"EwA123456789\", type=\"MSACT\""});
        assert_eq!(
            bearer_from_headers(&m).as_deref(),
            Some("MSAuth1.0 usertoken=\"EwA123456789\", type=\"MSACT\"")
        );
        assert_eq!(auth_scheme(&m).as_deref(), Some("MSAuth1.0"));
        assert_eq!(
            bearer_from_headers(&json!({"authorization": "Basic x"})),
            None
        );
    }

    #[test]
    fn host_filter() {
        assert!(is_outlook_host("outlook.office.com"));
        assert!(is_outlook_host("substrate.office.com"));
        assert!(is_outlook_host("outlook.cloud.microsoft"));
        assert!(is_outlook_host("outlook.live.com"));
        assert!(!is_outlook_host("login.live.com"));
        assert!(!is_outlook_host("evil-outlook.live.com.example.org"));
        assert!(is_outlook_host("graph.microsoft.com"));
        assert!(!is_outlook_host("evil-office.com"));
        assert!(!is_outlook_host("office.com.evil.net"));
        assert!(!is_outlook_host("login.microsoftonline.com"));
        assert!(is_login_host("LOGIN.microsoftonline.com"));
    }

    #[test]
    fn hosts_behind_cloud_app_proxy() {
        assert!(is_outlook_host("outlook.cloud.microsoft.mcas.ms"));
        assert!(is_outlook_host("graph.microsoft.com.mcas.ms"));
        assert!(is_outlook_host("outlook.office.com.eu2.cas.ms"));
        // cdn, telemetry and the proxy itself are not outlook
        assert!(!is_outlook_host(
            "res.public.onecdn.static.microsoft.mcas.ms"
        ));
        assert!(!is_outlook_host("mcas-proxyweb.mcas.ms"));
        assert!(!is_outlook_host(
            "browser.events.data.microsoft.com.mcas.ms"
        ));
        assert!(!is_outlook_host("mcas.ms"));
        assert!(!is_outlook_host("outlook.office.com.toolongregion.cas.ms"));
        assert_eq!(behind_cloud_app_proxy("outlook.cloud.microsoft"), None);
    }

    #[test]
    fn redaction() {
        assert_eq!(redact_path("/owa/service.svc"), "/owa/service.svc");
        assert_eq!(
            redact_path("/api/v2.0/me/messages/AAMkAGI2TG93AAA="),
            "/api/v2.0/me/messages/:id"
        );
        assert_eq!(
            redact_path("/users/bob@example.com/mail"),
            "/users/:id/mail"
        );
    }

    #[test]
    fn bearer_parsing() {
        assert_eq!(
            bearer_from_headers(&json!({"Authorization": "Bearer abc"})).as_deref(),
            Some("abc")
        );
        assert_eq!(
            bearer_from_headers(&json!({"authorization": "bearer  xyz "})).as_deref(),
            Some("xyz")
        );
        assert_eq!(
            bearer_from_headers(&json!({"authorization": "Basic abc"})),
            None
        );
        assert_eq!(
            bearer_from_headers(&json!({"authorization": "Bearer "})),
            None
        );
        assert_eq!(bearer_from_headers(&json!({"x": "y"})), None);
        assert_eq!(bearer_from_headers(&json!("nope")), None);
    }
}
