//! One connection: channels, reliability, acks, statistics and packet building.
//!
//! Reliability is per message on top of packet acks: each packet records the reliable fragments
//! and the message ids it carried; an ack releases them, and a fragment not acked within the
//! retransmission timeout goes out again ahead of new data. Ordered channels hold out-of-order
//! fragments in a 1,024-entry window, so head-of-line blocking stays inside one channel.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;

use euc_math::BitWriter;

use crate::channel::{Channel, ChannelId, ChannelLayout, MAX_MESSAGE_BYTES};
use crate::config::TransportConfig;
use crate::crypto::{Direction, PacketKey, ReplayWindow, TAG_BYTES};
use crate::packet_log::{PacketDir, PacketLog, PacketLogDump, PacketLogEntry};
use crate::pmtu::Pmtu;
use crate::pool::FreeList;
use crate::stats::{Congestion, MaxWindow, RttEstimator, TransportStats, Window};
use crate::token::{ClientId, USER_DATA_BYTES};
use crate::wire::{
    self, block_len, put_block, Header, PacketType, ACK_HEADER_BYTES, FLAG_ACK_VALID, FLAG_PROBE,
    HEADER_BYTES, MAX_BLOCK_HEADER, PACKET_OVERHEAD,
};
use crate::{BitError, NetInstant, SendError};

/// Reliable fragments a receiver holds ahead of the next one it delivers, and the most a
/// sender has in flight per channel.
pub const RECV_WINDOW: u16 = 1024;
/// Sent packets remembered for acks.
const SENT_RING: usize = 1024;
/// How far past the newest opened sequence a datagram may be and still be opened or spend the
/// receive budget (TRAN-17): an honest peer cannot get 2^15 datagrams ahead within
/// `net.timeout_s`, and an off-path spoofer lands inside it once in 131,072 tries.
pub(crate) const MAX_SEQ_AHEAD: u64 = 1 << 15;
/// The largest round trip transport supports (TRAN-21, a Resolution of the delegated review,
/// 2026-11-14): with `rto` capped at 1 s the loss limit tops out at about 1.066 s, which leaves
/// room for 4 × rttvar, the peer's ack delay and jitter. A connection whose least round trip
/// over congestion control's 10 s window stays above it for its timeout ends with `Timeout`.
pub const MAX_SUPPORTED_RTT_US: u64 = 800_000;
/// The most of a peer's claimed ack delay transport believes (TRAN-26): what `on_ack` subtracts
/// from a sample and what the resend timeout allows for. The wire field can claim 16.4 s; past
/// this bound a peer could floor every sample at 50 µs or slow resends to itself without limit.
/// A security bound, not a tuning knob, so a constant (the delegated review's J4).
pub const MAX_ACK_DELAY_ALLOWANCE_US: u64 = 100_000;
/// Whether TRAN-21's late acks are off on this thread (`faults::set_late_ack_off`); always
/// `false` without the `test-faults` feature.
fn late_ack_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::late_ack_off() {
        return true;
    }
    false
}
/// Whether TRAN-24's handshake seed is off on this thread (`faults::set_handshake_seed_off`);
/// always `false` without the `test-faults` feature.
fn handshake_seed_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::handshake_seed_off() {
        return true;
    }
    false
}
/// Whether TRAN-31's named `Connected` is off on this thread (`faults::set_connected_ack_off`):
/// the client does not ack `Connected` and the server keeps no ring of its sends; always
/// `false` without the `test-faults` feature.
fn connected_ack_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::connected_ack_off() {
        return true;
    }
    false
}
/// Whether TRAN-33's named response is off on this thread (`faults::set_response_ack_off`):
/// the server does not ack responses and the client keeps no ring of them; always `false`
/// without the `test-faults` feature.
pub(crate) fn response_ack_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::response_ack_off() {
        return true;
    }
    false
}
/// Whether TRAN-31's probe gate is off on this thread (`faults::set_probe_gate_off`); always
/// `false` without the `test-faults` feature.
fn probe_gate_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::probe_gate_off() {
        return true;
    }
    false
}
/// Whether J10's cap on a seed in doubt is off on this thread (`faults::set_seed_cap_off`);
/// always `false` without the `test-faults` feature.
fn seed_cap_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::seed_cap_off() {
        return true;
    }
    false
}
/// Whether J9's seed doubt is off on this thread (`faults::set_seed_doubt_off`); always
/// `false` without the `test-faults` feature.
fn seed_doubt_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::seed_doubt_off() {
        return true;
    }
    false
}
/// Whether TRAN-26's ack-delay allowance is off on this thread
/// (`faults::set_ack_delay_allowance_off`); always `false` without the `test-faults` feature.
fn ack_delay_allowance_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::ack_delay_allowance_off() {
        return true;
    }
    false
}
/// The longest the server holds loss verdicts and unit resends while `Connected`'s round trip
/// is open (TRAN-24, the delegated review's J7).
pub const HANDSHAKE_HOLD_US: u64 = 1_000_000;
/// The default client resend interval for `ChallengeResponse` (`net.handshake_resend_ms`'s
/// default), which paces the server's `Connected` copies: the server sends one for each
/// repeated response that passes its rate limiter, not on a timer of its own (TRAN-31).
pub(crate) const DEFAULT_RESPONSE_RESEND_US: u64 = 100_000;
/// The `Connected` sends the server remembers, by sequence and time, so the client's first
/// packet can name the one it answers (TRAN-31, ruling Q2): twice the supported round trip at
/// the default client resend interval. 256 bytes a connection, fixed.
pub(crate) const CONNECTED_SENDS: usize = 16;
const _: () =
    assert!(CONNECTED_SENDS as u64 * DEFAULT_RESPONSE_RESEND_US >= 2 * MAX_SUPPORTED_RTT_US);

/// Server: `Connected`'s round trip (TRAN-24, TRAN-31). An explicit state, so no count of
/// sends can close it (ruling R5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HandshakeRtt {
    /// No `Connected` sent: a client, or a server before its first.
    Unsent,
    /// Sent, and no packet from the client has closed it: the first and last sends' times and
    /// the count.
    Open {
        first: NetInstant,
        last: NetInstant,
        sends: u32,
    },
    /// The client's first authenticated packet closed it.
    Closed,
}
/// Message ids whose ack state is remembered.
const MESSAGE_STATES: usize = 16_384;
/// The most datagrams one connection sends per flush.
pub const MAX_PACKETS_PER_FLUSH: usize = 4;
/// Spare message bodies kept per connection (TRAN-12): 32 × `net.mtu_floor` (37.5 KiB at the
/// 1,200-byte default).
pub(crate) const SPARE_BODIES: usize = 32;
/// Spare per-packet lists kept per connection, of each kind.
const SPARE_PACKET_LISTS: usize = 64;

/// A connection's handle. On a server it is also the id on the wire (24 bits). It is reflected
/// so components that name a connection, such as replication's `Owner`, can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, euc_reflect::Reflect)]
pub struct ConnectionId(pub u32);

impl ConnectionId {
    /// The first id of the server's local seats (BEH-10): players the server runs itself, such
    /// as bots, keyed like a connection in its input and ownership, but never a transport
    /// connection. Every transport id fits in 24 bits (a generation of 1 to 1023 above a 14-bit
    /// slot), so no seat is ever allocated, sent on the wire or named by a client. Seats sort
    /// after every client.
    pub const LOCAL_SEAT_BASE: u32 = 0xFFFF_0000;

    /// Seat `n` in its `generation`. A seat refilled after its bot left takes the next
    /// generation, so the new occupant never inherits the old one's per-connection state.
    pub const fn local_seat(n: u8, generation: u8) -> Self {
        Self(Self::LOCAL_SEAT_BASE | (generation as u32) << 8 | n as u32)
    }

    /// True for a local seat, never for a transport connection.
    pub const fn is_local_seat(self) -> bool {
        self.0 >= Self::LOCAL_SEAT_BASE
    }

    /// The seat number and generation of a local seat.
    pub const fn seat(self) -> Option<(u8, u8)> {
        if self.is_local_seat() {
            Some(((self.0 & 0xFF) as u8, ((self.0 >> 8) & 0xFF) as u8))
        } else {
            None
        }
    }
}

/// A sent message, for ack notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId(pub u64);

/// Whether every packet carrying a message has been acked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckState {
    /// Not yet acked (reliable messages stay here until every fragment is).
    Pending,
    Acked,
    /// An unreliable or sequenced message whose packet was lost, or that was dropped unsent.
    Lost,
    /// Too old to remember, or never sent on this connection.
    Unknown,
}

/// Why a connection ended. One byte on the wire, in `Denied` and `Disconnect`. Codes are
/// append-only and never reused; a receiver reads an unknown code in `Denied` as
/// `ProtocolError` and in `Disconnect` as `Closed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DisconnectReason {
    Timeout,
    Closed,
    Kicked,
    TokenExpired,
    ProtocolError,
    ServerFull,
    Banned,
    /// The client's channel layout or one of its named schemas (such as `euc.input`) differs
    /// from the server's (INPUT-09). Only the handshake sends it; a peer built before it reads
    /// it as `ProtocolError` in `Denied` and as `Closed` in `Disconnect`.
    LayoutMismatch,
}

impl DisconnectReason {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Timeout => 0,
            Self::Closed => 1,
            Self::Kicked => 2,
            Self::TokenExpired => 3,
            Self::ProtocolError => 4,
            Self::ServerFull => 5,
            Self::Banned => 6,
            Self::LayoutMismatch => 7,
        }
    }

    pub(crate) fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            0 => Self::Timeout,
            1 => Self::Closed,
            2 => Self::Kicked,
            3 => Self::TokenExpired,
            4 => Self::ProtocolError,
            5 => Self::ServerFull,
            6 => Self::Banned,
            7 => Self::LayoutMismatch,
            _ => return None,
        })
    }
}

/// Where a connection is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Client: sending connection requests.
    Connecting,
    /// Client: answering the server's challenge.
    Challenged,
    Connected,
    /// Closing: disconnect packets go out on the next flush.
    Disconnecting(DisconnectReason),
    Disconnected(DisconnectReason),
}

/// Metadata of the datagram that carried a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub sequence: u64,
    pub received_at: NetInstant,
    /// The sender's clock in quarter milliseconds (low 16 bits), for clock sync.
    pub remote_send_time: u16,
    pub size_bytes: u16,
}

/// A message delivered by [`crate::Endpoint::poll`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedMessage {
    pub connection: ConnectionId,
    pub channel: ChannelId,
    pub packet: Packet,
    pub payload: Vec<u8>,
}

struct OutMsg {
    msg: MessageId,
    seq: u16,
    data: Vec<u8>,
    flushes: u8,
    queued_bytes: usize,
}

struct OutUnit {
    id: u16,
    msg: MessageId,
    frag: Option<(u8, u16)>,
    data: Vec<u8>,
    last_sent: Option<NetInstant>,
    acked: bool,
}

struct SendChannel {
    kind: Channel,
    messages: VecDeque<OutMsg>,
    next_seq: u16,
    units: VecDeque<OutUnit>,
    next_unit: u16,
}

struct RecvUnit {
    frag: Option<(u8, u16)>,
    data: Vec<u8>,
    done: bool,
}

struct RecvChannel {
    kind: Channel,
    newest: Option<u16>,
    next: u16,
    slots: Vec<Option<RecvUnit>>,
}

#[derive(Default)]
struct SentPacket {
    seq: u64,
    live: bool,
    sent_at: NetInstant,
    acked: bool,
    /// Declared lost by its timeout but still live: a late ack is still taken (TRAN-21).
    lost: bool,
    /// The loss window's bucket the verdict was counted in, for a late ack to take it back.
    lost_bucket: u64,
    /// The black-hole generation its loss was counted in, for a late ack to take it back
    /// (TRAN-25).
    pmtu_counted: Option<u64>,
    /// Datagram bytes, for path MTU discovery.
    size: u16,
    /// A path MTU probe: its loss is not packet loss.
    probe: bool,
    units: Vec<(u8, u16)>,
    msgs: Vec<MessageId>,
}

#[derive(Clone, Copy)]
struct MsgState {
    units_left: u32,
    state: AckState,
    /// Its channel's index, for [`Connection::is_delivered`].
    channel: u8,
}

/// A connection's traffic keys and wire identity.
pub(crate) struct Keys {
    pub send: PacketKey,
    pub recv: PacketKey,
    pub send_dir: Direction,
    pub recv_dir: Direction,
}

/// One connection.
pub struct Connection {
    pub(crate) id: ConnectionId,
    pub(crate) wire_id: u32,
    pub(crate) remote: SocketAddr,
    /// The player's address: `remote`, or the address a trusted gateway's relay frame named
    /// (TRAN-35). Bans, the handshake limiter and the used-token record key on it.
    pub(crate) peer: SocketAddr,
    pub(crate) state: ConnectionState,
    pub(crate) client_id: ClientId,
    pub(crate) user_data: Box<[u8; USER_DATA_BYTES]>,
    pub(crate) server_info: u64,
    pub(crate) token_id: u64,
    pub(crate) keys: Keys,
    protocol_id: u64,
    wire_revision: u16,
    layout: Arc<ChannelLayout>,
    config: Arc<TransportConfig>,
    pub(crate) next_seq: u64,
    pub(crate) replay: ReplayWindow,
    recv_highest: Option<u64>,
    recv_bits: u32,
    recv_highest_at: NetInstant,
    /// A connection packet has been tracked (`track_received`): handshake packets no longer
    /// enter the ack state (TRAN-33, ruling C4).
    data_tracked: bool,
    ack_dirty: bool,
    sent: Vec<SentPacket>,
    send: Vec<SendChannel>,
    recv: Vec<RecvChannel>,
    next_msg: u64,
    msg_base: u64,
    msg_states: VecDeque<MsgState>,
    rtt: RttEstimator,
    /// `L`, the lower end of a handshake seed in doubt (J9), until the first data sample: it
    /// caps the unit RTO meanwhile (J10).
    seed_lower_us: Option<u64>,
    /// A data packet's ack has given a round-trip sample (TRAN-24 follow-up).
    data_sampled: bool,
    /// When this end became connected: the server on `Connected`'s first send, the client on
    /// its arrival. Starts TRAN-31's probe gate ([`Connection::probe_held`]).
    connected_at: Option<NetInstant>,
    cc: Congestion,
    budget: u32,
    bucket: f64,
    last_bucket: Option<NetInstant>,
    /// The receive budget (TRAN-17): datagrams this connection may still have opened.
    recv_tokens: f64,
    last_recv_tokens: Option<NetInstant>,
    jitter_us: f64,
    last_transit: Option<(u16, NetInstant)>,
    send_rate: Window<10>,
    recv_rate: Window<10>,
    loss: Window<20>,
    /// Since when the least round trip has been above [`MAX_SUPPORTED_RTT_US`] (TRAN-21, C7).
    rtt_over_since: Option<NetInstant>,
    /// The largest ack delay the peer claimed in each second of the last ten, each clamped to
    /// [`MAX_ACK_DELAY_ALLOWANCE_US`] (TRAN-26, RFC 9002's `max_ack_delay`).
    peer_ack_delay: MaxWindow,
    /// Server: when `Connected` was first and last sent and how many times (TRAN-24). The
    /// first packet the client authenticates after it gives the handshake's round-trip sample:
    /// exact if it went out once, bounded otherwise (J7, J9).
    pub(crate) handshake_rtt: HandshakeRtt,
    /// The last [`CONNECTED_SENDS`] `Connected` sends, by sequence and time, written at
    /// `cursor` (TRAN-31). Unwritten entries hold `u64::MAX`, which no sent packet has.
    handshake_ring: [(u64, NetInstant); CONNECTED_SENDS],
    handshake_cursor: usize,
    /// The last loss scan was held by the handshake (TRAN-32): the next one that is not says
    /// whether the hold ended on its cap.
    handshake_holding: bool,
    pub(crate) stats: TransportStats,
    pub(crate) last_recv: NetInstant,
    last_send: Option<NetInstant>,
    pub(crate) timeout_us: u64,
    pending_reliable: usize,
    pub(crate) acked_events: Vec<MessageId>,
    pub(crate) lost_events: Vec<MessageId>,
    rotate: usize,
    body: Vec<u8>,
    order: Vec<usize>,
    /// Spare message bodies for `send`, `send_with` and fragments (TRAN-12): `net.mtu_floor`
    /// bytes each, at most [`SPARE_BODIES`].
    bodies: FreeList,
    /// Scratch for messages dropped stale in `flush`.
    expired: Vec<MessageId>,
    /// Scratch for reliable messages completed by one packet.
    ready: Vec<Vec<u8>>,
    /// Spare per-packet unit and message lists, so a packet in the sent ring reuses an acked
    /// packet's lists instead of allocating on the ring's first lap (at most
    /// [`SPARE_PACKET_LISTS`] each).
    spare_units: Vec<Vec<(u8, u16)>>,
    spare_msgs: Vec<Vec<MessageId>>,
    scan_from: u64,
    pmtu: Pmtu,
    log: Option<PacketLog>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("id", &self.id)
            .field("remote", &self.remote)
            .field("state", &self.state)
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

pub(crate) struct ConnectionInit {
    pub id: ConnectionId,
    pub wire_id: u32,
    pub remote: SocketAddr,
    pub state: ConnectionState,
    pub client_id: ClientId,
    pub user_data: Box<[u8; USER_DATA_BYTES]>,
    pub token_id: u64,
    pub keys: Keys,
    pub protocol_id: u64,
    /// The endpoint's [`wire::WIRE_REVISION`].
    pub wire_revision: u16,
    pub layout: Arc<ChannelLayout>,
    pub config: Arc<TransportConfig>,
    pub timeout_s: u16,
    pub now: NetInstant,
    /// Keep the packet log ring (`net.packet_log`).
    pub packet_log: bool,
}

impl Connection {
    pub(crate) fn new(init: ConnectionInit) -> Self {
        let config = init.config;
        let (config_mtu, config_mtu_max) = (config.mtu, config.mtu_max);
        let budget = config.default_send_budget;
        let timeout_s = if init.timeout_s == 0 {
            config.timeout_s
        } else {
            init.timeout_s
        };
        let send = init
            .layout
            .channels()
            .iter()
            .map(|c| SendChannel {
                kind: c.kind,
                messages: VecDeque::new(),
                next_seq: 0,
                units: VecDeque::new(),
                next_unit: 0,
            })
            .collect();
        let recv = init
            .layout
            .channels()
            .iter()
            .map(|c| RecvChannel {
                kind: c.kind,
                newest: None,
                next: 0,
                slots: if c.kind.is_reliable() {
                    (0..RECV_WINDOW).map(|_| None).collect()
                } else {
                    Vec::new()
                },
            })
            .collect();
        let stats = TransportStats {
            mtu: config.mtu,
            ..TransportStats::default()
        };
        Self {
            id: init.id,
            wire_id: init.wire_id,
            remote: init.remote,
            peer: init.remote,
            state: init.state,
            client_id: init.client_id,
            user_data: init.user_data,
            server_info: 0,
            token_id: init.token_id,
            keys: init.keys,
            protocol_id: init.protocol_id,
            wire_revision: init.wire_revision,
            layout: init.layout,
            cc: Congestion::new(config.cc_enabled, config.cc_queue_delay_ms, budget),
            config,
            next_seq: 0,
            replay: ReplayWindow::default(),
            recv_highest: None,
            recv_bits: 0,
            recv_highest_at: init.now,
            data_tracked: false,
            ack_dirty: false,
            sent: (0..SENT_RING).map(|_| SentPacket::default()).collect(),
            send,
            recv,
            next_msg: 0,
            msg_base: 0,
            // Made at full size (128 KiB): growing it would allocate on the hot path until the
            // 16,384th message (TRAN-12).
            msg_states: VecDeque::with_capacity(MESSAGE_STATES),
            rtt: RttEstimator::default(),
            seed_lower_us: None,
            data_sampled: false,
            connected_at: (init.state == ConnectionState::Connected).then_some(init.now),
            budget,
            bucket: 0.0,
            last_bucket: None,
            recv_tokens: 0.0,
            last_recv_tokens: None,
            jitter_us: 0.0,
            last_transit: None,
            send_rate: Window::new(100_000),
            recv_rate: Window::new(100_000),
            loss: Window::new(250_000),
            rtt_over_since: None,
            handshake_rtt: HandshakeRtt::Unsent,
            handshake_ring: [(u64::MAX, NetInstant::ZERO); CONNECTED_SENDS],
            handshake_cursor: 0,
            handshake_holding: false,
            peer_ack_delay: MaxWindow::default(),
            stats,
            last_recv: init.now,
            last_send: None,
            timeout_us: u64::from(timeout_s) * 1_000_000,
            pending_reliable: 0,
            acked_events: Vec::new(),
            lost_events: Vec::new(),
            rotate: 0,
            body: Vec::with_capacity(1500),
            order: Vec::with_capacity(16),
            bodies: FreeList::new(SPARE_BODIES, usize::from(config_mtu)),
            expired: Vec::new(),
            ready: Vec::new(),
            spare_units: Vec::with_capacity(SPARE_PACKET_LISTS),
            spare_msgs: Vec::with_capacity(SPARE_PACKET_LISTS),
            scan_from: 0,
            pmtu: Pmtu::new(config_mtu, config_mtu_max),
            log: init.packet_log.then(PacketLog::new),
        }
    }

    pub fn id(&self) -> ConnectionId {
        self.id
    }

    pub fn state(&self) -> ConnectionState {
        self.state
    }

    pub fn is_connected(&self) -> bool {
        self.state == ConnectionState::Connected
    }

    /// The client id from the connect token.
    pub fn client_id(&self) -> ClientId {
        self.client_id
    }

    /// Opaque bytes from the connect token (online services' join token). Zero on clients.
    pub fn user_data(&self) -> &[u8; USER_DATA_BYTES] {
        &self.user_data
    }

    /// What the server said about itself in `Connected` (its tick rate, for example). Zero on
    /// servers.
    pub fn server_info(&self) -> u64 {
        self.server_info
    }

    /// Where this connection's datagrams go: the peer's socket, or for a relayed browser
    /// player the gateway's port for the session.
    pub fn remote_addr(&self) -> SocketAddr {
        self.remote
    }

    /// The player's address: [`Self::remote_addr`], or for a player relayed by a trusted
    /// WebTransport gateway, the address the gateway's frame named (TRAN-35).
    pub fn peer_addr(&self) -> SocketAddr {
        self.peer
    }

    /// The largest datagram this endpoint sends on the connection now: `net.mtu_floor`, raised
    /// by path MTU discovery up to `net.mtu_max`. This is the send direction only; the peer
    /// searches its own and may differ.
    pub fn mtu(&self) -> u16 {
        self.pmtu.current()
    }

    pub fn layout(&self) -> &ChannelLayout {
        &self.layout
    }

    /// Payload bytes one unreliable or sequenced message may carry. Sized for `net.mtu_floor`,
    /// so a path that shrinks never strands a queued message.
    pub fn max_unreliable_bytes(&self) -> usize {
        usize::from(self.config.mtu) - PACKET_OVERHEAD - MAX_BLOCK_HEADER
    }

    fn fragment_bytes(&self) -> usize {
        self.max_unreliable_bytes()
    }

    /// The connection's spare message bodies.
    #[cfg(test)]
    pub(crate) fn spare_bodies(&mut self) -> &mut FreeList {
        &mut self.bodies
    }

    /// TRAN-21's tests drive acks and loss scans by hand.
    #[cfg(test)]
    pub(crate) fn test_on_ack(&mut self, now: NetInstant, at: NetInstant, seq: u64, newest: bool) {
        self.on_ack(now, at, seq, newest, 0);
    }

    /// Forgets every round-trip sample and the handshake's round trip, as on a server before
    /// its first `Connected` (TRAN-31's tests).
    #[cfg(test)]
    pub(crate) fn test_reopen_handshake(&mut self) {
        self.rtt = RttEstimator::default();
        self.seed_lower_us = None;
        self.data_sampled = false;
        self.handshake_rtt = HandshakeRtt::Unsent;
        self.handshake_ring = [(u64::MAX, NetInstant::ZERO); CONNECTED_SENDS];
        self.handshake_cursor = 0;
        self.peer_ack_delay = MaxWindow::default();
        self.stats.handshake_seed_exact = false;
    }

    /// Marks this end connected at `at`, as `note_connected` does (TRAN-33's client tests).
    #[cfg(test)]
    pub(crate) fn test_connected_at(&mut self, at: NetInstant) {
        self.connected_at = Some(at);
    }

    /// The sequences the handshake ring holds (TRAN-31's copies, TRAN-33's responses).
    #[cfg(test)]
    pub(crate) fn test_ring_seqs(&self) -> Vec<u64> {
        self.handshake_ring
            .iter()
            .map(|(seq, _)| *seq)
            .filter(|seq| *seq != u64::MAX)
            .collect()
    }

    /// Seals nothing: notes a `Connected` copy as `send_connected` does, at the next sequence.
    #[cfg(test)]
    pub(crate) fn test_connected_copy(&mut self, now: NetInstant) -> u64 {
        let seq = self.next_seq;
        self.note_handshake_sent(seq, now);
        self.next_seq += 1;
        seq
    }

    /// `on_payload` on a keep-alive body acking `acked` (low 16 bits) with `claim_us` of ack
    /// delay, arriving at `at` as `seq`.
    #[cfg(test)]
    pub(crate) fn test_keepalive(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        seq: u64,
        flags: u8,
        acked: u64,
        claim_us: u64,
    ) -> Result<(), ()> {
        let mut body = Vec::new();
        body.extend_from_slice(&(acked as u16).to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&((claim_us / 250).min(u64::from(u16::MAX)) as u16).to_le_bytes());
        let mut out = Vec::new();
        let mut payloads = FreeList::new(4, 64);
        let size = body.len();
        self.on_payload(now, at, seq, flags, &body, size, &mut out, &mut payloads)
    }

    #[cfg(test)]
    pub(crate) fn test_handshake_rtt(&self) -> HandshakeRtt {
        self.handshake_rtt
    }

    /// Whether the handshake's loss hold is on at `now` (TRAN-24's `handshake_open`).
    #[cfg(test)]
    pub(crate) fn test_handshake_open(&self, now: NetInstant) -> bool {
        self.handshake_open(now)
    }

    /// When the least round trip went over the supported one, if it has (TRAN-21).
    #[cfg(test)]
    pub(crate) fn test_rtt_over_since(&self) -> Option<NetInstant> {
        self.rtt_over_since
    }

    /// The receive tracking the ack fields are built from: the highest sequence, its bits, and
    /// the jitter estimate (TRAN-31's S1 tests).
    #[cfg(test)]
    pub(crate) fn test_recv_state(&self) -> (Option<u64>, u32, f64) {
        (self.recv_highest, self.recv_bits, self.jitter_us)
    }

    #[cfg(test)]
    pub(crate) fn test_peer_ack_delay(&self, now: NetInstant) -> Option<u64> {
        self.peer_ack_delay.max(now)
    }

    #[cfg(test)]
    pub(crate) fn test_on_newest_ack(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        seq: u64,
        ack_delay_claim_us: u64,
    ) {
        self.on_newest_ack(now, at, seq, ack_delay_claim_us);
    }

    #[cfg(test)]
    pub(crate) fn test_scan_losses(&mut self, now: NetInstant) {
        self.scan_losses(now);
    }

    /// The next packet's sequence number.
    #[cfg(test)]
    pub(crate) fn test_next_seq(&self) -> u64 {
        self.next_seq
    }

    /// A sent record's units, if the ring still holds `seq` and it is live.
    #[cfg(test)]
    pub(crate) fn test_units(&self, seq: u64) -> Option<Vec<(u8, u16)>> {
        let rec = &self.sent[(seq % SENT_RING as u64) as usize];
        (rec.seq == seq && rec.live).then(|| rec.units.clone())
    }

    /// A sent record's (live, lost, probe), if the ring still holds `seq`.
    #[cfg(test)]
    pub(crate) fn test_record(&self, seq: u64) -> Option<(bool, bool, bool)> {
        let rec = &self.sent[(seq % SENT_RING as u64) as usize];
        (rec.seq == seq).then_some((rec.live, rec.lost, rec.probe))
    }

    /// RTT samples taken, the current RTO, bytes of reliable data unacked, and the loss
    /// window's (sent, lost) at `now`.
    #[cfg(test)]
    pub(crate) fn test_rtt_samples(&self) -> u64 {
        self.rtt.samples()
    }

    /// TRAN-24: the handshake's round trip, from the first send at `sent` to the answer at `at`,
    /// seeds the estimator, as RFC 6298 and RFC 9002 take their first sample from the
    /// handshake. Only before any sample, at or after `sent`, and within the connection's
    /// timeout (C3); floored at 50 µs as `on_ack`'s samples are. It never sets
    /// `rtt_over_since`: the over-RTT verdict stays with data samples (TRAN-21, C7).
    ///
    /// `once`: the message went out once, so the sample is exact and also seeds congestion
    /// control's min window. After a resend the answer may be to any send, so the round trip
    /// lies between `U`, timed from the first send, and `L`, from the last: the estimator takes
    /// `srtt = U`, the safe side, with `rttvar = max((U - L) / 2, min_rto / 4)` for the doubt
    /// (J9), so the RTO is `U + max(2 (U - L), min_rto)`, not RFC 6298's `3U`. The min window
    /// does not take it (J7).
    pub(crate) fn seed_rtt(
        &mut self,
        now: NetInstant,
        sent: NetInstant,
        last: NetInstant,
        at: NetInstant,
        once: bool,
    ) {
        if handshake_seed_off() || self.rtt.has_sample() || at < sent {
            return;
        }
        let rtt = at.since(sent);
        if rtt > self.timeout_us {
            return;
        }
        let rtt = rtt.max(50);
        if once || seed_doubt_off() {
            self.rtt.sample(rtt);
        }
        if once {
            let losses = self.real_losses();
            self.cc.on_rtt(now, rtt, losses);
            self.stats.handshake_seed_exact = true;
        } else if !seed_doubt_off() {
            let lower = if last <= at { at.since(last) } else { 0 };
            let floor = u64::from(self.config.min_rto_ms) * 1000 / 4;
            self.rtt
                .seed_bound(rtt, (rtt.saturating_sub(lower) / 2).max(floor));
            self.seed_lower_us = Some(lower);
        }
    }

    /// Server: `Connected` is out, no packet from the client has closed its round trip, there
    /// is no sample yet, and it went out under [`HANDSHAKE_HOLD_US`] ago (TRAN-24, J7). No ack
    /// can arrive before the client's first packet, so until then nothing is declared lost and
    /// no unit is resent. Acks, keep-alives, the timeout and handshake resends go on as ever.
    fn handshake_open(&self, now: NetInstant) -> bool {
        self.handshake_unclosed() && self.connected_since(now) < HANDSHAKE_HOLD_US
    }

    /// TRAN-31's probe gate, the one predicate both ends use (R14): no path MTU probe until this
    /// end's first data sample, at most [`HANDSHAKE_HOLD_US`] after it became connected. A probe
    /// is acked without a sample (Karn), so one sent in the first flush can be the newest packet
    /// the peer's first ack names, and starve the first sample a round trip or more.
    fn probe_held(&self, now: NetInstant) -> bool {
        !probe_gate_off()
            && !self.data_sampled
            && self
                .connected_at
                .is_some_and(|at| now.since(at) < HANDSHAKE_HOLD_US)
    }

    /// Marks the client connected at `at`, `Connected`'s arrival (TRAN-31's probe gate).
    pub(crate) fn note_connected(&mut self, at: NetInstant) {
        self.connected_at = Some(at);
    }

    /// `Connected` is out and nothing has closed its round trip: no sample, no packet from the
    /// client after it.
    fn handshake_unclosed(&self) -> bool {
        !handshake_seed_off()
            && !self.rtt.has_sample()
            && matches!(self.handshake_rtt, HandshakeRtt::Open { .. })
    }

    /// Microseconds the hold has run: on the server since `Connected` first went out (0 before
    /// it does), on the client since `Connected` arrived (TRAN-33, ruling D3; `u64::MAX` before
    /// it does, so the client holds nothing while it is still answering challenges).
    fn connected_since(&self, now: NetInstant) -> u64 {
        if self.is_client() {
            return self.connected_at.map_or(u64::MAX, |at| now.since(at));
        }
        match self.handshake_rtt {
            HandshakeRtt::Open { first, .. } => now.since(first),
            _ => 0,
        }
    }

    /// This end sends to the server.
    fn is_client(&self) -> bool {
        self.keys.send_dir == Direction::ClientToServer
    }

    /// The ring is off on this end: TRAN-31's switch for the server's `Connected` copies,
    /// TRAN-33's for the client's responses.
    fn ring_off(&self) -> bool {
        if self.is_client() {
            response_ack_off()
        } else {
            connected_ack_off()
        }
    }

    /// Client: forgets its responses' ring and round trip, wherever TRAN-24 resets their
    /// times: the fall back to the token's next address and the first `Challenge` (TRAN-33,
    /// ruling D1), so no response to an earlier address or challenge can be named.
    pub(crate) fn reset_handshake_ring(&mut self) {
        self.handshake_rtt = HandshakeRtt::Unsent;
        self.handshake_ring = [(u64::MAX, NetInstant::ZERO); CONNECTED_SENDS];
        self.handshake_cursor = 0;
    }

    /// Client: `Connected` answered its only response, so TRAN-24 seeded exactly at its
    /// arrival and the round trip is over (TRAN-33, ruling D6).
    pub(crate) fn close_handshake_at_connected(&mut self) {
        if matches!(self.handshake_rtt, HandshakeRtt::Open { .. }) {
            self.handshake_rtt = HandshakeRtt::Closed;
        }
    }

    /// The handshake's round trip is open with more than one send: the client's seed waits for
    /// the server's first packet (TRAN-33, ruling D6).
    pub(crate) fn handshake_resent(&self) -> bool {
        matches!(self.handshake_rtt, HandshakeRtt::Open { sends, .. } if sends > 1)
    }

    /// Notes a handshake message sealed as `seq` at `now`: the server's `Connected` copies
    /// (TRAN-24's times and count, and TRAN-31's ring), and the client's `ChallengeResponse`
    /// copies (TRAN-33). Called only after `seal` succeeded. A copy after the round trip closed
    /// changes nothing.
    pub(crate) fn note_handshake_sent(&mut self, seq: u64, now: NetInstant) {
        self.handshake_rtt = match self.handshake_rtt {
            HandshakeRtt::Unsent => HandshakeRtt::Open {
                first: now,
                last: now,
                sends: 1,
            },
            HandshakeRtt::Open { first, sends, .. } => HandshakeRtt::Open {
                first,
                last: now,
                sends: sends.saturating_add(1),
            },
            HandshakeRtt::Closed => return,
        };
        if !self.ring_off() {
            self.handshake_ring[self.handshake_cursor] = (seq, now);
            self.handshake_cursor = (self.handshake_cursor + 1) % CONNECTED_SENDS;
        }
    }

    /// Server: while `Connected`'s round trip is open, the send time of the `Connected` copy a
    /// packet's newest ack names, if the ring holds it (TRAN-31, R4): only the newest ack, with
    /// the ack flag set, rebuilt as `on_payload` rebuilds it. `ack_bits` never name one.
    fn named_handshake(&self, flags: u8, ack16: u16) -> Option<NetInstant> {
        if !matches!(self.handshake_rtt, HandshakeRtt::Open { .. })
            || self.ring_off()
            || flags & FLAG_ACK_VALID == 0
            || self.next_seq == 0
        {
            return None;
        }
        let acked = wire::reconstruct_ack(ack16, self.next_seq - 1)?;
        self.handshake_ring
            .iter()
            .find(|(seq, _)| *seq == acked)
            .map(|(_, at)| *at)
    }

    /// Server: closes `Connected`'s round trip, once, on the client's first authenticated
    /// packet arriving at `at` (TRAN-24, TRAN-31). `exact`: the send its newest ack names and
    /// the claimed ack delay, clamped; the seed is then that copy's sample by
    /// [`Self::ack_sample`], `on_ack`'s own rule, and exact (J7 rule 1). Otherwise TRAN-24's
    /// seed: exact after a single send, a bound after several (J9). A `Disconnect`, a probe or
    /// bad blocks close it with `None`, as before.
    pub(crate) fn close_handshake(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        exact: Option<(NetInstant, u64)>,
    ) {
        let HandshakeRtt::Open { first, last, sends } = self.handshake_rtt else {
            return;
        };
        self.handshake_rtt = HandshakeRtt::Closed;
        // Client (TRAN-33): the responses' round trip ended when `Connected` arrived, so the
        // bound is timed to that arrival, as TRAN-24 timed it there; and past the hold's cap no
        // packet names a response any more (ruling D3, T5).
        let (at_bound, exact) = match self.connected_at {
            Some(connected) if self.is_client() => {
                // A named response's sample can only be longer than the bound (its first send
                // to `Connected`) when the server's claimed ack delay was cut by the clamp: the
                // naming packet came long after the response, its earlier ones lost. Such a
                // sample is not exact, so the bound seeds instead.
                let bound = connected.since(first);
                let exact = exact.filter(|&(sent, ack_delay_us)| {
                    at.since(connected) < HANDSHAKE_HOLD_US
                        && self
                            .ack_sample(at, sent, ack_delay_us)
                            .is_some_and(|rtt| rtt <= bound)
                });
                (connected, exact)
            }
            _ => (at, exact),
        };
        match exact {
            Some((sent, ack_delay_us)) => {
                if handshake_seed_off() || self.rtt.has_sample() {
                    return;
                }
                let Some(rtt) = self.ack_sample(at, sent, ack_delay_us) else {
                    return;
                };
                self.rtt.sample(rtt);
                let losses = self.real_losses();
                self.cc.on_rtt(now, rtt, losses);
                self.stats.handshake_seed_exact = true;
            }
            None => self.seed_rtt(now, first, last, at_bound, sends == 1),
        }
    }

    /// Client: records `Connected`'s sequence as received, so the first packet's ack names it
    /// (TRAN-31, S1). Only on the `Connected` that opened, after every check, before any data
    /// packet: `recv_highest` is still `None`. No jitter sample: `Connected` carries no send
    /// time. Arrival `at`, so the ack delay claimed covers exactly the hold of `Connected`.
    pub(crate) fn track_handshake(&mut self, at: NetInstant, seq: u64) {
        debug_assert!(self.recv_highest.is_none(), "Connected after a data packet");
        if self.recv_highest.is_some() || connected_ack_off() {
            return;
        }
        self.record_handshake(at, seq);
        self.ack_dirty = true;
    }

    /// Server: records the `ChallengeResponse` that opened this connection as received, by its
    /// arrival `at`, so the server's first packet's ack names it and the client can time it
    /// (TRAN-33, ruling C1). Its first flush already sends a keep-alive, which carries the ack.
    pub(crate) fn track_response(&mut self, at: NetInstant, seq: u64) {
        if response_ack_off() {
            return;
        }
        self.record_handshake(at, seq);
        self.ack_dirty = true;
    }

    /// Server: a repeated `ChallengeResponse` from this connection's client, already opened
    /// under its keys at its address (TRAN-33, ruling C2-C5). The sequence passes `screen`'s
    /// rule ([`Self::screen_seq`]) and is marked in the replay window, so a replayed copy
    /// changes nothing; while no data packet has been tracked it also enters the ack state.
    /// `ack_dirty` is left alone: the next packet carries the ack, and no datagram is added
    /// (C5). The caller answers with `Connected` whatever this does (C6).
    pub(crate) fn track_repeated_response(&mut self, at: NetInstant, seq_low: u32) {
        let rejected = self.stats.replays_rejected;
        let Some(seq) = self.screen_seq(seq_low) else {
            // Past the ahead bound `screen_seq` counts nothing (data's `screen` leaves that to
            // the AEAD); a refused response counts here, never in `malformed_packets` (C3).
            if self.stats.replays_rejected == rejected {
                self.stats.replays_rejected = self.stats.replays_rejected.saturating_add(1);
            }
            return;
        };
        self.replay.mark(seq);
        if !response_ack_off() {
            self.record_handshake(at, seq);
        }
    }

    /// A handshake packet `seq`, arrived at `at`, entered in the ack state as
    /// [`Self::track_received`] enters a packet, without a jitter sample (a handshake packet
    /// carries no send time), and only before any connection packet has been tracked
    /// (ruling C4).
    fn record_handshake(&mut self, at: NetInstant, seq: u64) {
        if self.data_tracked {
            return;
        }
        match self.recv_highest {
            Some(h) if seq <= h => {
                let back = h - seq;
                if (1..=32).contains(&back) {
                    self.recv_bits |= 1 << (back - 1);
                }
            }
            Some(h) => {
                let shift = seq - h;
                self.recv_bits = if shift > 32 {
                    0
                } else {
                    ((u64::from(self.recv_bits) << shift) | (1u64 << (shift - 1))) as u32
                };
                self.recv_highest = Some(seq);
                self.recv_highest_at = self.recv_highest_at.max(at);
            }
            None => {
                self.recv_highest = Some(seq);
                self.recv_bits = 0;
                self.recv_highest_at = self.recv_highest_at.max(at);
            }
        }
    }

    /// The round-trip sample of a packet sent at `sent` whose ack arrived at `at` after the
    /// peer held it `ack_delay_us` (already clamped): none if it arrived before it left or
    /// later than the connection's timeout (C3); else the interval less the delay, at least
    /// 50 µs. One rule for data acks and the named `Connected` (TRAN-31, R3).
    fn ack_sample(&self, at: NetInstant, sent: NetInstant, ack_delay_us: u64) -> Option<u64> {
        (at >= sent && at.since(sent) <= self.timeout_us)
            .then(|| at.since(sent).saturating_sub(ack_delay_us).max(50))
    }

    /// A claimed ack delay as samples and the resend timeout take it: at most
    /// [`MAX_ACK_DELAY_ALLOWANCE_US`] (TRAN-26, J4.1).
    fn clamp_ack_delay(claim_us: u64) -> u64 {
        if ack_delay_allowance_off() {
            claim_us
        } else {
            claim_us.min(MAX_ACK_DELAY_ALLOWANCE_US)
        }
    }

    /// Forgets every round-trip sample, then seeds from a handshake as [`Self::seed_rtt`]
    /// does: `srtt`, `rttvar` and the unit RTO after it.
    #[cfg(test)]
    pub(crate) fn test_seed_fresh(
        &mut self,
        sent: NetInstant,
        last: NetInstant,
        at: NetInstant,
        once: bool,
    ) -> (f64, f64, u64) {
        self.rtt = RttEstimator::default();
        self.seed_lower_us = None;
        self.data_sampled = false;
        self.seed_rtt(at, sent, last, at, once);
        (
            self.rtt.srtt_us(),
            self.rtt.rttvar_us(),
            self.unit_rto_us(at),
        )
    }

    /// Takes one data sample of `rtt_us`, as an ack would.
    #[cfg(test)]
    pub(crate) fn test_data_sample(&mut self, rtt_us: u64) {
        if self.seed_lower_us.take().is_some() {
            self.rtt = RttEstimator::default();
        }
        self.rtt.sample(rtt_us);
        self.data_sampled = true;
    }

    /// The stats as the next flush publishes them.
    #[cfg(test)]
    pub(crate) fn test_stats(&mut self, now: NetInstant) -> TransportStats {
        self.refresh_stats(now);
        self.stats.clone()
    }

    #[cfg(test)]
    pub(crate) fn test_min_rto_us(&self) -> u64 {
        u64::from(self.config.min_rto_ms) * 1000
    }

    #[cfg(test)]
    pub(crate) fn test_srtt_us(&self) -> f64 {
        self.rtt.srtt_us()
    }

    /// Packets declared lost and not taken back by a late ack (TRAN-25's veto).
    fn real_losses(&self) -> u64 {
        self.stats
            .packets_lost
            .saturating_sub(self.stats.spurious_losses)
    }

    /// A reliable unit's resend timeout: `srtt + 4 × rttvar` and the peer's largest recent ack
    /// delay (TRAN-26), under the estimator's 1 s cap. While the round trip is only a
    /// handshake seed in doubt, it is at most `max(3 L, 200 ms)`, the RTO before TRAN-24 at
    /// least, so a lost first message under loss is not held to the seed's (J10). The loss limit
    /// is built on it, so it stays at or above it (J4.2).
    fn unit_rto_us(&self, now: NetInstant) -> u64 {
        let min_rto = u64::from(self.config.min_rto_ms) * 1000;
        let rto = self.rtt.rto_us(min_rto);
        let rto = (rto + self.peer_ack_delay.max(now).unwrap_or(0)).min(rto.max(1_000_000));
        match self.seed_lower_us {
            Some(lower) if !seed_cap_off() => rto.min((3 * lower).max(200_000)),
            _ => rto,
        }
    }

    /// How old an unacked packet is before it is declared lost: the unit timeout and twice the
    /// floor, so a packet is never declared lost before its units are due to be resent
    /// (TRAN-26, J4.2).
    fn loss_limit_us(&self, now: NetInstant) -> u64 {
        let min_rto = u64::from(self.config.min_rto_ms) * 1000;
        self.unit_rto_us(now) + 2 * min_rto
    }

    #[cfg(test)]
    pub(crate) fn test_rto_us(&self) -> u64 {
        self.rtt.rto_us(u64::from(self.config.min_rto_ms) * 1000)
    }

    #[cfg(test)]
    pub(crate) fn test_unit_rto_us(&self, now: NetInstant) -> u64 {
        self.unit_rto_us(now)
    }

    #[cfg(test)]
    pub(crate) fn test_loss_limit_us(&self) -> u64 {
        self.loss_limit_us(self.last_recv)
    }

    #[cfg(test)]
    pub(crate) fn test_pending_reliable(&self) -> usize {
        self.pending_reliable
    }

    #[cfg(test)]
    pub(crate) fn test_loss(&self, now: NetInstant) -> (u64, u64) {
        self.loss.sum(now)
    }

    /// Path MTU discovery off for this connection: it stays at `net.mtu_floor` (a relayed
    /// browser's, KERN-45).
    pub(crate) fn hold_mtu_at_floor(&mut self) {
        self.pmtu = Pmtu::new(self.config.mtu, self.config.mtu);
    }

    /// Starts the path MTU search again, so the next flush may probe.
    #[cfg(test)]
    pub(crate) fn restart_pmtu(&mut self) {
        self.pmtu = Pmtu::new(self.config.mtu, self.config.mtu_max);
    }

    /// Queues a message. Reliable messages larger than one packet are fragmented, up to the
    /// channel's limit (at most 256 KB).
    pub fn send(&mut self, channel: ChannelId, msg: &[u8]) -> Result<MessageId, SendError> {
        self.enqueue(channel, msg, false).map(|(id, _)| id)
    }

    /// Queues `msg`, copied into recycled bodies (fragment by fragment if reliable). With
    /// `owned`, an unreliable or sequenced message is queued with an empty body for the caller to
    /// fill with the one it owns, and its channel is returned with the id.
    fn enqueue(
        &mut self,
        channel: ChannelId,
        msg: &[u8],
        owned: bool,
    ) -> Result<(MessageId, Option<usize>), SendError> {
        if self.state != ConnectionState::Connected {
            return Err(SendError::NotConnected);
        }
        let desc = self
            .layout
            .get(channel)
            .ok_or(SendError::UnknownChannel(channel))?;
        let ch = usize::from(channel.0);
        let msg_id = MessageId(self.next_msg);
        let mut placeholder = None;
        match desc.kind {
            Channel::Unreliable | Channel::Sequenced => {
                let limit = desc.max_message_bytes.min(self.max_unreliable_bytes());
                if msg.len() > limit {
                    return Err(SendError::TooLarge {
                        size: msg.len(),
                        limit,
                    });
                }
                let data = if owned {
                    placeholder = Some(ch);
                    Vec::new()
                } else {
                    let mut body = self.bodies.take();
                    body.extend_from_slice(msg);
                    body
                };
                let sc = &mut self.send[ch];
                let seq = sc.next_seq;
                sc.next_seq = sc.next_seq.wrapping_add(1);
                sc.messages.push_back(OutMsg {
                    msg: msg_id,
                    seq,
                    data,
                    flushes: 0,
                    queued_bytes: msg.len(),
                });
                self.push_msg_state(1, channel.0);
            }
            Channel::Reliable { .. } => {
                let frag = self.fragment_bytes();
                let limit = desc
                    .max_message_bytes
                    .min(frag * 256)
                    .min(MAX_MESSAGE_BYTES);
                if msg.len() > limit {
                    return Err(SendError::TooLarge {
                        size: msg.len(),
                        limit,
                    });
                }
                if self.pending_reliable >= self.config.unacked_cap()
                    || self.pending_reliable + msg.len() > self.config.reliable_arena
                {
                    return Err(SendError::WouldBlock);
                }
                let count = msg.len().div_ceil(frag).max(1);
                for (index, chunk) in msg
                    .chunks(frag.max(1))
                    .chain(
                        // An empty message is one empty unit.
                        std::iter::once(&[][..]).take(usize::from(msg.is_empty())),
                    )
                    .enumerate()
                {
                    let mut data = self.bodies.take();
                    data.extend_from_slice(chunk);
                    let sc = &mut self.send[ch];
                    let id = sc.next_unit;
                    sc.next_unit = sc.next_unit.wrapping_add(1);
                    sc.units.push_back(OutUnit {
                        id,
                        msg: msg_id,
                        frag: (count > 1).then_some((index as u8, count as u16)),
                        data,
                        last_sent: None,
                        acked: false,
                    });
                }
                self.pending_reliable += msg.len();
                self.push_msg_state(count as u32, channel.0);
            }
        }
        self.next_msg += 1;
        let cs = &mut self.stats.per_channel[ch];
        cs.messages_sent += 1;
        Ok((msg_id, placeholder))
    }

    /// Encodes a message with a [`BitWriter`] straight into the queue.
    pub fn send_with(
        &mut self,
        channel: ChannelId,
        max_bits: u32,
        f: impl FnOnce(&mut BitWriter<'_>) -> Result<(), BitError>,
    ) -> Result<MessageId, SendError> {
        // A recycled body, cleared, then zero-filled, so the last byte's spare bits are zero.
        let mut buf = self.bodies.take();
        buf.resize((max_bits as usize).div_ceil(8), 0);
        let mut w = BitWriter::new(&mut buf);
        if let Err(e) = f(&mut w) {
            self.bodies.give(buf);
            return Err(SendError::Encode(e));
        }
        let used = w.finish();
        buf.truncate(used);
        let result = self.enqueue(channel, &buf, true);
        match result {
            Ok((id, Some(ch))) => {
                if let Some(m) = self.send[ch].messages.back_mut() {
                    m.data = buf;
                }
                Ok(id)
            }
            other => {
                self.bodies.give(buf);
                other.map(|(id, _)| id)
            }
        }
    }

    /// The bytes per second the layers above want to send (replication sets it). Congestion
    /// control may hold the actual rate lower.
    pub fn set_send_budget(&mut self, bytes_per_sec: u32) {
        self.budget = bytes_per_sec.max(1024);
        self.cc.set_budget(self.budget);
    }

    /// Bytes per second the layers above should target: the budget clamped by congestion.
    pub fn available_bandwidth(&self) -> u32 {
        self.cc.available()
    }

    pub fn stats(&self) -> &TransportStats {
        &self.stats
    }

    /// Whether every packet carrying `id` was acked.
    pub fn is_acked(&self, id: MessageId) -> AckState {
        if id.0 < self.msg_base {
            return AckState::Unknown;
        }
        self.msg_states
            .get((id.0 - self.msg_base) as usize)
            .map_or(AckState::Unknown, |s| s.state)
    }

    /// Whether the peer has been given `id`, a message sent on `channel`. On a reliable ordered
    /// channel, `Acked` once it and every older message on the channel are acked, since the peer
    /// applies an ordered message only after every earlier one ([`Self::delivered_below`]);
    /// `Pending` before, including a message acked behind a missing older one. That answer reads
    /// the channel's queue, not the ring of message states, so it holds for any message ever sent
    /// on the channel. Elsewhere the same as [`Self::is_acked`]. `Unknown` for an id never sent,
    /// an id the ring says went on another channel, or an unordered message whose state left the
    /// ring: never take it as delivered.
    pub fn is_delivered(&self, channel: ChannelId, id: MessageId) -> AckState {
        if id.0 >= self.next_msg {
            return AckState::Unknown;
        }
        let in_ring =
            id.0.checked_sub(self.msg_base)
                .and_then(|i| self.msg_states.get(i as usize));
        if in_ring.is_some_and(|s| s.channel != channel.0) {
            return AckState::Unknown;
        }
        match self.delivered_below(channel) {
            Some(below) if id.0 < below.0 => AckState::Acked,
            Some(_) => AckState::Pending,
            None => self.is_acked(id),
        }
    }

    /// On a reliable ordered channel, the oldest message on it not yet delivered: every message
    /// sent on `channel` with a lower id is acked, and so is every older one on the channel. The
    /// next id to be sent when nothing on the channel is unacked. `None` for any other channel.
    /// Acked units leave the front of a channel's queue at once, so its front is the oldest
    /// unacked unit; reliable messages are split into units when queued.
    pub fn delivered_below(&self, channel: ChannelId) -> Option<MessageId> {
        let ordered = self
            .layout
            .get(channel)
            .is_some_and(|d| d.kind == Channel::Reliable { ordered: true });
        if !ordered {
            return None;
        }
        Some(
            self.send[usize::from(channel.0)]
                .units
                .front()
                .map_or(MessageId(self.next_msg), |u| u.msg),
        )
    }

    /// Whether the least round trip has stayed above [`MAX_SUPPORTED_RTT_US`] for longer than
    /// the connection's timeout at `now` (TRAN-21, C7).
    pub(crate) fn rtt_unsupported(&self, now: NetInstant) -> bool {
        self.rtt_over_since
            .is_some_and(|t| now.since(t) > self.timeout_us)
    }

    /// Smoothed RTT in microseconds (0 before the first sample).
    pub fn srtt_us(&self) -> u64 {
        self.rtt.srtt_us() as u64
    }

    fn push_msg_state(&mut self, units: u32, channel: u8) {
        // Make room first, so the ring never outgrows the capacity it was made with.
        while self.msg_states.len() >= MESSAGE_STATES {
            self.msg_states.pop_front();
            self.msg_base += 1;
        }
        self.msg_states.push_back(MsgState {
            units_left: units,
            state: AckState::Pending,
            channel,
        });
    }

    fn msg_state_mut(&mut self, id: MessageId) -> Option<&mut MsgState> {
        let index = id.0.checked_sub(self.msg_base)? as usize;
        self.msg_states.get_mut(index)
    }

    fn settle_unit(&mut self, id: MessageId) {
        let mut acked = false;
        if let Some(s) = self.msg_state_mut(id) {
            s.units_left = s.units_left.saturating_sub(1);
            if s.units_left == 0 && s.state == AckState::Pending {
                s.state = AckState::Acked;
                acked = true;
            }
        }
        if acked {
            self.acked_events.push(id);
        }
    }

    fn mark_lost(&mut self, id: MessageId) {
        let mut lost = false;
        if let Some(s) = self.msg_state_mut(id)
            && s.state == AckState::Pending
        {
            s.state = AckState::Lost;
            lost = true;
        }
        if lost {
            self.lost_events.push(id);
        }
    }

    pub(crate) fn aad(&self, header: &[u8]) -> [u8; HEADER_BYTES + wire::BINDING_BYTES] {
        let mut a = [0u8; HEADER_BYTES + wire::BINDING_BYTES];
        a[..HEADER_BYTES].copy_from_slice(&header[..HEADER_BYTES]);
        a[HEADER_BYTES..].copy_from_slice(&wire::binding(self.protocol_id, self.wire_revision));
        a
    }

    /// Seals `body` into a datagram of `kind` with this connection's next sequence.
    pub(crate) fn seal(
        &mut self,
        now: NetInstant,
        kind: PacketType,
        flags: u8,
        body: &[u8],
        out: &mut Vec<u8>,
    ) -> bool {
        let seq = self.next_seq;
        out.clear();
        out.resize(HEADER_BYTES, 0);
        let header = Header {
            kind,
            flags,
            connection: self.wire_id,
            seq_low: seq as u32,
        };
        if header.write(out).is_none() {
            return false;
        }
        let aad = self.aad(out);
        out.extend_from_slice(body);
        let Some(tag) = self.keys.send.seal(
            seq,
            kind as u8,
            self.keys.send_dir,
            &aad,
            &mut out[HEADER_BYTES..],
        ) else {
            return false;
        };
        out.extend_from_slice(&tag);
        self.log(now, PacketDir::Sent, kind, flags, seq, out.len(), body);
        self.next_seq += 1;
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn log(
        &mut self,
        now: NetInstant,
        dir: PacketDir,
        kind: PacketType,
        flags: u8,
        seq: u64,
        size: usize,
        body: &[u8],
    ) {
        if let Some(log) = self.log.as_mut() {
            log.push(PacketLogEntry::new(
                now,
                dir,
                kind,
                flags,
                seq,
                size,
                body,
                &self.layout,
            ));
        }
    }

    /// This connection's packet log, when `net.packet_log` keeps one for its endpoint.
    pub fn packet_log(&self) -> Option<&PacketLog> {
        self.log.as_ref()
    }

    /// The last `window_us` of the packet log as a dump.
    pub fn packet_log_dump(&self, window_us: u64) -> Option<PacketLogDump> {
        self.log
            .as_ref()
            .map(|log| log.dump(self.id, self.layout.layout_hash(), window_us))
    }

    /// Opens a datagram addressed to this connection in place; returns the full sequence and
    /// the plaintext body range.
    /// Spends one datagram of the receive budget (TRAN-17): `per_s` a second, up to `burst`
    /// held. False when it is spent: the caller drops the datagram before opening it and counts
    /// it in `rate_limited_drops`.
    ///
    /// It refills by `at`, the datagram's arrival stamp on the endpoint's monotonic clock,
    /// capped at the poll's `now` (a stamp from the future never moves the bucket past real
    /// time), and from the latest stamp seen (an earlier stamp refills nothing).
    pub(crate) fn spend_recv(
        &mut self,
        at: NetInstant,
        now: NetInstant,
        per_s: u32,
        burst: u32,
    ) -> bool {
        let burst = f64::from(burst.max(1));
        let at = at.min(now);
        let refill = match self.last_recv_tokens {
            Some(t) => at.since(t) as f64 * f64::from(per_s) / 1_000_000.0,
            None => burst,
        };
        self.last_recv_tokens = Some(self.last_recv_tokens.map_or(at, |t| t.max(at)));
        self.recv_tokens = (self.recv_tokens + refill).min(burst);
        if self.recv_tokens >= 1.0 {
            self.recv_tokens -= 1.0;
            true
        } else {
            self.stats.rate_limited_drops = self.stats.rate_limited_drops.saturating_add(1);
            false
        }
    }

    /// The cleartext checks a datagram passes before it may spend the receive budget or be
    /// opened (TRAN-17): its length, the replay window, and the ahead bound (at most
    /// [`MAX_SEQ_AHEAD`] past the newest opened). Returns its full sequence.
    pub(crate) fn screen(&mut self, header: &Header, data: &[u8]) -> Option<u64> {
        if data.len() < HEADER_BYTES + TAG_BYTES {
            return None;
        }
        self.screen_seq(header.seq_low)
    }

    /// `screen`'s sequence rule, the one both it and a repeated `ChallengeResponse` use
    /// (TRAN-33, ruling C3): `seq_low` rebuilt against the replay window's newest, refused if
    /// the window has seen it (counted in `replays_rejected`) or if it is more than
    /// [`MAX_SEQ_AHEAD`] past the newest. Changes no state but that count.
    fn screen_seq(&mut self, seq_low: u32) -> Option<u64> {
        let highest = self.replay.highest();
        let seq = wire::reconstruct_seq(seq_low, highest.unwrap_or(0));
        if !self.replay.check(seq) {
            self.stats.replays_rejected = self.stats.replays_rejected.saturating_add(1);
            return None;
        }
        if seq > highest.unwrap_or(0).saturating_add(MAX_SEQ_AHEAD) {
            return None;
        }
        Some(seq)
    }

    /// [`Self::screen`] then [`Self::open`], for a datagram no budget applies to (the
    /// client's `Connected`, tests).
    pub(crate) fn screen_open(
        &mut self,
        now: NetInstant,
        header: &Header,
        data: &mut [u8],
    ) -> Option<(u64, usize)> {
        let seq = self.screen(header, data)?;
        self.open(now, seq, header, data)
    }

    /// Opens a datagram [`Self::screen`] passed as `seq`: the AEAD, then the replay mark.
    pub(crate) fn open(
        &mut self,
        now: NetInstant,
        seq: u64,
        header: &Header,
        data: &mut [u8],
    ) -> Option<(u64, usize)> {
        let aad = self.aad(data);
        let tag_at = data.len() - TAG_BYTES;
        let mut tag = [0u8; TAG_BYTES];
        tag.copy_from_slice(&data[tag_at..]);
        if !self.keys.recv.open(
            seq,
            header.kind as u8,
            self.keys.recv_dir,
            &aad,
            &mut data[HEADER_BYTES..tag_at],
            &tag,
        ) {
            return None;
        }
        self.replay.mark(seq);
        let size = data.len();
        self.log(
            now,
            PacketDir::Received,
            header.kind,
            header.flags,
            seq,
            size,
            &data[HEADER_BYTES..tag_at],
        );
        Some((seq, tag_at))
    }

    /// Handles a decrypted payload or keep-alive body. `Err` means malformed. `now` is the poll's;
    /// `arrived` is the datagram's arrival (TRAN-15), which feeds exactly `last_recv` and
    /// `recv_highest_at` (each a running max), the jitter sample, the RTT sample's
    /// `since(sent_at)` and `Packet.received_at`. Everything else stays on `now`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_payload(
        &mut self,
        now: NetInstant,
        arrived: NetInstant,
        seq: u64,
        flags: u8,
        body: &[u8],
        size: usize,
        out: &mut Vec<ReceivedMessage>,
        payloads: &mut FreeList,
    ) -> Result<(), ()> {
        let ack_header = body.get(..ACK_HEADER_BYTES).ok_or(())?;
        let blocks = if flags & FLAG_PROBE != 0 {
            &[][..]
        } else {
            &body[ACK_HEADER_BYTES..]
        };
        // Check the blocks before acting on anything in the packet.
        let layout = Arc::clone(&self.layout);
        let has_id = |c: u8| {
            layout
                .get(ChannelId(c))
                .map(|d| d.kind != Channel::Unreliable)
        };
        let mut at = 0;
        while at < blocks.len() {
            let b = wire::get_block(blocks, &mut at, has_id).ok_or(())?;
            if b.fragment.is_some() && !self.recv[usize::from(b.channel)].kind.is_reliable() {
                return Err(());
            }
        }
        let ack16 = u16::from_le_bytes([ack_header[0], ack_header[1]]);
        let ack_bits =
            u32::from_le_bytes([ack_header[2], ack_header[3], ack_header[4], ack_header[5]]);
        let remote_send_time = u16::from_le_bytes([ack_header[6], ack_header[7]]);
        let ack_delay_claim_us =
            u64::from(u16::from_le_bytes([ack_header[8], ack_header[9]])) * 250;

        // TRAN-24, TRAN-31: the client's first well-formed packet closes `Connected`'s round
        // trip, exactly when its newest ack names a `Connected` copy, before its acks are
        // taken, so a data sample in the same packet follows J13.
        let named = self.named_handshake(flags, ack16);
        self.close_handshake(
            now,
            arrived,
            named.map(|sent| (sent, Self::clamp_ack_delay(ack_delay_claim_us))),
        );
        self.last_recv = self.last_recv.max(arrived);
        self.stats.packets_received += 1;
        self.stats.bytes_received += size as u64;
        self.recv_rate.add(now, size as u64, 0);
        self.track_received(arrived, seq, remote_send_time);
        if flags & FLAG_ACK_VALID != 0
            && self.next_seq > 0
            && let Some(acked) = wire::reconstruct_ack(ack16, self.next_seq - 1)
        {
            self.on_newest_ack(now, arrived, acked, ack_delay_claim_us);
            for i in 0..32u64 {
                if ack_bits & (1 << i) != 0
                    && let Some(s) = acked.checked_sub(i + 1)
                {
                    self.on_ack(now, arrived, s, false, 0);
                }
            }
        }
        let packet = Packet {
            sequence: seq,
            received_at: arrived,
            remote_send_time,
            size_bytes: size.min(usize::from(u16::MAX)) as u16,
        };
        let mut at = 0;
        while at < blocks.len() {
            let Some(b) = wire::get_block(blocks, &mut at, has_id) else {
                break;
            };
            let ch = usize::from(b.channel);
            self.stats.per_channel[ch].bytes_received += b.payload.len() as u64;
            match self.recv[ch].kind {
                Channel::Unreliable => {
                    let mut payload = payloads.take_for(b.payload.len());
                    payload.extend_from_slice(b.payload);
                    self.deliver(ch, packet, payload, out);
                }
                Channel::Sequenced => {
                    let id = b.id.unwrap_or(0);
                    let rc = &mut self.recv[ch];
                    if rc.newest.is_none_or(|n| wire::seq16_newer(id, n)) {
                        rc.newest = Some(id);
                        let mut payload = payloads.take_for(b.payload.len());
                        payload.extend_from_slice(b.payload);
                        self.deliver(ch, packet, payload, out);
                    } else {
                        self.stats.per_channel[ch].dropped += 1;
                    }
                }
                Channel::Reliable { ordered } => {
                    self.on_reliable(
                        ch,
                        ordered,
                        b.id.unwrap_or(0),
                        b.fragment,
                        b.payload,
                        packet,
                        out,
                        payloads,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn deliver(
        &mut self,
        ch: usize,
        packet: Packet,
        payload: Vec<u8>,
        out: &mut Vec<ReceivedMessage>,
    ) {
        self.stats.per_channel[ch].messages_received += 1;
        out.push(ReceivedMessage {
            connection: self.id,
            channel: ChannelId(ch as u8),
            packet,
            payload,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn on_reliable(
        &mut self,
        ch: usize,
        ordered: bool,
        id: u16,
        frag: Option<(u8, u16)>,
        payload: &[u8],
        packet: Packet,
        out: &mut Vec<ReceivedMessage>,
        payloads: &mut FreeList,
    ) -> Result<(), ()> {
        let max = self
            .layout
            .get(ChannelId(ch as u8))
            .map_or(0, |d| d.max_message_bytes);
        if let Some((_, count)) = frag
            && (usize::from(count) * self.fragment_bytes() < payload.len()
                || (usize::from(count) - 1) * self.fragment_bytes() > max)
        {
            return Err(());
        }
        let rc = &mut self.recv[ch];
        let off = id.wrapping_sub(rc.next);
        if off >= 0x8000 || off >= RECV_WINDOW {
            // Old (a duplicate) or beyond the window the sender keeps to.
            return Ok(());
        }
        let slot = usize::from(id % RECV_WINDOW);
        if rc.slots[slot].is_some() {
            return Ok(());
        }
        let mut data = payloads.take_for(payload.len());
        data.extend_from_slice(payload);
        rc.slots[slot] = Some(RecvUnit {
            frag,
            data,
            done: false,
        });
        let mut ready = std::mem::take(&mut self.ready);
        ready.clear();
        if ordered {
            loop {
                let next = rc.next;
                let s = usize::from(next % RECV_WINDOW);
                let Some(unit) = rc.slots[s].as_ref() else {
                    break;
                };
                match unit.frag {
                    None => {
                        if let Some(u) = rc.slots[s].take() {
                            ready.push(u.data);
                        }
                        rc.next = next.wrapping_add(1);
                    }
                    Some((0, count)) => {
                        if !complete(rc, next, count) {
                            break;
                        }
                        ready.push(take_message(rc, next, count, payloads));
                        rc.next = next.wrapping_add(count);
                    }
                    Some(_) => {
                        // A fragment that cannot start a message: skip it.
                        rc.slots[s] = None;
                        rc.next = next.wrapping_add(1);
                    }
                }
            }
        } else {
            match frag {
                None => {
                    if let Some(u) = rc.slots[slot].as_mut() {
                        u.done = true;
                        ready.push(std::mem::take(&mut u.data));
                    }
                }
                Some((index, count)) => {
                    let start = id.wrapping_sub(u16::from(index));
                    if start.wrapping_sub(rc.next) < RECV_WINDOW && complete(rc, start, count) {
                        // One allocation, sized up front: past `MAX_DATAGRAM`, it is not pooled.
                        let mut msg = Vec::with_capacity(units_len(rc, start, count));
                        for i in 0..count {
                            let s = usize::from(start.wrapping_add(i) % RECV_WINDOW);
                            if let Some(u) = rc.slots[s].as_mut() {
                                u.done = true;
                                let part = std::mem::take(&mut u.data);
                                msg.extend_from_slice(&part);
                                payloads.give(part);
                            }
                        }
                        ready.push(msg);
                    }
                }
            }
            loop {
                let s = usize::from(rc.next % RECV_WINDOW);
                match rc.slots[s].as_ref() {
                    Some(u) if u.done => {
                        rc.slots[s] = None;
                        rc.next = rc.next.wrapping_add(1);
                    }
                    _ => break,
                }
            }
        }
        for msg in ready.drain(..) {
            self.deliver(ch, packet, msg, out);
        }
        self.ready = ready;
        Ok(())
    }

    /// `at` is the packet's arrival.
    fn track_received(&mut self, at: NetInstant, seq: u64, remote_send_time: u16) {
        self.ack_dirty = true;
        self.data_tracked = true;
        match self.recv_highest {
            Some(h) if seq <= h => {
                let back = h - seq;
                if (1..=32).contains(&back) {
                    self.recv_bits |= 1 << (back - 1);
                }
            }
            Some(h) => {
                let shift = seq - h;
                self.recv_bits = if shift > 32 {
                    0
                } else {
                    ((u64::from(self.recv_bits) << shift) | (1u64 << (shift - 1))) as u32
                };
                self.recv_highest = Some(seq);
                self.recv_highest_at = self.recv_highest_at.max(at);
                self.update_jitter(at, remote_send_time);
            }
            None => {
                self.recv_highest = Some(seq);
                self.recv_highest_at = self.recv_highest_at.max(at);
                self.update_jitter(at, remote_send_time);
            }
        }
    }

    fn update_jitter(&mut self, now: NetInstant, remote: u16) {
        if let Some((prev_remote, prev_at)) = self.last_transit {
            let sent_delta = i64::from(remote.wrapping_sub(prev_remote) as i16) * 250;
            let recv_delta = now.as_micros() as i64 - prev_at.as_micros() as i64;
            let d = (recv_delta - sent_delta).unsigned_abs() as f64;
            self.jitter_us += (d - self.jitter_us) / 16.0;
        }
        self.last_transit = Some((remote, now));
    }

    /// `now` is the poll's; `at` is the acking packet's arrival, for the RTT sample only.
    /// The newest ack in a packet's ack header, with the delay the peer claims it held it
    /// for: clamped to [`MAX_ACK_DELAY_ALLOWANCE_US`], remembered for the resend timeout, and
    /// subtracted from the sample (TRAN-26).
    fn on_newest_ack(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        seq: u64,
        ack_delay_claim_us: u64,
    ) {
        let ack_delay_us = Self::clamp_ack_delay(ack_delay_claim_us);
        if !ack_delay_allowance_off() {
            self.peer_ack_delay.add(now, ack_delay_us);
        }
        self.on_ack(now, at, seq, true, ack_delay_us);
    }

    fn on_ack(
        &mut self,
        now: NetInstant,
        at: NetInstant,
        seq: u64,
        newest: bool,
        ack_delay_us: u64,
    ) {
        let slot = (seq % SENT_RING as u64) as usize;
        let rec = &mut self.sent[slot];
        if !rec.live || rec.seq != seq || rec.acked {
            return;
        }
        rec.acked = true;
        let sent_at = rec.sent_at;
        let (size, probe, late, bucket) = (rec.size, rec.probe, rec.lost, rec.lost_bucket);
        let pmtu_counted = rec.pmtu_counted.take();
        if probe {
            // A probe declared lost was ended then, so this is a live probe's ack (C2).
            self.pmtu.on_ack(now, seq, size);
            return;
        }
        if late {
            // Declared lost by its timeout, yet it arrived (TRAN-21): the verdict was spurious.
            // Its units settle and it gives a sample, so an estimate below the round trip grows
            // to it. The loss is taken back from the bucket that counted it, and from path MTU
            // discovery's black-hole count: the packet arrived at its size (TRAN-25).
            self.stats.spurious_losses += 1;
            self.loss.take_back(now, bucket, 1);
            if let Some(generation) = pmtu_counted
                && !crate::stats::route_rule_off()
            {
                self.pmtu.take_back(generation);
            }
        } else {
            self.pmtu.on_ack(now, seq, size);
        }
        let units = std::mem::take(&mut rec.units);
        let msgs = std::mem::take(&mut rec.msgs);
        self.stats.packets_acked += 1;
        // An arrival before the acked packet left cannot happen on one clock: no sample. Only
        // the newest ack in a packet gives one (Karn: a packet number is sent once), and none
        // older than the connection's timeout (C3).
        if newest && let Some(rtt) = self.ack_sample(at, sent_at, ack_delay_us) {
            // A seed in doubt is a bound, not a measurement: the first data sample replaces it,
            // as a first sample starts the estimator (J10). An exact seed is smoothed as usual.
            if self.seed_lower_us.take().is_some() && !seed_cap_off() {
                self.rtt = RttEstimator::default();
            }
            self.rtt.sample(rtt);
            self.data_sampled = true;
            let losses = self.real_losses();
            // J8, J11: a round trip apart, by `srtt` or the newest sample when a step has left
            // `srtt` behind, at most the supported round trip.
            self.cc.set_cut_spacing(
                (self.rtt.srtt_us() as u64)
                    .max(rtt)
                    .min(MAX_SUPPORTED_RTT_US),
            );
            self.cc.on_rtt(now, rtt, losses);
            // Judged on the path's least round trip over congestion control's window, not on
            // `srtt`: queuing, jitter and the peer's tick lift `srtt` a few milliseconds over
            // the path, so a link at the bound itself would read past it (TRAN-21, C7).
            if self
                .cc
                .least_rtt_us(now)
                .is_some_and(|m| m > MAX_SUPPORTED_RTT_US)
            {
                self.rtt_over_since.get_or_insert(now);
            } else {
                self.rtt_over_since = None;
            }
        }
        for &(ch, id) in &units {
            let sc = &mut self.send[usize::from(ch)];
            let Some(front) = sc.units.front() else {
                continue;
            };
            let index = usize::from(id.wrapping_sub(front.id));
            let mut settled = None;
            if let Some(u) = sc.units.get_mut(index)
                && u.id == id
                && !u.acked
            {
                u.acked = true;
                settled = Some((u.msg, u.data.len()));
            }
            while sc.units.front().is_some_and(|u| u.acked) {
                if let Some(u) = sc.units.pop_front() {
                    self.bodies.give(u.data);
                }
            }
            if let Some((msg, len)) = settled {
                self.pending_reliable = self.pending_reliable.saturating_sub(len);
                self.settle_unit(msg);
            }
        }
        for m in &msgs {
            self.settle_unit(*m);
        }
        // The lists go to the spares, for whichever packet is sent next.
        let (mut units, mut msgs) = (units, msgs);
        units.clear();
        msgs.clear();
        if self.spare_units.len() < SPARE_PACKET_LISTS {
            self.spare_units.push(units);
        }
        if self.spare_msgs.len() < SPARE_PACKET_LISTS {
            self.spare_msgs.push(msgs);
        }
    }

    /// Marks packets as lost once they are well past their retransmission timeout. Packets are
    /// sent in time order, so the scan stops at the first one still young enough.
    fn scan_losses(&mut self, now: NetInstant) {
        if self.handshake_open(now) {
            self.stats.handshake_loss_holds += 1;
            self.handshake_holding = true;
            return;
        }
        // The hold ended: on its cap if the round trip is still open (TRAN-32), once.
        if std::mem::take(&mut self.handshake_holding) && self.handshake_unclosed() {
            self.stats.handshake_holds_expired += 1;
        }
        // Client (TRAN-33, ruling D3): past the cap the round trip closes with the bound, so
        // a naming packet after it changes nothing.
        if self.is_client()
            && matches!(self.handshake_rtt, HandshakeRtt::Open { .. })
            && self
                .connected_at
                .is_some_and(|at| now.since(at) >= HANDSHAKE_HOLD_US)
        {
            self.close_handshake(now, now, None);
        }
        let limit = self.loss_limit_us(now);
        self.scan_from = self
            .scan_from
            .max(self.next_seq.saturating_sub(SENT_RING as u64));
        while self.scan_from < self.next_seq {
            let seq = self.scan_from;
            let i = (seq % SENT_RING as u64) as usize;
            let rec = &mut self.sent[i];
            if rec.seq != seq || !rec.live || rec.acked || rec.lost {
                self.scan_from += 1;
                continue;
            }
            if now.since(rec.sent_at) <= limit {
                break;
            }
            self.scan_from += 1;
            let (size, probe) = (rec.size, rec.probe);
            if probe {
                rec.live = false;
                self.pmtu.on_lost(seq, size, self.next_seq);
                continue;
            }
            // Lost by its timeout, but its ack may still come (TRAN-21): the record stays live
            // with its units, so a late ack gives a round-trip sample and settles them. Its
            // unreliable messages get their one verdict now.
            rec.pmtu_counted = self.pmtu.on_lost(seq, size, self.next_seq);
            if late_ack_off() {
                rec.live = false;
                rec.units.clear();
            } else {
                rec.lost = true;
                rec.lost_bucket = self.loss.bucket(now);
            }
            let msgs = std::mem::take(&mut rec.msgs);
            self.stats.packets_lost += 1;
            self.loss.add(now, 0, 1);
            for m in &msgs {
                self.mark_lost(*m);
            }
            self.sent[i].msgs = msgs;
            self.sent[i].msgs.clear();
        }
    }

    fn has_sendable(&self, now: NetInstant, rto: u64) -> bool {
        self.send.iter().any(|sc| {
            !sc.messages.is_empty()
                || sc
                    .units
                    .iter()
                    .take(usize::from(RECV_WINDOW))
                    .any(|u| !u.acked && u.last_sent.is_none_or(|t| now.since(t) >= rto))
        })
    }

    /// Builds and seals up to [`MAX_PACKETS_PER_FLUSH`] datagrams into `out`.
    pub(crate) fn flush(&mut self, now: NetInstant, out: &mut Vec<Vec<u8>>, spare: &mut FreeList) {
        self.scan_losses(now);
        self.cc.update(now);
        let rate = f64::from(self.cc.available());
        let dt = self.last_bucket.map_or(0.05, |t| now.since(t) as f64 / 1e6);
        self.last_bucket = Some(now);
        let cap = (rate * 0.1).max(f64::from(self.pmtu.current()) * MAX_PACKETS_PER_FLUSH as f64);
        self.bucket = (self.bucket + rate * dt).min(cap);
        // While the handshake's round trip is open nothing is resent: no ack can come first.
        let rto = if self.handshake_open(now) {
            self.timeout_us
        } else {
            self.unit_rto_us(now)
        };
        let keepalive = u64::from(self.config.keepalive_ms) * 1000;

        // Channel order: priority, highest first; equal priorities take turns.
        self.rotate = self.rotate.wrapping_add(1);
        let n = self.send.len();
        self.order.clear();
        self.order.extend(0..n);
        let rotate = self.rotate;
        let layout = Arc::clone(&self.layout);
        self.order.sort_by_key(|&i| {
            let p = layout.channels().get(i).map_or(0, |c| c.priority);
            (std::cmp::Reverse(p), (i + rotate) % n.max(1))
        });

        for p in 0..MAX_PACKETS_PER_FLUSH {
            let idle = self.last_send.is_none_or(|t| now.since(t) >= keepalive);
            let sendable = self.bucket > 0.0 && self.has_sendable(now, rto);
            if !sendable && !(p == 0 && (self.ack_dirty || idle)) {
                break;
            }
            let mut datagram = spare.take();
            if !self.build_packet(now, rto, sendable, &mut datagram) {
                spare.give(datagram);
                break;
            }
            self.bucket -= datagram.len() as f64;
            out.push(datagram);
        }
        self.send_probe(now, out, spare);
        // Unreliable and sequenced messages get one more flush, then are dropped.
        let mut expired = std::mem::take(&mut self.expired);
        expired.clear();
        let bodies = &mut self.bodies;
        for (ch, sc) in self.send.iter_mut().enumerate() {
            let before = expired.len();
            sc.messages.retain_mut(|m| {
                m.flushes += 1;
                if m.flushes > 1 {
                    expired.push(m.msg);
                    bodies.give(std::mem::take(&mut m.data));
                    false
                } else {
                    true
                }
            });
            self.stats.per_channel[ch].dropped += (expired.len() - before) as u64;
        }
        for &m in &expired {
            self.mark_lost(m);
        }
        self.expired = expired;
        let now_rates = self.send_rate.sum(now);
        let span = self.send_rate.span_secs();
        self.stats.send_bytes_per_sec = (now_rates.0 as f64 / span) as u32;
        self.stats.recv_bytes_per_sec = (self.recv_rate.sum(now).0 as f64 / span) as u32;
        self.refresh_stats(now);
    }

    /// Writes the encrypted ack header that starts every payload and keep-alive body.
    fn ack_header(&self, now: NetInstant, body: &mut Vec<u8>) {
        body.clear();
        let ack16 = self.recv_highest.unwrap_or(0) as u16;
        body.extend_from_slice(&ack16.to_le_bytes());
        body.extend_from_slice(&self.recv_bits.to_le_bytes());
        body.extend_from_slice(&now.quarter_ms_u16().to_le_bytes());
        let delay = (now.since(self.recv_highest_at) / 250).min(u64::from(u16::MAX)) as u16;
        body.extend_from_slice(&delay.to_le_bytes());
    }

    /// Sends a path MTU probe of `size` bytes if the search wants one and the whole probe fits
    /// in what the send budget has spare: a keep-alive padded to `size`, flagged so the receiver
    /// skips the padding. A saturated connection sends no probes; its search waits.
    ///
    /// No probe goes out until this end's first data sample, at most [`HANDSHAKE_HOLD_US`]
    /// after it became connected ([`Connection::probe_held`], TRAN-31's gate): a probe is acked
    /// without a sample, so one in an early flush can be the newest packet the peer's first ack
    /// names and starve the first sample.
    fn send_probe(&mut self, now: NetInstant, out: &mut Vec<Vec<u8>>, spare: &mut FreeList) {
        if self.state != ConnectionState::Connected || self.probe_held(now) {
            return;
        }
        let Some(size) = self.pmtu.next_probe(now) else {
            return;
        };
        if self.bucket < f64::from(size) {
            return;
        }
        let seq = self.next_seq;
        let slot = (seq % SENT_RING as u64) as usize;
        if self.sent[slot].live && !self.sent[slot].acked && !self.sent[slot].lost {
            // Leave the ring's oldest packet to its own ack or timeout. One already declared
            // lost has had its timeout: the probe takes its slot and it ends silently, as on a
            // wrap in `build_packet` (TRAN-21 review, F1).
            return;
        }
        let mut body = std::mem::take(&mut self.body);
        // `ack_header` clears the body first, so the padding is written as zeros, never left
        // from an earlier packet (TRAN-11 review, R6).
        self.ack_header(now, &mut body);
        body.resize(usize::from(size) - HEADER_BYTES - TAG_BYTES, 0);
        let flags = FLAG_PROBE
            | if self.recv_highest.is_some() {
                FLAG_ACK_VALID
            } else {
                0
            };
        let mut datagram = spare.take();
        let ok = self.seal(now, PacketType::KeepAlive, flags, &body, &mut datagram);
        self.body = body;
        if !ok {
            spare.give(datagram);
            return;
        }
        let rec = &mut self.sent[slot];
        rec.seq = seq;
        rec.live = true;
        rec.acked = false;
        rec.lost = false;
        rec.pmtu_counted = None;
        rec.sent_at = now;
        rec.size = datagram.len() as u16;
        rec.probe = true;
        rec.units.clear();
        rec.msgs.clear();
        self.pmtu.on_probe_sent(seq, size);
        // The probe carries acks, but it is not the keep-alive: the path may drop it.
        self.ack_dirty = false;
        self.bucket -= datagram.len() as f64;
        self.stats.bytes_sent += datagram.len() as u64;
        self.stats.wire_bytes_sent += datagram.len() as u64 + 28;
        self.send_rate.add(now, datagram.len() as u64, 0);
        out.push(datagram);
    }

    fn build_packet(&mut self, now: NetInstant, rto: u64, data: bool, out: &mut Vec<u8>) -> bool {
        let mut body = std::mem::take(&mut self.body);
        self.ack_header(now, &mut body);
        let max_body = usize::from(self.pmtu.current()) - HEADER_BYTES - TAG_BYTES;
        let seq = self.next_seq;
        let slot = (seq % SENT_RING as u64) as usize;
        if self.sent[slot].live && !self.sent[slot].acked && self.sent[slot].lost {
            // The ring wrapped before a late ack of a packet already declared lost came.
            self.sent[slot].live = false;
            self.sent[slot].units.clear();
        } else if self.sent[slot].live && !self.sent[slot].acked {
            // The ring wrapped before this packet was acked or timed out.
            self.sent[slot].live = false;
            let (old_seq, size) = (self.sent[slot].seq, self.sent[slot].size);
            self.pmtu.on_lost(old_seq, size, seq);
            if !self.sent[slot].probe {
                self.stats.packets_lost += 1;
                self.loss.add(now, 0, 1);
            }
            let msgs = std::mem::take(&mut self.sent[slot].msgs);
            for m in &msgs {
                self.mark_lost(*m);
            }
            // Back into the ring, so the slot keeps its capacity.
            self.sent[slot].msgs = msgs;
        }
        let mut units = std::mem::take(&mut self.sent[slot].units);
        let mut msgs = std::mem::take(&mut self.sent[slot].msgs);
        if units.capacity() == 0
            && let Some(spare) = self.spare_units.pop()
        {
            units = spare;
        }
        if msgs.capacity() == 0
            && let Some(spare) = self.spare_msgs.pop()
        {
            msgs = spare;
        }
        units.clear();
        msgs.clear();
        let mut payload_bytes = 0usize;
        if data {
            let budget = self.bucket.max(0.0) as usize;
            let order = std::mem::take(&mut self.order);
            // Pass 0: reliable resends; pass 1: new reliable; pass 2: sequenced and unreliable.
            for pass in 0..3 {
                for &ch in &order {
                    let sc = &mut self.send[ch];
                    match (pass, sc.kind) {
                        (0 | 1, Channel::Reliable { .. }) => {
                            for u in sc.units.iter_mut().take(usize::from(RECV_WINDOW)) {
                                if u.acked {
                                    continue;
                                }
                                let due = match (pass, u.last_sent) {
                                    (0, Some(t)) => now.since(t) >= rto,
                                    (1, None) => true,
                                    _ => false,
                                };
                                if !due {
                                    continue;
                                }
                                let len = block_len(true, u.frag.is_some(), u.data.len());
                                if body.len() + len > max_body {
                                    continue;
                                }
                                if payload_bytes > 0 && payload_bytes + len > budget {
                                    break;
                                }
                                put_block(&mut body, ch as u8, Some(u.id), u.frag, &u.data);
                                payload_bytes += len;
                                if u.last_sent.is_some() {
                                    self.stats.per_channel[ch].resends += 1;
                                }
                                u.last_sent = Some(now);
                                units.push((ch as u8, u.id));
                                self.stats.per_channel[ch].bytes_sent += u.data.len() as u64;
                            }
                        }
                        (2, Channel::Unreliable | Channel::Sequenced) => {
                            let has_id = sc.kind == Channel::Sequenced;
                            let mut i = 0;
                            while i < sc.messages.len() {
                                let m = &sc.messages[i];
                                let len = block_len(has_id, false, m.data.len());
                                if body.len() + len > max_body
                                    || (payload_bytes > 0 && payload_bytes + len > budget)
                                {
                                    i += 1;
                                    continue;
                                }
                                let Some(m) = sc.messages.remove(i) else {
                                    break;
                                };
                                put_block(
                                    &mut body,
                                    ch as u8,
                                    has_id.then_some(m.seq),
                                    None,
                                    &m.data,
                                );
                                payload_bytes += len;
                                msgs.push(m.msg);
                                self.stats.per_channel[ch].bytes_sent += m.queued_bytes as u64;
                                self.bodies.give(m.data);
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.order = order;
        }
        let kind = if payload_bytes > 0 {
            PacketType::Payload
        } else {
            PacketType::KeepAlive
        };
        let flags = if self.recv_highest.is_some() {
            FLAG_ACK_VALID
        } else {
            0
        };
        let ok = self.seal(now, kind, flags, &body, out);
        self.body = body;
        if !ok {
            return false;
        }
        let rec = &mut self.sent[slot];
        rec.seq = seq;
        rec.live = true;
        rec.acked = false;
        rec.lost = false;
        rec.pmtu_counted = None;
        rec.sent_at = now;
        rec.size = out.len() as u16;
        rec.probe = false;
        rec.units = units;
        rec.msgs = msgs;
        self.ack_dirty = false;
        self.last_send = Some(now);
        self.stats.packets_sent += 1;
        self.stats.bytes_sent += out.len() as u64;
        self.stats.wire_bytes_sent += out.len() as u64 + 28;
        self.send_rate.add(now, out.len() as u64, 0);
        self.loss.add(now, 1, 0);
        true
    }

    fn refresh_stats(&mut self, now: NetInstant) {
        self.stats.mtu = self.pmtu.current();
        self.stats.pmtu_probes_sent = self.pmtu.probes_sent;
        self.stats.pmtu_probes_lost = self.pmtu.probes_lost;
        self.stats.pmtu_fallbacks = self.pmtu.fallbacks;
        self.stats.srtt_ms = (self.rtt.srtt_us() / 1000.0) as f32;
        self.stats.rttvar_ms = (self.rtt.rttvar_us() / 1000.0) as f32;
        self.stats.rto_ms = if self.rtt.has_sample() {
            self.unit_rto_us(now) as f32 / 1000.0
        } else {
            0.0
        };
        self.stats.rtt_handshake_only = self.rtt.has_sample() && !self.data_sampled;
        self.stats.min_rtt_ms = self.cc.min_rtt_us(now).map_or(0.0, |v| v as f32 / 1000.0);
        self.stats.jitter_ms = (self.jitter_us / 1000.0) as f32;
        let (sent, lost) = self.loss.sum(now);
        self.stats.loss_ratio = if sent > 0 {
            (lost as f64 / sent as f64).min(1.0) as f32
        } else {
            0.0
        };
        self.stats.available_bandwidth_bytes_per_sec = self.cc.available();
        self.stats.congestion_cuts = self.cc.cuts();
        self.stats.route_changes = self.cc.route_changes();
        self.stats.congestion_cuts_held = self.cc.cuts_held();
        self.stats.unacked_reliable_bytes = self.pending_reliable.min(u32::MAX as usize) as u32;
    }

    /// The disconnect packet body.
    pub(crate) fn disconnect_datagram(
        &mut self,
        now: NetInstant,
        reason: DisconnectReason,
        out: &mut Vec<u8>,
    ) -> bool {
        self.seal(now, PacketType::Disconnect, 0, &[reason.code()], out)
    }
}

fn complete(rc: &RecvChannel, start: u16, count: u16) -> bool {
    (0..count).all(|i| {
        let s = usize::from(start.wrapping_add(i) % RECV_WINDOW);
        rc.slots[s].as_ref().is_some_and(|u| {
            !u.done && u.frag.map(|(idx, c)| (u16::from(idx), c)) == Some((i, count))
        })
    })
}

/// The bytes held by the `count` units from `start`.
fn units_len(rc: &RecvChannel, start: u16, count: u16) -> usize {
    (0..count)
        .filter_map(|i| rc.slots[usize::from(start.wrapping_add(i) % RECV_WINDOW)].as_ref())
        .map(|u| u.data.len())
        .sum()
}

fn take_message(rc: &mut RecvChannel, start: u16, count: u16, payloads: &mut FreeList) -> Vec<u8> {
    // One allocation, sized up front: past `MAX_DATAGRAM`, it is not pooled.
    let mut msg = Vec::with_capacity(units_len(rc, start, count));
    for i in 0..count {
        let s = usize::from(start.wrapping_add(i) % RECV_WINDOW);
        if let Some(u) = rc.slots[s].take() {
            msg.extend_from_slice(&u.data);
            payloads.give(u.data);
        }
    }
    msg
}

#[cfg(test)]
mod reason_tests {
    use super::DisconnectReason::{self, *};

    #[test]
    fn disconnect_reason_codes_are_pinned() {
        // The wire table (transport spec, "Disconnect reasons"): append-only, never reused.
        let table: [(DisconnectReason, u8); 8] = [
            (Timeout, 0),
            (Closed, 1),
            (Kicked, 2),
            (TokenExpired, 3),
            (ProtocolError, 4),
            (ServerFull, 5),
            (Banned, 6),
            (LayoutMismatch, 7),
        ];
        for (reason, code) in table {
            assert_eq!(reason.code(), code, "{reason:?}");
            assert_eq!(DisconnectReason::from_code(code), Some(reason));
        }
        for code in 8..=255u8 {
            assert_eq!(DisconnectReason::from_code(code), None, "{code}");
        }
    }
}
