//! An in-memory network whose sockets allocate nothing per datagram (TRAN-11 review, R4): every
//! inbox is a ring of preallocated `MAX_DATAGRAM` slots, filled by copy on send and emptied by
//! copy on receive. `LoopbackNet` keeps a `Vec` per datagram, so benches and allocation tests
//! that must not count the IO use this instead.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_transport::wire::MAX_DATAGRAM;
use euc_transport::{DatagramIo, NetInstant, TransportError};

struct Inbox {
    addr: SocketAddr,
    slots: Box<[[u8; MAX_DATAGRAM]]>,
    meta: Box<[(usize, SocketAddr)]>,
    head: usize,
    len: usize,
    dropped: u64,
}

/// A network of fixed-capacity sockets. Clones share it.
#[derive(Clone)]
pub struct MemNet {
    inner: Arc<Mutex<Vec<Inbox>>>,
    capacity: usize,
}

impl MemNet {
    /// A network whose sockets each hold up to `capacity` datagrams; more are dropped.
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::default(),
            capacity,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Inbox>> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn socket(&self, addr: SocketAddr) -> MemIo {
        let mut map = self.lock();
        assert!(map.iter().all(|i| i.addr != addr), "{addr} is taken");
        map.push(Inbox {
            addr,
            slots: vec![[0u8; MAX_DATAGRAM]; self.capacity].into_boxed_slice(),
            meta: vec![(0, addr); self.capacity].into_boxed_slice(),
            head: 0,
            len: 0,
            dropped: 0,
        });
        MemIo {
            net: self.clone(),
            addr,
        }
    }

    /// Datagrams waiting at `addr`.
    pub fn queued(&self, addr: SocketAddr) -> usize {
        self.lock()
            .iter()
            .find(|i| i.addr == addr)
            .map_or(0, |i| i.len)
    }

    /// Datagrams dropped at `addr` because its ring was full.
    pub fn dropped(&self, addr: SocketAddr) -> u64 {
        self.lock()
            .iter()
            .find(|i| i.addr == addr)
            .map_or(0, |i| i.dropped)
    }

    /// The lengths of the datagrams waiting at `addr`, oldest first, into `out`.
    pub fn lengths(&self, addr: SocketAddr, out: &mut Vec<usize>) {
        out.clear();
        if let Some(i) = self.lock().iter().find(|i| i.addr == addr) {
            out.extend((0..i.len).map(|k| i.meta[(i.head + k) % i.slots.len()].0));
        }
    }

    /// Empties the socket at `addr` without delivering anything.
    pub fn discard(&self, addr: SocketAddr) {
        if let Some(i) = self.lock().iter_mut().find(|i| i.addr == addr) {
            i.head = 0;
            i.len = 0;
        }
    }
}

/// One socket on a [`MemNet`].
pub struct MemIo {
    net: MemNet,
    addr: SocketAddr,
}

impl DatagramIo for MemIo {
    fn send(
        &mut self,
        _now: NetInstant,
        to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        let from = self.addr;
        let mut map = self.net.lock();
        if let Some(i) = map.iter_mut().find(|i| i.addr == to) {
            let cap = i.slots.len();
            if i.len == cap || data.len() > MAX_DATAGRAM {
                i.dropped += 1;
            } else {
                let at = (i.head + i.len) % cap;
                i.slots[at][..data.len()].copy_from_slice(data);
                i.meta[at] = (data.len(), from);
                i.len += 1;
            }
        }
        Ok(())
    }

    fn recv(
        &mut self,
        _now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        let addr = self.addr;
        let mut map = self.net.lock();
        let Some(i) = map.iter_mut().find(|i| i.addr == addr) else {
            return Ok(None);
        };
        if i.len == 0 {
            return Ok(None);
        }
        let (len, from) = i.meta[i.head];
        let n = len.min(buf.len());
        buf[..n].copy_from_slice(&i.slots[i.head][..n]);
        i.head = (i.head + 1) % i.slots.len();
        i.len -= 1;
        Ok(Some((n, from)))
    }

    fn local_addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for MemIo {
    fn drop(&mut self) {
        let addr = self.addr;
        self.net.lock().retain(|i| i.addr != addr);
    }
}
