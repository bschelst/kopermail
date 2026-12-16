// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The microphone of the system, always given as mono 16 kHz.

use std::sync::mpsc::SyncSender;

use anyhow::Result;

#[cfg(any(windows, target_os = "macos"))]
#[path = "mic_cpal.rs"]
mod system;
#[cfg(not(any(windows, target_os = "macos")))]
#[path = "mic_pulse.rs"]
mod system;

/// Open as long as this lives.
pub(crate) struct Mic {
    _open: system::Open,
}

/// The sound goes to `out`. When nobody takes it in time it is dropped, the driver never
/// waits. A sound card that goes away closes the channel or sends an error.
pub(crate) fn open(out: SyncSender<Result<Vec<f32>>>) -> Result<Mic> {
    Ok(Mic { _open: system::open(out)? })
}
