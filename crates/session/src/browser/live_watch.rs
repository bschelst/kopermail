// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Looks along when outlook in the session opens its own live channel (the one that
//! tells the web page about new mail). Only looking: no request of ours. The log gets
//! the kind of connection, the status and the names of the messages, never what is in
//! them, no address and no token.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

const CHANNEL: &str = "notificationchannel";
/// between two messages on the channel
const RECORD_SEPARATOR: char = '\x1e';
/// connections followed at once, and different message names told in one session
const MAX_CONNECTIONS: usize = 16;
const MAX_NAMES: usize = 40;
/// a longer name is no name of a message kind but something with data in it
const MAX_NAME_LEN: usize = 48;

#[derive(Default)]
pub(super) struct LiveWatch {
    /// request id -> what it is ("websocket", "fetch", ...)
    open: HashMap<String, String>,
    names: HashSet<String>,
    /// streams where data came in, told once each
    streaming: HashSet<String>,
}

impl LiveWatch {
    /// One devtools event: the line for the log, None when it is not about the channel.
    pub(super) fn see(&mut self, method: &str, params: &Value) -> Option<String> {
        let id = params["requestId"].as_str()?;
        match method {
            "Network.requestWillBeSent" => {
                let step = channel_step(params["request"]["url"].as_str()?)?;
                let kind = params["type"].as_str().and_then(name).unwrap_or("request").to_owned();
                let verb = params["request"]["method"].as_str().and_then(name).unwrap_or("?");
                self.follow(id, &kind);
                Some(format!("{verb} {step} as {kind}"))
            }
            "Network.webSocketCreated" => {
                let step = channel_step(params["url"].as_str()?)?;
                self.follow(id, "websocket");
                Some(format!("{step} as websocket"))
            }
            "Network.responseReceived" | "Network.webSocketHandshakeResponseReceived" => {
                let kind = self.open.get(id)?;
                Some(format!("{kind} answered http {}", params["response"]["status"].as_i64()?))
            }
            "Network.webSocketClosed" | "Network.loadingFailed" => {
                let kind = self.open.remove(id)?;
                self.streaming.remove(id);
                Some(format!("{kind} closed"))
            }
            // a stream read with fetch: only the size shows here, once is enough
            "Network.dataReceived" => {
                let kind = self.open.get(id)?;
                self.streaming
                    .insert(id.to_owned())
                    .then(|| format!("{kind} gets data"))
            }
            "Network.webSocketFrameReceived" => self.message(id, params["response"]["payloadData"].as_str()?),
            "Network.eventSourceMessageReceived" => self.message(id, params["data"].as_str()?),
            _ => None,
        }
    }

    fn follow(&mut self, id: &str, kind: &str) {
        if self.open.len() >= MAX_CONNECTIONS {
            self.open.clear();
            self.streaming.clear();
        }
        self.open.insert(id.to_owned(), kind.to_owned());
    }

    /// The names of the messages that were not told before.
    fn message(&mut self, id: &str, data: &str) -> Option<String> {
        let kind = self.open.get(id)?.clone();
        let fresh: Vec<String> = data
            .split(RECORD_SEPARATOR)
            .filter_map(|part| serde_json::from_str::<Value>(part.trim()).ok())
            .map(|v| describe(&v))
            .filter(|n| self.names.len() < MAX_NAMES && self.names.insert(n.clone()))
            .collect();
        (!fresh.is_empty()).then(|| format!("{kind} message: {}", fresh.join("; ")))
    }
}

/// "negotiate" or "stream" when the url is the live channel. The query holds a token of
/// the connection, so never the url itself.
fn channel_step(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next()?.to_ascii_lowercase();
    if !path.contains(CHANNEL) {
        return None;
    }
    Some(if path.ends_with("/negotiate") { "negotiate" } else { "stream" })
}

/// Only plain words, an id or an address never passes.
fn name(s: &str) -> Option<&str> {
    let plain = !s.is_empty() && s.len() <= MAX_NAME_LEN && s.chars().all(|c| c.is_ascii_alphabetic());
    plain.then_some(s)
}

/// The type number, the target and the names of the fields. No value of a field.
fn describe(v: &Value) -> String {
    let kind = v["type"].as_u64().unwrap_or(0);
    let target = v["target"].as_str().and_then(name).unwrap_or("-");
    let first = &v["arguments"][0];
    // some servers send the argument as json in a string
    let inner = first.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
    let arg = inner.as_ref().unwrap_or(first);
    let arg = arg.get(0).unwrap_or(arg);
    let mut fields: Vec<&str> = arg
        .as_object()
        .map(|o| o.keys().filter_map(|k| name(k)).take(12).collect())
        .unwrap_or_default();
    fields.sort_unstable();
    format!("type {kind} {target} [{}]", fields.join(","))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn socket(w: &mut LiveWatch) -> Option<String> {
        let url = "wss://outlook.cloud.microsoft/owa/notificationchannel?id=SECRET";
        w.see("Network.webSocketCreated", &json!({"requestId": "1", "url": url}))
    }

    #[test]
    fn tells_the_connection_without_its_token() {
        let mut w = LiveWatch::default();
        assert_eq!(socket(&mut w).as_deref(), Some("stream as websocket"));
        let answer = json!({"requestId": "1", "response": {"status": 101}});
        let line = w.see("Network.webSocketHandshakeResponseReceived", &answer);
        assert_eq!(line.as_deref(), Some("websocket answered http 101"));
    }

    #[test]
    fn a_message_gives_names_only_and_only_once() {
        let mut w = LiveWatch::default();
        socket(&mut w);
        let data = "{\"type\":1,\"target\":\"NewMail\",\"arguments\":[{\"Subject\":\"pay raise\",\"a@b.c\":1}]}\u{1e}{\"type\":6}\u{1e}";
        let ev = json!({"requestId": "1", "response": {"payloadData": data}});
        let line = w.see("Network.webSocketFrameReceived", &ev).unwrap();
        assert_eq!(line, "websocket message: type 1 NewMail [Subject]; type 6 - []");
        assert_eq!(w.see("Network.webSocketFrameReceived", &ev), None);
    }

    #[test]
    fn other_requests_are_not_looked_at() {
        let mut w = LiveWatch::default();
        let ev = json!({"requestId": "2", "request": {"method": "GET", "url": "https://outlook.office.com/mail/inbox"}});
        assert_eq!(w.see("Network.requestWillBeSent", &ev), None);
        let ev = json!({"requestId": "2", "response": {"status": 200}});
        assert_eq!(w.see("Network.responseReceived", &ev), None);
    }
}
