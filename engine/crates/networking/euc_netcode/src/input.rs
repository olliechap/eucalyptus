//! The client's input history and sender, and the input message codec (NETC-02).
//!
//! The message (`euc.netcode.input` v1) is newest first: a 4-bit count, the newest frame with
//! its tick sent whole (`InputFrame::write` against no frame), then each older frame delta-coded
//! against the newer one before it (a negative zig-zag tick delta); then zero padding to a byte.
//! Newest first lets the server stop decoding at the first frame it no longer needs, since the
//! older copies are usually ones it already holds. There is no baseline from earlier packets: on
//! an unreliable channel each message decodes on its own, so a lost packet costs only itself. A
//! reader refuses ticks that do not decrease, more than 7 trailing bits or any set padding bit.
//! The sender writes at most [`MAX_SENT_FRAMES`]; the reader accepts up to `MAX_REDUNDANT_FRAMES`
//! (15).

use euc_input::{InputFrame, InputSchema, MAX_REDUNDANT_FRAMES};
use euc_transport::{BitReader, BitWriter, TransportStats};

use crate::{NetcodeError, MAX_WIRE_TICK};

/// The most frames one message carries from this sender (`netcode.input_redundancy`'s top).
pub const MAX_SENT_FRAMES: usize = 12;
/// Room for the most a message can hold: 15 frames of the largest legal schema with every field
/// at its widest is about 860 bytes.
pub const MAX_INPUT_MESSAGE_BYTES: usize = 1200;

/// The client's frames by tick, kept until acked and after that while the ring has room
/// (NETC-03 re-simulates from them). A ring of a fixed capacity, at least
/// `max_lead_ticks + 32 + 15` (the lead, the longest rewind window and the redundancy).
#[derive(Clone, Debug)]
pub struct InputHistory {
    slots: Vec<Option<InputFrame>>,
    newest: Option<u64>,
    acked: Option<u64>,
}

impl InputHistory {
    /// A ring of `capacity` frames, at least [`MAX_SENT_FRAMES`].
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: vec![None; capacity.max(MAX_SENT_FRAMES)],
            newest: None,
            acked: None,
        }
    }

    fn slot(&self, tick: u64) -> usize {
        (tick % self.slots.len() as u64) as usize
    }

    /// Stores a frame under its own tick, which must be above the newest (a `Resync` may skip
    /// ticks; a `Hold` pushes nothing) and below `MAX_WIRE_TICK`.
    pub fn push(&mut self, frame: InputFrame) -> Result<(), NetcodeError> {
        if let Some(newest) = self.newest
            && frame.tick <= newest
        {
            return Err(NetcodeError::StaleInput {
                newest,
                got: frame.tick,
            });
        }
        if frame.tick >= MAX_WIRE_TICK {
            return Err(NetcodeError::EncodeInput(
                "a frame tick past 2^53".to_string(),
            ));
        }
        self.newest = Some(frame.tick);
        let slot = self.slot(frame.tick);
        self.slots[slot] = Some(frame);
        Ok(())
    }

    /// The frame for `tick`, if the ring still holds it.
    pub fn get(&self, tick: u64) -> Option<&InputFrame> {
        self.slots[self.slot(tick)]
            .as_ref()
            .filter(|frame| frame.tick == tick)
    }

    /// The frames held for `from..=to_inclusive`, oldest first, skipping ticks with none.
    pub fn range(&self, from: u64, to_inclusive: u64) -> impl Iterator<Item = &InputFrame> {
        // Only ticks the ring can still hold, so a wide range costs at most the ring.
        let oldest_held = self
            .newest
            .map_or(u64::MAX, |n| n.saturating_sub(self.slots.len() as u64 - 1));
        let from = from.max(oldest_held);
        let to = to_inclusive.min(self.newest.unwrap_or(0));
        (from..=to).filter_map(move |tick| self.get(tick))
    }

    /// From the timing report's `last_input_tick_applied`. Never moves back.
    pub fn ack_through(&mut self, tick: u64) {
        self.acked = Some(self.acked.map_or(tick, |acked| acked.max(tick)));
    }

    pub fn newest_tick(&self) -> Option<u64> {
        self.newest
    }

    pub fn acked_through(&self) -> Option<u64> {
        self.acked
    }
}

/// Picks how many frames each message repeats and writes the messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputSender {
    base_redundancy: u8,
}

impl InputSender {
    /// `base_redundancy` is `netcode.input_redundancy`, clamped to 1 to 12.
    pub fn new(base_redundancy: u8) -> Self {
        Self {
            base_redundancy: base_redundancy.clamp(1, MAX_SENT_FRAMES as u8),
        }
    }

    /// `clamp(base + ceil(loss × 20), base, 12)`, from this connection's upstream loss over the
    /// last 5 s (transport's `loss_ratio`). A non-finite or negative loss counts as 0.
    pub fn redundancy(&self, stats: &TransportStats) -> usize {
        let loss = if stats.loss_ratio.is_finite() && stats.loss_ratio > 0.0 {
            stats.loss_ratio.min(1.0)
        } else {
            0.0
        };
        let base = usize::from(self.base_redundancy);
        // In f32, the ratio's own precision, so 5% gives exactly 1 extra frame.
        (base + (loss * 20.0).ceil() as usize).clamp(base, MAX_SENT_FRAMES)
    }

    /// Appends one message: the frames above the acked tick, oldest first and newest last, at
    /// most [`Self::redundancy`] of them, and always the newest. Returns how many frames it
    /// wrote; with an empty history it writes nothing and returns 0.
    pub fn encode(
        &self,
        history: &InputHistory,
        stats: &TransportStats,
        schema: &InputSchema,
        out: &mut Vec<u8>,
    ) -> Result<usize, NetcodeError> {
        let Some(newest) = history.newest_tick() else {
            return Ok(0);
        };
        let count = self.redundancy(stats);
        let from = history
            .acked_through()
            .map_or(0, |acked| acked.saturating_add(1));
        let lowest = newest.saturating_sub(count as u64 - 1).max(from);
        let mut frames: Vec<InputFrame> = history.range(lowest, newest).cloned().collect();
        if frames.is_empty() {
            // Everything is acked: resend the newest, so the server still gets a margin.
            frames.extend(history.get(newest).cloned());
        }
        // A range can hold more than `count` frames only if ticks were skipped; keep the newest.
        if frames.len() > count {
            frames.drain(..frames.len() - count);
        }
        write_message(&frames, schema, out)?;
        Ok(frames.len())
    }
}

/// Writes one `euc.netcode.input` v1 message from 1 to 15 frames given oldest first with
/// increasing ticks: the count, then the newest frame whole, then each older frame delta-coded
/// against the newer one before it.
pub(crate) fn write_message(
    frames: &[InputFrame],
    schema: &InputSchema,
    out: &mut Vec<u8>,
) -> Result<(), NetcodeError> {
    if frames.is_empty() || frames.len() > MAX_REDUNDANT_FRAMES {
        return Err(NetcodeError::EncodeInput(format!(
            "{} frames; send 1 to {MAX_REDUNDANT_FRAMES}",
            frames.len()
        )));
    }
    if frames.windows(2).any(|pair| pair[1].tick <= pair[0].tick) {
        return Err(NetcodeError::EncodeInput(
            "frame ticks must increase".to_string(),
        ));
    }
    let mut buf = [0u8; MAX_INPUT_MESSAGE_BYTES];
    let mut w = BitWriter::new(&mut buf);
    let encode = |e: euc_input::InputError| NetcodeError::EncodeInput(e.to_string());
    w.write_bits(frames.len() as u64, 4)
        .map_err(|_| NetcodeError::EncodeInput("message too long".to_string()))?;
    let mut newer: Option<&InputFrame> = None;
    for frame in frames.iter().rev() {
        frame.write(newer, &mut w, schema).map_err(encode)?;
        newer = Some(frame);
    }
    let used = w.finish();
    out.extend_from_slice(&buf[..used]);
    Ok(())
}

/// What [`read_message`]'s visitor wants next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Visit {
    Continue,
    Stop,
}

/// Decodes a message newest frame first, handing each frame to `visit` until it says stop.
/// Refuses (and has handed over nothing past the fault) a zero count, a frame
/// `InputFrame::read` refuses, a tick not below the frame before, and, when every frame was
/// read, more than 7 trailing bits or a set padding bit. Never panics.
pub(crate) fn read_message(
    bytes: &[u8],
    schema: &InputSchema,
    mut visit: impl FnMut(&InputFrame) -> Visit,
) -> Result<(), NetcodeError> {
    let mut r = BitReader::new(bytes);
    let count = r
        .read_bits(4)
        .map_err(|_| NetcodeError::MalformedInput("truncated"))?;
    if count == 0 {
        return Err(NetcodeError::MalformedInput("no frames"));
    }
    let mut newer: Option<InputFrame> = None;
    for _ in 0..count {
        let frame = InputFrame::read(newer.as_ref(), &mut r, schema)
            .map_err(|_| NetcodeError::MalformedInput("a malformed frame"))?;
        // Each older frame's delta is negative; a wrap past zero reads as a higher tick.
        if newer.as_ref().is_some_and(|n| frame.tick >= n.tick) {
            return Err(NetcodeError::MalformedInput("frame ticks do not decrease"));
        }
        if visit(&frame) == Visit::Stop {
            return Ok(());
        }
        newer = Some(frame);
    }
    let left = r.bits_remaining();
    if left >= 8 {
        return Err(NetcodeError::MalformedInput("bytes after the frames"));
    }
    if left > 0
        && r.read_bits(left as u32)
            .map_err(|_| NetcodeError::MalformedInput("truncated"))?
            != 0
    {
        return Err(NetcodeError::MalformedInput("a set padding bit"));
    }
    Ok(())
}

/// Decodes one whole `euc.netcode.input` v1 message, returning its frames oldest first.
/// Refuses a zero count, any frame `InputFrame::read` refuses, ticks that do not decrease from
/// the newest, more than 7 trailing bits and a set padding bit. Never panics.
pub fn decode_input_message(
    bytes: &[u8],
    schema: &InputSchema,
) -> Result<Vec<InputFrame>, NetcodeError> {
    let mut frames = Vec::with_capacity(MAX_REDUNDANT_FRAMES);
    read_message(bytes, schema, |frame| {
        frames.push(frame.clone());
        Visit::Continue
    })?;
    frames.reverse();
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> InputSchema {
        InputSchema::new(&["fire", "jump"], &[("move_x", 8)]).unwrap()
    }

    fn frame(tick: u64) -> InputFrame {
        let mut f = InputFrame::new(tick, 1);
        f.axes[0] = (tick % 7) as f32 / 7.0;
        f.quantized(&schema())
    }

    #[test]
    fn history_refuses_old_ticks_and_keeps_skips() {
        let mut h = InputHistory::new(16);
        h.push(frame(10)).unwrap();
        assert!(matches!(
            h.push(frame(10)),
            Err(NetcodeError::StaleInput {
                newest: 10,
                got: 10
            })
        ));
        h.push(frame(14)).unwrap();
        assert!(h.get(12).is_none());
        let ticks: Vec<u64> = h.range(0, 100).map(|f| f.tick).collect();
        assert_eq!(ticks, vec![10, 14]);
    }

    #[test]
    fn padding_is_checked() {
        let mut out = Vec::new();
        write_message(&[frame(5), frame(6)], &schema(), &mut out).unwrap();
        assert_eq!(decode_input_message(&out, &schema()).unwrap().len(), 2);
        let mut extra = out.clone();
        extra.push(0);
        assert_eq!(
            decode_input_message(&extra, &schema()),
            Err(NetcodeError::MalformedInput("bytes after the frames"))
        );
    }
}
