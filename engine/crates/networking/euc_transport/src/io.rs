//! Datagram IO behind one trait: portable UDP sockets, an in-memory loopback network, and the
//! conditioner wrapped around either.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_platform::{open_udp, PlatformUdp, UdpOptions};

use crate::sim::{LinkSim, LinkStats, NetConditioner};
use crate::{NetInstant, TransportError};

/// Where an endpoint's datagrams go. Calls never block.
pub trait DatagramIo: Send {
    /// Sends one datagram. A full OS buffer drops it, as UDP does.
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError>;
    /// Receives one datagram into `buf` if one is due.
    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError>;
    fn local_addr(&self) -> SocketAddr;
    /// Lets delayed datagrams leave; the endpoint calls it on every poll and flush.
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
}

/// A non-blocking UDP socket (the portable backend).
#[derive(Debug)]
pub struct UdpIo {
    socket: PlatformUdp,
    addr: SocketAddr,
}

impl UdpIo {
    pub fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        let socket = open_udp(addr, UdpOptions::default())?;
        let addr = socket.local_addr()?;
        Ok(Self { socket, addr })
    }
}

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
}

type Inbox = VecDeque<(SocketAddr, Vec<u8>)>;

/// An in-memory network for Play in the studio and in-process tests. Datagrams to an address
/// with no socket vanish, as on a real network.
#[derive(Clone, Debug, Default)]
pub struct LoopbackNet {
    inner: Arc<Mutex<BTreeMap<SocketAddr, Inbox>>>,
}

/// The most datagrams one loopback socket queues before new ones are dropped.
const LOOPBACK_QUEUE: usize = 65_536;

impl LoopbackNet {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<SocketAddr, Inbox>> {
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
        while let Some((n, from)) = self.inner.recv(now, &mut self.scratch)? {
            let to = self.inner.local_addr();
            self.down.push(now, from, to, &self.scratch[..n]);
        }
        let Some((from, _, data)) = self.down.pop_due(now) else {
            return Ok(None);
        };
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(Some((n, from)))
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
}
