//! Integrity on the wire (ACHT-10): the `anticheat` channel and the four messages on it.
//!
//! Both ends add [`anticheat_channels`] to their channel layout, as they add replication's and
//! netcode's. It adds the channel and the schema `euc.anticheat.integrity` together, so a build
//! without them, or at another version, fails at connect with `DisconnectReason::LayoutMismatch`.
//!
//! Each message is one kind byte and a body. The attestation and heartbeat bodies are ACHT-06's
//! bytes unchanged ([`Attestation::encode`], [`Heartbeat::encode`]):
//!
//! | Kind | Direction | Body | Bytes |
//! |---|---|---|---|
//! | 1 `Attest` | client to server | the attestation | 1 + 98 |
//! | 2 `Heartbeat` | client to server | the heartbeat | 1 + 5 |
//! | 3 `Policy` | server to client | version u8, `heartbeat_s` u16 LE | 1 + 3 |
//! | 4 `Notice` | server to client | version u8, coarse reason u16 LE (1 to 4) | 1 + 3 |
//!
//! The server sends `Policy` when replication's `Hello` passes, so the client heartbeats at the
//! server's interval, never its own. It sends `Notice` before it disconnects a client for
//! integrity, so the player can be told to repair the install. Decoders read the kind, then the
//! body's version, then its length, and never panic.

use euc_transport::{Channel, ChannelId, ChannelLayout, ChannelLayoutBuilder, MAX_MESSAGE_BYTES};

use super::wire::{Attestation, Heartbeat, WireError, INTEGRITY_WIRE_VERSION};

/// The channel integrity messages travel on.
pub const ANTICHEAT_CHANNEL: &str = "anticheat";
/// The message framing's schema, beside the channel.
pub const INTEGRITY_SCHEMA_NAME: &str = "euc.anticheat.integrity";
/// Bump on any change to a message's kind byte or body; a peer at another version is refused
/// at connect.
pub const INTEGRITY_SCHEMA_VERSION: u64 = 1;
/// Below every replication and netcode channel: a few bytes every `heartbeat_s`, never urgent.
const ANTICHEAT_PRIORITY: u8 = 0;

/// `Attest`'s kind byte.
pub const KIND_ATTEST: u8 = 1;
/// `Heartbeat`'s kind byte.
pub const KIND_HEARTBEAT: u8 = 2;
/// `Policy`'s kind byte.
pub const KIND_POLICY: u8 = 3;
/// `Notice`'s kind byte.
pub const KIND_NOTICE: u8 = 4;
/// The longest message: an attestation.
pub const MAX_INTEGRITY_MESSAGE: usize = 1 + super::wire::ATTESTATION_LEN;

const POLICY_LEN: usize = 3;
const NOTICE_LEN: usize = 3;

/// Adds `anticheat` (Reliable ordered, priority 0, `MAX_MESSAGE_BYTES`) and the schema
/// `euc.anticheat.integrity` = 1. Both ends call it.
pub fn anticheat_channels(b: ChannelLayoutBuilder) -> ChannelLayoutBuilder {
    b.channel(
        ANTICHEAT_CHANNEL,
        Channel::Reliable { ordered: true },
        ANTICHEAT_PRIORITY,
    )
    .schema(INTEGRITY_SCHEMA_NAME, INTEGRITY_SCHEMA_VERSION)
}

/// Why a layout cannot carry integrity messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IntegrityLayoutError {
    #[error("no `anticheat` channel; add `anticheat_channels`")]
    NoChannel,
    #[error("the `anticheat` channel is not Reliable ordered")]
    Kind,
    #[error("the `anticheat` channel has another max_message_bytes")]
    MaxBytes,
    #[error("no `euc.anticheat.integrity` schema")]
    NoSchema,
    #[error("`euc.anticheat.integrity` is version {0}, not {INTEGRITY_SCHEMA_VERSION}")]
    Version(u64),
}

/// The `anticheat` channel's id, found by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntegrityChannels {
    pub anticheat: ChannelId,
}

impl IntegrityChannels {
    /// Refuses a missing channel, one that is not Reliable ordered or has another
    /// `max_message_bytes` (the priority is the game's), and a missing schema or another
    /// version.
    pub fn from_layout(layout: &ChannelLayout) -> Result<Self, IntegrityLayoutError> {
        let id = layout
            .id(ANTICHEAT_CHANNEL)
            .ok_or(IntegrityLayoutError::NoChannel)?;
        let desc = layout.get(id).ok_or(IntegrityLayoutError::NoChannel)?;
        if desc.kind != (Channel::Reliable { ordered: true }) {
            return Err(IntegrityLayoutError::Kind);
        }
        if desc.max_message_bytes != MAX_MESSAGE_BYTES {
            return Err(IntegrityLayoutError::MaxBytes);
        }
        match layout
            .schemas()
            .iter()
            .find(|(n, _)| n == INTEGRITY_SCHEMA_NAME)
            .map(|(_, v)| *v)
        {
            None => Err(IntegrityLayoutError::NoSchema),
            Some(INTEGRITY_SCHEMA_VERSION) => Ok(Self { anticheat: id }),
            Some(v) => Err(IntegrityLayoutError::Version(v)),
        }
    }
}

/// Why the server disconnected a client for integrity: the [`IntegrityMessage::Notice`] it
/// sends first, for the player's message (verify or repair the install). The reason is coarse
/// on purpose: which digest failed stays in the server's case, since telling a client would
/// give a tamperer an oracle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntegrityNotice {
    /// The build does not match a manifest the server accepts.
    BuildMismatch,
    /// A dev build on a server that does not accept one.
    DevRefused,
    /// No attestation within twice `heartbeat_s` of connecting.
    NotAttested,
    /// No heartbeat for twice `heartbeat_s`.
    HeartbeatStopped,
}

impl IntegrityNotice {
    /// The reason's wire code, 1 to 4. Not the monitor's reason code.
    pub fn code(self) -> u16 {
        match self {
            IntegrityNotice::BuildMismatch => 1,
            IntegrityNotice::DevRefused => 2,
            IntegrityNotice::NotAttested => 3,
            IntegrityNotice::HeartbeatStopped => 4,
        }
    }

    /// `None` for a code this reader does not know.
    pub fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            1 => IntegrityNotice::BuildMismatch,
            2 => IntegrityNotice::DevRefused,
            3 => IntegrityNotice::NotAttested,
            4 => IntegrityNotice::HeartbeatStopped,
            _ => return None,
        })
    }
}

/// One message on the `anticheat` channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrityMessage {
    /// Client to server, once per connection.
    Attest(Attestation),
    /// Client to server, every `heartbeat_s` after the attestation.
    Heartbeat(Heartbeat),
    /// Server to client, when replication's `Hello` passes: the interval the client heartbeats
    /// at.
    Policy { heartbeat_s: u16 },
    /// Server to client, before an integrity disconnect.
    Notice(IntegrityNotice),
}

/// Why bytes were not read as an integrity message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MessageError {
    /// Empty input (`None`), or a kind byte this reader does not know.
    #[error("integrity message kind {0:?} is unknown")]
    Kind(Option<u8>),
    #[error(transparent)]
    Body(#[from] WireError),
    /// A `Notice` whose reason this reader does not know.
    #[error("integrity notice code {0} is unknown")]
    NoticeCode(u16),
}

fn small_body(bytes: &[u8], want: usize) -> Result<u16, WireError> {
    match bytes.first() {
        Some(&INTEGRITY_WIRE_VERSION) => {}
        other => return Err(WireError::UnsupportedVersion(other.copied())),
    }
    if bytes.len() != want {
        return Err(WireError::Length {
            got: bytes.len(),
            want,
        });
    }
    Ok(u16::from_le_bytes([bytes[1], bytes[2]]))
}

impl IntegrityMessage {
    /// Writes the kind byte and the body into `out`, which it clears first; at most
    /// [`MAX_INTEGRITY_MESSAGE`] bytes.
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.clear();
        match self {
            IntegrityMessage::Attest(a) => {
                out.push(KIND_ATTEST);
                out.extend_from_slice(&a.encode());
            }
            IntegrityMessage::Heartbeat(h) => {
                out.push(KIND_HEARTBEAT);
                out.extend_from_slice(&h.encode());
            }
            IntegrityMessage::Policy { heartbeat_s } => {
                out.push(KIND_POLICY);
                out.push(INTEGRITY_WIRE_VERSION);
                out.extend_from_slice(&heartbeat_s.to_le_bytes());
            }
            IntegrityMessage::Notice(n) => {
                out.push(KIND_NOTICE);
                out.push(INTEGRITY_WIRE_VERSION);
                out.extend_from_slice(&n.code().to_le_bytes());
            }
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(MAX_INTEGRITY_MESSAGE);
        self.encode_into(&mut out);
        out
    }

    /// Reads the kind byte, then the body as its decoder does (version, then length).
    pub fn decode(bytes: &[u8]) -> Result<Self, MessageError> {
        let (&kind, body) = bytes.split_first().ok_or(MessageError::Kind(None))?;
        Ok(match kind {
            KIND_ATTEST => IntegrityMessage::Attest(Attestation::decode(body)?),
            KIND_HEARTBEAT => IntegrityMessage::Heartbeat(Heartbeat::decode(body)?),
            KIND_POLICY => IntegrityMessage::Policy {
                heartbeat_s: small_body(body, POLICY_LEN)?,
            },
            KIND_NOTICE => {
                let code = small_body(body, NOTICE_LEN)?;
                IntegrityMessage::Notice(
                    IntegrityNotice::from_code(code).ok_or(MessageError::NoticeCode(code))?,
                )
            }
            other => return Err(MessageError::Kind(Some(other))),
        })
    }

    /// True for the kinds a client sends.
    pub fn from_client(&self) -> bool {
        matches!(
            self,
            IntegrityMessage::Attest(_) | IntegrityMessage::Heartbeat(_)
        )
    }
}
