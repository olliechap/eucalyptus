//! Channels: the delivery guarantees one connection multiplexes, declared once per endpoint.

use crate::TransportError;

/// The most channels a layout declares.
pub const MAX_CHANNELS: usize = 16;
/// The most named schemas a layout carries ([`ChannelLayoutBuilder::schema`]).
pub const MAX_SCHEMAS: usize = 16;
/// The longest schema name, in bytes.
pub const MAX_SCHEMA_NAME_BYTES: usize = 64;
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
    schemas: Vec<(String, u64)>,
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

    /// The named schemas both ends must agree on, sorted by name.
    pub fn schemas(&self) -> &[(String, u64)] {
        &self.schemas
    }

    /// blake3 of names, kinds, priorities and limits, and of the named schemas when there are
    /// any, cut to 64 bits. A mismatch at connect is `DisconnectReason::LayoutMismatch`.
    pub fn layout_hash(&self) -> u64 {
        self.hash
    }
}

/// Builds a [`ChannelLayout`].
#[derive(Clone, Debug, Default)]
pub struct ChannelLayoutBuilder {
    channels: Vec<ChannelDesc>,
    schemas: Vec<(String, u64)>,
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

    /// Names another schema both ends must agree on, such as `euc.input` with the input
    /// schema's hash. Schemas are a set keyed by name: their order does not change the layout
    /// hash. Names are 1 to 64 bytes of `[a-z][a-z0-9_.]*`, unique, at most [`MAX_SCHEMAS`];
    /// engine schemas use an `euc.` prefix. Only the combined layout hash travels.
    pub fn schema(mut self, name: &str, hash: u64) -> Self {
        self.schemas.push((name.to_string(), hash));
        self
    }

    pub fn build(mut self) -> Result<ChannelLayout, TransportError> {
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
        if self.schemas.len() > MAX_SCHEMAS {
            return Err(TransportError::Config(format!(
                "a layout has at most {MAX_SCHEMAS} schemas, not {}",
                self.schemas.len()
            )));
        }
        self.schemas
            .sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (i, (name, _)) in self.schemas.iter().enumerate() {
            if !schema_name_ok(name) {
                return Err(TransportError::Config(format!(
                    "schema names are 1 to {MAX_SCHEMA_NAME_BYTES} bytes of [a-z][a-z0-9_.]*: {name:?}"
                )));
            }
            if i > 0 && self.schemas[i - 1].0 == *name {
                return Err(TransportError::Config(format!(
                    "schema names must be unique: {name:?}"
                )));
            }
        }
        // With no schemas, the v1 stream byte for byte, so existing hashes never move. With
        // schemas, a v2 domain with counts, so the two encodings cannot collide.
        let channel = |h: &mut blake3::Hasher, c: &ChannelDesc| {
            h.update(&(c.name.len() as u32).to_le_bytes());
            h.update(c.name.as_bytes());
            h.update(&[c.kind.code(), c.priority, c.weight]);
            h.update(&(c.max_message_bytes as u32).to_le_bytes());
        };
        let mut h = blake3::Hasher::new();
        if self.schemas.is_empty() {
            h.update(b"euc.transport.layout.v1");
            for c in &self.channels {
                channel(&mut h, c);
            }
        } else {
            h.update(b"euc.transport.layout.v2");
            h.update(&(self.channels.len() as u32).to_le_bytes());
            for c in &self.channels {
                channel(&mut h, c);
            }
            h.update(&(self.schemas.len() as u32).to_le_bytes());
            for (name, hash) in &self.schemas {
                h.update(&(name.len() as u32).to_le_bytes());
                h.update(name.as_bytes());
                h.update(&hash.to_le_bytes());
            }
        }
        let mut b = [0u8; 8];
        b.copy_from_slice(&h.finalize().as_bytes()[..8]);
        Ok(ChannelLayout {
            channels: self.channels,
            schemas: self.schemas,
            hash: u64::from_le_bytes(b),
        })
    }
}

fn schema_name_ok(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=MAX_SCHEMA_NAME_BYTES).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels() -> ChannelLayoutBuilder {
        ChannelLayout::builder()
            .channel("input", Channel::Unreliable, 3)
            .channel("state", Channel::Sequenced, 2)
            .channel("events", Channel::Reliable { ordered: true }, 1)
    }

    #[test]
    fn no_schemas_keeps_the_v1_hash() {
        // Pinned from the code before schemas existed (INPUT-09): a layout with none never moves.
        let layout = channels().build().unwrap();
        assert_eq!(layout.layout_hash(), 0x24f0_6995_8125_c2e3);
        assert!(layout.schemas().is_empty());
    }

    #[test]
    fn schema_layout_hash_is_pinned() {
        // The v2 encoding's golden.
        let layout = channels()
            .schema("euc.input", 0x0123_4567_89ab_cdef)
            .schema("game.rules", 42)
            .build()
            .unwrap();
        assert_eq!(layout.layout_hash(), 0x9f1f_0ca9_17e7_3006);
        assert_eq!(
            layout.schemas(),
            [
                ("euc.input".to_string(), 0x0123_4567_89ab_cdef),
                ("game.rules".to_string(), 42)
            ]
        );
    }

    #[test]
    fn schema_order_does_not_change_the_hash() {
        let a = channels().schema("euc.input", 1).schema("game.rules", 2);
        let b = channels().schema("game.rules", 2).schema("euc.input", 1);
        let (a, b) = (a.build().unwrap(), b.build().unwrap());
        assert_eq!(a.layout_hash(), b.layout_hash());
        assert_eq!(a.schemas(), b.schemas());
    }

    #[test]
    fn schema_name_or_value_changes_the_hash() {
        let none = channels().build().unwrap().layout_hash();
        let base = channels()
            .schema("euc.input", 1)
            .build()
            .unwrap()
            .layout_hash();
        let value = channels()
            .schema("euc.input", 2)
            .build()
            .unwrap()
            .layout_hash();
        let name = channels()
            .schema("euc.inputs", 1)
            .build()
            .unwrap()
            .layout_hash();
        let more = channels()
            .schema("euc.input", 1)
            .schema("game.rules", 0)
            .build()
            .unwrap()
            .layout_hash();
        let all = [none, base, value, name, more];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b, "{all:x?}");
            }
        }
    }

    #[test]
    fn bad_schema_names_are_refused() {
        let long = "a".repeat(MAX_SCHEMA_NAME_BYTES + 1);
        let ok = "a".repeat(MAX_SCHEMA_NAME_BYTES);
        for bad in [
            "",
            long.as_str(),
            "Euc.input",
            "9lives",
            "euc-input",
            "euc input",
        ] {
            assert!(
                matches!(
                    channels().schema(bad, 0).build(),
                    Err(TransportError::Config(_))
                ),
                "{bad:?}"
            );
        }
        assert!(channels().schema(&ok, 0).build().is_ok());
        assert!(channels().schema("a.b_c9", 0).build().is_ok());
        assert!(matches!(
            channels()
                .schema("euc.input", 1)
                .schema("euc.input", 1)
                .build(),
            Err(TransportError::Config(_))
        ));
        let full = (0..MAX_SCHEMAS).fold(channels(), |b, i| b.schema(&format!("s{i}"), 0));
        assert!(full.clone().build().is_ok());
        assert!(matches!(
            full.schema("one.more", 0).build(),
            Err(TransportError::Config(_))
        ));
    }
}
