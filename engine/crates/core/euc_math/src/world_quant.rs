//! Cell-relative world positions for network snapshots and compact storage (MATH-06).
//!
//! A [`WorldPos`] is three `f64`s, 192 bits. Inside one streaming cell it needs far fewer: two
//! horizontal offsets across the cell and one vertical offset around the cell's reference
//! height. [`QuantizedWorldPos`] is those three integers; the cell itself travels beside them
//! as an id that world partition owns. This crate sits below world partition, so the cell is
//! given here as a [`CellFrame`]: its minimum corner and its size in metres.
//!
//! Every step is an IEEE basic operation in `f64`, so the same position and frame give the same
//! bits on every platform.

use crate::bits::{BitError, BitReader, BitWriter};
use crate::spline::MathError;
use crate::{DVec3, WorldPos};

/// Widths of a [`QuantizedWorldPos`], named for the width of a horizontal offset.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum QuantBits {
    /// 2 x 16 horizontal bits and 22 vertical bits, 54 in all: about 1 mm in a 128 m cell.
    U16,
    /// 2 x 24 horizontal bits and 30 vertical bits, 78 in all: about 4 µm in a 128 m cell.
    U24,
}

impl QuantBits {
    /// Bits of each of the two horizontal offsets (X and Z).
    pub const fn horizontal_bits(self) -> u32 {
        match self {
            QuantBits::U16 => 16,
            QuantBits::U24 => 24,
        }
    }

    /// Bits of the vertical offset (Y).
    pub const fn vertical_bits(self) -> u32 {
        match self {
            QuantBits::U16 => 22,
            QuantBits::U24 => 30,
        }
    }

    /// Bits of one position on the wire, without its cell id.
    pub const fn total_bits(self) -> u32 {
        2 * self.horizontal_bits() + self.vertical_bits()
    }
}

/// The box a [`QuantizedWorldPos`] is measured in: a square cell on the ground plane and a
/// vertical range around a reference height.
///
/// `origin` is the cell's minimum corner on X and Z, and the reference height on Y. The frame
/// covers `[origin.x, origin.x + size_m)` on X, the same on Z, and
/// `[origin.y - vertical_half_range_m, origin.y + vertical_half_range_m)` on Y. Cells are 2D
/// columns, so the height has its own range: a tower or a valley leaves a cell-sized one.
///
/// Both sides of a link must build the frame from the same numbers (the cell id and the grid),
/// never from a position that was itself quantised.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CellFrame {
    origin: WorldPos,
    size_m: f64,
    vertical_half_range_m: f64,
}

impl CellFrame {
    /// The vertical half range of a frame made by [`CellFrame::new`]: ±2,048 m.
    pub const VERTICAL_HALF_RANGE_M: f64 = 2048.0;

    /// A frame for a cell of `size_m` whose minimum corner is `origin`, with the default
    /// vertical range. The origin must be finite and the size finite and positive.
    pub fn new(origin: WorldPos, size_m: f64) -> Result<CellFrame, MathError> {
        if !(origin.0.x.is_finite() && origin.0.y.is_finite() && origin.0.z.is_finite()) {
            return Err(MathError::NonFinite("cell frame origin"));
        }
        if !(size_m.is_finite() && size_m > 0.0) {
            return Err(MathError::NonFinite("cell frame size"));
        }
        Ok(CellFrame {
            origin,
            size_m,
            vertical_half_range_m: Self::VERTICAL_HALF_RANGE_M,
        })
    }

    /// The same frame with another vertical half range, which must be finite and positive.
    pub fn with_vertical_half_range(self, half_range_m: f64) -> Result<CellFrame, MathError> {
        if !(half_range_m.is_finite() && half_range_m > 0.0) {
            return Err(MathError::NonFinite("cell frame vertical half range"));
        }
        Ok(CellFrame {
            vertical_half_range_m: half_range_m,
            ..self
        })
    }

    pub fn origin(&self) -> WorldPos {
        self.origin
    }

    pub fn size_m(&self) -> f64 {
        self.size_m
    }

    pub fn vertical_half_range_m(&self) -> f64 {
        self.vertical_half_range_m
    }

    /// True when `pos` is inside the frame, so it encodes without clamping.
    pub fn contains(&self, pos: WorldPos) -> bool {
        let dx = pos.0.x - self.origin.0.x;
        let dy = pos.0.y - self.origin.0.y;
        let dz = pos.0.z - self.origin.0.z;
        (0.0..self.size_m).contains(&dx)
            && (0.0..self.size_m).contains(&dz)
            && (-self.vertical_half_range_m..self.vertical_half_range_m).contains(&dy)
    }

    /// The width of one horizontal step in metres: `size_m / 2^bits`.
    pub fn horizontal_step_m(&self, bits: QuantBits) -> f64 {
        self.size_m / steps(bits.horizontal_bits())
    }

    /// The width of one vertical step in metres: `2 * vertical_half_range_m / 2^bits`.
    pub fn vertical_step_m(&self, bits: QuantBits) -> f64 {
        2.0 * self.vertical_half_range_m / steps(bits.vertical_bits())
    }

    /// The worst distance on each axis between a position inside the frame and its round
    /// trip: half a step. The `f64` sum in `decode` adds its own rounding on top, under
    /// 2 × 10⁻¹¹ m within 100 km of the world origin.
    pub fn max_error_m(&self, bits: QuantBits) -> DVec3 {
        let h = self.horizontal_step_m(bits) * 0.5;
        DVec3::new(h, self.vertical_step_m(bits) * 0.5, h)
    }
}

fn steps(bits: u32) -> f64 {
    (1u64 << bits) as f64
}

/// The step that holds `offset` in a range cut into `2^bits` steps of `step` metres. Offsets
/// below the range and NaN give step 0; offsets past it give the last step.
fn quantize_axis(offset: f64, step: f64, bits: u32) -> u32 {
    let t = offset / step;
    let last = steps(bits) - 1.0;
    if t >= last {
        last as u32
    } else if t > 0.0 {
        // Truncation is floor for a positive value, and `t < 2^30` fits.
        t as u32
    } else {
        0
    }
}

/// The middle of step `q`, as an offset in metres.
fn dequantize_axis(q: u32, step: f64, bits: u32) -> f64 {
    let q = u64::from(q).min((1u64 << bits) - 1);
    (q as f64 + 0.5) * step
}

/// A world position as step numbers inside a [`CellFrame`]: `horizontal` is `[x, z]`.
///
/// Encoding takes the step that holds the position and decoding returns the middle of that
/// step. So the error is at most half a step on each axis ([`CellFrame::max_error_m`]), a
/// decoded position is always inside the frame it was encoded in (it never lands in the
/// neighbouring cell), and encoding a decoded position gives the same bits again.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct QuantizedWorldPos {
    pub horizontal: [u32; 2],
    pub vertical: u32,
    pub bits: QuantBits,
}

impl QuantizedWorldPos {
    /// Encodes `pos` in `frame`. A position outside the frame clamps to its nearest face
    /// (check [`CellFrame::contains`] first where that matters); a NaN coordinate encodes as
    /// step 0. Never panics.
    pub fn encode(pos: WorldPos, frame: &CellFrame, bits: QuantBits) -> QuantizedWorldPos {
        let (hb, vb) = (bits.horizontal_bits(), bits.vertical_bits());
        let h_step = frame.horizontal_step_m(bits);
        let v_step = frame.vertical_step_m(bits);
        let o = frame.origin.0;
        QuantizedWorldPos {
            horizontal: [
                quantize_axis(pos.0.x - o.x, h_step, hb),
                quantize_axis(pos.0.z - o.z, h_step, hb),
            ],
            vertical: quantize_axis(pos.0.y - (o.y - frame.vertical_half_range_m), v_step, vb),
            bits,
        }
    }

    /// The position in the middle of the encoded steps. `frame` must be the frame it was
    /// encoded in. Step numbers past the width (from untrusted bits) clamp to the last step.
    pub fn decode(self, frame: &CellFrame) -> WorldPos {
        let (hb, vb) = (self.bits.horizontal_bits(), self.bits.vertical_bits());
        let h_step = frame.horizontal_step_m(self.bits);
        let v_step = frame.vertical_step_m(self.bits);
        let o = frame.origin.0;
        WorldPos(DVec3::new(
            o.x + dequantize_axis(self.horizontal[0], h_step, hb),
            (o.y - frame.vertical_half_range_m) + dequantize_axis(self.vertical, v_step, vb),
            o.z + dequantize_axis(self.horizontal[1], h_step, hb),
        ))
    }
}

impl WorldPos {
    /// This position as step numbers inside `frame`: [`QuantizedWorldPos::encode`].
    pub fn encode(self, frame: &CellFrame, bits: QuantBits) -> QuantizedWorldPos {
        QuantizedWorldPos::encode(self, frame, bits)
    }
}

impl BitWriter<'_> {
    /// Writes a cell-relative position with its width's bit count: X, Z, then Y. The cell id
    /// is the caller's to write.
    pub fn write_world_pos(&mut self, q: QuantizedWorldPos) -> Result<(), BitError> {
        let (hb, vb) = (q.bits.horizontal_bits(), q.bits.vertical_bits());
        let mask = |v: u32, bits: u32| u64::from(v) & ((1u64 << bits) - 1);
        self.write_bits(mask(q.horizontal[0], hb), hb)?;
        self.write_bits(mask(q.horizontal[1], hb), hb)?;
        self.write_bits(mask(q.vertical, vb), vb)
    }
}

impl BitReader<'_> {
    /// Reads a cell-relative position of `bits`.
    pub fn read_world_pos(&mut self, bits: QuantBits) -> Result<QuantizedWorldPos, BitError> {
        let (hb, vb) = (bits.horizontal_bits(), bits.vertical_bits());
        let x = self.read_bits(hb)? as u32;
        let z = self.read_bits(hb)? as u32;
        let y = self.read_bits(vb)? as u32;
        Ok(QuantizedWorldPos {
            horizontal: [x, z],
            vertical: y,
            bits,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, StreamId};

    const BOTH: [QuantBits; 2] = [QuantBits::U16, QuantBits::U24];

    fn frame_at(x: f64, y: f64, z: f64, size: f64) -> CellFrame {
        CellFrame::new(WorldPos(DVec3::new(x, y, z)), size).unwrap()
    }

    /// A position inside `frame`, drawn uniformly.
    fn inside(rng: &mut Rng, frame: &CellFrame) -> WorldPos {
        let o = frame.origin().0;
        let half = frame.vertical_half_range_m();
        WorldPos(DVec3::new(
            o.x + rng.f64() * frame.size_m(),
            o.y - half + rng.f64() * 2.0 * half,
            o.z + rng.f64() * frame.size_m(),
        ))
    }

    #[test]
    fn bit_widths_match_the_spec_table() {
        assert_eq!(QuantBits::U16.horizontal_bits(), 16);
        assert_eq!(QuantBits::U16.vertical_bits(), 22);
        assert_eq!(QuantBits::U16.total_bits(), 54);
        assert_eq!(QuantBits::U24.horizontal_bits(), 24);
        assert_eq!(QuantBits::U24.vertical_bits(), 30);
        assert_eq!(QuantBits::U24.total_bits(), 78);
    }

    #[test]
    fn steps_of_a_128_m_cell_match_the_spec_table() {
        let frame = frame_at(0.0, 0.0, 0.0, 128.0);
        assert_eq!(frame.horizontal_step_m(QuantBits::U16), 1.0 / 512.0);
        assert_eq!(frame.horizontal_step_m(QuantBits::U24), 1.0 / 131_072.0);
        assert_eq!(frame.vertical_step_m(QuantBits::U16), 4096.0 / 4_194_304.0);
        assert_eq!(
            frame.vertical_step_m(QuantBits::U24),
            4096.0 / 1_073_741_824.0
        );
        // The spec's bounds: 0.98 mm and 0.49 mm at U16, under 4 µm at U24.
        let e16 = frame.max_error_m(QuantBits::U16);
        assert!(e16.x <= 0.00098 && e16.z <= 0.00098 && e16.y <= 0.00049);
        let e24 = frame.max_error_m(QuantBits::U24);
        assert!(e24.x <= 4.0e-6 && e24.y <= 4.0e-6 && e24.z <= 4.0e-6);
    }

    #[test]
    fn round_trip_error_is_at_most_half_a_step() {
        let mut rng = Rng::stream(6, StreamId::from_name("world_quant.round_trip"));
        // The world origin, the edge of a 100 km world, and a far corner with a height.
        let frames = [
            frame_at(0.0, 0.0, 0.0, 128.0),
            frame_at(49_920.0, 0.0, -50_048.0, 128.0),
            frame_at(-99_968.0, 1_500.0, 99_840.0, 128.0),
            frame_at(40_000.0, -300.0, 12_000.0, 100.0),
            frame_at(-65_536.0, 64.0, 32_768.0, 1_024.0),
        ];
        for frame in &frames {
            for bits in BOTH {
                let bound = frame.max_error_m(bits);
                // The f64 sum in decode rounds once more.
                let slop = 2.0e-11;
                for _ in 0..20_000 {
                    let pos = inside(&mut rng, frame);
                    assert!(frame.contains(pos));
                    let back = pos.encode(frame, bits).decode(frame);
                    assert!((back.0.x - pos.0.x).abs() <= bound.x + slop, "{pos:?}");
                    assert!((back.0.y - pos.0.y).abs() <= bound.y + slop, "{pos:?}");
                    assert!((back.0.z - pos.0.z).abs() <= bound.z + slop, "{pos:?}");
                }
            }
        }
    }

    #[test]
    fn a_decoded_position_stays_in_its_cell_and_encodes_to_the_same_bits() {
        let mut rng = Rng::stream(7, StreamId::from_name("world_quant.idempotent"));
        let frames = [
            frame_at(0.0, 0.0, 0.0, 128.0),
            frame_at(99_840.0, 2_000.0, -99_968.0, 128.0),
            frame_at(-50_000.0, -40.0, 50_000.0, 250.0),
        ];
        for frame in &frames {
            for bits in BOTH {
                let h_last = (1u32 << bits.horizontal_bits()) - 1;
                let v_last = (1u32 << bits.vertical_bits()) - 1;
                let check = |q: QuantizedWorldPos| {
                    let pos = q.decode(frame);
                    assert!(frame.contains(pos), "{q:?} left the frame");
                    assert_eq!(pos.encode(frame, bits), q);
                };
                // The corners of the frame, then random steps.
                for (x, z, y) in [(0, 0, 0), (h_last, h_last, v_last), (0, h_last, 0)] {
                    check(QuantizedWorldPos {
                        horizontal: [x, z],
                        vertical: y,
                        bits,
                    });
                }
                for _ in 0..20_000 {
                    check(QuantizedWorldPos {
                        horizontal: [
                            rng.range_u32(0..h_last) + rng.range_u32(0..2),
                            rng.range_u32(0..h_last) + rng.range_u32(0..2),
                        ],
                        vertical: rng.range_u32(0..v_last) + rng.range_u32(0..2),
                        bits,
                    });
                }
            }
        }
    }

    #[test]
    fn positions_outside_the_frame_clamp_and_nan_encodes_as_step_zero() {
        let frame = frame_at(1_280.0, 100.0, -2_560.0, 128.0);
        for bits in BOTH {
            let h_last = (1u32 << bits.horizontal_bits()) - 1;
            let v_last = (1u32 << bits.vertical_bits()) - 1;
            let low = WorldPos(DVec3::new(-1.0e9, -1.0e9, f64::NEG_INFINITY));
            assert!(!frame.contains(low));
            let q = low.encode(&frame, bits);
            assert_eq!((q.horizontal, q.vertical), ([0, 0], 0));
            let high = WorldPos(DVec3::new(f64::INFINITY, 1.0e300, 1.0e9));
            let q = high.encode(&frame, bits);
            assert_eq!((q.horizontal, q.vertical), ([h_last, h_last], v_last));
            // The far faces are outside: the frame is half open.
            let far = WorldPos(DVec3::new(1_408.0, 100.0, -2_432.0));
            assert!(!frame.contains(far));
            assert_eq!(far.encode(&frame, bits).horizontal, [h_last, h_last]);
            let nan = WorldPos(DVec3::new(f64::NAN, f64::NAN, f64::NAN));
            assert!(!frame.contains(nan));
            let q = nan.encode(&frame, bits);
            assert_eq!((q.horizontal, q.vertical), ([0, 0], 0));
            // Step numbers past the width decode as the last step, inside the frame.
            let wild = QuantizedWorldPos {
                horizontal: [u32::MAX, u32::MAX],
                vertical: u32::MAX,
                bits,
            };
            assert!(frame.contains(wild.decode(&frame)));
        }
    }

    #[test]
    fn a_frame_refuses_sizes_and_origins_it_cannot_use() {
        let origin = WorldPos::ORIGIN;
        for size in [0.0, -128.0, f64::NAN, f64::INFINITY] {
            assert!(CellFrame::new(origin, size).is_err(), "{size}");
        }
        let bad = WorldPos(DVec3::new(0.0, f64::NAN, 0.0));
        assert!(CellFrame::new(bad, 128.0).is_err());
        let frame = CellFrame::new(origin, 128.0).unwrap();
        assert_eq!(frame.vertical_half_range_m(), 2048.0);
        for half in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(frame.with_vertical_half_range(half).is_err(), "{half}");
        }
        let tall = frame.with_vertical_half_range(16_384.0).unwrap();
        assert_eq!(tall.vertical_step_m(QuantBits::U16), 32_768.0 / 4_194_304.0);
        assert!(tall.contains(WorldPos(DVec3::new(1.0, -16_384.0, 1.0))));
        assert!(!frame.contains(WorldPos(DVec3::new(1.0, -16_384.0, 1.0))));
    }

    #[test]
    fn encoded_bits_are_pinned() {
        // Golden values: these are wire bits. A change needs a reviewed golden update.
        let frame = frame_at(49_920.0, 64.0, -50_048.0, 128.0);
        let pos = WorldPos(DVec3::new(49_983.337, 71.25, -49_921.001));
        let q = pos.encode(&frame, QuantBits::U16);
        assert_eq!((q.horizontal, q.vertical), ([32_428, 65_023], 2_104_576));
        let q = pos.encode(&frame, QuantBits::U24);
        assert_eq!(
            (q.horizontal, q.vertical),
            ([8_301_707, 16_646_012], 538_771_456)
        );
        // The minimum corner at the reference height is step 0 on the ground and the middle
        // step in height.
        let q = frame.origin().encode(&frame, QuantBits::U16);
        assert_eq!((q.horizontal, q.vertical), ([0, 0], 1 << 21));
    }

    #[test]
    fn a_position_round_trips_through_the_bit_stream() {
        let frame = frame_at(-256.0, 0.0, 384.0, 128.0);
        let mut rng = Rng::stream(8, StreamId::from_name("world_quant.bits"));
        let mut buf = [0u8; 64];
        for bits in BOTH {
            let a = inside(&mut rng, &frame).encode(&frame, bits);
            let b = inside(&mut rng, &frame).encode(&frame, bits);
            let mut w = BitWriter::new(&mut buf);
            w.write_world_pos(a).unwrap();
            w.write_world_pos(b).unwrap();
            assert_eq!(w.bits_written(), 2 * u64::from(bits.total_bits()));
            let used = w.finish();
            let mut r = BitReader::new(&buf[..used]);
            assert_eq!(r.read_world_pos(bits).unwrap(), a);
            assert_eq!(r.read_world_pos(bits).unwrap(), b);
        }
        // A full buffer and a truncated one are errors, not panics.
        let q = frame.origin().encode(&frame, QuantBits::U24);
        let mut small = [0u8; 4];
        assert_eq!(
            BitWriter::new(&mut small).write_world_pos(q),
            Err(BitError::Overrun)
        );
        assert_eq!(
            BitReader::new(&small).read_world_pos(QuantBits::U24),
            Err(BitError::Overrun)
        );
    }
}
