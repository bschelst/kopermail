// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The server must refuse every request without the right token, and only listen on loopback.

use std::sync::{Arc, Mutex, RwLock};

use mcp::{AccessToken, McpAccount, Policy, serve};
use store::Store;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn post(addr: std::net::SocketAddr, auth: Option<&str>) -> String {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
    let auth = auth
        .map(|a| format!("Authorization: {a}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 512];
    let n = s.read(&mut buf).await.unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

#[tokio::test]
async fn rejects_missing_or_wrong_token() {
    let token = AccessToken::generate();
    let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let tokens = Arc::new(RwLock::new(vec![token.clone()]));
    let accounts = Arc::new(RwLock::new(vec![McpAccount {
        id: "primary".into(),
        label: "me@example.com".into(),
        store,
    }]));
    let handle = serve(
        0,
        tokens.clone(),
        accounts,
        Arc::new(RwLock::new(Policy::default())),
        None,
    )
    .await
    .unwrap();
    assert!(handle.addr.ip().is_loopback());

    assert!(post(handle.addr, None).await.starts_with("HTTP/1.1 401"));
    assert!(
        post(handle.addr, Some("Bearer wrong"))
            .await
            .starts_with("HTTP/1.1 401")
    );
    let ok = post(handle.addr, Some(&format!("Bearer {}", token.as_str()))).await;
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    // deleted in the settings: refused at once, no restart
    tokens.write().unwrap().clear();
    let gone = post(handle.addr, Some(&format!("Bearer {}", token.as_str()))).await;
    assert!(gone.starts_with("HTTP/1.1 401"), "{gone}");
}
