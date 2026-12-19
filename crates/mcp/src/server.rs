// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio_util::sync::CancellationToken;

use crate::auth::TokenSet;
use crate::policy::Policy;
use crate::tools::{Accounts, OutlookTools};

/// Dropping the handle stops the server.
pub struct McpHandle {
    pub addr: SocketAddr,
    cancel: CancellationToken,
}

impl McpHandle {
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }
}

impl Drop for McpHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Is this host one of this machine? "127.0.0.1:port", "localhost", "[::1]:port".
fn loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        // [::1]:port, the brackets belong to v6
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(h, port)| {
            if port.bytes().all(|b| b.is_ascii_digit()) { h } else { host }
        })
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    // only the name itself: anything.localhost is a name a web page can pick
    name == "localhost"
        || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Only requests meant for this machine. A web page that points its own name at
/// 127.0.0.1 (dns rebinding) still sends its own name as Host, and a page of a other
/// site sends its Origin; both are refused. Agents send no Origin, that is fine.
fn local_request(host: Option<&str>, origin: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    if !loopback_host(host) {
        return false;
    }
    match origin {
        None => true,
        Some(o) => o
            .strip_prefix("http://")
            .or_else(|| o.strip_prefix("https://"))
            .is_some_and(|rest| loopback_host(rest.trim_end_matches('/'))),
    }
}

async fn require_local(req: Request, next: Next) -> Result<Response, StatusCode> {
    let ok = {
        let text = |name: header::HeaderName| {
            req.headers().get(name).and_then(|v| v.to_str().ok())
        };
        // http/1.1 always has Host; the uri authority is the http/2 way
        let host = text(header::HOST).or_else(|| req.uri().authority().map(|a| a.as_str()));
        local_request(host, text(header::ORIGIN))
    };
    if ok {
        Ok(next.run(req).await)
    } else {
        tracing::warn!("mcp: refused a request that did not come from this machine (host or origin)");
        Err(StatusCode::FORBIDDEN)
    }
}

async fn require_token(
    State(tokens): State<TokenSet>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    // any of the named tokens; a deleted one is out of the set at once
    let ok = tokens
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|t| t.matches_header(header));
    if ok {
        Ok(next.run(req).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

pub async fn serve(
    port: u16,
    tokens: TokenSet,
    accounts: Accounts,
    policy: Arc<RwLock<Policy>>,
    pictures: Option<crate::pictures::PictureSource>,
) -> Result<McpHandle> {
    let cancel = CancellationToken::new();
    // small cap, tool calls are tiny json bodies
    let config = StreamableHttpServerConfig::default()
        .with_cancellation_token(cancel.child_token())
        .with_max_request_body_bytes(256 * 1024);
    let service = StreamableHttpService::new(
        move || Ok(OutlookTools::new(accounts.clone(), policy.clone()).with_pictures(pictures.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let app = Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn_with_state(tokens, require_token))
        // the outer layer runs first: a foreign page never reaches the token check
        .layer(middleware::from_fn(require_local));

    // loopback only, never 0.0.0.0
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .with_context(|| format!("cannot bind 127.0.0.1:{port}"))?;
    let addr = listener.local_addr()?;
    let stop = cancel.clone();
    tokio::spawn(async move {
        let res = axum::serve(listener, app)
            .with_graceful_shutdown(async move { stop.cancelled().await })
            .await;
        if let Err(e) = res {
            tracing::error!("mcp server stopped: {e}");
        }
    });
    tracing::info!("mcp server on http://{addr}/mcp");
    Ok(McpHandle { addr, cancel })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_on_this_machine_pass() {
        for host in ["127.0.0.1:8765", "localhost:8765", "LOCALHOST", "[::1]:8765", "127.0.0.1"] {
            assert!(local_request(Some(host), None), "{host}");
        }
        assert!(local_request(Some("127.0.0.1:8765"), Some("http://localhost:3000")));
        assert!(local_request(Some("127.0.0.1:8765"), Some("http://127.0.0.1:8765")));
    }

    #[test]
    fn dns_rebinding_and_foreign_pages_are_refused() {
        // a page on evil.example that made its name point at 127.0.0.1
        assert!(!local_request(Some("evil.example:8765"), None));
        assert!(!local_request(Some("127.0.0.1.evil.example:8765"), None));
        assert!(!local_request(Some("192.168.1.5:8765"), None));
        assert!(!local_request(None, None));
        // the right host, but a script of a other site
        assert!(!local_request(Some("127.0.0.1:8765"), Some("https://evil.example")));
        assert!(!local_request(Some("127.0.0.1:8765"), Some("null")));
        assert!(!local_request(Some("localhost:8765"), Some("http://localhost.evil.example")));
        assert!(!local_request(Some("evil.localhost:8765"), None));
        assert!(!local_request(Some("127.0.0.1:8765"), Some("http://evil.localhost:3000")));
    }
}
