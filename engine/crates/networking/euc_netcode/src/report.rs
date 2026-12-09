//! The server's per-client timing report and its wire codec (NETC-01).
//!
//! The report rides in replication's opaque owner slot of each snapshot for that client. It is
//! bit-packed with the engine's [`BitWriter`] varints, then padded with zeros to a byte; a reader
//! refuses more than 7 trailing bits or any set padding bit, as replication's wire does. Layout,
//! in order:
//!
//! | Field | Encoding |
//! |---|---|
//! | `server_tick` | varuint, below [`MAX_WIRE_TICK`] |
//! | `server_tick − last_input_tick_applied` | varuint |
//! | margin present | 1 bit |
//! | the margin, if present | zig-zag varint of round(ticks × 16), ±64 ticks |
//! | the buffer target | varuint of round(ticks × 16), 0 to 7.9375 ticks |
//! | `inputs_late` | varuint, at most `u16::MAX` |
//! | `inputs_dropped` | varuint, at most `u16::MAX` |
//! | hit confirms (NETC-32) | 4 bits, 0 to [`MAX_HIT_CONFIRMS`] |
//! | each confirm: weapon slot | 3 bits |
//! | each confirm: low 8 bits of the fire event's first shot number | 8 bits |
//! | each confirm: pellets that hit | 6 bits, 0 to [`MAX_CONFIRM_HITS`] |
//! | each confirm, when it hit: the best zone | 3 bits (`HitZone` order) |
//! | `server_ticks_dropped` (NETC-54) | varuint, at most `u16::MAX` |
//!
//! The layout is versioned once per connection by the channel layout schema
//! [`TIMING_REPORT_SCHEMA_NAME`] at [`TIMING_REPORT_SCHEMA_VERSION`], not by a byte in the report.
//! Version 1 ended at `inputs_dropped`; 2 adds the hit confirms; 3 adds the server's dropped
//! ticks (NETC-54), so a client's clock sync takes a server catch-up's dropped ticks back out
//! of its lead at once.
//!
//! A hit confirm is all a shooter's hit marker needs, and no more (the NETC-32 ruling's leak
//! bound): which of its fire events it is, how many pellets hit, and the best zone they hit. It
//! names no target and no claim, and a miss, a rejection and a hit on a target the shooter may
//! not see all read as no hit.

use euc_transport::{BitError, BitReader, BitWriter, NetCodec};

use crate::NetcodeError;

/// The report's schema name in the channel layout (NETC-02 registers it beside `euc.input`).
pub const TIMING_REPORT_SCHEMA_NAME: &str = "euc.netcode.timing";
/// The schema's hash in the channel layout. Bump it on any change to the report's encoding, so a
/// build that reads another layout fails at connect with a layout mismatch. 2 (NETC-32): the
/// report carries hit confirms. 3 (NETC-54): it carries the server's dropped ticks.
pub const TIMING_REPORT_SCHEMA_VERSION: u64 = 3;
/// The most hit confirms one report carries: the server's ring of unacked confirms.
pub const MAX_HIT_CONFIRMS: usize = 8;
/// The most pellets a fire event hits: `euc_gameplay_weapons`'s `MAX_PELLET` (31) plus one.
pub const MAX_CONFIRM_HITS: u8 = 32;
/// The weapon slots a confirm names, 0 to 7 (as a hit claim's).
pub const MAX_CONFIRM_SLOT: u8 = 7;
/// The zones a confirm names, 0 to 7 (gameplay's `HitZone` order, as a hit claim's).
pub const MAX_CONFIRM_ZONE: u8 = 7;
const CONFIRM_COUNT_BITS: u32 = 4;
const CONFIRM_SLOT_BITS: u32 = 3;
const CONFIRM_SHOT_BITS: u32 = 8;
const CONFIRM_HITS_BITS: u32 = 6;
const CONFIRM_ZONE_BITS: u32 = 3;

/// The layout version this build writes and reads: [`TIMING_REPORT_SCHEMA_VERSION`], or 1 while
/// `test-net`'s `crate::faults::set_hit_confirms_off` is on.
pub fn timing_report_schema_version() -> u64 {
    if confirms_off() {
        1
    } else {
        TIMING_REPORT_SCHEMA_VERSION
    }
}

#[cfg(feature = "test-net")]
fn confirms_off() -> bool {
    crate::faults::hit_confirms_off()
}

#[cfg(not(feature = "test-net"))]
fn confirms_off() -> bool {
    false
}

/// The server's word on one of the shooter's fire events (NETC-32): one weapon's shots in one
/// tick, all their pellets. A hit counts only where the server's own trace dealt damage to a
/// target the shooter's client had in its replicated view at that tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HitConfirm {
    /// The weapon slot, 0 to 7.
    pub slot: u8,
    /// The low 8 bits of the fire event's first shot number (the weapon's `shot_seq`).
    pub shot: u8,
    /// The pellets that hit, 0 (no hit) to [`MAX_CONFIRM_HITS`].
    pub hits: u8,
    /// The best zone they hit (`HitZone` order; best by gameplay's rank); 0 when `hits` is 0.
    pub zone: u8,
}

impl HitConfirm {
    /// Whether it reads as a hit.
    pub fn hit(&self) -> bool {
        self.hits > 0
    }
}

/// A report's hit confirms, oldest first: at most [`MAX_HIT_CONFIRMS`], held inline.
#[derive(Clone, Copy, Debug, Default)]
pub struct HitConfirms {
    len: u8,
    items: [HitConfirm; MAX_HIT_CONFIRMS],
}

impl HitConfirms {
    /// No confirms.
    pub const NONE: Self = Self {
        len: 0,
        items: [HitConfirm {
            slot: 0,
            shot: 0,
            hits: 0,
            zone: 0,
        }; MAX_HIT_CONFIRMS],
    };

    /// Appends `c`; false, and nothing changes, when it holds [`MAX_HIT_CONFIRMS`] already.
    pub fn push(&mut self, c: HitConfirm) -> bool {
        let Some(slot) = self.items.get_mut(usize::from(self.len)) else {
            return false;
        };
        *slot = c;
        self.len += 1;
        true
    }

    pub fn as_slice(&self) -> &[HitConfirm] {
        &self.items[..usize::from(self.len)]
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl PartialEq for HitConfirms {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
/// Ticks on the wire stay below 2^53, so they convert to `f64` exactly.
pub const MAX_WIRE_TICK: u64 = 1 << 53;

/// 1/16 tick on the wire.
const STEPS_PER_TICK: f32 = 16.0;
/// The margin's wire range, ±64 ticks in sixteenths.
const MAX_MARGIN_STEPS: i64 = 64 * 16;
/// The target's wire range, 0 to 7.9375 ticks in sixteenths.
const MAX_TARGET_STEPS: u64 = 127;

/// What the server tells one client about its inputs, once per snapshot for that client.
///
/// Not `Reflect` yet: reflection has no `u64` (a `Value::I64` cannot hold every tick), so the
/// `netcode.clock` agent tool, which reads it, decides how ticks reflect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServerTimingReport {
    pub server_tick: u64,
    pub last_input_tick_applied: u64,
    /// Arrival margin of the newest input frame that arrived since the previous report: its tick
    /// minus the server's fractional tick at the packet's receive time. Negative is late. `None`
    /// when no input arrived. ±64 ticks, 1/16 tick on the wire.
    pub input_buffer_occupancy_ticks: Option<f32>,
    /// The server's current jitter-buffer target for this client. 0 to 7.9375, 1/16 tick.
    pub input_buffer_target_ticks: f32,
    /// Cumulative per connection, wrapping; compare with `wrapping_sub`.
    pub inputs_late: u16,
    pub inputs_dropped: u16,
    /// The shooter's fire events the server has judged and the client has not yet acked a
    /// snapshot carrying, oldest first (NETC-32). Each repeats in every report until then.
    pub confirms: HitConfirms,
    /// Server ticks its kernel dropped after a stall longer than its catch-up
    /// (`TickClock::dropped_ticks`), cumulative and wrapping; compare with `wrapping_sub`
    /// (NETC-54). The server's tick falls behind its clients' estimate by each one, so clock sync
    /// takes them out of the lead at once. Not on the wire in version 1.
    pub server_ticks_dropped: u16,
}

/// A refusal: why, and the bit error a `NetCodec` caller sees.
type Refusal = (&'static str, BitError);

fn bits(err: BitError) -> Refusal {
    match err {
        BitError::Overrun => ("truncated", BitError::Overrun),
        _ => ("an overlong varint", BitError::OutOfRange),
    }
}

fn out_of_range(why: &'static str) -> Refusal {
    (why, BitError::OutOfRange)
}

/// `ticks × 16`, rounded and clamped to `[min, max]`; non-finite is 0.
fn steps(ticks: f32, min: i64, max: i64) -> i64 {
    if ticks.is_finite() {
        ((ticks * STEPS_PER_TICK).round() as i64).clamp(min, max)
    } else {
        0
    }
}

impl ServerTimingReport {
    /// The most bits version 1's fields take: two 53-bit varuints (8 groups each), the presence
    /// bit, a 12-bit zig-zag margin (2 groups), a 7-bit target (1 group) and two 16-bit counts
    /// (3 groups each), 8 bits a group.
    const V1_MAX_BITS: u32 = 8 * 8 + 8 * 8 + 1 + 2 * 8 + 8 + 3 * 8 + 3 * 8;
    /// The most bits a hit confirm takes: slot, shot, hits and zone.
    const CONFIRM_MAX_BITS: u32 =
        CONFIRM_SLOT_BITS + CONFIRM_SHOT_BITS + CONFIRM_HITS_BITS + CONFIRM_ZONE_BITS;
    /// The most bits the dropped-tick count takes: a 16-bit varuint, 3 groups.
    const DROPPED_MAX_BITS: u32 = 3 * 8;
    /// The most bits [`NetCodec::encode`] writes: version 1's, the count and eight confirms, and
    /// the dropped ticks.
    const ENCODED_MAX_BITS: u32 = Self::V1_MAX_BITS
        + CONFIRM_COUNT_BITS
        + MAX_HIT_CONFIRMS as u32 * Self::CONFIRM_MAX_BITS
        + Self::DROPPED_MAX_BITS;
    /// The most bytes [`Self::to_bytes`] appends.
    pub const MAX_BYTES: usize = Self::ENCODED_MAX_BITS.div_ceil(8) as usize;

    /// Appends the encoded report. Ticks out of the wire's range are clamped first (the server
    /// tick to below [`MAX_WIRE_TICK`], the last applied tick to at most the server tick), and so
    /// are a confirm's slot, hits and zone, so this always succeeds and allocates only what `out`
    /// needs.
    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        let mut clamped = *self;
        clamped.server_tick = clamped.server_tick.min(MAX_WIRE_TICK - 1);
        clamped.last_input_tick_applied = clamped.last_input_tick_applied.min(clamped.server_tick);
        for c in &mut clamped.confirms.items {
            c.slot = c.slot.min(MAX_CONFIRM_SLOT);
            c.hits = c.hits.min(MAX_CONFIRM_HITS);
            c.zone = if c.hits > 0 {
                c.zone.min(MAX_CONFIRM_ZONE)
            } else {
                0
            };
        }
        let mut buf = [0u8; Self::MAX_BYTES];
        let mut w = BitWriter::new(&mut buf);
        clamped
            .encode(&mut w)
            .expect("MAX_BYTES holds a clamped report");
        let used = w.finish();
        out.extend_from_slice(&buf[..used]);
    }

    /// Decodes a report from the owner slot. Refuses a truncated report, an overlong varint, a
    /// server tick at or past [`MAX_WIRE_TICK`], a last applied tick after the server tick, a
    /// margin past ±64 ticks, a target past 127/16, a count past `u16`, more than
    /// [`MAX_HIT_CONFIRMS`] confirms, a confirm's hits past [`MAX_CONFIRM_HITS`], more than 7
    /// trailing bits and a set padding bit. Allocates nothing and never panics.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetcodeError> {
        let mut r = BitReader::new(bytes);
        let report =
            Self::read(&mut r).map_err(|(why, _)| NetcodeError::MalformedTimingReport(why))?;
        let left = r.bits_remaining();
        if left >= 8 {
            return Err(NetcodeError::MalformedTimingReport(
                "bytes after the report",
            ));
        }
        if left > 0
            && r.read_bits(left as u32)
                .map_err(|_| NetcodeError::MalformedTimingReport("truncated"))?
                != 0
        {
            return Err(NetcodeError::MalformedTimingReport("a set padding bit"));
        }
        Ok(report)
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, Refusal> {
        let server_tick = r.read_varuint().map_err(bits)?;
        if server_tick >= MAX_WIRE_TICK {
            return Err(out_of_range("a server tick past 2^53"));
        }
        let behind = r.read_varuint().map_err(bits)?;
        let last_input_tick_applied = server_tick
            .checked_sub(behind)
            .ok_or_else(|| out_of_range("a last applied tick after the server tick"))?;
        let margin = if r.read_bool().map_err(bits)? {
            let steps = r.read_varint().map_err(bits)?;
            if !(-MAX_MARGIN_STEPS..=MAX_MARGIN_STEPS).contains(&steps) {
                return Err(out_of_range("a margin past 64 ticks"));
            }
            Some(steps as f32 / STEPS_PER_TICK)
        } else {
            None
        };
        let target = r.read_varuint().map_err(bits)?;
        if target > MAX_TARGET_STEPS {
            return Err(out_of_range("a buffer target past 127/16 ticks"));
        }
        let mut count = || -> Result<u16, Refusal> {
            u16::try_from(r.read_varuint().map_err(bits)?)
                .map_err(|_| out_of_range("a count past u16"))
        };
        let inputs_late = count()?;
        let inputs_dropped = count()?;
        let mut confirms = HitConfirms::NONE;
        let mut server_ticks_dropped = 0;
        if !confirms_off() {
            let n = r.read_bits(CONFIRM_COUNT_BITS).map_err(bits)?;
            if n > MAX_HIT_CONFIRMS as u64 {
                return Err(out_of_range("more than 8 hit confirms"));
            }
            for _ in 0..n {
                let slot = r.read_bits(CONFIRM_SLOT_BITS).map_err(bits)? as u8;
                let shot = r.read_bits(CONFIRM_SHOT_BITS).map_err(bits)? as u8;
                let hits = r.read_bits(CONFIRM_HITS_BITS).map_err(bits)? as u8;
                if hits > MAX_CONFIRM_HITS {
                    return Err(out_of_range("a confirm's hits past 32"));
                }
                let zone = if hits > 0 {
                    r.read_bits(CONFIRM_ZONE_BITS).map_err(bits)? as u8
                } else {
                    0
                };
                confirms.push(HitConfirm {
                    slot,
                    shot,
                    hits,
                    zone,
                });
            }
            server_ticks_dropped = u16::try_from(r.read_varuint().map_err(bits)?)
                .map_err(|_| out_of_range("a count past u16"))?;
        }
        Ok(Self {
            server_tick,
            last_input_tick_applied,
            input_buffer_occupancy_ticks: margin,
            input_buffer_target_ticks: target as f32 / STEPS_PER_TICK,
            inputs_late,
            inputs_dropped,
            confirms,
            server_ticks_dropped,
        })
    }
}

impl NetCodec for ServerTimingReport {
    const MAX_BITS: u32 = Self::ENCODED_MAX_BITS;

    /// Refuses a server tick at or past [`MAX_WIRE_TICK`], a last applied tick after it, or a
    /// confirm whose slot, hits or zone is out of range (`OutOfRange`); the margin and target are
    /// rounded to 1/16 and clamped to their ranges.
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        if self.server_tick >= MAX_WIRE_TICK || self.last_input_tick_applied > self.server_tick {
            return Err(BitError::OutOfRange);
        }
        w.write_varuint(self.server_tick)?;
        w.write_varuint(self.server_tick - self.last_input_tick_applied)?;
        match self.input_buffer_occupancy_ticks {
            Some(margin) => {
                w.write_bool(true)?;
                w.write_varint(steps(margin, -MAX_MARGIN_STEPS, MAX_MARGIN_STEPS))?;
            }
            None => w.write_bool(false)?,
        }
        w.write_varuint(steps(self.input_buffer_target_ticks, 0, MAX_TARGET_STEPS as i64) as u64)?;
        w.write_varuint(u64::from(self.inputs_late))?;
        w.write_varuint(u64::from(self.inputs_dropped))?;
        if confirms_off() {
            return Ok(());
        }
        let confirms = self.confirms.as_slice();
        if confirms.iter().any(|c| {
            c.slot > MAX_CONFIRM_SLOT || c.hits > MAX_CONFIRM_HITS || c.zone > MAX_CONFIRM_ZONE
        }) {
            return Err(BitError::OutOfRange);
        }
        w.write_bits(confirms.len() as u64, CONFIRM_COUNT_BITS)?;
        for c in confirms {
            w.write_bits(u64::from(c.slot), CONFIRM_SLOT_BITS)?;
            w.write_bits(u64::from(c.shot), CONFIRM_SHOT_BITS)?;
            w.write_bits(u64::from(c.hits), CONFIRM_HITS_BITS)?;
            if c.hits > 0 {
                w.write_bits(u64::from(c.zone), CONFIRM_ZONE_BITS)?;
            }
        }
        w.write_varuint(u64::from(self.server_ticks_dropped))?;
        Ok(())
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Self::read(r).map_err(|(_, err)| err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    fn report() -> ServerTimingReport {
        ServerTimingReport {
            server_tick: 123_456,
            last_input_tick_applied: 123_455,
            input_buffer_occupancy_ticks: Some(1.25),
            input_buffer_target_ticks: 1.0,
            inputs_late: 3,
            inputs_dropped: 1,
            confirms: HitConfirms::NONE,
            server_ticks_dropped: 6,
        }
    }

    fn confirms(list: &[HitConfirm]) -> HitConfirms {
        let mut c = HitConfirms::NONE;
        for &h in list {
            assert!(c.push(h));
        }
        c
    }

    fn round_trip(r: &ServerTimingReport) -> ServerTimingReport {
        let mut bytes = Vec::new();
        r.to_bytes(&mut bytes);
        assert!(bytes.len() <= ServerTimingReport::MAX_BYTES);
        ServerTimingReport::from_bytes(&bytes).unwrap()
    }

    fn refusal(bytes: &[u8]) -> &'static str {
        match ServerTimingReport::from_bytes(bytes) {
            Err(NetcodeError::MalformedTimingReport(why)) => why,
            other => panic!("accepted: {other:?}"),
        }
    }

    /// Encodes fields as raw varints, bypassing the encoder's clamps.
    fn raw(fields: &[(u64, bool)], margin: Option<i64>, tail: &[u64]) -> Vec<u8> {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        for (v, _) in fields {
            w.write_varuint(*v).unwrap();
        }
        match margin {
            Some(m) => {
                w.write_bool(true).unwrap();
                w.write_varint(m).unwrap();
            }
            None => w.write_bool(false).unwrap(),
        }
        for v in tail {
            w.write_varuint(*v).unwrap();
        }
        // No hit confirms and no dropped ticks.
        w.write_bits(0, 4).unwrap();
        w.write_varuint(0).unwrap();
        let used = w.finish();
        buf[..used].to_vec()
    }

    /// Version 1's fields of `report()`, then `count` and each confirm's raw fields `(slot, shot,
    /// hits, zone)` (a zone only when hits is above 0), bypassing the encoder's checks.
    fn raw_confirms(count: u64, list: &[(u64, u64, u64, u64)]) -> Vec<u8> {
        let mut buf = [0u8; 80];
        let mut w = BitWriter::new(&mut buf);
        let r = report();
        w.write_varuint(r.server_tick).unwrap();
        w.write_varuint(r.server_tick - r.last_input_tick_applied)
            .unwrap();
        w.write_bool(false).unwrap();
        for v in [16, 0, 0] {
            w.write_varuint(v).unwrap();
        }
        w.write_bits(count, 4).unwrap();
        for &(slot, shot, hits, zone) in list {
            w.write_bits(slot, 3).unwrap();
            w.write_bits(shot, 8).unwrap();
            w.write_bits(hits, 6).unwrap();
            if hits > 0 {
                w.write_bits(zone, 3).unwrap();
            }
        }
        // No dropped ticks.
        w.write_varuint(0).unwrap();
        let used = w.finish();
        buf[..used].to_vec()
    }

    #[test]
    fn round_trips_with_sixteenth_rounding_and_clamps() {
        let r = report();
        assert_eq!(round_trip(&r), r);
        let mut r2 = r;
        r2.input_buffer_occupancy_ticks = Some(-2.54);
        r2.input_buffer_target_ticks = 2.47;
        let back = round_trip(&r2);
        assert_eq!(back.input_buffer_occupancy_ticks, Some(-2.5625));
        assert_eq!(back.input_buffer_target_ticks, 2.5);
        r2.input_buffer_occupancy_ticks = None;
        assert_eq!(round_trip(&r2).input_buffer_occupancy_ticks, None);
        r2.input_buffer_occupancy_ticks = Some(500.0);
        r2.input_buffer_target_ticks = 100.0;
        let back = round_trip(&r2);
        assert_eq!(back.input_buffer_occupancy_ticks, Some(64.0));
        assert_eq!(back.input_buffer_target_ticks, 7.9375);
        r2.input_buffer_occupancy_ticks = Some(f32::NAN);
        r2.input_buffer_target_ticks = f32::NEG_INFINITY;
        let back = round_trip(&r2);
        assert_eq!(back.input_buffer_occupancy_ticks, Some(0.0));
        assert_eq!(back.input_buffer_target_ticks, 0.0);
        r2.input_buffer_occupancy_ticks = Some(-80.0);
        assert_eq!(round_trip(&r2).input_buffer_occupancy_ticks, Some(-64.0));
    }

    #[test]
    fn to_bytes_clamps_ticks() {
        let mut r = report();
        r.server_tick = u64::MAX;
        r.last_input_tick_applied = u64::MAX;
        let back = round_trip(&r);
        assert_eq!(back.server_tick, MAX_WIRE_TICK - 1);
        assert_eq!(back.last_input_tick_applied, MAX_WIRE_TICK - 1);
        r.server_tick = 5;
        r.last_input_tick_applied = 9;
        assert_eq!(round_trip(&r).last_input_tick_applied, 5);
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        assert_eq!(r.encode(&mut w), Err(BitError::OutOfRange));
    }

    #[test]
    fn sizes_are_pinned() {
        assert_eq!(ServerTimingReport::V1_MAX_BITS, 201);
        assert_eq!(<ServerTimingReport as NetCodec>::MAX_BITS, 389);
        assert_eq!(ServerTimingReport::MAX_BYTES, 49);
        // Fits replication's 64-byte owner slot.
        const { assert!(ServerTimingReport::MAX_BYTES <= 64) };
        let mut bytes = Vec::new();
        report().to_bytes(&mut bytes);
        assert!(
            bytes.len() <= 10,
            "a typical report is {} bytes",
            bytes.len()
        );
        let worst = ServerTimingReport {
            server_tick: MAX_WIRE_TICK - 1,
            last_input_tick_applied: 0,
            input_buffer_occupancy_ticks: Some(-64.0),
            input_buffer_target_ticks: 7.9375,
            inputs_late: u16::MAX,
            inputs_dropped: u16::MAX,
            confirms: confirms(
                &[HitConfirm {
                    slot: 7,
                    shot: 255,
                    hits: 32,
                    zone: 7,
                }; MAX_HIT_CONFIRMS],
            ),
            server_ticks_dropped: u16::MAX,
        };
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        worst.encode(&mut w).unwrap();
        assert_eq!(
            w.bits_written(),
            u64::from(ServerTimingReport::ENCODED_MAX_BITS)
        );
        assert_eq!(TIMING_REPORT_SCHEMA_VERSION, 3);
        assert_eq!(timing_report_schema_version(), 3);
        assert_eq!(TIMING_REPORT_SCHEMA_NAME, "euc.netcode.timing");
        // The worst case fits the owner slot (NETC-32 ruling L3): 49 of its 64 bytes (46 before
        // NETC-54's dropped-tick count).
        let mut bytes = Vec::new();
        worst.to_bytes(&mut bytes);
        assert_eq!(bytes.len(), 49);
        assert!(bytes.len() <= 64 /* replication's owner slot */);
        assert_eq!(round_trip(&worst), worst);
    }

    /// NETC-32: 0, 1 and 8 confirms round-trip; a miss carries no zone.
    #[test]
    fn hit_confirms_round_trip() {
        let miss = HitConfirm {
            slot: 2,
            shot: 200,
            hits: 0,
            zone: 0,
        };
        let head = HitConfirm {
            slot: 0,
            shot: 9,
            hits: 1,
            zone: 0,
        };
        let shotgun = HitConfirm {
            slot: 1,
            shot: 250,
            hits: 12,
            zone: 3,
        };
        let mut r = report();
        let bare = {
            let mut b = Vec::new();
            r.to_bytes(&mut b);
            b
        };
        assert_eq!(round_trip(&r), r);
        r.confirms = confirms(&[miss]);
        let one = round_trip(&r);
        assert_eq!(one, r);
        assert!(!one.confirms.as_slice()[0].hit());
        let mut b = Vec::new();
        r.to_bytes(&mut b);
        // 4 count bits and 17 for a miss.
        assert!(b.len() <= bare.len() + 3);
        let eight = [miss, head, shotgun, miss, head, shotgun, miss, head];
        r.confirms = confirms(&eight);
        assert_eq!(round_trip(&r).confirms.as_slice(), &eight);
        // A miss's zone is not sent, and out-of-range fields are clamped.
        r.confirms = confirms(&[HitConfirm {
            slot: 9,
            shot: 1,
            hits: 0,
            zone: 6,
        }]);
        assert_eq!(
            round_trip(&r).confirms.as_slice(),
            &[HitConfirm {
                slot: 7,
                shot: 1,
                hits: 0,
                zone: 0,
            }]
        );
        r.confirms = confirms(&[HitConfirm {
            slot: 1,
            shot: 1,
            hits: 40,
            zone: 9,
        }]);
        assert_eq!(
            round_trip(&r).confirms.as_slice(),
            &[HitConfirm {
                slot: 1,
                shot: 1,
                hits: 32,
                zone: 7,
            }]
        );
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        assert_eq!(r.encode(&mut w), Err(BitError::OutOfRange));
        let mut full = HitConfirms::NONE;
        for _ in 0..MAX_HIT_CONFIRMS {
            assert!(full.push(miss));
        }
        assert!(!full.push(head), "a ninth is refused");
        assert_eq!(full.len(), MAX_HIT_CONFIRMS);
    }

    #[test]
    fn refuses_malformed_hit_confirms() {
        assert!(ServerTimingReport::from_bytes(&raw_confirms(0, &[])).is_ok());
        assert_eq!(
            ServerTimingReport::from_bytes(&raw_confirms(1, &[(7, 255, 32, 7)]))
                .unwrap()
                .confirms
                .as_slice(),
            &[HitConfirm {
                slot: 7,
                shot: 255,
                hits: 32,
                zone: 7,
            }]
        );
        assert_eq!(
            refusal(&raw_confirms(9, &[(0, 0, 0, 0); 9])),
            "more than 8 hit confirms"
        );
        assert_eq!(refusal(&raw_confirms(15, &[])), "more than 8 hit confirms");
        assert_eq!(
            refusal(&raw_confirms(1, &[(0, 0, 33, 0)])),
            "a confirm's hits past 32"
        );
        assert_eq!(
            refusal(&raw_confirms(1, &[(0, 0, 63, 0)])),
            "a confirm's hits past 32"
        );
        // Two confirms counted, one there.
        assert_eq!(refusal(&raw_confirms(2, &[(0, 0, 1, 1)])), "truncated");
        let mut good = raw_confirms(1, &[(3, 4, 5, 6)]);
        good.push(0);
        assert_eq!(refusal(&good), "bytes after the report");
    }

    /// NETC-54: the server's dropped ticks round-trip at the end of the report, wrap as a `u16`,
    /// and a count past it is refused.
    #[test]
    fn dropped_server_ticks_round_trip() {
        let mut r = report();
        for dropped in [0, 1, 6, 300, u16::MAX] {
            r.server_ticks_dropped = dropped;
            assert_eq!(round_trip(&r), r);
        }
        let mut bytes = Vec::new();
        report().to_bytes(&mut bytes);
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        let r = report();
        w.write_varuint(r.server_tick).unwrap();
        w.write_varuint(r.server_tick - r.last_input_tick_applied)
            .unwrap();
        w.write_bool(true).unwrap();
        w.write_varint(20).unwrap();
        for v in [16, 3, 1] {
            w.write_varuint(v).unwrap();
        }
        w.write_bits(0, 4).unwrap();
        w.write_varuint(6).unwrap();
        let used = w.finish();
        assert_eq!(
            buf[..used],
            bytes[..],
            "the count is the report's last field"
        );
        let mut w = BitWriter::new(&mut buf);
        w.write_varuint(5).unwrap();
        w.write_varuint(0).unwrap();
        w.write_bool(false).unwrap();
        for v in [16, 0, 0] {
            w.write_varuint(v).unwrap();
        }
        w.write_bits(0, 4).unwrap();
        w.write_varuint(65_536).unwrap();
        let used = w.finish();
        assert_eq!(refusal(&buf[..used]), "a count past u16");
    }

    /// NETC-32's leak bound, field by field: a confirm names its fire event, the pellets that
    /// hit and the best zone, and nothing else (no target, claim, reason, rewind or damage).
    #[test]
    fn a_hit_confirm_carries_no_target_reason_or_claimed_zone() {
        let HitConfirm {
            slot,
            shot,
            hits,
            zone,
        } = HitConfirm::default();
        assert_eq!((slot, shot, hits, zone), (0, 0, 0, 0));
        assert_eq!(std::mem::size_of::<HitConfirm>(), 4);
    }

    /// Under `test-net`'s switch the report is version 1's, byte for byte, and its layout
    /// version is 1.
    #[cfg(feature = "test-net")]
    #[test]
    fn the_switch_writes_version_one() {
        let mut r = report();
        r.confirms = confirms(&[HitConfirm {
            slot: 1,
            shot: 2,
            hits: 3,
            zone: 4,
        }]);
        crate::faults::set_hit_confirms_off(true);
        let mut v1 = Vec::new();
        r.to_bytes(&mut v1);
        let back = ServerTimingReport::from_bytes(&v1).unwrap();
        assert_eq!(timing_report_schema_version(), 1);
        crate::faults::set_hit_confirms_off(false);
        assert!(back.confirms.is_empty());
        // Version 1's bytes for `report()`, as pinned before NETC-32.
        let mut expected = report();
        expected.confirms = HitConfirms::NONE;
        expected.server_ticks_dropped = 0;
        assert_eq!(back, expected);
        assert_eq!(v1, [192, 196, 7, 1, 81, 32, 6, 2, 0]);
    }

    #[test]
    fn refuses_malformed_reports() {
        let mut good = Vec::new();
        report().to_bytes(&mut good);
        for len in 0..good.len() {
            assert_eq!(refusal(&good[..len]), "truncated", "{len} bytes");
        }
        let mut extra = good.clone();
        extra.push(0);
        assert_eq!(refusal(&extra), "bytes after the report");
        // The report ends mid-byte: set one padding bit.
        let last = good.len() - 1;
        let mut padded = good.clone();
        padded[last] |= 0x80;
        assert_eq!(refusal(&padded), "a set padding bit");
        assert_eq!(
            refusal(&raw(&[(MAX_WIRE_TICK, true), (0, true)], None, &[16, 0, 0])),
            "a server tick past 2^53"
        );
        assert_eq!(
            refusal(&raw(&[(5, true), (6, true)], None, &[16, 0, 0])),
            "a last applied tick after the server tick"
        );
        assert_eq!(
            refusal(&raw(&[(5, true), (0, true)], Some(1025), &[16, 0, 0])),
            "a margin past 64 ticks"
        );
        assert_eq!(
            refusal(&raw(&[(5, true), (0, true)], Some(-1025), &[16, 0, 0])),
            "a margin past 64 ticks"
        );
        assert_eq!(
            refusal(&raw(&[(5, true), (0, true)], None, &[128, 0, 0])),
            "a buffer target past 127/16 ticks"
        );
        assert_eq!(
            refusal(&raw(&[(5, true), (0, true)], None, &[16, 65_536, 0])),
            "a count past u16"
        );
        assert_eq!(
            refusal(&raw(&[(5, true), (0, true)], None, &[16, 0, 65_536])),
            "a count past u16"
        );
        // Eleven groups of continuation bits.
        assert_eq!(refusal(&[0xff; 12]), "an overlong varint");
    }

    #[test]
    fn short_and_random_input_never_panics() {
        for a in 0..=255u8 {
            let _ = ServerTimingReport::from_bytes(&[a]);
            for b in 0..=255u8 {
                let _ = ServerTimingReport::from_bytes(&[a, b]);
            }
        }
        let mut rng = Rng::stream(1, StreamId(1));
        let mut buf = [0u8; 40];
        for _ in 0..10_000 {
            let len = (rng.next_u32() % 40) as usize;
            for b in &mut buf[..len] {
                *b = rng.next_u32() as u8;
            }
            if let Ok(r) = ServerTimingReport::from_bytes(&buf[..len]) {
                // Whatever decodes is in range and re-encodes to itself.
                assert!(r.server_tick < MAX_WIRE_TICK);
                assert!(r.last_input_tick_applied <= r.server_tick);
                assert_eq!(round_trip(&r), r);
            }
        }
    }

    #[test]
    fn netcodec_round_trip() {
        let r = report();
        let mut buf = [0u8; ServerTimingReport::MAX_BYTES];
        let mut w = BitWriter::new(&mut buf);
        r.encode(&mut w).unwrap();
        let used = w.finish();
        let mut rd = BitReader::new(&buf[..used]);
        assert_eq!(ServerTimingReport::decode(&mut rd).unwrap(), r);
        let mut rd = BitReader::new(&buf[..2]);
        assert_eq!(ServerTimingReport::decode(&mut rd), Err(BitError::Overrun));
    }
}
