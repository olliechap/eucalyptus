//! Datagram IO behind one trait: portable UDP sockets, batched server sockets on network IO
//! threads ([`crate::ServerUdpIo`]), an in-memory loopback network, and the conditioner wrapped
//! around any of them.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(not(target_arch = "wasm32"))]
use euc_platform::{open_udp, PlatformUdp, UdpOptions};

use crate::sim::{LinkSim, LinkStats, NetConditioner};
use crate::{IoBackend, NetInstant, TransportError};

/// What an endpoint's sockets are ([`crate::Endpoint::socket_info`]). Endpoint-wide: never
/// attributed to a connection, a ban or anti-cheat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketInfo {
    /// [`IoBackend::Portable`] or [`IoBackend::Batched`].
    pub backend: IoBackend,
    /// Network IO threads started; 0 when the endpoint's own thread receives.
    pub threads: usize,
    /// IO threads still running.
    pub threads_alive: usize,
    /// The send buffer the OS kept, in bytes (Linux doubles a request and caps it).
    pub send_buffer: usize,
    /// The receive buffer the OS kept, in bytes.
    pub recv_buffer: usize,
    /// The send buffer the OS granted, comparable with `net.socket_buffer_kb` (TRAN-27): Linux
    /// and Android report twice what they grant, and this is halved there.
    pub send_buffer_granted: usize,
    /// The receive buffer the OS granted, comparable with `net.socket_buffer_kb` (TRAN-27).
    pub recv_buffer_granted: usize,
    /// Datagrams the kernel dropped for these sockets since bind, summed (TRAN-27): a full
    /// receive buffer, UDP memory pressure or a bad checksum, counted before any IO thread or
    /// the endpoint sees them. `None` where the OS has no per-socket count (Windows, macOS and
    /// the BSDs), and `None` if any socket has none: never a sum that leaves sockets out. Per
    /// IO thread: `Endpoint::os_dropped_per_thread`. Cumulative, endpoint-wide and
    /// unauthenticated (any peer can raise it): never toward a connection, a ban or
    /// anti-cheat, and never a reason to change a buffer, thread or budget on its own.
    pub os_dropped: Option<u64>,
    /// Whether the sockets mark packets EF.
    pub dscp: bool,
    /// Preallocated `MAX_DATAGRAM` slots per IO thread, its receive batch and its inbox, sized
    /// from the connections it serves (TRAN-19); 0 when the endpoint's own thread receives. An IO
    /// thread's memory is this times 1,500 bytes.
    pub io_slots: usize,
    /// Datagrams received and dropped because an IO thread's inbox was full.
    pub io_dropped: u64,
    /// Datagrams an IO thread dropped because their source address sent past its budget
    /// (twice `net.recv_datagrams_per_s`, TRAN-17). Unauthenticated: never toward a ban or
    /// anti-cheat.
    pub io_source_drops: u64,
    /// Datagrams an IO thread dropped from sources with no confirmed connection because their
    /// IP (IPv6 by /64) sent past `net.io_unconfirmed_ip_per_s` (TRAN-18). Unauthenticated: never
    /// toward a ban or anti-cheat.
    pub io_unconfirmed_drops: u64,
    /// Datagrams an IO thread dropped from sources with no confirmed connection because the
    /// unconfirmed share of its inbox (a quarter) was full this epoch (TRAN-18).
    pub io_unconfirmed_cap_drops: u64,
    /// Datagrams received and dropped because they were longer than a slot.
    pub io_truncated: u64,
    /// Socket errors the IO threads met and waited out.
    pub io_errors: u64,
    /// Datagrams dropped on send: a full send buffer or an OS error.
    pub send_dropped: u64,
}

/// Where an endpoint's datagrams go. Calls never block.
pub trait DatagramIo: Send {
    /// Sends one datagram, or queues it. A queued datagram leaves by the next `pump`, or when
    /// `recv` returns `None`, at the latest. A full OS buffer drops it, as UDP does.
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError>;
    /// Receives one datagram into `buf` if one is due.
    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError>;
    /// Like [`Self::recv`], with the time the datagram was received (TRAN-15). The stamp is on
    /// the clock of the `now` passed in and never later than it: a backend with its own clock
    /// converts by age (its clock now, minus its stamp, subtracted from `now`, saturating). The
    /// default stamps `now`, which is right for a backend that reads during the poll.
    fn recv_stamped(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr, NetInstant)>, TransportError> {
        Ok(self.recv(now, buf)?.map(|(n, from)| (n, from, now)))
    }
    fn local_addr(&self) -> SocketAddr;
    /// Lets delayed and queued datagrams leave; the endpoint calls it on every poll and flush.
    fn pump(&mut self, _now: NetInstant) -> Result<(), TransportError> {
        Ok(())
    }
    /// Switches a conditioner's profile at runtime; false when this IO has none.
    fn set_conditioner(&mut self, _conditioner: &crate::NetConditioner) -> bool {
        false
    }

    /// The conditioner's counters, when one is in the path.
    fn link_stats(&self) -> Option<(LinkStats, LinkStats)> {
        None
    }

    /// The sockets under this IO, when it has real ones.
    fn socket_info(&self) -> Option<SocketInfo> {
        None
    }

    /// The kernel's drop count for each IO thread's socket, into `out` from the front (TRAN-27);
    /// returns how many it wrote. The portable backend writes one, for its socket; IO without
    /// sockets writes none. Allocates nothing.
    fn os_dropped_per_thread(&self, _out: &mut [Option<u64>]) -> usize {
        0
    }

    /// Test-only (TRAN-27): sets every socket's receive buffer to `bytes` past
    /// `net.core.rmem_max` with SO_RCVBUFFORCE, and returns the size granted. `Unsupported`
    /// for IO without sockets.
    #[cfg(feature = "test-net")]
    #[doc(hidden)]
    fn force_recv_buffer(&mut self, _bytes: usize) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    /// Datagrams received and waiting for `recv` in IO-thread inboxes. For load benches, which
    /// wait for a tick's datagrams before they time a poll.
    #[doc(hidden)]
    fn queued_datagrams(&self) -> usize {
        0
    }

    /// The remote addresses of a server's confirmed connections (`Connected` or
    /// `Disconnecting`), which an IO thread admits ahead of every other source (TRAN-18). The
    /// endpoint calls it whenever that set changes. Only the batched server backend uses it;
    /// it must never block the caller.
    fn set_confirmed(&mut self, _addrs: &mut dyn Iterator<Item = SocketAddr>) {}
}

impl<T: DatagramIo + ?Sized> DatagramIo for Box<T> {
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError> {
        (**self).send(now, to, data)
    }
    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        (**self).recv(now, buf)
    }
    fn recv_stamped(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr, NetInstant)>, TransportError> {
        (**self).recv_stamped(now, buf)
    }
    fn local_addr(&self) -> SocketAddr {
        (**self).local_addr()
    }
    fn pump(&mut self, now: NetInstant) -> Result<(), TransportError> {
        (**self).pump(now)
    }
    fn set_conditioner(&mut self, conditioner: &crate::NetConditioner) -> bool {
        (**self).set_conditioner(conditioner)
    }
    fn link_stats(&self) -> Option<(LinkStats, LinkStats)> {
        (**self).link_stats()
    }
    fn socket_info(&self) -> Option<SocketInfo> {
        (**self).socket_info()
    }
    fn os_dropped_per_thread(&self, out: &mut [Option<u64>]) -> usize {
        (**self).os_dropped_per_thread(out)
    }
    #[cfg(feature = "test-net")]
    fn force_recv_buffer(&mut self, bytes: usize) -> std::io::Result<usize> {
        (**self).force_recv_buffer(bytes)
    }
    fn queued_datagrams(&self) -> usize {
        (**self).queued_datagrams()
    }
    fn set_confirmed(&mut self, addrs: &mut dyn Iterator<Item = SocketAddr>) {
        (**self).set_confirmed(addrs);
    }
}

/// A non-blocking UDP socket (the portable backend). Native clients always use it; a browser
/// has no UDP (TRAN-34).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct UdpIo {
    socket: PlatformUdp,
    addr: SocketAddr,
    dscp: bool,
    /// The send and receive buffers the OS kept, and as granted, read once at bind.
    buffers: (usize, usize),
    granted: (usize, usize),
}

#[cfg(not(target_arch = "wasm32"))]
impl UdpIo {
    /// A socket with the OS's defaults.
    pub fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        Self::bind_with(addr, UdpOptions::default())
    }

    /// A socket with `options`.
    pub fn bind_with(addr: SocketAddr, options: UdpOptions) -> Result<Self, TransportError> {
        let socket = open_udp(addr, options)?;
        let addr = socket.local_addr()?;
        let buffers = socket.buffer_sizes()?;
        let granted = socket.granted_buffer_sizes()?;
        Ok(Self {
            socket,
            addr,
            dscp: options.dscp.is_some(),
            buffers,
            granted,
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DatagramIo for UdpIo {
    fn send(
        &mut self,
        _now: NetInstant,
        to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        self.socket.send_to(data, to)?;
        Ok(())
    }

    fn recv(
        &mut self,
        _now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        Ok(self.socket.recv_from(buf)?)
    }

    fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    fn socket_info(&self) -> Option<SocketInfo> {
        let (send_buffer, recv_buffer) = self.buffers;
        Some(SocketInfo {
            backend: IoBackend::Portable,
            threads: 0,
            threads_alive: 0,
            send_buffer,
            recv_buffer,
            send_buffer_granted: self.granted.0,
            recv_buffer_granted: self.granted.1,
            os_dropped: self.socket.os_dropped(),
            dscp: self.dscp,
            io_slots: 0,
            io_dropped: 0,
            io_source_drops: 0,
            io_unconfirmed_drops: 0,
            io_unconfirmed_cap_drops: 0,
            io_truncated: 0,
            io_errors: 0,
            send_dropped: 0,
        })
    }

    fn os_dropped_per_thread(&self, out: &mut [Option<u64>]) -> usize {
        match out.first_mut() {
            Some(slot) => {
                *slot = self.socket.os_dropped();
                1
            }
            None => 0,
        }
    }
}

type LoopbackInbox = VecDeque<(SocketAddr, Vec<u8>)>;

/// An in-memory network for Play in the studio and in-process tests. Datagrams to an address
/// with no socket vanish, as on a real network.
#[derive(Clone, Debug, Default)]
pub struct LoopbackNet {
    inner: Arc<Mutex<BTreeMap<SocketAddr, LoopbackInbox>>>,
}

/// The most datagrams one loopback socket queues before new ones are dropped.
const LOOPBACK_QUEUE: usize = 65_536;

impl LoopbackNet {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<SocketAddr, LoopbackInbox>> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A socket at `addr`. Fails if the address is taken.
    pub fn socket(&self, addr: SocketAddr) -> Result<LoopbackIo, TransportError> {
        let mut map = self.lock();
        if map.contains_key(&addr) {
            return Err(TransportError::Config(format!(
                "loopback address {addr} is taken"
            )));
        }
        map.insert(addr, VecDeque::new());
        Ok(LoopbackIo {
            net: self.clone(),
            addr,
        })
    }
}

/// One socket on a [`LoopbackNet`].
#[derive(Debug)]
pub struct LoopbackIo {
    net: LoopbackNet,
    addr: SocketAddr,
}

impl DatagramIo for LoopbackIo {
    fn send(
        &mut self,
        _now: NetInstant,
        to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        let mut map = self.net.lock();
        if let Some(inbox) = map.get_mut(&to)
            && inbox.len() < LOOPBACK_QUEUE
        {
            inbox.push_back((self.addr, data.to_vec()));
        }
        Ok(())
    }

    fn recv(
        &mut self,
        _now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        let mut map = self.net.lock();
        let Some((from, data)) = map.get_mut(&self.addr).and_then(VecDeque::pop_front) else {
            return Ok(None);
        };
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(Some((n, from)))
    }

    fn local_addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for LoopbackIo {
    fn drop(&mut self) {
        self.net.lock().remove(&self.addr);
    }
}

/// Runs a [`NetConditioner`] around another IO: sends go through the upstream link, receives
/// through the downstream link. Put it on the client side of a connection; a server sees the
/// same effect without one.
pub struct ConditionedIo<I: DatagramIo> {
    inner: I,
    up: LinkSim,
    down: LinkSim,
    scratch: Vec<u8>,
}

impl<I: DatagramIo> ConditionedIo<I> {
    pub fn new(inner: I, conditioner: &NetConditioner) -> Self {
        Self {
            inner,
            up: LinkSim::new(
                conditioner.upstream.clone(),
                conditioner.seed,
                "euc.transport.up",
            ),
            down: LinkSim::new(
                conditioner.downstream.clone(),
                conditioner.seed,
                "euc.transport.down",
            ),
            scratch: vec![0u8; 65_536],
        }
    }

    /// Switches profiles at runtime; datagrams in flight keep their schedule.
    pub fn set_conditioner(&mut self, conditioner: &NetConditioner) {
        self.up.set_model(conditioner.upstream.clone());
        self.down.set_model(conditioner.downstream.clone());
    }

    pub fn inner(&self) -> &I {
        &self.inner
    }
}

impl<I: DatagramIo> DatagramIo for ConditionedIo<I> {
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError> {
        let from = self.inner.local_addr();
        self.up.push(now, from, to, data);
        self.pump(now)
    }

    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        Ok(self.recv_stamped(now, buf)?.map(|(n, from, _)| (n, from)))
    }

    /// Stamps each datagram with the time the downstream link delivered it. Datagrams from the
    /// inner IO enter the link at the inner stamp (at most `now`), so over `LoopbackIo` every
    /// seeded trace is the one `recv` gave before TRAN-15. A conditioner stamps only the arrivals
    /// of the endpoint it wraps.
    fn recv_stamped(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr, NetInstant)>, TransportError> {
        while let Some((n, from, at)) = self.inner.recv_stamped(now, &mut self.scratch)? {
            let to = self.inner.local_addr();
            self.down.push(at.min(now), from, to, &self.scratch[..n]);
        }
        let Some((from, _, data, at)) = self.down.pop_due_at(now) else {
            return Ok(None);
        };
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(Some((n, from, at)))
    }

    fn local_addr(&self) -> SocketAddr {
        self.inner.local_addr()
    }

    fn pump(&mut self, now: NetInstant) -> Result<(), TransportError> {
        while let Some((_, to, data)) = self.up.pop_due(now) {
            self.inner.send(now, to, &data)?;
        }
        self.inner.pump(now)
    }

    fn set_conditioner(&mut self, conditioner: &crate::NetConditioner) -> bool {
        ConditionedIo::set_conditioner(self, conditioner);
        true
    }

    fn link_stats(&self) -> Option<(LinkStats, LinkStats)> {
        Some((self.up.stats(), self.down.stats()))
    }

    fn socket_info(&self) -> Option<SocketInfo> {
        self.inner.socket_info()
    }

    fn os_dropped_per_thread(&self, out: &mut [Option<u64>]) -> usize {
        self.inner.os_dropped_per_thread(out)
    }

    #[cfg(feature = "test-net")]
    fn force_recv_buffer(&mut self, bytes: usize) -> std::io::Result<usize> {
        self.inner.force_recv_buffer(bytes)
    }

    fn queued_datagrams(&self) -> usize {
        self.inner.queued_datagrams()
    }

    fn set_confirmed(&mut self, addrs: &mut dyn Iterator<Item = SocketAddr>) {
        self.inner.set_confirmed(addrs);
    }
}
