// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! UID SEARCH that sees a no of the server. The one of the library stops at the closing line
//! and does not look what it says, so a refused search or a broken line was an empty list,
//! and an empty list of all mails made the sync clean out the folder.

use std::collections::HashSet;
use std::fmt::Debug;

use async_imap::error::Error;
use async_imap::imap_proto::{MailboxDatum, Response, Status};
use tokio::io::{AsyncRead, AsyncWrite};

/// The uids in the open folder that fit `query`, only when the server said OK.
pub(super) async fn uid_search<T>(
    s: &mut async_imap::Session<T>,
    query: impl AsRef<str>,
) -> Result<HashSet<u32>, Error>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let id = s.run_command(format!("UID SEARCH {}", query.as_ref())).await?;
    let mut uids = HashSet::new();
    while let Some(line) = s.read_response().await? {
        match line.parsed() {
            Response::MailboxData(MailboxDatum::Search(found)) => uids.extend(found.iter().copied()),
            Response::Done { tag, status, outcome } if *tag == id => {
                let said = format!("code: {:?}, info: {:?}", outcome.code, outcome.information);
                return match status {
                    Status::Ok => Ok(uids),
                    Status::No => Err(Error::No(said)),
                    _ => Err(Error::Bad(said)),
                };
            }
            // news about the folder in between, the next select tells it again
            _ => {}
        }
    }
    Err(Error::ConnectionLost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    /// A search on a server that answers with these lines, `#` is the tag of the command.
    /// After it the line is closed.
    async fn search(answer: &'static str) -> Result<HashSet<u32>, Error> {
        let (here, there) = tokio::io::duplex(4096);
        let server = tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(there);
            let mut lines = BufReader::new(r).lines();
            for say in ["# OK in\r\n", answer] {
                let line = lines.next_line().await.unwrap().unwrap();
                let tag = line.split(' ').next().unwrap();
                w.write_all(say.replace('#', tag).as_bytes()).await.unwrap();
            }
            w.shutdown().await.unwrap();
        });
        let mut s = async_imap::Client::new(here).login("me", "secret").await.map_err(|(e, _)| e)?;
        let found = uid_search(&mut s, "ALL").await;
        server.await.unwrap();
        found
    }

    #[tokio::test]
    async fn only_an_ok_gives_a_list() {
        let found = search("* SEARCH 4 7\r\n* 9 EXISTS\r\n* SEARCH 9\r\n# OK done\r\n").await.unwrap();
        assert_eq!(found, HashSet::from([4, 7, 9]));
        assert!(search("* SEARCH\r\n# OK done\r\n").await.unwrap().is_empty());
        assert!(matches!(search("# NO not now\r\n").await, Err(Error::No(_))));
        assert!(matches!(search("* SEARCH 4\r\n# BAD what\r\n").await, Err(Error::Bad(_))));
    }

    #[tokio::test]
    async fn a_line_that_breaks_is_not_an_empty_folder() {
        assert!(search("* SEARCH 4 7\r\n").await.is_err());
        assert!(search("").await.is_err());
    }
}
