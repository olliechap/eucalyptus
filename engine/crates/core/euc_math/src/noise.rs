//! Seeded coherent noise (module spec item 12): value, gradient (improved Perlin) and simplex
//! noise in 2D and 3D, fBm and domain warping, for terrain, VFX, weather and procedural
//! generation.
//!
//! Lattice gradients come from an integer hash of the cell coordinates keyed by the seed, not a
//! permutation table, so a field never repeats and needs no memory. Nothing here allocates.
//! Every function returns a value in [−1, 1]; gradient and simplex noise are 0 on lattice
//! points. The simplex functions are classic simplex noise (Perlin 2001, whose patent ran out in
//! 2022) in Gustavson's formulation; OpenSimplex2, Worley noise, `f64` inputs and the 8-wide
//! batch API are still to do.

use crate::{mix64, Vec2, Vec3};

/// A noise field. Equal seeds give equal fields on every platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Noise {
    key: u64,
}

/// Unit gradients for 2D noise: the axes and the diagonals.
const GRAD2: [(f32, f32); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    (-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    (FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
    (-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
];

/// Unit gradients for 3D noise: the twelve cube-edge directions (Perlin 2002), with four of
/// them repeated so a hash picks one with a mask.
const GRAD3: [(f32, f32, f32); 16] = {
    const S: f32 = FRAC_1_SQRT_2;
    [
        (S, S, 0.0),
        (-S, S, 0.0),
        (S, -S, 0.0),
        (-S, -S, 0.0),
        (S, 0.0, S),
        (-S, 0.0, S),
        (S, 0.0, -S),
        (-S, 0.0, -S),
        (0.0, S, S),
        (0.0, -S, S),
        (0.0, S, -S),
        (0.0, -S, -S),
        (S, S, 0.0),
        (-S, S, 0.0),
        (0.0, -S, S),
        (0.0, -S, -S),
    ]
};

const FRAC_1_SQRT_2: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Perlin noise with unit gradients stays within ±√N/2 in N dimensions; these scale it to ±1.
const PERLIN2_SCALE: f32 = std::f32::consts::SQRT_2;
const PERLIN3_SCALE: f32 = 1.154_700_5;
/// The simplex sums peak near 1/99.2 (2D) and 1/46.2 (3D) over 4 million samples; these scale
/// them to about ±1, and the clamp catches any rarer peak.
const SIMPLEX2_SCALE: f32 = 99.2;
const SIMPLEX3_SCALE: f32 = 46.0;

/// Constants that spread each axis before the hash mixes them.
const AXIS: [u64; 3] = [
    0x9e37_79b9_7f4a_7c15,
    0xc2b2_ae3d_27d4_eb4f,
    0x1656_67b1_9e37_79f9,
];

impl Noise {
    pub fn new(seed: u64) -> Self {
        Self {
            key: mix64(seed ^ 0x6e6f_6973_655f_6b65),
        }
    }

    /// The same field under another key, for octaves and warp offsets.
    fn derived(self, n: u64) -> Self {
        Self {
            key: mix64(self.key.wrapping_add(n.wrapping_mul(AXIS[0]))),
        }
    }

    fn hash2(self, x: i32, y: i32) -> u64 {
        mix64(
            self.key
                ^ (x as u32 as u64).wrapping_mul(AXIS[0])
                ^ (y as u32 as u64).wrapping_mul(AXIS[1]),
        )
    }

    fn hash3(self, x: i32, y: i32, z: i32) -> u64 {
        mix64(
            self.key
                ^ (x as u32 as u64).wrapping_mul(AXIS[0])
                ^ (y as u32 as u64).wrapping_mul(AXIS[1])
                ^ (z as u32 as u64).wrapping_mul(AXIS[2]),
        )
    }

    fn grad2(self, x: i32, y: i32, dx: f32, dy: f32) -> f32 {
        let (gx, gy) = GRAD2[(self.hash2(x, y) >> 61) as usize];
        gx * dx + gy * dy
    }

    fn grad3(self, x: i32, y: i32, z: i32, dx: f32, dy: f32, dz: f32) -> f32 {
        let (gx, gy, gz) = GRAD3[(self.hash3(x, y, z) >> 60) as usize];
        gx * dx + gy * dy + gz * dz
    }

    /// Value noise: a hashed value at each lattice point, blended with the quintic fade.
    pub fn value2(&self, p: Vec2) -> f32 {
        let (x0, fx) = cell(p.x);
        let (y0, fy) = cell(p.y);
        let value = |x, y| (self.hash2(x, y) >> 40) as f32 / (1u32 << 23) as f32 - 1.0;
        let (u, v) = (fade(fx), fade(fy));
        let bottom = lerp(value(x0, y0), value(x0 + 1, y0), u);
        let top = lerp(value(x0, y0 + 1), value(x0 + 1, y0 + 1), u);
        lerp(bottom, top, v).clamp(-1.0, 1.0)
    }

    /// Gradient noise (improved Perlin: quintic fade, fixed gradient set).
    pub fn perlin2(&self, p: Vec2) -> f32 {
        let (x0, fx) = cell(p.x);
        let (y0, fy) = cell(p.y);
        let (u, v) = (fade(fx), fade(fy));
        let bottom = lerp(
            self.grad2(x0, y0, fx, fy),
            self.grad2(x0 + 1, y0, fx - 1.0, fy),
            u,
        );
        let top = lerp(
            self.grad2(x0, y0 + 1, fx, fy - 1.0),
            self.grad2(x0 + 1, y0 + 1, fx - 1.0, fy - 1.0),
            u,
        );
        (lerp(bottom, top, v) * PERLIN2_SCALE).clamp(-1.0, 1.0)
    }

    pub fn perlin3(&self, p: Vec3) -> f32 {
        let (x0, fx) = cell(p.x);
        let (y0, fy) = cell(p.y);
        let (z0, fz) = cell(p.z);
        let (u, v, w) = (fade(fx), fade(fy), fade(fz));
        let corner = |i: i32, j: i32, k: i32| {
            self.grad3(
                x0 + i,
                y0 + j,
                z0 + k,
                fx - i as f32,
                fy - j as f32,
                fz - k as f32,
            )
        };
        let near = lerp(
            lerp(corner(0, 0, 0), corner(1, 0, 0), u),
            lerp(corner(0, 1, 0), corner(1, 1, 0), u),
            v,
        );
        let far = lerp(
            lerp(corner(0, 0, 1), corner(1, 0, 1), u),
            lerp(corner(0, 1, 1), corner(1, 1, 1), u),
            v,
        );
        (lerp(near, far, w) * PERLIN3_SCALE).clamp(-1.0, 1.0)
    }

    /// Simplex noise on the triangle lattice.
    pub fn simplex2(&self, p: Vec2) -> f32 {
        const F2: f32 = 0.366_025_42; // (√3 − 1) / 2
        const G2: f32 = 0.211_324_87; // (3 − √3) / 6
        let s = (p.x + p.y) * F2;
        let (i, j) = ((p.x + s).floor() as i32, (p.y + s).floor() as i32);
        let t = (i + j) as f32 * G2;
        let (x0, y0) = (p.x - (i as f32 - t), p.y - (j as f32 - t));
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let corners = [
            (0, 0, x0, y0),
            (i1, j1, x0 - i1 as f32 + G2, y0 - j1 as f32 + G2),
            (1, 1, x0 - 1.0 + 2.0 * G2, y0 - 1.0 + 2.0 * G2),
        ];
        let mut sum = 0.0;
        for (di, dj, dx, dy) in corners {
            let falloff = 0.5 - dx * dx - dy * dy;
            if falloff > 0.0 {
                let f2 = falloff * falloff;
                sum += f2 * f2 * self.grad2(i + di, j + dj, dx, dy);
            }
        }
        (sum * SIMPLEX2_SCALE).clamp(-1.0, 1.0)
    }

    /// Simplex noise on the tetrahedral lattice.
    pub fn simplex3(&self, p: Vec3) -> f32 {
        const F3: f32 = 1.0 / 3.0;
        const G3: f32 = 1.0 / 6.0;
        let s = (p.x + p.y + p.z) * F3;
        let (i, j, k) = (
            (p.x + s).floor() as i32,
            (p.y + s).floor() as i32,
            (p.z + s).floor() as i32,
        );
        let t = (i + j + k) as f32 * G3;
        let (x0, y0, z0) = (
            p.x - (i as f32 - t),
            p.y - (j as f32 - t),
            p.z - (k as f32 - t),
        );
        // The two middle corners of the tetrahedron that holds the point.
        let ((i1, j1, k1), (i2, j2, k2)) = if x0 >= y0 {
            if y0 >= z0 {
                ((1, 0, 0), (1, 1, 0))
            } else if x0 >= z0 {
                ((1, 0, 0), (1, 0, 1))
            } else {
                ((0, 0, 1), (1, 0, 1))
            }
        } else if y0 < z0 {
            ((0, 0, 1), (0, 1, 1))
        } else if x0 < z0 {
            ((0, 1, 0), (0, 1, 1))
        } else {
            ((0, 1, 0), (1, 1, 0))
        };
        let corner = |di: i32, dj: i32, dk: i32, n: f32| {
            (
                di,
                dj,
                dk,
                x0 - di as f32 + n * G3,
                y0 - dj as f32 + n * G3,
                z0 - dk as f32 + n * G3,
            )
        };
        let corners = [
            corner(0, 0, 0, 0.0),
            corner(i1, j1, k1, 1.0),
            corner(i2, j2, k2, 2.0),
            corner(1, 1, 1, 3.0),
        ];
        let mut sum = 0.0;
        for (di, dj, dk, dx, dy, dz) in corners {
            let falloff = 0.6 - dx * dx - dy * dy - dz * dz;
            if falloff > 0.0 {
                let f2 = falloff * falloff;
                sum += f2 * f2 * self.grad3(i + di, j + dj, k + dk, dx, dy, dz);
            }
        }
        (sum * SIMPLEX3_SCALE).clamp(-1.0, 1.0)
    }

    /// Fractal Brownian motion over [`simplex3`](Self::simplex3): `octaves` layers, each
    /// `lacunarity` times the frequency and `gain` times the amplitude of the last, under its own
    /// key. The sum is divided by the total amplitude, so it stays in [−1, 1].
    pub fn fbm3(&self, p: Vec3, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
        let (mut sum, mut total) = (0.0, 0.0);
        let (mut frequency, mut amplitude) = (1.0, 1.0);
        for octave in 0..octaves {
            let layer = self.derived(u64::from(octave) + 1);
            sum += amplitude * layer.simplex3(p * frequency);
            total += amplitude;
            frequency *= lacunarity;
            amplitude *= gain;
        }
        if total > 0.0 {
            (sum / total).clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }

    /// Domain warping: `p` moved by up to `amplitude` on each axis, by three more simplex
    /// fields sampled at `p * frequency`. Sample another field at the result to bend it.
    pub fn domain_warp3(&self, p: Vec3, amplitude: f32, frequency: f32) -> Vec3 {
        let q = p * frequency;
        let axis = |n: u64| self.derived(0x7761_7270 + n).simplex3(q) * amplitude;
        p + Vec3::new(axis(0), axis(1), axis(2))
    }
}

/// The lattice cell holding `x`, and the offset into it in [0, 1).
fn cell(x: f32) -> (i32, f32) {
    let floor = x.floor();
    (floor as i32, x - floor)
}

/// Perlin's quintic fade, 6t⁵ − 15t⁴ + 10t³: zero first and second derivatives at 0 and 1.
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, StreamId};

    /// Sixteen points spread over cells, negative coordinates and a far one.
    fn points() -> [Vec3; 16] {
        let mut rng = Rng::stream(3, StreamId::from_name("euc.math.noise.golden"));
        let mut out = [Vec3::ZERO; 16];
        for (n, point) in out.iter_mut().enumerate() {
            let reach = if n == 15 { 5_000.0 } else { 20.0 };
            let mut coord = || (rng.f32() * 2.0 - 1.0) * reach;
            *point = Vec3::new(coord(), coord(), coord());
        }
        out
    }

    type Field = fn(&Noise, Vec3) -> f32;

    fn fields() -> [(&'static str, Field); 7] {
        [
            ("value2", |n, p| n.value2(Vec2::new(p.x, p.y))),
            ("perlin2", |n, p| n.perlin2(Vec2::new(p.x, p.y))),
            ("perlin3", |n, p| n.perlin3(p)),
            ("simplex2", |n, p| n.simplex2(Vec2::new(p.x, p.y))),
            ("simplex3", |n, p| n.simplex3(p)),
            ("fbm3", |n, p| n.fbm3(p, 5, 2.0, 0.5)),
            ("warp3", |n, p| n.domain_warp3(p, 4.0, 0.25).x),
        ]
    }

    /// Seed 42 at [`points`]. These pin the fields: a change here changes every generated world.
    const GOLDEN: [(&str, [f32; 16]); 7] = [
        (
            "value2",
            [
                0.43945232,
                -0.21373081,
                -0.25129622,
                0.4699093,
                -0.07470092,
                -0.47079834,
                0.3754397,
                0.28126606,
                0.41307756,
                0.44447142,
                0.5292395,
                -0.40965602,
                0.6945359,
                0.5286451,
                0.8059751,
                -0.2784223,
            ],
        ),
        (
            "perlin2",
            [
                0.053032577,
                -0.067068234,
                0.415545,
                -0.3643119,
                -0.12677106,
                0.19734539,
                0.6728435,
                0.18651003,
                0.21960679,
                -0.5940741,
                0.04307374,
                -0.0135948025,
                0.08762422,
                -0.23605473,
                -0.17510411,
                -0.3111909,
            ],
        ),
        (
            "perlin3",
            [
                -0.15356834,
                0.19324082,
                0.37762728,
                0.036483493,
                -0.032890234,
                0.22934617,
                0.08059466,
                0.38578263,
                -0.5368781,
                -0.016811173,
                0.20177883,
                -0.13664992,
                0.2889983,
                0.21707621,
                0.09415489,
                -0.20726351,
            ],
        ),
        (
            "simplex2",
            [
                -0.65165466,
                0.21344933,
                0.8471166,
                -0.051797736,
                0.12559913,
                -0.564471,
                0.6105435,
                0.41833556,
                -0.537511,
                -0.1049971,
                -0.06327759,
                -0.3160757,
                0.40691432,
                0.74080545,
                0.6796713,
                0.6491966,
            ],
        ),
        (
            "simplex3",
            [
                0.049300272,
                -0.40340155,
                -0.22415528,
                0.44805622,
                0.16239199,
                0.50990635,
                -0.62010336,
                -0.39251503,
                0.20125823,
                -0.1636729,
                0.12893042,
                -0.9402772,
                0.026786957,
                0.49891788,
                -0.30055723,
                -0.63987124,
            ],
        ),
        (
            "fbm3",
            [
                0.50085443,
                -0.089988306,
                -0.0041951085,
                -0.29993248,
                0.119325794,
                -0.35115492,
                -0.13228522,
                0.25556722,
                -0.46163756,
                -0.11871678,
                0.18737069,
                0.23816766,
                -0.09190523,
                -1.405564e-5,
                -0.06414757,
                -0.0027827756,
            ],
        ),
        (
            "warp3",
            [
                11.655357,
                9.549855,
                3.9639342,
                14.033144,
                -14.785477,
                -19.857088,
                -4.0769486,
                1.3671131,
                -11.5506935,
                11.514231,
                -2.9252522,
                7.1568394,
                -8.66406,
                14.272154,
                -15.737272,
                -4567.3594,
            ],
        ),
    ];

    #[test]
    fn golden_values() {
        let noise = Noise::new(42);
        for ((name, field), (golden_name, golden)) in fields().into_iter().zip(GOLDEN) {
            assert_eq!(name, golden_name);
            for (n, (point, want)) in points().iter().zip(golden).enumerate() {
                assert_eq!(field(&noise, *point), want, "{name} at point {n}");
            }
        }
    }

    #[test]
    fn noise_in_range() {
        let mut rng = Rng::stream(5, StreamId::from_name("euc.math.noise.range"));
        let noise = Noise::new(7);
        let mut peaks = [0.0_f32; 6];
        for _ in 0..100_000 {
            let mut coord = || (rng.f32() * 2.0 - 1.0) * 1_000.0;
            let point = Vec3::new(coord(), coord(), coord());
            for (peak, (name, field)) in peaks.iter_mut().zip(&fields()[..6]) {
                let value = field(&noise, point);
                assert!((-1.0..=1.0).contains(&value), "{name}({point:?}) = {value}");
                *peak = peak.max(value.abs());
            }
        }
        for (peak, (name, _)) in peaks.iter().zip(fields()) {
            assert!(*peak > 0.5, "{name} uses its range: peak {peak}");
        }
    }

    #[test]
    fn same_seed_same_field() {
        let (a, b, other) = (Noise::new(9), Noise::new(9), Noise::new(10));
        let mut differs = 0;
        for point in points() {
            for (name, field) in fields() {
                assert_eq!(field(&a, point), field(&b, point), "{name}");
                differs += usize::from(field(&a, point) != field(&other, point));
            }
        }
        assert!(
            differs > 100,
            "another seed gives another field: {differs} of 112 differ"
        );
    }

    #[test]
    fn gradient_noise_is_zero_on_the_lattice_and_continuous() {
        let noise = Noise::new(1);
        for (x, y, z) in [(0.0, 0.0, 0.0), (3.0, -2.0, 7.0), (-11.0, 5.0, -1.0)] {
            assert_eq!(noise.perlin2(Vec2::new(x, y)), 0.0);
            assert_eq!(noise.perlin3(Vec3::new(x, y, z)), 0.0);
        }
        let step = 1e-3;
        for point in points().iter().take(15) {
            let near = *point + Vec3::new(step, step, step);
            for (name, field) in &fields()[..5] {
                let jump = (field(&noise, *point) - field(&noise, near)).abs();
                assert!(jump < 0.05, "{name} jumps {jump} over {step}");
            }
        }
    }
}
