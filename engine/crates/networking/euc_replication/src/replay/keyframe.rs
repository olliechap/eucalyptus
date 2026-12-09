//! Keyframe hooks (REPL-41): state a crate above replication writes into each replay keyframe
//! and reads back on a seek, without replication knowing its type.
//!
//! A **source**, registered on the server ([`crate::ReplicationServer::add_keyframe_source`]),
//! runs in every keyframe tick after the entities' spawns and snapshots and pushes records into
//! a [`KeyframeOut`]. Each record goes into the file as one message on its own channel, tagged
//! for a reader starting at that keyframe: the source's id (`u64` LE), then its bytes. A
//! **sink**, registered on the client ([`crate::ReplicationClient::add_keyframe_sink`]), is
//! handed each record of its source when a seek starts at that keyframe, never on sequential
//! play.
//!
//! Sources and sinks are plain `fn`s: a source reads only the `World` and a sink writes only
//! the `World`, so two recordings, or two seeks, cannot differ by hidden state. That does not
//! make them safe across a hot reload: a `fn` pointer into a plugin library dangles once the
//! library is unloaded. Registration closes when recording or playback starts, the hooks die
//! with the server or client that holds them, and a plugin that registered one may not be
//! unloaded while that session lives (as for replicated types: a new plugin needs a new
//! session).
//!
//! A file whose recording had any source is format version 2 and names its sources in the
//! header, so an older reader refuses it at `open` and a reader knows at `open` which sources
//! it holds no sink for. A recording with none is version 1, byte for byte as before.

use euc_ecs::World;

use super::MAX_REPLAY_MESSAGE_BYTES;

/// A keyframe source: reads the world at the keyframe's tick and pushes records.
pub type KeyframeSource = fn(&World, u64, &mut KeyframeOut);

/// A keyframe sink: given the keyframe's tick and one record of its source, on a seek that
/// starts at that keyframe. An `Err` refuses the file (`ReplayFormat`, naming the source).
pub type KeyframeSink = fn(&mut World, u64, &[u8]) -> Result<(), String>;

/// The largest record a source may push: a recorded message less the source id before it.
pub const MAX_KEYFRAME_RECORD_BYTES: usize = MAX_REPLAY_MESSAGE_BYTES - 8;

/// The longest hook name, in bytes: it is written into the file's header with a `u8` length.
pub const MAX_KEYFRAME_HOOK_NAME_BYTES: usize = 255;

/// `repl.replay.keyframe_ext_max_bytes`' default: the most bytes one source writes into one
/// keyframe (REPL-41 ruling R3).
pub const KEYFRAME_EXT_MAX_BYTES: u32 = 4 << 20;

/// `repl.replay.keyframe_ext_max_bytes`' range.
pub const KEYFRAME_EXT_MAX_BYTES_RANGE: std::ops::RangeInclusive<u32> = (64 << 10)..=(16 << 20);

/// A hook's id: the 64-bit FNV-1a of its name. Names follow the `module::Name` rule of
/// [`crate::Rpc::NAME`]; registration refuses two hooks with one id, and playback refuses a
/// sink whose name differs from the one the file gives that id.
pub fn keyframe_hook_id(name: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in name.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Checks a hook name: at most [`MAX_KEYFRAME_HOOK_NAME_BYTES`], and `module::Name`, two or
/// more segments joined by `::` with none empty, the rule RPC registration applies to
/// [`crate::Rpc::NAME`], with no control character, so a name that reaches a log or an error
/// prints as itself. A replay file's source names are held to it too (VOX-16).
pub(crate) fn check_name(name: &str) -> Result<(), crate::ReplicationError> {
    if name.is_empty() || name.len() > MAX_KEYFRAME_HOOK_NAME_BYTES {
        return Err(crate::ReplicationError::KeyframeHook(format!(
            "a keyframe hook name of {} bytes (1 to {MAX_KEYFRAME_HOOK_NAME_BYTES})",
            name.len()
        )));
    }
    if name.split("::").count() < 2
        || name.split("::").any(str::is_empty)
        || name.chars().any(char::is_control)
    {
        return Err(crate::ReplicationError::KeyframeHook(format!(
            "the keyframe hook name {name:?} is not `module::Name`"
        )));
    }
    Ok(())
}

/// Where a source pushes one keyframe's records, within its byte cap.
#[derive(Debug, Default)]
pub struct KeyframeOut {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    cap: usize,
    refused: u32,
}

impl KeyframeOut {
    pub(crate) fn reset(&mut self, cap: usize) {
        self.bytes.clear();
        self.ends.clear();
        self.cap = cap;
        self.refused = 0;
    }

    /// Appends one record. `false`, and nothing written, for a record over
    /// [`MAX_KEYFRAME_RECORD_BYTES`] or past what is left of the source's cap
    /// ([`Self::remaining`]); the refusal is counted in `ReplayStatus`. A later, smaller record
    /// may still fit, so a source that writes whole units checks [`Self::remaining`] first and
    /// leaves out a unit that does not fit.
    pub fn push(&mut self, record: &[u8]) -> bool {
        if record.len() > MAX_KEYFRAME_RECORD_BYTES || record.len() > self.remaining() {
            self.refused += 1;
            return false;
        }
        self.bytes.extend_from_slice(record);
        self.ends.push(self.bytes.len());
        true
    }

    /// Counts a unit the source left out because it did not fit, as a refused record is
    /// counted: a source that writes whole units calls it instead of pushing part of one.
    pub fn leave_out(&mut self) {
        self.refused += 1;
    }

    /// The bytes this keyframe's records may still take.
    pub fn remaining(&self) -> usize {
        self.cap.saturating_sub(self.bytes.len())
    }

    /// The records pushed, in order.
    pub(crate) fn records(&self) -> impl Iterator<Item = &[u8]> + '_ {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let record = &self.bytes[start..end];
            start = end;
            record
        })
    }

    /// A `KeyframeOut` with `cap`, as the recorder makes one before a source runs: for a
    /// source's own tests.
    #[doc(hidden)]
    pub fn for_tests(cap: usize) -> Self {
        let mut out = Self::default();
        out.reset(cap);
        out
    }

    /// The records pushed and the refusals counted: for a source's own tests.
    #[doc(hidden)]
    pub fn written_for_tests(&self) -> (Vec<Vec<u8>>, u32) {
        (self.records().map(<[u8]>::to_vec).collect(), self.refused)
    }

    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn refused(&self) -> u32 {
        self.refused
    }
}

/// One source's part of a recording, in `ReplayStatus::keyframe_sources`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyframeSourceStatus {
    pub id: u64,
    pub name: String,
    /// The bytes it wrote into the last keyframe.
    pub last_bytes: u64,
    /// The most it wrote into one keyframe.
    pub most_bytes: u64,
    /// Records refused over the whole recording: past its cap or over the record limit.
    pub refused: u64,
    /// How long it took at the last keyframe, in microseconds of wall time on the tick
    /// thread (R8). A diagnostic only.
    pub last_us: u64,
    /// The most it took at one keyframe, in microseconds.
    pub most_us: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_is_fnv_1a_of_the_name() {
        assert_eq!(keyframe_hook_id(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(keyframe_hook_id("a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(
            keyframe_hook_id("voxel_net::Regions"),
            keyframe_hook_id("voxel_net::Region")
        );
    }

    #[test]
    fn a_record_past_the_cap_is_refused_and_a_smaller_one_still_fits() {
        let mut out = KeyframeOut::default();
        out.reset(100);
        assert!(out.push(&[1; 60]));
        assert!(!out.push(&[2; 50]), "past the cap");
        assert!(out.push(&[3; 40]), "what is left still takes a smaller one");
        assert_eq!(out.remaining(), 0);
        assert!(!out.push(&[4]));
        assert_eq!(out.refused(), 2);
        let records: Vec<&[u8]> = out.records().collect();
        assert_eq!(records, [&[1u8; 60][..], &[3u8; 40][..]]);
        out.reset(MAX_KEYFRAME_RECORD_BYTES * 2);
        assert!(
            !out.push(&vec![0; MAX_KEYFRAME_RECORD_BYTES + 1]),
            "over the record limit"
        );
        assert!(out.push(&vec![0; MAX_KEYFRAME_RECORD_BYTES]));
    }
}
