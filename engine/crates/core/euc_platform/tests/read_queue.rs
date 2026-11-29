//! The read queue's contract on every backend, and the parity of io_uring with the portable
//! backend (IO-07). Where io_uring is refused (a seccomp filter, `kernel.io_uring_disabled`,
//! an old kernel, or no io_uring on this OS), the io_uring half prints why and is skipped; the
//! portable half always runs.

// io_uring syscalls and file reads cannot run under Miri.
#![cfg(not(miri))]
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::fs::File;
use std::sync::Arc;

use euc_platform::{
    native_available, ReadBackendChoice, ReadBackendKind, ReadCompletion, ReadError, ReadOp,
    ReadQueue,
};
use euc_verify_harness::scratch_dir;

/// The file's bytes: a pattern no two nearby offsets share.
fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[2] ^ seed)
        .collect()
}

struct Fixture {
    _dir: euc_verify_harness::ScratchDir,
    a: Arc<File>,
    a_bytes: Vec<u8>,
    b: Arc<File>,
    b_bytes: Vec<u8>,
    /// A directory opened for reading: every read is `EISDIR`.
    dir: Arc<File>,
    /// A file opened for writing only: every read is `EBADF`.
    write_only: Arc<File>,
}

fn fixture(name: &str) -> Fixture {
    let dir = scratch_dir(name);
    let a_bytes = pattern(300_001, 1);
    let b_bytes = pattern(4096 * 3 + 17, 2);
    std::fs::write(dir.join("a.bin"), &a_bytes).unwrap();
    std::fs::write(dir.join("b.bin"), &b_bytes).unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    let open = |path: &str| Arc::new(File::open(dir.join(path)).unwrap());
    let write_only = Arc::new(
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(dir.join("w.bin"))
            .unwrap(),
    );
    Fixture {
        a: open("a.bin"),
        b: open("b.bin"),
        dir: open("sub"),
        write_only,
        a_bytes,
        b_bytes,
        _dir: dir,
    }
}

/// `(file, offset, len)` reads covering whole files, middles, a read past the end (short), one
/// starting past the end (empty), zero length, and the two error files.
fn batch(f: &Fixture) -> Vec<(Arc<File>, u64, u32)> {
    let a_len = f.a_bytes.len() as u64;
    let b_len = f.b_bytes.len() as u64;
    let mut reads = vec![
        (f.a.clone(), 0, a_len as u32),
        (f.a.clone(), 1, 4095),
        (f.a.clone(), 65_536, 65_536),
        (f.a.clone(), a_len - 100, 4096),
        (f.a.clone(), a_len + 10, 512),
        (f.a.clone(), 77, 0),
        (f.b.clone(), 0, b_len as u32),
        (f.b.clone(), 4096, 4096),
        (f.dir.clone(), 0, 64),
        (f.write_only.clone(), 0, 64),
    ];
    // Many small reads, more than any queue depth used here.
    for i in 0..150u64 {
        reads.push((f.a.clone(), i * 1999 % a_len, 1 + (i as u32 * 37) % 9000));
    }
    reads
}

fn ops(reads: &[(Arc<File>, u64, u32)]) -> Vec<ReadOp> {
    reads
        .iter()
        .enumerate()
        .map(|(user, (file, offset, len))| ReadOp {
            file: file.clone(),
            offset: *offset,
            len: *len,
            // Odd starting buffers: the queue sizes them itself.
            buf: vec![0xAB; user % 5 * 1000],
            user: user as u64,
        })
        .collect()
}

/// Runs `reads` on a queue in two submissions with polling between, and returns every
/// completion sorted by `user`.
fn run(queue: &mut ReadQueue, reads: &[(Arc<File>, u64, u32)]) -> Vec<ReadCompletion> {
    let mut all = ops(reads);
    let second = all.split_off(all.len() / 3);
    let mut out = Vec::new();
    queue.submit_reads(all).unwrap();
    queue.poll_completions(&mut out).unwrap();
    queue.submit_reads(second).unwrap();
    queue.wait_completions(&mut out, reads.len()).unwrap();
    assert_eq!(queue.pending(), 0);
    assert_eq!(out.len(), reads.len(), "one completion per read");
    out.sort_by_key(|c| c.user);
    out
}

fn expected(f: &Fixture, file: &Arc<File>, offset: u64, len: u32) -> Result<Vec<u8>, ReadError> {
    let bytes = if Arc::ptr_eq(file, &f.a) {
        &f.a_bytes
    } else if Arc::ptr_eq(file, &f.b) {
        &f.b_bytes
    } else if Arc::ptr_eq(file, &f.dir) {
        return Err(ReadError::Os(libc_errno("EISDIR")));
    } else {
        return Err(ReadError::Os(libc_errno("EBADF")));
    };
    let start = (offset as usize).min(bytes.len());
    let end = (offset as usize + len as usize).min(bytes.len());
    Ok(bytes[start..end].to_vec())
}

/// The errno values the error files give, on the OSes this test checks them on.
fn libc_errno(name: &str) -> i32 {
    match name {
        "EISDIR" => 21,
        "EBADF" => 9,
        _ => unreachable!(),
    }
}

#[cfg(unix)]
fn check_against_the_file(f: &Fixture, reads: &[(Arc<File>, u64, u32)], got: &[ReadCompletion]) {
    for (c, (file, offset, len)) in got.iter().zip(reads) {
        match expected(f, file, *offset, *len) {
            Ok(bytes) => {
                assert_eq!(c.result, Ok(bytes.len() as u32), "read {}", c.user);
                assert_eq!(c.buf, bytes, "bytes of read {}", c.user);
            }
            Err(err) => assert_eq!(c.result, Err(err), "read {}", c.user),
        }
    }
}

/// io_uring, or why this machine cannot run it.
fn native_or_skip(test: &str) -> Option<ReadQueue> {
    match native_available() {
        Ok(()) => Some(ReadQueue::new(ReadBackendChoice::Native, 16).unwrap()),
        Err(why) => {
            eprintln!("{test}: skipped the io_uring half: io_uring is not available here ({why})");
            None
        }
    }
}

#[test]
#[cfg(unix)]
fn portable_reads_match_the_file() {
    let f = fixture("read-queue-portable");
    let reads = batch(&f);
    let mut queue = ReadQueue::new(ReadBackendChoice::Portable, 16).unwrap();
    assert_eq!(queue.kind(), ReadBackendKind::Portable);
    let got = run(&mut queue, &reads);
    check_against_the_file(&f, &reads, &got);
}

#[test]
#[cfg(unix)]
fn io_uring_matches_portable() {
    let Some(mut native) = native_or_skip("io_uring_matches_portable") else {
        return;
    };
    eprintln!(
        "io_uring_matches_portable: ran on {}",
        native.kind().as_str()
    );
    assert_eq!(native.kind(), ReadBackendKind::IoUring);
    let f = fixture("read-queue-parity");
    let reads = batch(&f);
    let mut portable = ReadQueue::new(ReadBackendChoice::Portable, 16).unwrap();
    let a = run(&mut portable, &reads);
    let b = run(&mut native, &reads);
    for (a, b) in a.iter().zip(&b) {
        assert_eq!(a.user, b.user);
        assert_eq!(a.result, b.result, "result of read {}", a.user);
        if a.result.is_ok() {
            assert_eq!(a.buf, b.buf, "bytes of read {}", a.user);
        }
    }
    check_against_the_file(&f, &reads, &b);
    // Reusing the queue after a drained batch gives the same again.
    let c = run(&mut native, &reads);
    check_against_the_file(&f, &reads, &c);
}

#[test]
fn auto_picks_native_where_it_runs_and_portable_where_it_does_not() {
    let queue = ReadQueue::new(ReadBackendChoice::Auto, 8).unwrap();
    match native_available() {
        Ok(()) => assert_eq!(queue.kind(), ReadBackendKind::IoUring),
        Err(why) => {
            eprintln!("auto: native refused ({why}), portable chosen");
            assert_eq!(queue.kind(), ReadBackendKind::Portable);
        }
    }
}

#[test]
fn native_is_an_error_where_it_is_refused() {
    match native_available() {
        Ok(()) => assert!(ReadQueue::new(ReadBackendChoice::Native, 8).is_ok()),
        Err(_) => assert!(ReadQueue::new(ReadBackendChoice::Native, 8).is_err()),
    }
    if cfg!(not(target_os = "linux")) {
        assert!(
            native_available().is_err(),
            "only Linux has a native backend yet"
        );
    }
}

#[cfg(unix)]
fn cancel_on(mut queue: ReadQueue, f: &Fixture) {
    // Depth 2 (rounded up by io_uring to a power of two, still small): most reads wait.
    let depth = queue.depth();
    let reads: Vec<_> = (0..depth as u64 + 6)
        .map(|i| (f.a.clone(), i * 4096, 4096u32))
        .collect();
    let mut all = ops(&reads);
    // Tag the last three 99; one of them is cancelled twice over by the second call.
    for op in all.iter_mut().rev().take(3) {
        op.user = 99;
    }
    queue.submit_reads(all).unwrap();
    assert!(queue.cancel(99), "waiting reads are cancelled");
    assert!(!queue.cancel(99), "nothing left to cancel");
    assert!(!queue.cancel(0), "read 0 is on the device");
    let mut out = Vec::new();
    queue.wait_completions(&mut out, reads.len()).unwrap();
    assert_eq!(out.len(), reads.len());
    let cancelled: Vec<_> = out.iter().filter(|c| c.user == 99).collect();
    assert_eq!(cancelled.len(), 3);
    assert!(cancelled
        .iter()
        .all(|c| c.result == Err(ReadError::Cancelled)));
    for c in out.iter().filter(|c| c.user != 99) {
        let at = c.user as usize * 4096;
        assert_eq!(c.result, Ok(4096));
        assert_eq!(c.buf, f.a_bytes[at..at + 4096]);
    }
}

#[test]
#[cfg(unix)]
fn cancel_completes_waiting_reads_on_every_backend() {
    let f = fixture("read-queue-cancel");
    cancel_on(ReadQueue::new(ReadBackendChoice::Portable, 2).unwrap(), &f);
    if native_or_skip("cancel_completes_waiting_reads_on_every_backend").is_some() {
        cancel_on(ReadQueue::new(ReadBackendChoice::Native, 2).unwrap(), &f);
    }
}

#[test]
#[cfg(unix)]
fn dropping_a_queue_with_reads_on_the_device_is_safe() {
    let f = fixture("read-queue-drop");
    for choice in [ReadBackendChoice::Portable, ReadBackendChoice::Auto] {
        for _ in 0..20 {
            let mut queue = ReadQueue::new(choice, 32).unwrap();
            queue.submit_reads(ops(&batch(&f))).unwrap();
            // Dropped with reads on the device and waiting: drop waits for the device.
            drop(queue);
        }
    }
}
