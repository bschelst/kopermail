// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Puts the app icon in the windows exe. On linux the desktop entry carries the icon
//! (packaging/linux), on macos the app bundle does.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/kopermail.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/kopermail.ico");
        if let Err(e) = res.compile() {
            // a missing resource compiler costs the icon, not the build
            println!("cargo:warning=no exe icon: {e}");
        }
    }
}
