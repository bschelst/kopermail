// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

/// A token. Debug never prints it, so it cannot leak in a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(value)
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// The api area of a request: the first path segment, lowercase. One host serves
/// several areas (/owa, /ows, /api, /search) and the web app uses another token for each.
pub fn scope_of(path: &str) -> String {
    path.trim_start_matches('/')
        .split(['/', '?'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// a token this close to its end is not used anymore (seconds)
const EXPIRY_MARGIN: i64 = 60;

/// What is in a readable JWT. Nothing is checked here (no signature).
fn claims_of(token: &str) -> Option<serde_json::Value> {
    use base64::Engine as _;
    let mut parts = token.split('.');
    let (_, payload, _) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || payload.len() > 16 * 1024 {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The end of a token (unix seconds) when it is a readable JWT. An encrypted token, or
/// anything else, gives None: then only a 401 tells it is over.
/// It only decides when to ask for a new one.
pub fn expires_at(token: &str) -> Option<i64> {
    claims_of(token)?.get("exp")?.as_i64()
}

/// The address somebody signed in with, for the tile on "Pick an account".
fn address_in(token: &str) -> Option<String> {
    let claims = claims_of(token)?;
    ["upn", "preferred_username", "unique_name"]
        .iter()
        .filter_map(|k| claims.get(k)?.as_str())
        .find(|a| a.contains('@') && !a.contains('#') && a.len() <= 254 && !a.chars().any(|c| c.is_whitespace() || c.is_control()))
        .map(str::to_lowercase)
}

/// Latest bearer token per (host, scope).
#[derive(Clone, Default)]
pub struct TokenCache(Arc<RwLock<HashMap<(String, String), Secret>>>);

impl TokenCache {
    /// true when this host had no token at all before, so the caller can report it once
    pub fn put(&self, host: &str, scope: &str, token: Secret) -> bool {
        let mut map = self.0.write().unwrap_or_else(|e| e.into_inner());
        let new_host = !map.keys().any(|(h, _)| h == host);
        map.insert((host.to_owned(), scope.to_owned()), token);
        new_host
    }

    /// Who is signed in, when one of the tokens tells it.
    pub fn signed_in_address(&self) -> Option<String> {
        let map = self.0.read().unwrap_or_else(|e| e.into_inner());
        // outlook its own token first: the others can be of a guest account somewhere
        let of = |outlook: bool| {
            map.iter()
                .filter(|((host, _), _)| host.starts_with("outlook.") == outlook)
                .find_map(|(_, t)| address_in(t.expose()))
        };
        of(true).or_else(|| of(false))
    }

    pub fn get(&self, host: &str, scope: &str) -> Option<Secret> {
        let map = self.0.read().unwrap_or_else(|e| e.into_inner());
        map.get(&(host.to_owned(), scope.to_owned())).cloned()
    }

    /// Exact scope first. Otherwise a token from a sibling api on the same host, the web
    /// app uses one sign-in for all of them. Never a token from another host.
    pub fn get_or_sibling(&self, host: &str, scope: &str) -> Option<Secret> {
        const SIBLINGS: [&str; 4] = ["api", "ows", "owa", "search"];
        self.get(host, scope)
            .or_else(|| SIBLINGS.iter().find_map(|s| self.get(host, s)))
    }

    /// Like get_or_sibling, but never a token that is (almost) expired: the web app
    /// does not renew a token it does not use itself, a stale one only gives 401s.
    pub fn get_fresh(&self, host: &str, scope: &str, now: i64) -> Option<Secret> {
        const SIBLINGS: [&str; 4] = ["api", "ows", "owa", "search"];
        let fresh = |t: &Secret| expires_at(t.expose()).is_none_or(|exp| exp - EXPIRY_MARGIN > now);
        std::iter::once(scope)
            .chain(SIBLINGS)
            .filter_map(|s| self.get(host, s))
            .find(fresh)
    }

    /// Any fresh token of a host, whatever its scope (graph: v1.0, beta...).
    pub fn get_any_fresh(&self, host: &str, now: i64) -> Option<Secret> {
        let map = self.0.read().unwrap_or_else(|e| e.into_inner());
        map.iter()
            .filter(|((h, _), _)| h == host)
            .map(|(_, t)| t.clone())
            .find(|t| expires_at(t.expose()).is_none_or(|exp| exp - EXPIRY_MARGIN > now))
    }

    /// The server said 401 to this token: away with it (siblings may hold the same).
    pub fn forget(&self, host: &str, token: &Secret) {
        let mut map = self.0.write().unwrap_or_else(|e| e.into_inner());
        map.retain(|(h, _), t| !(h == host && t == token));
    }

    pub fn hosts(&self) -> Vec<String> {
        let map = self.0.read().unwrap_or_else(|e| e.into_inner());
        let mut hosts: Vec<_> = map.keys().map(|(h, _)| h.clone()).collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }

    pub fn clear(&self) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_is_redacted() {
        let s = Secret::new("eyJhbGciOi".into());
        assert_eq!(format!("{s:?}"), "Secret(***)");
    }

    #[test]
    fn tokens_per_host_and_scope() {
        let c = TokenCache::default();
        let h = "outlook.cloud.microsoft.mcas.ms";
        assert!(c.put(h, "api", Secret::new("a".into())));
        assert!(!c.put(h, "owa", Secret::new("b".into())));
        assert_eq!(c.get(h, "api").unwrap().expose(), "a");
        assert_eq!(c.get(h, "owa").unwrap().expose(), "b");
        assert!(c.get(h, "search").is_none());
        assert_eq!(c.get_or_sibling(h, "search").unwrap().expose(), "a");
        assert!(c.get_or_sibling("other.host", "api").is_none());
        assert_eq!(c.hosts(), [h]);
        c.clear();
        assert!(c.hosts().is_empty());
    }

    #[test]
    fn scope_is_first_segment() {
        assert_eq!(scope_of("/api/beta/me/messages"), "api");
        assert_eq!(scope_of("/OWA/service.svc"), "owa");
        assert_eq!(scope_of("/"), "");
        assert_eq!(scope_of("/api?x=1"), "api");
    }

    fn jwt(exp: i64) -> String {
        use base64::Engine as _;
        let e = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
        format!(
            "{}.{}.sig",
            e(b"{}"),
            e(format!("{{\"exp\":{exp}}}").as_bytes())
        )
    }

    #[test]
    fn the_token_tells_who_signed_in() {
        use base64::Engine as _;
        let e = |b: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
        let c = TokenCache::default();
        c.put("a", "api", Secret::new("opaque".into()));
        assert_eq!(c.signed_in_address(), None);
        c.put("b", "api", Secret::new(format!("e30.{}.sig", e(r#"{"upn":"no address"}"#))));
        assert_eq!(c.signed_in_address(), None);
        c.put("c", "api", Secret::new(format!("e30.{}.sig", e(r#"{"upn":"Jan@Example.com"}"#))));
        assert_eq!(c.signed_in_address().as_deref(), Some("jan@example.com"));
        // the token of outlook wins, a guest name is no address to sign in with
        c.put("outlook.office.com", "api", Secret::new(format!("e30.{}.sig", e(r#"{"upn":"an@example.com"}"#))));
        assert_eq!(c.signed_in_address().as_deref(), Some("an@example.com"));
        let guest = TokenCache::default();
        guest.put("d", "api", Secret::new(format!("e30.{}.sig", e(r#"{"upn":"jan_example.com#EXT#@other.com"}"#))));
        assert_eq!(guest.signed_in_address(), None);
    }

    #[test]
    fn stale_tokens_are_not_used() {
        assert_eq!(expires_at(&jwt(1000)), Some(1000));
        assert_eq!(expires_at("not-a-jwt"), None);
        assert_eq!(expires_at("a.b.c.d.e"), None, "encrypted: unknown");
        let c = TokenCache::default();
        c.put("h", "api", Secret::new(jwt(1000)));
        c.put("h", "owa", Secret::new(jwt(5000)));
        // the api one is over: the fresh sibling
        assert_eq!(c.get_fresh("h", "api", 2000).unwrap().expose(), jwt(5000));
        assert!(c.get_fresh("h", "api", 4990).is_none(), "within the margin");
        // unknown end: used until a 401
        c.put("h", "search", Secret::new("opaque".into()));
        assert!(c.get_fresh("h", "search", 9999).is_some());
        let s = c.get("h", "search").unwrap();
        c.forget("h", &s);
        assert!(c.get("h", "search").is_none());
        assert!(c.get("h", "owa").is_some());
    }
}
