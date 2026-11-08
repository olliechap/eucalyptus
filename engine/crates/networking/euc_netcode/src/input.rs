//! The client's input history and sender, and the input message codec (NETC-02, NETC-06).
//!
//! The message (`euc.netcode.input` v3) is newest first: a 4-bit count, the newest frame with
//! its tick sent whole (`InputFrame::write` against no frame), then each older frame delta-coded
//! against the newer one before it (a negative zig-zag tick delta); then zero padding to a byte.
//! Each frame is followed by its view lag (v2): a presence bit, then a varuint of how far the
//! frame's tick is ahead of the server tick the client was drawing, in 1/16 ticks, at most
//! [`MAX_VIEW_LAG`]. The server rewinds a shot's targets to that view time (NETC-06). Then the
//! frame's hit claims (v3, [`crate::claim`]).
//! Newest first lets the server stop decoding at the first frame it no longer needs, since the
//! older copies are usually ones it already holds. There is no baseline from earlier packets: on
//! an unreliable channel each message decodes on its own, so a lost packet costs only itself. A
//! reader refuses ticks that do not decrease, more than 7 trailing bits or any set padding bit.
//! The sender writes at most [`MAX_SENT_FRAMES`]; the reader accepts up to `MAX_REDUNDANT_FRAMES`
//! (15).

use euc_input::{InputFrame, InputSchema, MAX_REDUNDANT_FRAMES};
use euc_transport::{BitReader, BitWriter, TransportStats};

use crate::claim::FrameClaims;
use crate::{NetcodeError, MAX_WIRE_TICK};

/// The most frames one message carries from this sender (`netcode.input_redundancy`'s top).
pub const MAX_SENT_FRAMES: usize = 12;
/// Room for the most a message can hold: 15 frames of the largest legal schema with every field
/// at its widest is about 860 bytes.
pub const MAX_INPUT_MESSAGE_BYTES: usize = 1200;
/// How many of a message's newest frames carry their hit claims: a claim is sent in this many
/// messages in a row (the input's own redundancy, capped).
pub const CLAIM_REDUNDANCY: usize = 3;
/// View lags are in 1/16 ticks.
pub const VIEW_LAG_STEPS_PER_TICK: u32 = 16;
/// The largest view lag a message carries: 256 ticks, past any rewind window. A reader refuses
/// a larger one.
pub const MAX_VIEW_LAG: u16 = 4096;

/// The view lag in 1/16 ticks for a frame at `tick` drawn at server tick `view` (fractional):
/// rounded, 0 for a view at or after the frame, at most [`MAX_VIEW_LAG`]; `None` for a view
/// that is not finite.
pub fn view_lag(tick: u64, view: f64) -> Option<u16> {
    if !view.is_finite() {
        return None;
    }
    let lag = ((tick as f64 - view) * f64::from(VIEW_LAG_STEPS_PER_TICK)).round();
    Some(lag.clamp(0.0, f64::from(MAX_VIEW_LAG)) as u16)
}

/// The client's frames by tick, kept until acked and after that while the ring has room
/// (NETC-03 re-simulates from them). A ring of a fixed capacity, at least
/// `max_lead_ticks + 32 + 15` (the lead, the longest rewind window and the redundancy).
#[derive(Clone, Debug)]
pub struct InputHistory {
    slots: Vec<Option<InputFrame>>,
    /// Each slot's view lag (in 1/16 ticks) and hit claims, beside its frame.
    views: Vec<Option<u16>>,
    claims: Vec<FrameClaims>,
    newest: Option<u64>,
    acked: Option<u64>,
}

impl InputHistory {
    /// A ring of `capacity` frames, at least [`MAX_SENT_FRAMES`].
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: vec![None; capacity.max(MAX_SENT_FRAMES)],
            views: vec![None; capacity.max(MAX_SENT_FRAMES)],
            claims: vec![FrameClaims::default(); capacity.max(MAX_SENT_FRAMES)],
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
        self.push_with_view(frame, None)
    }

    /// [`Self::push`], with the frame's view lag ([`view_lag`]) sent beside it.
    pub fn push_with_view(
        &mut self,
        frame: InputFrame,
        view_lag: Option<u16>,
    ) -> Result<(), NetcodeError> {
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
        self.views[slot] = view_lag.map(|v| v.min(MAX_VIEW_LAG));
        self.claims[slot] = FrameClaims::default();
        Ok(())
    }

    /// The frame for `tick`, if the ring still holds it.
    pub fn get(&self, tick: u64) -> Option<&InputFrame> {
        self.slots[self.slot(tick)]
            .as_ref()
            .filter(|frame| frame.tick == tick)
    }

    /// The view lag stored with the frame for `tick`, if the ring holds it and it had one.
    pub fn view_lag(&self, tick: u64) -> Option<u16> {
        self.get(tick)?;
        self.views[self.slot(tick)]
    }

    /// Sets the hit claims sent with the frame for `tick`; false when the ring no longer holds
    /// it.
    pub fn set_claims(&mut self, tick: u64, claims: FrameClaims) -> bool {
        if self.get(tick).is_none() {
            return false;
        }
        let slot = self.slot(tick);
        self.claims[slot] = claims;
        true
    }

    /// The hit claims stored with the frame for `tick`.
    pub fn claims(&self, tick: u64) -> FrameClaims {
        match self.get(tick) {
            Some(_) => self.claims[self.slot(tick)],
            None => FrameClaims::default(),
        }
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
        // Claims ride only on the newest few frames, so a message of every frame's claims still
        // fits the MTU floor.
        let with_claims = frames.len().saturating_sub(CLAIM_REDUNDANCY);
        let extras: Vec<FrameExtra> = frames
            .iter()
            .enumerate()
            .map(|(i, f)| FrameExtra {
                view_lag: history.view_lag(f.tick),
                claims: if i >= with_claims {
                    history.claims(f.tick)
                } else {
                    FrameClaims::default()
                },
            })
            .collect();
        write_message(&frames, &extras, schema, out)?;
        Ok(frames.len())
    }
}

/// What a frame carries beside itself: its view lag and hit claims.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameExtra {
    pub view_lag: Option<u16>,
    pub claims: FrameClaims,
}

/// Writes one `euc.netcode.input` v3 message from 1 to 15 frames given oldest first with
/// increasing ticks: the count, then the newest frame whole, then each older frame delta-coded
/// against the newer one before it, each with its view lag and claims from `extras` (beside
/// `frames`; a missing entry sends none).
pub(crate) fn write_message(
    frames: &[InputFrame],
    extras: &[FrameExtra],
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
    let long = |_| NetcodeError::EncodeInput("message too long".to_string());
    let mut newer: Option<&InputFrame> = None;
    for (i, frame) in frames.iter().enumerate().rev() {
        frame.write(newer, &mut w, schema).map_err(encode)?;
        let extra = extras.get(i).copied().unwrap_or_default();
        match extra.view_lag {
            Some(lag) => {
                w.write_bool(true).map_err(long)?;
                w.write_varuint(u64::from(lag.min(MAX_VIEW_LAG)))
                    .map_err(long)?;
            }
            None => w.write_bool(false).map_err(long)?,
        }
        extra.claims.write(&mut w).map_err(long)?;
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

/// Decodes a message newest frame first, handing each frame and its view lag to `visit` until
/// it says stop. Refuses (and has handed over nothing past the fault) a zero count, a frame
/// `InputFrame::read` refuses, a tick not below the frame before, a view lag past
/// [`MAX_VIEW_LAG`], and, when every frame was read, more than 7 trailing bits or a set padding
/// bit. Never panics.
pub(crate) fn read_message(
    bytes: &[u8],
    schema: &InputSchema,
    mut visit: impl FnMut(&InputFrame, &FrameExtra) -> Visit,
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
        let truncated = |_| NetcodeError::MalformedInput("truncated");
        let view = if r.read_bool().map_err(truncated)? {
            let lag = r.read_varuint().map_err(truncated)?;
            if lag > u64::from(MAX_VIEW_LAG) {
                return Err(NetcodeError::MalformedInput("a view lag past the bound"));
            }
            Some(lag as u16)
        } else {
            None
        };
        let claims = FrameClaims::read(&mut r).map_err(NetcodeError::MalformedInput)?;
        let extra = FrameExtra {
            view_lag: view,
            claims,
        };
        if visit(&frame, &extra) == Visit::Stop {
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

/// Decodes one whole `euc.netcode.input` v3 message, returning its frames oldest first.
/// Refuses a zero count, any frame `InputFrame::read` refuses, ticks that do not decrease from
/// the newest, a view lag past [`MAX_VIEW_LAG`], more than 7 trailing bits and a set padding
/// bit. Never panics.
pub fn decode_input_message(
    bytes: &[u8],
    schema: &InputSchema,
) -> Result<Vec<InputFrame>, NetcodeError> {
    Ok(decode_input_message_with_views(bytes, schema)?
        .into_iter()
        .map(|(frame, _)| frame)
        .collect())
}

/// [`decode_input_message`], with each frame's view lag and claims.
pub fn decode_input_message_with_views(
    bytes: &[u8],
    schema: &InputSchema,
) -> Result<Vec<(InputFrame, FrameExtra)>, NetcodeError> {
    let mut frames = Vec::with_capacity(MAX_REDUNDANT_FRAMES);
    read_message(bytes, schema, |frame, extra| {
        frames.push((frame.clone(), *extra));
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
        write_message(&[frame(5), frame(6)], &[], &schema(), &mut out).unwrap();
        assert_eq!(decode_input_message(&out, &schema()).unwrap().len(), 2);
        let mut extra = out.clone();
        extra.push(0);
        assert_eq!(
            decode_input_message(&extra, &schema()),
            Err(NetcodeError::MalformedInput("bytes after the frames"))
        );
    }

    #[test]
    fn view_lags_round_trip_and_are_bounded() {
        let mut h = InputHistory::new(16);
        h.push_with_view(frame(20), view_lag(20, 12.5)).unwrap();
        h.push(frame(21)).unwrap();
        h.push_with_view(frame(22), view_lag(22, 30.0)).unwrap();
        assert_eq!(h.view_lag(20), Some(120));
        assert_eq!(h.view_lag(21), None);
        // A view after the frame is no lag; a huge one stops at the bound.
        assert_eq!(h.view_lag(22), Some(0));
        assert_eq!(view_lag(5000, 0.0), Some(MAX_VIEW_LAG));
        assert_eq!(view_lag(5, f64::NAN), None);
        let mut out = Vec::new();
        InputSender::new(6)
            .encode(&h, &TransportStats::default(), &schema(), &mut out)
            .unwrap();
        let back = decode_input_message_with_views(&out, &schema()).unwrap();
        let views: Vec<(u64, Option<u16>)> =
            back.iter().map(|(f, v)| (f.tick, v.view_lag)).collect();
        assert_eq!(views, vec![(20, Some(120)), (21, None), (22, Some(0))]);
        // A lag past the bound on the wire is refused.
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        w.write_bits(1, 4).unwrap();
        frame(9).write(None, &mut w, &schema()).unwrap();
        w.write_bool(true).unwrap();
        w.write_varuint(u64::from(MAX_VIEW_LAG) + 1).unwrap();
        w.write_bool(false).unwrap();
        let used = w.finish();
        assert_eq!(
            decode_input_message(&buf[..used], &schema()),
            Err(NetcodeError::MalformedInput("a view lag past the bound"))
        );
    }
}
