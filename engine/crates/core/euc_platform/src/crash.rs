//! The in-process crash handler (PLAT-02): a panic, segfault, bus error, illegal instruction,
//! floating-point trap or abort writes a report in diagnostics' `CrashReport` JSON format into
//! the folder given at install, as `report.json` (or `report-2.json` and on).
//!
//! Platform sits below diagnostics, so it writes the format itself. A report from a signal has
//! the signal number, the faulting thread's name, the stack as return addresses (`0x...`) and an
//! empty log tail. The panic hook runs on an ordinary stack and may allocate; the signal path may
//! not. Everything the signal path touches is made at install: the report's fixed head, the file
//! names, a scratch buffer and the alternate signal stack. In the handler it only copies bytes,
//! writes digits by hand, and calls async-signal-safe functions (`open`, `write`, `close`,
//! `clock_gettime`, `prctl`, `sigaction`, `raise`), plus glibc's `backtrace`, warmed up at install
//! so it has loaded what it needs. Then it puts the default action back and raises the signal
//! again, so the process still dies of it (and dumps core where that is on).
//!
//! The alternate stack is set for the thread that installs the hook; a stack overflow on another
//! thread is caught only if that thread has its own. Windows (a vectored exception handler) and
//! the out-of-process handler are still to do.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::PlatformError;

/// Return addresses kept per report.
#[cfg(unix)]
const MAX_FRAMES: usize = 64;
/// The most a signal report holds; the rest of a long thread name or stack is cut.
#[cfg(unix)]
const SCRATCH_BYTES: usize = 8 * 1024;
/// Report file names tried in turn, as diagnostics names them.
const REPORT_NAMES: usize = 8;

/// The installed crash handler. Installed once per process; dropping it leaves it installed.
pub struct CrashHook {
    dir: PathBuf,
}

impl CrashHook {
    /// Installs the panic hook and, on Unix, the signal handlers. Reports go into `dir`, made
    /// if missing, and carry `build_id` (16 hex digits from packaging, or `dev`). A second call
    /// returns an error and changes nothing.
    pub fn install(dir: PathBuf, build_id: &'static str) -> Result<Self, PlatformError> {
        std::fs::create_dir_all(&dir).map_err(|err| PlatformError::io(&dir, err))?;
        let session = session_id();
        let state = State::new(&dir, build_id, &session);
        if STATE.set(state).is_err() {
            return Err(PlatformError::Unsupported(
                "the crash handler is already installed",
            ));
        }
        install_panic_hook();
        #[cfg(unix)]
        unix::install();
        Ok(Self { dir })
    }

    /// Where reports go.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

static STATE: OnceLock<State> = OnceLock::new();

/// Everything a report needs that is known at install.
struct State {
    /// `{"build_id":"…","session":"…","kind":`
    head: Vec<u8>,
    /// `<dir>/report.json`, `<dir>/report-2.json`, …
    files: Vec<PathBuf>,
    /// The same paths as bytes ending in a NUL, for `open` in the signal handler.
    #[cfg_attr(not(unix), allow(dead_code))]
    paths: Vec<Vec<u8>>,
    #[cfg(unix)]
    scratch: unix::Scratch,
}

impl State {
    fn new(dir: &Path, build_id: &str, session: &str) -> Self {
        let mut head = Vec::new();
        head.extend_from_slice(b"{\"build_id\":");
        json_str(&mut head, build_id.as_bytes());
        head.extend_from_slice(b",\"session\":");
        json_str(&mut head, session.as_bytes());
        head.extend_from_slice(b",\"kind\":");
        let files: Vec<PathBuf> = (1..=REPORT_NAMES)
            .map(|n| {
                dir.join(if n == 1 {
                    "report.json".to_string()
                } else {
                    format!("report-{n}.json")
                })
            })
            .collect();
        let paths = files
            .iter()
            .map(|file| {
                let mut path = file.clone().into_os_string().into_encoded_bytes();
                path.push(0);
                path
            })
            .collect();
        Self {
            head,
            files,
            paths,
            #[cfg(unix)]
            scratch: unix::Scratch::new(),
        }
    }
}

/// A number unlikely to repeat across runs: the start time mixed with the process id.
fn session_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut x = nanos ^ (u64::from(std::process::id()) << 32);
    // splitmix64's finaliser.
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    (x ^ (x >> 31)).to_string()
}

// ---------- writing without allocating ----------

/// Bytes appended to a fixed buffer; what does not fit is dropped.
struct Fixed<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Fixed<'_> {
    fn push(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
        self.len += n;
    }

    fn decimal(&mut self, value: i64) {
        if value < 0 {
            self.push(b"-");
        }
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        let mut v = value.unsigned_abs();
        loop {
            at -= 1;
            digits[at] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        self.push(&digits[at..]);
    }

    fn hex(&mut self, value: usize) {
        let mut digits = [0u8; 18];
        digits[0] = b'0';
        digits[1] = b'x';
        let width = (usize::BITS as usize / 4).max(1);
        let mut at = 2;
        let mut started = false;
        for shift in (0..width).rev() {
            let nibble = (value >> (shift * 4)) & 0xf;
            if nibble != 0 || started || shift == 0 {
                started = true;
                digits[at] = b"0123456789abcdef"[nibble];
                at += 1;
            }
        }
        self.push(&digits[..at]);
    }

    /// `text` as a JSON string, with quotes, backslashes and control bytes escaped.
    fn json_str(&mut self, text: &[u8]) {
        self.push(b"\"");
        for &byte in text {
            match byte {
                b'"' => self.push(b"\\\""),
                b'\\' => self.push(b"\\\\"),
                0..=0x1f => {
                    let hex = b"0123456789abcdef";
                    self.push(&[
                        b'\\',
                        b'u',
                        b'0',
                        b'0',
                        hex[usize::from(byte >> 4)],
                        hex[usize::from(byte & 0xf)],
                    ]);
                }
                _ => self.push(&[byte]),
            }
        }
        self.push(b"\"");
    }
}

/// [`Fixed::json_str`] into a growing buffer, for install and the panic hook.
fn json_str(out: &mut Vec<u8>, text: &[u8]) {
    let mut buf = vec![0u8; text.len() * 6 + 2];
    let mut fixed = Fixed {
        buf: &mut buf,
        len: 0,
    };
    fixed.json_str(text);
    let len = fixed.len;
    out.extend_from_slice(&buf[..len]);
}

/// The report after the head: kind, message, thread, frames, an empty tail and the time.
fn write_body(
    out: &mut Fixed<'_>,
    kind: &[u8],
    message: &[u8],
    thread: &[u8],
    frames: &[usize],
    time_unix_ms: i64,
) {
    out.push(kind);
    out.push(b",\"message\":");
    out.json_str(message);
    out.push(b",\"thread\":");
    out.json_str(thread);
    out.push(b",\"frames\":[");
    for (i, frame) in frames.iter().enumerate() {
        if i > 0 {
            out.push(b",");
        }
        out.push(b"\"");
        out.hex(*frame);
        out.push(b"\"");
    }
    out.push(b"],\"tail\":[],\"time_unix_ms\":");
    out.decimal(time_unix_ms);
    out.push(b"}\n");
}

// ---------- panics ----------

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(state) = STATE.get() {
            write_panic_report(state, info);
        }
        previous(info);
    }));
}

fn write_panic_report(state: &State, info: &std::panic::PanicHookInfo<'_>) {
    let payload = info.payload();
    let text = payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a non-text panic".into());
    let message = match info.location() {
        Some(at) => format!("{text} at {}:{}:{}", at.file(), at.line(), at.column()),
        None => text,
    };
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_string();
    let frames = stack();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let mut buf = vec![0u8; state.head.len() + message.len() * 6 + thread.len() * 6 + 4096];
    let mut out = Fixed {
        buf: &mut buf,
        len: 0,
    };
    out.push(&state.head);
    write_body(
        &mut out,
        b"\"Panic\"",
        message.as_bytes(),
        thread.as_bytes(),
        &frames,
        time,
    );
    let len = out.len;
    write_new(state, &buf[..len]);
}

/// Writes a hang report (`"kind":"Hang"`) into the installed hook's folder, with one frame
/// line per thread naming its last zone. Returns the path, or `None` when no hook is installed
/// or the write failed. Runs on the watchdog's thread, so it may allocate.
pub(crate) fn write_hang_report(message: &str, frames: &[String]) -> Option<PathBuf> {
    let state = STATE.get()?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let mut json = state.head.clone();
    json.extend_from_slice(b"\"Hang\",\"message\":");
    json_str(&mut json, message.as_bytes());
    json.extend_from_slice(b",\"thread\":\"euc-watchdog\",\"frames\":[");
    for (i, frame) in frames.iter().enumerate() {
        if i > 0 {
            json.push(b',');
        }
        json_str(&mut json, frame.as_bytes());
    }
    json.extend_from_slice(b"],\"tail\":[],\"time_unix_ms\":");
    json.extend_from_slice(time.to_string().as_bytes());
    json.extend_from_slice(b"}\n");
    write_new(state, &json)
}

/// Writes `bytes` to the first report name not taken yet.
fn write_new(state: &State, bytes: &[u8]) -> Option<PathBuf> {
    for path in &state.files {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(bytes).ok()?;
                return Some(path.clone());
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Return addresses of the current stack, innermost first.
fn stack() -> Vec<usize> {
    #[cfg(unix)]
    {
        let mut frames = [0usize; MAX_FRAMES];
        let n = unix::backtrace(&mut frames);
        frames[..n].to_vec()
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

// ---------- signals ----------

#[cfg(unix)]
mod unix {
    use std::cell::UnsafeCell;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{write_body, Fixed, MAX_FRAMES, SCRATCH_BYTES, STATE};

    /// The signals a crash raises.
    const SIGNALS: [libc::c_int; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];

    /// The signal stack's size: enough for the handler, well past `MINSIGSTKSZ`.
    const ALT_STACK_BYTES: usize = 64 * 1024;

    /// Set by the first thread into the handler; any other crashing thread waits for the
    /// process to end instead of writing over the same buffer.
    static CRASHING: AtomicBool = AtomicBool::new(false);

    /// The handler's buffers, made at install.
    pub(super) struct Scratch {
        report: UnsafeCell<Box<[u8]>>,
        frames: UnsafeCell<[usize; MAX_FRAMES]>,
        alt_stack: UnsafeCell<Box<[u8]>>,
    }

    // SAFETY: only the one thread that wins `CRASHING` touches `report` and `frames`, and
    // `alt_stack` is handed to the kernel once at install and never read by Rust.
    unsafe impl Sync for Scratch {}

    impl Scratch {
        pub(super) fn new() -> Self {
            Self {
                report: UnsafeCell::new(vec![0u8; SCRATCH_BYTES].into_boxed_slice()),
                frames: UnsafeCell::new([0; MAX_FRAMES]),
                alt_stack: UnsafeCell::new(vec![0u8; ALT_STACK_BYTES].into_boxed_slice()),
            }
        }
    }

    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos"))]
    unsafe extern "C" {
        #[link_name = "backtrace"]
        fn c_backtrace(buffer: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
    }

    /// Fills `frames` with return addresses, innermost first, and returns how many.
    pub(super) fn backtrace(frames: &mut [usize; MAX_FRAMES]) -> usize {
        #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos"))]
        {
            // SAFETY: `usize` and `*mut c_void` have the same size and alignment on every
            // supported target, and `backtrace` writes at most `MAX_FRAMES` pointers.
            let n = unsafe {
                c_backtrace(
                    frames.as_mut_ptr().cast::<*mut libc::c_void>(),
                    MAX_FRAMES as libc::c_int,
                )
            };
            n.clamp(0, MAX_FRAMES as libc::c_int) as usize
        }
        #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
        {
            let _ = frames;
            0
        }
    }

    pub(super) fn install() {
        let state = STATE.get().expect("state is set before the handlers");
        // Load the unwinder now: glibc's first `backtrace` call can allocate.
        let mut warm = [0usize; MAX_FRAMES];
        backtrace(&mut warm);
        // SAFETY: the stack buffer lives in `STATE`, which is never dropped, and nothing in
        // Rust reads or writes it after this. `sigaltstack` only records it for this thread.
        unsafe {
            let stack = &mut *state.scratch.alt_stack.get();
            let alt = libc::stack_t {
                ss_sp: stack.as_mut_ptr().cast(),
                ss_flags: 0,
                ss_size: stack.len(),
            };
            libc::sigaltstack(&alt, std::ptr::null_mut());
        }
        for signal in SIGNALS {
            // SAFETY: `sigaction` is given a zeroed struct with a valid handler of the
            // `SA_SIGINFO` shape and an empty mask; the old action is not needed.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handle
                    as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void)
                    as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }

    fn signal_name(signal: libc::c_int) -> &'static [u8] {
        match signal {
            libc::SIGSEGV => b"SIGSEGV: invalid memory access",
            libc::SIGBUS => b"SIGBUS: bus error",
            libc::SIGILL => b"SIGILL: illegal instruction",
            libc::SIGFPE => b"SIGFPE: arithmetic trap",
            libc::SIGABRT => b"SIGABRT: abort",
            _ => b"signal",
        }
    }

    /// Writes the faulting thread's name into `out` and returns its length.
    fn thread_name(out: &mut [u8; 32]) -> usize {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: PR_GET_NAME writes at most 16 bytes, NUL included, into the buffer.
            let ok = unsafe { libc::prctl(libc::PR_GET_NAME, out.as_mut_ptr(), 0, 0, 0) } == 0;
            if ok {
                return out.iter().position(|b| *b == 0).unwrap_or(16);
            }
        }
        let unknown = b"unknown";
        out[..unknown.len()].copy_from_slice(unknown);
        unknown.len()
    }

    fn now_unix_ms() -> i64 {
        // SAFETY: `clock_gettime` fills the zeroed struct it is given.
        unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_REALTIME, &mut ts);
            ts.tv_sec as i64 * 1000 + ts.tv_nsec as i64 / 1_000_000
        }
    }

    extern "C" fn handle(signal: libc::c_int, _: *mut libc::siginfo_t, _: *mut libc::c_void) {
        if !CRASHING.swap(true, Ordering::AcqRel) {
            if let Some(state) = STATE.get() {
                write_report(state, signal);
            }
        }
        // SAFETY: putting the default action back and raising again are async-signal-safe; the
        // process then ends of the signal as it would have without the handler.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    fn write_report(state: &super::State, signal: libc::c_int) {
        // SAFETY: this thread won `CRASHING`, so it is the only one using the scratch buffers;
        // they were made at install and live as long as the process.
        let (report, frames) = unsafe {
            (
                &mut **state.scratch.report.get(),
                &mut *state.scratch.frames.get(),
            )
        };
        let depth = backtrace(frames);
        let mut name = [0u8; 32];
        let name_len = thread_name(&mut name);
        let mut out = Fixed {
            buf: report,
            len: 0,
        };
        out.push(&state.head);
        let mut kind = [0u8; 32];
        let mut kind_out = Fixed {
            buf: &mut kind,
            len: 0,
        };
        kind_out.push(b"{\"Signal\":");
        kind_out.decimal(i64::from(signal));
        kind_out.push(b"}");
        let kind_len = kind_out.len;
        write_body(
            &mut out,
            &kind[..kind_len],
            signal_name(signal),
            &name[..name_len],
            &frames[..depth],
            now_unix_ms(),
        );
        let len = out.len;
        for path in &state.paths {
            // SAFETY: `path` ends in a NUL (made at install); the flags and mode are plain
            // integers, and `open` is async-signal-safe.
            let fd = unsafe {
                libc::open(
                    path.as_ptr().cast(),
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC,
                    0o644 as libc::c_uint,
                )
            };
            if fd < 0 {
                continue;
            }
            let mut written = 0;
            while written < len {
                // SAFETY: the range is inside `report`, and `write` is async-signal-safe.
                let n =
                    unsafe { libc::write(fd, report[written..len].as_ptr().cast(), len - written) };
                if n <= 0 {
                    break;
                }
                written += n as usize;
            }
            // SAFETY: `fd` was opened above and is closed once.
            unsafe { libc::close(fd) };
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_writer_formats_without_allocating() {
        let mut buf = [0u8; 64];
        let mut out = Fixed {
            buf: &mut buf,
            len: 0,
        };
        out.decimal(-42);
        out.push(b" ");
        out.hex(0x2010);
        out.push(b" ");
        out.json_str(b"a\"b\\c\n");
        let len = out.len;
        assert_eq!(&buf[..len], b"-42 0x2010 \"a\\\"b\\\\c\\u000a\"");

        let mut small = [0u8; 4];
        let mut out = Fixed {
            buf: &mut small,
            len: 0,
        };
        out.push(b"too long");
        assert_eq!(out.len, 4, "what does not fit is dropped");
    }
}
