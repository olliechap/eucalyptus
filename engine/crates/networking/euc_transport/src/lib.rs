//! `euc_transport`: the Eucalyptus Net Protocol (MNP) over UDP.
//!
//! Transport turns datagrams into authenticated, encrypted connections that multiplex up to 16
//! channels with different delivery guarantees. It knows nothing about entities or ticks:
//! replication and netcode decide what to send and when, transport decides how.
//!
//! - **Sans-IO core.** [`Connection`] and the handshake in [`Endpoint`] are state machines that
//!   take `(now, bytes)` and produce bytes; time always comes in as [`NetInstant`]. IO sits
//!   behind [`DatagramIo`]: [`UdpIo`] (portable non-blocking sockets from `euc_platform`),
//!   [`ServerUdpIo`] (a server's batched sockets on network IO threads), [`LoopbackNet`] (in
//!   memory), and [`ConditionedIo`] around any of them.
//! - **Handshake.** netcode.io-style [`ConnectToken`]s minted by online services
//!   ([`TokenMinter`]), a stateless challenge cookie, single-use tokens, keep-alives, timeouts
//!   and disconnects with a [`DisconnectReason`].
//! - **Channels.** [`Channel::Unreliable`], [`Channel::Sequenced`] and
//!   [`Channel::Reliable`] (ordered or not) declared in a [`ChannelLayout`] whose hash both ends
//!   compare. Reliable messages up to 256 KB are fragmented and reassembled.
//! - **Reliability.** Packet sequence numbers with a 32-bit ack field, per-message resends on
//!   an RFC 6298 timeout, duplicate suppression, ack notifications per [`MessageId`] (for
//!   replication's baselines) and a 1,024-entry replay window.
//! - **Link statistics and pacing.** RTT, jitter, loss, byte rates per connection and channel
//!   ([`TransportStats`]), a token-bucket send budget and delay-based congestion control.
//! - **Encryption.** ChaCha20-Poly1305 per packet (RustCrypto), nonce = sequence, type and
//!   direction; XChaCha20-Poly1305 for tokens and cookies.
//! - **Conditioner.** [`NetConditioner`] with latency, jitter, loss (random or burst),
//!   duplication, reordering, bandwidth caps and outages on a seeded stream, and named profiles.
//! - **Bit packing.** [`BitWriter`] and [`BitReader`] (from `euc_math`) and the [`NetCodec`]
//!   trait.
//!
//! A server and client over loopback:
//!
//! ```
//! use euc_transport::*;
//!
//! let layout = ChannelLayout::builder()
//!     .channel("input", Channel::Unreliable, 10)
//!     .channel("events", Channel::Reliable { ordered: true }, 5)
//!     .build()?;
//! let key = Key::derive("example", b"server key");
//! let (mut client, mut server) = loopback_pair(
//!     EndpointDesc::client(7, layout.clone()),
//!     EndpointDesc::server(7, layout, key),
//! )?;
//! let token = TokenMinter::new(7, key).mint_random(
//!     ClientId(1), &[server.local_addr()], 0, 30, 10, [0; 256])?;
//! let id = client.connect(NetInstant::ZERO, token)?;
//! let mut events = TransportEvents::default();
//! for ms in 0..200 {
//!     let now = NetInstant::from_millis(ms);
//!     client.flush(now)?;
//!     server.poll(now, &mut events)?;
//!     server.flush(now)?;
//!     client.poll(now, &mut events)?;
//! }
//! assert!(client.connection(id).is_some_and(|c| c.is_connected()));
//! # Ok::<(), TransportError>(())
//! ```
//!
//! Not built yet: batched server IO and IO threads, path MTU discovery, the QUIC control plane,
//! Noise IK for listen servers, NAT traversal and relays, header obfuscation, the packet log,
//! zero allocation on the hot path, the `NetCodec` derive, and the agent surface.

#![forbid(unsafe_code)]

mod admission;
#[cfg(feature = "tools")]
mod agent_surface;
mod channel;
mod codec_plan;
mod config;
mod connection;
mod crypto;
mod endpoint;
#[cfg(feature = "test-faults")]
#[doc(hidden)]
pub mod faults;
mod io;
mod limiter;
pub mod metrics;
mod packet_log;
mod plugin;
mod pmtu;
mod pool;
pub mod relay;
#[cfg(not(target_arch = "wasm32"))]
mod server_io;
mod sim;
mod stats;
mod time;
mod token;
mod used_tokens;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(all(test, target_arch = "wasm32"))]
mod web_tests;
pub mod wire;

pub use admission::{Admission, Admitted, BadPlayerIdentity, PlayerIdentity};
#[cfg(feature = "tools")]
pub use agent_surface::NetSurface;
pub use channel::{
    Channel, ChannelDesc, ChannelId, ChannelLayout, ChannelLayoutBuilder, MAX_CHANNELS,
    MAX_MESSAGE_BYTES, MAX_SCHEMAS, MAX_SCHEMA_NAME_BYTES,
};
pub use codec_plan::{
    check_net_plan, net_field_codec, net_plan, CodecError, FieldCodec, KeyError, NetPlan,
    OwnedNetPlan, ScalarKind,
};
#[cfg(feature = "tools")]
pub use config::ALLOW_INSECURE_KEY;
pub use config::{
    resolve_io_threads, web_transport_config, IoBackend, TransportConfig, DSCP_EF, MAX_IO_THREADS,
    MIN_WEB_DATAGRAM, TRANSPORT_SETTINGS,
};
pub use connection::{
    AckState, Connection, ConnectionId, ConnectionState, DisconnectReason, MessageId, Packet,
    ReceivedMessage, MAX_ACK_DELAY_ALLOWANCE_US, MAX_PACKETS_PER_FLUSH, RECV_WINDOW,
};
pub use crypto::{Direction, Key, PacketKey, ReplayWindow, REPLAY_WINDOW};
pub use endpoint::{
    loopback_pair, CryptoConfig, Endpoint, EndpointCounters, EndpointDesc, EndpointRole,
    TransportEvents,
};
pub use euc_math::bits::{bits_for, unzigzag, zigzag};
pub use euc_math::{BitError, BitReader, BitWriter, QuantizedQuat, QuatBits};
/// `#[derive(NetCodec)]`: a bit-packed codec for a struct or enum, with field quantisation from
/// `#[net(..)]` keys. See [`NetCodec`] and `euc_transport_macros`.
///
/// ```
/// use euc_transport::NetCodec;
///
/// #[derive(Clone, PartialEq, NetCodec)]
/// struct Pawn {
///     #[net(range = 0..=150)]
///     health: u8,
///     #[net(range = -512.0..=512.0, precision = 0.01)]
///     x: f32,
///     #[net(bits = 17)]
///     score: u32,
///     alive: bool,
/// }
/// ```
///
/// Each of these is rejected, with one thing wrong (the comment names the error):
///
/// ```compile_fail
/// // `bits` takes a whole number, not a string: one spelling per codec
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = "10")]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // an unknown key
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(anything = 1)]
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // `delta`, reserved for replication
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(delta)]
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // `bits` takes a whole number
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 10.0)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // an open range
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0..)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // a half-open range (write `0..=199`)
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0..200)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // a range that starts above its end
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 5..=1)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // a range that holds one value
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 3..=3)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // a range outside `u8`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0..=300)]
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // a negative range on `u32`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = -1..=5)]
///     a: u32,
/// }
/// ```
///
/// ```compile_fail
/// // float range ends on an integer
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=1.0)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // `bits = 0`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 0)]
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // `bits` wider than `u8`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 9)]
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // `bits` on a signed integer
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 8)]
///     a: i32,
/// }
/// ```
///
/// ```compile_fail
/// // `range` with `bits` on an integer
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0..=10, bits = 4)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // `precision` on an integer
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0..=10, precision = 0.1)]
///     a: u16,
/// }
/// ```
///
/// ```compile_fail
/// // `precision` without `range`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(precision = 0.1)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // `precision` with `bits`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=1.0, precision = 0.1, bits = 8)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // an `f32` with `range` alone
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=1.0)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // an `f32` with `bits` alone
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 8)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // `precision = 0.0`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=1.0, precision = 0.0)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // a negative `precision`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=1.0, precision = -0.1)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // an `f32` needing more than 32 bits
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=100000.0, precision = 0.00000001)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // `bits = 33` on an `f32`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(range = 0.0..=1.0, bits = 33)]
///     a: f32,
/// }
/// ```
///
/// ```compile_fail
/// // keys on an alias
/// type Hp = u16;
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 8)]
///     a: Hp,
/// }
/// ```
///
/// ```compile_fail
/// // keys on `bool`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 1)]
///     a: bool,
/// }
/// ```
///
/// ```compile_fail
/// // keys on a nested derived type
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 8)]
///     a: Inner,
/// }
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct Inner(u8);
/// ```
///
/// ```compile_fail
/// // keys on a generic `T`
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S<T> {
///     #[net(bits = 8)]
///     a: T,
/// }
/// ```
///
/// ```compile_fail
/// // `#[net]` on the type
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// #[net(bits = 8)]
/// struct S {
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // `#[net]` on a variant
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// enum S {
///     #[net(bits = 8)]
///     A(u8),
/// }
/// ```
///
/// ```compile_fail
/// // a key given twice
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     #[net(bits = 8, bits = 8)]
///     a: u8,
/// }
/// ```
///
/// ```compile_fail
/// // a `Vec<u8>` field (`max_len` is not supported yet)
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// struct S {
///     a: Vec<u8>,
/// }
/// ```
///
/// ```compile_fail
/// // an enum with no variants
/// #[derive(Clone, PartialEq, euc_transport::NetCodec)]
/// enum S {}
/// ```
pub use euc_transport_macros::NetCodec;

// The derive names `::euc_transport`, which this lets this crate's own types use too.
extern crate self as euc_transport;

/// What `#[derive(NetCodec)]`'s generated code calls. Not part of the API.
#[doc(hidden)]
pub mod __derive {
    pub use euc_math::quant::quantize_f32;

    /// The larger of two bit counts, in a const context.
    pub const fn max(a: u32, b: u32) -> u32 {
        if a > b {
            a
        } else {
            b
        }
    }

    use crate::{BitError, BitReader, BitWriter, NetCodec, NetWord};

    /// Whether `T` is one fixed-width word (TRAN-22).
    pub const fn is_word<T: NetCodec>() -> bool {
        T::WORD.is_some()
    }

    /// Reads `T`'s encoding as its word, with the check `T::decode` makes. A type that is not
    /// one word is refused.
    #[inline]
    pub fn read_word<T: NetCodec>(r: &mut BitReader<'_>) -> Result<u64, BitError> {
        match T::WORD {
            Some(NetWord { bits, limit }) => {
                let v = r.read_bits(bits)?;
                if v > limit {
                    return Err(BitError::OutOfRange);
                }
                Ok(v)
            }
            None => Err(BitError::OutOfRange),
        }
    }

    /// Writes a word [`read_word`] read.
    #[inline]
    pub fn write_word<T: NetCodec>(w: &mut BitWriter<'_>, v: u64) -> Result<(), BitError> {
        match T::WORD {
            Some(NetWord { bits, .. }) => w.write_bits(v, bits),
            None => Err(BitError::OutOfRange),
        }
    }

    /// The default `encode_delta` of a one-word type, from two encodings: a changed bit, then
    /// the target's word.
    #[inline]
    pub fn word_delta<T: NetCodec>(
        base: &mut BitReader<'_>,
        target: &mut BitReader<'_>,
        w: &mut BitWriter<'_>,
    ) -> Result<(), BitError> {
        let b = read_word::<T>(base)?;
        let t = read_word::<T>(target)?;
        if b == t {
            w.write_bool(false)
        } else {
            w.write_bool(true)?;
            write_word::<T>(w, t)
        }
    }

    /// A derived fieldless enum's `encode_delta`, from two encodings: `true` for the same
    /// variant, else `false` and the target's index.
    #[inline]
    pub fn unit_enum_delta<T: NetCodec>(
        base: &mut BitReader<'_>,
        target: &mut BitReader<'_>,
        w: &mut BitWriter<'_>,
    ) -> Result<(), BitError> {
        let b = read_word::<T>(base)?;
        let t = read_word::<T>(target)?;
        if b == t {
            w.write_bool(true)
        } else {
            w.write_bool(false)?;
            write_word::<T>(w, t)
        }
    }
}

/// A type whose encoding is one word of exactly `bits` bits (at most 64), where a word decodes
/// exactly when it is at most `limit`, and two decoded values are equal exactly when their
/// words are (TRAN-22). Set by the primitive impls and the derive only: `f32` (`-0.0 == 0.0`,
/// `NaN != NaN`), the varint integers and hand-written impls never have one.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetWord {
    pub bits: u32,
    pub limit: u64,
}

/// Fails to compile unless every listed type's derived `NetCodec` writes its deltas from two
/// encodings without decoding them (TRAN-22), naming the first field that prevents it. For
/// components the send path's cost depends on; a type without this falls back silently to
/// decoding both values, which is always correct. Changes nothing on the wire or in the plan.
#[macro_export]
macro_rules! assert_delta_bits {
    ($($t:ty),+ $(,)?) => {$(
        const _: () = {
            if !<$t as $crate::NetCodec>::DELTA_BITS {
                ::core::panic!("{}", <$t as $crate::NetCodec>::DELTA_BITS_WHY);
            }
        };
    )+};
}
#[cfg(not(target_arch = "wasm32"))]
pub use io::UdpIo;
pub use io::{ConditionedIo, DatagramIo, LoopbackIo, LoopbackNet, SocketInfo};
pub use limiter::SourceLimiter;
pub use packet_log::{
    dissect, logged_messages, LoggedMessage, PacketDir, PacketLog, PacketLogDump, PacketLogEntry,
    PacketLogError, PacketLogMode, CLOSED_LOGS_KEPT, PACKET_LOG_BYTES, PACKET_LOG_MAGIC,
    PACKET_LOG_MAX_ENTRIES, PACKET_LOG_VERSION, PACKET_LOG_WINDOW_US,
};
pub use plugin::{NetClock, TransportPlugin, TRANSPORT_PLUGIN};
#[cfg(not(target_arch = "wasm32"))]
pub use server_io::{io_slots, ServerUdpIo, IO_SLOTS, MAX_IO_SLOTS};
pub use sim::{
    JitterModel, LinkModel, LinkSim, LinkStats, LossModel, NetConditioner, Outage, PROFILES,
};
pub use stats::{ChannelStats, TransportStats};
pub use time::NetInstant;
pub use token::{
    ClientId, ConnectToken, ConnectTokenPublic, PrivateToken, TokenMinter, TokenParams,
    MAX_SERVER_ADDRS, PRIVATE_TOKEN_BYTES, USER_DATA_BYTES,
};
#[cfg(target_arch = "wasm32")]
pub use web::{
    web_transport_available, WebInboxDrops, WebSessionState, WebTransportIo, WEB_INBOX_DATAGRAMS,
    WEB_OPENING_DATAGRAMS,
};

/// Endpoint and IO errors.
#[derive(thiserror::Error, Debug)]
pub enum TransportError {
    #[error("socket error: {0}")]
    Io(#[from] std::io::Error),
    #[error("connect token invalid or expired")]
    InvalidToken,
    #[error("channel layout mismatch (local {local:#x}, remote {remote:#x})")]
    LayoutMismatch { local: u64, remote: u64 },
    #[error("server full")]
    ServerFull,
    #[error("io backend {0:?} unavailable on this platform")]
    BackendUnavailable(IoBackend),
    #[error("transport configuration: {0}")]
    Config(String),
}

/// Why a message was not queued.
#[derive(thiserror::Error, Debug, PartialEq, Eq)]
pub enum SendError {
    #[error("message of {size} bytes exceeds channel limit {limit}")]
    TooLarge { size: usize, limit: usize },
    #[error("unacked reliable bytes over cap; back off")]
    WouldBlock,
    #[error("connection not connected")]
    NotConnected,
    #[error("no channel {0:?} in the layout")]
    UnknownChannel(ChannelId),
    #[error("encoding failed: {0}")]
    Encode(BitError),
}

/// A type with a bit-exact wire encoding. Replication and netcode implement it for their
/// messages; `decode(encode(x))` must equal `x` after the type's own quantisation.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no `NetCodec`",
    note = "collections need `max_len`, which is not supported yet; give the field a fixed-size type"
)]
pub trait NetCodec: Sized + PartialEq + Clone {
    /// The most bits [`NetCodec::encode`] writes, for sizing buffers.
    const MAX_BITS: u32;
    /// The most bits [`NetCodec::encode_delta`] writes. The default covers the default delta's
    /// changed bit; `#[derive(NetCodec)]` computes its own.
    const MAX_DELTA_BITS: u32 = Self::MAX_BITS + 1;
    /// The derived codec plan, for [`check_net_plan`]; `None` for hand-written impls.
    #[doc(hidden)]
    const NET_PLAN: Option<&'static NetPlan> = None;
    /// Set when the type is one fixed-width word. Primitive impls and the derive only.
    #[doc(hidden)]
    const WORD: Option<NetWord> = None;
    /// Whether [`NetCodec::encode_delta_bits`] is implemented (TRAN-22). Primitive impls and
    /// the derive only.
    #[doc(hidden)]
    const DELTA_BITS: bool = false;
    /// Why `DELTA_BITS` is false, for [`assert_delta_bits`].
    #[doc(hidden)]
    const DELTA_BITS_WHY: &'static str =
        "this type's `NetCodec` is not derived, so it has no bitwise delta";
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError>;
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError>;
    /// Delta against a baseline. The default writes one "changed" bit, then the full value.
    fn encode_delta(&self, base: &Self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        if self == base {
            w.write_bool(false)
        } else {
            w.write_bool(true)?;
            self.encode(w)
        }
    }
    fn decode_delta(base: &Self, r: &mut BitReader<'_>) -> Result<Self, BitError> {
        if r.read_bool()? {
            Self::decode(r)
        } else {
            Ok(base.clone())
        }
    }
    /// [`NetCodec::encode_delta`] computed from two encodings of `Self` without decoding them:
    /// for every pair of bit strings it writes the bits `decode`, `decode`, `encode_delta`
    /// would, or fails where they would. It reads all of `base`, then all of `target`, with
    /// `decode`'s checks, and writes nothing before both pass. Only when
    /// [`NetCodec::DELTA_BITS`]; otherwise it is refused.
    #[doc(hidden)]
    fn encode_delta_bits(
        base: &mut BitReader<'_>,
        target: &mut BitReader<'_>,
        w: &mut BitWriter<'_>,
    ) -> Result<(), BitError> {
        let _ = (base, target, w);
        Err(BitError::OutOfRange)
    }

    /// Whether [`NetCodec::encode_exact`] writes other bits than [`NetCodec::encode`]: set by
    /// the derive when a sent field is a ranged `f32`, or a type whose own codec has an exact
    /// form (REPL-25). Hand-written impls keep one encoding.
    const EXACT: bool = false;
    /// The most bits [`NetCodec::encode_exact`] writes.
    const MAX_EXACT_BITS: u32 = Self::MAX_BITS;
    /// The most bits [`NetCodec::encode_delta_exact`] writes.
    const MAX_EXACT_DELTA_BITS: u32 = Self::MAX_DELTA_BITS;
    /// The exact codec (REPL-25), which replication sends an entity's owner: the derive writes a
    /// ranged `f32` as its 32 raw bits and every other field as `encode` does, so the value
    /// arrives bit for bit. The default is [`NetCodec::encode`].
    fn encode_exact(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        self.encode(w)
    }
    /// Reads what [`NetCodec::encode_exact`] writes.
    fn decode_exact(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Self::decode(r)
    }
    /// [`NetCodec::encode_delta`] in the exact codec; a ranged `f32` changes when its bits do.
    fn encode_delta_exact(&self, base: &Self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        self.encode_delta(base, w)
    }
    /// Reads what [`NetCodec::encode_delta_exact`] writes.
    fn decode_delta_exact(base: &Self, r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Self::decode_delta(base, r)
    }
}

/// The word constants and bitwise delta of a full-width primitive.
macro_rules! word_items {
    ($bits:expr) => {
        const WORD: Option<NetWord> = Some(NetWord {
            bits: $bits,
            limit: u64::MAX,
        });
        const DELTA_BITS: bool = true;
        const DELTA_BITS_WHY: &'static str = "";
        fn encode_delta_bits(
            base: &mut BitReader<'_>,
            target: &mut BitReader<'_>,
            w: &mut BitWriter<'_>,
        ) -> Result<(), BitError> {
            __derive::word_delta::<Self>(base, target, w)
        }
    };
}

macro_rules! uint_codec {
    ($($t:ty),*) => {$(
        impl NetCodec for $t {
            const MAX_BITS: u32 = <$t>::BITS;
            word_items!(<$t>::BITS);
            fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
                w.write_bits(u64::from(*self), <$t>::BITS)
            }
            fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
                Ok(r.read_bits(<$t>::BITS)? as $t)
            }
        }
    )*};
}

uint_codec!(u8, u16, u32, u64);

impl NetCodec for bool {
    const MAX_BITS: u32 = 1;
    word_items!(1);
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bool(*self)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        r.read_bool()
    }
}

macro_rules! small_int_codec {
    ($($t:ty => $u:ty),*) => {$(
        /// Full-width two's complement: smaller than a varint at this size.
        impl NetCodec for $t {
            const MAX_BITS: u32 = <$t>::BITS;
            word_items!(<$t>::BITS);
            fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
                w.write_bits(u64::from(*self as $u), <$t>::BITS)
            }
            fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
                Ok(r.read_bits(<$t>::BITS)? as $u as $t)
            }
        }
    )*};
}

small_int_codec!(i8 => u8, i16 => u16);

impl NetCodec for i64 {
    /// A zig-zag varint: ten groups of eight bits at most.
    const MAX_BITS: u32 = 80;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_varint(*self)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        r.read_varint()
    }
}

impl NetCodec for i32 {
    const MAX_BITS: u32 = 40;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_varint(i64::from(*self))
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        i32::try_from(r.read_varint()?).map_err(|_| BitError::OutOfRange)
    }
}

impl NetCodec for f32 {
    /// Raw IEEE bits; quantise with [`BitWriter::write_quantized_f32`] where precision allows.
    const MAX_BITS: u32 = 32;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bits(u64::from(self.to_bits()), 32)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(f32::from_bits(r.read_bits(32)? as u32))
    }
}

impl NetCodec for euc_math::Vec3 {
    const MAX_BITS: u32 = 96;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        self.x.encode(w)?;
        self.y.encode(w)?;
        self.z.encode(w)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(euc_math::Vec3::new(
            f32::decode(r)?,
            f32::decode(r)?,
            f32::decode(r)?,
        ))
    }
}

/// The entity references a wire type holds (REPL-38). Replication's replay recorder maps them
/// to the file's own ids at record time: it decodes a value whose `ENTITY_REFS` is true, calls
/// [`EntityRefs::map_entity_refs`] and encodes the result. Nothing else reads it, and it changes
/// no byte of any encoding.
///
/// It has no defaults on purpose: a type that holds a reference and says it holds none would
/// write a wrong replay file, so every type says. `#[derive(NetCodec)]` implements it from its
/// fields (each field's type must implement it too); `#[net_entity_ref]` beside the derive marks
/// the one-`u32` newtype that *is* a reference (replication's `NetEntity`); a hand-written codec
/// writes its own, or uses [`no_entity_refs!`] when it holds none.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not say whether it holds entity references",
    note = "derive `NetCodec`, or implement `EntityRefs` (`euc_transport::no_entity_refs!` for a type that holds none)"
)]
pub trait EntityRefs {
    /// Whether any value of the type can hold an entity reference.
    const ENTITY_REFS: bool;
    /// Calls `f` on each entity reference's bits, in declaration order (an enum: its active
    /// variant's), so `f` may rewrite them.
    fn map_entity_refs(&mut self, f: &mut dyn FnMut(&mut u32));
}

/// Implements [`EntityRefs`] for types that hold no entity reference.
#[macro_export]
macro_rules! no_entity_refs {
    ($($t:ty),* $(,)?) => {
        $(impl $crate::EntityRefs for $t {
            const ENTITY_REFS: bool = false;
            fn map_entity_refs(&mut self, _: &mut dyn FnMut(&mut u32)) {}
        })*
    };
}

no_entity_refs!(
    u8,
    u16,
    u32,
    u64,
    bool,
    i8,
    i16,
    i32,
    i64,
    f32,
    euc_math::Vec3
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codecs_round_trip_with_and_without_a_baseline() {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        42u16.encode(&mut w).unwrap();
        (-5i32).encode(&mut w).unwrap();
        true.encode(&mut w).unwrap();
        let v = euc_math::Vec3::new(1.5, -2.0, 3.25);
        v.encode_delta(&v, &mut w).unwrap();
        v.encode_delta(&euc_math::Vec3::ZERO, &mut w).unwrap();
        let bits = w.bits_written();
        let used = w.finish();
        assert_eq!(bits, 16 + 8 + 1 + 1 + 97);
        let mut r = BitReader::new(&buf[..used]);
        assert_eq!(u16::decode(&mut r).unwrap(), 42);
        assert_eq!(i32::decode(&mut r).unwrap(), -5);
        assert!(bool::decode(&mut r).unwrap());
        assert_eq!(euc_math::Vec3::decode_delta(&v, &mut r).unwrap(), v);
        assert_eq!(euc_math::Vec3::decode_delta(&v, &mut r).unwrap(), v);
    }
}
