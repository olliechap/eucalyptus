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
//!
//! The layout is versioned once per connection by the channel layout schema
//! [`TIMING_REPORT_SCHEMA_NAME`] at [`TIMING_REPORT_SCHEMA_VERSION`], not by a byte in the report.

use euc_transport::{BitError, BitReader, BitWriter, NetCodec};

use crate::NetcodeError;

/// The report's schema name in the channel layout (NETC-02 registers it beside `euc.input`).
pub const TIMING_REPORT_SCHEMA_NAME: &str = "euc.netcode.timing";
/// The schema's hash in the channel layout. Bump it on any change to the report's encoding, so a
/// build that reads another layout fails at connect with a layout mismatch.
pub const TIMING_REPORT_SCHEMA_VERSION: u64 = 1;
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
    /// The most bits [`NetCodec::encode`] writes: two 53-bit varuints (8 groups each), the
    /// presence bit, a 12-bit zig-zag margin (2 groups), a 7-bit target (1 group) and two 16-bit
    /// counts (3 groups each), 8 bits a group.
    const ENCODED_MAX_BITS: u32 = 8 * 8 + 8 * 8 + 1 + 2 * 8 + 8 + 3 * 8 + 3 * 8;
    /// The most bytes [`Self::to_bytes`] appends.
    pub const MAX_BYTES: usize = Self::ENCODED_MAX_BITS.div_ceil(8) as usize;

    /// Appends the encoded report. Ticks out of the wire's range are clamped first (the server
    /// tick to below [`MAX_WIRE_TICK`], the last applied tick to at most the server tick), so this
    /// always succeeds and allocates only what `out` needs.
    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        let mut clamped = *self;
        clamped.server_tick = clamped.server_tick.min(MAX_WIRE_TICK - 1);
        clamped.last_input_tick_applied = clamped.last_input_tick_applied.min(clamped.server_tick);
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
    /// margin past ±64 ticks, a target past 127/16, a count past `u16`, more than 7 trailing bits
    /// and a set padding bit. Allocates nothing and never panics.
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
        Ok(Self {
            server_tick,
            last_input_tick_applied,
            input_buffer_occupancy_ticks: margin,
            input_buffer_target_ticks: target as f32 / STEPS_PER_TICK,
            inputs_late,
            inputs_dropped,
        })
    }
}

impl NetCodec for ServerTimingReport {
    const MAX_BITS: u32 = Self::ENCODED_MAX_BITS;

    /// Refuses a server tick at or past [`MAX_WIRE_TICK`] or a last applied tick after it
    /// (`OutOfRange`); the margin and target are rounded to 1/16 and clamped to their ranges.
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
        w.write_varuint(u64::from(self.inputs_dropped))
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
        }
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
        assert_eq!(<ServerTimingReport as NetCodec>::MAX_BITS, 201);
        assert_eq!(ServerTimingReport::MAX_BYTES, 26);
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
        };
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        worst.encode(&mut w).unwrap();
        assert_eq!(
            w.bits_written(),
            u64::from(ServerTimingReport::ENCODED_MAX_BITS)
        );
        assert_eq!(TIMING_REPORT_SCHEMA_VERSION, 1);
        assert_eq!(TIMING_REPORT_SCHEMA_NAME, "euc.netcode.timing");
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
