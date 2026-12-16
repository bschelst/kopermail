// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Linux and bsd: the simple api of pulseaudio, pipewire answers to it too. The server
//! changes the rate and the channels for us. The library is loaded here and not linked:
//! a system without it still runs the app, only dictating says what is missing.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;

use anyhow::{Context as _, Result, bail};
use libloading::{Library, Symbol};

use crate::RATE;

const STREAM_RECORD: c_int = 2;
#[cfg(target_endian = "little")]
const SAMPLE_FLOAT32: c_int = 5;
#[cfg(target_endian = "big")]
const SAMPLE_FLOAT32: c_int = 6;
/// 60 ms at once
const PART: usize = RATE * 60 / 1000;

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

/// all "the server may choose" but the size of a part, else it waits for seconds of sound
#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

type New = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    c_int,
    *const c_char,
    *const c_char,
    *const SampleSpec,
    *const c_void,
    *const BufferAttr,
    *mut c_int,
) -> *mut c_void;
type Read = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut c_int) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);
type StrError = unsafe extern "C" fn(c_int) -> *const c_char;

pub(super) struct Open {
    stop: Arc<AtomicBool>,
}

impl Drop for Open {
    fn drop(&mut self) {
        // the thread sees it within one part and closes the stream itself
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The open stream, with the library it comes from so that stays loaded.
struct Stream {
    raw: *mut c_void,
    read: Read,
    free: Free,
    strerror: Option<StrError>,
    _lib: Library,
    _base: Option<Library>,
}

// SAFETY: the simple api has no tie to the thread that opened the stream, only two calls
// at the same time are not allowed. It moves to one thread and stays there.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: raw came from pa_simple_new, is not null and is freed only here.
        unsafe { (self.free)(self.raw) }
    }
}

fn text_of(strerror: Option<StrError>, code: c_int) -> String {
    let Some(f) = strerror else {
        return format!("error {code}");
    };
    // SAFETY: pa_strerror gives a fixed string of the library or null.
    let s = unsafe { f(code) };
    if s.is_null() {
        return format!("error {code}");
    }
    // SAFETY: not null, ends with a zero and lives as long as the library.
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

impl Stream {
    fn open() -> Result<Self> {
        // SAFETY: the well known system library, its start code has no demands.
        let lib = unsafe { Library::new("libpulse-simple.so.0") }
            .or_else(|_| unsafe { Library::new("libpulse-simple.so") })
            .context("libpulse is not installed, it is needed to use the microphone")?;
        // SAFETY: same, only for the text of an error.
        let base = unsafe { Library::new("libpulse.so.0") }.ok();
        // SAFETY: the types are the ones of pulse/simple.h and pulse/error.h.
        let (new, read, free) = unsafe {
            let new: Symbol<New> = lib.get(b"pa_simple_new\0")?;
            let read: Symbol<Read> = lib.get(b"pa_simple_read\0")?;
            let free: Symbol<Free> = lib.get(b"pa_simple_free\0")?;
            (*new, *read, *free)
        };
        // SAFETY: as above.
        let strerror = base
            .as_ref()
            .and_then(|b| unsafe { b.get::<StrError>(b"pa_strerror\0") }.ok().map(|s| *s));
        let spec = SampleSpec { format: SAMPLE_FLOAT32, rate: RATE as u32, channels: 1 };
        let attr = BufferAttr {
            maxlength: u32::MAX,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: (PART * size_of::<f32>()) as u32,
        };
        let mut err = 0;
        // SAFETY: the strings end with a zero, null means the default, the structs live
        // during the call and pulse copies them.
        let raw = unsafe {
            new(
                std::ptr::null(),
                c"Kopermail".as_ptr(),
                STREAM_RECORD,
                std::ptr::null(),
                c"Dictate".as_ptr(),
                &spec,
                std::ptr::null(),
                &attr,
                &mut err,
            )
        };
        if raw.is_null() {
            bail!("no microphone: {}", text_of(strerror, err));
        }
        Ok(Self { raw, read, free, strerror, _lib: lib, _base: base })
    }

    fn part(&mut self) -> Result<Vec<f32>> {
        let mut part = vec![0f32; PART];
        let mut err = 0;
        // SAFETY: the buffer is exactly as big as the size that goes along, any bits are
        // a valid f32.
        let done = unsafe { (self.read)(self.raw, part.as_mut_ptr().cast(), size_of_val(&part[..]), &mut err) };
        if done < 0 {
            bail!("the microphone stopped: {}", text_of(self.strerror, err));
        }
        Ok(part)
    }
}

pub(super) fn open(out: SyncSender<Result<Vec<f32>>>) -> Result<Open> {
    let mut stream = Stream::open()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new().name("microphone".into()).spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            match stream.part() {
                Ok(p) => drop(out.try_send(Ok(p))),
                Err(e) => {
                    let _ = out.send(Err(e));
                    return;
                }
            }
        }
    })?;
    Ok(Open { stop })
}
