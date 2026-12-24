// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The core of kopermail-gateway, without tray, setup window or command line: the TLS
//! server, the users, the lockout, the guard on the devtools commands, the relay and the
//! traffic stats. The desktop program and the android app both run this.

pub mod config;
pub mod devtools_ws;
pub mod downloads;
pub mod files;
mod forget;
pub mod guard;
pub mod lockout;
pub mod logging;
pub mod relay;
pub mod server;
pub mod sign_in_turn;
pub mod status;
pub mod tls;
pub mod traffic;
pub mod users;
