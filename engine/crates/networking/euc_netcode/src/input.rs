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
/// at its widest is about 925 bytes, with the widest aim-assist net ids (ACHT-21).
pub const MAX_INPUT_MESSAGE_BYTES: usize = 1200;
/// The most bytes a message is sent with (NETC-55): what one unreliable datagram carries at the
/// lowest `net.mtu_floor` (1000), so every connection can send it. Since every carried frame
/// keeps its claims, the widest schema with full claims on twelve frames can pass it; the byte
/// guard then gives up the oldest frames' claims first, counted.
pub const MAX_INPUT_SEND_BYTES: usize =
    1000 - euc_transport::wire::PACKET_OVERHEAD - euc_transport::wire::MAX_BLOCK_HEADER;
/// How many of a message's newest frames carry their hit claims: every frame a message can hold
/// (NETC-55), so a claim rides as many messages as its frame and has its frame's redundancy. A
/// frame's place in its message is always below this, so no frame a message carries goes
/// without its claims; only the byte guard (the oldest frames' claims first, counted) gives them
/// up. Before NETC-55 it was 3, and a frame deep in a message after three lost ones arrived in
/// time without its claim.
pub const CLAIM_REDUNDANCY: usize = MAX_REDUNDANT_FRAMES;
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
    /// The schema's tap buttons (NETC-33): each pushed frame's tap counts are set from the
    /// frame before it.
    taps: u64,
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
            taps: 0,
        }
    }

    /// Counts the presses of the schema's tap buttons ([`InputSchema::tap_mask`]) into every
    /// frame pushed from now on (NETC-33), so the server can apply a press it ran on a
    /// synthesised frame.
    pub fn set_tap_buttons(&mut self, taps: u64) {
        self.taps = taps;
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
        mut frame: InputFrame,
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
        if self.taps != 0 {
            let prev = self.newest.and_then(|n| self.get(n));
            frame.count_taps(prev, self.taps);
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

    /// The oldest tick the ring can still hold (`u64::MAX` while it is empty).
    fn oldest_held(&self) -> u64 {
        self.newest
            .map_or(u64::MAX, |n| n.saturating_sub(self.slots.len() as u64 - 1))
    }

    /// The frames held for `from..=to_inclusive`, oldest first, skipping ticks with none.
    pub fn range(&self, from: u64, to_inclusive: u64) -> impl Iterator<Item = &InputFrame> {
        // Only ticks the ring can still hold, so a wide range costs at most the ring.
        let from = from.max(self.oldest_held());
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
        self.encode_since(history, stats, schema, None, out)
            .map(|sent| sent.frames)
    }

    /// [`Self::encode`] after a paced gap (NETC-43): `last_sent` is the newest tick of the last
    /// message sent. Every frame after it that no message carried goes out now, up to
    /// [`MAX_SENT_FRAMES`] (the newest of them). Every frame the message carries keeps its
    /// claims (NETC-55). Claims that cannot go are counted: an unsent frame's
    /// older than the newest 12, and, when the message would pass
    /// [`MAX_INPUT_SEND_BYTES`], the oldest frames' first. With one new tick since the last
    /// send the message is byte for byte [`Self::encode`]'s.
    pub fn encode_since(
        &self,
        history: &InputHistory,
        stats: &TransportStats,
        schema: &InputSchema,
        last_sent: Option<u64>,
        out: &mut Vec<u8>,
    ) -> Result<SendOutcome, NetcodeError> {
        let Some(newest) = history.newest_tick() else {
            return Ok(SendOutcome::default());
        };
        let unsent = last_sent.map_or(0, |l| newest.saturating_sub(l));
        let count = self.redundancy(stats).max(
            usize::try_from(unsent)
                .unwrap_or(usize::MAX)
                .min(MAX_SENT_FRAMES),
        );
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
        let mut sent = SendOutcome::default();
        // Unsent frames older than the newest 12: already past for the server, their claims
        // dropped.
        // Only ticks the ring still holds: a resync can move the newest tick up to the wire's
        // range past the last send (#553 P5), and older ticks have no claims left.
        if let (Some(l), Some(first)) = (last_sent, frames.first()) {
            for tick in l.saturating_add(1).max(history.oldest_held())..first.tick {
                sent.claims_dropped += history.claims(tick).as_slice().len() as u32;
            }
        }
        // Every carried frame keeps its claims (NETC-55): a claim rides as many messages as its
        // frame. `write_within`'s byte guard is the only bound.
        let mut extras: Vec<FrameExtra> = frames
            .iter()
            .map(|f| FrameExtra {
                view_lag: history.view_lag(f.tick),
                claims: history.claims(f.tick),
            })
            .collect();
        sent.claims_dropped +=
            write_within(&frames, &mut extras, schema, out, MAX_INPUT_SEND_BYTES)?;
        sent.frames = frames.len();
        Ok(sent)
    }
}

/// Writes one message of at most `limit` bytes, checked before it goes: while it would be
/// longer, the oldest frame that still carries claims gives them up. Returns the claims given
/// up. Twelve frames of the widest legal schema with four claims each come to 1189 bytes, past
/// [`MAX_INPUT_SEND_BYTES`] (958), so for such a schema the oldest claims go first; a typical
/// schema's twelve frames with a claim each come to a fraction of it.
fn write_within(
    frames: &[InputFrame],
    extras: &mut [FrameExtra],
    schema: &InputSchema,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<u32, NetcodeError> {
    let mark = out.len();
    let mut dropped = 0;
    loop {
        match write_message(frames, extras, schema, out) {
            Ok(()) if out.len() - mark <= limit => return Ok(dropped),
            result => {
                out.truncate(mark);
                let Some(oldest) = extras.iter_mut().find(|e| !e.claims.is_empty()) else {
                    result?;
                    return Err(NetcodeError::EncodeInput("message too long".to_string()));
                };
                dropped += oldest.claims.as_slice().len() as u32;
                oldest.claims = FrameClaims::default();
            }
        }
    }
}

/// What one [`InputSender::encode_since`] wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SendOutcome {
    pub frames: usize,
    /// Claims that could not go (NETC-43): on unsent frames older than the newest
    /// [`MAX_SENT_FRAMES`], or given up to keep the message within its byte cap.
    pub claims_dropped: u32,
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

    /// A claim naming shot `shot` of slot 0 with a target, the widest a claim gets.
    fn claim(shot: u8) -> crate::claim::ShotClaim {
        crate::claim::ShotClaim {
            slot: 0,
            shot,
            target: euc_replication::NetEntity::new(1000 + u32::from(shot), 3),
            zone: 2,
            origin_cm: [-4000, 1620, 3000],
        }
    }

    fn claims(n: usize, first: u8) -> FrameClaims {
        let mut c = FrameClaims::default();
        for i in 0..n {
            c.push(claim(first.wrapping_add(i as u8)));
        }
        c
    }

    /// Each frame's tick and claimed shot bytes in a message, oldest first.
    fn carried(message: &[u8], schema: &InputSchema) -> Vec<(u64, Vec<u8>)> {
        let mut out = Vec::new();
        read_message(message, schema, |f, extra| {
            out.push((
                f.tick,
                extra.claims.as_slice().iter().map(|c| c.shot).collect(),
            ));
            Visit::Continue
        })
        .unwrap();
        out.reverse();
        out
    }

    /// NETC-43 (I2): with one new tick since the last send, the paced sender writes exactly the
    /// bytes the unpaced one does, claims and acks included.
    #[test]
    fn steady_state_messages_are_byte_identical() {
        let sender = InputSender::new(3);
        let mut h = InputHistory::new(64);
        let stats = TransportStats {
            loss_ratio: 0.01,
            ..TransportStats::default()
        };
        for tick in 100..160u64 {
            h.push_with_view(frame(tick), view_lag(tick, tick as f64 - 2.5))
                .unwrap();
            if tick % 6 == 0 {
                assert!(h.set_claims(tick, claims(1 + (tick % 4) as usize, tick as u8)));
            }
            if tick % 10 == 0 {
                h.ack_through(tick - 4);
            }
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let frames = sender.encode(&h, &stats, &schema(), &mut a).unwrap();
            let paced = sender
                .encode_since(&h, &stats, &schema(), Some(tick - 1), &mut b)
                .unwrap();
            assert_eq!(a, b, "tick {tick}");
            assert_eq!(
                paced,
                SendOutcome {
                    frames,
                    claims_dropped: 0
                }
            );
        }
    }

    /// NETC-43 (I2, I5): a backlog of 8 ticks goes in one message, every frame with its claims.
    #[test]
    fn a_backlog_goes_in_one_message_with_every_claim() {
        let sender = InputSender::new(3);
        let mut h = InputHistory::new(64);
        for tick in 1..=18u64 {
            h.push(frame(tick)).unwrap();
            assert!(h.set_claims(tick, claims(1, tick as u8)));
        }
        let mut out = Vec::new();
        let sent = sender
            .encode_since(
                &h,
                &TransportStats::default(),
                &schema(),
                Some(10),
                &mut out,
            )
            .unwrap();
        assert_eq!(sent.frames, 8);
        assert_eq!(sent.claims_dropped, 0);
        let want: Vec<(u64, Vec<u8>)> = (11..=18).map(|t| (t, vec![t as u8])).collect();
        assert_eq!(carried(&out, &schema()), want);
        // Unpaced, the sender's three frames, each with its claims.
        out.clear();
        sender
            .encode(&h, &TransportStats::default(), &schema(), &mut out)
            .unwrap();
        let unpaced = carried(&out, &schema());
        assert_eq!(unpaced.len(), 3);
        assert!(unpaced.iter().all(|(_, c)| !c.is_empty()));
    }

    /// NETC-55: at redundancy 6 every frame a message carries keeps its claims, the oldest
    /// included, so a claim is sent in as many messages as its frame.
    #[test]
    fn every_carried_frame_keeps_its_claims() {
        let sender = InputSender::new(6);
        let mut h = InputHistory::new(64);
        let mut sent_with = std::collections::BTreeMap::<u64, usize>::new();
        for tick in 1..=20u64 {
            h.push(frame(tick)).unwrap();
            assert!(h.set_claims(tick, claims(1, tick as u8)));
            let mut out = Vec::new();
            let sent = sender
                .encode_since(
                    &h,
                    &TransportStats::default(),
                    &schema(),
                    Some(tick - 1),
                    &mut out,
                )
                .unwrap();
            assert_eq!(sent.claims_dropped, 0);
            let kept = carried(&out, &schema());
            assert_eq!(kept.len(), tick.min(6) as usize);
            for (t, c) in kept {
                assert_eq!(c, vec![t as u8], "tick {t} in the message for {tick}");
                *sent_with.entry(t).or_default() += 1;
            }
        }
        // Every tick with five newer ones rode six messages with its claim.
        assert!((1..=15).all(|t| sent_with[&t] == 6), "{sent_with:?}");
    }

    /// NETC-43 (I6): after a 20-tick stall the newest 12 frames go, and the 8 older unsent
    /// frames' claims are counted as dropped.
    #[test]
    fn a_long_stall_sends_the_newest_twelve() {
        let sender = InputSender::new(3);
        let mut h = InputHistory::new(64);
        for tick in 1..=30u64 {
            h.push(frame(tick)).unwrap();
            assert!(h.set_claims(tick, claims(1, tick as u8)));
        }
        let mut out = Vec::new();
        let sent = sender
            .encode_since(
                &h,
                &TransportStats::default(),
                &schema(),
                Some(10),
                &mut out,
            )
            .unwrap();
        assert_eq!(sent.frames, MAX_SENT_FRAMES);
        assert_eq!(sent.claims_dropped, 8, "ticks 11 to 18");
        let ticks: Vec<u64> = carried(&out, &schema()).iter().map(|(t, _)| *t).collect();
        assert_eq!(ticks, (19..=30).collect::<Vec<u64>>());
    }

    /// #553 P5: a resync can put the newest tick up to the wire's range past the last send; the
    /// dropped-claim count looks only at ticks the ring holds, so the send returns at once.
    #[test]
    fn a_resync_far_past_the_last_send_does_not_spin() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sender = InputSender::new(3);
            let mut h = InputHistory::new(64);
            let newest = crate::MAX_WIRE_TICK - 1;
            for tick in newest - 29..=newest {
                h.push(frame(tick)).unwrap();
                assert!(h.set_claims(tick, claims(1, tick as u8)));
            }
            let mut out = Vec::new();
            let sent = sender
                .encode_since(&h, &TransportStats::default(), &schema(), Some(0), &mut out)
                .unwrap();
            let _ = tx.send((sent.frames, sent.claims_dropped));
        });
        let (frames, dropped) = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the send did not return: it walked every tick since the last send");
        assert_eq!(frames, MAX_SENT_FRAMES);
        assert_eq!(dropped, 18, "the held ticks below the newest 12");
    }

    /// The widest schema: 64 buttons, 16 axes of 16 bits.
    fn wide_schema() -> InputSchema {
        let names: Vec<String> = (0..64).map(|i| format!("b{i}")).collect();
        let buttons: Vec<&str> = names.iter().map(String::as_str).collect();
        let axis_names: Vec<String> = (0..16).map(|i| format!("a{i}")).collect();
        let axes: Vec<(&str, u8)> = axis_names.iter().map(|n| (n.as_str(), 16)).collect();
        InputSchema::new(&buttons, &axes).unwrap()
    }

    /// A frame with every field changed from the frame before it.
    fn wide_frame(tick: u64, schema: &InputSchema) -> InputFrame {
        let mut f = InputFrame::new(tick, 16);
        f.buttons = if tick.is_multiple_of(2) {
            0xAAAA_AAAA_AAAA_AAAA
        } else {
            0x5555_5555_5555_5555
        };
        let s = if tick.is_multiple_of(2) { 1.0 } else { -1.0 };
        for (i, a) in f.axes.iter_mut().enumerate() {
            *a = s * (0.97 - i as f32 * 0.013);
        }
        f.view.yaw = s * 2.9;
        f.view.pitch = s * 1.3;
        f.aim_assist.yaw = s * 0.01;
        f.aim_assist.pitch = -s * 0.01;
        f.aim_assist.target = Some((tick % 7) as u32);
        f.quantized(schema)
    }

    /// NETC-43 (I6), NETC-55: 12 frames of the widest schema, each with 4 claims, fit the
    /// message buffer but not the send limit, so the oldest give up their claims first, counted;
    /// and the same under a tighter limit.
    #[test]
    fn the_byte_cap_drops_the_oldest_claims_first() {
        let schema = wide_schema();
        let sender = InputSender::new(3);
        let mut h = InputHistory::new(64);
        for tick in 1..=12u64 {
            h.push_with_view(wide_frame(tick, &schema), Some(MAX_VIEW_LAG))
                .unwrap();
            assert!(h.set_claims(tick, claims(4, (tick * 4) as u8)));
        }
        let mut whole = Vec::new();
        let frames = h.range(1, 12).cloned().collect::<Vec<_>>();
        let extras: Vec<FrameExtra> = (1..=12)
            .map(|t| FrameExtra {
                view_lag: h.view_lag(t),
                claims: h.claims(t),
            })
            .collect();
        write_message(&frames, &extras, &schema, &mut whole).unwrap();
        // The widest case fits the message buffer, but not the send limit at the lowest MTU
        // floor (NETC-55): the oldest frames give up their claims first, counted.
        assert!(whole.len() <= MAX_INPUT_MESSAGE_BYTES, "{}", whole.len());
        assert!(whole.len() > MAX_INPUT_SEND_BYTES, "{}", whole.len());
        let mut out = Vec::new();
        let sent = sender
            .encode_since(&h, &TransportStats::default(), &schema, Some(0), &mut out)
            .unwrap();
        assert!(out.len() <= MAX_INPUT_SEND_BYTES, "{}", out.len());
        assert_eq!(sent.frames, 12);
        assert!(
            sent.claims_dropped > 0 && sent.claims_dropped.is_multiple_of(4),
            "{sent:?}"
        );
        let kept = carried(&out, &schema);
        let gave_up = (sent.claims_dropped / 4) as usize;
        for (i, (_, c)) in kept.iter().enumerate() {
            assert_eq!(c.is_empty(), i < gave_up, "{kept:?}");
        }
        // The depth that keeps a recovered frame's claim (reviews/p4-batch957-965-security.md,
        // C2.1): a frame reaches the server in time only while its tick is within the input
        // buffer's target, at most MAX_TARGET_TICKS, so at the widest schema the newest
        // ceil(MAX_TARGET_TICKS) + 1 frames must keep their claims under the send limit. A wider
        // schema or a lower limit that breaks this brings back NETC-55's lost claims.
        let need = crate::buffer::MAX_TARGET_TICKS.ceil() as usize + 1;
        let with_claims = kept.iter().filter(|(_, c)| !c.is_empty()).count();
        assert!(
            with_claims >= need,
            "{with_claims} of 12 frames keep their claims at the send limit; need {need}"
        );
        // Under a tighter limit, the oldest frames give up their claims first, counted.
        let limit = whole.len() - 100;
        let mut extras = extras;
        let mut out = Vec::new();
        let dropped = write_within(&frames, &mut extras, &schema, &mut out, limit).unwrap();
        assert!(out.len() <= limit, "{}", out.len());
        assert!(dropped > 0 && dropped.is_multiple_of(4), "{dropped}");
        let kept = carried(&out, &schema);
        let gave_up = (dropped / 4) as usize;
        for (i, (_, c)) in kept.iter().enumerate() {
            assert_eq!(c.is_empty(), i < gave_up, "{kept:?}");
        }
    }
}
