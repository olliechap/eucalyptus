//! Batched file reads: the read queue under io-streaming (`submit_reads` and
//! `poll_completions` in the module spec's `PlatformFs`).
//!
//! A [`ReadQueue`] takes [`ReadOp`]s, each a file, an offset, a length and a buffer the queue
//! owns until the read completes, and hands back one [`ReadCompletion`] per op. The contract is
//! the same on every backend, so the parity test can compare them byte for byte:
//!
//! - A read fills its buffer from `offset`. A short read on the device is continued, so
//!   `Ok(n)` with `n < len` means the file ended; the buffer is cut to `n` bytes.
//! - A failed read is `ReadError::Os` with the OS error number, whichever backend ran it.
//! - At most `depth` reads are on the device; the rest wait in submission order. [`ReadQueue::cancel`]
//!   completes waiting reads with [`ReadError::Cancelled`]; a read on the device finishes.
//! - Dropping the queue waits for the reads on the device, so the kernel never writes into a
//!   buffer that was freed.
//!
//! Backends: [`ReadBackendKind::Portable`] runs positional reads (`pread`, `seek_read`) on the
//! caller's thread when it polls; [`ReadBackendKind::IoUring`] (Linux on x86_64 and aarch64)
//! submits them to an io_uring. No backend starts a thread, and none needs an async runtime.
//! IOCP on Windows is IO-18.

use std::collections::VecDeque;
use std::fs::File;
use std::sync::{Arc, OnceLock};

use crate::PlatformError;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use crate::reads_uring::Ring;

/// Which backend a game asks for (`io.backend`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReadBackendChoice {
    /// The native backend where the OS allows it, else the portable one.
    #[default]
    Auto,
    /// Positional reads on the polling thread, everywhere.
    Portable,
    /// The native backend, or an error where there is none or the OS refuses it.
    Native,
}

impl ReadBackendChoice {
    /// The `io.backend` values, in order.
    pub const VALUES: [&'static str; 3] = ["auto", "portable", "native"];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "portable" => Some(Self::Portable),
            "native" => Some(Self::Native),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Portable => "portable",
            Self::Native => "native",
        }
    }
}

/// The backend a queue runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadBackendKind {
    Portable,
    IoUring,
}

impl ReadBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Portable => "portable",
            Self::IoUring => "io_uring",
        }
    }
}

/// One read: `len` bytes of `file` from `offset` into `buf`. The queue owns `buf` until the
/// read completes and gives it back in the [`ReadCompletion`]; its old contents are not kept.
#[derive(Debug)]
pub struct ReadOp {
    pub file: Arc<File>,
    pub offset: u64,
    pub len: u32,
    pub buf: Vec<u8>,
    /// The caller's tag, returned with the completion.
    pub user: u64,
}

/// Why a read failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// Cancelled before it reached the device.
    Cancelled,
    /// The OS error number (`errno` on Unix, a Win32 error code on Windows).
    Os(i32),
    /// An error with no OS number.
    Other(std::io::ErrorKind),
}

impl ReadError {
    pub fn from_io(err: &std::io::Error) -> Self {
        match err.raw_os_error() {
            Some(code) => Self::Os(code),
            None => Self::Other(err.kind()),
        }
    }

    pub fn to_io(self) -> std::io::Error {
        match self {
            Self::Cancelled => {
                std::io::Error::new(std::io::ErrorKind::Interrupted, "read cancelled")
            }
            Self::Os(code) => std::io::Error::from_raw_os_error(code),
            Self::Other(kind) => std::io::Error::from(kind),
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.to_io(), f)
    }
}

/// A finished read. `buf` holds the bytes read (all of them on `Ok(n)`, so `buf.len() == n`);
/// on an error its contents are unspecified.
#[derive(Debug)]
pub struct ReadCompletion {
    pub user: u64,
    pub buf: Vec<u8>,
    pub result: Result<u32, ReadError>,
}

/// Why the native backend cannot run here, or `Ok`. Probed once per process: io_uring is set
/// up and a no-op is submitted and reaped, so a seccomp filter that allows `io_uring_setup` but
/// not `io_uring_enter` is found too.
pub fn native_available() -> Result<(), String> {
    static PROBE: OnceLock<Result<(), String>> = OnceLock::new();
    PROBE
        .get_or_init(|| {
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            {
                Ring::new(1)
                    .map(drop)
                    .map_err(|err| format!("io_uring: {err}"))
            }
            #[cfg(not(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )))]
            {
                Err(String::from(
                    "no native read backend on this platform yet (IOCP is IO-18)",
                ))
            }
        })
        .clone()
}

enum Backend {
    /// Reads handed to the device: run in order when the queue is polled.
    Portable(VecDeque<ReadOp>),
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    Uring(Ring),
}

/// A batched read queue with one owner. See the module docs for the contract.
pub struct ReadQueue {
    backend: Backend,
    depth: usize,
    /// Submitted, not yet on the device.
    waiting: VecDeque<ReadOp>,
    /// Completions made without the device (cancellations), handed out on the next poll.
    ready: Vec<ReadCompletion>,
}

impl std::fmt::Debug for ReadQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadQueue")
            .field("kind", &self.kind())
            .field("depth", &self.depth)
            .field("pending", &self.pending())
            .finish()
    }
}

impl ReadQueue {
    /// A queue keeping up to `depth` reads on the device (at least 1). `Auto` falls back to
    /// the portable backend where [`native_available`] says no; `Native` is then an error.
    pub fn new(choice: ReadBackendChoice, depth: u32) -> Result<Self, PlatformError> {
        let depth = depth.clamp(1, 4096);
        let native = match choice {
            ReadBackendChoice::Portable => false,
            ReadBackendChoice::Auto => native_available().is_ok(),
            ReadBackendChoice::Native => match native_available() {
                Ok(()) => true,
                Err(why) => {
                    return Err(PlatformError::Io {
                        path: String::from("io.backend = native"),
                        message: why,
                    })
                }
            },
        };
        let backend = if native {
            Self::native_backend(depth)?
        } else {
            Backend::Portable(VecDeque::new())
        };
        let depth = match &backend {
            Backend::Portable(_) => depth as usize,
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            Backend::Uring(ring) => ring.capacity(),
        };
        Ok(Self {
            backend,
            depth,
            waiting: VecDeque::new(),
            ready: Vec::new(),
        })
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn native_backend(depth: u32) -> Result<Backend, PlatformError> {
        Ring::new(depth)
            .map(Backend::Uring)
            .map_err(|err| PlatformError::Io {
                path: String::from("io_uring"),
                message: err.to_string(),
            })
    }

    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    fn native_backend(_depth: u32) -> Result<Backend, PlatformError> {
        Err(PlatformError::Unsupported("native read backend"))
    }

    pub fn kind(&self) -> ReadBackendKind {
        match &self.backend {
            Backend::Portable(_) => ReadBackendKind::Portable,
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            Backend::Uring(_) => ReadBackendKind::IoUring,
        }
    }

    /// Reads kept on the device at once.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Reads submitted and not yet handed back.
    pub fn pending(&self) -> usize {
        self.waiting.len() + self.ready.len() + self.on_device()
    }

    fn on_device(&self) -> usize {
        match &self.backend {
            Backend::Portable(ops) => ops.len(),
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            Backend::Uring(ring) => ring.in_flight(),
        }
    }

    /// Queues reads, handing as many to the device as its depth allows. Never blocks on the
    /// device.
    pub fn submit_reads(
        &mut self,
        ops: impl IntoIterator<Item = ReadOp>,
    ) -> Result<(), PlatformError> {
        self.waiting.extend(ops);
        self.fill()
    }

    /// Completes every waiting read tagged `user` with [`ReadError::Cancelled`]. Reads already
    /// on the device finish normally. True if any read was cancelled.
    pub fn cancel(&mut self, user: u64) -> bool {
        let before = self.ready.len();
        let mut kept = VecDeque::with_capacity(self.waiting.len());
        for op in self.waiting.drain(..) {
            if op.user == user {
                self.ready.push(ReadCompletion {
                    user,
                    buf: op.buf,
                    result: Err(ReadError::Cancelled),
                });
            } else {
                kept.push_back(op);
            }
        }
        self.waiting = kept;
        self.ready.len() > before
    }

    /// Appends finished reads to `out` without waiting for the device, and returns how many.
    /// The portable backend runs the reads handed to it here, on this thread.
    pub fn poll_completions(
        &mut self,
        out: &mut Vec<ReadCompletion>,
    ) -> Result<usize, PlatformError> {
        self.reap(out, false)
    }

    /// Appends finished reads to `out` until at least `min` were appended or nothing is
    /// pending, and returns how many.
    pub fn wait_completions(
        &mut self,
        out: &mut Vec<ReadCompletion>,
        min: usize,
    ) -> Result<usize, PlatformError> {
        let mut got = self.reap(out, false)?;
        while got < min && self.pending() > 0 {
            got += self.reap(out, true)?;
        }
        Ok(got)
    }

    fn reap(&mut self, out: &mut Vec<ReadCompletion>, wait: bool) -> Result<usize, PlatformError> {
        let before = out.len();
        out.append(&mut self.ready);
        match &mut self.backend {
            Backend::Portable(ops) => {
                for op in ops.drain(..) {
                    out.push(read_portable(op));
                }
            }
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            Backend::Uring(ring) => {
                // Waiting is only useful with something on the device.
                let wait = wait && ring.in_flight() > 0;
                ring.reap(out, wait).map_err(uring_error)?;
            }
        }
        let _ = wait;
        self.fill()?;
        Ok(out.len() - before)
    }

    /// Moves waiting reads onto the device while it has room.
    fn fill(&mut self) -> Result<(), PlatformError> {
        match &mut self.backend {
            Backend::Portable(ops) => {
                while ops.len() < self.depth {
                    match self.waiting.pop_front() {
                        Some(op) => ops.push_back(op),
                        None => break,
                    }
                }
                Ok(())
            }
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            Backend::Uring(ring) => {
                while ring.has_room() {
                    match self.waiting.pop_front() {
                        Some(op) => ring.push(op),
                        None => break,
                    }
                }
                ring.submit().map_err(uring_error)
            }
        }
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn uring_error(err: std::io::Error) -> PlatformError {
    PlatformError::Io {
        path: String::from("io_uring"),
        message: err.to_string(),
    }
}

/// Sizes `buf` to `len` bytes. A reused buffer already that long is cut, not cleared, so no
/// bytes are written before the read.
pub(crate) fn size_buffer(buf: &mut Vec<u8>, len: usize) {
    if buf.len() >= len {
        buf.truncate(len);
    } else {
        buf.resize(len, 0);
    }
}

/// Runs one read with positional reads, continuing short ones until the end of the file.
fn read_portable(mut op: ReadOp) -> ReadCompletion {
    let len = op.len as usize;
    size_buffer(&mut op.buf, len);
    let mut done = 0usize;
    let result = loop {
        if done == len {
            break Ok(done as u32);
        }
        match read_at(&op.file, &mut op.buf[done..], op.offset + done as u64) {
            Ok(0) => break Ok(done as u32),
            Ok(n) => done += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => break Err(ReadError::from_io(&err)),
        }
    };
    if let Ok(n) = result {
        op.buf.truncate(n as usize);
    }
    ReadCompletion {
        user: op.user,
        buf: op.buf,
        result,
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    // Moves the file's own position too, which nothing here relies on. A read at or past the
    // end returns 0 bytes, not an error, as `pread` does.
    match std::os::windows::fs::FileExt::seek_read(file, buf, offset) {
        // ERROR_HANDLE_EOF: an overlapped handle reports the end as an error.
        Err(err) if err.raw_os_error() == Some(38) => Ok(0),
        other => other,
    }
}

#[cfg(not(any(unix, windows)))]
fn read_at(_file: &File, _buf: &mut [u8], _offset: u64) -> std::io::Result<usize> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_parse_and_print() {
        for value in ReadBackendChoice::VALUES {
            assert_eq!(ReadBackendChoice::parse(value).unwrap().as_str(), value);
        }
        assert_eq!(ReadBackendChoice::parse("fast"), None);
        assert_eq!(ReadBackendChoice::default(), ReadBackendChoice::Auto);
    }

    #[test]
    fn reused_buffers_are_cut_not_cleared() {
        let mut buf = vec![7u8; 10];
        size_buffer(&mut buf, 4);
        assert_eq!(buf, [7; 4]);
        size_buffer(&mut buf, 6);
        assert_eq!(buf, [7, 7, 7, 7, 0, 0]);
    }
}
