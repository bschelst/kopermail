// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Puts the gateway icon (the logo with Kg) in the windows exe. The tray takes the
//! same picture from assets/icons, see icon.rs.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/kopermail-gateway.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/kopermail-gateway.ico");
        if let Err(e) = res.compile() {
            // a missing resource compiler costs the icon, not the build
            println!("cargo:warning=no exe icon: {e}");
        }
    }
}
