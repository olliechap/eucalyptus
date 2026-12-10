//! Netcode's `input` channel and the schemas it travels with (NETC-02).
//!
//! Both ends add [`netcode_channels`] to their channel layout at the same point, as they do
//! replication's channels. The helper adds the channel and every schema netcode's messages
//! depend on together, so the channel never exists without them and a build whose input schema
//! or message layouts differ fails at connect with `DisconnectReason::LayoutMismatch`:
//!
//! | Schema | Value |
//! |---|---|
//! | `euc.input` | the game's `InputSchema::hash()` (the frame codec) |
//! | `euc.netcode.input` | [`INPUT_MESSAGE_SCHEMA_VERSION`] (the message framing) |
//! | `euc.netcode.timing` | [`crate::TIMING_REPORT_SCHEMA_VERSION`] (the timing report in replication's owner slot) |

use euc_input::{InputSchema, INPUT_SCHEMA_NAME};
use euc_transport::{Channel, ChannelId, ChannelLayout, ChannelLayoutBuilder, MAX_MESSAGE_BYTES};

use crate::{timing_report_schema_version, NetcodeError, TIMING_REPORT_SCHEMA_NAME};

/// The channel the client's input messages travel on.
pub const INPUT_CHANNEL: &str = "input";
/// Netcode's framing of the input message, beside `euc.input`, which covers the frame codec.
pub const INPUT_MESSAGE_SCHEMA_NAME: &str = "euc.netcode.input";
/// Bump on any change to the input message layout.
/// 2 (NETC-06): each frame carries its view lag; 3: and its hit claims. A peer at an older
/// version is refused at connect.
pub const INPUT_MESSAGE_SCHEMA_VERSION: u64 = 3;
/// Above every replication channel (its highest is 3): inputs go first in each packet.
const INPUT_PRIORITY: u8 = 4;

/// Adds `input` (Unreliable, priority 4, `MAX_MESSAGE_BYTES`) and the schemas `euc.input` =
/// `schema.hash()`, `euc.netcode.input` = 3 and `euc.netcode.timing` = 2 (1 before NETC-32's
/// hit confirms). Both ends call it.
pub fn netcode_channels(b: ChannelLayoutBuilder, schema: &InputSchema) -> ChannelLayoutBuilder {
    b.channel(INPUT_CHANNEL, Channel::Unreliable, INPUT_PRIORITY)
        .schema(INPUT_SCHEMA_NAME, schema.hash())
        .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
        .schema(TIMING_REPORT_SCHEMA_NAME, timing_report_schema_version())
}

/// Netcode's channel ids, found by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetcodeChannels {
    pub input: ChannelId,
}

impl NetcodeChannels {
    /// Refuses a missing `input`, one that is not Unreliable or has another `max_message_bytes`
    /// (the priority is the game's), a missing schema, an `euc.input` value other than
    /// `schema.hash()`, and a netcode schema at another version.
    pub fn from_layout(layout: &ChannelLayout, schema: &InputSchema) -> Result<Self, NetcodeError> {
        let input = layout
            .id(INPUT_CHANNEL)
            .ok_or(NetcodeError::Layout("no input channel"))?;
        let desc = layout
            .get(input)
            .ok_or(NetcodeError::Layout("no input channel"))?;
        if desc.kind != Channel::Unreliable {
            return Err(NetcodeError::Layout("the input channel is not Unreliable"));
        }
        if desc.max_message_bytes != MAX_MESSAGE_BYTES {
            return Err(NetcodeError::Layout(
                "the input channel has another max_message_bytes",
            ));
        }
        let value = |name: &str| {
            layout
                .schemas()
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| *v)
        };
        match value(INPUT_SCHEMA_NAME) {
            None => return Err(NetcodeError::Layout("no euc.input schema")),
            Some(v) if v != schema.hash() => {
                return Err(NetcodeError::Layout("euc.input is another input schema"))
            }
            Some(_) => {}
        }
        match value(INPUT_MESSAGE_SCHEMA_NAME) {
            None => return Err(NetcodeError::Layout("no euc.netcode.input schema")),
            Some(v) if v != INPUT_MESSAGE_SCHEMA_VERSION => {
                return Err(NetcodeError::Layout("euc.netcode.input is another version"))
            }
            Some(_) => {}
        }
        match value(TIMING_REPORT_SCHEMA_NAME) {
            None => return Err(NetcodeError::Layout("no euc.netcode.timing schema")),
            Some(v) if v != timing_report_schema_version() => {
                return Err(NetcodeError::Layout(
                    "euc.netcode.timing is another version",
                ))
            }
            Some(_) => {}
        }
        Ok(Self { input })
    }
}

/// One line for a `LayoutMismatch` log: the layout hash, the channels, then each schema's name
/// and value. Allocates; it runs only on a failed connect.
pub fn describe_layout(layout: &ChannelLayout) -> String {
    let channels: Vec<&str> = layout.channels().iter().map(|c| c.name.as_str()).collect();
    let schemas: Vec<String> = layout
        .schemas()
        .iter()
        .map(|(name, value)| format!("{name}={value:016x}"))
        .collect();
    format!(
        "layout {:016x}; channels [{}]; schemas [{}]",
        layout.layout_hash(),
        channels.join(", "),
        schemas.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> InputSchema {
        InputSchema::new(&["fire", "jump"], &[("move_x", 8), ("move_y", 8)]).unwrap()
    }

    #[test]
    fn schema_values_are_pinned() {
        assert_eq!(INPUT_MESSAGE_SCHEMA_NAME, "euc.netcode.input");
        assert_eq!(INPUT_MESSAGE_SCHEMA_VERSION, 3);
        assert_eq!(crate::TIMING_REPORT_SCHEMA_VERSION, 3);
    }

    #[test]
    fn describe_names_the_hash_and_schemas() {
        let layout = netcode_channels(ChannelLayout::builder(), &schema())
            .build()
            .unwrap();
        let line = describe_layout(&layout);
        assert!(line.contains(&format!("{:016x}", layout.layout_hash())));
        assert!(line.contains("input"));
        assert!(line.contains("euc.input="));
        assert!(line.contains("euc.netcode.input=0000000000000003"));
        assert!(line.contains("euc.netcode.timing=0000000000000003"));
    }

    #[test]
    fn an_older_peer_is_refused() {
        // Builds from before view lags (1) and before hit claims (2): their layout hashes
        // differ, so transport refuses the connect with `LayoutMismatch`, and their layouts are
        // refused here too.
        let current = netcode_channels(ChannelLayout::builder(), &schema())
            .build()
            .unwrap();
        for old in [1, 2] {
            let layout = ChannelLayout::builder()
                .channel(INPUT_CHANNEL, Channel::Unreliable, INPUT_PRIORITY)
                .schema(INPUT_SCHEMA_NAME, schema().hash())
                .schema(INPUT_MESSAGE_SCHEMA_NAME, old)
                .schema(
                    TIMING_REPORT_SCHEMA_NAME,
                    crate::TIMING_REPORT_SCHEMA_VERSION,
                )
                .build()
                .unwrap();
            assert_ne!(layout.layout_hash(), current.layout_hash());
            assert_eq!(
                NetcodeChannels::from_layout(&layout, &schema()),
                Err(NetcodeError::Layout("euc.netcode.input is another version"))
            );
        }
        assert!(NetcodeChannels::from_layout(&current, &schema()).is_ok());
    }

    /// NETC-32: a build whose timing report has no hit confirms (version 1) declares another
    /// layout, so transport refuses its connect with `LayoutMismatch`, and its layout is
    /// refused here too.
    #[test]
    fn a_peer_without_hit_confirms_is_refused() {
        let current = netcode_channels(ChannelLayout::builder(), &schema())
            .build()
            .unwrap();
        let old = ChannelLayout::builder()
            .channel(INPUT_CHANNEL, Channel::Unreliable, INPUT_PRIORITY)
            .schema(INPUT_SCHEMA_NAME, schema().hash())
            .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
            .schema(TIMING_REPORT_SCHEMA_NAME, 1)
            .build()
            .unwrap();
        assert_ne!(old.layout_hash(), current.layout_hash());
        assert_eq!(
            NetcodeChannels::from_layout(&old, &schema()),
            Err(NetcodeError::Layout(
                "euc.netcode.timing is another version"
            ))
        );
    }
}
