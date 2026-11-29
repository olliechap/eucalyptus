//! The io_uring read backend (Linux on x86_64 and aarch64), over raw `libc` syscalls.
//!
//! One ring per [`ReadQueue`](crate::ReadQueue), sized to its depth. Each read is an
//! `IORING_OP_READV` of one iovec (every io_uring kernel has `READV`, unlike `READ`, which
//! needs 5.6), its slot index as `user_data`. No `SQPOLL`: submission is an `io_uring_enter`
//! call on the owner's thread, so no kernel thread polls and none of ours is started. A short
//! read is submitted again for the rest until the length is read or a read returns 0 (end of
//! file), so the backend keeps the queue's contract exactly as the portable one does.
//!
//! The ABI structs below are the kernel's `include/uapi/linux/io_uring.h`, which is stable:
//! fields are only ever added in reserved space.

use std::io;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::reads::{size_buffer, ReadCompletion, ReadError, ReadOp};

const IORING_OFF_SQ_RING: libc::off_t = 0;
const IORING_OFF_CQ_RING: libc::off_t = 0x0800_0000;
const IORING_OFF_SQES: libc::off_t = 0x1000_0000;
const IORING_FEAT_SINGLE_MMAP: u32 = 1;
const IORING_ENTER_GETEVENTS: u32 = 1;
const IORING_OP_NOP: u8 = 0;
const IORING_OP_READV: u8 = 1;
/// `user_data` of the start-up probe's no-op; slots are small integers.
const PROBE: u64 = u64::MAX;

#[repr(C)]
#[derive(Default)]
struct SqringOffsets {
    head: u32,
    tail: u32,
    ring_mask: u32,
    ring_entries: u32,
    flags: u32,
    dropped: u32,
    array: u32,
    resv1: u32,
    user_addr: u64,
}

#[repr(C)]
#[derive(Default)]
struct CqringOffsets {
    head: u32,
    tail: u32,
    ring_mask: u32,
    ring_entries: u32,
    overflow: u32,
    cqes: u32,
    flags: u32,
    resv1: u32,
    user_addr: u64,
}

#[repr(C)]
#[derive(Default)]
struct Params {
    sq_entries: u32,
    cq_entries: u32,
    flags: u32,
    sq_thread_cpu: u32,
    sq_thread_idle: u32,
    features: u32,
    wq_fd: u32,
    resv: [u32; 3],
    sq_off: SqringOffsets,
    cq_off: CqringOffsets,
}

#[repr(C)]
#[derive(Default)]
struct Sqe {
    opcode: u8,
    flags: u8,
    ioprio: u16,
    fd: i32,
    off: u64,
    addr: u64,
    len: u32,
    rw_flags: u32,
    user_data: u64,
    buf_index: u16,
    personality: u16,
    splice_fd_in: i32,
    addr3: u64,
    pad: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Cqe {
    user_data: u64,
    res: i32,
    flags: u32,
}

const _: () = assert!(std::mem::size_of::<Params>() == 120);
const _: () = assert!(std::mem::size_of::<Sqe>() == 64);
const _: () = assert!(std::mem::size_of::<Cqe>() == 16);

/// A mapping of the ring's shared memory, unmapped on drop.
struct Mapping {
    ptr: *mut libc::c_void,
    len: usize,
}

impl Mapping {
    fn new(fd: libc::c_int, len: usize, offset: libc::off_t) -> io::Result<Self> {
        // SAFETY: a fresh shared mapping of the ring fd at one of the offsets the kernel
        // defines for it; no existing memory is touched. The result is checked below.
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_POPULATE,
                fd,
                offset,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { ptr, len })
    }

    /// The `u32` at byte `offset`, which the kernel's offsets place 4-byte aligned inside the
    /// mapping.
    fn at<T>(&self, offset: u32) -> *mut T {
        debug_assert!((offset as usize) < self.len);
        // SAFETY: `offset` comes from the kernel's ring offsets and lies inside the mapping.
        unsafe { self.ptr.cast::<u8>().add(offset as usize).cast() }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly what `new` mapped; the ring holds no pointer into it after
        // this (the `Ring` that owns the mapping is being dropped).
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}

/// A read on the device: the op and how much of it has been read so far.
struct Slot {
    op: ReadOp,
    done: u32,
}

pub(crate) struct Ring {
    // Held only to be unmapped on drop. Field order is drop order: the fd closes after the
    // mappings are gone.
    _sq_map: Mapping,
    /// `None` when the kernel maps both rings at once (`IORING_FEAT_SINGLE_MMAP`).
    _cq_map: Option<Mapping>,
    _sqe_map: Mapping,
    fd: std::os::fd::OwnedFd,
    sq_tail: *const AtomicU32,
    sq_mask: u32,
    sq_array: *mut u32,
    sqes: *mut Sqe,
    cq_head: *const AtomicU32,
    cq_tail: *const AtomicU32,
    cq_mask: u32,
    cqes: *const Cqe,
    /// SQEs written and not yet passed to `io_uring_enter`.
    unsubmitted: u32,
    slots: Vec<Option<Slot>>,
    /// One iovec per slot, at a fixed address while its read is on the device.
    iovecs: Box<[libc::iovec]>,
    free: Vec<u32>,
    /// A probe no-op is outstanding.
    probing: bool,
}

// SAFETY: the raw pointers point into mappings this value owns, and the buffers they name are
// owned by its slots. Nothing is shared with another thread: the ring is used through `&mut`
// by one owner at a time, and the kernel side does not care which thread calls
// `io_uring_enter`.
unsafe impl Send for Ring {}

impl Ring {
    /// A ring of at least `depth` entries, checked by submitting and reaping a no-op.
    pub(crate) fn new(depth: u32) -> io::Result<Self> {
        let mut params = Params::default();
        // SAFETY: `io_uring_setup(entries, params)` reads and writes only `params`, which is a
        // live, correctly laid out `io_uring_params`.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_io_uring_setup,
                depth.max(1),
                &mut params as *mut Params,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the syscall returned a new file descriptor that nothing else owns.
        let fd: std::os::fd::OwnedFd =
            unsafe { std::os::fd::FromRawFd::from_raw_fd(fd as libc::c_int) };
        let raw = std::os::fd::AsRawFd::as_raw_fd(&fd);

        let sq_len = params.sq_off.array as usize + params.sq_entries as usize * 4;
        let cq_len =
            params.cq_off.cqes as usize + params.cq_entries as usize * std::mem::size_of::<Cqe>();
        let single = params.features & IORING_FEAT_SINGLE_MMAP != 0;
        let sq_map = Mapping::new(
            raw,
            if single { sq_len.max(cq_len) } else { sq_len },
            IORING_OFF_SQ_RING,
        )?;
        let cq_map = if single {
            None
        } else {
            Some(Mapping::new(raw, cq_len, IORING_OFF_CQ_RING)?)
        };
        let sqe_map = Mapping::new(
            raw,
            params.sq_entries as usize * std::mem::size_of::<Sqe>(),
            IORING_OFF_SQES,
        )?;
        let cq = cq_map.as_ref().unwrap_or(&sq_map);
        // SAFETY: the ring mask is a `u32` the kernel wrote at this offset at setup and never
        // changes.
        let sq_mask = unsafe { *sq_map.at::<u32>(params.sq_off.ring_mask) };
        // SAFETY: as above, for the completion ring.
        let cq_mask = unsafe { *cq.at::<u32>(params.cq_off.ring_mask) };
        let capacity = params.sq_entries as usize;
        let mut ring = Self {
            sq_tail: sq_map.at(params.sq_off.tail),
            sq_mask,
            sq_array: sq_map.at(params.sq_off.array),
            sqes: sqe_map.ptr.cast(),
            cq_head: cq.at(params.cq_off.head),
            cq_tail: cq.at(params.cq_off.tail),
            cq_mask,
            cqes: cq.at(params.cq_off.cqes),
            _sq_map: sq_map,
            _cq_map: cq_map,
            _sqe_map: sqe_map,
            fd,
            unsubmitted: 0,
            slots: (0..capacity).map(|_| None).collect(),
            iovecs: vec![
                libc::iovec {
                    iov_base: ptr::null_mut(),
                    iov_len: 0,
                };
                capacity
            ]
            .into_boxed_slice(),
            free: (0..capacity as u32).rev().collect(),
            probing: false,
        };
        // A filter may allow setup and refuse enter; find that now, not on the first read.
        ring.write_sqe(Sqe {
            opcode: IORING_OP_NOP,
            user_data: PROBE,
            ..Sqe::default()
        });
        ring.probing = true;
        ring.submit()?;
        let mut sink = Vec::new();
        while ring.probing {
            ring.reap(&mut sink, true)?;
        }
        Ok(ring)
    }

    /// Reads the ring holds on the device at once.
    pub(crate) fn capacity(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    pub(crate) fn has_room(&self) -> bool {
        !self.free.is_empty()
    }

    /// Puts a read on the ring (not yet submitted). The caller checks `has_room` first.
    pub(crate) fn push(&mut self, mut op: ReadOp) {
        let slot = self.free.pop().expect("push without room");
        size_buffer(&mut op.buf, op.len as usize);
        self.slots[slot as usize] = Some(Slot { op, done: 0 });
        self.queue_read(slot);
    }

    /// Writes the SQE for the unread rest of `slot`'s read.
    fn queue_read(&mut self, slot: u32) {
        let entry = self.slots[slot as usize]
            .as_mut()
            .expect("a queued slot holds a read");
        let done = entry.done as usize;
        let rest = &mut entry.op.buf[done..];
        self.iovecs[slot as usize] = libc::iovec {
            iov_base: rest.as_mut_ptr().cast(),
            iov_len: rest.len(),
        };
        let fd = std::os::fd::AsRawFd::as_raw_fd(&*entry.op.file);
        let off = entry.op.offset + done as u64;
        let iovec = &self.iovecs[slot as usize] as *const libc::iovec;
        self.write_sqe(Sqe {
            opcode: IORING_OP_READV,
            fd,
            off,
            addr: iovec as u64,
            len: 1,
            user_data: u64::from(slot),
            ..Sqe::default()
        });
    }

    fn write_sqe(&mut self, sqe: Sqe) {
        // SAFETY: `sq_tail` points at the submission ring's tail in our mapping. Only this
        // side writes the tail (no SQPOLL), so a relaxed load reads our own last store.
        let tail = unsafe { (*self.sq_tail).load(Ordering::Relaxed) };
        let index = tail & self.sq_mask;
        // SAFETY: `index` is masked to the ring, so the SQE and array slots lie inside their
        // mappings. Every slot holds at most one SQE and the ring has as many entries as
        // slots, and each `io_uring_enter` consumes all written SQEs, so the kernel is not
        // reading this entry. The release store of the tail publishes both writes.
        unsafe {
            self.sqes.add(index as usize).write(sqe);
            self.sq_array.add(index as usize).write(index);
            (*self.sq_tail).store(tail.wrapping_add(1), Ordering::Release);
        }
        self.unsubmitted += 1;
    }

    /// Passes every written SQE to the kernel.
    pub(crate) fn submit(&mut self) -> io::Result<()> {
        while self.unsubmitted > 0 {
            let done = self.enter(self.unsubmitted, 0, 0)?;
            self.unsubmitted -= done.min(self.unsubmitted);
        }
        Ok(())
    }

    fn enter(&self, to_submit: u32, min_complete: u32, flags: u32) -> io::Result<u32> {
        loop {
            // SAFETY: `io_uring_enter` on our ring fd with no signal mask; the kernel reads
            // the SQEs we published and the buffers their iovecs name, which the slots own.
            let ret = unsafe {
                libc::syscall(
                    libc::SYS_io_uring_enter,
                    std::os::fd::AsRawFd::as_raw_fd(&self.fd),
                    to_submit,
                    min_complete,
                    flags,
                    ptr::null::<libc::c_void>(),
                    0usize,
                )
            };
            if ret >= 0 {
                return Ok(ret as u32);
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }

    /// Moves finished reads to `out`. With `wait`, blocks until at least one completion is
    /// in the ring first. Short reads are submitted again for the rest.
    pub(crate) fn reap(&mut self, out: &mut Vec<ReadCompletion>, wait: bool) -> io::Result<()> {
        if wait && !self.has_completion() {
            self.enter(self.unsubmitted, 1, IORING_ENTER_GETEVENTS)?;
            self.unsubmitted = 0;
        }
        // SAFETY: `cq_head` and `cq_tail` point into the completion ring's mapping. We are its
        // only consumer, so our relaxed load of the head reads our own last store; the acquire
        // load of the tail makes the kernel's CQE writes before it visible.
        let (mut head, tail) = unsafe {
            (
                (*self.cq_head).load(Ordering::Relaxed),
                (*self.cq_tail).load(Ordering::Acquire),
            )
        };
        while head != tail {
            // SAFETY: masked to the ring, inside the mapping, and published by the tail load.
            let cqe = unsafe { *self.cqes.add((head & self.cq_mask) as usize) };
            head = head.wrapping_add(1);
            self.complete(cqe, out);
        }
        // SAFETY: as above; the release store hands the read entries back to the kernel.
        unsafe { (*self.cq_head).store(head, Ordering::Release) };
        self.submit()
    }

    fn has_completion(&self) -> bool {
        // SAFETY: as in `reap`.
        unsafe {
            (*self.cq_head).load(Ordering::Relaxed) != (*self.cq_tail).load(Ordering::Acquire)
        }
    }

    fn complete(&mut self, cqe: Cqe, out: &mut Vec<ReadCompletion>) {
        if cqe.user_data == PROBE {
            self.probing = false;
            return;
        }
        let slot = cqe.user_data as u32;
        let entry = self.slots[slot as usize]
            .as_mut()
            .expect("a completion names a slot with a read");
        let len = entry.op.len;
        let result = match cqe.res {
            res if res == -libc::EINTR || res == -libc::EAGAIN => None,
            res if res < 0 => Some(Err(ReadError::Os(-res))),
            0 => Some(Ok(entry.done)),
            res => {
                entry.done += res as u32;
                (entry.done >= len).then_some(Ok(entry.done))
            }
        };
        let Some(result) = result else {
            // Interrupted or short: the rest goes back on the ring.
            self.queue_read(slot);
            return;
        };
        let mut entry = self.slots[slot as usize].take().expect("checked above");
        self.free.push(slot);
        if let Ok(n) = result {
            entry.op.buf.truncate(n as usize);
        }
        out.push(ReadCompletion {
            user: entry.op.user,
            buf: entry.op.buf,
            result,
        });
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        // The kernel may still write into the buffers of reads on the device: wait for them
        // before the slots (and their buffers) are freed.
        let mut sink = Vec::new();
        while self.in_flight() > 0 || self.probing {
            if self.reap(&mut sink, true).is_err() {
                // The ring cannot be waited on: leak the buffers rather than free memory the
                // kernel may still write.
                for slot in self.slots.iter_mut() {
                    if let Some(entry) = slot.take() {
                        std::mem::forget(entry);
                    }
                }
                std::mem::forget(std::mem::take(&mut self.iovecs));
                break;
            }
            sink.clear();
        }
    }
}
