// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The kopermail side: connect to the gateway, sign in, and get a Cdp that talks to the
//! browser on that machine as if it ran here.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use super::pin::{PinnedCert, parse_fingerprint};
use super::proto::{self, HANDSHAKE_TIMEOUT, Hello, REPLY_TIMEOUT, Reply};
use crate::cdp::{Cdp, CdpEvent};
use crate::tokens::Secret;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// tries when the gateway is not there yet (the vm still boots), 2 s then 4 s between
const TRIES: u32 = 3;
/// pause before asking again when an other sign-in window is open on the gateway.
/// The gateway self already holds us up to 12 s before it says busy
const BUSY_PAUSE: Duration = Duration::from_secs(3);
/// how long we keep waiting on an other sign-in, after that the error is shown
const BUSY_MAX: Duration = Duration::from_secs(20 * 60);

/// Where the browser of a account runs when it is not on this machine.
#[derive(Debug, Clone)]
pub struct GatewayTarget {
    /// host:port of kopermail-gateway
    pub address: String,
    /// sha-256 of its certificate, as `kopermail-gateway fingerprint` prints it
    pub fingerprint: String,
    pub user: String,
    pub password: Secret,
    /// name of this kopermail computer, the gateway shows it. Empty: not sent
    pub client: String,
    /// name of the account as kopermail shows it, the gateway shows it. Empty: not sent
    pub account: String,
}

/// What a failed connect means for the user. Only `Unreachable` is worth a retry.
#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error(
        "Cannot reach the gateway at {0}. Is the machine on, and kopermail-gateway started there? ({1})"
    )]
    Unreachable(String, String),
    #[error(
        "The gateway at {0} has a other certificate than the fingerprint in Settings > Gateway. Check it with `kopermail-gateway fingerprint`"
    )]
    WrongCertificate(String),
    #[error("The gateway refused the sign-in: wrong user name or password")]
    Denied,
    #[error("The gateway is locked after too many wrong passwords. Try again in {}", minutes(*.0))]
    Locked(u64),
    #[error("Gateway: {0}")]
    Refused(String),
}

fn minutes(n: u64) -> String {
    if n == 1 { "1 minute".into() } else { format!("{n} minutes") }
}

/// The connection to the gateway. Dropping it closes the connection, the gateway then
/// closes the browser.
pub struct RemoteBrowser {
    tasks: [JoinHandle<()>; 2],
}

impl RemoteBrowser {
    /// Wait until the gateway closed the connection (the browser quit after
    /// Browser.close), at most `limit`; then close it from here.
    pub async fn wait_exit(mut self, limit: Duration) {
        let reader = &mut self.tasks[0];
        if tokio::time::timeout(limit, reader).await.is_err() {
            tracing::debug!("gateway did not close the browser in time");
        }
    }
}

impl Drop for RemoteBrowser {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

fn tls_config(fingerprint: &str) -> Result<rustls::ClientConfig> {
    let want = parse_fingerprint(fingerprint)
        .context("the gateway fingerprint in the settings is not valid")?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(PinnedCert::new(want, provider.clone()));
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(cfg)
}

/// The host part of host:port, also for [v6]:port.
fn host_of(address: &str) -> &str {
    if let Some(rest) = address.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    address.rsplit_once(':').map_or(address, |(h, _)| h)
}

/// TCP and TLS with the pinned certificate.
async fn open(target: &GatewayTarget) -> Result<TlsStream<TcpStream>, GatewayError> {
    if target.password.expose().is_empty() {
        return Err(GatewayError::Refused(
            "no password saved, set it in Settings > Gateway".into(),
        ));
    }
    let config = tls_config(&target.fingerprint)
        .map_err(|e| GatewayError::Refused(format!("{e:#}")))?;
    let name = ServerName::try_from(host_of(&target.address).to_owned())
        .map_err(|_| GatewayError::Refused("the gateway address is not valid".into()))?;
    let unreachable = |e: String| GatewayError::Unreachable(target.address.clone(), e);

    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&target.address))
        .await
        .map_err(|_| unreachable("no answer".into()))?
        .map_err(|e| unreachable(e.to_string()))?;
    let _ = tcp.set_nodelay(true);
    netproxy::keep_alive(&tcp);
    let tls = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        TlsConnector::from(Arc::new(config)).connect(name, tcp),
    )
    .await
    .map_err(|_| unreachable("TLS handshake timed out".into()))?;
    tls.map_err(|e| {
        let bad_cert = e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            .is_some_and(|r| matches!(r, rustls::Error::InvalidCertificate(_)));
        if bad_cert {
            GatewayError::WrongCertificate(target.address.clone())
        } else {
            unreachable(e.to_string())
        }
    })
}

/// Send the hello, read the reply; Ok only for Reply::Ok.
async fn sign_in(
    tls: &mut TlsStream<TcpStream>,
    target: &GatewayTarget,
    hello: &Hello,
) -> Result<(), GatewayError> {
    let unreachable = |e: String| GatewayError::Unreachable(target.address.clone(), e);
    tokio::time::timeout(HANDSHAKE_TIMEOUT, proto::write_json(tls, hello))
        .await
        .map_err(|_| unreachable("the gateway does not read".into()))?
        .map_err(|e| unreachable(format!("{e:#}")))?;
    let reply: Reply = tokio::time::timeout(REPLY_TIMEOUT, proto::read_json(tls))
        .await
        .map_err(|_| unreachable("no answer from the gateway".into()))?
        .map_err(|e| unreachable(format!("{e:#}")))?;
    match reply {
        Reply::Ok => Ok(()),
        Reply::Denied => Err(GatewayError::Denied),
        Reply::Locked { retry_secs } => Err(GatewayError::Locked(retry_secs.div_ceil(60))),
        Reply::BadRequest { reason } | Reply::Failed { reason } => {
            Err(GatewayError::Refused(reason))
        }
    }
}

fn hello(target: &GatewayTarget, label: &str, headless: bool, start: &str, probe: bool) -> Hello {
    Hello {
        v: proto::VERSION,
        user: target.user.clone(),
        pass: target.password.expose().to_owned(),
        label: label.to_owned(),
        headless,
        start: start.to_owned(),
        probe,
        stats: false,
        forget: false,
        client: String::new(),
        account: String::new(),
    }
}

/// A older gateway knows no names in the hello and answers it "does not parse".
fn old_gateway_refused(e: &GatewayError) -> bool {
    matches!(e, GatewayError::Refused(r) if r.contains("does not parse") || r.contains("unknown field"))
}

/// Connect, sign in and start the browser on the gateway.
pub async fn connect(
    target: &GatewayTarget,
    label: &str,
    headless: bool,
    start: &str,
) -> std::result::Result<(Cdp, UnboundedReceiver<CdpEvent>, RemoteBrowser), GatewayError> {
    let mut h = hello(target, label, headless, start, false);
    h.client = proto::clean_name(&target.client);
    h.account = proto::clean_name(&target.account);
    let named = !h.client.is_empty() || !h.account.is_empty();
    let mut tls = open(target).await?;
    match sign_in(&mut tls, target, &h).await {
        Ok(()) => {}
        Err(e) if named && old_gateway_refused(&e) => {
            // the gateway closes after a bad hello, so a new connection, once, without names
            tracing::info!("the gateway does not know the names yet, signing in without them");
            h.client.clear();
            h.account.clear();
            tls = open(target).await?;
            sign_in(&mut tls, target, &h).await?;
        }
        Err(e) => return Err(e),
    }
    let (cdp, events, tasks) = Cdp::over_stream(tls);
    Ok((cdp, events, RemoteBrowser { tasks }))
}

/// Only check address, certificate and password; no browser starts.
pub async fn probe(target: &GatewayTarget) -> std::result::Result<(), GatewayError> {
    let mut tls = open(target).await?;
    let h = hello(target, "probe", true, crate::START_URL, true);
    sign_in(&mut tls, target, &h).await
}

/// The connection statistics of the gateway: a sign-in like Test connection, then one
/// long line with the numbers. A gateway of before this answers "does not parse".
pub async fn fetch_stats(
    target: &GatewayTarget,
) -> std::result::Result<super::stats::GatewayStats, GatewayError> {
    let mut tls = open(target).await?;
    let mut h = hello(target, "stats", true, crate::START_URL, false);
    h.stats = true;
    sign_in(&mut tls, target, &h).await.map_err(|e| match e {
        GatewayError::Refused(r) if r.contains("does not parse") => GatewayError::Refused(
            "this gateway has no statistics yet, update kopermail-gateway on that machine".into(),
        ),
        other => other,
    })?;
    let unreachable = |e: String| GatewayError::Unreachable(target.address.clone(), e);
    let line = tokio::time::timeout(
        REPLY_TIMEOUT,
        proto::read_line(&mut tls, super::stats::MAX_STATS_LINE),
    )
    .await
    .map_err(|_| unreachable("no statistics from the gateway".into()))?
    .map_err(|e| unreachable(format!("{e:#}")))?;
    let stats: super::stats::GatewayStats = serde_json::from_slice(&line)
        .map_err(|e| GatewayError::Refused(format!("the statistics do not parse: {e}")))?;
    Ok(stats.bounded())
}

/// Sign out on the gateway: it stops the session of `label` and wipes its sign-in there.
/// Ok only when that is done. Stop the own session of the account first, else it
/// connects again and makes a new profile.
pub async fn forget_on_gateway(target: &GatewayTarget, label: &str) -> Result<()> {
    if !proto::valid_label(label) {
        anyhow::bail!("not a valid account id");
    }
    let mut tls = open(target).await?;
    let mut h = hello(target, label, true, crate::START_URL, false);
    h.forget = true;
    sign_in(&mut tls, target, &h).await.map_err(forget_error)?;
    Ok(())
}

/// A gateway of before the sign out does not know the field, say what to do.
fn forget_error(e: GatewayError) -> GatewayError {
    if old_gateway_refused(&e) {
        return GatewayError::Refused(
            "this gateway cannot forget a sign-in yet, update kopermail-gateway on that machine"
                .into(),
        );
    }
    e
}

/// Connect with a few tries when the gateway is just not there (the vm still boots).
/// A wrong password or certificate is never tried again.
pub async fn connect_with_retry(
    target: &GatewayTarget,
    label: &str,
    headless: bool,
    start: &str,
) -> Result<(Cdp, UnboundedReceiver<CdpEvent>, RemoteBrowser)> {
    let mut wait = Duration::from_secs(2);
    let mut attempt = 1;
    let busy_until = tokio::time::Instant::now() + BUSY_MAX;
    loop {
        match connect(target, label, headless, start).await {
            Ok(ok) => return Ok(ok),
            // an other app has its sign-in window open, wait our turn. Does not count as a try
            Err(e) if is_sign_in_busy(&e) && tokio::time::Instant::now() < busy_until => {
                tracing::info!("gateway: an other sign-in window is open there, waiting for it");
                tokio::time::sleep(BUSY_PAUSE).await;
                continue;
            }
            Err(e @ GatewayError::Unreachable(..)) if attempt < TRIES => {
                tracing::warn!("gateway try {attempt} of {TRIES}: {e}");
            }
            Err(e) => return Err(e.into()),
        }
        tokio::time::sleep(wait).await;
        wait *= 2;
        attempt += 1;
    }
}

/// The gateway said an other sign-in window is open, so this one has to wait.
fn is_sign_in_busy(e: &GatewayError) -> bool {
    matches!(e, GatewayError::Refused(reason) if reason == proto::SIGN_IN_BUSY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_addresses() {
        assert_eq!(host_of("192.168.122.10:9443"), "192.168.122.10");
        assert_eq!(host_of("vm.local:9443"), "vm.local");
        assert_eq!(host_of("[fe80::1]:9443"), "fe80::1");
        assert_eq!(host_of("noport"), "noport");
    }

    #[test]
    fn bad_fingerprint_is_a_clear_error() {
        assert!(tls_config("nope").is_err());
        assert!(tls_config(&"AB".repeat(32)).is_ok());
    }

    #[test]
    fn old_gateway_answer_is_known() {
        let old = GatewayError::Refused("the hello does not parse".into());
        assert!(old_gateway_refused(&old));
        assert!(!old_gateway_refused(&GatewayError::Denied));
        assert!(!old_gateway_refused(&GatewayError::Refused("bad label".into())));
    }

    #[test]
    fn a_old_gateway_says_to_update_at_sign_out() {
        let old = forget_error(GatewayError::Refused("the hello does not parse".into()));
        assert!(old.to_string().contains("update kopermail-gateway"), "{old}");
        let other = forget_error(GatewayError::Refused("not wiped".into()));
        assert!(other.to_string().contains("not wiped"), "{other}");
        assert!(matches!(forget_error(GatewayError::Denied), GatewayError::Denied));
    }

    #[test]
    fn locked_text_reads_well() {
        assert!(GatewayError::Locked(1).to_string().ends_with("1 minute"));
        assert!(GatewayError::Locked(15).to_string().ends_with("15 minutes"));
    }

    #[test]
    fn only_the_busy_text_means_wait() {
        assert!(is_sign_in_busy(&GatewayError::Refused(proto::SIGN_IN_BUSY.into())));
        assert!(!is_sign_in_busy(&GatewayError::Refused("bad label".into())));
        assert!(!is_sign_in_busy(&GatewayError::Denied));
    }
}
