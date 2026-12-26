//! Package file reads through platform's read queue (`io.backend`, IO-07).
//!
//! [`FileReads`] keeps idle [`ReadQueue`]s. A reading thread takes one, submits every range of
//! its read at once, waits for them and puts the queue back, so the IO threads never share a
//! ring and hold no lock while the device works. On io_uring the ranges of one read are on the
//! device together; on the portable backend they are positional reads (`pread`) on the
//! reading thread, which no longer serialise on a shared file position.

use std::fs::File;
use std::io;
use std::sync::{Arc, Mutex, OnceLock};

use euc_platform::{
    native_available, ReadBackendChoice, ReadBackendKind, ReadError, ReadOp, ReadQueue,
};

use crate::IoError;

/// Reads each queue keeps on the device at once. A read of more ranges waits in the queue.
const QUEUE_DEPTH: u32 = 64;

/// A pool of read queues on one backend.
pub struct FileReads {
    kind: ReadBackendKind,
    idle: Mutex<Vec<ReadQueue>>,
}

impl std::fmt::Debug for FileReads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileReads")
            .field("kind", &self.kind)
            .finish()
    }
}

impl FileReads {
    /// A pool on `choice`'s backend. `Native` where the OS refuses it is an error.
    pub fn new(choice: ReadBackendChoice) -> Result<Self, IoError> {
        let first = ReadQueue::new(choice, QUEUE_DEPTH).map_err(|err| IoError::Read {
            path: format!("io.backend = {}", choice.as_str()),
            message: err.to_string(),
        })?;
        Ok(Self {
            kind: first.kind(),
            idle: Mutex::new(vec![first]),
        })
    }

    /// The process's pool for `choice`, made on first use. The first `Auto` pool that falls
    /// back to the portable backend says so once, on stderr.
    pub fn shared(choice: ReadBackendChoice) -> Result<Arc<Self>, IoError> {
        static AUTO: OnceLock<Arc<FileReads>> = OnceLock::new();
        static NATIVE: OnceLock<Arc<FileReads>> = OnceLock::new();
        match choice {
            ReadBackendChoice::Portable => Ok(Self::portable()),
            ReadBackendChoice::Auto => Ok(Arc::clone(AUTO.get_or_init(|| {
                if let Err(why) = native_available() {
                    euc_platform::report!(
                        "euc_io: io.backend = auto: reading with the portable backend ({why})"
                    );
                }
                Arc::new(Self::new(ReadBackendChoice::Auto).unwrap_or_else(|_| Self::fallback()))
            }))),
            ReadBackendChoice::Native => {
                if let Some(reads) = NATIVE.get() {
                    return Ok(Arc::clone(reads));
                }
                let reads = Arc::new(Self::new(ReadBackendChoice::Native)?);
                Ok(Arc::clone(NATIVE.get_or_init(|| reads)))
            }
        }
    }

    /// The process's portable pool.
    pub fn portable() -> Arc<Self> {
        static PORTABLE: OnceLock<Arc<FileReads>> = OnceLock::new();
        Arc::clone(PORTABLE.get_or_init(|| Arc::new(Self::fallback())))
    }

    /// A portable pool, which cannot fail to start.
    fn fallback() -> Self {
        Self {
            kind: ReadBackendKind::Portable,
            idle: Mutex::new(Vec::new()),
        }
    }

    /// The backend this pool reads on.
    pub fn kind(&self) -> ReadBackendKind {
        self.kind
    }

    fn take(&self) -> io::Result<ReadQueue> {
        if let Some(queue) = lock(&self.idle).pop() {
            return Ok(queue);
        }
        let choice = match self.kind {
            ReadBackendKind::Portable => ReadBackendChoice::Portable,
            ReadBackendKind::IoUring => ReadBackendChoice::Native,
        };
        ReadQueue::new(choice, QUEUE_DEPTH).map_err(io::Error::other)
    }

    /// Reads each `(offset, len)` range of `file` in full, in one batch, and returns their
    /// bytes in order. A range the file ends inside is `UnexpectedEof`; the first failing
    /// range's error is returned.
    pub fn read_ranges(&self, file: &Arc<File>, ranges: &[(u64, u64)]) -> io::Result<Vec<Vec<u8>>> {
        let mut ops = Vec::with_capacity(ranges.len());
        for (user, &(offset, len)) in ranges.iter().enumerate() {
            let len = u32::try_from(len).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "a read of 4 GiB or more")
            })?;
            ops.push(ReadOp {
                file: Arc::clone(file),
                offset,
                len,
                buf: Vec::new(),
                user: user as u64,
            });
        }
        let mut queue = self.take()?;
        let mut done = Vec::with_capacity(ranges.len());
        let ran = queue
            .submit_reads(ops)
            .and_then(|()| queue.wait_completions(&mut done, ranges.len()));
        if let Err(err) = ran {
            // The queue's ring failed: drop it (which waits for its reads) rather than reuse it.
            return Err(io::Error::other(err));
        }
        lock(&self.idle).push(queue);
        let mut out: Vec<Option<Vec<u8>>> = (0..ranges.len()).map(|_| None).collect();
        let mut first_error: Option<(usize, io::Error)> = None;
        for completion in done {
            let user = completion.user as usize;
            let error = match completion.result {
                Ok(n) if u64::from(n) == ranges[user].1 => {
                    out[user] = Some(completion.buf);
                    continue;
                }
                Ok(_) => io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file ends inside the read",
                ),
                Err(err) => read_error(err),
            };
            if first_error.as_ref().is_none_or(|(at, _)| user < *at) {
                first_error = Some((user, error));
            }
        }
        if let Some((_, err)) = first_error {
            return Err(err);
        }
        out.into_iter()
            .map(|bytes| bytes.ok_or_else(|| io::Error::other("a read was not completed")))
            .collect()
    }
}

fn read_error(err: ReadError) -> io::Error {
    err.to_io()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}
