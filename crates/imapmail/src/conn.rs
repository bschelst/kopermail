// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The imap connection: tls from the first byte (port 993) or STARTTLS on any other port
//! (143), the certificate checked by the system like a browser does, then the login.
//! When STARTTLS is refused the connection stops: the password never goes plain.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
pub use outlook_core::text::valid_host;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;

pub type Session = async_imap::Session<TlsStream<TcpStream>>;

const CONNECT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
/// some servers check a password slow, after a wrong one on purpose
const LOGIN_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Where an imap account lives and who logs in. The password is not in here, it is
/// asked from the keyring when the connection is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub address: String,
    pub name: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub username: String,
}

impl Account {
    pub fn check(&self) -> Result<()> {
        if !valid_host(&self.imap_host) || !valid_host(&self.smtp_host) {
            bail!("a server name looks wrong, like imap.example.com");
        }
        if self.imap_port == 0 || self.smtp_port == 0 {
            bail!("a port is missing");
        }
        if self.username.is_empty() || self.username.chars().any(char::is_control) {
            bail!("the user name is missing");
        }
        Ok(())
    }
}

const IMAPS_PORT: u16 = 993;

async fn greeting<T>(client: &mut async_imap::Client<T>) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    tokio::time::timeout(CONNECT_WAIT, client.read_response())
        .await
        .context("no greeting from the server in time")?
        .context("no greeting from the server")?
        .context("the server closed the connection")?;
    Ok(())
}

/// Plain greeting, then STARTTLS; the stream comes back for the tls handshake.
/// Nothing else is said before tls (no login, no capability trust).
async fn start_tls(tcp: TcpStream) -> Result<TcpStream> {
    let mut client = async_imap::Client::new(tcp);
    greeting(&mut client).await?;
    tokio::time::timeout(
        CONNECT_WAIT,
        client.run_command_and_check_ok("STARTTLS", None),
    )
    .await
    .context("the server did not answer STARTTLS in time")?
    .context("the server does not do STARTTLS on this port, use 993")?;
    Ok(client.into_inner())
}

pub(crate) fn tls() -> Result<TlsConnector> {
    use rustls_platform_verifier::ConfigVerifierExt as _;
    let config = ClientConfig::with_platform_verifier().context("no system certificates")?;
    Ok(TlsConnector::from(Arc::new(config)))
}

pub async fn connect(a: &Account, login: &crate::auth::Login) -> Result<Session> {
    a.check()?;
    let tcp = tokio::time::timeout(
        CONNECT_WAIT,
        // direct, or over the socks5 proxy of the user
        netproxy::connect_tcp(a.imap_host.as_str(), a.imap_port),
    )
    .await
    .context("the mail server did not answer in time")?
    .with_context(|| format!("cannot reach {}", a.imap_host))?;
    let name = ServerName::try_from(a.imap_host.clone()).context("bad server name")?;
    let tcp = if a.imap_port == IMAPS_PORT {
        tcp
    } else {
        start_tls(tcp).await?
    };
    let stream = tokio::time::timeout(CONNECT_WAIT, tls()?.connect(name, tcp))
        .await
        .context("the secure connection did not start in time")?
        .context("the secure connection failed (certificate?)")?;
    let mut client = async_imap::Client::new(stream);
    if a.imap_port == IMAPS_PORT {
        greeting(&mut client).await?;
    }
    tokio::time::timeout(LOGIN_WAIT, log_in(client, a, login))
        .await
        .context("the mail server did not answer the login in time")?
}

async fn log_in(
    client: async_imap::Client<TlsStream<TcpStream>>,
    a: &Account,
    login: &crate::auth::Login,
) -> Result<Session> {
    match login {
        crate::auth::Login::Password(password) => client
            .login(&a.username, password)
            .await
            .map_err(|(e, _)| e)
            .context("login refused: check the user name and the (app) password"),
        crate::auth::Login::Bearer(token) => client
            .authenticate("XOAUTH2", crate::auth::XOAuth2::new(&a.username, token))
            .await
            .map_err(|(e, _)| e)
            .context("google refused the sign-in token, sign in with Google again"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_host_names() {
        assert!(valid_host("imap.gmail.com"));
        assert!(!valid_host("imap.gmail.com/x"));
        assert!(!valid_host("localhost"));
        assert!(!valid_host("-x.com"));
        assert!(!valid_host("a b.com"));
    }

    /// a server that says no to STARTTLS: stop, and no login line ever goes out
    #[test]
    fn no_starttls_no_login() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = l.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut c, _) = l.accept().await.unwrap();
                c.write_all(b"* OK hello\r\n").await.unwrap();
                let mut buf = vec![0u8; 256];
                let n = c.read(&mut buf).await.unwrap();
                let line = String::from_utf8_lossy(&buf[..n]).into_owned();
                let tag = line.split(' ').next().unwrap_or("A1").to_owned();
                c.write_all(format!("{tag} BAD no tls here\r\n").as_bytes())
                    .await
                    .unwrap();
                let mut rest = Vec::new();
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    c.read_to_end(&mut rest),
                )
                .await;
                (line, String::from_utf8_lossy(&rest).into_owned())
            });
            let tcp = TcpStream::connect(addr).await.unwrap();
            let r = start_tls(tcp).await;
            assert!(r.is_err());
            let (first, rest) = server.await.unwrap();
            assert!(first.contains("STARTTLS"));
            assert!(!rest.to_ascii_uppercase().contains("LOGIN"));
        });
    }
}
