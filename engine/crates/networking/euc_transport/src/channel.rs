//! Channels: the delivery guarantees one connection multiplexes, declared once per endpoint.

use crate::TransportError;

/// The most channels a layout declares.
pub const MAX_CHANNELS: usize = 16;
/// The largest message any channel accepts: reliable messages up to this size are split into
/// fragments and reassembled.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;

/// How a channel delivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    /// At most once, any order. Inputs (netcode adds redundancy), cosmetic events, voice.
    Unreliable,
    /// At most once; anything older than the newest received is dropped. Snapshots.
    Sequenced,
    /// Exactly once; in send order when `ordered`, else in arrival order.
    Reliable { ordered: bool },
}

impl Channel {
    pub fn is_reliable(self) -> bool {
        matches!(self, Channel::Reliable { .. })
    }

    fn code(self) -> u8 {
        match self {
            Channel::Unreliable => 0,
            Channel::Sequenced => 1,
            Channel::Reliable { ordered: true } => 2,
            Channel::Reliable { ordered: false } => 3,
        }
    }
}

/// A channel's index in its layout (0 to 15).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(pub u8);

/// One declared channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelDesc {
    pub name: String,
    pub kind: Channel,
    /// Higher goes first in each packet.
    pub priority: u8,
    /// Share among channels of equal priority; reserved, the scheduler rotates them today.
    pub weight: u8,
    /// The largest message this channel accepts. Unreliable and sequenced channels are capped
    /// at what fits in one packet.
    pub max_message_bytes: usize,
}

/// The channels both ends declare, in the same order. Compared by [`ChannelLayout::layout_hash`]
/// at connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelLayout {
    channels: Vec<ChannelDesc>,
    hash: u64,
}

impl ChannelLayout {
    pub fn builder() -> ChannelLayoutBuilder {
        ChannelLayoutBuilder::default()
    }

    pub fn id(&self, name: &str) -> Option<ChannelId> {
        self.channels
            .iter()
            .position(|c| c.name == name)
            .map(|i| ChannelId(i as u8))
    }

    pub fn get(&self, id: ChannelId) -> Option<&ChannelDesc> {
        self.channels.get(usize::from(id.0))
    }

    pub fn channels(&self) -> &[ChannelDesc] {
        &self.channels
    }

    pub fn len(&self) -> usize {
        self.channels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.channels.is_empty()
    }

    /// blake3 of names, kinds, priorities and limits, cut to 64 bits.
    pub fn layout_hash(&self) -> u64 {
        self.hash
    }
}

/// Builds a [`ChannelLayout`].
#[derive(Clone, Debug, Default)]
pub struct ChannelLayoutBuilder {
    channels: Vec<ChannelDesc>,
}

impl ChannelLayoutBuilder {
    /// Adds a channel with weight 1 and the largest message size its kind allows.
    pub fn channel(mut self, name: &str, kind: Channel, priority: u8) -> Self {
        self.channels.push(ChannelDesc {
            name: name.to_string(),
            kind,
            priority,
            weight: 1,
            max_message_bytes: MAX_MESSAGE_BYTES,
        });
        self
    }

    /// Adds a fully described channel.
    pub fn desc(mut self, desc: ChannelDesc) -> Self {
        self.channels.push(desc);
        self
    }

    pub fn build(self) -> Result<ChannelLayout, TransportError> {
        if self.channels.is_empty() || self.channels.len() > MAX_CHANNELS {
            return Err(TransportError::Config(format!(
                "a layout has 1 to {MAX_CHANNELS} channels, not {}",
                self.channels.len()
            )));
        }
        for (i, c) in self.channels.iter().enumerate() {
            if c.name.is_empty() || self.channels[..i].iter().any(|o| o.name == c.name) {
                return Err(TransportError::Config(format!(
                    "channel names must be unique and non-empty: {:?}",
                    c.name
                )));
            }
            if c.max_message_bytes == 0 || c.max_message_bytes > MAX_MESSAGE_BYTES {
                return Err(TransportError::Config(format!(
                    "channel {} allows 1 to {MAX_MESSAGE_BYTES} bytes",
                    c.name
                )));
            }
        }
        let mut h = blake3::Hasher::new();
        h.update(b"euc.transport.layout.v1");
        for c in &self.channels {
            h.update(&(c.name.len() as u32).to_le_bytes());
            h.update(c.name.as_bytes());
            h.update(&[c.kind.code(), c.priority, c.weight]);
            h.update(&(c.max_message_bytes as u32).to_le_bytes());
        }
        let mut b = [0u8; 8];
        b.copy_from_slice(&h.finalize().as_bytes()[..8]);
        Ok(ChannelLayout {
            channels: self.channels,
            hash: u64::from_le_bytes(b),
        })
    }
}
