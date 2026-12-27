//! Ghosts (NARR-16): one racer's positions on every tick of a run, as compact versioned bytes
//! beside its [`super::ChallengeResult`], raced again as a slot of a later run.
//!
//! Positions are kept on a grid of 1/[`GHOST_STEPS_PER_M`] m as integers, so a ghost replays
//! the same on every machine. The bytes are magic `MCGH`, the version, the challenge id, course
//! hash, tick rate, slot and frame count, then per frame and axis the residual against a linear
//! prediction from the two frames before (the first frame against zero, the second against the
//! first) as zigzag LEB128, then, in version 2, where it was put somewhere else on the way (a
//! count, and for each the frame before which and the place, as `u32` and three `i64`), then the
//! blake3 of the body. A ghost that was never moved is written as version 1. A racer moving smoothly costs about a
//! byte an axis a tick.

use euc_math::{DVec3, WorldPos};

use super::{ChallengeId, V3};
use crate::quest::QuestKey;
use crate::NarrativeError;

/// The newest ghost format this build reads and writes: 2 has moves (GAME-74), and a ghost without
/// any is written as 1.
pub const GHOST_VERSION: u16 = 2;
const VERSION_WITHOUT_MOVES: u16 = 1;
/// Grid steps in a metre: positions are kept to 1/1024 m.
pub const GHOST_STEPS_PER_M: i64 = 1024;
/// The most frames one ghost holds: over 19 hours at 60 Hz. A recording stops growing there.
pub const MAX_GHOST_FRAMES: usize = 1 << 22;
const MAGIC: &[u8; 4] = b"MCGH";
/// Positions are clamped to ±2^53 steps (about 8.8e12 m), so every step converts to `f64`
/// exactly and residuals never overflow.
const LIMIT: f64 = (1u64 << 53) as f64;

/// `p` on the ghost grid.
pub(crate) fn snap(p: V3) -> [i64; 3] {
    p.map(|v| (v * GHOST_STEPS_PER_M as f64).round().clamp(-LIMIT, LIMIT) as i64)
}

/// A grid point as a position.
pub(crate) fn unsnap(q: [i64; 3]) -> V3 {
    q.map(|v| v as f64 / GHOST_STEPS_PER_M as f64)
}

/// One racer's run, frame by frame from the run's first tick (the countdown in).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ghost {
    challenge: ChallengeId,
    course_hash: [u8; 32],
    tick_hz: u32,
    slot: u16,
    frames: Vec<[i64; 3]>,
    moves: Vec<GhostMove>,
}

/// The racer was put at `to` before `frame`: that frame's segment starts there. In a ghost they
/// go up by frame, at most one a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GhostMove {
    pub frame: u32,
    pub to: [i64; 3],
}

fn bad(message: &str) -> NarrativeError {
    NarrativeError::Invalid(format!("ghost: {message}"))
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// The prediction for frame `i` from the frames before it.
fn predict(frames: &[[i64; 3]], i: usize, axis: usize) -> i64 {
    match i {
        0 => 0,
        1 => frames[0][axis],
        _ => frames[i - 1][axis]
            .wrapping_mul(2)
            .wrapping_sub(frames[i - 2][axis]),
    }
}

impl Ghost {
    pub(crate) fn new(
        challenge: ChallengeId,
        course_hash: [u8; 32],
        tick_hz: u32,
        slot: u16,
        frames: Vec<[i64; 3]>,
        moves: Vec<GhostMove>,
    ) -> Result<Self, NarrativeError> {
        if frames.len() > MAX_GHOST_FRAMES {
            return Err(bad("too many frames"));
        }
        Ok(Self {
            challenge,
            course_hash,
            tick_hz,
            slot,
            frames,
            moves,
        })
    }

    pub fn challenge(&self) -> ChallengeId {
        self.challenge
    }

    pub fn course_hash(&self) -> [u8; 32] {
        self.course_hash
    }

    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    /// The slot it was recorded from.
    pub fn slot(&self) -> u16 {
        self.slot
    }

    /// The frames, on the grid.
    pub(crate) fn frame_list(&self) -> &[[i64; 3]] {
        &self.frames
    }

    pub(crate) fn move_list(&self) -> &[GhostMove] {
        &self.moves
    }

    /// Where the racer was put before `frame`, a recorded one, if it was.
    pub(crate) fn moved_before(&self, frame: u64) -> Option<V3> {
        let frame = u32::try_from(frame).ok()?;
        let at = self.moves.binary_search_by_key(&frame, |m| m.frame).ok()?;
        ((frame as usize) < self.frames.len()).then(|| unsnap(self.moves[at].to))
    }

    /// Frames recorded.
    pub fn frames(&self) -> usize {
        self.frames.len()
    }

    /// Where the racer was on `frame` (ticks since the run began); its last frame after the
    /// end. None for a ghost with no frames.
    pub fn position(&self, frame: u64) -> Option<WorldPos> {
        let last = self.frames.len().checked_sub(1)?;
        let i = usize::try_from(frame).map_or(last, |f| f.min(last));
        let [x, y, z] = unsnap(self.frames[i]);
        Some(WorldPos(DVec3::new(x, y, z)))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut body = Vec::with_capacity(48 + self.frames.len() * 3);
        body.extend_from_slice(&self.challenge.0 .0.to_le_bytes());
        body.extend_from_slice(&self.course_hash);
        body.extend_from_slice(&self.tick_hz.to_le_bytes());
        body.extend_from_slice(&self.slot.to_le_bytes());
        body.extend_from_slice(&(self.frames.len() as u32).to_le_bytes());
        for i in 0..self.frames.len() {
            for axis in 0..3 {
                let residual = self.frames[i][axis].wrapping_sub(predict(&self.frames, i, axis));
                put_varint(&mut body, zigzag(residual));
            }
        }
        let version = if self.moves.is_empty() {
            VERSION_WITHOUT_MOVES
        } else {
            body.extend_from_slice(&(self.moves.len() as u32).to_le_bytes());
            for m in &self.moves {
                body.extend_from_slice(&m.frame.to_le_bytes());
                for v in m.to {
                    body.extend_from_slice(&v.to_le_bytes());
                }
            }
            GHOST_VERSION
        };
        let mut out = Vec::with_capacity(body.len() + 38);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(blake3::hash(&body).as_bytes());
        out
    }

    /// Reads [`Self::to_bytes`]. Never panics.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NarrativeError> {
        if bytes.len() < 6 + 32 || &bytes[..4] != MAGIC {
            return Err(bad("not a ghost"));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version > GHOST_VERSION {
            return Err(NarrativeError::BadVersion(version));
        }
        let body = &bytes[6..bytes.len() - 32];
        if blake3::hash(body).as_bytes() != &bytes[bytes.len() - 32..] {
            return Err(bad("damaged"));
        }
        const HEADER: usize = 8 + 32 + 4 + 2 + 4;
        if body.len() < HEADER {
            return Err(bad("truncated"));
        }
        let u32_at =
            |at: usize| u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        let mut id = [0; 8];
        id.copy_from_slice(&body[..8]);
        let mut course_hash = [0; 32];
        course_hash.copy_from_slice(&body[8..40]);
        let tick_hz = u32_at(40);
        let slot = u16::from_le_bytes([body[44], body[45]]);
        let count = u32_at(46) as usize;
        let mut data = &body[HEADER..];
        // Every frame takes at least three bytes, so a damaged count never allocates.
        if tick_hz == 0 || count > MAX_GHOST_FRAMES || count > data.len() / 3 {
            return Err(bad("bad header"));
        }
        let mut varint = || -> Result<u64, NarrativeError> {
            let mut v = 0u64;
            for shift in (0..64).step_by(7) {
                let (&b, rest) = data.split_first().ok_or_else(|| bad("truncated"))?;
                data = rest;
                // The tenth byte holds the top bit only.
                if shift == 63 && b > 1 {
                    return Err(bad("varint too long"));
                }
                v |= u64::from(b & 0x7f) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err(bad("varint too long"))
        };
        let mut frames: Vec<[i64; 3]> = Vec::with_capacity(count);
        for i in 0..count {
            let mut q = [0; 3];
            for (axis, value) in q.iter_mut().enumerate() {
                let residual = unzigzag(varint()?);
                *value = predict(&frames, i, axis).wrapping_add(residual);
                if (*value as f64).abs() > LIMIT {
                    return Err(bad("position out of range"));
                }
            }
            frames.push(q);
        }
        let mut moves: Vec<GhostMove> = Vec::new();
        if version > VERSION_WITHOUT_MOVES {
            const MOVE: usize = 4 + 3 * 8;
            let (count, rest) = data.split_first_chunk().ok_or_else(|| bad("truncated"))?;
            let count = u32::from_le_bytes(*count) as usize;
            // One without a move is version 1.
            if count == 0 || rest.len() != count.saturating_mul(MOVE) {
                return Err(bad("bad moves"));
            }
            data = &[];
            for m in rest.as_chunks::<MOVE>().0 {
                let mut four = [0; 4];
                four.copy_from_slice(&m[..4]);
                let frame = u32::from_le_bytes(four);
                let mut to = [0; 3];
                for (value, bytes) in to.iter_mut().zip(m[4..].as_chunks().0) {
                    *value = i64::from_le_bytes(*bytes);
                }
                let late = frame as usize > frames.len();
                let far = to.iter().any(|v| (*v as f64).abs() > LIMIT);
                if late || far || moves.last().is_some_and(|last| last.frame >= frame) {
                    return Err(bad("bad moves"));
                }
                moves.push(GhostMove { frame, to });
            }
        }
        if !data.is_empty() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self {
            challenge: ChallengeId(QuestKey(u64::from_le_bytes(id))),
            course_hash,
            tick_hz,
            slot,
            frames,
            moves,
        })
    }
}
