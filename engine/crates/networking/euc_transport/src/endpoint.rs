//! The endpoint: one per process role. It owns the IO, the connection table and the handshake.
//!
//! Handshake (netcode.io style, with a stateless cookie):
//!
//! 1. The client sends `ConnectionRequest` with its token's sealed private part, padded to
//!    1,200 bytes.
//! 2. The server opens the token, checks expiry, protocol and its own address, and answers
//!    `Challenge` with a cookie sealed under a key only it holds. It keeps no state.
//! 3. The client echoes the cookie in `ChallengeResponse`, with its channel layout hash sealed
//!    under the token's client-to-server key.
//! 4. The server opens the cookie (which carries the traffic keys), checks the response, the
//!    single-use token cache and its capacity, allocates a slot and sends `Connected`.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use euc_diagnostics::{MetricRegistry, Metrics};
use euc_reflect::settings::{SessionValues, SettingValue};

use crate::channel::ChannelLayout;
use crate::config::TransportConfig;
use crate::connection::{
    response_ack_off, Connection, ConnectionId, ConnectionInit, ConnectionState, DisconnectReason,
    Keys, MessageId, ReceivedMessage, MAX_PACKETS_PER_FLUSH,
};
use crate::crypto::{xopen, xseal, Direction, Key, PacketKey, TAG_BYTES};
use crate::limiter::SourceLimiter;
// The TRAN-14 tests below name these, as they did before the limiter moved (ONLN-15).
#[cfg(not(target_arch = "wasm32"))]
use crate::io::UdpIo;
use crate::io::{ConditionedIo, DatagramIo, LoopbackNet, SocketInfo};
use crate::metrics::{self, TRANSPORT_METRICS};
use crate::packet_log::{PacketLogDump, CLOSED_LOGS_KEPT, PACKET_LOG_WINDOW_US};
use crate::pool::FreeList;
#[cfg(not(target_arch = "wasm32"))]
use crate::server_io::ServerUdpIo;
use crate::sim::NetConditioner;
use crate::token::{
    open_private, token_id, ClientId, ConnectToken, Cursor, PrivateToken, PRIVATE_TOKEN_BYTES,
    USER_DATA_BYTES,
};
use crate::used_tokens::UsedTokens;
use crate::wire::{
    binding, is_mnp_first_byte, Header, PacketType, BINDING_BYTES, FLAG_PROBE, HEADER_BYTES,
    MAX_DATAGRAM, REQUEST_BYTES, WIRE_REVISION,
};
#[cfg(test)]
use crate::{crypto::keyed_hash64, limiter::limiter_source};
use crate::{NetInstant, TransportError};

/// Which side of connections an endpoint is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointRole {
    Client,
    Server,
}

/// Keys an endpoint uses. Non-exhaustive, so a struct literal in another crate cannot break when
/// the `tools` feature adds `insecure_dev`: start from `CryptoConfig::default()` and set fields.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct CryptoConfig {
    /// Server: the key shared with online services that opens connect tokens.
    pub token_key: Option<Key>,
    /// Server: the key that seals challenge cookies. `None` draws a random one.
    pub cookie_key: Option<Key>,
    /// Server: also accept insecure dev tokens, sealed with the well-known dev key
    /// ([`crate::TokenMinter::insecure_dev`]). Only builds with the `tools` feature have this
    /// field, and only the code that builds the endpoint sets it: transport never reads it from
    /// settings, so no saved value, remote config, player or agent can turn it on.
    #[cfg(feature = "tools")]
    pub insecure_dev: bool,
}

/// How to make an endpoint.
#[derive(Clone, Debug)]
pub struct EndpointDesc {
    pub role: EndpointRole,
    /// The game's protocol id; tokens and every packet's associated data carry it, so
    /// mismatched builds fail authentication instead of misparsing.
    pub protocol_id: u64,
    /// Declared once; identical on both ends.
    pub channels: ChannelLayout,
    pub config: TransportConfig,
    pub crypto: CryptoConfig,
    /// A conditioner on this endpoint's IO. `None` falls back to `config.conditioner`.
    pub conditioner: Option<NetConditioner>,
    /// Server: opaque to transport, sent to clients in `Connected` (a tick rate, for example).
    pub server_info: u64,
    /// Server: the addresses tokens must name. Empty means the bound address.
    pub public_addrs: Vec<SocketAddr>,
    /// Server: the WebTransport gateways whose relay frames this server reads (TRAN-35,
    /// `net.trusted_gateways`), by source IP. Loopback addresses only: any other entry refuses
    /// to start the endpoint ([`crate::relay::trusted_gateway_list`]). Empty, the default, reads
    /// none, and a frame is then a foreign datagram. From a listed address every datagram must
    /// be a frame, so a direct client on a listed address cannot connect; on Linux, give the
    /// gateway an address of its own, such as `127.0.0.13`.
    pub trusted_gateways: Vec<IpAddr>,
}

impl EndpointDesc {
    pub fn client(protocol_id: u64, channels: ChannelLayout) -> Self {
        Self {
            role: EndpointRole::Client,
            protocol_id,
            channels,
            config: TransportConfig::default(),
            crypto: CryptoConfig::default(),
            conditioner: None,
            server_info: 0,
            public_addrs: Vec::new(),
            trusted_gateways: Vec::new(),
        }
    }

    pub fn server(protocol_id: u64, channels: ChannelLayout, token_key: Key) -> Self {
        Self {
            role: EndpointRole::Server,
            crypto: CryptoConfig {
                token_key: Some(token_key),
                ..CryptoConfig::default()
            },
            ..Self::client(protocol_id, channels)
        }
    }

    /// Applies a running session's values to this endpoint: the session builder's step, after the
    /// game's resolved settings are in [`Self::config`] (TRAN-29).
    ///
    /// `net.trusted_gateways` sets [`Self::trusted_gateways`] on a server, in every build
    /// (TRAN-41): a value that does not parse, or names an address that is not loopback, is an
    /// error naming the setting, so the server refuses to start. An empty or absent value leaves
    /// the field as the game set it. A client endpoint ignores the value.
    ///
    /// `net.allow_insecure` turns on [`CryptoConfig::insecure_dev`] on a server, and only in a
    /// build with the `tools` feature; any other build ignores it. Both are read here, from the
    /// session's own values, and never from resolved settings: a saved value, a project, remote
    /// config or a player cannot reach a [`SessionValues`], which only Play, `session_open`, a
    /// test or a server's launch arguments make, each checked against the catalogue.
    pub fn apply_session(&mut self, session: &SessionValues) -> Result<(), TransportError> {
        if self.role == EndpointRole::Server
            && let Some(value) = session.get(crate::relay::TRUSTED_GATEWAYS_KEY)
        {
            let SettingValue::Text(text) = value else {
                return Err(TransportError::Config(format!(
                    "{}: {value:?} is not text",
                    crate::relay::TRUSTED_GATEWAYS_KEY
                )));
            };
            let list = crate::relay::parse_trusted_gateways(text)?;
            if !list.is_empty() {
                self.trusted_gateways = list;
            }
        }
        #[cfg(feature = "tools")]
        if self.role == EndpointRole::Server
            && session.get(crate::config::ALLOW_INSECURE_KEY) == Some(&SettingValue::Bool(true))
        {
            self.crypto.insecure_dev = true;
        }
        Ok(())
    }
}

/// What one [`Endpoint::poll`] produced. Buffers are reused; `poll` clears them.
#[derive(Clone, Debug, Default)]
pub struct TransportEvents {
    pub connected: Vec<ConnectionId>,
    pub disconnected: Vec<(ConnectionId, DisconnectReason)>,
    pub messages: Vec<ReceivedMessage>,
    /// Messages every carrying packet of which was acked (replication's baselines).
    pub acked: Vec<(ConnectionId, MessageId)>,
    /// Unreliable or sequenced messages whose packet was lost or that were dropped unsent.
    pub lost: Vec<(ConnectionId, MessageId)>,
}

impl TransportEvents {
    pub fn clear(&mut self) {
        self.connected.clear();
        self.disconnected.clear();
        self.messages.clear();
        self.acked.clear();
        self.lost.clear();
    }
}

/// Endpoint-wide counters, including traffic that never reached a connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EndpointCounters {
    pub datagrams_received: u64,
    pub datagrams_sent: u64,
    pub bytes_received: u64,
    pub bytes_sent: u64,
    /// Datagrams that failed to parse or authenticate.
    pub malformed_packets: u64,
    /// Datagrams whose first byte is outside MNP's `0x80`–`0xBF` (QUIC, STUN, or noise), dropped
    /// before any parsing. They are not malformed, and never count toward rate limits or bans.
    pub foreign_datagrams: u64,
    pub rate_limited_drops: u64,
    /// Datagrams of connected peers dropped unopened over their receive budget
    /// (`net.recv_datagrams_per_s`, TRAN-17). Each also counts in that connection's
    /// `TransportStats::rate_limited_drops`. Unauthenticated evidence, since the datagrams are
    /// never opened: never toward a ban, and `Info`-only in anti-cheat.
    pub flood_drops: u64,
    pub banned_drops: u64,
    /// Tokens refused: expired, unopenable, for another server, or replayed.
    pub tokens_refused: u64,
    pub challenges_sent: u64,
    pub handshakes_denied: u64,
    /// Handshakes denied with `ServerFull` because the used-token cache was full of unexpired
    /// ids (TRAN-13). Also counted in `handshakes_denied`.
    pub token_cache_full: u64,
    /// Handshakes denied with `LayoutMismatch`: the client's channel layout or one of its named
    /// schemas differs (INPUT-09). Also counted in `handshakes_denied`.
    pub layout_mismatch: u64,
    pub connections_opened: u64,
    /// Relay frames from a trusted gateway passed on to the handshake or a connection
    /// (TRAN-35). Like `foreign_datagrams`, the `relay_*` counts never reach a connection's
    /// counters, a ban or anti-cheat.
    pub relay_frames: u64,
    /// Datagrams starting with the relay tag from a source not in `trusted_gateways`, counted
    /// only while the list is not empty. Also counted in `foreign_datagrams`.
    pub relay_untrusted: u64,
    /// Datagrams from a trusted gateway that were not a well-formed frame around an MNP
    /// datagram: another version or family, too few bytes, a peer no player can have, an
    /// unframed or empty datagram, or a frame inside a frame. Dropped.
    pub relay_malformed: u64,
    /// Relayed datagrams for a connection whose player address differs from the one it opened
    /// with, dropped before any decryption (TRAN-35). A gateway fault, never the player's.
    pub relay_peer_changed: u64,
}

const COOKIE_PLAIN: usize = 8 * 4 + 2 + 32 + 32 + USER_DATA_BYTES;
const COOKIE_BYTES: usize = 24 + COOKIE_PLAIN + TAG_BYTES;
const COOKIE_LIFETIME_S: u64 = 10;
const CONNECTED_BODY: usize = 4 + 8 + 2 + 8 + 2;
const LIMITER_BUCKETS: usize = 256;
const MAX_DATAGRAMS_PER_POLL: usize = 8192;
/// Outgoing datagram buffers per endpoint: one connection's flush, at most
/// [`MAX_PACKETS_PER_FLUSH`] packets and a probe, or three disconnect copies.
const SPARE_DATAGRAMS: usize = MAX_PACKETS_PER_FLUSH + 1;
/// Spare payload buffers per endpoint.
pub(crate) const SPARE_PAYLOADS: usize = 1024;
const SLOT_BITS: u32 = 14;
/// The largest id transport allocates: generation 1023 above the last slot.
const MAX_TRANSPORT_ID: u32 = (1023 << SLOT_BITS) | ((1 << SLOT_BITS) - 1);
// Local seats (BEH-10) never collide with a transport connection.
const _: () = assert!(MAX_TRANSPORT_ID < ConnectionId::LOCAL_SEAT_BASE);

struct ClientHandshake {
    token: ConnectToken,
    addr_index: usize,
    addr_started: NetInstant,
    last_sent: Option<NetInstant>,
    cookie: Option<Vec<u8>>,
    /// When the first `ChallengeResponse` for this challenge went out, and how many have
    /// (TRAN-24). `Connected` does not say which response it answers, so after more than one
    /// the sample from the first is an upper bound (`Connection::seed_rtt`), and from the last
    /// a lower one (J9).
    response_sent_at: Option<NetInstant>,
    response_last_at: Option<NetInstant>,
    responses_sent: u8,
}

/// One per process role: sockets or loopback, the connection table and the handshake.
pub struct Endpoint {
    role: EndpointRole,
    protocol_id: u64,
    /// [`WIRE_REVISION`]; tests set another to check that builds which disagree are refused.
    wire_revision: u16,
    layout: Arc<ChannelLayout>,
    config: Arc<TransportConfig>,
    token_key: Option<Key>,
    /// [`CryptoConfig::insecure_dev`].
    #[cfg(feature = "tools")]
    insecure_dev: bool,
    cookie_key: Key,
    cookie_prefix: [u8; 16],
    cookie_counter: u64,
    /// The limiter's key. The limiter holds its own copy; TRAN-14's tests read this one.
    #[cfg_attr(not(test), allow(dead_code))]
    limiter_key: Key,
    server_info: u64,
    public_addrs: Vec<SocketAddr>,
    trusted_gateways: Vec<IpAddr>,
    io: Box<dyn DatagramIo>,
    slots: Vec<Option<Connection>>,
    generations: Vec<u16>,
    free: Vec<usize>,
    active: usize,
    client: Option<ClientHandshake>,
    used_tokens: UsedTokens,
    /// The handshake limiter of connection requests, keyed by `limiter_key`.
    limiter: SourceLimiter,
    /// The handshake limiter of challenge responses, at the same rate (TRAN-53). Apart from the
    /// requests', so the clients still asking cannot keep out one that has its challenge.
    response_limiter: SourceLimiter,
    bans: Vec<(IpAddr, NetInstant)>,
    handshake_seq: u64,
    counters: EndpointCounters,
    pending_connected: Vec<ConnectionId>,
    pending_disconnected: Vec<(ConnectionId, DisconnectReason)>,
    recv_buf: Vec<u8>,
    /// The previous poll's `now` (TRAN-15): a datagram's stamp must lie in `[it, now]`.
    last_poll: Option<NetInstant>,
    out_buf: Vec<u8>,
    datagrams: Vec<Vec<u8>>,
    /// Reused outgoing datagram buffers (TRAN-12): [`SPARE_DATAGRAMS`] × `MAX_DATAGRAM`
    /// (7,500 B), enough for one connection's flush; connections flush one at a time.
    spare_datagrams: FreeList,
    /// Reused payload buffers for delivered messages (TRAN-12): at most [`SPARE_PAYLOADS`] ×
    /// `MAX_DATAGRAM` (1.5 MB); `poll` refills it from the events it is given.
    payloads: FreeList,
    /// Scratch for connections closed in `flush` and timed out in `poll`.
    closed: Vec<(ConnectionId, DisconnectReason)>,
    published: [u64; 16],
    closed_logs: VecDeque<PacketLogDump>,
    /// The confirmed set last given to the IO (TRAN-18), as a count and a sum of mixed
    /// connection ids: a connection's address never changes, so its id stands for it.
    confirmed_print: (usize, u64),
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("role", &self.role)
            .field("local_addr", &self.io.local_addr())
            .field("connections", &self.active)
            .finish_non_exhaustive()
    }
}

impl Endpoint {
    /// An endpoint over `io`. A conditioner from the description or from `net.conditioner`
    /// wraps the IO.
    pub fn new(desc: EndpointDesc, io: Box<dyn DatagramIo>) -> Result<Self, TransportError> {
        desc.config.io_backend.resolve(desc.role)?;
        let conditioner = match (&desc.conditioner, &desc.config.conditioner) {
            (Some(c), _) => Some(c.clone()),
            (None, Some(name)) => Some(NetConditioner::profile(name).ok_or_else(|| {
                TransportError::Config(format!("unknown conditioner profile {name:?}"))
            })?),
            (None, None) => None,
        };
        let io: Box<dyn DatagramIo> = match conditioner {
            Some(c) => Box::new(ConditionedIo::new(io, &c)),
            None => io,
        };
        if desc.role == EndpointRole::Server && desc.crypto.token_key.is_none() {
            return Err(TransportError::Config("a server needs a token key".into()));
        }
        let max = desc.config.max_connections.clamp(1, 10_000) as usize;
        let random =
            || Key::random().map_err(|_| TransportError::Config("no OS randomness".into()));
        let cookie_key = match desc.crypto.cookie_key {
            Some(k) => k,
            None => random()?,
        };
        let limiter_key = random()?;
        let (rate, burst) = (desc.config.handshakes_per_s, desc.config.handshake_burst);
        let limiter =
            |key| SourceLimiter::new(key, LIMITER_BUCKETS, f64::from(rate), f64::from(burst));
        let mut cookie_prefix = [0u8; 16];
        cookie_prefix.copy_from_slice(&random()?.0[..16]);
        let trusted_gateways = if desc.role == EndpointRole::Server {
            crate::relay::trusted_gateway_list(&desc.trusted_gateways)?
        } else {
            Vec::new()
        };
        let public_addrs = if desc.public_addrs.is_empty() {
            vec![io.local_addr()]
        } else {
            desc.public_addrs
        };
        let slots = if desc.role == EndpointRole::Server {
            max
        } else {
            1
        };
        Ok(Self {
            role: desc.role,
            protocol_id: desc.protocol_id,
            wire_revision: WIRE_REVISION,
            layout: Arc::new(desc.channels),
            config: Arc::new(desc.config),
            token_key: desc.crypto.token_key,
            #[cfg(feature = "tools")]
            insecure_dev: desc.crypto.insecure_dev,
            cookie_key,
            cookie_prefix,
            cookie_counter: 0,
            limiter_key,
            server_info: desc.server_info,
            public_addrs,
            trusted_gateways,
            io,
            slots: (0..slots).map(|_| None).collect(),
            generations: vec![0; slots],
            free: (0..slots).rev().collect(),
            active: 0,
            client: None,
            used_tokens: UsedTokens::new(),
            limiter: limiter(limiter_key),
            response_limiter: limiter(limiter_key),
            bans: Vec::new(),
            handshake_seq: 0,
            counters: EndpointCounters::default(),
            pending_connected: Vec::new(),
            pending_disconnected: Vec::new(),
            recv_buf: vec![0u8; MAX_DATAGRAM],
            last_poll: None,
            out_buf: Vec::with_capacity(MAX_DATAGRAM),
            datagrams: Vec::with_capacity(SPARE_DATAGRAMS),
            spare_datagrams: FreeList::filled(SPARE_DATAGRAMS, MAX_DATAGRAM),
            payloads: FreeList::new(SPARE_PAYLOADS, MAX_DATAGRAM),
            closed: Vec::new(),
            published: [0; 16],
            closed_logs: VecDeque::new(),
            confirmed_print: (0, 0),
        })
    }

    /// An endpoint on UDP bound to `addr` (port 0 picks one). A server's `net.io_backend` picks
    /// its IO: [`ServerUdpIo`] for batched (the default), with `net.io_threads`,
    /// `net.socket_buffer_kb` and `net.dscp`, or one [`UdpIo`] for portable. A client always
    /// binds one [`UdpIo`] with the OS's defaults.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bind_udp(desc: EndpointDesc, addr: SocketAddr) -> Result<Self, TransportError> {
        let io: Box<dyn DatagramIo> = match desc.config.io_backend.resolve(desc.role)? {
            crate::config::IoBackend::Batched => Box::new(ServerUdpIo::bind_with_gateways(
                addr,
                &desc.config,
                &desc.trusted_gateways,
            )?),
            _ => Box::new(UdpIo::bind(addr)?),
        };
        Self::new(desc, io)
    }

    /// The sockets under this endpoint: backend, IO threads, the buffer sizes the OS kept, whether
    /// DSCP is on, and datagrams dropped in the IO layer. `None` on loopback.
    pub fn socket_info(&self) -> Option<SocketInfo> {
        self.io.socket_info()
    }

    /// The kernel's drop count for each IO thread's socket, into `out` from the front, and how
    /// many it wrote (TRAN-27): one for the portable backend, none on loopback. `None` where
    /// the OS has no per-socket count. Endpoint-wide and unauthenticated, as
    /// [`SocketInfo::os_dropped`]. Allocates nothing.
    pub fn os_dropped_per_thread(&self, out: &mut [Option<u64>]) -> usize {
        self.io.os_dropped_per_thread(out)
    }

    /// Test-only (TRAN-27): forces every socket's receive buffer to `bytes` past
    /// `net.core.rmem_max` (SO_RCVBUFFORCE, which needs CAP_NET_ADMIN) and returns the size
    /// granted, which a bench must check equals `bytes`. Shipped code never does this.
    #[cfg(feature = "test-net")]
    #[doc(hidden)]
    pub fn force_recv_buffer(&mut self, bytes: usize) -> std::io::Result<usize> {
        self.io.force_recv_buffer(bytes)
    }

    /// Datagrams the IO threads have received that `poll` has not read yet. For load benches.
    #[doc(hidden)]
    pub fn queued_datagrams(&self) -> usize {
        self.io.queued_datagrams()
    }

    /// An endpoint on an in-memory loopback network.
    pub fn loopback(
        desc: EndpointDesc,
        net: &LoopbackNet,
        addr: SocketAddr,
    ) -> Result<Self, TransportError> {
        Self::new(desc, Box::new(net.socket(addr)?))
    }

    pub fn role(&self) -> EndpointRole {
        self.role
    }

    /// Makes this endpoint speak another wire revision, as a build that disagrees would.
    /// The endpoint's spare datagram and payload buffers.
    #[cfg(test)]
    pub(crate) fn free_lists(&mut self) -> (&mut FreeList, &mut FreeList) {
        (&mut self.spare_datagrams, &mut self.payloads)
    }

    #[cfg(test)]
    pub(crate) fn set_wire_revision(&mut self, wire_revision: u16) {
        self.wire_revision = wire_revision;
    }

    /// Gives this server a used-token cache with a smaller cap (TRAN-13 tests only).
    #[cfg(test)]
    pub(crate) fn set_used_token_cap(&mut self, cap: usize) {
        self.used_tokens = UsedTokens::with_test_cap(cap);
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.io.local_addr()
    }

    pub fn layout(&self) -> &ChannelLayout {
        &self.layout
    }

    pub fn config(&self) -> &TransportConfig {
        &self.config
    }

    pub fn counters(&self) -> EndpointCounters {
        self.counters
    }

    /// Switches the conditioner in this endpoint's path to `conditioner`; datagrams in flight
    /// keep their schedule. False when the endpoint has no conditioner.
    pub fn set_conditioner(&mut self, conditioner: &crate::NetConditioner) -> bool {
        self.io.set_conditioner(conditioner)
    }

    /// The conditioner's counters (upstream, downstream), when one is in the path.
    pub fn link_stats(&self) -> Option<(crate::LinkStats, crate::LinkStats)> {
        self.io.link_stats()
    }

    fn slot_of(id: ConnectionId) -> usize {
        (id.0 & ((1 << SLOT_BITS) - 1)) as usize
    }

    /// The connection with this id; `None` for a closed one and for a local seat.
    pub fn connection(&self, id: ConnectionId) -> Option<&Connection> {
        if id.is_local_seat() {
            return None;
        }
        self.slots
            .get(Self::slot_of(id))?
            .as_ref()
            .filter(|c| c.id == id)
    }

    /// The connection with this id; `None` for a closed one and for a local seat, so nothing
    /// is ever sent to a seat.
    pub fn connection_mut(&mut self, id: ConnectionId) -> Option<&mut Connection> {
        if id.is_local_seat() {
            return None;
        }
        self.slots
            .get_mut(Self::slot_of(id))?
            .as_mut()
            .filter(|c| c.id == id)
    }

    pub fn connections(&self) -> impl Iterator<Item = &Connection> {
        self.slots.iter().flatten()
    }

    pub fn connections_mut(&mut self) -> impl Iterator<Item = &mut Connection> {
        self.slots.iter_mut().flatten()
    }

    /// The packet log of `id` over its last `window_us` (at most the ring's 2 s), from the
    /// live connection or, once it has closed, from the dumps kept for the last
    /// [`CLOSED_LOGS_KEPT`] closed connections. `None` when `net.packet_log` keeps no ring for
    /// this endpoint or the connection is unknown.
    pub fn packet_log(&self, id: ConnectionId, window_us: u64) -> Option<PacketLogDump> {
        if let Some(conn) = self.connection(id) {
            return conn.packet_log_dump(window_us);
        }
        let dump = self.closed_logs.iter().rev().find(|d| d.connection == id)?;
        let newest = dump.entries.last().map_or(0, |e| e.t_us);
        let from = newest.saturating_sub(window_us);
        Some(PacketLogDump {
            connection: dump.connection,
            layout_hash: dump.layout_hash,
            entries: dump
                .entries
                .iter()
                .filter(|e| e.t_us >= from)
                .copied()
                .collect(),
        })
    }

    /// The packet logs dumped when connections closed, oldest first.
    pub fn closed_packet_logs(&self) -> impl Iterator<Item = &PacketLogDump> {
        self.closed_logs.iter()
    }

    /// Connected connections.
    pub fn connected_count(&self) -> usize {
        self.connections().filter(|c| c.is_connected()).count()
    }

    fn allocate(&mut self) -> Option<(usize, ConnectionId)> {
        let slot = self.free.pop()?;
        let generation = &mut self.generations[slot];
        *generation = (*generation % 1023) + 1;
        let id = ConnectionId((u32::from(*generation) << SLOT_BITS) | slot as u32);
        self.active += 1;
        Some((slot, id))
    }

    fn release(&mut self, id: ConnectionId, reason: DisconnectReason) {
        let slot = Self::slot_of(id);
        if let Some(Some(c)) = self.slots.get(slot)
            && c.id == id
        {
            if let Some(dump) = c.packet_log_dump(PACKET_LOG_WINDOW_US) {
                tracing::debug!(
                    connection = id.0,
                    packets = dump.entries.len(),
                    "packet log kept for a closed connection"
                );
                if self.closed_logs.len() >= CLOSED_LOGS_KEPT {
                    self.closed_logs.pop_front();
                }
                self.closed_logs.push_back(dump);
            }
            self.slots[slot] = None;
            self.free.push(slot);
            self.active -= 1;
            self.pending_disconnected.push((id, reason));
            if self.role == EndpointRole::Client {
                self.client = None;
            }
        }
    }

    /// Client: starts connecting with a token from online services. Packets go out on the
    /// next [`Endpoint::flush`].
    pub fn connect(
        &mut self,
        now: NetInstant,
        token: ConnectToken,
    ) -> Result<ConnectionId, TransportError> {
        if self.role != EndpointRole::Client {
            return Err(TransportError::Config("only clients connect".into()));
        }
        if self.active > 0 {
            return Err(TransportError::Config(
                "this client already has a connection".into(),
            ));
        }
        if token.public.protocol_id != self.protocol_id
            || now.as_secs() >= token.public.expires
            || token.public.server_addrs.is_empty()
        {
            return Err(TransportError::InvalidToken);
        }
        let (slot, id) = self.allocate().ok_or(TransportError::ServerFull)?;
        let p = &token.public;
        let conn = Connection::new(ConnectionInit {
            id,
            wire_id: 0,
            remote: p.server_addrs[0],
            state: ConnectionState::Connecting,
            client_id: ClientId(0),
            user_data: Box::new([0; USER_DATA_BYTES]),
            token_id: token_id(&p.nonce),
            keys: Keys {
                send: PacketKey::new(&p.client_to_server_key),
                recv: PacketKey::new(&p.server_to_client_key),
                send_dir: Direction::ClientToServer,
                recv_dir: Direction::ServerToClient,
            },
            protocol_id: self.protocol_id,
            wire_revision: self.wire_revision,
            layout: Arc::clone(&self.layout),
            config: Arc::clone(&self.config),
            timeout_s: p.timeout_s,
            now,
            packet_log: self.config.packet_log.logs(false),
        });
        self.slots[slot] = Some(conn);
        self.client = Some(ClientHandshake {
            token,
            addr_index: 0,
            addr_started: now,
            last_sent: None,
            cookie: None,
            response_sent_at: None,
            response_last_at: None,
            responses_sent: 0,
        });
        Ok(id)
    }

    /// Closes a connection. Disconnect packets go out on the next flush; the event arrives on
    /// the next poll.
    /// A local seat has no connection, so this does nothing for one.
    pub fn disconnect(&mut self, id: ConnectionId, reason: DisconnectReason) {
        let Some(conn) = self.connection_mut(id) else {
            return;
        };
        match conn.state {
            ConnectionState::Connected => conn.state = ConnectionState::Disconnecting(reason),
            ConnectionState::Connecting | ConnectionState::Challenged => {
                conn.state = ConnectionState::Disconnected(reason);
                self.release(id, reason);
            }
            _ => {}
        }
    }

    /// Bans `ip` until `until`: its datagrams are dropped and its connections closed. Pass a
    /// connection's [`Connection::peer_addr`]`.ip()`: for a player relayed by a WebTransport
    /// gateway that is the player's address, and a ban on the gateway's own address reaches no
    /// relayed player (TRAN-35).
    pub fn ban(&mut self, ip: IpAddr, until: NetInstant) {
        let ip = crate::relay::canonical_ip(ip);
        self.bans.retain(|(b, _)| *b != ip);
        self.bans.push((ip, until));
        let ids: Vec<ConnectionId> = self
            .connections()
            .filter(|c| crate::relay::canonical_ip(c.peer.ip()) == ip)
            .map(|c| c.id)
            .collect();
        for id in ids {
            self.disconnect(id, DisconnectReason::Banned);
        }
    }

    fn banned(&mut self, ip: IpAddr, now: NetInstant) -> bool {
        self.bans.retain(|(_, until)| *until > now);
        self.bans.iter().any(|(b, _)| *b == ip)
    }

    fn rate_ok(&mut self, ip: IpAddr, now: NetInstant) -> bool {
        self.limiter.allow(ip, now)
    }

    /// Receives every waiting datagram, runs timeouts and fills `out`. Call before simulation
    /// (the kernel's `NetReceive` phase).
    ///
    /// `poll` reuses the payload buffers of the messages already in `out` before it clears it. A
    /// caller that reads `out.messages` by reference keeps the hot path free of allocations; one
    /// that moves payloads out costs one allocation per message it keeps, and nothing else
    /// changes.
    pub fn poll(
        &mut self,
        now: NetInstant,
        out: &mut TransportEvents,
    ) -> Result<(), TransportError> {
        for m in out.messages.drain(..) {
            self.payloads.give(m.payload);
        }
        out.clear();
        self.io.pump(now)?;
        let mut buf = std::mem::take(&mut self.recv_buf);
        let floor = poll_floor(self.last_poll, now);
        self.last_poll = Some(now);
        for _ in 0..MAX_DATAGRAMS_PER_POLL {
            let Some((n, from, stamp)) = self.io.recv_stamped(now, &mut buf)? else {
                break;
            };
            self.counters.datagrams_received += 1;
            self.counters.bytes_received += n as u64;
            let at = arrival(stamp, floor, now);
            if let Some(data) = buf.get_mut(..n) {
                self.handle(now, at, from, data, out);
            }
        }
        self.recv_buf = buf;
        self.run_timeouts(now);
        self.publish_confirmed();
        out.connected.append(&mut self.pending_connected);
        out.disconnected.append(&mut self.pending_disconnected);
        for c in self.slots.iter_mut().flatten() {
            out.acked
                .extend(c.acked_events.drain(..).map(|m| (c.id, m)));
            out.lost.extend(c.lost_events.drain(..).map(|m| (c.id, m)));
        }
        Ok(())
    }

    fn run_timeouts(&mut self, now: NetInstant) {
        let mut expired = Vec::new();
        for c in self.slots.iter().flatten() {
            // Silence, or a round trip past what transport supports for as long (TRAN-21).
            if c.is_connected() && (now.since(c.last_recv) > c.timeout_us || c.rtt_unsupported(now))
            {
                expired.push((c.id, DisconnectReason::Timeout));
            }
        }
        if let (Some(hs), Some(conn)) = (self.client.as_mut(), self.slots[0].as_mut())
            && matches!(
                conn.state,
                ConnectionState::Connecting | ConnectionState::Challenged
            )
        {
            let timeout = u64::from(if hs.token.public.timeout_s == 0 {
                self.config.timeout_s
            } else {
                hs.token.public.timeout_s
            }) * 1_000_000;
            if now.as_secs() >= hs.token.public.expires {
                expired.push((conn.id, DisconnectReason::TokenExpired));
            } else if now.since(hs.addr_started) > timeout {
                // Try the token's next server address, or give up.
                hs.addr_index += 1;
                match hs.token.public.server_addrs.get(hs.addr_index) {
                    Some(addr) => {
                        conn.remote = *addr;
                        conn.state = ConnectionState::Connecting;
                        hs.addr_started = now;
                        hs.last_sent = None;
                        hs.cookie = None;
                        hs.response_sent_at = None;
                        hs.response_last_at = None;
                        hs.responses_sent = 0;
                        conn.reset_handshake_ring();
                    }
                    None => expired.push((conn.id, DisconnectReason::Timeout)),
                }
            }
        }
        for (id, reason) in expired {
            if let Some(c) = self.connection_mut(id) {
                c.state = ConnectionState::Disconnected(reason);
            }
            self.release(id, reason);
        }
    }

    /// `now` is the poll's, for bans, the limiter, the handshake and its tokens; `at` is the
    /// datagram's arrival, which only a connected peer's packet uses (TRAN-15).
    fn handle(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        from: SocketAddr,
        data: &mut [u8],
        out: &mut TransportEvents,
    ) {
        // A trusted gateway's datagram must be a relay frame around an MNP datagram: the frame
        // names the player, whose address the per-address defences key on (TRAN-35;
        // reviews/tran35-relay-framing-ruling.md C2). `from`, the session's own port, is where
        // replies go. From any other source the datagram takes the path it always took.
        let mut relay = None;
        let mut data = data;
        if !self.trusted_gateways.is_empty() {
            if self
                .trusted_gateways
                .contains(&crate::relay::canonical_ip(from.ip()))
            {
                let Ok((player, len)) = crate::relay::read_relay_frame(data) else {
                    self.counters.relay_malformed += 1;
                    return;
                };
                let inner = &mut data[len..];
                // Never a frame again: the inner datagram must be MNP.
                if !inner.first().is_some_and(|b| is_mnp_first_byte(*b)) {
                    self.counters.relay_malformed += 1;
                    return;
                }
                self.counters.relay_frames += 1;
                relay = Some(player);
                data = inner;
            } else if data.first() == Some(&crate::relay::RELAY_TAG) {
                self.counters.relay_untrusted += 1;
            }
        }
        let peer = relay.unwrap_or(from);
        // First, before bans, rate limits or parsing: is it MNP at all? Foreign datagrams are
        // dropped, so skipping the ban check costs nothing. TRAN-05 hooks QUIC in here, and that
        // branch must still drop banned addresses itself.
        if !data.first().is_some_and(|b| is_mnp_first_byte(*b)) {
            self.counters.foreign_datagrams += 1;
            return;
        }
        if self.banned(crate::relay::canonical_ip(peer.ip()), now) {
            self.counters.banned_drops += 1;
            return;
        }
        let Some(header) = Header::read(data) else {
            self.counters.malformed_packets += 1;
            return;
        };
        let ok = match (self.role, header.kind) {
            (EndpointRole::Server, PacketType::ConnectionRequest) => {
                if !self.rate_ok(peer.ip(), now) {
                    self.counters.rate_limited_drops += 1;
                    return;
                }
                self.on_request(now, from, relay, data)
            }
            (EndpointRole::Server, PacketType::ChallengeResponse) => {
                if !self.response_limiter.allow(peer.ip(), now) {
                    self.counters.rate_limited_drops += 1;
                    return;
                }
                self.on_response(now, at, from, relay, &header, data)
            }
            (EndpointRole::Client, PacketType::Challenge) => self.on_challenge(from, &header, data),
            (EndpointRole::Client, PacketType::Connected) => {
                self.on_connected(now, at, from, &header, data)
            }
            (EndpointRole::Client, PacketType::Denied) => self.on_denied(from, &header, data),
            (_, PacketType::Payload | PacketType::KeepAlive | PacketType::Disconnect) => {
                self.on_connection_packet(now, at, (from, peer), &header, data, out)
            }
            _ => false,
        };
        if !ok {
            self.counters.malformed_packets += 1;
        }
    }

    fn handshake_aad(&self, header: &[u8], extra: &[u8]) -> Vec<u8> {
        handshake_aad(header, self.protocol_id, self.wire_revision, extra)
    }

    fn open_token(&self, expires: u64, nonce: &[u8; 24], sealed: &[u8]) -> Option<PrivateToken> {
        if let Some(t) = self.token_key.as_ref().and_then(|k| {
            open_private(
                k,
                self.protocol_id,
                self.wire_revision,
                expires,
                nonce,
                sealed,
            )
        }) {
            return Some(t);
        }
        #[cfg(feature = "tools")]
        if self.insecure_dev {
            return open_private(
                &crate::token::insecure_dev_key(),
                self.protocol_id,
                self.wire_revision,
                expires,
                nonce,
                sealed,
            );
        }
        None
    }

    /// Server: a connection request. Returns false for malformed datagrams; a well-formed
    /// request with a bad token is dropped silently (counted as refused).
    /// `relay` is the player a trusted gateway's frame named, for a relayed request (TRAN-35).
    fn on_request(
        &mut self,
        now: NetInstant,
        from: SocketAddr,
        relay: Option<SocketAddr>,
        data: &[u8],
    ) -> bool {
        let peer = relay.unwrap_or(from);
        if data.len() < REQUEST_BYTES {
            return false;
        }
        let mut r = Cursor {
            b: &data[HEADER_BYTES..],
            at: 0,
        };
        let (Some(protocol), Some(expires), Some(nonce), Some(sealed)) = (
            r.u64(),
            r.u64(),
            r.array::<24>(),
            r.take(PRIVATE_TOKEN_BYTES),
        ) else {
            return false;
        };
        let now_s = now.as_secs();
        let refuse = |s: &mut Self| {
            s.counters.tokens_refused += 1;
            true
        };
        if protocol != self.protocol_id || now_s >= expires {
            return refuse(self);
        }
        let Some(token) = self.open_token(expires, &nonce, sealed) else {
            return refuse(self);
        };
        let lifetime_ok = token.expires.saturating_sub(token.created)
            <= u64::from(self.config.token_expiry_s)
            && token.created <= now_s + 60;
        let for_us = token
            .server_addrs
            .iter()
            .any(|a| self.public_addrs.contains(a));
        if !lifetime_ok || !for_us {
            return refuse(self);
        }
        let id = token_id(&nonce);
        self.used_tokens.prune(now_s);
        if self
            .used_tokens
            .used_from(id)
            .is_some_and(|addr| addr != peer)
        {
            return refuse(self);
        }
        self.send_challenge(now, from, relay, id, &token);
        true
    }

    /// The cookie's associated data: the address the challenge goes to and, for a relayed
    /// handshake, the player the frame named (TRAN-35, ruling C3), so a response whose frame
    /// names another player fails the cookie. A direct client's is unchanged.
    fn cookie_aad(&self, to: SocketAddr, relay: Option<SocketAddr>) -> Vec<u8> {
        let mut aad = addr_aad(to, self.protocol_id, self.wire_revision);
        if let Some(peer) = relay {
            aad.extend_from_slice(&addr_aad(
                crate::relay::canonical_addr(peer),
                self.protocol_id,
                self.wire_revision,
            ));
        }
        aad
    }

    fn send_challenge(
        &mut self,
        now: NetInstant,
        to: SocketAddr,
        relay: Option<SocketAddr>,
        id: u64,
        token: &PrivateToken,
    ) {
        let mut plain = [0u8; COOKIE_PLAIN];
        let mut at = 0;
        let mut put = |b: &[u8]| {
            plain[at..at + b.len()].copy_from_slice(b);
            at += b.len();
        };
        put(&token.client_id.0.to_le_bytes());
        put(&id.to_le_bytes());
        put(&token.expires.to_le_bytes());
        put(&now.as_secs().to_le_bytes());
        put(&token.timeout_s.to_le_bytes());
        put(&token.client_to_server_key.0);
        put(&token.server_to_client_key.0);
        put(&token.user_data[..]);
        let mut nonce = [0u8; 24];
        nonce[..16].copy_from_slice(&self.cookie_prefix);
        nonce[16..].copy_from_slice(&self.cookie_counter.to_le_bytes());
        self.cookie_counter += 1;
        let aad = self.cookie_aad(to, relay);
        let Some(tag) = xseal(&self.cookie_key, &nonce, &aad, &mut plain) else {
            return;
        };
        let mut body = Vec::with_capacity(COOKIE_BYTES);
        body.extend_from_slice(&nonce);
        body.extend_from_slice(&plain);
        body.extend_from_slice(&tag);
        let key = PacketKey::new(&token.server_to_client_key);
        if self.send_handshake(now, to, PacketType::Challenge, &key, &body) {
            self.counters.challenges_sent += 1;
        }
    }

    /// Sends a handshake packet sealed with `key` under the server's handshake sequence.
    fn send_handshake(
        &mut self,
        now: NetInstant,
        to: SocketAddr,
        kind: PacketType,
        key: &PacketKey,
        body: &[u8],
    ) -> bool {
        let seq = self.handshake_seq & 0xffff_ffff;
        self.handshake_seq += 1;
        let mut out = std::mem::take(&mut self.out_buf);
        out.clear();
        out.resize(HEADER_BYTES, 0);
        let header = Header {
            kind,
            flags: 0,
            connection: 0,
            seq_low: seq as u32,
        };
        let sent = header.write(&mut out).is_some() && {
            let aad = self.handshake_aad(&out, &[]);
            out.extend_from_slice(body);
            match key.seal(
                seq,
                kind as u8,
                Direction::ServerToClient,
                &aad,
                &mut out[HEADER_BYTES..],
            ) {
                Some(tag) => {
                    out.extend_from_slice(&tag);
                    self.send_raw(now, to, &out)
                }
                None => false,
            }
        };
        self.out_buf = out;
        sent
    }

    fn send_raw(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> bool {
        match self.io.send(now, to, data) {
            Ok(()) => {
                self.counters.datagrams_sent += 1;
                self.counters.bytes_sent += data.len() as u64;
                true
            }
            Err(_) => false,
        }
    }

    /// Server: a challenge response. `at` is its arrival, which the ack of it is timed from
    /// (TRAN-33, ruling C1).
    fn on_response(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        from: SocketAddr,
        relay: Option<SocketAddr>,
        header: &Header,
        data: &mut [u8],
    ) -> bool {
        let peer = relay.unwrap_or(from);
        if data.len() != HEADER_BYTES + COOKIE_BYTES + 8 + TAG_BYTES {
            return false;
        }
        let now_s = now.as_secs();
        let (head, rest) = data.split_at_mut(HEADER_BYTES);
        let (cookie, enc) = rest.split_at_mut(COOKIE_BYTES);
        let mut nonce = [0u8; 24];
        nonce.copy_from_slice(&cookie[..24]);
        let mut plain = [0u8; COOKIE_PLAIN];
        plain.copy_from_slice(&cookie[24..24 + COOKIE_PLAIN]);
        let mut tag = [0u8; TAG_BYTES];
        tag.copy_from_slice(&cookie[24 + COOKIE_PLAIN..]);
        if !xopen(
            &self.cookie_key,
            &nonce,
            &self.cookie_aad(from, relay),
            &mut plain,
            &tag,
        ) {
            return false;
        }
        let mut r = Cursor { b: &plain, at: 0 };
        let (
            Some(client_id),
            Some(id),
            Some(expires),
            Some(issued),
            Some(timeout_s),
            Some(c2s),
            Some(s2c),
            Some(user_data),
        ) = (
            r.u64(),
            r.u64(),
            r.u64(),
            r.u64(),
            r.u16(),
            r.array::<32>(),
            r.array::<32>(),
            r.array::<USER_DATA_BYTES>(),
        )
        else {
            return false;
        };
        if issued + COOKIE_LIFETIME_S < now_s || now_s >= expires {
            self.counters.tokens_refused += 1;
            return true;
        }
        let (c2s, s2c) = (Key(c2s), Key(s2c));
        let recv_key = PacketKey::new(&c2s);
        let seq = u64::from(header.seq_low);
        let aad = self.handshake_aad(head, cookie);
        let (body, tag_bytes) = enc.split_at_mut(8);
        let mut tag = [0u8; TAG_BYTES];
        tag.copy_from_slice(tag_bytes);
        if !recv_key.open(
            seq,
            PacketType::ChallengeResponse as u8,
            Direction::ClientToServer,
            &aad,
            body,
            &tag,
        ) {
            return false;
        }
        let layout_hash = u64::from_le_bytes([
            body[0], body[1], body[2], body[3], body[4], body[5], body[6], body[7],
        ]);
        let send_key = PacketKey::new(&s2c);
        if layout_hash != self.layout.layout_hash() {
            self.counters.handshakes_denied += 1;
            self.counters.layout_mismatch += 1;
            tracing::debug!(
                peer_addr = %from,
                "{}",
                crate::TransportError::LayoutMismatch {
                    local: self.layout.layout_hash(),
                    remote: layout_hash,
                }
            );
            self.send_handshake(
                now,
                from,
                PacketType::Denied,
                &send_key,
                &[DisconnectReason::LayoutMismatch.code()],
            );
            return true;
        }
        // A repeated response from a connected client: its `Connected` was lost.
        if let Some(existing) = self
            .slots
            .iter()
            .flatten()
            .find(|c| c.token_id == id)
            .map(|c| (c.id, c.remote, c.peer))
        {
            if existing.1 == from && existing.2 == peer {
                // TRAN-33 (ruling C2-C6): replay-checked and marked, and acked while no data
                // has come; `Connected` is sent as before whatever the check says.
                if let Some(conn) = self.connection_mut(existing.0) {
                    conn.track_repeated_response(at, header.seq_low);
                }
                self.send_connected(now, existing.0);
            } else {
                self.counters.tokens_refused += 1;
            }
            return true;
        }
        self.used_tokens.prune(now_s);
        if self.used_tokens.used_from(id).is_some() {
            self.counters.tokens_refused += 1;
            return true;
        }
        // Full of unexpired ids: refuse rather than forget one (TRAN-13). The cookie has
        // verified `from`, so this `Denied` cannot reflect to a spoofed address.
        if self.used_tokens.is_full() {
            self.counters.handshakes_denied += 1;
            self.counters.token_cache_full += 1;
            self.send_handshake(
                now,
                from,
                PacketType::Denied,
                &send_key,
                &[DisconnectReason::ServerFull.code()],
            );
            return true;
        }
        let Some((slot, conn_id)) = (if self.active < self.slots.len() {
            self.allocate()
        } else {
            None
        }) else {
            self.counters.handshakes_denied += 1;
            self.send_handshake(
                now,
                from,
                PacketType::Denied,
                &send_key,
                &[DisconnectReason::ServerFull.code()],
            );
            return true;
        };
        let inserted = self.used_tokens.insert(id, expires, peer);
        debug_assert!(inserted, "checked above: not remembered and not full");
        let mut conn = Connection::new(ConnectionInit {
            id: conn_id,
            wire_id: conn_id.0,
            remote: from,
            state: ConnectionState::Connected,
            client_id: ClientId(client_id),
            user_data: Box::new(user_data),
            token_id: id,
            keys: Keys {
                send: send_key,
                recv: recv_key,
                send_dir: Direction::ServerToClient,
                recv_dir: Direction::ClientToServer,
            },
            protocol_id: self.protocol_id,
            wire_revision: self.wire_revision,
            layout: Arc::clone(&self.layout),
            config: Arc::clone(&self.config),
            timeout_s,
            now,
            packet_log: self.config.packet_log.logs(true),
        });
        conn.peer = peer;
        if peer != from {
            // A player a gateway relays is a browser whose WebTransport session carries
            // datagrams of its `maxDatagramSize` at most, and the gateway drops a larger one:
            // never probe past the floor for it (KERN-45, found by `xtask web-net`).
            conn.hold_mtu_at_floor();
        }
        // The response's sequence is spent; the client's payloads continue after it.
        conn.replay.mark(seq);
        conn.track_response(at, seq);
        self.slots[slot] = Some(conn);
        self.counters.connections_opened += 1;
        self.pending_connected.push(conn_id);
        self.send_connected(now, conn_id);
        true
    }

    fn send_connected(&mut self, now: NetInstant, id: ConnectionId) {
        let layout_hash = self.layout.layout_hash();
        let info = self.server_info;
        let mtu = self.config.mtu;
        let mut out = std::mem::take(&mut self.out_buf);
        let Some(conn) = self.connection_mut(id) else {
            self.out_buf = out;
            return;
        };
        let mut body = [0u8; CONNECTED_BODY];
        body[..4].copy_from_slice(&id.0.to_le_bytes());
        body[4..12].copy_from_slice(&info.to_le_bytes());
        body[12..14].copy_from_slice(&mtu.to_le_bytes());
        body[14..22].copy_from_slice(&layout_hash.to_le_bytes());
        body[22..24].copy_from_slice(&((conn.timeout_us / 1_000_000) as u16).to_le_bytes());
        let remote = conn.remote;
        let seq = conn.next_seq;
        if conn.seal(now, PacketType::Connected, 0, &body, &mut out) {
            // TRAN-24: the first and last sends' times, and the count, for the handshake's
            // sample (J9); TRAN-31: this copy's sequence and time, so the client's first packet
            // can name it. Copies are paced by the client's repeated responses.
            conn.note_handshake_sent(seq, now);
            self.send_raw(now, remote, &out);
        }
        self.out_buf = out;
    }

    fn client_conn(&mut self, from: SocketAddr) -> Option<&mut Connection> {
        self.slots[0].as_mut().filter(|c| c.remote == from)
    }

    /// Client: the server's challenge.
    fn on_challenge(&mut self, from: SocketAddr, header: &Header, data: &mut [u8]) -> bool {
        if data.len() != HEADER_BYTES + COOKIE_BYTES + TAG_BYTES {
            return false;
        }
        let aad = self.handshake_aad(data, &[]);
        let Some(conn) = self.client_conn(from) else {
            return false;
        };
        if !matches!(
            conn.state,
            ConnectionState::Connecting | ConnectionState::Challenged
        ) {
            return true;
        }
        let tag_at = data.len() - TAG_BYTES;
        let mut tag = [0u8; TAG_BYTES];
        tag.copy_from_slice(&data[tag_at..]);
        if !conn.keys.recv.open(
            u64::from(header.seq_low),
            PacketType::Challenge as u8,
            Direction::ServerToClient,
            &aad,
            &mut data[HEADER_BYTES..tag_at],
            &tag,
        ) {
            return false;
        }
        let first = conn.state == ConnectionState::Connecting;
        conn.state = ConnectionState::Challenged;
        // TRAN-33 (ruling D1): with TRAN-24's times below, the responses' ring starts again.
        if first {
            conn.reset_handshake_ring();
        }
        if let Some(hs) = self.client.as_mut() {
            hs.cookie = Some(data[HEADER_BYTES..tag_at].to_vec());
            hs.last_sent = None;
            // A repeated challenge keeps the first send, so the sample stays an upper bound
            // (TRAN-24).
            if first {
                hs.response_sent_at = None;
                hs.response_last_at = None;
                hs.responses_sent = 0;
            }
        }
        true
    }

    /// Client: the server accepted.
    fn on_connected(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        from: SocketAddr,
        header: &Header,
        data: &mut [u8],
    ) -> bool {
        let layout_hash = self.layout.layout_hash();
        // Read before the connection is borrowed; used only once `Connected` has opened.
        let response_sent = self.client.as_ref().and_then(|hs| {
            Some((
                hs.response_sent_at?,
                hs.response_last_at?,
                hs.responses_sent == 1,
            ))
        });
        let Some(conn) = self.client_conn(from) else {
            return false;
        };
        if conn.state != ConnectionState::Challenged {
            return true;
        }
        let Some((seq, tag_at)) = conn.screen_open(now, header, data) else {
            return false;
        };
        let body = &data[HEADER_BYTES..tag_at];
        if body.len() != CONNECTED_BODY {
            return false;
        }
        let wire_id = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
        let info = u64::from_le_bytes([
            body[4], body[5], body[6], body[7], body[8], body[9], body[10], body[11],
        ]);
        let remote_hash = u64::from_le_bytes([
            body[14], body[15], body[16], body[17], body[18], body[19], body[20], body[21],
        ]);
        let id = conn.id;
        if remote_hash != layout_hash || wire_id != header.connection {
            let reason = if remote_hash != layout_hash {
                DisconnectReason::LayoutMismatch
            } else {
                DisconnectReason::ProtocolError
            };
            conn.state = ConnectionState::Disconnected(reason);
            self.release(id, reason);
            return true;
        }
        conn.wire_id = wire_id;
        conn.server_info = info;
        conn.state = ConnectionState::Connected;
        conn.note_connected(at);
        conn.last_recv = now;
        // TRAN-24: the response's round trip, by the datagram's arrival. After a resend
        // (TRAN-33, ruling D6) it is held instead, until the server's first packet names the
        // response it answered, or the hold's cap: then exact, or this bound.
        if let Some((sent, last, once)) = response_sent
            && (once || !conn.handshake_resent())
        {
            conn.seed_rtt(now, sent, last, at, once);
            conn.close_handshake_at_connected();
        }
        // TRAN-31 (S1): the first packet's ack names this `Connected`.
        conn.track_handshake(at, seq);
        self.pending_connected.push(id);
        if let Some(hs) = self.client.as_mut() {
            hs.cookie = None;
        }
        true
    }

    /// Client: the server refused.
    fn on_denied(&mut self, from: SocketAddr, header: &Header, data: &mut [u8]) -> bool {
        if data.len() != HEADER_BYTES + 1 + TAG_BYTES {
            return false;
        }
        let aad = self.handshake_aad(data, &[]);
        let Some(conn) = self.client_conn(from) else {
            return false;
        };
        if !matches!(
            conn.state,
            ConnectionState::Connecting | ConnectionState::Challenged
        ) {
            return true;
        }
        let mut tag = [0u8; TAG_BYTES];
        tag.copy_from_slice(&data[HEADER_BYTES + 1..]);
        if !conn.keys.recv.open(
            u64::from(header.seq_low),
            PacketType::Denied as u8,
            Direction::ServerToClient,
            &aad,
            &mut data[HEADER_BYTES..HEADER_BYTES + 1],
            &tag,
        ) {
            return false;
        }
        let reason = DisconnectReason::from_code(data[HEADER_BYTES])
            .unwrap_or(DisconnectReason::ProtocolError);
        let id = conn.id;
        conn.state = ConnectionState::Disconnected(reason);
        self.release(id, reason);
        true
    }

    /// `(from, peer)`: the datagram's source and the player's address (TRAN-35), the same for a
    /// direct client.
    fn on_connection_packet(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        (from, peer): (SocketAddr, SocketAddr),
        header: &Header,
        data: &mut [u8],
        out: &mut TransportEvents,
    ) -> bool {
        let slot = match self.role {
            EndpointRole::Server => Self::slot_of(ConnectionId(header.connection)),
            EndpointRole::Client => 0,
        };
        let Some(conn) = self.slots.get_mut(slot).and_then(Option::as_mut) else {
            return false;
        };
        if conn.wire_id != header.connection || conn.remote != from || conn.wire_id == 0 {
            return false;
        }
        // A session keeps the player it opened with (TRAN-35, ruling C5): dropped here, before
        // the replay window, the budget and the AEAD, and never counted as the player's
        // malformed packet, since the gateway, not the player, wrote the address.
        if conn.peer != peer {
            self.counters.relay_peer_changed += 1;
            return true;
        }
        if !matches!(
            conn.state,
            ConnectionState::Connected | ConnectionState::Disconnecting(_)
        ) {
            return true;
        }
        // TRAN-17's order: id, address and state (above), the replay window and the ahead bound,
        // then the receive budget, then the AEAD. A datagram that fails a check never spends
        // the budget, so neither a spoofer from another address nor a replay from the peer's
        // own address can drain it. The budget refills by arrival time, so datagrams that
        // waited out a long tick are not shed for it.
        let replays = conn.stats.replays_rejected;
        let Some(seq) = conn.screen(header, data) else {
            // A sequence the window has seen is a duplicate, which networks make: it counts in
            // `replays_rejected` only, not as malformed, which anti-cheat reads as the peer's
            // (TRAN-20).
            if conn.stats.replays_rejected == replays {
                conn.stats.malformed_packets = conn.stats.malformed_packets.saturating_add(1);
            }
            return false;
        };
        if self.role == EndpointRole::Server
            && !conn.spend_recv(
                at,
                now,
                self.config.recv_datagrams_per_s,
                self.config.recv_burst,
            )
        {
            self.counters.flood_drops += 1;
            return true;
        }
        let Some((seq, tag_at)) = conn.open(now, seq, header, data) else {
            conn.stats.malformed_packets = conn.stats.malformed_packets.saturating_add(1);
            return false;
        };
        // TRAN-24: the first packet the client authenticates after `Connected` closes the
        // handshake's round trip, by its arrival. Later packets never sample it, even after a
        // resent `Connected`. A payload or keep-alive closes it in `on_payload` once its blocks
        // check, exactly if its newest ack names a `Connected` copy (TRAN-31); anything else
        // closes it here, with TRAN-24's seed.
        if header.kind == PacketType::Disconnect || header.flags & FLAG_PROBE != 0 {
            conn.close_handshake(now, at, None);
        }
        let size = data.len();
        let body = &data[HEADER_BYTES..tag_at];
        match header.kind {
            PacketType::Disconnect => {
                let reason = body
                    .first()
                    .and_then(|c| DisconnectReason::from_code(*c))
                    .unwrap_or(DisconnectReason::Closed);
                let id = conn.id;
                conn.state = ConnectionState::Disconnected(reason);
                self.release(id, reason);
                true
            }
            // Only a keep-alive may be a path MTU probe; the flag would hide a payload's blocks.
            PacketType::Payload if header.flags & FLAG_PROBE != 0 => {
                conn.stats.malformed_packets = conn.stats.malformed_packets.saturating_add(1);
                false
            }
            _ => {
                if conn
                    .on_payload(
                        now,
                        at,
                        seq,
                        header.flags,
                        body,
                        size,
                        &mut out.messages,
                        &mut self.payloads,
                    )
                    .is_err()
                {
                    conn.close_handshake(now, at, None);
                    conn.stats.malformed_packets = conn.stats.malformed_packets.saturating_add(1);
                    return false;
                }
                true
            }
        }
    }

    /// Sends handshake packets and every connection's queued messages, acks and keep-alives.
    /// Call after simulation (the kernel's `NetSend` phase).
    pub fn flush(&mut self, now: NetInstant) -> Result<(), TransportError> {
        self.io.pump(now)?;
        self.flush_handshake(now);
        let mut datagrams = std::mem::take(&mut self.datagrams);
        let mut spare = std::mem::take(&mut self.spare_datagrams);
        let mut closed = std::mem::take(&mut self.closed);
        closed.clear();
        for slot in 0..self.slots.len() {
            let Some(conn) = self.slots[slot].as_mut() else {
                continue;
            };
            for d in datagrams.drain(..) {
                spare.give(d);
            }
            let remote = conn.remote;
            match conn.state {
                ConnectionState::Connected => conn.flush(now, &mut datagrams, &mut spare),
                ConnectionState::Disconnecting(reason) => {
                    // Three copies, as netcode.io does: there is no ack for a goodbye.
                    for _ in 0..3 {
                        let mut d = spare.take();
                        if conn.disconnect_datagram(now, reason, &mut d) {
                            datagrams.push(d);
                        } else {
                            spare.give(d);
                        }
                    }
                    conn.state = ConnectionState::Disconnected(reason);
                    closed.push((conn.id, reason));
                }
                _ => {}
            }
            for d in &datagrams {
                self.send_raw(now, remote, d);
            }
        }
        for d in datagrams.drain(..) {
            spare.give(d);
        }
        self.datagrams = datagrams;
        self.spare_datagrams = spare;
        for &(id, reason) in &closed {
            self.release(id, reason);
        }
        self.closed = closed;
        self.publish_confirmed();
        self.io.pump(now)?;
        Ok(())
    }

    /// On a server, gives the IO the remote addresses of its `Connected` and `Disconnecting`
    /// connections whenever that set changed: a connect, a timeout, a kick, a ban or a close.
    /// Called at the end of every poll and flush, so a change is published in the tick it
    /// happens (TRAN-18). O(connections) to notice; the IO never makes it wait.
    fn publish_confirmed(&mut self) {
        if self.role != EndpointRole::Server {
            return;
        }
        let confirmed = |c: &&Connection| {
            matches!(
                c.state,
                ConnectionState::Connected | ConnectionState::Disconnecting(_)
            )
        };
        let mut print = (0usize, 0u64);
        for c in self.slots.iter().flatten().filter(confirmed) {
            // splitmix64 of the id: a sum over a set, so order does not matter.
            let mut z = u64::from(c.id.0).wrapping_add(0x9e37_79b9_7f4a_7c15);
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            print = (print.0 + 1, print.1.wrapping_add(z ^ (z >> 31)));
        }
        if print == self.confirmed_print {
            return;
        }
        self.confirmed_print = print;
        let mut addrs = self
            .slots
            .iter()
            .flatten()
            .filter(confirmed)
            .map(|c| c.remote);
        self.io.set_confirmed(&mut addrs);
    }

    fn flush_handshake(&mut self, now: NetInstant) {
        let resend = u64::from(self.config.handshake_resend_ms) * 1000;
        let layout_hash = self.layout.layout_hash();
        let protocol = self.protocol_id;
        let revision = self.wire_revision;
        let (Some(hs), Some(conn)) = (self.client.as_mut(), self.slots[0].as_mut()) else {
            return;
        };
        if hs.last_sent.is_some_and(|t| now.since(t) < resend)
            || !matches!(
                conn.state,
                ConnectionState::Connecting | ConnectionState::Challenged
            )
        {
            return;
        }
        let mut out = Vec::with_capacity(REQUEST_BYTES);
        let responding = conn.state == ConnectionState::Challenged;
        let mut response_seq = None;
        match conn.state {
            ConnectionState::Connecting => {
                out.resize(HEADER_BYTES, 0);
                let header = Header {
                    kind: PacketType::ConnectionRequest,
                    flags: 0,
                    connection: 0,
                    seq_low: 0,
                };
                if header.write(&mut out).is_none() {
                    return;
                }
                let p = &hs.token.public;
                out.extend_from_slice(&p.protocol_id.to_le_bytes());
                out.extend_from_slice(&p.expires.to_le_bytes());
                out.extend_from_slice(&p.nonce);
                out.extend_from_slice(&hs.token.private_sealed[..]);
                out.resize(REQUEST_BYTES, 0);
            }
            ConnectionState::Challenged => {
                let Some(cookie) = hs.cookie.as_ref() else {
                    return;
                };
                let seq = conn.next_seq;
                conn.next_seq += 1;
                out.resize(HEADER_BYTES, 0);
                let header = Header {
                    kind: PacketType::ChallengeResponse,
                    flags: 0,
                    connection: 0,
                    seq_low: seq as u32,
                };
                if header.write(&mut out).is_none() {
                    return;
                }
                let aad = handshake_aad(&out, protocol, revision, cookie);
                out.extend_from_slice(cookie);
                let mut body = layout_hash.to_le_bytes();
                let Some(tag) = conn.keys.send.seal(
                    seq,
                    PacketType::ChallengeResponse as u8,
                    Direction::ClientToServer,
                    &aad,
                    &mut body,
                ) else {
                    return;
                };
                out.extend_from_slice(&body);
                out.extend_from_slice(&tag);
                response_seq = Some(seq);
            }
            _ => return,
        }
        hs.last_sent = Some(now);
        if responding {
            hs.response_sent_at.get_or_insert(now);
            hs.response_last_at = Some(now);
            hs.responses_sent = hs.responses_sent.saturating_add(1);
            // TRAN-33 (ruling D1): the response's sequence and time, sealed, for the server's
            // first ack to name.
            if let Some(seq) = response_seq
                && !response_ack_off()
            {
                conn.note_handshake_sent(seq, now);
            }
        }
        let to = conn.remote;
        self.send_raw(now, to, &out);
    }

    /// Registers transport's `euc.net.transport.*` metrics.
    pub fn register_metrics(registry: &MetricRegistry) -> Result<(), euc_diagnostics::MetricError> {
        registry.register_all(TRANSPORT_METRICS)
    }

    /// Adds what happened since the last call to the counters and sets the gauges.
    pub fn publish_metrics(&mut self, m: &Metrics) {
        let mut lost = 0;
        let mut resends = 0;
        let mut srtt = 0.0;
        let mut jitter = 0.0;
        let mut loss = 0.0;
        let mut send_rate = 0u64;
        let mut recv_rate = 0u64;
        let mut connected = 0u64;
        for c in self.connections().filter(|c| c.is_connected()) {
            let s = c.stats();
            lost += s.packets_lost;
            resends += s.per_channel.iter().map(|p| p.resends).sum::<u64>();
            srtt += f64::from(s.srtt_ms);
            jitter += f64::from(s.jitter_ms);
            loss += f64::from(s.loss_ratio);
            send_rate += u64::from(s.send_bytes_per_sec);
            recv_rate += u64::from(s.recv_bytes_per_sec);
            connected += 1;
        }
        let c = self.counters;
        let sockets = self.io.socket_info();
        let totals = [
            c.datagrams_sent,
            c.datagrams_received,
            c.bytes_sent,
            c.bytes_received,
            lost,
            resends,
            c.malformed_packets,
            c.rate_limited_drops,
            c.handshakes_denied + c.tokens_refused,
            sockets.map_or(0, |s| s.io_dropped),
            c.token_cache_full,
            c.layout_mismatch,
            c.relay_frames,
            c.relay_untrusted,
            c.relay_malformed,
            c.relay_peer_changed,
        ];
        let names = [
            metrics::PACKETS_SENT,
            metrics::PACKETS_RECEIVED,
            metrics::BYTES_SENT,
            metrics::BYTES_RECEIVED,
            metrics::PACKETS_LOST,
            metrics::RESENDS,
            metrics::MALFORMED,
            metrics::RATE_LIMITED,
            metrics::HANDSHAKES_REFUSED,
            metrics::IO_DROPPED,
            metrics::TOKEN_CACHE_FULL,
            metrics::LAYOUT_MISMATCH,
            metrics::RELAY_FRAMES,
            metrics::RELAY_UNTRUSTED,
            metrics::RELAY_MALFORMED,
            metrics::RELAY_PEER_CHANGED,
        ];
        for (i, (total, name)) in totals.iter().zip(names).enumerate() {
            // Lost packets and resends are per connection and vanish with it; never go back.
            let delta = total.saturating_sub(self.published[i]);
            if delta > 0 {
                m.inc(name, delta);
            }
            self.published[i] = self.published[i].max(*total);
        }
        let n = connected.max(1) as f64;
        m.set_gauge(metrics::CONNECTIONS, connected as i64);
        m.set_gauge(metrics::SRTT_US, (srtt / n * 1000.0) as i64);
        m.set_gauge(metrics::JITTER_US, (jitter / n * 1000.0) as i64);
        m.set_gauge(metrics::LOSS_PERMILLE, (loss / n * 1000.0) as i64);
        m.set_gauge(metrics::SEND_RATE, send_rate as i64);
        m.set_gauge(metrics::RECV_RATE, recv_rate as i64);
        if let Some(s) = sockets {
            m.set_gauge(metrics::IO_THREADS_ALIVE, s.threads_alive as i64);
        }
    }
}

/// The associated data of a handshake packet: its header, the protocol binding and `extra` (the
/// cookie, in a challenge response).
fn handshake_aad(header: &[u8], protocol_id: u64, wire_revision: u16, extra: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(HEADER_BYTES + BINDING_BYTES + extra.len());
    aad.extend_from_slice(&header[..HEADER_BYTES]);
    aad.extend_from_slice(&binding(protocol_id, wire_revision));
    aad.extend_from_slice(extra);
    aad
}

fn addr_aad(addr: SocketAddr, protocol_id: u64, wire_revision: u16) -> Vec<u8> {
    let mut a = Vec::with_capacity(29);
    match addr.ip() {
        IpAddr::V4(ip) => {
            a.push(4);
            a.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            a.push(6);
            a.extend_from_slice(&ip.octets());
        }
    }
    a.extend_from_slice(&addr.port().to_le_bytes());
    a.extend_from_slice(&binding(protocol_id, wire_revision));
    a
}

/// An in-process client and server on a fresh loopback network, at `127.0.0.1:40001` and
/// `127.0.0.1:40000`. The client's description may carry a conditioner.
pub fn loopback_pair(
    client: EndpointDesc,
    server: EndpointDesc,
) -> Result<(Endpoint, Endpoint), TransportError> {
    let net = LoopbackNet::new();
    let server = Endpoint::loopback(server, &net, SocketAddr::from(([127, 0, 0, 1], 40000)))?;
    let client = Endpoint::loopback(client, &net, SocketAddr::from(([127, 0, 0, 1], 40001)))?;
    Ok((client, server))
}

/// The earliest a datagram taken this poll can have arrived: the previous poll's `now`, or `now`
/// on the first poll or when the clock went back.
fn poll_floor(previous: Option<NetInstant>, now: NetInstant) -> NetInstant {
    previous.map_or(now, |p| p.min(now))
}

/// A datagram's arrival: its stamp when it lies in `[floor, now]`, else `now`. A stamp is never
/// clamped to the floor, which against a flush at the same `now` would collapse an RTT sample.
fn arrival(stamp: NetInstant, floor: NetInstant, now: NetInstant) -> NetInstant {
    if stamp >= floor && stamp <= now {
        stamp
    } else {
        now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server endpoint for the limiter tests (TRAN-14), and a time.
    fn limiter_server() -> (Endpoint, NetInstant) {
        let net = LoopbackNet::new();
        let server = Endpoint::loopback(
            EndpointDesc::server(PROTOCOL, layout(), Key::derive("tran-14", b"server")),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40000)),
        )
        .unwrap();
        (server, NetInstant::from_secs(1_000))
    }

    /// Steps a server and `n` clients behind one address until all have joined, and gives the
    /// simulated ms it took.
    fn join_wave(n: usize, config: TransportConfig) -> u64 {
        let net = LoopbackNet::new();
        let key = Key::derive("tran-53", b"server");
        let at = SocketAddr::from(([127, 0, 0, 1], 40_000));
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), key);
        desc.config = config;
        let mut server = Endpoint::loopback(desc, &net, at).unwrap();
        let start = NetInstant::from_secs(1_000);
        let mut clients: Vec<Endpoint> = (0..n)
            .map(|i| {
                let from = SocketAddr::from(([127, 0, 0, 1], 41_000 + i as u16));
                let desc = EndpointDesc::client(PROTOCOL, layout());
                let mut c = Endpoint::loopback(desc, &net, from).unwrap();
                let mut nonce = [0; 24];
                nonce[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
                let token = TokenMinter::new(PROTOCOL, key)
                    .mint(TokenParams {
                        client_id: ClientId(i as u64 + 1),
                        server_addrs: vec![at],
                        created: start.as_secs(),
                        expires: start.as_secs() + 30,
                        timeout_s: 0,
                        user_data: [0; USER_DATA_BYTES],
                        client_to_server_key: Key::derive("c2s", &nonce),
                        server_to_client_key: Key::derive("s2c", &nonce),
                        nonce,
                    })
                    .unwrap();
                c.connect(start, token).unwrap();
                c
            })
            .collect();
        let mut events = TransportEvents::default();
        for ms in (0..20_000).step_by(16) {
            let now = start.add_millis(ms);
            for c in &mut clients {
                c.poll(now, &mut events).unwrap();
                c.flush(now).unwrap();
            }
            server.poll(now, &mut events).unwrap();
            server.flush(now).unwrap();
            if server.connections().filter(|c| c.is_connected()).count() == n {
                return ms;
            }
        }
        panic!(
            "{} of {n} joined in 20 s",
            server.connections().filter(|c| c.is_connected()).count()
        );
    }

    /// TRAN-53: everybody waiting resends, and that must not keep out those who have their
    /// challenge. Forty join at once, and the rest at twenty a second.
    #[test]
    fn a_hundred_behind_one_address_all_join_at_the_handshake_rate() {
        let took = join_wave(100, TransportConfig::default());
        assert!((2_900..3_500).contains(&took), "joined after {took} ms");
        let fast = TransportConfig {
            handshake_burst: 200,
            ..TransportConfig::default()
        };
        assert!(join_wave(100, fast) < 200);
    }

    /// How many handshakes from `ips`, taken in turn at one instant, the limiter lets through.
    fn admitted(server: &mut Endpoint, now: NetInstant, ips: &[IpAddr], tries: usize) -> usize {
        (0..tries)
            .filter(|i| server.rate_ok(ips[i % ips.len()], now))
            .count()
    }

    fn v6(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    /// ONLN-15 moved the limiter into `SourceLimiter`. The handshake numbers are pinned here
    /// as literals, so the move, or a later change to the shared type, cannot shift them.
    #[test]
    fn the_handshake_limiter_admits_forty_then_twenty_a_second() {
        let (mut server, now) = limiter_server();
        let ip = [IpAddr::from([198, 51, 100, 9])];
        assert_eq!(admitted(&mut server, now, &ip, 1_000), 40);
        let later = NetInstant::from_secs(1_001);
        assert_eq!(admitted(&mut server, later, &ip, 1_000), 20);
        let much_later = NetInstant::from_secs(2_000);
        assert_eq!(admitted(&mut server, much_later, &ip, 1_000), 40);
        assert_eq!(server.limiter.iter().count(), 256);
    }

    /// TRAN-53: answers have a budget of the same size, and neither takes from the other.
    #[test]
    fn answers_have_a_budget_of_their_own() {
        let (mut server, now) = limiter_server();
        let ip = IpAddr::from([198, 51, 100, 9]);
        let answers = |s: &mut Endpoint, now| {
            (0..1_000)
                .filter(|_| s.response_limiter.allow(ip, now))
                .count()
        };
        assert_eq!(answers(&mut server, now), 40);
        assert_eq!(admitted(&mut server, now, &[ip], 1_000), 40);
        let later = NetInstant::from_secs(1_001);
        assert_eq!(admitted(&mut server, later, &[ip], 1_000), 20);
        assert_eq!(answers(&mut server, later), 20);
    }

    #[test]
    fn ipv6_sources_in_one_64_share_a_bucket() {
        let (mut server, now) = limiter_server();
        // 200 interface ids in one /64: the whole /64 gets one burst, not 200.
        let ips: Vec<IpAddr> = (0..200u16)
            .map(|i| v6(&format!("2001:db8:1:2:{i:x}:{i:x}:{i:x}:1")))
            .collect();
        assert_eq!(admitted(&mut server, now, &ips, 400), 40);
    }

    #[test]
    fn ipv6_sources_in_two_64s_are_limited_apart() {
        let (mut server, now) = limiter_server();
        let a = v6("2001:db8:1:2::1");
        // Find a /64 whose bucket is not `a`'s: the hash is keyed, so pick by bucket.
        let bucket = |s: &Endpoint, ip| {
            let (family, prefix) = limiter_source(ip);
            keyed_hash64(&s.limiter_key, &[&[family], &prefix]) % LIMITER_BUCKETS as u64
        };
        let b = (3..1000u16)
            .map(|n| v6(&format!("2001:db8:1:{n:x}::1")))
            .find(|ip| bucket(&server, *ip) != bucket(&server, a))
            .unwrap();
        assert_eq!(admitted(&mut server, now, &[a], 100), 40);
        assert_eq!(admitted(&mut server, now, &[b], 100), 40);
    }

    #[test]
    fn ipv4_is_keyed_by_the_whole_address() {
        let (family, prefix) = limiter_source(IpAddr::from([198, 51, 100, 7]));
        assert_eq!((family, prefix), (4, [198, 51, 100, 7, 0, 0, 0, 0]));
        assert_ne!(
            limiter_source(IpAddr::from([198, 51, 100, 7])),
            limiter_source(IpAddr::from([198, 51, 100, 8]))
        );
        // A dual-stack socket's mapped form is the same IPv4 source, not the `::/64` bucket.
        assert_eq!(
            limiter_source(v6("::ffff:198.51.100.7")),
            limiter_source(IpAddr::from([198, 51, 100, 7]))
        );
        assert_ne!(
            limiter_source(v6("::ffff:198.51.100.7")),
            limiter_source(v6("::ffff:198.51.100.8"))
        );
        // The family byte keeps an IPv6 /64 apart from an IPv4 address with the same bytes.
        let same_bytes = v6("c633:6407::1");
        assert_eq!(
            limiter_source(same_bytes).1,
            limiter_source(IpAddr::from([198, 51, 100, 7])).1
        );
        assert_ne!(
            limiter_source(same_bytes),
            limiter_source(IpAddr::from([198, 51, 100, 7]))
        );
        // One IPv4 address keeps its own burst and refill.
        let (mut server, now) = limiter_server();
        let ip = IpAddr::from([198, 51, 100, 7]);
        assert_eq!(admitted(&mut server, now, &[ip], 100), 40);
        let later = now.add_millis(1000);
        assert_eq!(admitted(&mut server, later, &[ip], 100), 20);
    }
    use crate::channel::{Channel, ChannelId};
    use crate::connection::{HandshakeRtt, CONNECTED_SENDS};
    use crate::token::{TokenMinter, TokenParams};
    use crate::wire::{ACK_HEADER_BYTES, FLAG_ACK_VALID};
    use crate::{BitWriter, SendError};

    const PROTOCOL: u64 = 0x0054_5241_4e2d_3130;

    fn layout() -> ChannelLayout {
        ChannelLayout::builder()
            .channel("events", Channel::Reliable { ordered: true }, 1)
            .build()
            .unwrap()
    }

    fn token(minter: &TokenMinter, server: SocketAddr, created: u64) -> ConnectToken {
        minter
            .mint(TokenParams {
                client_id: ClientId(1),
                server_addrs: vec![server],
                created,
                expires: created + 30,
                timeout_s: 0,
                user_data: [0; USER_DATA_BYTES],
                client_to_server_key: Key::derive("c2s", b"1"),
                server_to_client_key: Key::derive("s2c", b"1"),
                nonce: [1; 24],
            })
            .unwrap()
    }

    /// Runs the handshake for a second between a client on `client_rev` and a server on
    /// `server_rev`, with a token minted on `minter_rev`.
    fn handshake(client_rev: u16, server_rev: u16, minter_rev: u16) -> (Endpoint, Endpoint) {
        let key = Key::derive("tran-10", b"server");
        let (mut client, mut server) = loopback_pair(
            EndpointDesc::client(PROTOCOL, layout()),
            EndpointDesc::server(PROTOCOL, layout(), key),
        )
        .unwrap();
        client.set_wire_revision(client_rev);
        server.set_wire_revision(server_rev);
        let minter = TokenMinter::new(PROTOCOL, key).with_wire_revision(minter_rev);
        let mut now = NetInstant::from_secs(1_000);
        client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let mut ev = TransportEvents::default();
        for _ in 0..100 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
        }
        (client, server)
    }

    /// An unreliable channel and a reliable one, for the TRAN-12 tests.
    fn mixed_layout() -> ChannelLayout {
        ChannelLayout::builder()
            .channel("input", Channel::Unreliable, 2)
            .channel("events", Channel::Reliable { ordered: true }, 1)
            .build()
            .unwrap()
    }

    /// A connected pair on `mixed_layout`, with send budgets and the server's receive budget
    /// lifted (the TRAN-12 floods must reach the connection), and the time.
    fn connected_pair() -> (Endpoint, Endpoint, ConnectionId, ConnectionId, NetInstant) {
        connected_pair_with(1_000_000, 1_000_000)
    }

    /// [`connected_pair`] with the server's receive budget at `per_s` and `burst`.
    fn connected_pair_with(
        per_s: u32,
        burst: u32,
    ) -> (Endpoint, Endpoint, ConnectionId, ConnectionId, NetInstant) {
        connected_pair_on(&LoopbackNet::new(), per_s, burst)
    }

    /// [`connected_pair_with`] on `net`, the server at 127.0.0.1:40000.
    fn connected_pair_on(
        net: &LoopbackNet,
        per_s: u32,
        burst: u32,
    ) -> (Endpoint, Endpoint, ConnectionId, ConnectionId, NetInstant) {
        let key = Key::derive("tran-12", b"server");
        let mut desc = EndpointDesc::server(PROTOCOL, mixed_layout(), key);
        desc.config.recv_datagrams_per_s = per_s;
        desc.config.recv_burst = burst;
        let mut server =
            Endpoint::loopback(desc, net, SocketAddr::from(([127, 0, 0, 1], 40000))).unwrap();
        let mut client = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, mixed_layout()),
            net,
            SocketAddr::from(([127, 0, 0, 1], 40001)),
        )
        .unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let cid = client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let mut ev = TransportEvents::default();
        for _ in 0..100 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
        }
        let sid = server.connections().next().unwrap().id;
        client
            .connection_mut(cid)
            .unwrap()
            .set_send_budget(u32::MAX);
        server
            .connection_mut(sid)
            .unwrap()
            .set_send_budget(u32::MAX);
        (client, server, cid, sid, now)
    }

    /// TRAN-24 follow-up: after the handshake the client's round trip is its seed alone, which
    /// clock sync ignores, and the flag clears on the first data packet the server acks.
    #[test]
    fn the_handshake_only_flag_holds_until_the_first_data_ack() {
        let net = LoopbackNet::new();
        let key = Key::derive("tran-12", b"server");
        let desc = EndpointDesc::server(PROTOCOL, mixed_layout(), key);
        let mut server =
            Endpoint::loopback(desc, &net, SocketAddr::from(([127, 0, 0, 1], 40000))).unwrap();
        let mut client = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, mixed_layout()),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40001)),
        )
        .unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let cid = client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let mut ev = TransportEvents::default();
        let mut seeded = false;
        for _ in 0..20 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
            // The stats are published by a flush.
            client.flush(now).unwrap();
            let stats = client.connection(cid).unwrap().stats().clone();
            if stats.srtt_ms > 0.0 && stats.packets_acked == 0 {
                assert!(stats.rtt_handshake_only, "{stats:?}");
                seeded = true;
                break;
            }
        }
        assert!(seeded, "the client saw its seed before any ack");
        for _ in 0..20 {
            client
                .connection_mut(cid)
                .unwrap()
                .send(ChannelId(0), &[1])
                .unwrap();
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
        }
        client.flush(now).unwrap();
        let stats = client.connection(cid).unwrap().stats().clone();
        assert!(stats.packets_acked > 0, "{stats:?}");
        assert!(!stats.rtt_handshake_only, "a data ack clears it");
    }

    /// Sends `n` one-byte input messages from the client, one datagram each, all at `now`.
    fn flood(client: &mut Endpoint, cid: ConnectionId, now: NetInstant, n: usize) {
        for _ in 0..n {
            client
                .connection_mut(cid)
                .unwrap()
                .send(ChannelId(0), &[1])
                .unwrap();
            client.flush(now).unwrap();
        }
    }

    /// TRAN-17: past its receive budget a connection's datagrams are dropped unopened and
    /// counted; the budget refills at its rate, and holds at most its burst.
    #[test]
    fn a_connection_past_its_receive_budget_is_shed_unopened() {
        let (mut client, mut server, cid, sid, mut now) = connected_pair_with(2000, 500);
        let mut ev = TransportEvents::default();
        // A second idle: the bucket is full, at its burst.
        now = now.add_millis(1000);
        server.poll(now, &mut ev).unwrap();
        let before = server.counters();
        flood(&mut client, cid, now, 2000);
        server.poll(now, &mut ev).unwrap();
        let after = server.counters();
        assert_eq!(after.datagrams_received - before.datagrams_received, 2000);
        assert_eq!(ev.messages.len(), 500, "the burst opens");
        assert_eq!(after.flood_drops - before.flood_drops, 1500);
        assert_eq!(
            after.malformed_packets, before.malformed_packets,
            "not malformed"
        );
        let stats = server.connection(sid).unwrap().stats();
        assert_eq!(stats.rate_limited_drops, 1500);
        // 100 ms later: 200 more open.
        now = now.add_millis(100);
        flood(&mut client, cid, now, 1000);
        server.poll(now, &mut ev).unwrap();
        assert_eq!(ev.messages.len(), 200);
        assert!(
            server.connection(sid).unwrap().is_connected(),
            "shed, not disconnected"
        );
        // The client never applies a budget to the server.
        let mut client_ev = TransportEvents::default();
        for _ in 0..2000 {
            server
                .connection_mut(sid)
                .unwrap()
                .send(ChannelId(0), &[2])
                .unwrap();
            server.flush(now).unwrap();
        }
        client.poll(now, &mut client_ev).unwrap();
        assert_eq!(client_ev.messages.len(), 2000);
        assert_eq!(client.counters().flood_drops, 0);
    }

    /// TRAN-17: an honest client never loses a datagram to the receive budget at the defaults:
    /// 240 frames a second, an input message and a flush each frame, over `cross_continent`
    /// with a 300 ms outage every 5 s, and the server stalling for 250 ms every 3 s.
    #[test]
    fn an_honest_client_is_never_shed_at_the_defaults() {
        honest_client(240, 0);
    }

    /// The same at 1,000 frames a second with a 256 KB reliable transfer running.
    #[test]
    fn an_honest_1000_fps_client_with_a_transfer_is_never_shed() {
        honest_client(1000, 256 * 1024);
    }

    /// 30 s of an honest client at `fps`, sending `transfer` bytes reliably in 8 KB messages
    /// alongside its inputs; asserts no datagram was shed.
    fn honest_client(fps: u64, transfer: usize) {
        let key = Key::derive("tran-17", b"server");
        let net = LoopbackNet::new();
        let server_desc = EndpointDesc::server(PROTOCOL, mixed_layout(), key);
        let defaults = (
            server_desc.config.recv_datagrams_per_s,
            server_desc.config.recv_burst,
        );
        assert_eq!(defaults, (2000, 500));
        let mut server =
            Endpoint::loopback(server_desc, &net, SocketAddr::from(([127, 0, 0, 1], 40000)))
                .unwrap();
        let mut desc = EndpointDesc::client(PROTOCOL, mixed_layout());
        let mut link = crate::NetConditioner::profile("cross_continent").unwrap();
        for l in [&mut link.upstream, &mut link.downstream] {
            l.outages = (1..6)
                .map(|k| crate::sim::Outage {
                    start_s: 5.0 * k as f32,
                    duration_s: 0.3,
                })
                .collect();
        }
        desc.conditioner = Some(link);
        let mut client =
            Endpoint::loopback(desc, &net, SocketAddr::from(([127, 0, 0, 1], 40001))).unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let cid = client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let (mut ev, mut cev) = (TransportEvents::default(), TransportEvents::default());
        let mut next_tick = now;
        let (mut inputs, mut chunks_in) = (0, 0);
        let chunk = vec![5u8; 8 * 1024];
        let mut chunks_left = transfer / chunk.len();
        let frames = 30 * fps;
        let frame_us = 1_000_000 / fps;
        for frame in 0..frames {
            now = now.add_micros(frame_us);
            if client.connection(cid).is_some_and(|c| c.is_connected()) {
                let conn = client.connection_mut(cid).unwrap();
                let _ = conn.send(ChannelId(0), &frame.to_le_bytes());
                if chunks_left > 0 && conn.send(ChannelId(1), &chunk).is_ok() {
                    chunks_left -= 1;
                }
            }
            client.flush(now).unwrap();
            client.poll(now, &mut cev).unwrap();
            if now >= next_tick {
                server.poll(now, &mut ev).unwrap();
                inputs += ev
                    .messages
                    .iter()
                    .filter(|m| m.channel == ChannelId(0))
                    .count();
                chunks_in += ev
                    .messages
                    .iter()
                    .filter(|m| m.channel == ChannelId(1))
                    .count();
                server.flush(now).unwrap();
                // A 60 Hz tick, with a 250 ms stall every 3 s.
                let second = frame / fps;
                let stall = second % 3 == 2 && frame % fps == 0;
                next_tick = now.add_micros(if stall { 250_000 } else { 16_667 });
            }
        }
        let sid = server.connections().next().unwrap().id;
        assert!(server.connection(sid).unwrap().is_connected());
        assert!(
            inputs as u64 > frames * 8 / 10,
            "{inputs} of {frames} inputs arrived"
        );
        assert_eq!(chunks_in, transfer / chunk.len(), "the transfer arrived");
        assert_eq!(
            server.connection(sid).unwrap().stats().rate_limited_drops,
            0
        );
        assert_eq!(server.counters().flood_drops, 0);
    }

    /// Captures the client's next one-message datagram before the server reads it.
    fn capture(
        client: &mut Endpoint,
        server: &mut Endpoint,
        cid: ConnectionId,
        now: NetInstant,
    ) -> Vec<u8> {
        flood(client, cid, now, 1);
        let mut datagram = vec![0u8; 1500];
        let (n, _) = server.io.recv(now, &mut datagram).unwrap().unwrap();
        datagram.truncate(n);
        datagram
    }

    /// Batch 14 done sweep, A5.2: the counters a peer drives without spending its budget
    /// saturate instead of wrapping (or panicking a debug server) at `u32::MAX`.
    #[test]
    fn peer_driven_counters_saturate() {
        let (mut client, mut server, cid, sid, mut now) = connected_pair_with(2000, 500);
        let mut ev = TransportEvents::default();
        now = now.add_millis(1000);
        server.poll(now, &mut ev).unwrap();
        let datagram = capture(&mut client, &mut server, cid, now);
        let to = server.local_addr();
        client.io.send(now, to, &datagram).unwrap();
        server.poll(now, &mut ev).unwrap();
        assert_eq!(ev.messages.len(), 1);
        let stats = &mut server.connection_mut(sid).unwrap().stats;
        stats.replays_rejected = u32::MAX;
        stats.malformed_packets = u32::MAX;
        // A replay fails the window: its counter would step past u32::MAX.
        client.io.send(now, to, &datagram).unwrap();
        server.poll(now, &mut ev).unwrap();
        assert!(ev.messages.is_empty());
        let stats = server.connection(sid).unwrap().stats();
        assert_eq!(stats.replays_rejected, u32::MAX);
        assert_eq!(stats.malformed_packets, u32::MAX);
        // A fresh datagram with its tag altered passes the window and fails the AEAD: the
        // malformed count would step past u32::MAX there too.
        let mut forged = capture(&mut client, &mut server, cid, now);
        *forged.last_mut().unwrap() ^= 1;
        client.io.send(now, to, &forged).unwrap();
        server.poll(now, &mut ev).unwrap();
        assert!(ev.messages.is_empty());
        let stats = server.connection(sid).unwrap().stats();
        assert_eq!(stats.replays_rejected, u32::MAX);
        assert_eq!(stats.malformed_packets, u32::MAX);
    }

    /// TRAN-17: from the client's own address, replays of a datagram already opened and
    /// datagrams with random sequences fail the cleartext checks and spend nothing (the off-path
    /// model: an attacker who knows the address and the id but not the sequence).
    #[test]
    fn replays_and_random_sequences_from_the_peers_address_spend_nothing() {
        let (mut client, mut server, cid, sid, mut now) = connected_pair_with(2000, 500);
        let mut ev = TransportEvents::default();
        now = now.add_millis(1000);
        server.poll(now, &mut ev).unwrap();
        let datagram = capture(&mut client, &mut server, cid, now);
        let to = server.local_addr();
        // Delivered once: it opens.
        client.io.send(now, to, &datagram).unwrap();
        server.poll(now, &mut ev).unwrap();
        assert_eq!(ev.messages.len(), 1);
        // 8,000 replays from the client's own socket.
        for _ in 0..8000 {
            client.io.send(now, to, &datagram).unwrap();
        }
        server.poll(now, &mut ev).unwrap();
        assert!(ev.messages.is_empty());
        // 8,000 with the id and the address but random sequences (seeded).
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut forged = datagram.clone();
        for _ in 0..8000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            forged[4..8].copy_from_slice(&(x as u32).to_le_bytes());
            client.io.send(now, to, &forged).unwrap();
        }
        server.poll(now, &mut ev).unwrap();
        assert!(ev.messages.is_empty());
        let stats = server.connection(sid).unwrap().stats();
        assert_eq!(stats.rate_limited_drops, 0);
        assert!(stats.replays_rejected >= 8000);
        // The budget is whole: the client's next 499 all open (one token went to the first).
        flood(&mut client, cid, now, 499);
        server.poll(now, &mut ev).unwrap();
        assert_eq!(ev.messages.len(), 499);
        assert_eq!(
            server.connection(sid).unwrap().stats().rate_limited_drops,
            0
        );
    }

    /// TRAN-17's refill clamps: a stamp earlier than the last refills nothing, and a stamp from
    /// the future refills only up to the poll's `now`, so it never starves what comes after.
    #[test]
    fn the_receive_budget_never_refills_backwards_or_past_now() {
        let (_client, mut server, _cid, sid, now) = connected_pair_with(2000, 500);
        let conn = server.connection_mut(sid).unwrap();
        // A second after the handshake the bucket is full; drain it.
        let now = now.add_millis(1000);
        let spent = (0..600)
            .filter(|_| conn.spend_recv(now, now, 2000, 500))
            .count();
        assert_eq!(spent, 500);
        // A stamp 100 ms earlier, polled 1 ms later: nothing refills.
        let later = now.add_millis(1);
        let early = NetInstant(now.0 - 100_000);
        assert!(!conn.spend_recv(early, later, 2000, 500));
        // A stamp an hour ahead counts as the poll's `now` (1 ms: 2 tokens)...
        let future = now.add_millis(3_600_000);
        let opened = (0..10)
            .filter(|_| conn.spend_recv(future, later, 2000, 500))
            .count();
        assert_eq!(opened, 2);
        // ...so a second later the honest datagrams find a full bucket.
        let next = later.add_millis(1000);
        let opened = (0..600)
            .filter(|_| conn.spend_recv(next, next, 2000, 500))
            .count();
        assert_eq!(opened, 500);
    }

    /// TRAN-17: datagrams that name a connection's id from another address are refused before
    /// its receive budget, so a spoofer cannot spend it.
    #[test]
    fn a_spoofed_id_never_spends_a_connections_budget() {
        let net = LoopbackNet::new();
        let (mut client, mut server, cid, sid, mut now) = connected_pair_on(&net, 2000, 500);
        let mut ev = TransportEvents::default();
        now = now.add_millis(1000);
        server.poll(now, &mut ev).unwrap();
        // Capture one of the client's real datagrams, then replay it from another socket.
        flood(&mut client, cid, now, 1);
        let mut datagram = vec![0u8; 1500];
        let (n, _) = server.io.recv(now, &mut datagram).unwrap().unwrap();
        datagram.truncate(n);
        let mut spoofer = net
            .socket(SocketAddr::from(([127, 0, 0, 1], 49_999)))
            .unwrap();
        for _ in 0..8000 {
            spoofer.send(now, server.local_addr(), &datagram).unwrap();
        }
        server.poll(now, &mut ev).unwrap();
        assert_eq!(
            server.connection(sid).unwrap().stats().rate_limited_drops,
            0
        );
        assert_eq!(server.counters().flood_drops, 0);
        // The real client's next 500 all open.
        flood(&mut client, cid, now, 500);
        server.poll(now, &mut ev).unwrap();
        assert_eq!(ev.messages.len(), 500);
    }

    /// TRAN-12 (reviews/tran12-expansion-review.md, R1 to R3): after a flood of 8,192 datagrams
    /// in one poll and a 256 KB reliable message, every free list is within its cap and holds no
    /// buffer past its size.
    #[test]
    fn free_lists_stay_bounded() {
        let (mut client, mut server, cid, sid, mut now) = connected_pair();
        let mut ev = TransportEvents::default();
        for _ in 0..8192 {
            now = now.add_micros(100);
            client
                .connection_mut(cid)
                .unwrap()
                .send(ChannelId(0), &[1])
                .unwrap();
            client.flush(now).unwrap();
        }
        server.poll(now, &mut ev).unwrap();
        assert!(ev.messages.len() >= 8192, "{}", ev.messages.len());
        // The next poll takes the flood's payloads back.
        server.poll(now, &mut ev).unwrap();
        let big = vec![3u8; 256 * 1024];
        client
            .connection_mut(cid)
            .unwrap()
            .send(ChannelId(1), &big)
            .unwrap();
        let mut got = false;
        for _ in 0..2000 {
            now = now.add_millis(5);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            got |= ev.messages.iter().any(|m| m.payload.len() == big.len());
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
            if got
                && client
                    .connection(cid)
                    .unwrap()
                    .stats()
                    .unacked_reliable_bytes
                    == 0
            {
                break;
            }
        }
        assert!(got, "the 256 KB message arrived");
        server.poll(now, &mut ev).unwrap();
        for e in [&mut client, &mut server] {
            let (datagrams, payloads) = e.free_lists();
            assert!(datagrams.len() <= SPARE_DATAGRAMS && datagrams.sizes_bounded());
            assert!(payloads.len() <= SPARE_PAYLOADS && payloads.sizes_bounded());
        }
        assert!(server.free_lists().1.len() > 0);
        for (e, id) in [(&mut client, cid), (&mut server, sid)] {
            let bodies = e.connection_mut(id).unwrap().spare_bodies();
            assert!(bodies.len() <= crate::connection::SPARE_BODIES);
            assert!(bodies.sizes_bounded());
        }
    }

    /// BEH-10 S1: a local seat is never a transport id, allocation never returns one, and an
    /// endpoint given a seat (even one whose low bits name a live slot) finds no connection, so
    /// a stray send or kick on a seat cannot touch a real client.
    #[test]
    fn a_local_seat_is_never_a_connection() {
        const {
            assert!(MAX_TRANSPORT_ID < ConnectionId::LOCAL_SEAT_BASE);
            // Transport ids fit the 24-bit header field.
            assert!(MAX_TRANSPORT_ID < 1 << 24);
        }
        let seat = ConnectionId::local_seat(3, 7);
        assert!(seat.is_local_seat());
        assert_eq!(seat.seat(), Some((3, 7)));
        assert_ne!(ConnectionId::local_seat(3, 8), seat);
        assert!(
            seat > ConnectionId(MAX_TRANSPORT_ID),
            "seats sort after every client"
        );
        let (_client, mut server, _cid, sid, _now) = connected_pair();
        assert!(!sid.is_local_seat() && sid.seat().is_none());
        // A seat whose low bits are the live connection's slot.
        let slot = Endpoint::slot_of(sid) as u32;
        let aliased = ConnectionId(ConnectionId::LOCAL_SEAT_BASE | slot);
        for id in [seat, aliased] {
            assert!(server.connection(id).is_none());
            assert!(server.connection_mut(id).is_none());
            assert!(server.packet_log(id, 1_000_000).is_none());
            server.disconnect(id, DisconnectReason::Kicked);
        }
        assert!(server.connection(sid).unwrap().is_connected());
        // Every generation of every slot transport hands out stays below the seats.
        let mut ids = 0;
        while let Some((slot, id)) = server.allocate() {
            assert!(!id.is_local_seat(), "{id:?}");
            server.free.push(slot);
            server.active -= 1;
            ids += 1;
            if ids > 3 * 1023 {
                break;
            }
        }
        assert!(ids > 1023, "the generations wrapped");
    }

    /// TRAN-12 review B1: `send` and `send_with` refuse a connection that is not connected, on
    /// a client still connecting and on a server connection after `disconnect`.
    #[test]
    fn send_refuses_a_connection_that_is_not_connected() {
        let key = Key::derive("tran-12", b"server");
        let (mut client, server) = loopback_pair(
            EndpointDesc::client(PROTOCOL, mixed_layout()),
            EndpointDesc::server(PROTOCOL, mixed_layout(), key),
        )
        .unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let now = NetInstant::from_secs(1_000);
        let cid = client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let conn = client.connection_mut(cid).unwrap();
        assert!(!conn.is_connected());
        for ch in [ChannelId(0), ChannelId(1)] {
            assert_eq!(conn.send(ch, &[1]), Err(SendError::NotConnected));
            assert_eq!(
                conn.send_with(ch, 8, |w| w.write_bits(1, 1)),
                Err(SendError::NotConnected)
            );
        }
        let (_client, mut server, _cid, sid, _now) = connected_pair();
        server.disconnect(sid, DisconnectReason::Closed);
        let conn = server.connection_mut(sid).unwrap();
        for ch in [ChannelId(0), ChannelId(1)] {
            assert_eq!(conn.send(ch, &[1]), Err(SendError::NotConnected));
            assert_eq!(
                conn.send_with(ch, 8, |w| w.write_bits(1, 1)),
                Err(SendError::NotConnected)
            );
        }
    }

    /// TRAN-11 review R6: a probe's padding is zeros, even when every pooled buffer and the
    /// body scratch held other bytes.
    #[test]
    fn probe_padding_is_zero_after_a_pooled_buffer_held_data() {
        let (mut client, mut server, cid, sid, mut now) = connected_pair();
        let mut ev = TransportEvents::default();
        // Full-size 0xAA payloads through the server's buffers.
        let max = server.connection(sid).unwrap().max_unreliable_bytes();
        for _ in 0..4 {
            now = now.add_millis(10);
            let conn = server.connection_mut(sid).unwrap();
            for _ in 0..4 {
                conn.send(ChannelId(0), &vec![0xAA; max]).unwrap();
            }
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
        }
        // And every spare datagram buffer holds 0xAA bytes past its length.
        let (datagrams, _) = server.free_lists();
        for _ in 0..SPARE_DATAGRAMS {
            let mut d = datagrams.take();
            d.resize(MAX_DATAGRAM, 0xAA);
            datagrams.give(d);
        }
        now = now.add_millis(10);
        let conn = server.connection_mut(sid).unwrap();
        conn.restart_pmtu();
        let mut out = Vec::new();
        let mut spare = std::mem::take(&mut server.spare_datagrams);
        server
            .connection_mut(sid)
            .unwrap()
            .flush(now, &mut out, &mut spare);
        let mut probes = 0;
        for d in &mut out {
            let header = Header::read(d).unwrap();
            if header.flags & FLAG_PROBE == 0 {
                continue;
            }
            probes += 1;
            let (_, tag_at) = client
                .connection_mut(cid)
                .unwrap()
                .screen_open(now, &header, d)
                .unwrap();
            let padding = &d[HEADER_BYTES + ACK_HEADER_BYTES..tag_at];
            assert!(!padding.is_empty());
            assert!(padding.iter().all(|&b| b == 0), "probe padding is not zero");
        }
        assert_eq!(probes, 1);
    }

    /// TRAN-12 R2: `send_with` on a recycled body writes the bits asked for and zeros after
    /// them, never the body's old bytes.
    #[test]
    fn send_with_on_a_recycled_body_writes_no_old_bits() {
        let (mut client, mut server, _cid, sid, mut now) = connected_pair();
        let mut ev = TransportEvents::default();
        let conn = server.connection_mut(sid).unwrap();
        let bodies = conn.spare_bodies();
        let size = usize::from(TransportConfig::default().mtu);
        for _ in 0..crate::connection::SPARE_BODIES {
            let mut b = Vec::with_capacity(size);
            b.resize(size, 0xFF);
            bodies.give(b);
        }
        conn.send_with(ChannelId(0), 64, |w| w.write_bits(0b101, 3))
            .unwrap();
        now = now.add_millis(10);
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
        let msgs: Vec<_> = ev
            .messages
            .iter()
            .filter(|m| m.channel == ChannelId(0))
            .collect();
        assert_eq!(msgs.len(), 1);
        let mut expected = [0u8; 1];
        let mut w = BitWriter::new(&mut expected);
        w.write_bits(0b101, 3).unwrap();
        let used = w.finish();
        assert_eq!(msgs[0].payload, expected[..used]);
    }

    #[test]
    fn wire_revision_mismatch_fails_authentication() {
        let w = WIRE_REVISION;
        // The control: everyone on one revision connects.
        let (client, server) = handshake(w, w, w);
        assert_eq!((client.connected_count(), server.connected_count()), (1, 1));

        // A backend on another revision: the server cannot open its tokens.
        let (client, server) = handshake(w + 1, w, w + 1);
        assert!(
            server.counters().tokens_refused > 0,
            "{:?}",
            server.counters()
        );
        assert_eq!(server.counters().challenges_sent, 0);
        assert_eq!((client.connected_count(), server.active), (0, 0));

        // A client on another revision: the server's challenge does not authenticate.
        let (client, server) = handshake(w + 1, w, w);
        assert!(server.counters().challenges_sent > 0);
        assert!(
            client.counters().malformed_packets > 0,
            "{:?}",
            client.counters()
        );
        assert_eq!((client.connected_count(), server.active), (0, 0));

        // A server on another revision refuses tokens from this revision's backend.
        let (client, server) = handshake(w, w + 1, w);
        assert!(server.counters().tokens_refused > 0);
        assert_eq!((client.connected_count(), server.active), (0, 0));
    }

    // TRAN-13 (reviews/tran13-expansion-review.md, R4): the used-token cache fails closed.

    /// A token with its own nonce, and so its own id and keys.
    fn token_n(minter: &TokenMinter, server: SocketAddr, created: u64, n: u8) -> ConnectToken {
        minter
            .mint(TokenParams {
                client_id: ClientId(u64::from(n)),
                server_addrs: vec![server],
                created,
                expires: created + 30,
                timeout_s: 0,
                user_data: [0; USER_DATA_BYTES],
                client_to_server_key: Key::derive("c2s", &[n]),
                server_to_client_key: Key::derive("s2c", &[n]),
                nonce: [n; 24],
            })
            .unwrap()
    }

    const SERVER_ADDR: SocketAddr =
        SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 40_000);

    fn client_addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    /// A datagram socket that records what it sends.
    struct Tap {
        inner: crate::io::LoopbackIo,
        sent: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    impl DatagramIo for Tap {
        fn send(
            &mut self,
            now: NetInstant,
            to: SocketAddr,
            data: &[u8],
        ) -> Result<(), TransportError> {
            self.sent.lock().unwrap().push(data.to_vec());
            self.inner.send(now, to, data)
        }

        fn recv(
            &mut self,
            now: NetInstant,
            buf: &mut [u8],
        ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
            self.inner.recv(now, buf)
        }

        fn local_addr(&self) -> SocketAddr {
            self.inner.local_addr()
        }
    }

    type Sent = Arc<std::sync::Mutex<Vec<Vec<u8>>>>;

    fn tapped(desc: EndpointDesc, net: &LoopbackNet, addr: SocketAddr) -> (Endpoint, Sent) {
        let sent = Sent::default();
        let io = Tap {
            inner: net.socket(addr).unwrap(),
            sent: Arc::clone(&sent),
        };
        (Endpoint::new(desc, Box::new(io)).unwrap(), sent)
    }

    /// A server with a used-token cache of `cap`, on `net`.
    fn cache_server(net: &LoopbackNet, key: Key, cap: usize) -> (Endpoint, Sent) {
        let (mut server, sent) = tapped(
            EndpointDesc::server(PROTOCOL, layout(), key),
            net,
            SERVER_ADDR,
        );
        server.set_used_token_cap(cap);
        (server, sent)
    }

    /// Runs `client` against `server` for half a second; returns the client's disconnect
    /// reasons.
    fn pump(
        client: &mut Endpoint,
        server: &mut Endpoint,
        now: &mut NetInstant,
    ) -> Vec<DisconnectReason> {
        let mut ev = TransportEvents::default();
        let mut reasons = Vec::new();
        for _ in 0..50 {
            *now = now.add_millis(10);
            client.flush(*now).unwrap();
            server.poll(*now, &mut ev).unwrap();
            server.flush(*now).unwrap();
            client.poll(*now, &mut ev).unwrap();
            reasons.extend(ev.disconnected.iter().map(|(_, r)| *r));
        }
        reasons
    }

    /// Connects token `n` from `port`; returns the client and whether it connected.
    fn try_connect(
        net: &LoopbackNet,
        server: &mut Endpoint,
        minter: &TokenMinter,
        n: u8,
        created: u64,
        port: u16,
        now: &mut NetInstant,
    ) -> (Endpoint, bool, Vec<DisconnectReason>) {
        let (mut client, _) = tapped(
            EndpointDesc::client(PROTOCOL, layout()),
            net,
            client_addr(port),
        );
        client
            .connect(*now, token_n(minter, SERVER_ADDR, created, n))
            .unwrap();
        let reasons = pump(&mut client, server, now);
        let connected = client.connected_count() == 1;
        (client, connected, reasons)
    }

    /// Closes every server connection and lets the slots free.
    fn disconnect_all(server: &mut Endpoint, now: &mut NetInstant) {
        let ids: Vec<ConnectionId> = server.connections().map(|c| c.id).collect();
        for id in ids {
            server.disconnect(id, DisconnectReason::Closed);
        }
        let mut ev = TransportEvents::default();
        for _ in 0..10 {
            *now = now.add_millis(10);
            server.flush(*now).unwrap();
            server.poll(*now, &mut ev).unwrap();
        }
        assert_eq!(server.active, 0);
    }

    /// A server whose layout differs from `layout()` only in its `euc.input` schema, and a client
    /// on `layout()` plus that schema with another value, stepped until the server has sent its
    /// `Denied`; the client has not read it yet. Returns the client, the server, the server's
    /// sent datagrams and the time.
    fn denied_by_layout(net: &LoopbackNet) -> (Endpoint, Endpoint, Sent, NetInstant) {
        let key = Key::derive("input-09", b"server");
        let with = |hash| {
            ChannelLayout::builder()
                .channel("events", Channel::Reliable { ordered: true }, 1)
                .schema("euc.input", hash)
                .build()
                .unwrap()
        };
        let (mut server, sent) = tapped(
            EndpointDesc::server(PROTOCOL, with(1), key),
            net,
            SERVER_ADDR,
        );
        let (mut client, _) = tapped(
            EndpointDesc::client(PROTOCOL, with(2)),
            net,
            client_addr(1_009),
        );
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        client
            .connect(now, token_n(&minter, SERVER_ADDR, now.as_secs(), 9))
            .unwrap();
        let mut ev = TransportEvents::default();
        // Request, challenge, response, then the server's `Denied`.
        for _ in 0..2 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            if server.counters().layout_mismatch == 0 {
                client.poll(now, &mut ev).unwrap();
            }
        }
        assert_eq!(server.counters().layout_mismatch, 1);
        (client, server, sent, now)
    }

    /// The server's last datagram, a `Denied`, opened with the token's server-to-client key.
    fn open_denied(server: &Endpoint, sent: &Sent) -> (Vec<u8>, Vec<u8>) {
        let datagram = sent.lock().unwrap().last().unwrap().clone();
        let header = Header::read(&datagram).unwrap();
        assert_eq!(header.kind, PacketType::Denied);
        let aad = server.handshake_aad(&datagram, &[]);
        let mut body = datagram[HEADER_BYTES..datagram.len() - TAG_BYTES].to_vec();
        let mut tag = [0u8; TAG_BYTES];
        tag.copy_from_slice(&datagram[datagram.len() - TAG_BYTES..]);
        let key = PacketKey::new(&Key::derive("s2c", &[9]));
        assert!(key.open(
            u64::from(header.seq_low),
            PacketType::Denied as u8,
            Direction::ServerToClient,
            &aad,
            &mut body,
            &tag
        ));
        (datagram, body)
    }

    #[test]
    fn layout_mismatch_denied_carries_code_7() {
        let net = LoopbackNet::new();
        let (_client, server, sent, _) = denied_by_layout(&net);
        let (datagram, body) = open_denied(&server, &sent);
        assert_eq!(body, [7]);
        assert_eq!(
            datagram.len(),
            25,
            "8 header bytes, 1 reason byte, a 16-byte tag"
        );
        assert_eq!(server.counters().handshakes_denied, 1);
        assert_eq!(server.counters().connections_opened, 0);
    }

    #[test]
    fn an_unknown_denied_code_reads_as_protocol_error() {
        // What a peer built before code 7 does with it.
        let net = LoopbackNet::new();
        let (mut client, server, sent, now) = denied_by_layout(&net);
        let (mut datagram, _) = open_denied(&server, &sent);
        let header = Header::read(&datagram).unwrap();
        let aad = server.handshake_aad(&datagram, &[]);
        let mut body = [0xFF];
        let tag = PacketKey::new(&Key::derive("s2c", &[9]))
            .seal(
                u64::from(header.seq_low),
                PacketType::Denied as u8,
                Direction::ServerToClient,
                &aad,
                &mut body,
            )
            .unwrap();
        datagram[HEADER_BYTES] = body[0];
        datagram[HEADER_BYTES + 1..].copy_from_slice(&tag);
        assert!(client.on_denied(SERVER_ADDR, &header, &mut datagram));
        let mut ev = TransportEvents::default();
        client.poll(now.add_millis(10), &mut ev).unwrap();
        let reasons: Vec<DisconnectReason> = ev.disconnected.iter().map(|(_, r)| *r).collect();
        assert_eq!(
            reasons,
            [DisconnectReason::ProtocolError],
            "the forged Denied is read, not dropped"
        );
        assert_eq!(client.connected_count(), 0);
    }

    #[test]
    fn a_full_token_cache_refuses_and_never_readmits_an_earlier_token() {
        let key = Key::derive("tran-13", b"server");
        let net = LoopbackNet::new();
        let (mut server, _) = cache_server(&net, key, 4);
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let created = now.as_secs();
        for n in 1..=4 {
            let (_c, ok, _) = try_connect(
                &net,
                &mut server,
                &minter,
                n,
                created,
                1_000 + u16::from(n),
                &mut now,
            );
            assert!(ok, "token {n}");
        }
        disconnect_all(&mut server, &mut now);
        assert!(server.used_tokens.is_full());
        let opened = server.counters().connections_opened;
        let free = server.free.len();

        // A fifth token: Denied(ServerFull), no slot taken.
        let (_c, ok, reasons) =
            try_connect(&net, &mut server, &minter, 5, created, 1_005, &mut now);
        assert!(!ok);
        assert_eq!(reasons, vec![DisconnectReason::ServerFull]);
        let c = server.counters();
        assert_eq!(c.token_cache_full, 1);
        assert_eq!(c.connections_opened, opened);
        assert_eq!(server.free.len(), free);
        assert_eq!(server.active, 0);

        // Each earlier token, still unexpired, is refused from its own address and a new one.
        for n in 1..=4u8 {
            for port in [1_000 + u16::from(n), 2_000 + u16::from(n)] {
                let refused = server.counters().tokens_refused;
                let (_c, ok, _) =
                    try_connect(&net, &mut server, &minter, n, created, port, &mut now);
                assert!(!ok, "token {n} from {port}");
                assert!(server.counters().tokens_refused > refused);
            }
        }
        assert_eq!(server.counters().connections_opened, opened);
        assert_eq!(server.counters().token_cache_full, 1);
        // Nothing was evicted.
        assert_eq!(server.used_tokens.len(), 4);
        let ids: Vec<u64> = (1..=4u8).map(|n| token_id(&[n; 24])).collect();
        for id in ids {
            assert!(server.used_tokens.used_from(id).is_some());
        }
    }

    #[test]
    fn a_full_token_cache_still_answers_a_connected_clients_repeated_response() {
        let key = Key::derive("tran-13", b"server");
        let net = LoopbackNet::new();
        let (mut server, server_sent) = cache_server(&net, key, 1);
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let (mut client, client_sent) = tapped(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            client_addr(1_001),
        );
        client
            .connect(now, token_n(&minter, SERVER_ADDR, now.as_secs(), 1))
            .unwrap();
        pump(&mut client, &mut server, &mut now);
        assert_eq!(client.connected_count(), 1);
        assert!(server.used_tokens.is_full());

        let response_len = HEADER_BYTES + COOKIE_BYTES + 8 + TAG_BYTES;
        let mut response = client_sent
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.len() == response_len)
            .cloned()
            .expect("the client sent a challenge response");
        let before = server.counters();
        server_sent.lock().unwrap().clear();
        let mut ev = TransportEvents::default();
        server.handle(now, now, client_addr(1_001), &mut response, &mut ev);
        server.flush(now).unwrap();
        let after = server.counters();
        assert_eq!(after.token_cache_full, before.token_cache_full);
        assert_eq!(after.handshakes_denied, before.handshakes_denied);
        assert_eq!(after.tokens_refused, before.tokens_refused);
        let kinds: Vec<PacketType> = server_sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|d| Header::read(d).map(|h| h.kind))
            .collect();
        assert!(kinds.contains(&PacketType::Connected), "{kinds:?}");
        assert!(!kinds.contains(&PacketType::Denied), "{kinds:?}");
    }

    #[test]
    fn a_used_token_is_remembered_until_the_second_it_expires() {
        let key = Key::derive("tran-13", b"server");
        let net = LoopbackNet::new();
        let (mut server, _) = cache_server(&net, key, 1);
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let created = now.as_secs();
        let expires = created + 30;
        let (_c, ok, _) = try_connect(&net, &mut server, &minter, 1, created, 1_001, &mut now);
        assert!(ok);
        drop(_c);
        disconnect_all(&mut server, &mut now);

        // One second before expiry: remembered, and refused from a new address.
        now = NetInstant::from_secs(expires - 1);
        let refused = server.counters().tokens_refused;
        let (_c, ok, _) = try_connect(&net, &mut server, &minter, 1, created, 2_001, &mut now);
        assert!(!ok);
        assert!(server.counters().tokens_refused > refused);
        assert!(server.used_tokens.used_from(token_id(&[1; 24])).is_some());
        drop(_c);

        // At expiry the server refuses the token itself: the client sends its request at
        // exactly `expires`.
        now = NetInstant::from_secs(expires - 1).add_millis(990);
        let refused = server.counters().tokens_refused;
        let challenges = server.counters().challenges_sent;
        let (_c, ok, _) = try_connect(&net, &mut server, &minter, 1, created, 3_001, &mut now);
        assert!(!ok);
        assert!(server.counters().tokens_refused > refused);
        assert_eq!(server.counters().challenges_sent, challenges);
        drop(_c);

        // The entry is pruned on the next handshake: a new token connects into the freed space.
        now = NetInstant::from_secs(expires);
        let (_c, ok, _) = try_connect(&net, &mut server, &minter, 2, expires, 4_001, &mut now);
        assert!(ok);
        assert_eq!(server.used_tokens.used_from(token_id(&[1; 24])), None);
        assert!(server.used_tokens.used_from(token_id(&[2; 24])).is_some());
        assert_eq!(server.counters().token_cache_full, 0);
    }

    #[test]
    fn the_token_cache_cap_is_65536() {
        assert_eq!(crate::used_tokens::USED_TOKENS, 65_536);
        let key = Key::derive("tran-13", b"server");
        let (_, server) = loopback_pair(
            EndpointDesc::client(PROTOCOL, layout()),
            EndpointDesc::server(PROTOCOL, layout(), key),
        )
        .unwrap();
        assert_eq!(server.used_tokens.cap(), crate::used_tokens::USED_TOKENS);
    }

    // TRAN-15 (reviews/tran15-expansion-review.md): each datagram's own receive time.

    #[test]
    fn stamps_outside_the_poll_fall_back_to_now() {
        let t = |ms: u64| NetInstant::from_millis(ms);
        // First poll: the floor is `now`, so only `now` itself is in range.
        let floor = poll_floor(None, t(100));
        assert_eq!(floor, t(100));
        assert_eq!(arrival(t(90), floor, t(100)), t(100));
        assert_eq!(arrival(t(100), floor, t(100)), t(100));
        // In range: kept; past `now` or below the previous poll: `now`, never the floor.
        let floor = poll_floor(Some(t(100)), t(116));
        assert_eq!(arrival(t(104), floor, t(116)), t(104));
        assert_eq!(arrival(t(100), floor, t(116)), t(100));
        assert_eq!(arrival(t(117), floor, t(116)), t(116));
        assert_eq!(arrival(t(99), floor, t(116)), t(116));
        // The clock went back: the floor is `now`.
        let floor = poll_floor(Some(t(200)), t(150));
        assert_eq!(floor, t(150));
        assert_eq!(arrival(t(140), floor, t(150)), t(150));
        assert_eq!(arrival(t(160), floor, t(150)), t(150));
    }

    /// Loopback with every datagram stamped by `stamp(now)`.
    struct StampIo {
        inner: crate::io::LoopbackIo,
        stamp: fn(NetInstant) -> NetInstant,
    }

    impl DatagramIo for StampIo {
        fn send(
            &mut self,
            now: NetInstant,
            to: SocketAddr,
            data: &[u8],
        ) -> Result<(), TransportError> {
            self.inner.send(now, to, data)
        }
        fn recv(
            &mut self,
            now: NetInstant,
            buf: &mut [u8],
        ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
            self.inner.recv(now, buf)
        }
        fn recv_stamped(
            &mut self,
            now: NetInstant,
            buf: &mut [u8],
        ) -> Result<Option<(usize, SocketAddr, NetInstant)>, TransportError> {
            Ok(self
                .inner
                .recv(now, buf)?
                .map(|(n, from)| (n, from, (self.stamp)(now))))
        }
        fn local_addr(&self) -> SocketAddr {
            self.inner.local_addr()
        }
    }

    /// The server's `received_at` for client messages once connected, with the server's IO
    /// stamping by `stamp`; each poll is 10 ms after the last.
    fn server_arrivals(stamp: fn(NetInstant) -> NetInstant) -> Vec<(NetInstant, NetInstant)> {
        let net = LoopbackNet::new();
        let io = StampIo {
            inner: net.socket(SERVER_ADDR).unwrap(),
            stamp,
        };
        let key = Key::derive("tran-15", b"server");
        let mut server =
            Endpoint::new(EndpointDesc::server(PROTOCOL, layout(), key), Box::new(io)).unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let (mut client, ok, _) = try_connect(
            &net,
            &mut server,
            &minter,
            1,
            now.as_secs(),
            1_001,
            &mut now,
        );
        assert!(ok);
        let id = client.connections().next().unwrap().id;
        let mut ev = TransportEvents::default();
        let mut got = Vec::new();
        for _ in 0..5 {
            now = now.add_millis(10);
            client
                .connection_mut(id)
                .unwrap()
                .send(ChannelId(0), b"x")
                .unwrap();
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            got.extend(ev.messages.iter().map(|m| (m.packet.received_at, now)));
        }
        assert_eq!(got.len(), 5);
        got
    }

    #[test]
    fn an_endpoint_keeps_stamps_in_range_and_replaces_the_rest() {
        for (at, now) in server_arrivals(|now| NetInstant(now.0 - 4_000)) {
            assert_eq!(at, NetInstant(now.0 - 4_000), "in range: kept");
        }
        for (at, now) in server_arrivals(|now| now.add_millis(5)) {
            assert_eq!(at, now, "past now: now");
        }
        for (at, now) in server_arrivals(|now| NetInstant(now.0 - 11_000)) {
            assert_eq!(at, now, "below the previous poll: now");
        }
    }

    #[test]
    fn a_polled_response_keeps_the_poll_now_for_the_token() {
        // Every server datagram is stamped 400 ms before its poll; the first poll's stamp is
        // replaced by `now`, and the second's lies after the first poll, so it is kept.
        let net = LoopbackNet::new();
        let io = StampIo {
            inner: net.socket(SERVER_ADDR).unwrap(),
            stamp: |now| NetInstant(now.0 - 400_000),
        };
        let key = Key::derive("tran-15", b"server");
        let mut server =
            Endpoint::new(EndpointDesc::server(PROTOCOL, layout(), key), Box::new(io)).unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let created = 1_000;
        let expires = created + 30;
        let (mut client, _) = tapped(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            client_addr(1_001),
        );
        // The request at half a second before the token's expiry second.
        let mut now = NetInstant::from_secs(expires - 1).add_millis(500);
        client
            .connect(now, token_n(&minter, SERVER_ADDR, created, 1))
            .unwrap();
        let mut ev = TransportEvents::default();
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        now = now.add_millis(10);
        client.poll(now, &mut ev).unwrap();
        client.flush(now).unwrap();
        // The response is polled at the expiry second, stamped 400 ms before it.
        let poll_now = NetInstant::from_secs(expires);
        let refused = server.counters().tokens_refused;
        server.poll(poll_now, &mut ev).unwrap();
        assert!(
            server.counters().tokens_refused > refused,
            "refused as expired on the poll's now"
        );
        assert_eq!(server.counters().connections_opened, 0);
        assert!(server
            .response_limiter
            .iter()
            .any(|(_, last)| *last == poll_now));
    }

    #[test]
    fn an_ack_stamped_before_its_packet_left_gives_no_rtt_sample() {
        // Every client datagram is stamped 9 ms before its poll.
        let net = LoopbackNet::new();
        let key = Key::derive("tran-15", b"server");
        let (mut server, _) = tapped(
            EndpointDesc::server(PROTOCOL, layout(), key),
            &net,
            SERVER_ADDR,
        );
        let io = StampIo {
            inner: net.socket(client_addr(1_001)).unwrap(),
            stamp: |now| NetInstant(now.0 - 9_000),
        };
        let mut client =
            Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        client
            .connect(now, token_n(&minter, SERVER_ADDR, 1_000, 1))
            .unwrap();
        pump(&mut client, &mut server, &mut now);
        assert_eq!(client.connected_count(), 1);
        let id = client.connections().next().unwrap().id;
        let mut ev = TransportEvents::default();
        let mut round = |client: &mut Endpoint, now: NetInstant, send: u64, ack: u64, poll: u64| {
            client
                .connection_mut(id)
                .unwrap()
                .send(ChannelId(0), b"x")
                .unwrap();
            client.flush(now.add_millis(send)).unwrap();
            server.poll(now.add_millis(ack), &mut ev).unwrap();
            server.flush(now.add_millis(ack)).unwrap();
            client.poll(now.add_millis(poll), &mut ev).unwrap();
        };
        // Sent at t, polled at t + 20 and stamped t + 11: an 11 ms sample each round.
        for _ in 0..20 {
            round(&mut client, now, 0, 10, 20);
            now = now.add_millis(20);
        }
        let srtt = client.connection(id).unwrap().srtt_us();
        assert!(srtt > 5_000, "a real RTT first: {srtt} us");
        // Sent at t + 8, polled at t + 10 and stamped t + 1, before the packet left: no sample.
        for _ in 0..20 {
            round(&mut client, now, 8, 9, 10);
            now = now.add_millis(10);
        }
        assert_eq!(client.connection(id).unwrap().srtt_us(), srtt);
    }

    #[test]
    fn handshake_timing_stays_on_the_poll() {
        let key = Key::derive("tran-15", b"server");
        let net = LoopbackNet::new();
        let (mut server, _) = tapped(
            EndpointDesc::server(PROTOCOL, layout(), key),
            &net,
            SERVER_ADDR,
        );
        let minter = TokenMinter::new(PROTOCOL, key);
        let created = 1_000;
        let expires = created + 30;
        let (mut client, client_sent) = tapped(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            client_addr(1_001),
        );
        // Request and challenge half a second before the token's expiry second.
        let mut now = NetInstant::from_secs(expires - 1).add_millis(500);
        client
            .connect(now, token_n(&minter, SERVER_ADDR, created, 1))
            .unwrap();
        let mut ev = TransportEvents::default();
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        now = now.add_millis(10);
        client.poll(now, &mut ev).unwrap();
        client.flush(now).unwrap();
        let response_len = HEADER_BYTES + COOKIE_BYTES + 8 + TAG_BYTES;
        let mut response = client_sent
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.len() == response_len)
            .cloned()
            .expect("the client sent a challenge response");
        // The response is handled at the expiry second, though its stamp is a second earlier.
        let poll_now = NetInstant::from_secs(expires);
        let stamp = NetInstant::from_secs(expires - 1);
        let refused = server.counters().tokens_refused;
        server.handle(poll_now, stamp, client_addr(1_001), &mut response, &mut ev);
        assert!(
            server.counters().tokens_refused > refused,
            "refused as expired on the poll's now"
        );
        assert_eq!(server.counters().connections_opened, 0);
        assert!(server
            .response_limiter
            .iter()
            .any(|(_, last)| *last == poll_now));
        assert!(server.limiter.iter().all(|(_, last)| *last != stamp));
    }

    // TRAN-21: late acks. The server's connection is driven by hand after the handshake: the
    // client is never polled again, so no ack arrives but the ones a test makes.

    /// Sends `msg` on `channel` from the server's connection and flushes at `now`; the
    /// sequence numbers of the packets that carried reliable units.
    fn sent_with_units(
        server: &mut Endpoint,
        sid: ConnectionId,
        now: NetInstant,
        send: Option<(u8, &[u8])>,
    ) -> Vec<u64> {
        let before = server.connection(sid).unwrap().test_next_seq();
        if let Some((ch, msg)) = send {
            server
                .connection_mut(sid)
                .unwrap()
                .send(ChannelId(ch), msg)
                .unwrap();
        }
        server.flush(now).unwrap();
        let conn = server.connection(sid).unwrap();
        (before..conn.test_next_seq())
            .filter(|&q| conn.test_units(q).is_some_and(|u| !u.is_empty()))
            .collect()
    }

    fn acked(conn: &mut Connection) -> Vec<MessageId> {
        std::mem::take(&mut conn.acked_events)
    }

    fn lost(conn: &mut Connection) -> Vec<MessageId> {
        std::mem::take(&mut conn.lost_events)
    }

    #[test]
    fn a_late_ack_settles_its_units_and_not_its_messages() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let conn = server.connection_mut(sid).unwrap();
        acked(conn);
        lost(conn);
        let lost_at_start = conn.stats().packets_lost;
        let reliable = conn.send(ChannelId(1), &[7; 50]).unwrap();
        let unreliable = conn.send(ChannelId(0), &[9; 10]).unwrap();
        let before = conn.test_next_seq();
        server.flush(t0).unwrap();
        let conn = server.connection_mut(sid).unwrap();
        let first = before;
        assert!(conn.test_units(first).is_some_and(|u| u.len() == 1));
        // Past the loss limit: declared lost, the unreliable message given its verdict.
        let late = t0.add_micros(conn.test_loss_limit_us() + 1_000);
        conn.test_scan_losses(late);
        assert_eq!(lost(conn), vec![unreliable]);
        // (The handshake's last packets were never acked either.)
        assert!(conn.stats().packets_lost > lost_at_start);
        let window_lost = conn.test_loss(late).1;
        let samples = conn.test_rtt_samples();
        // The ack comes after all.
        conn.test_on_ack(late, late, first, true);
        assert_eq!(acked(conn), vec![reliable], "the reliable message, once");
        assert!(lost(conn).is_empty());
        assert_eq!(conn.test_pending_reliable(), 0);
        assert_eq!(conn.stats().spurious_losses, 1);
        assert_eq!(
            conn.test_rtt_samples(),
            samples + 1,
            "a late ack gives a sample"
        );
        assert_eq!(
            conn.test_loss(late).1,
            window_lost - 1,
            "the verdict is taken back"
        );
        // A second ack of it does nothing.
        conn.test_on_ack(late, late, first, true);
        assert!(acked(conn).is_empty());
        assert_eq!(conn.stats().spurious_losses, 1);
    }

    #[test]
    fn a_probe_declared_lost_is_ended_and_its_late_ack_ignored() {
        // C2: path MTU discovery has its own verdict, so a probe is not kept for a late ack.
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let conn = server.connection_mut(sid).unwrap();
        conn.restart_pmtu();
        let before = conn.test_next_seq();
        server.flush(t0).unwrap();
        let conn = server.connection_mut(sid).unwrap();
        let probe = (before..conn.test_next_seq())
            .find(|&q| conn.test_record(q).is_some_and(|r| r.2))
            .expect("a probe was sent");
        let late = t0.add_micros(conn.test_loss_limit_us() + 1_000);
        conn.test_scan_losses(late);
        assert_eq!(conn.test_record(probe), Some((false, false, true)), "ended");
        let (spurious, mtu) = (conn.stats().spurious_losses, conn.max_unreliable_bytes());
        conn.test_on_ack(late, late, probe, true);
        assert_eq!(conn.stats().spurious_losses, spurious);
        assert_eq!(
            conn.max_unreliable_bytes(),
            mtu,
            "the late ack raises nothing"
        );
    }

    /// TRAN-24, J7: the server holds loss verdicts and unit resends while `Connected`'s round
    /// trip is open, for at most a second; keep-alives go on throughout. A client that never
    /// answers leaves the hold after 1 s, and its packets are declared lost and resent as before.
    #[test]
    fn the_handshake_hold_ends_after_a_second() {
        let net = LoopbackNet::new();
        let key = Key::derive("tran-24", b"server");
        let mut server = Endpoint::loopback(
            EndpointDesc::server(PROTOCOL, mixed_layout(), key),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40010)),
        )
        .unwrap();
        let mut client = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, mixed_layout()),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40011)),
        )
        .unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let mut ev = TransportEvents::default();
        // Until the server has sent `Connected`; after that it hears nothing from the client.
        for _ in 0..100 {
            if server.connected_count() == 1 {
                break;
            }
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            if server.connected_count() == 0 {
                server.flush(now).unwrap();
                client.poll(now, &mut ev).unwrap();
            }
        }
        assert_eq!(server.connected_count(), 1);
        let sid = server.connections().next().unwrap().id;
        let start = now;
        let mut held = 0;
        let mut after_hold = None;
        for i in 0..150 {
            now = now.add_millis(10);
            let conn = server.connection_mut(sid).unwrap();
            if i % 2 == 0 {
                conn.send(ChannelId(1), &[9; 20]).unwrap();
            }
            server.flush(now).unwrap();
            if now.since(start) < 900_000 {
                let s = server.connection(sid).unwrap().stats();
                assert_eq!((s.packets_lost, resends_of(s)), (0, 0), "held at {i}");
                held = s.handshake_loss_holds;
            } else if now.since(start) > 1_050_000 && after_hold.is_none() {
                after_hold = Some(server.connection(sid).unwrap().stats().handshake_loss_holds);
            }
        }
        let s = server.connection(sid).unwrap().stats();
        assert!(held > 0, "the hold ran");
        // It ended on the cap, counted once however many scans follow (TRAN-32).
        assert_eq!(s.handshake_holds_expired, 1, "{s:?}");
        assert_eq!(
            Some(s.handshake_loss_holds),
            after_hold,
            "no hold after the second"
        );
        assert!(s.packets_lost > 0, "verdicts resume after 1 s: {s:?}");
        assert!(resends_of(s) > 0, "units are resent after 1 s: {s:?}");
        assert_eq!(s.srtt_ms, 0.0, "no sample was taken");
        assert_eq!(server.connected_count(), 1, "the timeout has not run out");
    }

    /// TRAN-31: a server connection with its round trip and handshake forgotten, its first
    /// `Connected` copy noted at `t0`.
    fn reopened(server: &mut Endpoint, sid: ConnectionId, t0: NetInstant) -> u64 {
        let conn = server.connection_mut(sid).unwrap();
        conn.test_reopen_handshake();
        conn.test_connected_copy(t0)
    }

    /// TRAN-31 (R4, T1): a first packet whose newest ack names a `Connected` copy seeds the
    /// round trip exactly from that copy, the claimed ack delay clamped and taken off as
    /// `on_ack` takes it, floored at 50 µs; the unit RTO stays at least `min_rto`; and the
    /// claim enters the peer's ack-delay window once (T10).
    #[test]
    fn a_named_connected_seeds_exactly_and_a_hostile_claim_is_clamped() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        // A copy 200 ms before the packet, named with 30 ms of ack delay: 170 ms.
        let seq = reopened(&mut server, sid, t0);
        let at = t0.add_millis(200);
        let conn = server.connection_mut(sid).unwrap();
        conn.test_keepalive(at, at, 50, FLAG_ACK_VALID, seq, 30_000)
            .unwrap();
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert_eq!(conn.test_srtt_us(), 170_000.0);
        assert!(conn.stats().handshake_seed_exact);
        // T1: named just after it went out, with 16 s claimed: the claim is clamped to the
        // allowance, the sample floors at 50 µs, and the RTO stays at least `min_rto`.
        let seq = reopened(&mut server, sid, t0);
        let at = t0.add_micros(10);
        let conn = server.connection_mut(sid).unwrap();
        conn.test_keepalive(at, at, 51, FLAG_ACK_VALID, seq, 16_000_000)
            .unwrap();
        assert_eq!(conn.test_srtt_us(), 50.0);
        assert!(conn.test_unit_rto_us(at) >= conn.test_min_rto_us());
        // T10: the clamped claim, once.
        assert_eq!(
            conn.test_peer_ack_delay(at),
            Some(crate::MAX_ACK_DELAY_ALLOWANCE_US)
        );
    }

    /// TRAN-31 (R4, T3, T4): only the newest ack, matched exactly against the ring, is exact. A
    /// newest ack that is not a `Connected` copy, a copy evicted from the ring of 16, or no ack
    /// flag gives TRAN-24's seed.
    #[test]
    fn only_a_newest_ack_in_the_ring_is_exact() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        // Two copies; the newest ack is past both, a seq that is no copy.
        let first = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        conn.test_connected_copy(t0.add_millis(100));
        conn.next_seq += 1;
        let at = t0.add_millis(300);
        conn.test_keepalive(at, at, 60, FLAG_ACK_VALID, first + 2, 0)
            .unwrap();
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert!(!conn.stats().handshake_seed_exact, "a bound: two sends");
        // T4: 17 copies, the first named: evicted, so the bound.
        let first = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        for k in 1..=CONNECTED_SENDS as u64 {
            conn.test_connected_copy(t0.add_millis(100 * k));
        }
        let at = t0.add_millis(1_800);
        conn.test_keepalive(at, at, 61, FLAG_ACK_VALID, first, 0)
            .unwrap();
        assert!(!conn.stats().handshake_seed_exact, "evicted");
        // The second copy, still in the ring, is exact.
        let first = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        for k in 1..=CONNECTED_SENDS as u64 {
            conn.test_connected_copy(t0.add_millis(100 * k));
        }
        conn.test_keepalive(at, at, 62, FLAG_ACK_VALID, first + 1, 0)
            .unwrap();
        assert!(conn.stats().handshake_seed_exact);
        assert_eq!(conn.test_srtt_us(), 1_700_000.0);
        // No ack flag: TRAN-24's seed, exact here only because one copy went out.
        let seq = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        let at = t0.add_millis(90);
        conn.test_keepalive(at, at, 63, 0, seq, 0).unwrap();
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert_eq!(conn.test_srtt_us(), 90_000.0);
    }

    /// TRAN-31 (R5, T7): 300 copies keep the round trip open with no sample, the ring at 16;
    /// the state, not a count, closes it.
    #[test]
    fn three_hundred_copies_neither_close_the_round_trip_nor_grow() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        for k in 1..300u64 {
            conn.test_connected_copy(t0.add_millis(10 * k));
        }
        assert!(matches!(
            conn.test_handshake_rtt(),
            HandshakeRtt::Open { sends: 300, .. }
        ));
        assert_eq!(conn.test_srtt_us(), 0.0);
        assert_eq!(
            std::mem::size_of::<[(u64, NetInstant); CONNECTED_SENDS]>(),
            256
        );
    }

    /// TRAN-31 (T9): a first packet with valid AEAD and bad blocks gives no exact sample; the
    /// endpoint then closes the round trip with TRAN-24's seed, as before.
    #[test]
    fn a_malformed_first_packet_closes_with_the_bound() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let seq = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        conn.test_connected_copy(t0.add_millis(50));
        let at = t0.add_millis(100);
        let mut body = Vec::new();
        body.extend_from_slice(&(seq as u16).to_le_bytes());
        body.extend_from_slice(&[0; 8]);
        // A block naming a channel the layout does not have.
        body.extend_from_slice(&[0xff, 0xff, 0xff]);
        let mut out = Vec::new();
        let mut payloads = crate::pool::FreeList::new(4, 64);
        let size = body.len();
        assert!(conn
            .on_payload(
                at,
                at,
                70,
                FLAG_ACK_VALID,
                &body,
                size,
                &mut out,
                &mut payloads
            )
            .is_err());
        assert!(matches!(
            conn.test_handshake_rtt(),
            HandshakeRtt::Open { .. }
        ));
        conn.close_handshake(at, at, None);
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert!(!conn.stats().handshake_seed_exact, "a bound: two sends");
    }

    fn resends_of(s: &crate::TransportStats) -> u64 {
        s.per_channel.iter().map(|c| c.resends).sum()
    }

    /// TRAN-26, J4.1: a claimed ack delay of 16 s is believed only up to the allowance, both in
    /// the sample it is subtracted from and in the resend timeout.
    #[test]
    fn a_hostile_ack_delay_is_clamped() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let seq = sent_with_units(&mut server, sid, t0, Some((1, &[4; 20])))[0];
        let at = t0.add_millis(300);
        let conn = server.connection_mut(sid).unwrap();
        let before = conn.test_srtt_us();
        conn.test_on_newest_ack(at, at, seq, 16_383 * 250);
        // The sample is 300 ms less the 100 ms allowance, not floored at 50 µs: `srtt` rises by
        // an eighth of the difference instead of falling.
        let after = conn.test_srtt_us();
        assert!(
            after > before + (200_000.0 - before) / 8.0 - 1_000.0,
            "srtt {before} -> {after} us"
        );
        assert_eq!(
            conn.test_unit_rto_us(at),
            (conn.test_rto_us() + crate::MAX_ACK_DELAY_ALLOWANCE_US).min(1_000_000)
        );
    }

    /// TRAN-26: a unit waits the peer's ack delay beyond `srtt + 4 × rttvar` before it is
    /// resent, and a real loss is still resent within that; a packet is never declared lost
    /// before its units are due (J4.2).
    #[test]
    fn a_unit_is_resent_after_its_rto_and_the_peer_ack_delay() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        // The peer says it held its acks 16 ms, one tick.
        let seq = sent_with_units(&mut server, sid, t0, Some((1, &[5; 20])))[0];
        let at = t0.add_millis(40);
        server
            .connection_mut(sid)
            .unwrap()
            .test_on_newest_ack(at, at, seq, 16_000);
        let conn = server.connection(sid).unwrap();
        let rto = conn.test_unit_rto_us(at);
        assert_eq!(rto, conn.test_rto_us() + 16_000);
        assert!(
            conn.test_loss_limit_us() > rto,
            "loss waits for the unit's resend"
        );
        let t1 = at.add_millis(1);
        let first = sent_with_units(&mut server, sid, t1, Some((1, &[6; 20])));
        assert_eq!(first.len(), 1);
        let early = sent_with_units(&mut server, sid, t1.add_micros(rto - 2_000), None);
        assert!(
            early.is_empty(),
            "resent before srtt + 4 × rttvar + ack delay"
        );
        let due = sent_with_units(&mut server, sid, t1.add_micros(rto + 1_000), None);
        assert_eq!(due.len(), 1, "a real loss is resent once its time is up");
    }

    #[test]
    fn a_unit_acked_late_and_through_its_resend_settles_once() {
        // R0 is never acked, so R1 stays queued behind it once acked: its original is acked
        // late and its resend after, and it must settle once.
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        acked(server.connection_mut(sid).unwrap());
        let rto = server.connection(sid).unwrap().test_unit_rto_us(t0);
        let limit = server.connection(sid).unwrap().test_loss_limit_us();
        let r0 = sent_with_units(&mut server, sid, t0, Some((1, &[1; 80])));
        let t1 = t0.add_micros(rto / 3);
        let r1 = sent_with_units(&mut server, sid, t1, Some((1, &[2; 30])));
        let t2 = t0.add_micros(rto + 1);
        let r0_again = sent_with_units(&mut server, sid, t2, None);
        let t3 = t1.add_micros(rto + 1);
        let r1_again = sent_with_units(&mut server, sid, t3, None);
        assert_eq!(
            (r0.len(), r1.len(), r0_again.len(), r1_again.len()),
            (1, 1, 1, 1)
        );
        let conn = server.connection_mut(sid).unwrap();
        assert_eq!(
            conn.test_units(r1_again[0]),
            conn.test_units(r1[0]),
            "the resend carries R1 alone"
        );
        let late = t1.add_micros(limit + 1_000);
        conn.test_scan_losses(late);
        assert_eq!(conn.test_pending_reliable(), 110);
        conn.test_on_ack(late, late, r1[0], true);
        assert_eq!(acked(conn).len(), 1);
        assert_eq!(conn.test_pending_reliable(), 80, "R1 settled");
        conn.test_on_ack(late, late, r1_again[0], true);
        assert!(acked(conn).is_empty(), "no second Acked");
        assert_eq!(conn.test_pending_reliable(), 80, "and no second settle");
    }

    #[test]
    fn a_late_ack_only_in_the_ack_bits_settles_and_gives_no_sample() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        acked(server.connection_mut(sid).unwrap());
        let r = sent_with_units(&mut server, sid, t0, Some((1, &[3; 20])));
        let conn = server.connection_mut(sid).unwrap();
        let late = t0.add_micros(conn.test_loss_limit_us() + 1_000);
        conn.test_scan_losses(late);
        let samples = conn.test_rtt_samples();
        conn.test_on_ack(late, late, r[0], false);
        assert_eq!(acked(conn).len(), 1);
        assert_eq!(
            conn.test_rtt_samples(),
            samples,
            "only the newest ack samples"
        );
        assert_eq!(conn.stats().spurious_losses, 1);
    }

    #[test]
    fn an_ack_older_than_the_timeout_settles_and_gives_no_sample() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        acked(server.connection_mut(sid).unwrap());
        let r = sent_with_units(&mut server, sid, t0, Some((1, &[4; 20])));
        let conn = server.connection_mut(sid).unwrap();
        let old = t0.add_micros(conn.timeout_us + 1_000);
        conn.test_scan_losses(old);
        let samples = conn.test_rtt_samples();
        conn.test_on_ack(old, old, r[0], true);
        assert_eq!(acked(conn).len(), 1, "the ack proves receipt");
        assert_eq!(conn.test_rtt_samples(), samples, "but is too old to sample");
    }

    #[test]
    fn a_spurious_loss_is_taken_back_only_from_its_own_bucket() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let r = sent_with_units(&mut server, sid, t0, Some((1, &[5; 20])));
        let limit = server.connection(sid).unwrap().test_loss_limit_us();
        let lost_at = t0.add_micros(limit + 1_000);
        server
            .connection_mut(sid)
            .unwrap()
            .test_scan_losses(lost_at);
        // Six seconds on, past the 5 s window: a real loss, then the first one's late ack.
        let t1 = lost_at.add_millis(6_000);
        let x = sent_with_units(&mut server, sid, t1, Some((1, &[6; 20])));
        assert_eq!(x.len(), 1);
        let t2 = t1.add_micros(limit + 1_000);
        let conn = server.connection_mut(sid).unwrap();
        conn.test_scan_losses(t2);
        let lost_before = conn.test_loss(t2).1;
        assert!(lost_before >= 1);
        conn.test_on_ack(t2, t2, r[0], true);
        assert_eq!(conn.stats().spurious_losses, 1);
        assert_eq!(
            conn.test_loss(t2).1,
            lost_before,
            "its bucket left the window: nothing is taken back, and the real loss stays"
        );
    }

    /// Feeds the server's connection one hand-made sample a second for `secs` seconds, each
    /// `rtt(i)` milliseconds; whether the supported-round-trip rule had ended it at each second.
    fn judged(rtt: impl Fn(u64) -> u64, secs: u64) -> (Vec<bool>, f64) {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let mut over = Vec::new();
        for i in 0..secs {
            let t = t0.add_millis(1_000 * (i + 1));
            let seq = sent_with_units(&mut server, sid, t, Some((1, &[3; 8])))[0];
            let at = t.add_millis(rtt(i));
            let conn = server.connection_mut(sid).unwrap();
            conn.test_on_ack(at, at, seq, true);
            over.push(conn.rtt_unsupported(at));
        }
        let srtt = server.connection(sid).unwrap().test_srtt_us();
        (over, srtt)
    }

    /// J9: after a resend the seed is the interval [L, U]: `srtt = U`, `rttvar = (U - L) / 2`
    /// at least `min_rto / 4`; with L = U the doubt is the floor alone. J10: until the first
    /// data sample the unit RTO is at most `max(3 L, 200 ms)`; an exact seed is never capped.
    #[test]
    fn a_seed_in_doubt_is_an_interval_and_caps_the_rto_until_data() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let conn = server.connection_mut(sid).unwrap();
        let ms = |v: u64| t0.add_millis(v);
        let floor = conn.test_min_rto_us() / 4;
        // Sent at 0, 100, 200 and 300 ms; answered at 600: U = 600, L = 300.
        let (srtt, rttvar, rto) = conn.test_seed_fresh(ms(0), ms(300), ms(600), false);
        assert_eq!(srtt, 600_000.0);
        assert_eq!(rttvar, 150_000.0);
        assert_eq!(rto, 900_000, "min(600 + 4 x 150, max(3 x 300, 200)) ms");
        // The stats say the round trip is the handshake's alone, for clock sync (TRAN-24
        // follow-up).
        let stats = conn.test_stats(ms(600));
        assert_eq!((stats.srtt_ms, stats.rtt_handshake_only), (600.0, true));
        // L = U: no doubt beyond the floor.
        let (srtt, rttvar, rto) = conn.test_seed_fresh(ms(0), ms(0), ms(120), false);
        assert_eq!((srtt, rttvar as u64), (120_000.0, floor));
        // The RTO also allows for the peer's ack delay seen so far (TRAN-26).
        assert!((120_000 + 4 * floor..=360_000).contains(&rto), "{rto}");
        // Heavy loss: U = 600, L = 60. The seed alone would wait out the 1 s cap.
        let (srtt, _, rto) = conn.test_seed_fresh(ms(0), ms(540), ms(600), false);
        assert_eq!(srtt, 600_000.0);
        assert_eq!(rto, 200_000, "max(3 x 60, 200) ms");
        // The first data sample replaces the seed and ends the cap (J13): the estimator starts
        // from it, and a later seed in doubt cannot cap it again.
        conn.test_data_sample(60_000);
        assert_eq!(conn.test_srtt_us(), 60_000.0);
        assert!(
            !conn.test_stats(ms(700)).rtt_handshake_only,
            "a data sample"
        );
        conn.test_data_sample(60_000);
        assert_eq!(
            conn.test_srtt_us(),
            60_000.0,
            "smoothed, not replaced, once"
        );
        // An exact seed is never capped.
        let (srtt, _, rto) = conn.test_seed_fresh(ms(0), ms(0), ms(600), true);
        assert_eq!(srtt, 600_000.0);
        assert!(
            conn.test_stats(ms(600)).rtt_handshake_only,
            "exact, and no data yet"
        );
        assert_eq!(rto, 1_000_000, "3 x 600 ms under the 1 s cap");
    }

    #[test]
    fn the_supported_round_trip_is_judged_on_the_least_round_trip() {
        // F2: every fifth sample is 790 ms and the rest 900, so `srtt` stays above 800 ms while
        // the least round trip in congestion control's 10 s window is 790: the connection holds.
        let (over, srtt) = judged(|i| if i % 5 == 0 { 790 } else { 900 }, 25);
        assert!(srtt > 800_000.0, "srtt {srtt} us");
        assert!(over.iter().all(|o| !o), "{over:?}");
        // Every sample at 900 ms: the handshake's loopback sample leaves the 10 s window first,
        // then the least round trip is over 800 ms, and the connection ends once it has been
        // over for the timeout (10 s), not before.
        let (over, _) = judged(|_| 900, 25);
        let first = over.iter().position(|o| *o).expect("ended");
        assert!((19..=21).contains(&first), "after {first} s: {over:?}");
        assert!(over[first..].iter().all(|o| *o));
    }

    #[test]
    fn a_probe_takes_the_slot_of_a_lost_record() {
        // F1: a record declared lost has had its timeout, so it does not hold back a probe due
        // in its slot; it ends silently, as on a wrap.
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        acked(server.connection_mut(sid).unwrap());
        let r = sent_with_units(&mut server, sid, t0, Some((1, &[8; 20])));
        let limit = server.connection(sid).unwrap().test_loss_limit_us();
        let t1 = t0.add_micros(limit + 1_000);
        server.connection_mut(sid).unwrap().test_scan_losses(t1);
        assert_eq!(
            server.connection(sid).unwrap().test_record(r[0]),
            Some((true, true, false)),
            "lost and still live"
        );
        // Up to the packet whose slot is the lost record's.
        while server.connection(sid).unwrap().test_next_seq() < r[0] + 1_024 {
            server
                .connection_mut(sid)
                .unwrap()
                .send(ChannelId(0), &[1])
                .unwrap();
            server.flush(t1).unwrap();
        }
        let conn = server.connection_mut(sid).unwrap();
        assert_eq!(conn.test_next_seq(), r[0] + 1_024);
        let lost = conn.stats().packets_lost;
        conn.restart_pmtu();
        server.flush(t1).unwrap();
        let conn = server.connection_mut(sid).unwrap();
        assert_eq!(
            conn.test_record(r[0] + 1_024),
            Some((true, false, true)),
            "the probe went out in the lost record's slot"
        );
        assert_eq!(
            conn.stats().pmtu_probes_sent,
            1,
            "the restarted search's first probe"
        );
        assert_eq!(conn.stats().packets_lost, lost, "no loss counted twice");
        conn.test_on_ack(t1, t1, r[0], true);
        assert_eq!(conn.stats().spurious_losses, 0, "its late ack is ignored");
    }

    #[test]
    fn a_lost_record_ends_silently_when_the_ring_wraps_and_its_late_ack_is_ignored() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        acked(server.connection_mut(sid).unwrap());
        let r = sent_with_units(&mut server, sid, t0, Some((1, &[8; 20])));
        // Everything sent so far is declared lost.
        let limit = server.connection(sid).unwrap().test_loss_limit_us();
        let t1 = t0.add_micros(limit + 1_000);
        server.connection_mut(sid).unwrap().test_scan_losses(t1);
        let lost_before = server.connection(sid).unwrap().stats().packets_lost;
        // A ring's worth of packets at one instant, so none of them is declared lost: each
        // wraps over an older record, the lost ones among them not to be counted again.
        let start = server.connection(sid).unwrap().test_next_seq();
        while server.connection(sid).unwrap().test_next_seq() < start + 1_024 {
            server
                .connection_mut(sid)
                .unwrap()
                .send(ChannelId(0), &[1])
                .unwrap();
            server.flush(t1).unwrap();
        }
        let conn = server.connection_mut(sid).unwrap();
        assert_eq!(conn.test_next_seq(), start + 1_024, "the ring wrapped once");
        assert_eq!(
            conn.stats().packets_lost,
            lost_before,
            "no loss counted twice"
        );
        conn.test_on_ack(t1, t1, r[0], true);
        assert!(acked(conn).is_empty(), "its slot holds another packet now");
        assert_eq!(conn.stats().spurious_losses, 0);
    }

    /// Every datagram waiting at `ep`, raw, without handling it (TRAN-31's tests).
    fn take_datagrams(ep: &mut Endpoint, now: NetInstant) -> Vec<(Vec<u8>, SocketAddr)> {
        ep.io.pump(now).unwrap();
        let mut buf = vec![0u8; 65_536];
        let mut out = Vec::new();
        while let Some((n, from, _)) = ep.io.recv_stamped(now, &mut buf).unwrap() {
            out.push((buf[..n].to_vec(), from));
        }
        out
    }

    /// The handshake's round trip on `conn` is still open with no sample.
    fn still_open(conn: &Connection, what: &str) {
        assert!(
            matches!(conn.test_handshake_rtt(), HandshakeRtt::Open { .. }),
            "{what}: {:?}",
            conn.test_handshake_rtt()
        );
        assert_eq!(conn.test_rtt_samples(), 0, "{what}: a sample");
        assert!(!conn.stats().handshake_seed_exact, "{what}");
    }

    /// TRAN-31 (T1, its second half): a hostile first packet on one connection leaves another
    /// connection on the same server as it was.
    #[test]
    fn a_hostile_first_packet_leaves_another_connection_alone() {
        let net = LoopbackNet::new();
        let (mut c1, mut server, _cid1, sid1, mut now) =
            connected_pair_on(&net, 1_000_000, 1_000_000);
        let key = Key::derive("tran-12", b"server");
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut c2 = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, mixed_layout()),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40002)),
        )
        .unwrap();
        let second = minter
            .mint(TokenParams {
                client_id: ClientId(2),
                server_addrs: vec![server.local_addr()],
                created: now.as_secs(),
                expires: now.as_secs() + 30,
                timeout_s: 0,
                user_data: [0; USER_DATA_BYTES],
                client_to_server_key: Key::derive("c2s", b"2"),
                server_to_client_key: Key::derive("s2c", b"2"),
                nonce: [2; 24],
            })
            .unwrap();
        c2.connect(now, second).unwrap();
        let mut ev = TransportEvents::default();
        for _ in 0..100 {
            now = now.add_millis(10);
            c1.flush(now).unwrap();
            c2.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            c1.poll(now, &mut ev).unwrap();
            c2.poll(now, &mut ev).unwrap();
        }
        assert_eq!(server.connected_count(), 2);
        let sid2 = server
            .connections()
            .map(|c| c.id)
            .find(|id| *id != sid1)
            .unwrap();
        let view = |server: &Endpoint, at: NetInstant| {
            let c = server.connections().find(|c| c.id == sid2).unwrap();
            (
                c.test_srtt_us(),
                c.test_unit_rto_us(at),
                c.test_peer_ack_delay(at),
                c.test_handshake_rtt(),
                c.stats().clone(),
            )
        };
        let before = view(&server, now);
        // Named just after it went out, with 16 s of ack delay claimed (T1).
        let seq = reopened(&mut server, sid1, now);
        let at = now.add_micros(10);
        let conn = server.connection_mut(sid1).unwrap();
        conn.test_keepalive(at, at, 90_000, FLAG_ACK_VALID, seq, 16_000_000)
            .unwrap();
        assert_eq!(conn.test_srtt_us(), 50.0);
        assert_eq!(view(&server, now), before, "the other connection moved");
    }

    /// TRAN-31 (T2): one `Connected`, then a client silent past the timeout: no sample and no
    /// exact seed. Silent 5 s instead: the seed is taken, exactly; the unit RTO is at most 1 s,
    /// no over-RTT verdict starts, and the loss hold has ended at 1 s.
    #[test]
    fn a_first_packet_seeds_only_within_the_timeout() {
        let (_client, mut server, _cid, sid, t0) = connected_pair();
        let seq = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        assert!(conn.timeout_us > 5_000_000, "{}", conn.timeout_us);
        let late = t0.add_micros(conn.timeout_us + 1_000);
        conn.test_keepalive(late, late, 90_000, FLAG_ACK_VALID, seq, 0)
            .unwrap();
        assert_eq!(conn.test_rtt_samples(), 0, "a sample past the timeout");
        assert_eq!(conn.test_srtt_us(), 0.0);
        assert!(!conn.stats().handshake_seed_exact);
        // Silent 5 s.
        let seq = reopened(&mut server, sid, t0);
        let conn = server.connection_mut(sid).unwrap();
        assert!(conn.test_handshake_open(t0.add_millis(999)));
        assert!(
            !conn.test_handshake_open(t0.add_millis(1_000)),
            "the hold ends at 1 s"
        );
        let at = t0.add_millis(5_000);
        conn.test_keepalive(at, at, 90_001, FLAG_ACK_VALID, seq, 0)
            .unwrap();
        assert_eq!(conn.test_srtt_us(), 5_000_000.0);
        assert!(conn.stats().handshake_seed_exact);
        assert!(
            conn.test_unit_rto_us(at) <= 1_000_000,
            "{}",
            conn.test_unit_rto_us(at)
        );
        assert_eq!(conn.test_rtt_over_since(), None);
        assert!(!conn.test_handshake_open(at));
    }

    /// TRAN-31 (T8): a first packet that fails to open, or that the flood cap drops, neither
    /// samples nor closes the handshake's round trip; the same packet with budget closes it.
    #[test]
    fn a_forged_or_flood_dropped_first_packet_neither_samples_nor_closes() {
        let (mut client, mut server, cid, sid, t0) = connected_pair_with(1, 1);
        reopened(&mut server, sid, t0);
        let now = t0.add_millis(10);
        client
            .connection_mut(cid)
            .unwrap()
            .send(ChannelId(0), &[1])
            .unwrap();
        client.flush(now).unwrap();
        let grams = take_datagrams(&mut server, now);
        let (good, from) = grams.last().cloned().expect("the client's packet");
        let mut ev = TransportEvents::default();
        // Fails to open: the tag's last byte flipped.
        let mut forged = good.clone();
        *forged.last_mut().unwrap() ^= 1;
        server.handle(now, now, from, &mut forged, &mut ev);
        still_open(server.connection_mut(sid).unwrap(), "a forged packet");
        // The receive budget spent: the flood cap drops it before the AEAD.
        let conn = server.connection_mut(sid).unwrap();
        while conn.spend_recv(now, now, 1, 1) {}
        let drops = server.counters.flood_drops;
        let mut dropped = good.clone();
        server.handle(now, now, from, &mut dropped, &mut ev);
        assert_eq!(
            server.counters.flood_drops,
            drops + 1,
            "not dropped by the cap"
        );
        still_open(
            server.connection_mut(sid).unwrap(),
            "a flood-dropped packet",
        );
        // With budget again, the same packet closes it.
        let later = now.add_millis(2_000);
        let mut kept = good;
        server.handle(later, later, from, &mut kept, &mut ev);
        assert_eq!(
            server.connection_mut(sid).unwrap().test_handshake_rtt(),
            HandshakeRtt::Closed
        );
    }

    /// TRAN-31 (T6, S1): `Connected` starts the client's ack state at its own sequence once.
    /// A later copy changes neither the ack state nor the replay window; a packet the server
    /// sent before the copy that connected, arriving after it, is accepted and set in the ack
    /// bits; and no jitter sample is taken.
    #[test]
    fn connected_starts_the_ack_state_once() {
        let net = LoopbackNet::new();
        let key = Key::derive("tran-31", b"server");
        let mut server = Endpoint::loopback(
            EndpointDesc::server(PROTOCOL, mixed_layout(), key),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40020)),
        )
        .unwrap();
        let mut client = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, mixed_layout()),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40021)),
        )
        .unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let cid = client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let mut ev = TransportEvents::default();
        // Every datagram to the client is handled until it has sent its response; after that
        // they are held, so the server sends several `Connected` copies and its first flush's
        // packets, which the client has not seen.
        let mut held: Vec<(Vec<u8>, SocketAddr)> = Vec::new();
        for _ in 0..40 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            let grams = take_datagrams(&mut client, now);
            let challenged =
                client.connection_mut(cid).unwrap().state == ConnectionState::Challenged;
            if challenged {
                held.extend(grams);
            } else {
                for (mut d, from) in grams {
                    client.handle(now, now, from, &mut d, &mut ev);
                }
            }
        }
        let kind = |d: &[u8]| Header::read(d).unwrap().kind;
        let copies: Vec<usize> = (0..held.len())
            .filter(|i| kind(&held[*i].0) == PacketType::Connected)
            .collect();
        assert!(copies.len() >= 2, "{} copies", copies.len());
        let first_other = (0..held.len())
            .find(|i| kind(&held[*i].0) != PacketType::Connected)
            .expect("a packet after the first `Connected`");
        let last_copy = *copies.last().unwrap();
        assert!(first_other < last_copy, "no packet before the last copy");
        // The last copy connects the client.
        let (mut d, from) = held[last_copy].clone();
        client.handle(now, now, from, &mut d, &mut ev);
        let conn = client.connection_mut(cid).unwrap();
        assert_eq!(conn.state, ConnectionState::Connected);
        let (highest, bits, jitter) = conn.test_recv_state();
        let copy_seq = highest.expect("`Connected` starts the ack state");
        assert_eq!((bits, jitter), (0, 0.0), "no bits and no jitter sample");
        // An earlier copy changes nothing.
        let replay = format!("{:?}", conn.replay);
        let (mut d, from) = held[copies[0]].clone();
        client.handle(now, now, from, &mut d, &mut ev);
        let conn = client.connection_mut(cid).unwrap();
        assert_eq!(conn.test_recv_state(), (Some(copy_seq), 0, 0.0));
        assert_eq!(
            format!("{:?}", conn.replay),
            replay,
            "the replay window moved"
        );
        // A packet sent before the last copy, arriving now, is accepted and set in the bits.
        let (mut d, from) = held[first_other].clone();
        let received = client.connection_mut(cid).unwrap().stats().packets_received;
        client.handle(now, now, from, &mut d, &mut ev);
        let conn = client.connection_mut(cid).unwrap();
        assert_eq!(conn.stats().packets_received, received + 1, "not accepted");
        let (highest, bits, _) = conn.test_recv_state();
        assert_eq!(highest, Some(copy_seq));
        assert_ne!(bits, 0, "not set in the ack bits");
    }

    /// TRAN-31 (T6): a `Connected` that fails the layout check disconnects the client, which
    /// sends nothing after it: no ack of it is ever built.
    #[test]
    fn a_connected_for_another_layout_starts_no_ack_state() {
        let net = LoopbackNet::new();
        let key = Key::derive("tran-31", b"server");
        let mut server = Endpoint::loopback(
            EndpointDesc::server(PROTOCOL, mixed_layout(), key),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40030)),
        )
        .unwrap();
        let other = ChannelLayout::builder()
            .channel("input", Channel::Unreliable, 2)
            .build()
            .unwrap();
        let mut client = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, other),
            &net,
            SocketAddr::from(([127, 0, 0, 1], 40031)),
        )
        .unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        client
            .connect(now, token(&minter, server.local_addr(), now.as_secs()))
            .unwrap();
        let mut ev = TransportEvents::default();
        let mut reasons = Vec::new();
        for _ in 0..40 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
            reasons.extend(ev.disconnected.iter().map(|(_, r)| *r));
        }
        assert_eq!(reasons, [DisconnectReason::LayoutMismatch]);
        let sent = client.counters.datagrams_sent;
        now = now.add_millis(10);
        client.flush(now).unwrap();
        assert_eq!(
            client.counters.datagrams_sent, sent,
            "the client sent after it"
        );
    }

    /// The client's `ChallengeResponse` sealed as `flush_handshake` seals one, at `seq`: the
    /// cookie of the response it sent (`sent`), under its own keys (TRAN-33's tests).
    fn response_at(client: &Endpoint, sent: &[u8], seq: u64) -> Vec<u8> {
        let conn = client.slots[0].as_ref().unwrap();
        let mut out = vec![0; HEADER_BYTES];
        Header {
            kind: PacketType::ChallengeResponse,
            flags: 0,
            connection: 0,
            seq_low: seq as u32,
        }
        .write(&mut out)
        .unwrap();
        let cookie = &sent[HEADER_BYTES..HEADER_BYTES + COOKIE_BYTES];
        let aad = handshake_aad(&out, client.protocol_id, client.wire_revision, cookie);
        out.extend_from_slice(cookie);
        let mut body = client.layout.layout_hash().to_le_bytes();
        let tag = conn
            .keys
            .send
            .seal(
                seq,
                PacketType::ChallengeResponse as u8,
                Direction::ClientToServer,
                &aad,
                &mut body,
            )
            .unwrap();
        out.extend_from_slice(&body);
        out.extend_from_slice(&tag);
        out
    }

    /// A connected client and server, both tapped, the server's output drained: the client's
    /// first response as sent, and the time.
    fn tapped_pair() -> (Endpoint, Endpoint, Sent, Vec<u8>, NetInstant) {
        let key = Key::derive("tran-33", b"server");
        let net = LoopbackNet::new();
        let (mut server, server_sent) = cache_server(&net, key, 64);
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let (mut client, client_sent) = tapped(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            client_addr(1_001),
        );
        client
            .connect(now, token_n(&minter, SERVER_ADDR, now.as_secs(), 1))
            .unwrap();
        pump(&mut client, &mut server, &mut now);
        assert_eq!(client.connected_count(), 1);
        let response_len = HEADER_BYTES + COOKIE_BYTES + 8 + TAG_BYTES;
        let response = client_sent
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.len() == response_len)
            .cloned()
            .expect("the client sent a challenge response");
        server.flush(now).unwrap();
        server_sent.lock().unwrap().clear();
        (client, server, server_sent, response, now)
    }

    /// The server's one connection.
    fn only_conn(server: &mut Endpoint) -> &mut Connection {
        let sid = server.connections().next().unwrap().id;
        server.connection_mut(sid).unwrap()
    }

    /// TRAN-33 (C5, T1): a repeated response makes the server send exactly one datagram, its
    /// `Connected`, as before TRAN-33, and nothing more at the next flush with nothing queued:
    /// the response is acked by the next packet that goes anyway.
    #[test]
    fn a_repeated_response_costs_the_server_one_datagram() {
        let (client, mut server, server_sent, response, now) = tapped_pair();
        let fresh = client.slots[0].as_ref().unwrap().next_seq + 5;
        let mut datagram = response_at(&client, &response, fresh);
        let mut ev = TransportEvents::default();
        server.handle(now, now, client_addr(1_001), &mut datagram, &mut ev);
        server.flush(now).unwrap();
        let kinds = |sent: &Sent| -> Vec<PacketType> {
            sent.lock()
                .unwrap()
                .iter()
                .filter_map(|d| Header::read(d).map(|h| h.kind))
                .collect()
        };
        assert_eq!(kinds(&server_sent), vec![PacketType::Connected]);
        server.flush(now).unwrap();
        assert_eq!(
            kinds(&server_sent),
            vec![PacketType::Connected],
            "no datagram at the next flush"
        );
    }

    /// TRAN-33 (C3, C6, T2): a repeated response sealed past `MAX_SEQ_AHEAD` is refused: no
    /// replay mark and no ack change, counted in `replays_rejected` and not in
    /// `malformed_packets`. It still gets its `Connected`.
    #[test]
    fn a_repeated_response_past_the_ahead_bound_is_refused_and_still_answered() {
        let (client, mut server, server_sent, response, now) = tapped_pair();
        let conn = only_conn(&mut server);
        let highest = conn.replay.highest().unwrap();
        let before = (
            conn.test_recv_state(),
            conn.stats().replays_rejected,
            conn.stats().malformed_packets,
        );
        let malformed = server.counters().malformed_packets;
        let far = highest + crate::connection::MAX_SEQ_AHEAD + 10;
        let mut datagram = response_at(&client, &response, far);
        let mut ev = TransportEvents::default();
        server.handle(now, now, client_addr(1_001), &mut datagram, &mut ev);
        server.flush(now).unwrap();
        let conn = only_conn(&mut server);
        assert_eq!(conn.test_recv_state(), before.0, "no ack change");
        assert_eq!(conn.replay.highest(), Some(highest), "no replay mark");
        assert_eq!(conn.stats().replays_rejected, before.1 + 1);
        assert_eq!(conn.stats().malformed_packets, before.2);
        assert_eq!(server.counters().malformed_packets, malformed);
        assert!(server_sent
            .lock()
            .unwrap()
            .iter()
            .any(|d| Header::read(d).map(|h| h.kind) == Some(PacketType::Connected)));
    }

    /// TRAN-33 (C3, C4, T3): after the client's first data packet, a fresh repeated response
    /// is marked in the replay window, so its copy is a replay, and leaves the ack state alone.
    #[test]
    fn a_repeated_response_after_data_is_marked_and_not_acked() {
        let (client, mut server, _server_sent, response, now) = tapped_pair();
        let fresh = client.slots[0].as_ref().unwrap().next_seq + 5;
        let before = only_conn(&mut server).test_recv_state();
        let replays = only_conn(&mut server).stats().replays_rejected;
        let mut ev = TransportEvents::default();
        let mut datagram = response_at(&client, &response, fresh);
        server.handle(now, now, client_addr(1_001), &mut datagram, &mut ev);
        let conn = only_conn(&mut server);
        assert_eq!(
            conn.test_recv_state(),
            before,
            "after data the ack state is the data's"
        );
        assert_eq!(conn.stats().replays_rejected, replays);
        let mut copy = response_at(&client, &response, fresh);
        server.handle(now, now, client_addr(1_001), &mut copy, &mut ev);
        assert_eq!(
            only_conn(&mut server).stats().replays_rejected,
            replays + 1,
            "the copy is a replay"
        );
    }

    /// TRAN-33 (C1, C2): before the client's first data packet the accepted response is in
    /// the server's ack state, and a resent one joins it, so the server's first packet names
    /// the newest.
    #[test]
    fn responses_before_data_enter_the_servers_ack_state() {
        let key = Key::derive("tran-33", b"server");
        let net = LoopbackNet::new();
        let (mut server, _) = cache_server(&net, key, 64);
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let (mut client, client_sent) = tapped(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            client_addr(1_001),
        );
        client
            .connect(now, token_n(&minter, SERVER_ADDR, now.as_secs(), 1))
            .unwrap();
        let mut ev = TransportEvents::default();
        // Request, challenge, the first response; the server accepts it, and its `Connected`
        // waits on the net while the client resends.
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        assert_eq!(server.connected_count(), 1);
        let response_len = HEADER_BYTES + COOKIE_BYTES + 8 + TAG_BYTES;
        let responses = |sent: &Sent| -> Vec<u32> {
            sent.lock()
                .unwrap()
                .iter()
                .filter(|d| d.len() == response_len)
                .filter_map(|d| Header::read(d).map(|h| h.seq_low))
                .collect()
        };
        let first = responses(&client_sent)[0];
        let (highest, bits, _) = only_conn(&mut server).test_recv_state();
        assert_eq!(highest, Some(u64::from(first)));
        assert_eq!(bits, 0);
        now = now.add_millis(u64::from(client.config.handshake_resend_ms));
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        let sent = responses(&client_sent);
        assert_eq!(sent.len(), 2, "{sent:?}");
        let (highest, bits, _) = only_conn(&mut server).test_recv_state();
        assert_eq!(highest, Some(u64::from(sent[1])));
        assert_eq!(bits, 1 << (sent[1] - sent[0] - 1));
    }

    /// TRAN-33 (D1, T4): falling back to the token's next address forgets the responses sent
    /// to the first, and so does the first `Challenge` from the next: no old ring entry can be
    /// named.
    #[test]
    fn the_address_fallback_and_a_first_challenge_reset_the_response_ring() {
        let key = Key::derive("tran-33", b"server");
        let net = LoopbackNet::new();
        let a = SocketAddr::from(([127, 0, 0, 1], 40_100));
        let b = SocketAddr::from(([127, 0, 0, 1], 40_101));
        let mut server_a =
            Endpoint::loopback(EndpointDesc::server(PROTOCOL, layout(), key), &net, a).unwrap();
        let mut server_b =
            Endpoint::loopback(EndpointDesc::server(PROTOCOL, layout(), key), &net, b).unwrap();
        let minter = TokenMinter::new(PROTOCOL, key);
        let mut now = NetInstant::from_secs(1_000);
        let token = minter
            .mint(TokenParams {
                client_id: ClientId(7),
                server_addrs: vec![a, b],
                created: now.as_secs(),
                expires: now.as_secs() + 30,
                timeout_s: 1,
                user_data: [0; USER_DATA_BYTES],
                client_to_server_key: Key::derive("c2s", b"7"),
                server_to_client_key: Key::derive("s2c", b"7"),
                nonce: [7; 24],
            })
            .unwrap();
        let mut client = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, layout()),
            &net,
            client_addr(1_007),
        )
        .unwrap();
        let cid = client.connect(now, token).unwrap();
        let mut ev = TransportEvents::default();
        // A challenges; its answers to the responses never come.
        client.flush(now).unwrap();
        server_a.poll(now, &mut ev).unwrap();
        server_a.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
        for _ in 0..3 {
            now = now.add_millis(u64::from(client.config.handshake_resend_ms));
            client.flush(now).unwrap();
        }
        let ring = client.connection(cid).unwrap().test_ring_seqs();
        assert_eq!(ring.len(), 3, "responses to A: {ring:?}");
        // Past the token's 1 s: the client falls back to B.
        while client.connection(cid).unwrap().remote == a {
            now = now.add_millis(100);
            client.poll(now, &mut ev).unwrap();
            client.flush(now).unwrap();
            assert!(
                now.since(NetInstant::from_secs(1_000)) < 3_000_000,
                "no fallback"
            );
        }
        let conn = client.connection(cid).unwrap();
        assert_eq!(
            conn.test_ring_seqs(),
            Vec::<u64>::new(),
            "the fallback forgets A's"
        );
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Unsent);
        // A stale entry, as if the fallback had kept one: B's first `Challenge` drops it.
        let stale = client.connection_mut(cid).unwrap().test_connected_copy(now);
        for _ in 0..20 {
            now = now.add_millis(10);
            client.flush(now).unwrap();
            server_b.poll(now, &mut ev).unwrap();
            server_b.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
            if client.connected_count() == 1 {
                break;
            }
        }
        assert_eq!(client.connected_count(), 1);
        let ring = client.connection(cid).unwrap().test_ring_seqs();
        assert!(!ring.contains(&stale), "{ring:?}");
        assert!(!ring.is_empty(), "B's response is in the ring");
    }

    /// TRAN-33's client hold: two responses (`t0`, `t0 + 100 ms`), `Connected` at
    /// `t0 + 150 ms`, the round trip open. Returns the second response's sequence.
    fn client_held(client: &mut Endpoint, cid: ConnectionId, t0: NetInstant) -> u64 {
        let conn = client.connection_mut(cid).unwrap();
        conn.test_reopen_handshake();
        conn.test_connected_copy(t0);
        let second = conn.test_connected_copy(t0.add_millis(100));
        conn.test_connected_at(t0.add_millis(150));
        second
    }

    /// TRAN-33 (D4-D6, T5): the server's first packet naming the newest response seeds the
    /// client exactly, its claim clamped and taken off once; named just after it went out
    /// with 16 s claimed, the sample floors at 50 µs and the RTO stays at least `min_rto`.
    #[test]
    fn a_named_response_seeds_the_client_exactly_and_a_hostile_claim_is_clamped() {
        let (mut client, _server, cid, _sid, t0) = connected_pair();
        let second = client_held(&mut client, cid, t0);
        // Named 100 ms after the second response with 30 ms of ack delay: 70 ms, within the
        // 150 ms bound.
        let at = t0.add_millis(200);
        let conn = client.connection_mut(cid).unwrap();
        conn.test_keepalive(at, at, 5_000, FLAG_ACK_VALID, second, 30_000)
            .unwrap();
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert_eq!(conn.test_srtt_us(), 70_000.0);
        assert!(conn.stats().handshake_seed_exact);
        let conn = client.connection_mut(cid).unwrap();
        conn.test_reopen_handshake();
        conn.test_connected_copy(t0);
        let second = conn.test_connected_copy(t0.add_millis(100));
        conn.test_connected_at(t0.add_millis(100).add_micros(5));
        let at = t0.add_millis(100).add_micros(10);
        conn.test_keepalive(at, at, 5_001, FLAG_ACK_VALID, second, 16_000_000)
            .unwrap();
        assert_eq!(conn.test_srtt_us(), 50.0);
        assert!(conn.stats().handshake_seed_exact);
        assert!(conn.test_unit_rto_us(at) >= conn.test_min_rto_us());
        assert_eq!(
            conn.test_peer_ack_delay(at),
            Some(crate::MAX_ACK_DELAY_ALLOWANCE_US)
        );
    }

    /// TRAN-33 (D6, T5): no naming gives the bound, timed from the first response to
    /// `Connected`; so does a named sample longer than that bound, which only an ack delay
    /// cut by the clamp can give (the naming packet came long after, its earlier ones lost).
    #[test]
    fn an_unnamed_or_inflated_response_seeds_the_clients_bound() {
        let (mut client, _server, cid, _sid, t0) = connected_pair();
        client_held(&mut client, cid, t0);
        let at = t0.add_millis(200);
        let conn = client.connection_mut(cid).unwrap();
        conn.test_keepalive(at, at, 5_000, 0, 0, 0).unwrap();
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert!(!conn.stats().handshake_seed_exact);
        let unnamed = conn.test_srtt_us();
        assert_eq!(unnamed, 150_000.0, "the bound");
        // Named 350 ms after the second response with 300 ms claimed: 250 ms after the
        // clamp, past the 150 ms bound.
        let second = client_held(&mut client, cid, t0);
        let at = t0.add_millis(450);
        let conn = client.connection_mut(cid).unwrap();
        conn.test_keepalive(at, at, 5_001, FLAG_ACK_VALID, second, 300_000)
            .unwrap();
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert!(!conn.stats().handshake_seed_exact);
        assert_eq!(conn.test_srtt_us(), unnamed);
    }

    /// TRAN-33 (D3, T5): past the 1 s cap the client's round trip closes with the bound, and
    /// a naming packet after it changes nothing.
    #[test]
    fn a_response_named_after_the_cap_changes_nothing() {
        let (mut client, _server, cid, _sid, t0) = connected_pair();
        let second = client_held(&mut client, cid, t0);
        let cap = t0
            .add_millis(150)
            .add_micros(crate::connection::HANDSHAKE_HOLD_US);
        let conn = client.connection_mut(cid).unwrap();
        conn.test_scan_losses(cap);
        assert_eq!(conn.test_handshake_rtt(), HandshakeRtt::Closed);
        assert!(!conn.stats().handshake_seed_exact);
        let bound = conn.test_srtt_us();
        assert_eq!(bound, 150_000.0);
        let at = cap.add_millis(10);
        conn.test_keepalive(at, at, 5_000, FLAG_ACK_VALID, second, 0)
            .unwrap();
        assert!(!conn.stats().handshake_seed_exact);
        assert_eq!(conn.test_srtt_us(), bound);
    }

    /// TRAN-33 (D3, T6): while the client holds, acks and keep-alives still go out and the
    /// timeout still runs; a silent server ends the hold at 1 s, counted once.
    #[test]
    fn the_clients_hold_ends_after_a_second_and_the_timeout_still_runs() {
        let (mut client, _server, cid, _sid, mut now) = connected_pair();
        client_held(&mut client, cid, now);
        now = now.add_millis(150);
        let start = now;
        let mut ev = TransportEvents::default();
        let mut held = 0;
        let mut sent_in_hold = 0;
        let mut timed_out = None;
        let mut expired = 0;
        for i in 0..1_200 {
            now = now.add_millis(10);
            if client.connected_count() == 0 {
                timed_out.get_or_insert(now.since(start));
                break;
            }
            let conn = client.connection_mut(cid).unwrap();
            if i % 2 == 0 {
                conn.send(ChannelId(1), &[9; 20]).unwrap();
            }
            let before = client.counters().datagrams_sent;
            client.flush(now).unwrap();
            client.poll(now, &mut ev).unwrap();
            if now.since(start) < 900_000 {
                sent_in_hold += client.counters().datagrams_sent - before;
                let s = client.connection(cid).unwrap().stats();
                assert_eq!((s.packets_lost, resends_of(s)), (0, 0), "held at {i}");
                held = s.handshake_loss_holds;
            }
            if let Some(conn) = client.connection(cid) {
                expired = conn.stats().handshake_holds_expired;
            }
        }
        assert!(held > 0, "the hold ran");
        assert!(sent_in_hold > 0, "the client kept sending while it held");
        assert_eq!(expired, 1, "the hold ended on its cap, counted once");
        let ms = timed_out.expect("the timeout ran") / 1_000;
        assert!(
            (9_000..=11_000).contains(&ms),
            "timed out {ms} ms after `Connected`"
        );
    }
}
