// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The session browser on a other machine, through kopermail-gateway. Needed when the
//! mail server only accepts a browser on a certain system (a Windows vm, say): that
//! browser makes every request, kopermail drives it over the devtools pipe, which runs
//! over TLS to the gateway in stead of a local pipe.

mod client;
mod pin;
pub mod proto;
pub mod stats;
pub mod stats_view;

pub use client::{
    GatewayError, GatewayTarget, RemoteBrowser, connect, connect_with_retry, fetch_stats,
    forget_on_gateway, probe,
};
pub use pin::{PinnedCert, fingerprint, parse_fingerprint};
