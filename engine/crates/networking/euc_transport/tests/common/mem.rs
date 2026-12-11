//! An in-memory network whose sockets allocate nothing per datagram (TRAN-11 review, R4): every
//! inbox is a ring of preallocated `MAX_DATAGRAM` slots, filled by copy on send and emptied by
//! copy on receive. `LoopbackNet` keeps a `Vec` per datagram, so benches and allocation tests
//! that must not count the IO use this instead.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_transport::wire::MAX_DATAGRAM;
use euc_transport::{
    ChannelId, ConnectionId, DatagramIo, Endpoint, EndpointDesc, NetInstant, TransportConfig,
    TransportError, TransportEvents,
};

use super::{addr, layout, server_key, token_for, PROTOCOL};

/// The datagram `MemWorld::message_for_datagram` sizes messages for, as the module spec's
/// per-datagram rows say.
pub const DATAGRAM: usize = 1200;
/// Datagrams each `MemNet` socket of a `MemWorld` holds.
pub const WORLD_SLOTS: usize = 4096;
const UNRELIABLE: ChannelId = ChannelId(0);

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

/// A browser session as a WebTransport gateway relays it (TRAN-35), over a [`MemIo`]: a relay
/// frame naming `player` in front of every datagram, written into a buffer made once.
pub struct MemRelayIo {
    inner: MemIo,
    player: SocketAddr,
    buf: Box<[u8]>,
}

impl DatagramIo for MemRelayIo {
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError> {
        let n = euc_transport::relay::write_relay_frame(self.player, &mut self.buf).unwrap();
        let Some(body) = self.buf.get_mut(n..n + data.len()) else {
            return Ok(());
        };
        body.copy_from_slice(data);
        self.inner.send(now, to, &self.buf[..n + data.len()])
    }

    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        self.inner.recv(now, buf)
    }

    fn local_addr(&self) -> SocketAddr {
        self.player
    }
}

impl Drop for MemIo {
    fn drop(&mut self) {
        let addr = self.addr;
        self.net.lock().retain(|i| i.addr != addr);
    }
}

/// A connected server and `clients` clients over [`MemNet`], which allocates nothing per
/// datagram, on a simulated clock. Congestion control is off and the send budgets are lifted,
/// so every queued message leaves at the next flush.
pub struct MemWorld {
    pub net: MemNet,
    pub server: Endpoint,
    pub clients: Vec<Endpoint>,
    /// Each client's connection, on the client.
    pub ids: Vec<ConnectionId>,
    /// Each client's connection, on the server, in client order.
    pub peers: Vec<ConnectionId>,
    pub now: NetInstant,
    pub ev: TransportEvents,
}

pub const SERVER: u16 = 40_000;

impl MemWorld {
    pub fn new(clients: usize) -> Self {
        Self::with_config(clients, |_| {})
    }

    /// [`MemWorld::new`] with the endpoints' config changed by `edit` first.
    pub fn with_config(clients: usize, edit: impl FnOnce(&mut TransportConfig)) -> Self {
        Self::build(clients, edit, false)
    }

    /// [`MemWorld::new`] with every client relayed by a WebTransport gateway on `127.0.0.1`,
    /// which the server trusts, each naming a player address of its own (TRAN-35).
    pub fn relayed(clients: usize) -> Self {
        Self::build(clients, |_| {}, true)
    }

    fn build(clients: usize, edit: impl FnOnce(&mut TransportConfig), relayed: bool) -> Self {
        let net = MemNet::new(WORLD_SLOTS);
        let mut config = TransportConfig {
            max_connections: clients as u32,
            cc_enabled: false,
            ..TransportConfig::default()
        };
        edit(&mut config);
        let server = Endpoint::new(
            EndpointDesc {
                config: config.clone(),
                trusted_gateways: if relayed {
                    vec![addr(SERVER).ip()]
                } else {
                    Vec::new()
                },
                ..EndpointDesc::server(PROTOCOL, layout(), server_key())
            },
            Box::new(net.socket(addr(SERVER))),
        )
        .unwrap();
        let start = NetInstant::from_secs(1_000);
        let mut world = Self {
            net,
            server,
            clients: Vec::new(),
            ids: Vec::new(),
            peers: Vec::new(),
            now: start,
            ev: TransportEvents::default(),
        };
        for i in 0..clients {
            let socket = world.net.socket(addr(41_000 + i as u16));
            let io: Box<dyn DatagramIo> = if relayed {
                Box::new(MemRelayIo {
                    inner: socket,
                    player: SocketAddr::from(([203, 0, 113, i as u8 + 1], 50_000)),
                    buf: vec![0u8; MAX_DATAGRAM + euc_transport::relay::MAX_RELAY_FRAME]
                        .into_boxed_slice(),
                })
            } else {
                Box::new(socket)
            };
            let mut client = Endpoint::new(
                EndpointDesc {
                    config: config.clone(),
                    ..EndpointDesc::client(PROTOCOL, layout())
                },
                io,
            )
            .unwrap();
            let id = client
                .connect(
                    start,
                    token_for(i as u64 + 1, addr(SERVER), start.as_secs(), 30),
                )
                .unwrap();
            world.clients.push(client);
            world.ids.push(id);
        }
        // Handshakes from one address are rate limited, so step until all are connected.
        let mut steps = 0;
        while !world
            .clients
            .iter()
            .zip(&world.ids)
            .all(|(c, id)| c.connection(*id).is_some_and(|c| c.is_connected()))
        {
            steps += 1;
            assert!(steps < 100_000, "the clients did not connect");
            world.now = world.now.add_millis(10);
            world.exchange();
        }
        for client in 0..clients {
            let id = world
                .server
                .connections()
                .find(|c| c.client_id() == euc_transport::ClientId(client as u64 + 1))
                .map(|c| c.id())
                .unwrap();
            world.peers.push(id);
            world
                .server
                .connection_mut(id)
                .unwrap()
                .set_send_budget(u32::MAX);
            let cid = world.ids[client];
            world.clients[client]
                .connection_mut(cid)
                .unwrap()
                .set_send_budget(u32::MAX);
        }
        world
    }

    /// One untimed round: clients flush, the server polls and flushes, clients poll.
    pub fn exchange(&mut self) {
        let now = self.now;
        for c in &mut self.clients {
            c.flush(now).unwrap();
        }
        self.server.poll(now, &mut self.ev).unwrap();
        self.server.flush(now).unwrap();
        for c in &mut self.clients {
            c.poll(now, &mut self.ev).unwrap();
        }
    }

    /// The unreliable message size two of which fill one `DATAGRAM`-byte datagram from the
    /// server, found by sending a pair and reading the length. (One message alone cannot: an
    /// unreliable message is sized for `net.mtu_floor` with room for the IP and UDP headers.)
    pub fn message_for_datagram(&mut self) -> usize {
        let probe = 500;
        let at = addr(41_000);
        self.net.discard(at);
        self.now = self.now.add_micros(100);
        let peer = self.peers[0];
        self.server
            .connection_mut(peer)
            .unwrap()
            .send(UNRELIABLE, &vec![1u8; probe])
            .unwrap();
        self.server
            .connection_mut(peer)
            .unwrap()
            .send(UNRELIABLE, &vec![1u8; probe])
            .unwrap();
        self.server.flush(self.now).unwrap();
        let mut lengths = Vec::new();
        self.net.lengths(at, &mut lengths);
        let len = *lengths.iter().max().unwrap();
        self.net.discard(at);
        assert_eq!((DATAGRAM - len) % 2, 0);
        probe + (DATAGRAM - len) / 2
    }
}
