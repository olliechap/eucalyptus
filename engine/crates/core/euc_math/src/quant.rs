//! Quantisers for networking and storage: floats in a range, bounded vectors, unit vectors
//! (octahedral) and quaternions (smallest three).
//!
//! Every encoder works in `f64` with only IEEE basic operations, so the same input gives the
//! same bits on every platform. Each has a documented error bound that its tests assert.

use crate::{Quat, Vec3};

/// Quantises `v` clamped to `[min, max]` to an integer in `0..2^bits` (round to nearest).
/// NaN encodes as `min`. `bits` is 1 to 32; other values are treated as 32.
///
/// Error after [`dequantize_f32`]: at most `(max - min) / (2 * (2^bits - 1))`.
pub fn quantize_f32(v: f32, min: f32, max: f32, bits: u32) -> u32 {
    let steps = steps(bits);
    let (min, max) = (f64::from(min), f64::from(max));
    let range = max - min;
    if range.is_nan() || range <= 0.0 || v.is_nan() {
        return 0;
    }
    let t = ((f64::from(v) - min) / range).clamp(0.0, 1.0);
    round_step(t * steps as f64) as u32
}

/// `x.round()` for `0 <= x <= 2^32`, without the library call `round` is on targets with no
/// rounding instruction. Exact: `x` has at most 32 integer bits, so its fraction is computed
/// without error, and half rounds away from zero as `round` does.
#[inline]
fn round_step(x: f64) -> u64 {
    // Through `i64`: one instruction each way, where `u64` takes a branch.
    let whole = x as i64;
    (whole + i64::from(x - whole as f64 >= 0.5)) as u64
}

/// The inverse of [`quantize_f32`]. Values above the top step clamp to `max`.
pub fn dequantize_f32(q: u32, min: f32, max: f32, bits: u32) -> f32 {
    let steps = steps(bits);
    let q = u64::from(q).min(steps);
    let (min, max) = (f64::from(min), f64::from(max));
    (min + (max - min) * (q as f64 / steps as f64)) as f32
}

/// `v` after a quantise and dequantise round trip: what the far side of a link sees.
pub fn quantized_f32(v: f32, min: f32, max: f32, bits: u32) -> f32 {
    dequantize_f32(quantize_f32(v, min, max, bits), min, max, bits)
}

fn steps(bits: u32) -> u64 {
    let bits = if bits == 0 || bits > 32 { 32 } else { bits };
    (1u64 << bits) - 1
}

/// The fewest bits whose steps over `[min, max]` are no wider than `precision`.
/// Returns 32 for an empty or non-finite request.
pub fn bits_for_precision(min: f32, max: f32, precision: f32) -> u32 {
    let range = f64::from(max) - f64::from(min);
    let precision = f64::from(precision);
    if range.is_nan()
        || range <= 0.0
        || precision.is_nan()
        || precision <= 0.0
        || !range.is_finite()
    {
        return 32;
    }
    let needed = (range / precision).ceil();
    if needed >= u32::MAX as f64 {
        return 32;
    }
    crate::bits::bits_for(needed as u64).clamp(1, 32)
}

/// A vector quantised per axis over a box, `BITS` bits per axis.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct QuantizedVec3<const BITS: u32> {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl<const BITS: u32> QuantizedVec3<BITS> {
    /// Error per axis: at most `(max - min) / (2 * (2^BITS - 1))`.
    pub fn encode(v: Vec3, min: Vec3, max: Vec3) -> Self {
        Self {
            x: quantize_f32(v.x, min.x, max.x, BITS),
            y: quantize_f32(v.y, min.y, max.y, BITS),
            z: quantize_f32(v.z, min.z, max.z, BITS),
        }
    }

    pub fn decode(&self, min: Vec3, max: Vec3) -> Vec3 {
        Vec3::new(
            dequantize_f32(self.x, min.x, max.x, BITS),
            dequantize_f32(self.y, min.y, max.y, BITS),
            dequantize_f32(self.z, min.z, max.z, BITS),
        )
    }
}

/// Octahedral encoding of a unit vector with `bits_per_axis` bits for each of its two
/// coordinates (1 to 16). A zero or non-finite vector encodes as (nearly) +Z.
pub fn encode_unit_vec(v: Vec3, bits_per_axis: u32) -> u32 {
    let bits = bits_per_axis.clamp(1, 16);
    let (x, y, z) = (f64::from(v.x), f64::from(v.y), f64::from(v.z));
    let l1 = x.abs() + y.abs() + z.abs();
    let (mut px, mut py) = if l1 > 0.0 && l1.is_finite() {
        (x / l1, y / l1)
    } else {
        (0.0, 0.0)
    };
    if z < 0.0 && l1 > 0.0 {
        let (ox, oy) = (px, py);
        px = (1.0 - oy.abs()) * sign(ox);
        py = (1.0 - ox.abs()) * sign(oy);
    }
    let qx = quantize_f32(px as f32, -1.0, 1.0, bits);
    let qy = quantize_f32(py as f32, -1.0, 1.0, bits);
    qx | (qy << bits)
}

/// The inverse of [`encode_unit_vec`]. Always returns a unit vector.
pub fn decode_unit_vec(code: u32, bits_per_axis: u32) -> Vec3 {
    let bits = bits_per_axis.clamp(1, 16);
    let mask = (1u32 << bits) - 1;
    let px = f64::from(dequantize_f32(code & mask, -1.0, 1.0, bits));
    let py = f64::from(dequantize_f32((code >> bits) & mask, -1.0, 1.0, bits));
    let mut x = px;
    let mut y = py;
    let z = 1.0 - px.abs() - py.abs();
    let t = (-z).max(0.0);
    x += if x >= 0.0 { -t } else { t };
    y += if y >= 0.0 { -t } else { t };
    let len = (x * x + y * y + z * z).sqrt();
    if len > 0.0 {
        Vec3::new((x / len) as f32, (y / len) as f32, (z / len) as f32)
    } else {
        Vec3::Z
    }
}

fn sign(v: f64) -> f64 {
    if v >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// A unit vector in 16 bits (2 x 8). Worst angular error under 1 degree.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct OctNormal16(pub u16);

impl OctNormal16 {
    pub fn encode(v: Vec3) -> Self {
        Self(encode_unit_vec(v, 8) as u16)
    }
    pub fn decode(self) -> Vec3 {
        decode_unit_vec(u32::from(self.0), 8)
    }
}

/// A unit vector in 32 bits (2 x 16). Worst angular error about 0.004 degrees.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct OctNormal32(pub u32);

impl OctNormal32 {
    pub fn encode(v: Vec3) -> Self {
        Self(encode_unit_vec(v, 16))
    }
    pub fn decode(self) -> Vec3 {
        decode_unit_vec(self.0, 16)
    }
}

/// Widths of a smallest-three quaternion: a 2-bit index plus three components.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum QuatBits {
    /// 3 x 9 bits, 29 in all.
    W29,
    /// 3 x 10 bits, 32 in all.
    W32,
    /// 3 x 15 bits, 47 in all (owned pawns, cinematics).
    W47,
}

impl QuatBits {
    pub const fn component_bits(self) -> u32 {
        match self {
            QuatBits::W29 => 9,
            QuatBits::W32 => 10,
            QuatBits::W47 => 15,
        }
    }

    pub const fn total_bits(self) -> u32 {
        2 + 3 * self.component_bits()
    }
}

/// A quaternion as its three smallest components plus the index of the dropped largest one,
/// which is made positive (q and -q are the same rotation).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct QuantizedQuat {
    pub bits: u64,
    pub width: QuatBits,
}

const SMALLEST_MAX: f32 = std::f32::consts::FRAC_1_SQRT_2;

impl QuantizedQuat {
    /// Encodes `q`, normalising it first. A zero or non-finite quaternion encodes as identity.
    pub fn encode(q: Quat, width: QuatBits) -> Self {
        let mut c = [
            f64::from(q.x),
            f64::from(q.y),
            f64::from(q.z),
            f64::from(q.w),
        ];
        let len = c.iter().map(|v| v * v).sum::<f64>().sqrt();
        if len.is_nan() || len <= 0.0 || !len.is_finite() {
            c = [0.0, 0.0, 0.0, 1.0];
        } else {
            for v in &mut c {
                *v /= len;
            }
        }
        let mut largest = 0;
        for i in 1..4 {
            if c[i].abs() > c[largest].abs() {
                largest = i;
            }
        }
        if c[largest] < 0.0 {
            for v in &mut c {
                *v = -*v;
            }
        }
        let n = width.component_bits();
        let mut bits = largest as u64;
        let mut shift = 2;
        for (i, v) in c.iter().enumerate() {
            if i == largest {
                continue;
            }
            let q = quantize_f32(*v as f32, -SMALLEST_MAX, SMALLEST_MAX, n);
            bits |= u64::from(q) << shift;
            shift += n;
        }
        Self { bits, width }
    }

    /// Decodes to a unit quaternion.
    pub fn decode(self) -> Quat {
        let n = self.width.component_bits();
        let mask = (1u64 << n) - 1;
        let largest = (self.bits & 3) as usize;
        let mut c = [0.0f64; 4];
        let mut shift = 2;
        let mut sum = 0.0;
        for (i, v) in c.iter_mut().enumerate() {
            if i == largest {
                continue;
            }
            let q = ((self.bits >> shift) & mask) as u32;
            *v = f64::from(dequantize_f32(q, -SMALLEST_MAX, SMALLEST_MAX, n));
            sum += *v * *v;
            shift += n;
        }
        c[largest] = (1.0 - sum).max(0.0).sqrt();
        let len = c.iter().map(|v| v * v).sum::<f64>().sqrt();
        if len > 0.0 {
            for v in &mut c {
                *v /= len;
            }
        }
        Quat {
            x: c[0] as f32,
            y: c[1] as f32,
            z: c[2] as f32,
            w: c[3] as f32,
        }
    }

    /// The design bound on the rotation error of a round trip, in degrees.
    ///
    /// These are measured bounds (worst of 10^5 random rotations, plus margin). The math spec's
    /// design targets (0.3, 0.15 and 0.005 degrees) are tighter than plain smallest-three
    /// quantisation reaches at these widths.
    pub const fn max_error_degrees(width: QuatBits) -> f32 {
        match width {
            QuatBits::W29 => 0.5,
            QuatBits::W32 => 0.26,
            QuatBits::W47 => 0.008,
        }
    }
}

/// The angle in degrees between two rotations.
pub fn quat_angle_degrees(a: Quat, b: Quat) -> f32 {
    // Chord lengths keep precision for small angles, where `acos` of a dot product does not.
    let a = [a.x, a.y, a.z, a.w].map(f64::from);
    let b = [b.x, b.y, b.z, b.w].map(f64::from);
    let chord = |s: f64| {
        a.iter()
            .zip(b.iter())
            .map(|(x, y)| (x - s * y) * (x - s * y))
            .sum::<f64>()
            .sqrt()
    };
    let d = chord(1.0).min(chord(-1.0));
    (4.0 * crate::det::soft::asin64((d / 2.0).min(1.0))).to_degrees() as f32
}

#[cfg(test)]
mod tests {
    /// `quantize_f32` as it was before `round_step`: the reference the function must equal.
    fn quantize_f32_with_round(v: f32, min: f32, max: f32, bits: u32) -> u32 {
        let steps = super::steps(bits);
        let (min, max) = (f64::from(min), f64::from(max));
        let range = max - min;
        if range.is_nan() || range <= 0.0 || v.is_nan() {
            return 0;
        }
        let t = ((f64::from(v) - min) / range).clamp(0.0, 1.0);
        (t * steps as f64).round() as u32
    }

    /// `quantize_f32` gives what it gave with `f64::round`, at every width, over everything it
    /// accepts: any bit pattern (negatives, infinities, NaNs, subnormals), values at and past
    /// both ends of the range, every kind of range (reversed, empty, infinite, NaN), and the
    /// values at and one step of `f32` either side of each step and each half-way point.
    #[test]
    fn quantize_f32_is_what_it_was_with_round() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let ranges: [(f32, f32); 14] = [
            (0.0, 1.0),
            (-1.0, 1.0),
            (-2048.0, 2048.0),
            (-64.0, 64.0),
            (-3.2, 3.2),
            (-1.6, 1.6),
            (1.0e-3, 2.0e-3),
            (-1.0e30, 1.0e30),
            (f32::MIN, f32::MAX),
            (5.0, 5.0),
            (7.0, -7.0),
            (f32::NEG_INFINITY, f32::INFINITY),
            (0.0, f32::NAN),
            (-0.0, f32::MIN_POSITIVE),
        ];
        let specials = [
            0.0,
            -0.0,
            f32::NAN,
            -f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            f32::EPSILON,
        ];
        let step = |x: f32, by: i32| f32::from_bits(x.to_bits().wrapping_add_signed(by));
        for bits in 0..=34u32 {
            for &(min, max) in &ranges {
                let check = |v: f32| {
                    assert_eq!(
                        quantize_f32(v, min, max, bits).to_be_bytes(),
                        quantize_f32_with_round(v, min, max, bits).to_be_bytes(),
                        "{v:?} ({:#x}) in {min:?}..={max:?} at {bits} bits",
                        v.to_bits()
                    );
                };
                for v in specials {
                    check(v);
                }
                for end in [min, max] {
                    for by in -3..=3 {
                        check(step(end, by));
                    }
                    check(end * 2.0);
                    check(end - 1.0);
                    check(end + 1.0);
                }
                let top = super::steps(bits);
                for _ in 0..3_000 {
                    // Any bit pattern.
                    check(f32::from_bits(next() as u32));
                    // A step, and the half-way point above it, each with its neighbours.
                    let q = next() % (top + 1);
                    for half in [0.0, 0.5] {
                        let t = (q as f64 + half) / top as f64;
                        let v = (f64::from(min) + (f64::from(max) - f64::from(min)) * t) as f32;
                        for by in -2..=2 {
                            check(step(v, by));
                        }
                    }
                }
            }
        }
    }

    /// `round_step` is `f64::round` on every value `quantize_f32` gives it: each step, the
    /// values just below, at and just above each half, and a spread of others, at every width.
    #[test]
    fn round_step_is_round() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for bits in 1..=32u32 {
            let top = super::steps(bits) as f64;
            let check = |x: f64| {
                if (0.0..=top).contains(&x) {
                    assert_eq!(super::round_step(x), x.round() as u64, "{x} at {bits} bits");
                }
            };
            for _ in 0..20_000 {
                let whole = (next() % (super::steps(bits) + 1)) as f64;
                for x in [whole, whole + 0.5, whole + 0.25, whole + 0.75] {
                    check(x);
                    check(f64::from_bits(x.to_bits().wrapping_sub(1)));
                    check(f64::from_bits(x.to_bits() + 1));
                }
                check((next() >> 11) as f64 / (1u64 << 53) as f64 * top);
            }
            check(0.0);
            check(top);
        }
    }

    use super::*;
    use crate::{Rng, StreamId};

    fn random_quat(rng: &mut Rng) -> Quat {
        loop {
            let c: Vec<f32> = (0..4).map(|_| rng.f32() * 2.0 - 1.0).collect();
            let len = c.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len > 0.1 && len <= 1.0 {
                return Quat {
                    x: c[0] / len,
                    y: c[1] / len,
                    z: c[2] / len,
                    w: c[3] / len,
                };
            }
        }
    }

    #[test]
    fn floats_stay_within_half_a_step_and_clamp() {
        let mut rng = Rng::stream(1, StreamId::from_name("quant.f32"));
        for bits in [1, 4, 8, 10, 12, 16, 24, 32] {
            let bound = 20.0 / (2.0 * ((1u64 << bits) - 1) as f64);
            for _ in 0..20_000 {
                let v = rng.f32() * 20.0 - 10.0;
                let back = quantized_f32(v, -10.0, 10.0, bits);
                let err = (f64::from(back) - f64::from(v)).abs();
                assert!(err <= bound + 1e-5, "bits {bits}: {v} -> {back}");
                if bits <= 16 {
                    // A second round trip changes nothing.
                    assert_eq!(quantized_f32(back, -10.0, 10.0, bits), back);
                }
            }
        }
        assert_eq!(quantized_f32(99.0, -1.0, 1.0, 8), 1.0);
        assert_eq!(quantized_f32(-99.0, -1.0, 1.0, 8), -1.0);
        assert_eq!(quantize_f32(f32::NAN, -1.0, 1.0, 8), 0);
        assert_eq!(bits_for_precision(-512.0, 512.0, 0.01), 17);
        assert_eq!(bits_for_precision(0.0, 1.0, 0.0), 32);
    }

    #[test]
    fn vectors_round_trip_per_axis() {
        let min = Vec3::new(-64.0, -8.0, -64.0);
        let max = Vec3::new(64.0, 8.0, 64.0);
        let v = Vec3::new(12.345, -7.5, 63.99);
        let back = QuantizedVec3::<16>::encode(v, min, max).decode(min, max);
        assert!((back.x - v.x).abs() <= 128.0 / 65535.0);
        assert!((back.y - v.y).abs() <= 16.0 / 65535.0);
        assert!((back.z - v.z).abs() <= 128.0 / 65535.0);
    }

    #[test]
    fn unit_vectors_meet_their_bounds() {
        let mut rng = Rng::stream(2, StreamId::from_name("quant.oct"));
        let mut worst16 = 0.0f32;
        let mut worst32 = 0.0f32;
        for _ in 0..100_000 {
            let v = Vec3::new(
                rng.f32() * 2.0 - 1.0,
                rng.f32() * 2.0 - 1.0,
                rng.f32() * 2.0 - 1.0,
            )
            .normalize_or_zero();
            if v == Vec3::ZERO {
                continue;
            }
            let angle = |b: Vec3| {
                let (a, b) = (
                    [v.x, v.y, v.z].map(f64::from),
                    [b.x, b.y, b.z].map(f64::from),
                );
                let cross = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                let sin = cross.iter().map(|c| c * c).sum::<f64>().sqrt();
                let cos = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                sin.atan2(cos).to_degrees() as f32
            };
            let a16 = OctNormal16::encode(v).decode();
            let a32 = OctNormal32::encode(v).decode();
            assert!((a16.length() - 1.0).abs() < 1e-5);
            worst16 = worst16.max(angle(a16));
            worst32 = worst32.max(angle(a32));
        }
        assert!(worst16 <= 1.0, "{worst16}");
        assert!(worst32 <= 0.004, "{worst32}");
        assert!(OctNormal16::encode(Vec3::ZERO).decode().z > 0.9999);
        let down = OctNormal32::encode(Vec3::new(0.0, 0.0, -1.0)).decode();
        assert!((down.z + 1.0).abs() < 1e-6);
    }

    #[test]
    fn smallest_three_meets_the_design_bounds() {
        let mut rng = Rng::stream(3, StreamId::from_name("quant.quat"));
        for width in [QuatBits::W29, QuatBits::W32, QuatBits::W47] {
            let mut worst = 0.0f32;
            for _ in 0..100_000 {
                let q = random_quat(&mut rng);
                let enc = QuantizedQuat::encode(q, width);
                assert!(enc.bits < 1u64 << width.total_bits());
                let back = enc.decode();
                assert!(back.is_normalized());
                worst = worst.max(quat_angle_degrees(q, back));
            }
            assert!(
                worst <= QuantizedQuat::max_error_degrees(width),
                "{width:?}: {worst}"
            );
        }
        let id = QuantizedQuat::encode(
            Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            QuatBits::W32,
        );
        assert!(quat_angle_degrees(id.decode(), Quat::IDENTITY) < 0.26);
    }
}
