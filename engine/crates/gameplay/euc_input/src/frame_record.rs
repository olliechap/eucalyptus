//! Recording and replay of `InputFrame` streams, for tests, bots and repro bundles.
//!
//! A frame recording is an `.mrec` file with the same header as a raw one (magic `MREC`,
//! version 2, the frames flag, the input schema hash, seed, start tick and player count). Each
//! player's frames follow as one bit stream in the wire encoding, each frame delta-coded
//! against the one before, so a recording is exactly what netcode would have sent. Decoding
//! checks the schema hash first: a recording made with other net actions is refused rather than
//! misread.

use std::collections::BTreeMap;

use euc_math::{BitReader, BitWriter};

use crate::frame::{InputFrame, InputSchema};
use crate::map::PlayerSlot;
use crate::InputError;

/// The `.mrec` version of frame recordings.
pub const MREC_FRAMES_VERSION: u16 = 2;
const FLAG_FRAMES: u16 = 2;
/// The longest frame in the wire encoding, with a margin.
const MAX_FRAME_BYTES: usize = 64;

/// Produces each tick's frame for a player in place of devices: bots, scripts, agents and
/// replays all go through this.
pub trait InputSource: Send + Sync + 'static {
    fn frame(&mut self, player: PlayerSlot, tick: u64) -> Option<InputFrame>;
}

/// A finished frame recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputFrameRecording {
    pub schema_hash: u64,
    pub seed: u64,
    pub start_tick: u64,
    /// Each player's frames in tick order.
    pub players: BTreeMap<PlayerSlot, Vec<InputFrame>>,
}

/// Where two recordings first differ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingDiff {
    pub player: PlayerSlot,
    /// The tick of the first differing frame, or of the first frame one side lacks.
    pub tick: u64,
    /// `tick`, `buttons`, `edges`, `axes`, `view`, `aim_assist`, `device_kind`, `flags`,
    /// `missing`, or `header`.
    pub field: &'static str,
}

/// The most frames one recording keeps by default, over all its players: an hour of one
/// player at 60 Hz. `input.record.max_frames` names the same number (INPUT-18).
pub const DEFAULT_MAX_RECORDED_FRAMES: usize = 216_000;

/// Records frames as the input pipeline produces them, up to a frame limit: a recording that
/// reaches it stops taking frames and reports [`InputFrameRecorder::is_capped`] (INPUT-18).
#[derive(Clone, Debug)]
pub struct InputFrameRecorder {
    current: Option<InputFrameRecording>,
    max_frames: usize,
    frames: usize,
    capped: bool,
}

impl Default for InputFrameRecorder {
    fn default() -> Self {
        Self::with_max_frames(DEFAULT_MAX_RECORDED_FRAMES)
    }
}

impl InputFrameRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// A recorder whose recordings keep at most `max_frames` frames in all.
    pub fn with_max_frames(max_frames: usize) -> Self {
        Self {
            current: None,
            max_frames,
            frames: 0,
            capped: false,
        }
    }

    /// The frame limit of each recording.
    pub fn max_frames(&self) -> usize {
        self.max_frames
    }

    /// The last recording reached its frame limit and took no more frames: set while it runs,
    /// and kept after [`Self::stop`] until the next [`Self::start`].
    pub fn is_capped(&self) -> bool {
        self.capped
    }

    /// Starts recording `players`. A running recording is discarded.
    pub fn start(
        &mut self,
        players: &[PlayerSlot],
        schema: &InputSchema,
        seed: u64,
        start_tick: u64,
    ) {
        self.current = Some(InputFrameRecording {
            schema_hash: schema.hash(),
            seed,
            start_tick,
            players: players.iter().map(|p| (*p, Vec::new())).collect(),
        });
        self.frames = 0;
        self.capped = false;
    }

    pub fn is_recording(&self) -> bool {
        self.current.is_some()
    }

    /// Adds a frame for a recorded player; frames for other players are ignored, and so is
    /// every frame once the recording holds [`InputFrameRecorder::max_frames`]. Returns whether
    /// the frame was kept.
    pub fn record(&mut self, player: PlayerSlot, frame: &InputFrame) -> bool {
        let Some(frames) = self
            .current
            .as_mut()
            .and_then(|rec| rec.players.get_mut(&player))
        else {
            return false;
        };
        if self.frames >= self.max_frames {
            self.capped = true;
            return false;
        }
        frames.push(frame.clone());
        self.frames += 1;
        true
    }

    pub fn stop(&mut self) -> Option<InputFrameRecording> {
        self.frames = 0;
        self.current.take()
    }
}

impl InputFrameRecording {
    /// Encodes as `.mrec` bytes. Frames are stored quantised, as the wire carries them.
    pub fn encode(&self, schema: &InputSchema) -> Result<Vec<u8>, InputError> {
        if schema.hash() != self.schema_hash {
            return Err(InputError::SchemaMismatch {
                expected: self.schema_hash,
                got: schema.hash(),
            });
        }
        if self.players.len() > usize::from(u8::MAX) {
            return Err(InputError::Encode("more than 255 players".into()));
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"MREC");
        out.extend_from_slice(&MREC_FRAMES_VERSION.to_le_bytes());
        out.extend_from_slice(&FLAG_FRAMES.to_le_bytes());
        out.extend_from_slice(&self.schema_hash.to_le_bytes());
        out.extend_from_slice(&self.seed.to_le_bytes());
        out.extend_from_slice(&self.start_tick.to_le_bytes());
        out.push(self.players.len() as u8);
        for (player, frames) in &self.players {
            let mut buf = vec![0u8; frames.len() * MAX_FRAME_BYTES + 8];
            let mut w = BitWriter::new(&mut buf);
            let mut prev: Option<&InputFrame> = None;
            for frame in frames {
                frame.write(prev, &mut w, schema)?;
                prev = Some(frame);
            }
            let used = w.finish();
            out.push(player.0);
            out.extend_from_slice(&(frames.len() as u32).to_le_bytes());
            out.extend_from_slice(&(used as u32).to_le_bytes());
            out.extend_from_slice(buf.get(..used).unwrap_or_default());
        }
        Ok(out)
    }

    /// Decodes `.mrec` frame bytes made with `schema`. Truncated, foreign or malformed data is
    /// an error, never a panic.
    pub fn decode(bytes: &[u8], schema: &InputSchema) -> Result<Self, InputError> {
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8], InputError> {
            let end = at
                .checked_add(n)
                .filter(|end| *end <= bytes.len())
                .ok_or_else(|| InputError::Malformed("truncated".into()))?;
            let slice = &bytes[at..end];
            at = end;
            Ok(slice)
        };
        let u16_at = |s: &[u8]| u16::from_le_bytes([s[0], s[1]]);
        let u32_at = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        let u64_at = |s: &[u8]| {
            let mut b = [0u8; 8];
            b.copy_from_slice(s);
            u64::from_le_bytes(b)
        };
        if take(4)? != b"MREC" {
            return Err(InputError::Malformed("not an .mrec file".into()));
        }
        let version = u16_at(take(2)?);
        if version != MREC_FRAMES_VERSION {
            return Err(InputError::Malformed(format!("version {version}")));
        }
        if u16_at(take(2)?) & FLAG_FRAMES == 0 {
            return Err(InputError::Malformed("no frame stream".into()));
        }
        let schema_hash = u64_at(take(8)?);
        if schema_hash != schema.hash() {
            return Err(InputError::SchemaMismatch {
                expected: schema.hash(),
                got: schema_hash,
            });
        }
        let seed = u64_at(take(8)?);
        let start_tick = u64_at(take(8)?);
        let player_count = take(1)?[0];
        let mut players = BTreeMap::new();
        for _ in 0..player_count {
            let player = PlayerSlot(take(1)?[0]);
            let count = u32_at(take(4)?) as usize;
            let len = u32_at(take(4)?) as usize;
            let stream = take(len)?;
            // Every frame takes at least a bit, which bounds the count.
            if count > stream.len() * 8 {
                return Err(InputError::Malformed(
                    "frame count exceeds its stream".into(),
                ));
            }
            // A frame is far larger in memory than a bit, so reserve no more than the stream's
            // bytes would hold as frames and grow as frames decode (TERR-30).
            let mut r = BitReader::new(stream);
            let mut frames: Vec<InputFrame> =
                Vec::with_capacity(count.min(stream.len() / size_of::<InputFrame>()));
            for _ in 0..count {
                let frame = InputFrame::read(frames.last(), &mut r, schema)?;
                frames.push(frame);
            }
            if players.insert(player, frames).is_some() {
                return Err(InputError::Malformed("player listed twice".into()));
            }
        }
        if at != bytes.len() {
            return Err(InputError::Malformed("trailing bytes".into()));
        }
        Ok(Self {
            schema_hash,
            seed,
            start_tick,
            players,
        })
    }

    /// An [`InputSource`] that plays the recording back, marking frames `RECORDED`.
    pub fn replay_source(&self) -> RecordingSource {
        RecordingSource {
            players: self
                .players
                .iter()
                .map(|(p, frames)| (*p, frames.iter().map(|f| (f.tick, f.clone())).collect()))
                .collect(),
        }
    }

    /// The first place `a` and `b` differ, or `None` when they are the same.
    pub fn diff(a: &InputFrameRecording, b: &InputFrameRecording) -> Option<RecordingDiff> {
        if a.schema_hash != b.schema_hash || a.seed != b.seed || a.start_tick != b.start_tick {
            return Some(RecordingDiff {
                player: PlayerSlot(0),
                tick: a.start_tick.min(b.start_tick),
                field: "header",
            });
        }
        let players: std::collections::BTreeSet<PlayerSlot> =
            a.players.keys().chain(b.players.keys()).copied().collect();
        for player in players {
            let empty = Vec::new();
            let fa = a.players.get(&player).unwrap_or(&empty);
            let fb = b.players.get(&player).unwrap_or(&empty);
            for i in 0..fa.len().max(fb.len()) {
                let (x, y) = match (fa.get(i), fb.get(i)) {
                    (Some(x), Some(y)) => (x, y),
                    (Some(f), None) | (None, Some(f)) => {
                        return Some(RecordingDiff {
                            player,
                            tick: f.tick,
                            field: "missing",
                        })
                    }
                    (None, None) => break,
                };
                let field = if x.tick != y.tick {
                    "tick"
                } else if x.buttons != y.buttons {
                    "buttons"
                } else if x.edges != y.edges {
                    "edges"
                } else if x.axes != y.axes {
                    "axes"
                } else if x.view != y.view {
                    "view"
                } else if x.aim_assist != y.aim_assist {
                    "aim_assist"
                } else if x.device_kind != y.device_kind {
                    "device_kind"
                } else if x.flags != y.flags {
                    "flags"
                } else {
                    continue;
                };
                return Some(RecordingDiff {
                    player,
                    tick: x.tick.min(y.tick),
                    field,
                });
            }
        }
        None
    }
}

/// Plays an [`InputFrameRecording`] back through [`InputSource`].
#[derive(Clone, Debug, Default)]
pub struct RecordingSource {
    players: BTreeMap<PlayerSlot, BTreeMap<u64, InputFrame>>,
}

impl InputSource for RecordingSource {
    fn frame(&mut self, player: PlayerSlot, tick: u64) -> Option<InputFrame> {
        let mut frame = self.players.get(&player)?.get(&tick)?.clone();
        frame.flags.0 |= crate::frame::InputFrameFlags::RECORDED;
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{ActionEdge, SubTick, ViewAngles};

    fn schema() -> InputSchema {
        InputSchema::new(&["fire", "jump"], &[("move_x", 8), ("move_y", 8)]).unwrap()
    }

    fn frames(n: u64) -> Vec<InputFrame> {
        (0..n)
            .map(|i| {
                let mut f = InputFrame::new(100 + i, 2);
                f.set_button(0, i % 7 < 3);
                f.axes[0] = (i as f32 * 0.37).sin();
                f.view = ViewAngles {
                    yaw: i as f32 * 0.01,
                    pitch: 0.1,
                };
                if i % 7 == 0 {
                    f.edges.push(ActionEdge {
                        button: 0,
                        pressed: true,
                        sub_tick: SubTick(i as u8),
                    });
                }
                f
            })
            .collect()
    }

    #[test]
    fn frame_recordings_round_trip_and_replay() {
        let schema = schema();
        let mut recorder = InputFrameRecorder::new();
        recorder.start(&[PlayerSlot(0), PlayerSlot(1)], &schema, 7, 100);
        for f in frames(300) {
            recorder.record(PlayerSlot(0), &f.quantized(&schema));
            recorder.record(PlayerSlot(3), &f);
        }
        let rec = recorder.stop().unwrap();
        assert_eq!(rec.players[&PlayerSlot(0)].len(), 300);
        assert!(rec.players[&PlayerSlot(1)].is_empty());
        let bytes = rec.encode(&schema).unwrap();
        // About 6 bytes a frame, the wire size.
        assert!(bytes.len() < 300 * 8, "{}", bytes.len());
        let back = InputFrameRecording::decode(&bytes, &schema).unwrap();
        assert_eq!(back, rec);
        assert_eq!(InputFrameRecording::diff(&rec, &back), None);
        let mut source = back.replay_source();
        let f = source.frame(PlayerSlot(0), 150).unwrap();
        assert!(f.flags.contains(crate::frame::InputFrameFlags::RECORDED));
        assert!(source.frame(PlayerSlot(0), 99).is_none());

        let mut changed = rec.clone();
        if let Some(frames) = changed.players.get_mut(&PlayerSlot(0)) {
            frames[42].axes[1] = 0.5;
        }
        assert_eq!(
            InputFrameRecording::diff(&rec, &changed),
            Some(RecordingDiff {
                player: PlayerSlot(0),
                tick: 142,
                field: "axes"
            })
        );
    }

    #[test]
    fn foreign_and_damaged_recordings_are_refused() {
        let schema = schema();
        let mut rec = InputFrameRecording {
            schema_hash: schema.hash(),
            ..Default::default()
        };
        rec.players.insert(PlayerSlot(0), frames(20));
        let bytes = rec.encode(&schema).unwrap();
        let other = InputSchema::new(&["fire"], &[]).unwrap();
        assert!(matches!(
            InputFrameRecording::decode(&bytes, &other),
            Err(InputError::SchemaMismatch { .. })
        ));
        for cut in [0, 5, 20, 40, bytes.len() - 1] {
            assert!(InputFrameRecording::decode(&bytes[..cut], &schema).is_err());
        }
        assert!(crate::InputRecording::decode(&bytes).is_err());
        let mut rng = euc_math::Rng::stream(4, euc_math::StreamId::from_name("mrec.garbage"));
        for _ in 0..2_000 {
            let mut bad = bytes.clone();
            let i = rng.range_u32(0..bad.len() as u32) as usize;
            bad[i] ^= 1 << rng.range_u32(0..8);
            let _ = InputFrameRecording::decode(&bad, &schema);
        }
    }

    /// TERR-30: a frame count of one frame per bit of a stream that holds far fewer frames is
    /// refused when the frames run out, and a whole recording of such a stream decodes.
    #[test]
    fn a_frame_count_past_its_frames_is_refused() {
        let schema = schema();
        let mut rec = InputFrameRecording {
            schema_hash: schema.hash(),
            ..Default::default()
        };
        rec.players.insert(PlayerSlot(0), frames(20));
        let mut bytes = rec.encode(&schema).unwrap();
        // magic, version, flags, schema hash, seed, start tick, player count, player slot.
        let at = 4 + 2 + 2 + 8 + 8 + 8 + 1 + 1;
        assert_eq!(
            u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()),
            20
        );
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap());
        bytes[at..at + 4].copy_from_slice(&(len * 8).to_le_bytes());
        assert!(InputFrameRecording::decode(&bytes, &schema).is_err());
    }

    #[test]
    fn a_recording_past_the_cap_stops_and_reports_it() {
        let schema = InputSchema::new(&["fire"], &[("move_x", 8)]).unwrap();
        let mut recorder = InputFrameRecorder::with_max_frames(10);
        recorder.start(&[PlayerSlot(0), PlayerSlot(1)], &schema, 0, 0);
        let frame = InputFrame::new(0, 1);
        let mut kept = 0;
        for _ in 0..1_000 {
            kept += usize::from(recorder.record(PlayerSlot(0), &frame));
            kept += usize::from(recorder.record(PlayerSlot(1), &frame));
        }
        assert_eq!(kept, 10);
        assert!(recorder.is_capped());
        let recording = recorder.stop().unwrap();
        assert_eq!(recording.players.values().map(Vec::len).sum::<usize>(), 10);
        // A new recording starts uncapped.
        recorder.start(&[PlayerSlot(0)], &schema, 0, 0);
        assert!(!recorder.is_capped());
        assert!(recorder.record(PlayerSlot(0), &frame));
        assert_eq!(
            InputFrameRecorder::new().max_frames(),
            DEFAULT_MAX_RECORDED_FRAMES
        );
    }
}
