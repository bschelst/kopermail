// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Looks along when outlook in the session opens its own live channel (the one that
//! tells the web page about new mail). Only looking: no request of ours. The log gets
//! the kind of connection, the status and the names of the messages, never what is in
//! them, no address and no token.
//!
//! Outlook reads the channel with a plain fetch, there the browser only tells the size.
//! `stream_to_read` gives the one to ask the text of (Network.streamResourceContent).

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use serde_json::Value;

const CHANNEL: &str = "notificationchannel";
/// between two messages on the channel
const RECORD_SEPARATOR: char = '\x1e';
/// connections followed at once, and different message names told in one session
const MAX_CONNECTIONS: usize = 16;
const MAX_NAMES: usize = 40;
/// a longer name is no name of a message kind but something with data in it
const MAX_NAME_LEN: usize = 48;
/// news (type 1) is told each time, so the time of it can be compared with the mail check
const MAX_NEWS: usize = 300;
/// half a message may wait this long for its other half
const MAX_PART: usize = 256 * 1024;

#[derive(Default)]
pub(super) struct LiveWatch {
    /// request id -> what it is ("websocket", "fetch", ...)
    open: HashMap<String, String>,
    names: HashSet<String>,
    /// streams where data came in, told once each
    streaming: HashSet<String>,
    /// streams of which the browser gives the text, with what is not a whole line yet
    parts: HashMap<String, Vec<u8>>,
    news: usize,
}

impl LiveWatch {
    /// One devtools event: the line for the log, None when it is not about the channel.
    pub(super) fn see(&mut self, method: &str, params: &Value) -> Option<String> {
        let id = params["requestId"].as_str()?;
        match method {
            "Network.requestWillBeSent" => {
                let step = channel_step(params["request"]["url"].as_str()?)?;
                let kind = params["type"].as_str().and_then(name).unwrap_or("request").to_owned();
                // a program file of outlook has the same word in its name
                if kind == "Script" {
                    return None;
                }
                let verb = params["request"]["method"].as_str().and_then(name).unwrap_or("?");
                self.follow(id, &kind);
                if verb == "GET" && step == "stream" && kind != "EventSource" {
                    self.parts.insert(id.to_owned(), Vec::new());
                }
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
                self.parts.remove(id);
                Some(format!("{kind} closed"))
            }
            "Network.loadingFinished" => {
                let kind = self.open.remove(id)?;
                self.streaming.remove(id);
                self.parts.remove(id).map(|_| format!("{kind} ended"))
            }
            // with the text when the browser streams it to us, else only that it came
            "Network.dataReceived" => {
                if let Some(text) = params["data"].as_str() {
                    return self.text(id, text);
                }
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

    /// The answer of this request is the live channel, ask the browser for its text.
    pub(super) fn stream_to_read(&self, method: &str, params: &Value) -> Option<String> {
        let id = params["requestId"].as_str().filter(|_| method == "Network.responseReceived")?;
        self.parts.contains_key(id).then(|| id.to_owned())
    }

    /// A piece of the stream (base64). It can stop in the middle of a message.
    pub(super) fn text(&mut self, id: &str, base64: &str) -> Option<String> {
        let more = base64::engine::general_purpose::STANDARD.decode(base64).ok()?;
        let part = self.parts.get_mut(id)?;
        part.extend(more);
        let end = part.iter().rposition(|b| matches!(*b, b'\n' | b'\x1e'));
        let Some(end) = end else {
            if part.len() > MAX_PART {
                part.clear();
            }
            return None;
        };
        let whole: Vec<u8> = part.drain(..=end).collect();
        self.message(id, &String::from_utf8_lossy(&whole))
    }

    fn follow(&mut self, id: &str, kind: &str) {
        if self.open.len() >= MAX_CONNECTIONS {
            self.open.clear();
            self.parts.clear();
            self.streaming.clear();
        }
        self.open.insert(id.to_owned(), kind.to_owned());
    }

    /// The names of the messages that were not told before.
    fn message(&mut self, id: &str, data: &str) -> Option<String> {
        let kind = self.open.get(id)?.clone();
        let fresh: Vec<String> = data
            .split([RECORD_SEPARATOR, '\n'])
            .map(|part| part.trim().trim_start_matches("data:").trim())
            .filter_map(|part| serde_json::from_str::<Value>(part).ok())
            .filter(Value::is_object)
            .map(|v| (v["type"] == 1, describe(&v)))
            .filter(|(news, n)| {
                let first = self.names.len() < MAX_NAMES && self.names.insert(n.clone());
                let again = *news && self.news < MAX_NEWS;
                self.news += usize::from(*news);
                first || again
            })
            .map(|(_, n)| n)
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
        // news each time, the ping only once
        let line = w.see("Network.webSocketFrameReceived", &ev).unwrap();
        assert_eq!(line, "websocket message: type 1 NewMail [Subject]");
    }

    #[test]
    fn a_fetched_stream_is_read_in_pieces() {
        let mut w = LiveWatch::default();
        let url = "https://outlook.office.com/owa/notificationchannel/?id=SECRET";
        let ask = json!({"requestId": "7", "type": "Fetch", "request": {"method": "GET", "url": url}});
        assert_eq!(w.see("Network.requestWillBeSent", &ask).as_deref(), Some("GET stream as Fetch"));
        let answer = json!({"requestId": "7", "response": {"status": 200}});
        assert_eq!(w.stream_to_read("Network.responseReceived", &answer).as_deref(), Some("7"));
        let mut piece = |text: &str| {
            let data = base64::engine::general_purpose::STANDARD.encode(text);
            w.see("Network.dataReceived", &json!({"requestId": "7", "dataLength": 1, "data": data}))
        };
        assert_eq!(piece("data: {\"type\":1,\"target\":\"New"), None);
        let line = piece("Mail\",\"arguments\":[{\"Subject\":\"pay\"}]}\x1e\n\ndata: {\"ty");
        assert_eq!(line.as_deref(), Some("Fetch message: type 1 NewMail [Subject]"));
        assert_eq!(w.see("Network.loadingFinished", &json!({"requestId": "7"})).as_deref(), Some("Fetch ended"));
    }

    #[test]
    fn a_program_file_is_not_the_channel() {
        let mut w = LiveWatch::default();
        let url = "https://res.cdn.office.net/owamail/notificationchannel.js";
        let ask = json!({"requestId": "8", "type": "Script", "request": {"method": "GET", "url": url}});
        assert_eq!(w.see("Network.requestWillBeSent", &ask), None);
        assert_eq!(w.stream_to_read("Network.responseReceived", &json!({"requestId": "8"})), None);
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
