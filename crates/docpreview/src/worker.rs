// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The app side of the PDF worker: a child process (the app binary again, with
//! WORKER_ARG) owns the parsed PDF. Each call waits with a time limit; a page that
//! takes too long or a worker that dies is killed, the next preview starts a new one.
//! A hang (100% cpu), a huge allocation or a stack overflow stay in the child.

use std::io::{BufReader, BufWriter};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use crate::limits::{self, Failure};
use crate::proto::{self, Reply, Request};

/// one drawn page, RGBA with white behind it (so no alpha left)
#[derive(Debug, Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct DocInfo {
    /// sizes in points of the pages that are shown (at most MAX_PAGES)
    pub pages: Vec<(f32, f32)>,
    /// pages in the file
    pub total: usize,
}

/// The running child and the way to talk to it.
struct Live {
    child: Child,
    input: BufWriter<ChildStdin>,
    replies: mpsc::Receiver<std::io::Result<Reply>>,
    #[cfg(windows)]
    _job: job::Job,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Worker {
    live: Mutex<Option<Live>>,
    pub info: DocInfo,
}

/// The command that starts a worker: this program again with the hidden argument.
pub fn worker_command() -> std::io::Result<Command> {
    let mut c = Command::new(self_exe()?);
    c.arg(crate::child::WORKER_ARG);
    Ok(c)
}

/// Linux: after an update the file of the running program is replaced, current_exe
/// then says "kopermail (deleted)" and that path cant start. /proc/self/exe still
/// points to the program that runs, also when its file is gone
fn self_exe() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let proc_exe = std::path::Path::new("/proc/self/exe");
        if proc_exe.exists() {
            return Ok(proc_exe.to_path_buf());
        }
    }
    std::env::current_exe()
}

fn start(mut cmd: Command) -> Result<Live, Failure> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            tracing::warn!("pdf worker not started: {e}");
            Failure::Gone
        })?;
    #[cfg(windows)]
    let job = job::Job::for_child(&child);
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Gone);
    };
    let (tx, rx) = mpsc::channel();
    // the answers come in on a thread of their own, so every wait has a time limit
    let reader = std::thread::Builder::new()
        .name("pdf-worker-out".into())
        .spawn(move || {
            let mut r = BufReader::new(stdout);
            if let Err(e) = proto::skip_to_magic(&mut r) {
                let _ = tx.send(Err(e));
                return;
            }
            loop {
                match proto::read_reply(&mut r) {
                    Ok(Some(reply)) => {
                        if tx.send(Ok(reply)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                }
            }
        });
    if reader.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Gone);
    }
    Ok(Live {
        child,
        input: BufWriter::new(stdin),
        replies: rx,
        #[cfg(windows)]
        _job: job,
    })
}

/// Send one request and wait for its answer. An error means the worker is of no use
/// any more, the caller drops it (and so kills it).
fn ask(live: &mut Live, req: &Request, wait: Duration) -> Result<Reply, Failure> {
    if proto::write_request(&mut live.input, req).is_err() {
        return Err(Failure::Gone);
    }
    match live.replies.recv_timeout(wait) {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(e)) => {
            tracing::info!("pdf worker: {e}");
            Err(Failure::Gone)
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Failure::TooSlow),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Failure::Gone),
    }
}

impl Worker {
    /// Start a worker with `cmd`, give it the file, wait at most `wait` for it.
    pub fn open(cmd: Command, bytes: Vec<u8>, wait: Duration) -> Result<Self, Failure> {
        // cheap checks here, no process for a file that is refused anyway
        limits::check_pdf(&bytes)?;
        let mut live = start(cmd)?;
        let info = match ask(&mut live, &Request::Open(bytes), wait) {
            Ok(Reply::Opened(r)) => r?,
            Ok(Reply::Page(_)) => return Err(Failure::Damaged),
            // a worker that died on the file: the file is the problem
            Err(Failure::Gone) => return Err(Failure::Damaged),
            Err(e) => return Err(e),
        };
        Ok(Self { live: Mutex::new(Some(live)), info })
    }

    /// Draw one page at `scale` (1.0 = 72 dpi), blocks at most `wait`. After a time
    /// out or a crash the worker is killed and every next call says Gone.
    pub fn render(&self, page: usize, scale: f32, wait: Duration) -> Result<Bitmap, Failure> {
        let page = u32::try_from(page).map_err(|_| Failure::NoPages)?;
        let mut slot = self.live.lock().map_err(|_| Failure::Gone)?;
        let Some(live) = slot.as_mut() else {
            return Err(Failure::Gone);
        };
        match ask(live, &Request::Render { page, scale }, wait) {
            Ok(Reply::Page(r)) => r,
            Ok(Reply::Opened(_)) => {
                *slot = None;
                Err(Failure::Gone)
            }
            Err(e) => {
                // killed by the drop of Live
                *slot = None;
                Err(e)
            }
        }
    }

    /// The process id of the worker while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.live.lock().ok()?.as_ref().map(|l| l.child.id())
    }
}

#[cfg(windows)]
mod job {
    //! The worker in a job object of its own: a memory cap, and killed when the job
    //! handle closes (the worker is dropped, or the app ends).
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    const MAX_MEMORY: usize = 1536 * 1024 * 1024;

    pub(super) struct Job(HANDLE);

    // SAFETY: the handle is only closed once, in drop
    unsafe impl Send for Job {}

    impl Job {
        pub(super) fn for_child(child: &std::process::Child) -> Self {
            // SAFETY: plain win32 calls; the info struct is zeroed, then the limits set
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Self(job);
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags =
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
                info.ProcessMemoryLimit = MAX_MEMORY;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) == 0 {
                    tracing::debug!("pdf worker not in a job: {}", std::io::Error::last_os_error());
                }
                Self(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: our own handle, closed once
                unsafe { CloseHandle(self.0) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample_pdf;

    const WAIT: Duration = Duration::from_secs(60);
    /// set in the env of a test binary started as worker
    const CHILD_ENV: &str = "DOCPREVIEW_TEST_WORKER";

    /// Not a real test: the test binary started again by `cmd()` runs the worker here.
    #[test]
    fn child_entry() {
        if std::env::var_os(CHILD_ENV).is_none() {
            return;
        }
        std::process::exit(crate::child::run_worker());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn worker_starts_from_the_running_program_not_its_file() {
        // the file can be replaced by an update while the app runs
        let c = worker_command().unwrap();
        assert_eq!(c.get_program(), std::ffi::OsStr::new("/proc/self/exe"));
    }

    /// this test binary as the worker (the runner prints a line first, it is skipped)
    fn cmd() -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "worker::tests::child_entry", "--test-threads=1", "--nocapture"])
            .env(CHILD_ENV, "1");
        c
    }

    #[test]
    fn a_made_pdf_opens_and_draws_in_the_worker() {
        let w = Worker::open(cmd(), sample_pdf("Test report", 3), WAIT).unwrap();
        assert!(w.pid().is_some());
        assert_eq!(w.info.total, 3);
        assert_eq!(w.info.pages.len(), 3);
        assert_eq!(w.info.pages[0], (595., 842.));
        let b = w.render(0, 1.0, WAIT).unwrap();
        assert_eq!((b.width, b.height), (595, 842));
        assert_eq!(b.rgba.len(), 595 * 842 * 4);
        // the page is white, the coloured bar at the top is not
        let px = |x: u32, y: u32| {
            let i = ((y * b.width + x) * 4) as usize;
            [b.rgba[i], b.rgba[i + 1], b.rgba[i + 2]]
        };
        assert_eq!(px(5, 830), [255, 255, 255]);
        let bar = px(300, 30);
        assert!(bar != [255, 255, 255], "{bar:?}");
        // some text was drawn: dark pixels in the body
        let dark = b.rgba.chunks(4).filter(|p| p[0] < 100 && p[1] < 100 && p[2] < 100).count();
        assert!(dark > 50, "{dark}");
    }

    #[test]
    fn pages_out_of_range_and_huge_zoom() {
        let w = Worker::open(cmd(), sample_pdf("x", 1), WAIT).unwrap();
        assert_eq!(w.render(5, 1.0, WAIT).unwrap_err(), Failure::NoPages);
        let b = w.render(0, 1000.0, WAIT).unwrap();
        assert!((b.width * b.height) as f32 <= limits::MAX_PIXELS * 1.01);
    }

    #[test]
    fn junk_is_refused_without_a_hang() {
        assert_eq!(Worker::open(cmd(), b"not a pdf".to_vec(), WAIT).err(), Some(Failure::NotPdf));
        let mut junk = b"%PDF-1.4\n".to_vec();
        junk.extend((0..20_000u32).map(|i| (i * 7919 % 251) as u8));
        let r = Worker::open(cmd(), junk, WAIT);
        assert!(matches!(r.err(), Some(Failure::Damaged | Failure::NoPages)));
        // a cut file: what is there may still open, it must not panic
        let mut cut = sample_pdf("cut", 2);
        cut.truncate(cut.len() / 2);
        if let Ok(w) = Worker::open(cmd(), cut, WAIT) {
            let _ = w.render(0, 1.0, WAIT);
        }
    }

    #[test]
    fn a_short_wait_kills_the_worker() {
        let w = Worker::open(cmd(), sample_pdf("slow", 1), WAIT).unwrap();
        let pid = w.pid().unwrap();
        // nothing draws in zero time
        assert_eq!(w.render(0, 4.0, Duration::ZERO).unwrap_err(), Failure::TooSlow);
        assert_eq!(w.pid(), None);
        assert_eq!(w.render(0, 1.0, WAIT).unwrap_err(), Failure::Gone);
        #[cfg(target_os = "linux")]
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists(), "{pid} still runs");
        let _ = pid;
    }

    #[test]
    fn a_missing_program_is_gone() {
        let c = Command::new("/nonexistent/pdf-worker-for-a-test");
        assert_eq!(Worker::open(c, sample_pdf("x", 1), WAIT).err(), Some(Failure::Gone));
    }

    #[test]
    fn the_loop_answers_without_a_process() {
        let mut input = Vec::new();
        proto::write_request(&mut input, &Request::Render { page: 0, scale: 1. }).unwrap();
        proto::write_request(&mut input, &Request::Open(sample_pdf("x", 2))).unwrap();
        proto::write_request(&mut input, &Request::Render { page: 1, scale: 0.5 }).unwrap();
        let mut out = Vec::new();
        crate::child::serve(&mut input.as_slice(), &mut out).unwrap();
        let mut r = out.as_slice();
        assert!(matches!(proto::read_reply(&mut r).unwrap(), Some(Reply::Page(Err(Failure::Gone)))));
        let Some(Reply::Opened(Ok(info))) = proto::read_reply(&mut r).unwrap() else {
            panic!("opened")
        };
        assert_eq!(info.total, 2);
        let Some(Reply::Page(Ok(b))) = proto::read_reply(&mut r).unwrap() else {
            panic!("page")
        };
        assert!(b.width > 200 && b.width < 400);
    }
}
