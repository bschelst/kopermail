// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! kopermail-gateway: runs the session browser of kopermail on this machine, for a
//! kopermail on a other one. kopermail connects over TLS (pinned certificate), signs in
//! with a user and password, and then drives the browser here over its devtools pipe.

mod autostart;
mod cli;
mod config;
mod files;
mod guard;
mod icon;
mod lockout;
mod logging;
mod relay;
mod server;
mod setup;
mod status;
mod tls;
mod traffic;
mod tray;
mod users;

fn main() -> std::process::ExitCode {
    match cli::run(std::env::args().skip(1).collect()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kopermail-gateway: {e:#}");
            tracing::error!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
