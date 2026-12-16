// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! `cfg(speech)`: the speech engine is in this build. Not on windows for arm, whisper.cpp
//! refuses the microsoft compiler there.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(speech)");
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let windows_arm = var("CARGO_CFG_TARGET_OS") == "windows" && var("CARGO_CFG_TARGET_ARCH") == "aarch64";
    if std::env::var_os("CARGO_FEATURE_ENGINE").is_some() && !windows_arm {
        println!("cargo:rustc-cfg=speech");
    }
}
