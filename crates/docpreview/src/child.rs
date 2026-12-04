// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The PDF worker process: the app starts its own binary again with WORKER_ARG, this
//! runs in there. It reads requests on stdin and answers on stdout, one PDF per
//! process. Limits on memory and cpu time are set first, so a hostile file that
//! makes the renderer loop or eat memory only takes this process down, never the app.

use std::io::{self, BufReader, BufWriter, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::limits::Failure;
use crate::proto::{self, Reply, Request};
use crate::render::Doc;
use crate::worker::DocInfo;

/// the hidden argument that makes the app binary a worker
pub const WORKER_ARG: &str = "--pdf-worker";
/// address space of the worker at most
#[cfg(unix)]
const MAX_MEMORY: u64 = 1536 * 1024 * 1024;
/// cpu seconds of one worker in all (a document with many pages fits easily)
#[cfg(unix)]
const MAX_CPU_SECS: u64 = 300;

/// Run as the worker until stdin closes. The exit code for the process.
pub fn run_worker() -> i32 {
    limit_self();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = BufReader::new(stdin.lock());
    let mut out = BufWriter::new(stdout.lock());
    let started = out.write_all(proto::MAGIC).and_then(|()| out.flush());
    match started.and_then(|()| serve(&mut input, &mut out)) {
        Ok(()) => 0,
        Err(_) => 2,
    }
}

/// The request loop, also used by the tests without a process.
pub(crate) fn serve(input: &mut impl io::Read, out: &mut impl Write) -> io::Result<()> {
    let mut doc: Option<Doc> = None;
    while let Some(req) = proto::read_request(input)? {
        let reply = match req {
            Request::Open(bytes) => {
                let opened = catch_unwind(AssertUnwindSafe(|| {
                    let d = Doc::open(bytes)?;
                    let info = DocInfo { pages: d.sizes()?, total: d.total() };
                    Ok((d, info))
                }))
                .unwrap_or(Err(Failure::Damaged));
                match opened {
                    Ok((d, info)) => {
                        doc = Some(d);
                        Reply::Opened(Ok(info))
                    }
                    Err(e) => Reply::Opened(Err(e)),
                }
            }
            Request::Render { page, scale } => match &doc {
                Some(d) => Reply::Page(
                    catch_unwind(AssertUnwindSafe(|| d.render(page as usize, scale)))
                        .unwrap_or(Err(Failure::Damaged)),
                ),
                None => Reply::Page(Err(Failure::Gone)),
            },
        };
        proto::write_reply(out, &reply)?;
    }
    Ok(())
}

/// Memory and cpu caps for this process, no core file, and gone with the app (linux).
#[cfg(unix)]
fn limit_self() {
    let set = |what, v: u64| {
        let lim = libc::rlimit { rlim_cur: v as libc::rlim_t, rlim_max: v as libc::rlim_t };
        // SAFETY: setrlimit only reads the struct we pass, a failure is ignored (the
        // parent still kills the worker on its timeout)
        unsafe { libc::setrlimit(what, &lim) };
    };
    set(libc::RLIMIT_AS, MAX_MEMORY);
    set(libc::RLIMIT_CPU, MAX_CPU_SECS);
    set(libc::RLIMIT_CORE, 0);
    #[cfg(target_os = "linux")]
    {
        // SAFETY: prctl with PR_SET_PDEATHSIG takes a signal number, nothing else
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) };
    }
}

/// windows: the parent puts the worker in a job with a memory cap
#[cfg(not(unix))]
fn limit_self() {}
