// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Copy the devtools messages between the TLS connection and the browser pipes. What
//! kopermail sends is checked one message at a time (guard.rs); what the browser sends
//! goes back as it is, never parsed (screenshots of many MB).
//! Memory per connection is bounded: CHUNK bytes per buffer, CHANNEL chunks in flight,
//! one message from kopermail of at most MAX_MESSAGE.

use std::time::Duration;

use anyhow::Result;
use session::Launched;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{mpsc, watch};

use crate::guard::{self, Action};
use crate::traffic::Meter;

const CHUNK: usize = 64 * 1024;
const CHANNEL: usize = 16;
/// a mail with big attachments goes out in one Runtime.evaluate, the same cap as the
/// reader in session
const MAX_MESSAGE: usize = 96 * 1024 * 1024;
/// time the browser gets to quit by itself before it is killed
const EXIT_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    BrowserClosed,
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
                if pipe_w.write_all(&chunk).and_then(|()| pipe_w.flush()).is_err() {
                    break;
                }
            }
        })?;
    Ok(())
}

/// Messages from kopermail: cut at the NUL, each one past the guard.
async fn client_to_browser<R: AsyncRead + Unpin>(
    mut net_r: R,
    to_browser: &mpsc::Sender<Vec<u8>>,
    answers: &mpsc::Sender<Vec<u8>>,
    meter: &Meter,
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
            match guard::check(&msg) {
                Action::Forward => {
                    msg.push(0);
                    let frame = std::mem::take(&mut msg);
                    if to_browser.send(frame).await.is_err() {
                        return Ended::BrowserClosed;
                    }
                }
                Action::Refuse { answer, reason } => {
                    tracing::warn!("blocked a devtools command: {reason}");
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
pub async fn relay<S>(
    stream: S,
    mut launched: Launched,
    mut stop: watch::Receiver<bool>,
    meter: &Meter,
) -> Result<Ended>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (pipe_r, pipe_w) = launched.take_pipes()?;
    let (net_r, mut net_w) = tokio::io::split(stream);
    let (to_net, mut from_browser) = mpsc::channel::<Vec<u8>>(CHANNEL);
    let (to_browser, for_browser) = mpsc::channel::<Vec<u8>>(CHANNEL);
    let (answer_tx, mut answer_rx) = mpsc::channel::<Vec<u8>>(CHANNEL);

    // the pipes are plain blocking handles (unix fds, windows anonymous pipes): one
    // thread each, the same as the client side of the pipe in session
    spawn_pipe_reader(pipe_r, to_net)?;
    spawn_pipe_writer(pipe_w, for_browser)?;

    let ended = tokio::select! {
        e = browser_to_client(&mut net_w, &mut from_browser, &mut answer_rx, meter) => e,
        e = client_to_browser(net_r, &to_browser, &answer_tx, meter) => e,
        _ = async { let _ = stop.wait_for(|s| *s).await; } => Ended::Stopped,
    };

    if ended != Ended::BrowserClosed {
        // ask it to quit itself: a killed browser leaves a crashed profile, and kopermail
        // normally sent this already. The id is far above what kopermail uses.
        let msg = b"{\"id\":2000000000,\"method\":\"Browser.close\"}\0".to_vec();
        let _ = to_browser.try_send(msg);
    }
    drop(to_browser);
    // a kopermail that is gone does not read the close_notify: never hang on that
    let _ = tokio::time::timeout(Duration::from_secs(2), net_w.shutdown()).await;
    launched.wait_exit(EXIT_GRACE).await;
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
            client_to_browser(server, &to_browser, &answer_tx, &m).await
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
        assert!(browser_rx.try_recv().is_err(), "nothing else reached the browser");
        // every byte from kopermail is counted, also the refused ones
        let counted = meter.snapshot_in();
        assert_eq!(counted, 45 + 48 + 8, "{counted}");
    }

    #[tokio::test]
    async fn answers_wait_for_the_end_of_a_browser_message() {
        let (mut net_w, mut client) = tokio::io::duplex(4096);
        let (to_net, mut from_browser) = mpsc::channel(CHANNEL);
        let (answer_tx, mut answer_rx) = mpsc::channel(CHANNEL);
        // half a browser message is out, the answer comes, then the rest
        to_net.send(b"{\"a\":".to_vec()).await.unwrap();
        let writer = tokio::spawn(async move {
            browser_to_client(&mut net_w, &mut from_browser, &mut answer_rx, &Meter::default()).await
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
        assert!(got.starts_with(b"{\"a\":1}\0"), "{:?}", String::from_utf8_lossy(&got));
    }
}
