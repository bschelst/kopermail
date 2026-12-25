// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Minimal DevTools protocol client. Every message stays a serde_json::Value, so a newer
//! browser with new fields or enum values can never break the parsing (that was the
//! problem with the typed client: whole messages got dropped).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// a screenshot of a long mail is the biggest message, far below this
const MAX_PIPE_MESSAGE: usize = 96 * 1024 * 1024;

/// One message from the browser to its waiting call or the event channel. Nobody listens
/// to events anymore: they are dropped, but the answers still have to come. The reader
/// stopped there before, so the "keep the sign-in" and "quit" after it never reached the
/// browser: it was killed, and a sign-in of some seconds old was gone with it.
fn dispatch(text: &str, waiting: &Pending, ev_tx: &mpsc::UnboundedSender<CdpEvent>) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    match classify(value) {
        Incoming::Response(id, result) => {
            let tx = waiting
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            if let Some(tx) = tx {
                let _ = tx.send(result);
            }
        }
        Incoming::Event(ev) => {
            let _ = ev_tx.send(ev);
        }
        Incoming::Other => {}
    }
}

#[derive(Debug, Clone)]
pub struct CdpEvent {
    pub method: String,
    pub session_id: Option<String>,
    pub params: Value,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

#[derive(Clone)]
pub struct Cdp {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    /// the reader stopped: a call after that gets no answer ever, it fails at once in
    /// stead of waiting its whole timeout (30 s on a dead sign-in window)
    closed: Arc<AtomicBool>,
}

impl Cdp {
    /// Talk to a browser started with --remote-debugging-pipe: json messages that end
    /// in a NUL byte, one pipe each way. No port, so no other program can connect.
    /// Plain threads do the io, that works the same for unix pipes and windows handles.
    pub fn over_pipe(
        reader: impl std::io::Read + Send + 'static,
        mut writer: impl std::io::Write + Send + 'static,
    ) -> (Self, mpsc::UnboundedReceiver<CdpEvent>) {
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let pending: Pending = Arc::default();

        std::thread::spawn(move || {
            while let Some(text) = out_rx.blocking_recv() {
                let ok = writer
                    .write_all(text.as_bytes())
                    .and_then(|()| writer.write_all(&[0]))
                    .and_then(|()| writer.flush());
                if ok.is_err() {
                    break;
                }
            }
        });

        let waiting = pending.clone();
        let closed = Arc::new(AtomicBool::new(false));
        let gone = closed.clone();
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            let mut reader = std::io::BufReader::new(reader);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(0, &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if buf.last() == Some(&0) {
                    buf.pop();
                }
                if buf.len() > MAX_PIPE_MESSAGE {
                    tracing::warn!("devtools message too big, dropped");
                    continue;
                }
                let Ok(text) = std::str::from_utf8(&buf) else {
                    continue;
                };
                dispatch(text, &waiting, &ev_tx);
            }
            gone.store(true, Ordering::SeqCst);
            waiting.lock().unwrap_or_else(|e| e.into_inner()).clear();
        });

        let cdp = Self {
            out,
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            closed,
        };
        (cdp, ev_rx)
    }

    /// The same messages over a async stream: the TLS connection to kopermail-gateway,
    /// which relays them to the browser there. Both tasks stop when the stream closes;
    /// with the handles the owner can stop them sooner (that closes the connection).
    pub fn over_stream<S>(
        stream: S,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<CdpEvent>,
        [tokio::task::JoinHandle<()>; 2],
    )
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
    {
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};

        let (read, mut write) = tokio::io::split(stream);
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let pending: Pending = Arc::default();

        let writer = tokio::spawn(async move {
            while let Some(text) = out_rx.recv().await {
                let mut frame = text.into_bytes();
                frame.push(0);
                if write.write_all(&frame).await.is_err() || write.flush().await.is_err() {
                    break;
                }
            }
            let _ = write.shutdown().await;
        });

        let waiting = pending.clone();
        let closed = Arc::new(AtomicBool::new(false));
        let gone = closed.clone();
        let reader = tokio::spawn(async move {
            // 64 KiB: a screenshot of many MB takes far fewer reads than with 8 KiB
            let mut reader = tokio::io::BufReader::with_capacity(64 * 1024, read);
            let mut buf = Vec::new();
            loop {
                // one big message (a screenshot) must not keep its memory for the
                // whole session
                if buf.capacity() > 1 << 20 {
                    buf = Vec::new();
                }
                buf.clear();
                // never more than one message and its NUL in memory
                let mut limited = (&mut reader).take(MAX_PIPE_MESSAGE as u64 + 1);
                match limited.read_until(0, &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if buf.last() != Some(&0) {
                    // too big or cut off: over a stream there is no way back in step
                    if buf.len() > MAX_PIPE_MESSAGE {
                        tracing::warn!("devtools message too big, gateway connection closed");
                    }
                    break;
                }
                buf.pop();
                let Ok(text) = std::str::from_utf8(&buf) else {
                    continue;
                };
                dispatch(text, &waiting, &ev_tx);
            }
            gone.store(true, Ordering::SeqCst);
            waiting.lock().unwrap_or_else(|e| e.into_inner()).clear();
        });

        let cdp = Self {
            out,
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            closed,
        };
        (cdp, ev_rx, [reader, writer])
    }

    /// The browser on the other side is gone, every call fails from now on.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub async fn call(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        self.call_with_timeout(method, params, session, CALL_TIMEOUT)
            .await
    }

    /// For calls that wait on the network, like a fetch in the page.
    pub async fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        // also when the caller stops waiting (a aborted task): nothing stays in the list
        let _waiting = Waiting { cdp: self, id };
        // after the insert: the reader sets the flag before it clears the waiting calls,
        // so a call is either cleared or sees the flag
        if self.closed.load(Ordering::SeqCst) {
            bail!("browser connection closed during {method}");
        }
        if self.out.send(msg.to_string()).is_err() {
            bail!("browser connection closed");
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result.with_context(|| format!("{method} failed")),
            Ok(Err(_)) => bail!("browser connection closed during {method}"),
            Err(_) => bail!("{method} timed out"),
        }
    }

    fn forget(&self, id: u64) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }
}

/// A call that waits for its answer.
struct Waiting<'a> {
    cdp: &'a Cdp,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.cdp.forget(self.id);
    }
}

enum Incoming {
    Response(u64, Result<Value>),
    Event(CdpEvent),
    Other,
}

fn classify(v: Value) -> Incoming {
    if let Some(id) = v.get("id").and_then(Value::as_u64) {
        let result = match v.get("error") {
            Some(err) => {
                let m = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error");
                Err(anyhow!("devtools: {m}"))
            }
            None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
        };
        return Incoming::Response(id, result);
    }
    match v.get("method").and_then(Value::as_str) {
        Some(method) => Incoming::Event(CdpEvent {
            method: method.to_owned(),
            session_id: v
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            params: v.get("params").cloned().unwrap_or(Value::Null),
        }),
        None => Incoming::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_responses_errors_and_events() {
        match classify(json!({"id": 3, "result": {"x": 1}})) {
            Incoming::Response(3, Ok(v)) => assert_eq!(v["x"], 1),
            _ => panic!("expected ok response"),
        }
        match classify(json!({"id": 4, "error": {"code": -32000, "message": "nope"}})) {
            Incoming::Response(4, Err(e)) => assert!(e.to_string().contains("nope")),
            _ => panic!("expected error response"),
        }
        match classify(
            json!({"method": "Network.requestWillBeSent", "sessionId": "S", "params": {}}),
        ) {
            Incoming::Event(ev) => {
                assert_eq!(ev.method, "Network.requestWillBeSent");
                assert_eq!(ev.session_id.as_deref(), Some("S"));
            }
            _ => panic!("expected event"),
        }
        assert!(matches!(classify(json!({"weird": true})), Incoming::Other));
    }

    #[test]
    fn unknown_fields_do_not_break_anything() {
        let ev =
            json!({"method": "X.newThing", "params": {"brandNew": [1, 2], "kind": "notInAnyEnum"}});
        assert!(matches!(classify(ev), Incoming::Event(_)));
    }

    /// A browser that never says anything, till the sender goes.
    struct Silent(std::sync::mpsc::Receiver<()>);

    impl std::io::Read for Silent {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            let _ = self.0.recv();
            Ok(0)
        }
    }

    #[tokio::test]
    async fn a_call_nobody_waits_for_is_not_kept() {
        let (keep, quiet) = std::sync::mpsc::channel();
        let (cdp, _events) = Cdp::over_pipe(Silent(quiet), std::io::sink());
        let waiting = || cdp.pending.lock().unwrap().len();
        {
            let call = cdp.call("Page.enable", json!({}), None);
            // stopped half way, like a aborted task
            assert!(tokio::time::timeout(Duration::from_millis(50), call).await.is_err());
        }
        assert_eq!(waiting(), 0);
        let short = Duration::from_millis(20);
        assert!(cdp.call_with_timeout("Page.enable", json!({}), None, short).await.is_err());
        assert_eq!(waiting(), 0);
        drop(keep);
    }

    #[tokio::test]
    async fn a_call_after_the_browser_went_fails_at_once() {
        // the reader ends at once, like a pipe of a browser that is gone
        let (cdp, _events) = Cdp::over_pipe(std::io::empty(), std::io::sink());
        // give the reader thread its moment to see the end
        for _ in 0..100 {
            if cdp.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let started = std::time::Instant::now();
        let err = cdp
            .call("Storage.setCookies", json!({}), None)
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("connection closed"), "{err:#}");
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// The app stops its event pump before it asks the browser to quit. The page still
    /// loads then, so events keep coming.
    #[tokio::test]
    async fn calls_still_work_when_nobody_listens_to_events() {
        use std::io::Write as _;
        let (from_browser, mut browser) = std::io::pipe().unwrap();
        let (cdp, events) = Cdp::over_pipe(from_browser, std::io::sink());
        drop(events);
        let event = b"{\"method\":\"Network.requestWillBeSent\",\"params\":{}}\0";
        browser.write_all(event).unwrap();
        // the reader gets its moment for the event
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!cdp.is_closed());
        let answer = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            browser.write_all(b"{\"id\":1,\"result\":{}}\0").unwrap();
        };
        let (closed, ()) = tokio::join!(cdp.call("Browser.close", json!({}), None), answer);
        closed.unwrap();
    }

    #[tokio::test]
    async fn calls_over_a_gateway_work_too_when_nobody_listens() {
        use tokio::io::AsyncWriteExt as _;
        let (ours, mut gateway) = tokio::io::duplex(4096);
        let (cdp, events, _tasks) = Cdp::over_stream(ours);
        drop(events);
        gateway.write_all(b"{\"method\":\"Page.loadEventFired\"}\0").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!cdp.is_closed());
        let answer = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            gateway.write_all(b"{\"id\":1,\"result\":{}}\0").await.unwrap();
        };
        let (closed, ()) = tokio::join!(cdp.call("Browser.close", json!({}), None), answer);
        closed.unwrap();
    }
}
