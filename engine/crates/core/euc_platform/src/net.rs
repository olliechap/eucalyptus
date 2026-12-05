//! Non-blocking UDP sockets: the platform's `NetSubmit` datagram primitive.
//!
//! Transport builds its connections on top and never calls OS socket APIs itself. A socket
//! sends and receives one datagram per call ([`PlatformUdp::send_to`], [`PlatformUdp::recv_from`])
//! or many ([`PlatformUdp::submit_datagrams`], [`PlatformUdp::poll_datagrams`]). The batched calls
//! use `sendmmsg`/`recvmmsg` on Linux and fall back to one call per datagram elsewhere, with the
//! same results. [`PlatformUdp::wait_readable`] blocks a network IO thread until a datagram is
//! waiting, and [`UdpOptions::reuse_port`] puts several sockets on one port in a group the kernel
//! load-balances, on Linux and Android (TRAN-02). GSO/GRO, `io_uring` and Windows RIO are still
//! to do.
//!
//! An IPv6 socket opened with [`UdpOptions::dual_stack`] also carries IPv4. Its peers are always
//! reported and addressed as plain IPv4 addresses: received IPv4-mapped addresses
//! (`::ffff:a.b.c.d`) come back as IPv4, and IPv4 destinations are mapped before sending.

use std::io;
use std::net::{SocketAddr, SocketAddrV6, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};

/// Options for [`open_udp`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UdpOptions {
    /// Time to live for outgoing datagrams; `None` keeps the OS default.
    pub ttl: Option<u32>,
    /// An IPv6 socket that also sends and receives IPv4. Only for IPv6 binds; an IPv6 bind
    /// without it carries IPv6 only, whatever the OS default.
    pub dual_stack: bool,
    /// Send buffer size in bytes; `None` keeps the OS default. The OS may round or cap it
    /// (Linux doubles it and caps it at `net.core.wmem_max`).
    pub send_buffer: Option<usize>,
    /// Receive buffer size in bytes; `None` keeps the OS default. The OS may round or cap it.
    pub recv_buffer: Option<usize>,
    /// DSCP code point (0 to 63) for outgoing datagrams, such as EF (46) for game traffic.
    /// Applied where the platform allows: IPv4 everywhere `IP_TOS` exists, IPv6 on Linux,
    /// Android, macOS and FreeBSD. A dual-stack socket's IPv4 traffic is marked on Linux and
    /// Android, which take it from `IP_TOS`; macOS and FreeBSD mark only its IPv6 traffic.
    /// Windows accepts `IP_TOS` but may not honour it.
    pub dscp: Option<u8>,
    /// `SO_REUSEPORT` load-balancing group: several sockets bind the same address and port,
    /// and the kernel hands each peer's datagrams to one of them by its 4-tuple. Linux and
    /// Android only ([`reuse_port_balances`]); elsewhere [`open_udp`] fails with
    /// [`io::ErrorKind::Unsupported`], since macOS and the BSDs send a port's traffic to one
    /// socket and let a later binder take it. Every socket of a group sets it.
    pub reuse_port: bool,
}

/// Whether [`UdpOptions::reuse_port`] makes a group the kernel load-balances: Linux and Android.
pub fn reuse_port_balances() -> bool {
    cfg!(any(target_os = "linux", target_os = "android"))
}

/// One receive slot for [`PlatformUdp::poll_datagrams`]: a buffer of fixed capacity, filled
/// with one datagram and its sender. Datagrams longer than the capacity are truncated, and
/// [`DatagramBuf::truncated`] says so.
#[derive(Clone, Debug)]
pub struct DatagramBuf {
    data: Box<[u8]>,
    len: usize,
    from: SocketAddr,
    truncated: bool,
}

impl DatagramBuf {
    /// A slot that holds datagrams of up to `capacity` bytes.
    pub fn new(capacity: usize) -> Self {
        Self {
            data: vec![0; capacity].into_boxed_slice(),
            len: 0,
            from: SocketAddr::from(([0, 0, 0, 0], 0)),
            truncated: false,
        }
    }

    /// The bytes of the datagram last received into this slot.
    pub fn data(&self) -> &[u8] {
        &self.data[..self.len]
    }

    /// Who sent the datagram last received into this slot.
    pub fn from(&self) -> SocketAddr {
        self.from
    }

    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    /// Whether the datagram last received was longer than the capacity and was cut to it.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Writes a datagram into the slot as a receive would, cutting it to the capacity: for
    /// in-memory IO and tests.
    pub fn fill(&mut self, from: SocketAddr, data: &[u8]) {
        let n = data.len().min(self.data.len());
        self.data[..n].copy_from_slice(&data[..n]);
        self.len = n;
        self.from = from;
        self.truncated = n < data.len();
    }
}

/// A bound, non-blocking UDP socket.
#[derive(Debug)]
pub struct PlatformUdp {
    socket: UdpSocket,
    /// An IPv6 socket, so IPv4 destinations are sent as IPv4-mapped addresses.
    v6: bool,
    /// The kernel's drop count, widened past its 32-bit wrap (TRAN-27): its low 32 bits are the
    /// last raw value read.
    dropped: AtomicU64,
}

/// Binds a non-blocking UDP socket. Port 0 picks a free port.
pub fn open_udp(bind: SocketAddr, options: UdpOptions) -> io::Result<PlatformUdp> {
    if options.dual_stack && !bind.is_ipv6() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a dual-stack socket needs an IPv6 bind address",
        ));
    }
    if options.dscp.is_some_and(|dscp| dscp > 63) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a DSCP code point is 0 to 63",
        ));
    }
    let socket = Socket::new(Domain::for_address(bind), Type::DGRAM, Some(Protocol::UDP))?;
    if bind.is_ipv6() {
        socket.set_only_v6(!options.dual_stack)?;
    }
    if options.reuse_port {
        set_reuse_port(&socket)?;
    }
    if let Some(bytes) = options.send_buffer {
        socket.set_send_buffer_size(bytes)?;
    }
    if let Some(bytes) = options.recv_buffer {
        socket.set_recv_buffer_size(bytes)?;
    }
    if let Some(dscp) = options.dscp {
        set_dscp(
            &socket,
            bind.is_ipv6(),
            options.dual_stack,
            u32::from(dscp) << 2,
        )?;
    }
    socket.set_nonblocking(true)?;
    socket.bind(&bind.into())?;
    let socket: UdpSocket = socket.into();
    if let Some(ttl) = options.ttl {
        socket.set_ttl(ttl)?;
    }
    Ok(PlatformUdp {
        socket,
        v6: bind.is_ipv6(),
        dropped: AtomicU64::new(0),
    })
}

/// `SO_REUSEPORT` on Linux and Android; `Unsupported` elsewhere.
fn set_reuse_port(socket: &Socket) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    return socket.set_reuse_port(true);
    #[allow(unreachable_code)]
    {
        let _ = socket;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a SO_REUSEPORT load-balancing group needs Linux or Android",
        ))
    }
}

/// Sets the traffic class byte (DSCP in its top six bits) where the platform has the option.
fn set_dscp(socket: &Socket, v6: bool, dual_stack: bool, tos: u32) -> io::Result<()> {
    if !v6 {
        return socket.set_tos_v4(tos);
    }
    // Linux sends a dual-stack socket's IPv4 datagrams through the IPv4 path, which reads
    // `IP_TOS`, not `IPV6_TCLASS`; it accepts `IP_TOS` on an IPv6 UDP socket.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if dual_stack {
        socket.set_tos_v4(tos)?;
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let _ = dual_stack;
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd"
    ))]
    socket.set_tclass_v6(tos)?;
    Ok(())
}

impl PlatformUdp {
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// The send and receive buffer sizes the OS kept, in bytes, which may differ from what
    /// [`UdpOptions`] asked for (Linux doubles a request and caps it).
    pub fn buffer_sizes(&self) -> io::Result<(usize, usize)> {
        let socket = socket2::SockRef::from(&self.socket);
        Ok((socket.send_buffer_size()?, socket.recv_buffer_size()?))
    }

    /// The send and receive buffer sizes the OS granted, comparable with what [`UdpOptions`]
    /// asked for: Linux and Android report twice what they grant (the doubling is bookkeeping
    /// room), so their kept sizes are halved here; elsewhere they are as kept (TRAN-27).
    pub fn granted_buffer_sizes(&self) -> io::Result<(usize, usize)> {
        let (send, recv) = self.buffer_sizes()?;
        Ok((granted(send), granted(recv)))
    }

    /// Datagrams the kernel dropped for this socket since it was opened, from `SO_MEMINFO`'s
    /// drop count (TRAN-27): a full receive buffer, UDP memory pressure, or a bad checksum. Exact
    /// at the call, including a burst's tail. `None` where the platform has no per-socket count
    /// (Windows, macOS and the BSDs) or the kernel does not report it.
    ///
    /// The kernel's count wraps at 2^32; each call widens it, so a caller that reads it at least
    /// once every 2^31 drops (about 25 minutes of a line-rate flood) gets a count that never
    /// wraps. Concurrent readers are safe: a read that a newer one overtook is ignored, so the
    /// count never goes backwards or jumps. Any peer can raise it by flooding or by sending bad checksums: it is endpoint-wide
    /// and unauthenticated, never toward a connection, a ban or anti-cheat, and never a reason
    /// to change a buffer, a thread count or a budget on its own.
    pub fn os_dropped(&self) -> Option<u64> {
        let raw = meminfo::read(self)?.drops;
        let mut prev = self.dropped.load(Ordering::Relaxed);
        loop {
            let next = widen(prev, raw);
            match self.dropped.compare_exchange_weak(
                prev,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(next),
                Err(now) => prev = now,
            }
        }
    }

    /// Bytes the kernel holds in this socket's receive queue now (`SO_MEMINFO`'s receive
    /// allocation, which counts each datagram's whole kernel buffer, not its payload). `None`
    /// where [`Self::os_dropped`] is. For measuring how many datagrams a buffer holds (TRAN-27).
    pub fn os_queued_bytes(&self) -> Option<u64> {
        meminfo::read(self).map(|m| u64::from(m.queued_bytes))
    }

    /// Sets the receive buffer past `net.core.rmem_max` with `SO_RCVBUFFORCE`, which needs
    /// `CAP_NET_ADMIN` (`PermissionDenied` without it). Tests and benches only: shipped code
    /// never overrides the administrator's cap (TRAN-27, D1). Linux and Android; `Unsupported`
    /// elsewhere. Check [`Self::granted_buffer_sizes`] afterwards.
    #[cfg(feature = "test-net")]
    pub fn force_recv_buffer(&self, bytes: usize) -> io::Result<()> {
        meminfo::force_recv_buffer(self, bytes)
    }

    /// Blocks until the socket is readable or `timeout` passes, and says which. It does not
    /// receive anything. For a network IO thread, which waits here between
    /// [`Self::poll_datagrams`] calls instead of spinning; never call it on a frame or tick.
    /// `poll(2)` on Unix and `WSAPoll` on Windows, with the timeout rounded up to whole
    /// milliseconds. A pending socket error or hang-up counts as readable, so the next receive
    /// consumes it (after an ICMP reset, Windows reports one until it is read). A timeout or an
    /// interrupted wait is `false`.
    pub fn wait_readable(&self, timeout: Duration) -> io::Result<bool> {
        let ms = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
        wait::readable(&self.socket, ms)
    }

    /// Sends one datagram. `Ok(false)` means the OS buffer was full and nothing was sent.
    pub fn send_to(&self, data: &[u8], to: SocketAddr) -> io::Result<bool> {
        match self.socket.send_to(data, self.destination(to)) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Receives one datagram if one is waiting. Datagrams longer than `buf` are truncated to
    /// it on every OS (Windows reports them as an error, which this turns into a truncated
    /// datagram). Errors that only report an earlier send's ICMP reply (Windows'
    /// `ConnectionReset`) are skipped, so one unreachable peer cannot stall the socket.
    pub fn recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        Ok(self.recv_one(buf)?.map(|(n, from, _)| (n, from)))
    }

    /// One datagram into `buf`: its length (at most `buf.len()`), sender and whether it was
    /// truncated, through `recvmsg`/`WSARecvFrom`, which report truncation on every OS.
    fn recv_one(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr, bool)>> {
        let socket = socket2::SockRef::from(&self.socket);
        // SAFETY: `MaybeUninit<u8>` has the layout of `u8`. The bytes are initialised and the
        // OS only writes bytes into them, so they stay valid `u8`s when the borrow ends.
        let uninit = unsafe { &mut *(buf as *mut [u8] as *mut [std::mem::MaybeUninit<u8>]) };
        let capacity = uninit.len();
        loop {
            let mut bufs = [socket2::MaybeUninitSlice::new(&mut *uninit)];
            match socket.recv_from_vectored(&mut bufs) {
                Ok((n, flags, from)) => {
                    let from = from.as_socket().ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "datagram from a non-IP address")
                    })?;
                    return Ok(Some((
                        n.min(capacity),
                        canonical(from),
                        flags.is_truncated(),
                    )));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) if skip_recv_error(&e) => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Sends the datagrams in `out` in order, as few OS calls as the platform allows, and
    /// returns how many from the front were sent. Fewer than `out.len()` means the OS send
    /// buffer filled at `out[n]`; resubmit the rest later. An error means `out[0]` could not
    /// be sent and nothing was: drop it (UDP would) and resubmit the rest.
    pub fn submit_datagrams(&self, out: &[(SocketAddr, &[u8])]) -> io::Result<usize> {
        #[cfg(target_os = "linux")]
        return mmsg::submit(self, out);
        #[cfg(not(target_os = "linux"))]
        return self.submit_one_by_one(out);
    }

    /// Receives waiting datagrams into `bufs`, one per slot from the front, without blocking,
    /// and returns how many slots were filled. 0 means nothing was waiting. Errors that only
    /// report an earlier send's ICMP reply are skipped, as in [`Self::recv_from`].
    pub fn poll_datagrams(&self, bufs: &mut [DatagramBuf]) -> io::Result<usize> {
        #[cfg(target_os = "linux")]
        return mmsg::poll(self, bufs);
        #[cfg(not(target_os = "linux"))]
        return self.poll_one_by_one(bufs);
    }

    /// The portable form of [`Self::submit_datagrams`]: one `send_to` per datagram.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    fn submit_one_by_one(&self, out: &[(SocketAddr, &[u8])]) -> io::Result<usize> {
        for (sent, (to, data)) in out.iter().enumerate() {
            match self.send_to(data, *to) {
                Ok(true) => {}
                Ok(false) => return Ok(sent),
                Err(_) if sent > 0 => return Ok(sent),
                Err(e) => return Err(e),
            }
        }
        Ok(out.len())
    }

    /// The portable form of [`Self::poll_datagrams`]: one receive per slot.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    fn poll_one_by_one(&self, bufs: &mut [DatagramBuf]) -> io::Result<usize> {
        for (filled, slot) in bufs.iter_mut().enumerate() {
            match self.recv_one(&mut slot.data) {
                Ok(Some((len, from, truncated))) => {
                    slot.len = len;
                    slot.from = from;
                    slot.truncated = truncated;
                }
                Ok(None) => return Ok(filled),
                Err(_) if filled > 0 => return Ok(filled),
                Err(e) => return Err(e),
            }
        }
        Ok(bufs.len())
    }

    /// Where a datagram for `to` goes on this socket: IPv4 peers of an IPv6 socket are mapped.
    fn destination(&self, to: SocketAddr) -> SocketAddr {
        match to {
            SocketAddr::V4(v4) if self.v6 => {
                SocketAddr::V6(SocketAddrV6::new(v4.ip().to_ipv6_mapped(), v4.port(), 0, 0))
            }
            other => other,
        }
    }
}

/// A received address as callers see it: IPv4-mapped IPv6 addresses become IPv4.
fn canonical(from: SocketAddr) -> SocketAddr {
    match from {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::from((v4, v6.port())),
            None => from,
        },
        v4 => v4,
    }
}

/// Receive errors that report an earlier send's ICMP reply or an interrupted call, not a
/// broken socket.
fn skip_recv_error(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionReset | io::ErrorKind::Interrupted
    )
}

/// Waiting for a socket to become readable.
#[cfg(unix)]
mod wait {
    use std::io;
    use std::net::UdpSocket;
    use std::os::fd::AsRawFd;

    pub(super) fn readable(socket: &UdpSocket, timeout_ms: i32) -> io::Result<bool> {
        let mut fd = libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `fd` is one initialised `pollfd` for a socket this call borrows, so the
        // descriptor stays open; the count of 1 matches it, and `poll` only writes `revents`.
        let n = unsafe { libc::poll(&mut fd, 1, timeout_ms) };
        match n {
            n if n > 0 => Ok(fd.revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP) != 0),
            0 => Ok(false),
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    Ok(false)
                } else {
                    Err(e)
                }
            }
        }
    }
}

/// Waiting for a socket to become readable.
#[cfg(windows)]
mod wait {
    use std::io;
    use std::net::UdpSocket;
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::Networking::WinSock::{
        WSAPoll, POLLERR, POLLHUP, POLLRDNORM, SOCKET_ERROR, WSAPOLLFD,
    };

    pub(super) fn readable(socket: &UdpSocket, timeout_ms: i32) -> io::Result<bool> {
        let mut fd = WSAPOLLFD {
            fd: socket.as_raw_socket() as usize,
            events: POLLRDNORM,
            revents: 0,
        };
        // SAFETY: `fd` is one initialised `WSAPOLLFD` for a socket this call borrows, so the
        // handle stays open; the count of 1 matches it, and `WSAPoll` only writes `revents`.
        let n = unsafe { WSAPoll(&mut fd, 1, timeout_ms) };
        match n {
            SOCKET_ERROR => {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    Ok(false)
                } else {
                    Err(e)
                }
            }
            0 => Ok(false),
            _ => Ok(fd.revents & (POLLRDNORM | POLLERR | POLLHUP) != 0),
        }
    }
}

/// A buffer size the OS reports, as granted: Linux and Android report twice the size they grant.
fn granted(kept: usize) -> usize {
    if cfg!(any(target_os = "linux", target_os = "android")) {
        kept / 2
    } else {
        kept
    }
}

/// The widened count after the kernel's wrapping 32-bit count reads `raw`: `prev`'s low 32 bits
/// are the last raw value, so the difference mod 2^32 is what was added since (TRAN-27). A step
/// of 2^31 or more is a stale read, taken before another reader stored a newer count, and keeps
/// `prev`: readers sample far more often than every 2^31 drops, so a real wrap is a small step.
fn widen(prev: u64, raw: u32) -> u64 {
    let step = raw.wrapping_sub(prev as u32);
    if step >= 1 << 31 {
        return prev;
    }
    prev + u64::from(step)
}

/// What `SO_MEMINFO` says about a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MemInfo {
    /// `SK_MEMINFO_DROPS`: the kernel's wrapping drop count.
    drops: u32,
    /// `SK_MEMINFO_RMEM_ALLOC`: bytes in the receive queue.
    queued_bytes: u32,
}

/// `SO_MEMINFO`'s array, read only if the kernel filled it as far as the drop count: `len` is
/// the length `getsockopt` returned, in bytes. Built where `SO_MEMINFO` is read, and in tests,
/// which check it on every platform.
#[cfg(any(
    test,
    all(
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    )
))]
fn meminfo_from(values: &[u32; meminfo::VARS], len: usize) -> Option<MemInfo> {
    let need = (meminfo::DROPS + 1) * size_of::<u32>();
    (len >= need && len <= size_of_val(values)).then(|| MemInfo {
        drops: values[meminfo::DROPS],
        queued_bytes: values[meminfo::RMEM_ALLOC],
    })
}

/// `SO_MEMINFO` on Linux and Android (TRAN-27). `libc` has the `SK_MEMINFO_*` indices on Linux
/// only and `SO_MEMINFO` on neither, so they are defined here: 55 on every architecture whose
/// socket options follow asm-generic (x86, ARM, RISC-V, PowerPC among them); MIPS, SPARC and
/// Alpha number their options otherwise and report `None`.
mod meminfo {
    #[cfg(feature = "test-net")]
    use std::io;

    use super::{MemInfo, PlatformUdp};

    /// Entries in the kernel's array, up to the drop count.
    #[cfg(any(
        test,
        all(
            any(target_os = "linux", target_os = "android"),
            not(any(
                target_arch = "mips",
                target_arch = "mips64",
                target_arch = "sparc",
                target_arch = "sparc64"
            ))
        )
    ))]
    pub(super) const VARS: usize = 9;
    /// `SK_MEMINFO_RMEM_ALLOC`.
    #[cfg(any(
        test,
        all(
            any(target_os = "linux", target_os = "android"),
            not(any(
                target_arch = "mips",
                target_arch = "mips64",
                target_arch = "sparc",
                target_arch = "sparc64"
            ))
        )
    ))]
    pub(super) const RMEM_ALLOC: usize = 0;
    /// `SK_MEMINFO_DROPS`.
    #[cfg(any(
        test,
        all(
            any(target_os = "linux", target_os = "android"),
            not(any(
                target_arch = "mips",
                target_arch = "mips64",
                target_arch = "sparc",
                target_arch = "sparc64"
            ))
        )
    ))]
    pub(super) const DROPS: usize = 8;

    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    ))]
    const SO_MEMINFO: libc::c_int = 55;
    #[cfg(all(
        feature = "test-net",
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    ))]
    const SO_RCVBUFFORCE: libc::c_int = 33;

    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    ))]
    pub(super) fn read(udp: &PlatformUdp) -> Option<MemInfo> {
        use std::os::fd::AsRawFd;
        let mut values = [0u32; VARS];
        let mut len = size_of_val(&values) as libc::socklen_t;
        // SAFETY: `fd` is this socket's open descriptor for the call. `values` is a writable
        // array of `len` bytes on the stack, and the kernel writes at most `len` bytes and
        // stores the length it wrote back in `len`; nothing else is read or written.
        let r = unsafe {
            libc::getsockopt(
                udp.socket.as_raw_fd(),
                libc::SOL_SOCKET,
                SO_MEMINFO,
                values.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if r != 0 {
            return None;
        }
        super::meminfo_from(&values, len as usize)
    }

    #[cfg(not(all(
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    )))]
    pub(super) fn read(_udp: &PlatformUdp) -> Option<MemInfo> {
        None
    }

    #[cfg(all(
        feature = "test-net",
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    ))]
    pub(super) fn force_recv_buffer(udp: &PlatformUdp, bytes: usize) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let value = libc::c_int::try_from(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "buffer too large"))?;
        // SAFETY: `fd` is this socket's open descriptor; `value` is a live `c_int` and the
        // length passed is its size.
        let r = unsafe {
            libc::setsockopt(
                udp.socket.as_raw_fd(),
                libc::SOL_SOCKET,
                SO_RCVBUFFORCE,
                (&value as *const libc::c_int).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if r == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    #[cfg(all(
        feature = "test-net",
        not(all(
            any(target_os = "linux", target_os = "android"),
            not(any(
                target_arch = "mips",
                target_arch = "mips64",
                target_arch = "sparc",
                target_arch = "sparc64"
            ))
        ))
    ))]
    pub(super) fn force_recv_buffer(_udp: &PlatformUdp, _bytes: usize) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "SO_RCVBUFFORCE needs Linux or Android",
        ))
    }
}

/// `sendmmsg`/`recvmmsg` on Linux, in batches of [`mmsg::BATCH`] kept on the stack, so a call
/// allocates nothing.
#[cfg(target_os = "linux")]
mod mmsg {
    use std::io;
    use std::mem::{size_of, zeroed};
    use std::net::{SocketAddr, SocketAddrV4, SocketAddrV6};
    use std::os::fd::AsRawFd;

    use super::{canonical, skip_recv_error, DatagramBuf, PlatformUdp};

    /// Datagrams per OS call.
    pub(super) const BATCH: usize = 64;

    pub(super) fn submit(udp: &PlatformUdp, out: &[(SocketAddr, &[u8])]) -> io::Result<usize> {
        let fd = udp.socket.as_raw_fd();
        let mut sent = 0;
        while sent < out.len() {
            let chunk = &out[sent..out.len().min(sent + BATCH)];
            // SAFETY: all-zero bytes are a valid `sockaddr_storage`, `iovec` and `mmsghdr`
            // (integers and null pointers).
            let mut names: [libc::sockaddr_storage; BATCH] = unsafe { zeroed() };
            let mut iovs: [libc::iovec; BATCH] = unsafe { zeroed() };
            let mut msgs: [libc::mmsghdr; BATCH] = unsafe { zeroed() };
            for (i, (to, data)) in chunk.iter().enumerate() {
                let name_len = write_sockaddr(udp.destination(*to), &mut names[i]);
                iovs[i] = libc::iovec {
                    iov_base: data.as_ptr() as *mut libc::c_void,
                    iov_len: data.len(),
                };
                msgs[i].msg_hdr.msg_name = (&mut names[i] as *mut libc::sockaddr_storage).cast();
                msgs[i].msg_hdr.msg_namelen = name_len;
                msgs[i].msg_hdr.msg_iov = &mut iovs[i];
                msgs[i].msg_hdr.msg_iovlen = 1;
            }
            // SAFETY: `fd` is this socket's open descriptor. `msgs[..chunk.len()]` point at
            // `names`, `iovs` and the callers' datagram bytes, all alive for the call; the
            // kernel only reads through `iov_base` when sending.
            let r =
                unsafe { libc::sendmmsg(fd, msgs.as_mut_ptr(), chunk.len() as libc::c_uint, 0) };
            if r < 0 {
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock => return Ok(sent),
                    _ if sent > 0 => return Ok(sent),
                    _ => return Err(e),
                }
            }
            let r = r as usize;
            sent += r;
            if r < chunk.len() {
                // The kernel stopped early: a full buffer or an error on the next datagram,
                // which the next call reports.
                return Ok(sent);
            }
        }
        Ok(sent)
    }

    pub(super) fn poll(udp: &PlatformUdp, bufs: &mut [DatagramBuf]) -> io::Result<usize> {
        let fd = udp.socket.as_raw_fd();
        let mut filled = 0;
        let total = bufs.len();
        while filled < total {
            let chunk = &mut bufs[filled..(filled + BATCH).min(total)];
            // SAFETY: as in `submit`, all-zero bytes are valid for these C structs.
            let mut names: [libc::sockaddr_storage; BATCH] = unsafe { zeroed() };
            let mut iovs: [libc::iovec; BATCH] = unsafe { zeroed() };
            let mut msgs: [libc::mmsghdr; BATCH] = unsafe { zeroed() };
            for (i, slot) in chunk.iter_mut().enumerate() {
                iovs[i] = libc::iovec {
                    iov_base: slot.data.as_mut_ptr().cast(),
                    iov_len: slot.data.len(),
                };
                msgs[i].msg_hdr.msg_name = (&mut names[i] as *mut libc::sockaddr_storage).cast();
                msgs[i].msg_hdr.msg_namelen = size_of::<libc::sockaddr_storage>() as u32;
                msgs[i].msg_hdr.msg_iov = &mut iovs[i];
                msgs[i].msg_hdr.msg_iovlen = 1;
            }
            // SAFETY: `fd` is this socket's open descriptor. Each `iov_base` points at a slot's
            // buffer of `iov_len` bytes and each `msg_name` at a `sockaddr_storage` of
            // `msg_namelen` bytes, all exclusively borrowed for the call. The socket is
            // non-blocking, so the null timeout never waits.
            let r = unsafe {
                libc::recvmmsg(
                    fd,
                    msgs.as_mut_ptr(),
                    chunk.len() as libc::c_uint,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if r < 0 {
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::WouldBlock => return Ok(filled),
                    _ if skip_recv_error(&e) => continue,
                    _ if filled > 0 => return Ok(filled),
                    _ => return Err(e),
                }
            }
            let r = r as usize;
            for (i, slot) in chunk.iter_mut().take(r).enumerate() {
                // Without `MSG_TRUNC` in the call flags, `msg_len` is the bytes copied, so at
                // most the capacity; the message flags say whether the datagram was longer.
                slot.len = (msgs[i].msg_len as usize).min(slot.data.len());
                slot.truncated = msgs[i].msg_hdr.msg_flags & libc::MSG_TRUNC != 0;
                slot.from = canonical(read_sockaddr(&names[i])?);
            }
            filled += r;
            if r < chunk.len() {
                return Ok(filled);
            }
        }
        Ok(filled)
    }

    /// Writes `addr` into `storage` and returns its length.
    fn write_sockaddr(addr: SocketAddr, storage: &mut libc::sockaddr_storage) -> libc::socklen_t {
        match addr {
            SocketAddr::V4(v4) => {
                let sin = libc::sockaddr_in {
                    sin_family: libc::AF_INET as libc::sa_family_t,
                    sin_port: v4.port().to_be(),
                    sin_addr: libc::in_addr {
                        s_addr: u32::from_ne_bytes(v4.ip().octets()),
                    },
                    sin_zero: [0; 8],
                };
                // SAFETY: `sockaddr_storage` is larger than and aligned for every sockaddr.
                unsafe { std::ptr::write((storage as *mut libc::sockaddr_storage).cast(), sin) };
                size_of::<libc::sockaddr_in>() as libc::socklen_t
            }
            SocketAddr::V6(v6) => {
                let sin6 = libc::sockaddr_in6 {
                    sin6_family: libc::AF_INET6 as libc::sa_family_t,
                    sin6_port: v6.port().to_be(),
                    sin6_flowinfo: v6.flowinfo().to_be(),
                    sin6_addr: libc::in6_addr {
                        s6_addr: v6.ip().octets(),
                    },
                    sin6_scope_id: v6.scope_id(),
                };
                // SAFETY: as above.
                unsafe { std::ptr::write((storage as *mut libc::sockaddr_storage).cast(), sin6) };
                size_of::<libc::sockaddr_in6>() as libc::socklen_t
            }
        }
    }

    /// Reads the address the kernel wrote into `storage`.
    fn read_sockaddr(storage: &libc::sockaddr_storage) -> io::Result<SocketAddr> {
        match i32::from(storage.ss_family) {
            libc::AF_INET => {
                // SAFETY: the family says the kernel wrote a `sockaddr_in`; storage is large
                // enough and aligned for it.
                let sin: libc::sockaddr_in =
                    unsafe { std::ptr::read((storage as *const libc::sockaddr_storage).cast()) };
                Ok(SocketAddr::V4(SocketAddrV4::new(
                    sin.sin_addr.s_addr.to_ne_bytes().into(),
                    u16::from_be(sin.sin_port),
                )))
            }
            libc::AF_INET6 => {
                // SAFETY: as above, for a `sockaddr_in6`.
                let sin6: libc::sockaddr_in6 =
                    unsafe { std::ptr::read((storage as *const libc::sockaddr_storage).cast()) };
                Ok(SocketAddr::V6(SocketAddrV6::new(
                    sin6.sin6_addr.s6_addr.into(),
                    u16::from_be(sin6.sin6_port),
                    u32::from_be(sin6.sin6_flowinfo),
                    sin6.sin6_scope_id,
                )))
            }
            family => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("datagram from an unknown address family {family}"),
            )),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn sockaddrs_round_trip_through_storage() {
            for addr in [
                SocketAddr::from(([127, 0, 0, 1], 7777)),
                SocketAddr::from(([10, 1, 2, 3], 1)),
                SocketAddr::V6(SocketAddrV6::new(
                    "fe80::1:2:3".parse().unwrap(),
                    65535,
                    0x12345,
                    7,
                )),
            ] {
                // SAFETY: all-zero bytes are a valid `sockaddr_storage`.
                let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
                let len = write_sockaddr(addr, &mut storage) as usize;
                let expected = if addr.is_ipv4() {
                    size_of::<libc::sockaddr_in>()
                } else {
                    size_of::<libc::sockaddr_in6>()
                };
                assert_eq!(len, expected);
                assert_eq!(read_sockaddr(&storage).unwrap(), addr);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    const LOCAL: ([u8; 4], u16) = ([127, 0, 0, 1], 0);

    /// The most readiness waits one helper makes before it gives up on a datagram (PLAT-28).
    /// A wait returns as soon as the socket is readable, so this counts wake-ups, never time.
    const MAX_WAITS: usize = 64;
    /// How long one readiness wait blocks before it returns `false`. It only stops a datagram
    /// that never comes hanging the test; a slow machine wakes on readiness well before it.
    const HANG_GUARD: Duration = Duration::from_secs(10);

    fn wait_for(udp: &PlatformUdp, buf: &mut [u8]) -> (usize, SocketAddr) {
        for _ in 0..MAX_WAITS {
            if let Some(got) = udp.recv_from(buf).unwrap() {
                return got;
            }
            // Readable or not (a timeout or an interrupted wait), the next pass tries again.
            udp.wait_readable(HANG_GUARD).unwrap();
        }
        panic!("datagram never arrived after {MAX_WAITS} readiness waits");
    }

    /// Polls `udp` until `want` datagrams have arrived, with either batched or portable calls.
    fn poll_all(udp: &PlatformUdp, want: usize, batched: bool) -> Vec<(Vec<u8>, SocketAddr)> {
        let mut bufs: Vec<DatagramBuf> = (0..want).map(|_| DatagramBuf::new(64)).collect();
        let mut got = Vec::new();
        for _ in 0..MAX_WAITS {
            let rest = &mut bufs[..want - got.len()];
            let n = if batched {
                udp.poll_datagrams(rest).unwrap()
            } else {
                udp.poll_one_by_one(rest).unwrap()
            };
            got.extend(rest[..n].iter().map(|b| (b.data().to_vec(), b.from())));
            if got.len() == want {
                return got;
            }
            udp.wait_readable(HANG_GUARD).unwrap();
        }
        panic!(
            "only {} of {want} datagrams arrived after {MAX_WAITS} readiness waits",
            got.len()
        );
    }

    fn numbered(count: usize) -> Vec<Vec<u8>> {
        (0..count)
            .map(|i| format!("datagram {i:03}").into_bytes())
            .collect()
    }

    /// An IPv6 loopback socket, or `None` on a machine without IPv6, where the test skips.
    /// `EUC_REQUIRE_IPV6=1` turns the skip into a failure, for machines that must run them.
    fn ipv6_loopback() -> Option<PlatformUdp> {
        let socket = open_udp(
            SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
            UdpOptions::default(),
        );
        match socket {
            Ok(socket) => Some(socket),
            Err(e) if std::env::var("EUC_REQUIRE_IPV6").as_deref() == Ok("1") => {
                panic!("EUC_REQUIRE_IPV6=1 but this machine has no IPv6 loopback: {e}")
            }
            Err(_) => {
                eprintln!("skipped: this machine has no IPv6 loopback");
                None
            }
        }
    }

    #[test]
    fn datagrams_cross_localhost_without_blocking() {
        let any = SocketAddr::from(LOCAL);
        let a = open_udp(any, UdpOptions::default()).unwrap();
        let b = open_udp(
            any,
            UdpOptions {
                ttl: Some(16),
                ..UdpOptions::default()
            },
        )
        .unwrap();
        let mut buf = [0u8; 64];
        assert_eq!(a.recv_from(&mut buf).unwrap(), None);
        assert!(a.send_to(b"ping", b.local_addr().unwrap()).unwrap());
        let got = wait_for(&b, &mut buf);
        assert_eq!(&buf[..got.0], b"ping");
        assert_eq!(got.1, a.local_addr().unwrap());
    }

    #[test]
    fn batched_round_trip_loopback() {
        let a = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let b = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let mut empty = [DatagramBuf::new(64), DatagramBuf::new(64)];
        assert_eq!(b.poll_datagrams(&mut empty).unwrap(), 0);
        let to = b.local_addr().unwrap();
        let payloads = numbered(64);
        let out: Vec<(SocketAddr, &[u8])> = payloads.iter().map(|p| (to, p.as_slice())).collect();
        assert_eq!(a.submit_datagrams(&out).unwrap(), 64);
        let got = poll_all(&b, 64, true);
        for (i, (data, from)) in got.iter().enumerate() {
            assert_eq!(data, &payloads[i], "datagram {i} out of order or changed");
            assert_eq!(*from, a.local_addr().unwrap());
        }
    }

    #[test]
    fn batches_longer_than_one_os_call_arrive_whole() {
        let a = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let b = open_udp(
            SocketAddr::from(LOCAL),
            UdpOptions {
                recv_buffer: Some(1 << 20),
                ..UdpOptions::default()
            },
        )
        .unwrap();
        let to = b.local_addr().unwrap();
        // 150 crosses the Linux batch of 64 twice.
        let payloads = numbered(150);
        let out: Vec<(SocketAddr, &[u8])> = payloads.iter().map(|p| (to, p.as_slice())).collect();
        let mut sent = 0;
        while sent < out.len() {
            sent += a.submit_datagrams(&out[sent..]).unwrap();
        }
        let got = poll_all(&b, 150, true);
        let data: Vec<Vec<u8>> = got.into_iter().map(|(d, _)| d).collect();
        assert_eq!(data, payloads);
    }

    #[test]
    fn falls_back_to_single_calls() {
        // The portable path that every OS but Linux uses, run here on any OS.
        let a = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let b = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let mut empty = [DatagramBuf::new(64)];
        assert_eq!(b.poll_one_by_one(&mut empty).unwrap(), 0);
        let to = b.local_addr().unwrap();
        let payloads = numbered(64);
        let out: Vec<(SocketAddr, &[u8])> = payloads.iter().map(|p| (to, p.as_slice())).collect();
        assert_eq!(a.submit_one_by_one(&out).unwrap(), 64);
        let got = poll_all(&b, 64, false);
        let data: Vec<Vec<u8>> = got.into_iter().map(|(d, _)| d).collect();
        assert_eq!(data, payloads);
    }

    #[test]
    fn an_unsendable_datagram_stops_the_batch_at_its_index() {
        let a = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let b = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let to = b.local_addr().unwrap();
        // Larger than any UDP datagram can be.
        let huge = vec![0u8; 70_000];
        let out: [(SocketAddr, &[u8]); 4] =
            [(to, b"zero"), (to, b"one"), (to, &huge), (to, b"three")];
        for batched in [true, false] {
            let submit = |out: &[(SocketAddr, &[u8])]| {
                if batched {
                    a.submit_datagrams(out)
                } else {
                    a.submit_one_by_one(out)
                }
            };
            assert_eq!(submit(&out).unwrap(), 2, "batched {batched}");
            assert!(submit(&out[2..]).is_err(), "batched {batched}");
            assert_eq!(submit(&out[3..]).unwrap(), 1, "batched {batched}");
            let got = poll_all(&b, 3, batched);
            let data: Vec<&[u8]> = got.iter().map(|(d, _)| d.as_slice()).collect();
            assert_eq!(data, [&b"zero"[..], b"one", b"three"]);
        }
    }

    #[test]
    fn long_datagrams_are_truncated_to_the_slot() {
        let a = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let b = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let to = b.local_addr().unwrap();
        for batched in [true, false] {
            let out: [(SocketAddr, &[u8]); 2] = [(to, &[7u8; 100]), (to, &[8u8; 10])];
            assert_eq!(a.submit_datagrams(&out).unwrap(), 2);
            let mut bufs = [DatagramBuf::new(10), DatagramBuf::new(10)];
            let mut filled = 0;
            for _ in 0..MAX_WAITS {
                let rest = &mut bufs[filled..];
                filled += if batched {
                    b.poll_datagrams(rest).unwrap()
                } else {
                    b.poll_one_by_one(rest).unwrap()
                };
                if filled == 2 {
                    break;
                }
                b.wait_readable(HANG_GUARD).unwrap();
            }
            assert_eq!(filled, 2, "datagrams never arrived, batched {batched}");
            assert_eq!(bufs[0].data(), &[7u8; 10], "batched {batched}");
            assert!(bufs[0].truncated(), "batched {batched}");
            assert_eq!(bufs[1].data(), &[8u8; 10], "batched {batched}");
            assert!(
                !bufs[1].truncated(),
                "an exact fit is whole, batched {batched}"
            );
            assert_eq!(bufs[0].capacity(), 10);
        }
        // The single call truncates the same way instead of failing.
        assert!(a.send_to(&[9u8; 100], to).unwrap());
        let mut buf = [0u8; 10];
        let (n, _) = wait_for(&b, &mut buf);
        assert_eq!(&buf[..n], &[9u8; 10]);
    }

    #[test]
    fn options_reach_the_socket() {
        let udp = open_udp(
            SocketAddr::from(LOCAL),
            UdpOptions {
                send_buffer: Some(256 * 1024),
                recv_buffer: Some(256 * 1024),
                dscp: Some(46),
                ..UdpOptions::default()
            },
        )
        .unwrap();
        let sock = socket2::SockRef::from(&udp.socket);
        // The OS may round sizes up or cap them; it never ignores them entirely.
        assert!(sock.send_buffer_size().unwrap() > 0);
        assert!(sock.recv_buffer_size().unwrap() > 0);
        #[cfg(target_os = "linux")]
        {
            // Linux reports double the request, up to `net.core.rmem_max`.
            let default = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
            let default = socket2::SockRef::from(&default.socket);
            let small = open_udp(
                SocketAddr::from(LOCAL),
                UdpOptions {
                    recv_buffer: Some(4096),
                    ..UdpOptions::default()
                },
            )
            .unwrap();
            let small = socket2::SockRef::from(&small.socket);
            assert_eq!(small.recv_buffer_size().unwrap(), 8192);
            assert_ne!(
                small.recv_buffer_size().unwrap(),
                default.recv_buffer_size().unwrap()
            );
            assert_eq!(sock.tos_v4().unwrap(), 46 << 2);
        }
    }

    #[test]
    fn bad_options_are_refused() {
        let v4 = SocketAddr::from(LOCAL);
        let dual = UdpOptions {
            dual_stack: true,
            ..UdpOptions::default()
        };
        let err = open_udp(v4, dual).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let dscp = UdpOptions {
            dscp: Some(64),
            ..UdpOptions::default()
        };
        assert_eq!(
            open_udp(v4, dscp).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn dual_stack_sockets_talk_to_ipv4_peers_by_ipv4_address() {
        let Some(probe) = ipv6_loopback() else {
            return;
        };
        drop(probe);
        let server = open_udp(
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
            UdpOptions {
                dual_stack: true,
                dscp: Some(46),
                ..UdpOptions::default()
            },
        )
        .unwrap();
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            // Both families carry the mark: IPv6 from the traffic class, IPv4 from `IP_TOS`.
            let sock = socket2::SockRef::from(&server.socket);
            assert_eq!(sock.tclass_v6().unwrap(), 46 << 2);
            assert_eq!(sock.tos_v4().unwrap(), 46 << 2);
        }
        let port = server.local_addr().unwrap().port();
        let client = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        assert_eq!(
            client
                .submit_datagrams(&[(SocketAddr::from(([127, 0, 0, 1], port)), b"hello")])
                .unwrap(),
            1
        );
        let got = poll_all(&server, 1, true);
        assert_eq!(got[0].0, b"hello");
        // Reported as the IPv4 address, not `::ffff:127.0.0.1`.
        assert_eq!(got[0].1, client.local_addr().unwrap());
        // And answered at that IPv4 address, batched and single.
        assert_eq!(
            server.submit_datagrams(&[(got[0].1, b"batched")]).unwrap(),
            1
        );
        assert!(server.send_to(b"single", got[0].1).unwrap());
        let replies = poll_all(&client, 2, true);
        assert_eq!(replies[0].0, b"batched");
        assert_eq!(replies[1].0, b"single");
        assert_eq!(replies[0].1.port(), port);
    }

    #[test]
    fn ipv6_only_sockets_refuse_ipv4_peers() {
        let Some(v6) = ipv6_loopback() else {
            return;
        };
        let v4 = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        // Without dual stack an IPv4 destination cannot leave an IPv6 socket, on every OS.
        assert!(v6
            .submit_datagrams(&[(v4.local_addr().unwrap(), b"x")])
            .is_err());
    }

    #[test]
    fn wait_readable_wakes_for_a_datagram_and_times_out_without_one() {
        let a = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let b = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        assert!(!b.wait_readable(Duration::from_micros(10)).unwrap());
        assert!(!b.wait_readable(Duration::ZERO).unwrap());
        let to = b.local_addr().unwrap();
        let sender = std::thread::spawn(move || {
            std::thread::yield_now();
            assert!(a.send_to(b"wake", to).unwrap());
        });
        // Blocks until the datagram arrives; the long timeout only stops a broken wait hanging.
        assert!(b.wait_readable(Duration::from_secs(60)).unwrap());
        sender.join().unwrap();
        // Waiting does not consume the datagram.
        assert!(b.wait_readable(Duration::ZERO).unwrap());
        let mut buf = [0u8; 16];
        let (n, _) = wait_for(&b, &mut buf);
        assert_eq!(&buf[..n], b"wake");
        assert!(!b.wait_readable(Duration::ZERO).unwrap());
    }

    #[test]
    fn buffer_sizes_report_what_the_os_kept() {
        let udp = open_udp(
            SocketAddr::from(LOCAL),
            UdpOptions {
                send_buffer: Some(128 * 1024),
                recv_buffer: Some(128 * 1024),
                ..UdpOptions::default()
            },
        )
        .unwrap();
        let (send, recv) = udp.buffer_sizes().unwrap();
        assert!(send > 0 && recv > 0);
        let sock = socket2::SockRef::from(&udp.socket);
        assert_eq!(send, sock.send_buffer_size().unwrap());
        assert_eq!(recv, sock.recv_buffer_size().unwrap());
    }

    /// TRAN-27: Linux and Android report twice the buffer they grant; the granted sizes are
    /// comparable with the request.
    #[test]
    fn granted_buffer_sizes_are_comparable_with_the_request() {
        let udp = open_udp(
            SocketAddr::from(LOCAL),
            UdpOptions {
                send_buffer: Some(64 * 1024),
                recv_buffer: Some(64 * 1024),
                ..UdpOptions::default()
            },
        )
        .unwrap();
        let kept = udp.buffer_sizes().unwrap();
        let granted = udp.granted_buffer_sizes().unwrap();
        if cfg!(any(target_os = "linux", target_os = "android")) {
            assert_eq!(granted, (kept.0 / 2, kept.1 / 2));
            // 64 KB is under every Linux default cap, so it is granted exactly.
            assert_eq!(granted, (64 * 1024, 64 * 1024));
        } else {
            assert_eq!(granted, kept);
        }
        assert_eq!(
            super::granted(8 << 20),
            if cfg!(any(target_os = "linux", target_os = "android")) {
                4 << 20
            } else {
                8 << 20
            }
        );
    }

    /// TRAN-27: the kernel's 32-bit count widens past its wrap.
    #[test]
    fn the_drop_count_widens_across_a_wrap() {
        let mut widened = 0u64;
        for raw in [5u32, 5, 2_000_000_000, 4_000_000_000, u32::MAX, 3, 10] {
            widened = super::widen(widened, raw);
        }
        assert_eq!(widened, (1u64 << 32) + 10);
        assert_eq!(super::widen(0, 0), 0);
        // A stale read, one behind a newer reader's store, keeps the newer count.
        let prev = (7u64 << 32) + 100;
        assert_eq!(super::widen(prev, 99), prev);
        // Just past the guard: a step of exactly 2^31 is stale.
        assert_eq!(super::widen(prev, 100 + (1 << 31)), prev);
        // Just inside it: a step of 2^31 - 1 is a real wrap forward.
        let raw = 100u32.wrapping_add((1 << 31) - 1);
        assert_eq!(super::widen(prev, raw), prev + (1u64 << 31) - 1);
        let wrapping = (7u64 << 32) + u64::from(u32::MAX - 5);
        assert_eq!(super::widen(wrapping, 4), (8u64 << 32) + 4);
    }

    /// TRAN-27 (F1 of the PR review): two threads reading the count while a flood fills the
    /// buffer each see it only rise, and it ends at most what was sent.
    #[test]
    fn concurrent_readers_never_corrupt_the_drop_count() {
        let small = UdpOptions {
            recv_buffer: Some(8 * 1024),
            ..UdpOptions::default()
        };
        let rx = std::sync::Arc::new(open_udp(SocketAddr::from(LOCAL), small).unwrap());
        if rx.os_dropped().is_none() {
            return;
        }
        let tx = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let to = rx.local_addr().unwrap();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let readers: Vec<_> = (0..2)
            .map(|_| {
                let (rx, done) = (rx.clone(), done.clone());
                std::thread::spawn(move || {
                    let mut last = 0u64;
                    let mut reads = 0u64;
                    while !done.load(Ordering::Relaxed) || reads == 0 {
                        let now = rx.os_dropped().unwrap();
                        assert!(now >= last, "the count went back from {last} to {now}");
                        last = now;
                        reads += 1;
                    }
                    last
                })
            })
            .collect();
        let mut sent = 0u64;
        for i in 0..50_000u32 {
            if tx.send_to(&i.to_le_bytes(), to).unwrap() {
                sent += 1;
            }
        }
        done.store(true, Ordering::Relaxed);
        for reader in readers {
            assert!(reader.join().unwrap() <= sent);
        }
        let last = rx.os_dropped().unwrap();
        assert!(last > 0 && last <= sent, "{last} of {sent}");
    }

    /// TRAN-27: `SO_MEMINFO`'s array is read only as far as the kernel filled it.
    #[test]
    fn meminfo_is_read_only_when_the_kernel_filled_the_drop_count() {
        let mut values = [0u32; meminfo::VARS];
        values[meminfo::DROPS] = 1991;
        values[meminfo::RMEM_ALLOC] = 8192;
        for len in [0, 4, 32] {
            assert_eq!(super::meminfo_from(&values, len), None, "{len} bytes");
        }
        assert_eq!(
            super::meminfo_from(&values, 36),
            Some(MemInfo {
                drops: 1991,
                queued_bytes: 8192
            })
        );
        assert_eq!(
            super::meminfo_from(&values, 40),
            None,
            "longer than the array"
        );
    }

    /// TRAN-27: a flood into a small buffer is counted exactly, before any read and after, as
    /// what was sent and not received. `None` off Linux and Android.
    #[test]
    fn kernel_drops_are_counted_per_socket_before_any_read() {
        let small = UdpOptions {
            recv_buffer: Some(8 * 1024),
            ..UdpOptions::default()
        };
        let rx = open_udp(SocketAddr::from(LOCAL), small).unwrap();
        let tx = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let to = rx.local_addr().unwrap();
        if !cfg!(any(target_os = "linux", target_os = "android")) {
            assert_eq!(rx.os_dropped(), None);
            assert_eq!(rx.os_queued_bytes(), None);
            return;
        }
        assert_eq!(rx.os_dropped(), Some(0));
        let mut sent = 0u64;
        for i in 0..2000u32 {
            if tx.send_to(&i.to_le_bytes(), to).unwrap() {
                sent += 1;
            }
        }
        // Loopback delivers in the send call, so the queue and the count are final now.
        let dropped = rx.os_dropped().unwrap();
        assert!(dropped > 0, "an 8 KB buffer cannot hold 2,000 datagrams");
        assert!(rx.os_queued_bytes().unwrap() > 0);
        let mut bufs: Vec<DatagramBuf> = (0..64).map(|_| DatagramBuf::new(64)).collect();
        let mut received = 0u64;
        loop {
            let n = rx.poll_datagrams(&mut bufs).unwrap();
            if n == 0 {
                break;
            }
            received += n as u64;
        }
        assert_eq!(rx.os_dropped(), Some(dropped), "reading drops nothing more");
        assert_eq!(dropped + received, sent);
        assert_eq!(rx.os_queued_bytes(), Some(0));
    }

    /// TRAN-27: tests may force a buffer past `rmem_max`, with `CAP_NET_ADMIN`; without it the
    /// call says so and nothing changes.
    #[cfg(feature = "test-net")]
    #[test]
    fn a_forced_buffer_is_granted_or_refused() {
        let udp = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let before = udp.granted_buffer_sizes().unwrap().1;
        match udp.force_recv_buffer(8 << 20) {
            Ok(()) => assert_eq!(udp.granted_buffer_sizes().unwrap().1, 8 << 20),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                println!("skipped: no CAP_NET_ADMIN ({e}); kept {before} bytes");
                assert_eq!(udp.granted_buffer_sizes().unwrap().1, before);
            }
            Err(e) if !cfg!(any(target_os = "linux", target_os = "android")) => {
                assert_eq!(e.kind(), io::ErrorKind::Unsupported)
            }
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn reuse_port_lets_a_group_share_one_port() {
        let first = UdpOptions {
            reuse_port: true,
            ..UdpOptions::default()
        };
        let opened = open_udp(SocketAddr::from(LOCAL), first);
        if !reuse_port_balances() {
            assert_eq!(opened.unwrap_err().kind(), io::ErrorKind::Unsupported);
            return;
        }
        let a = opened.unwrap();
        let addr = a.local_addr().unwrap();
        let b = open_udp(addr, first).unwrap();
        assert_eq!(b.local_addr().unwrap(), addr);
        // Without the option, the port is taken.
        assert!(open_udp(addr, UdpOptions::default()).is_err());
        // Every datagram from one peer lands on one socket of the group, in order.
        let peer = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        let payloads = numbered(32);
        let out: Vec<(SocketAddr, &[u8])> = payloads.iter().map(|p| (addr, p.as_slice())).collect();
        assert_eq!(peer.submit_datagrams(&out).unwrap(), 32);
        let mut got: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
        let mut bufs: Vec<DatagramBuf> = (0..32).map(|_| DatagramBuf::new(64)).collect();
        // A bounded wait, not a clock: loopback delivers inside the send.
        for _ in 0..1_000_000 {
            if got[0].len() + got[1].len() == 32 {
                break;
            }
            for (i, s) in [&a, &b].into_iter().enumerate() {
                let n = s.poll_datagrams(&mut bufs).unwrap();
                got[i].extend(bufs[..n].iter().map(|d| d.data().to_vec()));
            }
            std::thread::yield_now();
        }
        assert!(
            got[0].is_empty() || got[1].is_empty(),
            "one peer, one socket"
        );
        assert_eq!(got.concat(), payloads, "every datagram, in order");
    }

    /// TRAN-27 (C9): how many datagrams a receive buffer holds before the kernel drops, and the
    /// kernel's bytes per datagram (`SO_MEMINFO`'s receive allocation over the queue), for 48-byte
    /// flood datagrams and 100-byte inputs, at 1 to 16 MB granted. 1 to 4 MB are asked with
    /// SO_RCVBUF (skipped where `rmem_max` caps them); 8 and 16 MB are forced.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    #[ignore = "a benchmark"]
    fn bench_datagrams_per_buffer() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        let mb = 1usize << 20;
        let tx = open_udp(SocketAddr::from(LOCAL), UdpOptions::default()).unwrap();
        for (granted_mb, forced) in [(1, false), (2, false), (4, false), (8, true), (16, true)] {
            let want = granted_mb * mb;
            for payload in [48usize, 100] {
                let options = UdpOptions {
                    recv_buffer: (!forced).then_some(want),
                    ..UdpOptions::default()
                };
                let rx = open_udp(SocketAddr::from(LOCAL), options).unwrap();
                if forced && let Err(e) = rx.force_recv_buffer(want) {
                    println!("{granted_mb} MB forced: skipped ({e})");
                    continue;
                }
                let granted = rx.granted_buffer_sizes().unwrap().1;
                if granted != want {
                    println!("{granted_mb} MB asked: skipped, granted {granted} bytes (rmem_max)");
                    continue;
                }
                let to = rx.local_addr().unwrap();
                let data = vec![0u8; payload];
                let mut queued = 0u64;
                let bytes_at_full = loop {
                    let before = rx.os_queued_bytes().unwrap();
                    tx.send_to(&data, to).unwrap();
                    if rx.os_dropped().unwrap() > 0 {
                        break before;
                    }
                    queued += 1;
                    assert!(queued < 10_000_000);
                };
                println!(
                    "{granted_mb} MB granted ({}), {payload}-byte datagrams: {queued} queued before \
                     the first drop, {bytes_at_full} bytes allocated, {:.0} bytes a datagram",
                    if forced { "forced" } else { "SO_RCVBUF" },
                    bytes_at_full as f64 / queued.max(1) as f64
                );
            }
        }
    }
}
