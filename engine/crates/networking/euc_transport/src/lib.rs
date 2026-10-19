//! `euc_transport`: the Eucalyptus Net Protocol (MNP) over UDP.
//!
//! Transport turns datagrams into authenticated, encrypted connections that multiplex up to 16
//! channels with different delivery guarantees. It knows nothing about entities or ticks:
//! replication and netcode decide what to send and when, transport decides how.
//!
//! - **Sans-IO core.** [`Connection`] and the handshake in [`Endpoint`] are state machines that
//!   take `(now, bytes)` and produce bytes; time always comes in as [`NetInstant`]. IO sits
//!   behind [`DatagramIo`]: [`UdpIo`] (portable non-blocking sockets from `euc_platform`),
//!   [`LoopbackNet`] (in memory), and [`ConditionedIo`] around either.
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

mod channel;
mod config;
mod connection;
mod crypto;
mod endpoint;
mod io;
pub mod metrics;
mod plugin;
mod sim;
mod stats;
mod time;
mod token;
pub mod wire;

pub use channel::{
    Channel, ChannelDesc, ChannelId, ChannelLayout, ChannelLayoutBuilder, MAX_CHANNELS,
    MAX_MESSAGE_BYTES,
};
pub use config::{IoBackend, TransportConfig};
pub use connection::{
    AckState, Connection, ConnectionId, ConnectionState, DisconnectReason, MessageId, Packet,
    ReceivedMessage, MAX_PACKETS_PER_FLUSH, RECV_WINDOW,
};
pub use crypto::{Direction, Key, PacketKey, ReplayWindow, REPLAY_WINDOW};
pub use endpoint::{
    loopback_pair, CryptoConfig, Endpoint, EndpointCounters, EndpointDesc, EndpointRole,
    TransportEvents,
};
pub use euc_math::bits::{bits_for, unzigzag, zigzag};
pub use euc_math::{BitError, BitReader, BitWriter, QuantizedQuat, QuatBits};
pub use io::{ConditionedIo, DatagramIo, LoopbackIo, LoopbackNet, UdpIo};
pub use plugin::{NetClock, TransportPlugin, TRANSPORT_PLUGIN};
pub use sim::{
    JitterModel, LinkModel, LinkSim, LinkStats, LossModel, NetConditioner, Outage, PROFILES,
};
pub use stats::{ChannelStats, TransportStats};
pub use time::NetInstant;
pub use token::{
    ClientId, ConnectToken, ConnectTokenPublic, PrivateToken, TokenMinter, TokenParams,
    MAX_SERVER_ADDRS, PRIVATE_TOKEN_BYTES, USER_DATA_BYTES,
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
pub trait NetCodec: Sized + PartialEq + Clone {
    /// The most bits [`NetCodec::encode`] writes, for sizing buffers.
    const MAX_BITS: u32;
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
}

macro_rules! uint_codec {
    ($($t:ty),*) => {$(
        impl NetCodec for $t {
            const MAX_BITS: u32 = <$t>::BITS;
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
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bool(*self)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        r.read_bool()
    }
}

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
