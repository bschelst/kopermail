// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Copy the devtools messages between the TLS connection and the browser pipes. What
//! kopermail sends is checked one message at a time (guard.rs); what the browser sends
//! goes back as it is, never parsed (screenshots of many MB).
//! Memory per connection is bounded: CHUNK bytes per buffer, CHANNEL chunks in flight
//! to kopermail, BROWSER_QUEUE whole messages to the browser, one message from kopermail
//! of at most MAX_MESSAGE.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;
use session::Launched;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{mpsc, watch};

use crate::downloads::Denial;
use crate::guard::{self, Action};
use crate::traffic::Meter;

const CHUNK: usize = 64 * 1024;
const CHANNEL: usize = 16;
/// whole messages to the browser, each up to MAX_MESSAGE: 16 of them was 1.5 GB on a phone
const BROWSER_QUEUE: usize = 2;
/// a browser that took no message for this long is frozen (webview of a locked phone).
/// The connection ends then: waiting for ever also hid a kopermail that went away, and
/// its session place stayed busy
const BROWSER_STALL: Duration = Duration::from_secs(120);
/// a mail with big attachments goes out in one Runtime.evaluate, the same cap as the
/// reader in session
const MAX_MESSAGE: usize = 96 * 1024 * 1024;
/// time the browser gets to quit by itself before it is killed
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// a slow cold start gets this long for its first answer, kopermail waits 120 s on it
const SLOW_START: Duration = Duration::from_secs(120);
/// a browser that never answered is not asked to quit, it is killed after this
const KILL_GRACE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    BrowserClosed,
    /// the browser took nothing for BROWSER_STALL
    BrowserStalled,
    ClientClosed,
    /// kopermail sent something that is no devtools command
    Refused,
    Stopped,
}

/// Read the browser pipe and send it on in chunks that end at a message end where
/// they can: a error answer of the guard may only go between two whole messages.
fn spawn_pipe_reader(
    mut pipe_r: impl std::io::Read + Send + 'static,
    to_net: mpsc::Sender<Vec<u8>>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("gateway-pipe-in".into())
        .spawn(move || {
            let mut buf = vec![0u8; CHUNK];
            loop {
                let n = match pipe_r.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let data = &buf[..n];
                let parts: [&[u8]; 2] = match data.iter().rposition(|&b| b == 0) {
                    Some(p) => [&data[..=p], &data[p + 1..]],
                    None => [data, &[]],
                };
                for part in parts.into_iter().filter(|p| !p.is_empty()) {
                    if to_net.blocking_send(part.to_vec()).is_err() {
                        return;
                    }
                }
            }
        })?;
    Ok(())
}

fn spawn_pipe_writer(
    mut pipe_w: impl std::io::Write + Send + 'static,
    mut for_browser: mpsc::Receiver<Vec<u8>>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("gateway-pipe-out".into())
        .spawn(move || {
            while let Some(chunk) = for_browser.blocking_recv() {
                if pipe_w
                    .write_all(&chunk)
                    .and_then(|()| pipe_w.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;
    Ok(())
}

/// Messages from kopermail: cut at the NUL, each one past the guard. While `paused`
/// every one gets a error answer back, the connection itself stays.
async fn client_to_browser<R: AsyncRead + Unpin>(
    mut net_r: R,
    to_browser: &mpsc::Sender<Vec<u8>>,
    answers: &mpsc::Sender<Vec<u8>>,
    meter: &Meter,
    paused: &AtomicBool,
) -> Ended {
    let mut buf = vec![0u8; CHUNK];
    let mut msg: Vec<u8> = Vec::new();
    loop {
        let n = match net_r.read(&mut buf).await {
            Ok(0) | Err(_) => return Ended::ClientClosed,
            Ok(n) => n,
        };
        // only how much, never what
        meter.add_in(n);
        let mut rest = &buf[..n];
        while let Some(p) = rest.iter().position(|&b| b == 0) {
            msg.extend_from_slice(&rest[..p]);
            rest = &rest[p + 1..];
            let hold = paused.load(Ordering::Relaxed);
            match guard::check_with(&msg, hold) {
                Action::Forward => {
                    msg.push(0);
                    let frame = std::mem::take(&mut msg);
                    match tokio::time::timeout(BROWSER_STALL, to_browser.send(frame)).await {
                        Ok(Ok(())) => {}
                        Ok(Err(_)) => return Ended::BrowserClosed,
                        Err(_) => {
                            tracing::warn!(
                                "closing the connection: the browser took nothing for {} s",
                                BROWSER_STALL.as_secs()
                            );
                            return Ended::BrowserStalled;
                        }
                    }
                }
                Action::Refuse { answer, reason } => {
                    // paused: every command comes here, that is no warning worth
                    if !hold {
                        tracing::warn!("blocked a devtools command: {reason}");
                    }
                    msg.clear();
                    if answers.send(answer).await.is_err() {
                        return Ended::ClientClosed;
                    }
                }
                Action::Close(reason) => {
                    tracing::warn!("closing the connection: {reason}");
                    return Ended::Refused;
                }
            }
            // one big message must not keep its memory
            if msg.capacity() > 1 << 20 {
                msg = Vec::new();
            }
        }
        msg.extend_from_slice(rest);
        if msg.len() > MAX_MESSAGE {
            tracing::warn!("closing the connection: a devtools message over the limit");
            return Ended::Refused;
        }
    }
}

/// The browser's messages to kopermail, and the guard's answers in between, only
/// where a browser message just ended.
async fn browser_to_client<W: AsyncWrite + Unpin>(
    net_w: &mut W,
    from_browser: &mut mpsc::Receiver<Vec<u8>>,
    answers: &mut mpsc::Receiver<Vec<u8>>,
    meter: &Meter,
) -> Ended {
    let mut mid_message = false;
    loop {
        let next = tokio::select! {
            biased;
            Some(a) = answers.recv(), if !mid_message => a,
            c = from_browser.recv() => match c {
                Some(c) => {
                    mid_message = c.last() != Some(&0);
                    c
                }
                None => return Ended::BrowserClosed,
            },
        };
        if net_w.write_all(&next).await.is_err() || net_w.flush().await.is_err() {
            return Ended::ClientClosed;
        }
        meter.add_out(next.len());
    }
}

/// Relay until one side closes or `stop` turns true, then make sure the browser is gone.
/// Nothing of kopermail goes to the browser before `denial` is settled.
pub async fn relay<S>(
    stream: S,
    launched: Launched,
    denial: Denial,
    mut stop: watch::Receiver<bool>,
    meter: &Meter,
    paused: &AtomicBool,
) -> Result<Ended>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let denied = tokio::select! {
        p = denial.into_pipes(SLOW_START) => p.map(Some),
        _ = async { let _ = stop.wait_for(|s| *s).await; } => Ok(None),
    };
    let pipes = match denied {
        Ok(Some(p)) => p,
        other => {
            launched.wait_exit(KILL_GRACE).await;
            return other.map(|_| Ended::Stopped);
        }
    };
    // ask it to quit itself: a killed browser leaves a crashed profile, and kopermail
    // normally sent this already. The id is far above what kopermail uses.
    let close = b"{\"id\":2000000000,\"method\":\"Browser.close\"}\0".to_vec();
    let ended = relay_pipes(stream, pipes, stop, (meter, paused), Some(close)).await?;
    launched.wait_exit(EXIT_GRACE).await;
    Ok(ended)
}

/// Relay to the devtools of a android WebView (devtools_ws). The WebView belongs to the
/// app, it stays when kopermail goes: no Browser.close at the end. No Denial here: a
/// WebView has no Browser.setDownloadBehavior, and it saves nothing without a
/// DownloadListener of the app, which is never set.
pub async fn relay_webview<S>(
    stream: S,
    devtools: crate::devtools_ws::Devtools,
    stop: watch::Receiver<bool>,
    meter: &Meter,
    paused: &AtomicBool,
) -> Result<Ended>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let crate::devtools_ws::Devtools { pipes, closer } = devtools;
    let ended = relay_pipes(stream, pipes, stop, (meter, paused), None).await;
    // also on a error: the reading thread stops on the closed socket
    closer();
    ended
}

/// The relay itself, for every kind of browser that looks like a NUL pipe. `close` goes
/// to the browser at the end, when the browser did not close itself.
async fn relay_pipes<S>(
    stream: S,
    (pipe_r, pipe_w): (
        Box<dyn std::io::Read + Send>,
        Box<dyn std::io::Write + Send>,
    ),
    mut stop: watch::Receiver<bool>,
    (meter, paused): (&Meter, &AtomicBool),
    close: Option<Vec<u8>>,
) -> Result<Ended>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (net_r, mut net_w) = tokio::io::split(stream);
    let (to_net, mut from_browser) = mpsc::channel::<Vec<u8>>(CHANNEL);
    let (to_browser, for_browser) = mpsc::channel::<Vec<u8>>(BROWSER_QUEUE);
    let (answer_tx, mut answer_rx) = mpsc::channel::<Vec<u8>>(CHANNEL);

    // the pipes are plain blocking handles (unix fds, windows anonymous pipes, the
    // webview socket): one thread each, the same as the client side of the pipe in session
    spawn_pipe_reader(pipe_r, to_net)?;
    spawn_pipe_writer(pipe_w, for_browser)?;

    let ended = tokio::select! {
        e = browser_to_client(&mut net_w, &mut from_browser, &mut answer_rx, meter) => e,
        e = client_to_browser(net_r, &to_browser, &answer_tx, meter, paused) => e,
        _ = async { let _ = stop.wait_for(|s| *s).await; } => Ended::Stopped,
    };

    if let Some(msg) = close.filter(|_| ended != Ended::BrowserClosed) {
        let _ = to_browser.try_send(msg);
    }
    drop(to_browser);
    // a kopermail that is gone does not read the close_notify: never hang on that
    let _ = tokio::time::timeout(Duration::from_secs(2), net_w.shutdown()).await;
    Ok(ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kopermail side over a in-memory pipe, the browser side as channels.
    #[tokio::test]
    async fn allowed_go_on_refused_come_back() {
        let (mut client, server) = tokio::io::duplex(4096);
        let (to_browser, mut browser_rx) = mpsc::channel(CHANNEL);
        let (answer_tx, mut answer_rx) = mpsc::channel(CHANNEL);
        let meter = std::sync::Arc::new(Meter::default());
        let m = meter.clone();
        let task = tokio::spawn(async move {
            client_to_browser(server, &to_browser, &answer_tx, &m, &AtomicBool::new(false)).await
        });
        client
            .write_all(b"{\"id\":1,\"method\":\"Page.enable\"}\0{\"id\":2,\"meth")
            .await
            .unwrap();
        client
            .write_all(b"od\":\"Target.createTarget\",\"params\":{\"url\":\"x\"}}\0")
            .await
            .unwrap();
        assert_eq!(
            browser_rx.recv().await.unwrap(),
            b"{\"id\":1,\"method\":\"Page.enable\"}\0"
        );
        let answer = answer_rx.recv().await.unwrap();
        assert!(answer.starts_with(b"{") && answer.ends_with(b"\0"));
        client.write_all(b"garbage\0").await.unwrap();
        assert_eq!(task.await.unwrap(), Ended::Refused);
        assert!(
            browser_rx.try_recv().is_err(),
            "nothing else reached the browser"
        );
        // every byte from kopermail is counted, also the refused ones
        let counted = meter.snapshot_in();
        assert_eq!(counted, 45 + 48 + 8, "{counted}");
    }

    /// paused nothing reaches the browser, the connection stays and goes on after
    #[tokio::test]
    async fn paused_commands_come_back_and_the_connection_stays() {
        let (mut client, server) = tokio::io::duplex(4096);
        let (to_browser, mut browser_rx) = mpsc::channel(CHANNEL);
        let (answer_tx, mut answer_rx) = mpsc::channel(CHANNEL);
        let paused = std::sync::Arc::new(AtomicBool::new(true));
        let p = paused.clone();
        let task = tokio::spawn(async move {
            client_to_browser(server, &to_browser, &answer_tx, &Meter::default(), &p).await
        });
        client
            .write_all(b"{\"id\":1,\"method\":\"Page.enable\"}\0")
            .await
            .unwrap();
        let answer = answer_rx.recv().await.unwrap();
        assert!(String::from_utf8_lossy(&answer).contains("paused"));
        assert!(browser_rx.try_recv().is_err());
        paused.store(false, Ordering::Relaxed);
        client
            .write_all(b"{\"id\":2,\"method\":\"Page.enable\"}\0")
            .await
            .unwrap();
        assert_eq!(
            browser_rx.recv().await.unwrap(),
            b"{\"id\":2,\"method\":\"Page.enable\"}\0"
        );
        drop(client);
        assert_eq!(task.await.unwrap(), Ended::ClientClosed);
    }

    #[tokio::test]
    async fn answers_wait_for_the_end_of_a_browser_message() {
        let (mut net_w, mut client) = tokio::io::duplex(4096);
        let (to_net, mut from_browser) = mpsc::channel(CHANNEL);
        let (answer_tx, mut answer_rx) = mpsc::channel(CHANNEL);
        // half a browser message is out, the answer comes, then the rest
        to_net.send(b"{\"a\":".to_vec()).await.unwrap();
        let writer = tokio::spawn(async move {
            browser_to_client(
                &mut net_w,
                &mut from_browser,
                &mut answer_rx,
                &Meter::default(),
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        answer_tx.send(b"ANSWER\0".to_vec()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        to_net.send(b"1}\0".to_vec()).await.unwrap();
        drop(to_net);
        assert_eq!(writer.await.unwrap(), Ended::BrowserClosed);
        let mut got = Vec::new();
        client.read_to_end(&mut got).await.unwrap();
        // the answer is either after the whole message or not written at all: never inside
        assert!(
            got.starts_with(b"{\"a\":1}\0"),
            "{:?}",
            String::from_utf8_lossy(&got)
        );
    }

    /// a fake WebView on a unix socket pair: it answers every command with its id
    #[cfg(unix)]
    #[tokio::test]
    async fn a_webview_session_goes_through_the_guard() {
        use crate::devtools_ws::{Devtools, WsReader, WsWriter};
        use std::io::{Read as _, Write as _};
        use std::os::unix::net::UnixStream;

        let (ours, mut webview) = UnixStream::pair().unwrap();
        let fake = std::thread::spawn(move || {
            // decode masked client frames, answer with a unmasked frame
            let mut seen = Vec::new();
            loop {
                let mut h = [0u8; 2];
                if webview.read_exact(&mut h).is_err() {
                    return seen;
                }
                let len = (h[1] & 0x7f) as usize;
                assert!(len < 126, "test messages are short");
                let mut mask = [0u8; 4];
                webview.read_exact(&mut mask).unwrap();
                let mut p = vec![0u8; len];
                webview.read_exact(&mut p).unwrap();
                p.iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| *b ^= mask[i & 3]);
                let text = String::from_utf8(p).unwrap();
                let answer = format!(
                    "{{\"id\":{},\"result\":{{}}}}",
                    &text[6..text.find(',').unwrap()]
                );
                let mut f = vec![0x81, answer.len() as u8];
                f.extend_from_slice(answer.as_bytes());
                webview.write_all(&f).unwrap();
                seen.push(text);
            }
        });
        let reader = ours.try_clone().unwrap();
        let closer = ours.try_clone().unwrap();
        let devtools = Devtools {
            pipes: (
                Box::new(WsReader::new(reader)),
                Box::new(WsWriter::new(ours)),
            ),
            closer: Box::new(move || {
                let _ = closer.shutdown(std::net::Shutdown::Both);
            }),
        };
        let (mut client, server) = tokio::io::duplex(4096);
        let (_stop_tx, stop) = watch::channel(false);
        let relay = tokio::spawn(async move {
            relay_webview(
                server,
                devtools,
                stop,
                &Meter::default(),
                &AtomicBool::new(false),
            )
            .await
        });
        client
            .write_all(b"{\"id\":7,\"method\":\"Page.enable\"}\0")
            .await
            .unwrap();
        // refused by the guard, never reaches the webview
        client
            .write_all(
                b"{\"id\":8,\"method\":\"Target.createTarget\",\"params\":{\"url\":\"x\"}}\0",
            )
            .await
            .unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 256];
        while got.iter().filter(|&&b| b == 0).count() < 2 {
            let n = client.read(&mut buf).await.unwrap();
            got.extend_from_slice(&buf[..n]);
        }
        let text = String::from_utf8_lossy(&got);
        assert!(text.contains("{\"id\":7,\"result\":{}}\0"), "{text}");
        assert!(text.contains("\"id\":8"), "the guard answered: {text}");
        drop(client);
        assert_eq!(relay.await.unwrap().unwrap(), Ended::ClientClosed);
        // the socket was shut, so the fake webview stopped too
        let seen = fake.join().unwrap();
        assert_eq!(
            seen,
            vec!["{\"id\":7,\"method\":\"Page.enable\"}".to_owned()]
        );
    }
}
