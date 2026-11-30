//! The error-bound report: every approximation in this crate with the bound its tests hold it
//! to (MATH-05). Strict-mode transcendentals are measured in `f32` ulps against the platform's
//! `f64` functions rounded to `f32`; quantisers in degrees of a round trip. The tests here
//! measure each row at 10⁶ random inputs, and at 10⁷ in the `#[ignore]`d long run.

use crate::quant::QuantizedQuat;
use crate::QuatBits;

/// What a bound is measured in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundUnit {
    /// Units in the last place of the `f32` result.
    Ulp,
    /// The angle between the input and its round trip, in degrees.
    Degrees,
    /// The largest distance on any axis between the input and its round trip, in metres.
    Metres,
}

/// One approximation and its tested bound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ErrorBound {
    /// The function, as called: `det::exp`, `OctNormal16`, `QuantizedQuat::W32`.
    pub function: &'static str,
    /// The inputs the bound is tested over.
    pub domain: &'static str,
    pub unit: BoundUnit,
    /// The worst error allowed: no tested input exceeds it.
    pub bound: f64,
}

const fn ulp(function: &'static str, domain: &'static str) -> ErrorBound {
    ErrorBound {
        function,
        domain,
        unit: BoundUnit::Ulp,
        bound: 1.0,
    }
}

const fn degrees(function: &'static str, domain: &'static str, bound: f64) -> ErrorBound {
    ErrorBound {
        function,
        domain,
        unit: BoundUnit::Degrees,
        bound,
    }
}

const fn metres(function: &'static str, domain: &'static str, bound: f64) -> ErrorBound {
    ErrorBound {
        function,
        domain,
        unit: BoundUnit::Metres,
        bound,
    }
}

const BOUNDS: &[ErrorBound] = &[
    ulp("det::sin", "strict mode, |x| <= 1000"),
    ulp("det::cos", "strict mode, |x| <= 1000"),
    ulp("det::tan", "strict mode, |x| <= 1000"),
    ulp("det::asin", "strict mode, |x| <= 1"),
    ulp("det::acos", "strict mode, |x| <= 1"),
    ulp("det::atan2", "strict mode, |x|, |y| <= 1000"),
    ulp("det::exp", "strict mode, every finite f32"),
    ulp("det::ln", "strict mode, every positive finite f32"),
    ulp("det::pow", "strict mode, 0 < x <= 100, |y| <= 10"),
    degrees("OctNormal16", "unit vectors", 1.0),
    degrees("OctNormal32", "unit vectors", 0.004),
    degrees(
        "QuantizedQuat::W29",
        "unit quaternions",
        QuantizedQuat::max_error_degrees(QuatBits::W29) as f64,
    ),
    degrees(
        "QuantizedQuat::W32",
        "unit quaternions",
        QuantizedQuat::max_error_degrees(QuatBits::W32) as f64,
    ),
    degrees(
        "QuantizedQuat::W47",
        "unit quaternions",
        QuantizedQuat::max_error_degrees(QuatBits::W47) as f64,
    ),
    // Half a horizontal step of a 128 m cell (the vertical step is finer), plus the f64
    // rounding of the decoded sum.
    metres(
        "QuantizedWorldPos::U16",
        "a 128 m cell within 100 km of the world origin, any axis",
        0.00098,
    ),
    metres(
        "QuantizedWorldPos::U24",
        "a 128 m cell within 100 km of the world origin, any axis",
        4.0e-6,
    ),
];

/// Every approximation's tested error bound, the rows `math.error_bounds` serves.
pub fn error_bounds() -> &'static [ErrorBound] {
    BOUNDS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::soft;
    use crate::quant::quat_angle_degrees;
    use crate::{
        CellFrame, DVec3, OctNormal16, OctNormal32, QuantBits, Quat, Rng, StreamId, Vec3, WorldPos,
    };

    /// The distance between two `f32`s in ulps; 0 when both are NaN.
    fn ulps(a: f32, b: f32) -> f64 {
        if a.is_nan() && b.is_nan() {
            return 0.0;
        }
        let ordered = |v: f32| {
            let bits = i64::from(v.to_bits());
            if bits & 0x8000_0000 != 0 {
                -(bits & 0x7fff_ffff)
            } else {
                bits
            }
        };
        (ordered(a) - ordered(b)).unsigned_abs() as f64
    }

    fn unit_vec(rng: &mut Rng) -> Vec3 {
        loop {
            let v = Vec3::new(
                rng.f32() * 2.0 - 1.0,
                rng.f32() * 2.0 - 1.0,
                rng.f32() * 2.0 - 1.0,
            );
            let len = v.length();
            if len > 0.1 && len <= 1.0 {
                return v / len;
            }
        }
    }

    fn vec_degrees(a: Vec3, b: Vec3) -> f64 {
        let (a, b) = (
            [a.x, a.y, a.z].map(f64::from),
            [b.x, b.y, b.z].map(f64::from),
        );
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let sin = cross.iter().map(|c| c * c).sum::<f64>().sqrt();
        let cos = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        sin.atan2(cos).to_degrees()
    }

    fn quat(rng: &mut Rng) -> Quat {
        loop {
            let c = [0; 4].map(|_| rng.f32() * 2.0 - 1.0);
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

    /// The worst axis of a position's round trip through a random 128 m cell of a world that
    /// reaches 100 km from its origin, heights within the cell frame's ±2,048 m.
    fn world_pos_metres(rng: &mut Rng, bits: QuantBits) -> f64 {
        let cell = |rng: &mut Rng| (f64::from(rng.range_u32(0..1_562)) - 781.0) * 128.0;
        let origin = DVec3::new(cell(rng), rng.f64() * 2_000.0 - 500.0, cell(rng));
        let frame = CellFrame::new(WorldPos(origin), 128.0).expect("a finite frame");
        let pos = WorldPos(DVec3::new(
            origin.x + rng.f64() * 128.0,
            origin.y + (rng.f64() * 2.0 - 1.0) * 2_048.0,
            origin.z + rng.f64() * 128.0,
        ));
        let back = pos.encode(&frame, bits).decode(&frame);
        (back.0.x - pos.0.x)
            .abs()
            .max((back.0.y - pos.0.y).abs())
            .max((back.0.z - pos.0.z).abs())
    }

    /// A positive finite `f32` with uniformly random bits, so every binade is sampled alike.
    fn positive(rng: &mut Rng) -> f32 {
        loop {
            let v = f32::from_bits(rng.next_u32() & 0x7fff_ffff);
            if v.is_finite() && v > 0.0 {
                return v;
            }
        }
    }

    /// The worst error of `row`'s function over `samples` random inputs.
    fn measure(row: &ErrorBound, samples: u64) -> f64 {
        let mut rng = Rng::stream(11, StreamId::from_name(row.function));
        let mut worst = 0.0f64;
        let range = |rng: &mut Rng, r: f32| (rng.f32() * 2.0 - 1.0) * r;
        for _ in 0..samples {
            let e = match row.function {
                "det::sin" => {
                    let x = range(&mut rng, 1000.0);
                    ulps(soft::sin(x), f64::from(x).sin() as f32)
                }
                "det::cos" => {
                    let x = range(&mut rng, 1000.0);
                    ulps(soft::cos(x), f64::from(x).cos() as f32)
                }
                "det::tan" => {
                    let x = range(&mut rng, 1000.0);
                    ulps(soft::tan(x), f64::from(x).tan() as f32)
                }
                "det::asin" => {
                    let x = range(&mut rng, 1.0);
                    ulps(soft::asin(x), f64::from(x).asin() as f32)
                }
                "det::acos" => {
                    let x = range(&mut rng, 1.0);
                    ulps(soft::acos(x), f64::from(x).acos() as f32)
                }
                "det::atan2" => {
                    let (y, x) = (range(&mut rng, 1000.0), range(&mut rng, 1000.0));
                    ulps(soft::atan2(y, x), f64::from(y).atan2(f64::from(x)) as f32)
                }
                "det::exp" => {
                    let x = range(&mut rng, 104.0);
                    ulps(soft::exp(x), f64::from(x).exp() as f32)
                }
                "det::ln" => {
                    let x = positive(&mut rng);
                    ulps(soft::ln(x), f64::from(x).ln() as f32)
                }
                "det::pow" => {
                    let x = 100.0 - rng.f32() * 100.0;
                    let y = range(&mut rng, 10.0);
                    ulps(soft::pow(x, y), f64::from(x).powf(f64::from(y)) as f32)
                }
                "OctNormal16" => {
                    let v = unit_vec(&mut rng);
                    vec_degrees(v, OctNormal16::encode(v).decode())
                }
                "OctNormal32" => {
                    let v = unit_vec(&mut rng);
                    vec_degrees(v, OctNormal32::encode(v).decode())
                }
                "QuantizedWorldPos::U16" => world_pos_metres(&mut rng, QuantBits::U16),
                "QuantizedWorldPos::U24" => world_pos_metres(&mut rng, QuantBits::U24),
                q => {
                    let width = match q {
                        "QuantizedQuat::W29" => QuatBits::W29,
                        "QuantizedQuat::W32" => QuatBits::W32,
                        "QuantizedQuat::W47" => QuatBits::W47,
                        other => panic!("no measure for {other}"),
                    };
                    let q = quat(&mut rng);
                    let back = QuantizedQuat::encode(q, width).decode();
                    f64::from(quat_angle_degrees(q, back))
                }
            };
            worst = worst.max(e);
        }
        worst
    }

    fn check(samples: u64) {
        for row in error_bounds() {
            let worst = measure(row, samples);
            println!("{:<20} worst {worst:.6} bound {}", row.function, row.bound);
            assert!(
                worst <= row.bound,
                "{} over {}: {worst} > {}",
                row.function,
                row.domain,
                row.bound
            );
        }
    }

    #[test]
    fn every_bound_holds_at_a_million_inputs() {
        check(1_000_000);
    }

    #[test]
    #[ignore = "the long run: 10^7 inputs per row"]
    fn every_bound_holds_at_ten_million_inputs() {
        check(10_000_000);
    }

    #[test]
    fn every_row_names_a_measured_function() {
        let names: Vec<&str> = error_bounds().iter().map(|r| r.function).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "a function is listed twice");
        for row in error_bounds() {
            assert!(row.bound > 0.0 && row.bound.is_finite(), "{row:?}");
            measure(row, 1);
        }
    }
}
