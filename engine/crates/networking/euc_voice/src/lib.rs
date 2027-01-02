//! Live voice over the game's own connection (ONLN-33).
//!
//! A match has **rooms** ([`RoomId`]). In a [`RoomKind::Floor`] room one player speaks to everyone
//! else: the server gives that player the floor for a time and may take it back at once. In a
//! [`RoomKind::Open`] room, such as a team's or a party's, everyone may speak. The server runs a
//! [`VoiceRelay`], which passes each speaker's packets on to the listeners and never decodes them;
//! a client runs a [`VoiceClient`]. Both are plain state driven by the endpoint's events, and
//! [`VoiceServerPlugin`] runs the relay in a server's frame.
//!
//! The microphone, the Opus encoder and decoder, and playing the voices are in `euc_voice_client`,
//! so a server links no codec. Nothing here keeps or records what is said.

mod client;
mod plugin;
mod relay;
mod wire;

use euc_transport::{Channel, ChannelDesc, ChannelId, ChannelLayout, ChannelLayoutBuilder};

pub use client::{Floor, HeardFrame, VoiceClient, VoiceNews};
pub use plugin::{VoiceHandle, VoiceServerPlugin, VOICE_PLUGIN};
pub use relay::{
    FloorState, RoomKind, RoomPart, VoiceCounts, VoiceEvent, VoiceRelay, VoiceRelayConfig,
};
pub use wire::EndReason;

/// The channel voice packets go on, both ways.
pub const VOICE_CHANNEL: &str = "euc.voice";
/// The channel that says who has the floor, and what a client asks of the relay.
pub const VOICE_CONTROL_CHANNEL: &str = "euc.voice.control";
/// Named in the channel layout, so that two builds whose voice differs refuse each other.
pub const VOICE_SCHEMA_NAME: &str = "euc.voice";
pub const VOICE_SCHEMA_VERSION: u64 = 1;

/// How long a voice packet is: 50 a second.
pub const PACKET_MS: u64 = 20;
/// Most players one client may mute ([`VoiceClient::set_muted`]).
pub const MAX_MUTED: usize = 256;

/// A room in a match. The game numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RoomId(pub u8);

/// Who speaks, as every client sees it: a number the game gives each player, such as the net id
/// of the pawn. Do not use an account id, which every listener would learn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpeakerId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VoiceError {
    #[error("voice channels: {0}")]
    Layout(String),
    #[error("no voice room {0:?}")]
    NoRoom(RoomId),
    #[error("voice room {0:?} has no floor to give")]
    NotAFloor(RoomId),
    /// The player is not in the room, may not speak there, or is silenced.
    #[error("that player may not speak in voice room {0:?}")]
    MayNotSpeak(RoomId),
}

/// Adds voice's two channels. Both ends call it at the same place in their layout.
pub fn voice_channels(b: ChannelLayoutBuilder) -> ChannelLayoutBuilder {
    descs()
        .into_iter()
        .fold(b, ChannelLayoutBuilder::desc)
        .schema(VOICE_SCHEMA_NAME, VOICE_SCHEMA_VERSION)
}

fn descs() -> [ChannelDesc; 2] {
    let desc = |name: &str, kind, priority, max_message_bytes| ChannelDesc {
        name: name.into(),
        kind,
        priority,
        weight: 1,
        max_message_bytes,
    };
    [
        // Small and worth nothing late, so ahead of the snapshots that fill the send budget.
        desc(VOICE_CHANNEL, Channel::Unreliable, 3, wire::MAX_FRAME_BYTES),
        desc(
            VOICE_CONTROL_CHANNEL,
            Channel::Reliable { ordered: true },
            3,
            wire::MAX_CONTROL_BYTES,
        ),
    ]
}

/// Voice's channel ids, found by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceChannels {
    pub voice: ChannelId,
    pub control: ChannelId,
}

impl VoiceChannels {
    /// Fails when a channel is missing, or its kind or size is not what [`voice_channels`] writes.
    pub fn from_layout(layout: &ChannelLayout) -> Result<Self, VoiceError> {
        let [voice, control] = descs().map(|want| {
            let id = layout.id(&want.name).ok_or_else(|| {
                VoiceError::Layout(format!("no `{}` channel; add `voice_channels`", want.name))
            })?;
            match layout.get(id) {
                Some(d) if d.kind == want.kind && d.max_message_bytes == want.max_message_bytes => {
                    Ok(id)
                }
                _ => Err(VoiceError::Layout(format!(
                    "`{}` is not as `voice_channels` writes it",
                    want.name
                ))),
            }
        });
        Ok(Self {
            voice: voice?,
            control: control?,
        })
    }
}
