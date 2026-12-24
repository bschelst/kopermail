// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Turn the downloads of the desktop browser off before kopermail may say anything to it.
//! Kopermail asks the same, but a other client with a stolen password would not. The
//! setting stays as long as the devtools pipe is open, and the guard refuses to undo it.

use std::io::{Read, Write};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use session::PipeEnds;
use tokio::task::JoinHandle;

/// far above the ids of kopermail, next to the one of Browser.close in relay.rs
const DENY_ID: u64 = 2_000_000_001;
/// the answer is a few bytes, more then this is no answer
const MAX_ANSWER: usize = 1024 * 1024;

/// The question to the browser, and its pipes back once it said yes.
pub struct Denial {
    work: JoinHandle<Result<PipeEnds>>,
    pipes: Option<PipeEnds>,
}

impl Denial {
    /// Ask it, on a own thread: the pipes are blocking. When the browser is killed the
    /// pipe closes, so that thread never stays.
    pub fn ask((mut from, mut to): PipeEnds) -> Self {
        let work = tokio::task::spawn_blocking(move || -> Result<PipeEnds> {
            deny(&mut from, &mut to).context("the downloads of the browser could not be turned off")?;
            Ok((from, to))
        });
        Self { work, pipes: None }
    }

    /// True when the downloads are off, false when there is no answer yet after `limit`
    /// (a cold start can be slow). A error when the browser said no or is gone.
    pub async fn settled(&mut self, limit: Duration) -> Result<bool> {
        if self.pipes.is_some() {
            return Ok(true);
        }
        match tokio::time::timeout(limit, &mut self.work).await {
            Err(_) => Ok(false),
            Ok(done) => {
                self.pipes = Some(done.context("the browser check stopped")??);
                Ok(true)
            }
        }
    }

    /// The pipes, only with the downloads off.
    pub async fn into_pipes(mut self, limit: Duration) -> Result<PipeEnds> {
        if !self.settled(limit).await? {
            bail!("the browser did not turn its downloads off in time");
        }
        self.pipes.take().context("the browser pipes are gone")
    }
}

fn deny(from: &mut impl Read, to: &mut impl Write) -> Result<()> {
    let ask = json!({
        "id": DENY_ID,
        "method": "Browser.setDownloadBehavior",
        "params": { "behavior": "deny" },
    });
    let mut ask = ask.to_string().into_bytes();
    ask.push(0);
    to.write_all(&ask)?;
    to.flush()?;
    loop {
        let answer: Value = serde_json::from_slice(&read_message(from)?)
            .context("the browser gave no devtools answer")?;
        if answer["id"].as_u64() != Some(DENY_ID) {
            continue;
        }
        if answer["result"].is_object() {
            return Ok(());
        }
        bail!(
            "{}",
            answer["error"]["message"].as_str().unwrap_or("the browser said no")
        );
    }
}

/// One message without its NUL. Byte by byte: what comes after it belongs to the relay.
fn read_message(from: &mut impl Read) -> Result<Vec<u8>> {
    let mut msg = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        from.read_exact(&mut byte)
            .context("the browser closed its devtools pipe")?;
        if byte[0] == 0 {
            return Ok(msg);
        }
        if msg.len() == MAX_ANSWER {
            bail!("the devtools answer is too long");
        }
        msg.push(byte[0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn answered(wire: &str) -> (Result<()>, Vec<u8>, String) {
        let mut from = Cursor::new(wire.as_bytes().to_vec());
        let mut to = Vec::new();
        let done = deny(&mut from, &mut to);
        let mut rest = String::new();
        from.read_to_string(&mut rest).unwrap();
        (done, to, rest)
    }

    #[test]
    fn a_yes_is_waited_for_and_the_rest_stays_in_the_pipe() {
        let wire = format!("{{\"method\":\"x\"}}\0{{\"id\":{DENY_ID},\"result\":{{}}}}\0NEXT");
        let (done, sent, rest) = answered(&wire);
        done.unwrap();
        assert_eq!(rest, "NEXT");
        assert_eq!(sent.last(), Some(&0));
        let sent: Value = serde_json::from_slice(&sent[..sent.len() - 1]).unwrap();
        assert_eq!(sent["method"], "Browser.setDownloadBehavior");
        assert_eq!(sent["params"]["behavior"], "deny");
    }

    #[test]
    fn a_no_garbage_or_a_closed_pipe_is_a_error() {
        let no = format!("{{\"id\":{DENY_ID},\"error\":{{\"code\":-32601,\"message\":\"not here\"}}}}\0");
        assert!(answered(&no).0.unwrap_err().to_string().contains("not here"));
        assert!(answered(&format!("{{\"id\":{DENY_ID}}}\0")).0.is_err());
        assert!(answered("garbage\0").0.is_err());
        assert!(answered("").0.is_err());
    }

    #[tokio::test]
    async fn a_refused_denial_gives_no_pipes() {
        let no = format!("{{\"id\":{DENY_ID},\"error\":{{\"message\":\"no\"}}}}\0");
        let pipes: PipeEnds = (Box::new(Cursor::new(no.into_bytes())), Box::new(std::io::sink()));
        let done = Denial::ask(pipes).into_pipes(Duration::from_secs(5)).await;
        assert!(done.is_err());
    }

    #[tokio::test]
    async fn no_answer_gives_no_pipes() {
        let (from, browser) = std::io::pipe().unwrap();
        let pipes: PipeEnds = (Box::new(from), Box::new(std::io::sink()));
        let mut denial = Denial::ask(pipes);
        assert!(!denial.settled(Duration::from_millis(30)).await.unwrap());
        assert!(denial.into_pipes(Duration::from_millis(30)).await.is_err());
        // closes the pipe, so the reading thread ends too
        drop(browser);
    }
}
