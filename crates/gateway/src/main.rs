// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! kopermail-gateway: runs the session browser of kopermail on this machine, for a
//! kopermail on a other one. kopermail connects over TLS (pinned certificate), signs in
//! with a user and password, and then drives the browser here over its devtools pipe.

mod autostart;
mod self_update;
mod cli;
mod icon;
mod setup;
mod tray;

// the core is in the lib, the android app uses it too. Imported here so the
// crate::config paths of the desktop parts stay as they are
use gateway::{config, logging, server, status, tls, users};
// only the windows tray and autostart use these two
#[cfg_attr(not(windows), allow(unused_imports))]
use gateway::{files, traffic};

fn main() -> std::process::ExitCode {
    // installer hooks first (windows). At a uninstall "start at login" goes too, else
    // the Run key points to a exe that is gone
    #[cfg(windows)]
    velopack::VelopackApp::build()
        // not at every start: `status` or `user add` next to a running gateway may not
        // update under it, serve does it when the port is free (self_update.rs)
        .set_auto_apply_on_startup(false)
        .on_before_uninstall_fast_callback(|_| {
            let _ = autostart::remove();
        })
        .run();
    match cli::run(std::env::args().skip(1).collect()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kopermail-gateway: {e:#}");
            tracing::error!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
