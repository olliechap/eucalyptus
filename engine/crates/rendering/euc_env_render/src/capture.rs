//! Sky light capture (ENV-04): the atmosphere's sky as L2 spherical harmonics, for lighting.
//!
//! The GPU pass `env.sky_capture` evaluates the sky the sky pass draws, without the sun and
//! moon discs, in [`SKY_CAPTURE_DIRECTIONS`] directions spread evenly over the sphere
//! ([`sky_capture_direction`]) and projects them onto the nine real SH basis functions
//! ([`SkySh::basis`]). [`capture_sky`] is its CPU reference: the same directions, marched.
//! [`SkySh::hemispheres`] gives the two radiances lighting's `SkyLight` holds.

use std::f32::consts::PI;

use euc_math::Vec3;

use crate::atmosphere::{atmosphere_sky_light, AtmosphereLuts, AtmosphereSky, SkyInputs};

/// Directions the capture samples: one GPU invocation each.
pub const SKY_CAPTURE_DIRECTIONS: u32 = 1_024;
/// Invocations in one workgroup of the capture pass; each workgroup writes one partial sum.
pub(crate) const SKY_CAPTURE_GROUP: u32 = 64;
/// Workgroups in the capture pass.
pub(crate) const SKY_CAPTURE_GROUPS: u32 = SKY_CAPTURE_DIRECTIONS / SKY_CAPTURE_GROUP;
/// The golden ratio's conjugate, `(3 − √5) / 2`: the turn between consecutive directions.
pub(crate) const GOLDEN_TURN: f32 = 0.381_966_02;

/// The `index`th direction of the capture's set: a spherical Fibonacci lattice, `y` stepping
/// evenly from near +1 to near −1 and the azimuth turning by the golden angle, so every
/// direction stands for the same solid angle, `4π / n`.
pub fn sky_capture_direction(index: u32) -> Vec3 {
    let n = SKY_CAPTURE_DIRECTIONS as f32;
    let y = 1.0 - (2.0 * index as f32 + 1.0) / n;
    let ring = (1.0 - y * y).max(0.0).sqrt();
    // The turn kept in [0, 1) so the angle stays small, as the shader computes it.
    let turn = (index as f32 * GOLDEN_TURN).fract();
    let phi = turn * 2.0 * PI;
    Vec3::new(ring * phi.cos(), y, ring * phi.sin())
}

/// Radiance as L2 spherical harmonics: nine RGB coefficients of the real basis
/// ([`SkySh::basis`]), in nits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkySh {
    pub coefficients: [[f32; 3]; 9],
}

/// The cosine lobe's convolution per band: π, 2π/3 and π/4.
const BAND_COSINE: [f32; 9] = [
    PI,
    2.0 * PI / 3.0,
    2.0 * PI / 3.0,
    2.0 * PI / 3.0,
    PI / 4.0,
    PI / 4.0,
    PI / 4.0,
    PI / 4.0,
    PI / 4.0,
];

impl SkySh {
    /// No light.
    pub const ZERO: SkySh = SkySh {
        coefficients: [[0.0; 3]; 9],
    };

    /// The nine real SH basis functions at unit `dir`, in the order `Y00`, `Y1−1` (y),
    /// `Y10` (z), `Y11` (x), `Y2−2` (xy), `Y2−1` (yz), `Y20`, `Y21` (xz), `Y22`.
    pub fn basis(dir: Vec3) -> [f32; 9] {
        let (x, y, z) = (dir.x, dir.y, dir.z);
        [
            0.282_094_8,
            0.488_602_5 * y,
            0.488_602_5 * z,
            0.488_602_5 * x,
            1.092_548_4 * x * y,
            1.092_548_4 * y * z,
            0.315_391_57 * (3.0 * z * z - 1.0),
            1.092_548_4 * x * z,
            0.546_274_2 * (x * x - y * y),
        ]
    }

    /// Projects radiance samples taken over directions that cover the sphere evenly (each
    /// weighs `4π / n`, `n` the number of samples). No samples give [`SkySh::ZERO`].
    pub fn project(samples: impl IntoIterator<Item = (Vec3, [f32; 3])>) -> SkySh {
        let mut sums = [[0.0f64; 3]; 9];
        let mut n = 0u32;
        for (dir, radiance) in samples {
            for (sum, y) in sums.iter_mut().zip(Self::basis(dir)) {
                for c in 0..3 {
                    sum[c] += f64::from(radiance[c]) * f64::from(y);
                }
            }
            n += 1;
        }
        if n == 0 {
            return SkySh::ZERO;
        }
        let weight = 4.0 * std::f64::consts::PI / f64::from(n);
        SkySh {
            coefficients: sums.map(|sum| sum.map(|v| (v * weight) as f32)),
        }
    }

    /// Radiance toward the eye from unit direction `dir`.
    pub fn radiance(&self, dir: Vec3) -> [f32; 3] {
        let mut out = [0.0; 3];
        for (coefficient, y) in self.coefficients.iter().zip(Self::basis(dir)) {
            for c in 0..3 {
                out[c] += coefficient[c] * y;
            }
        }
        out
    }

    /// Irradiance in lux on a surface facing unit `normal`: the radiance convolved with the
    /// clamped cosine lobe.
    pub fn irradiance(&self, normal: Vec3) -> [f32; 3] {
        let mut out = [0.0; 3];
        for ((coefficient, y), a) in self
            .coefficients
            .iter()
            .zip(Self::basis(normal))
            .zip(BAND_COSINE)
        {
            for c in 0..3 {
                out[c] += coefficient[c] * y * a;
            }
        }
        out.map(|v| v.max(0.0))
    }

    /// The cosine-weighted mean radiance over the upper and the lower hemisphere, about world
    /// +Y: what lighting's `SkyLight` holds as its upper and lower hemisphere colours (at an
    /// intensity scale of 1), so a surface facing up or down receives what the captured sky
    /// gives it.
    pub fn hemispheres(&self) -> ([f32; 3], [f32; 3]) {
        let up = self.irradiance(Vec3::Y).map(|e| e / PI);
        let down = self.irradiance(-Vec3::Y).map(|e| e / PI);
        (up, down)
    }
}

/// CPU reference of the capture: the sky without the discs ([`atmosphere_sky_light`]) for an
/// eye `altitude_km` above the ground, marched with `steps` samples in every direction of the
/// capture's set and projected.
pub fn capture_sky(
    sky: &AtmosphereSky,
    inputs: &SkyInputs,
    luts: &AtmosphereLuts,
    altitude_km: f32,
    steps: u32,
) -> SkySh {
    let lights = sky.lights(inputs);
    SkySh::project((0..SKY_CAPTURE_DIRECTIONS).map(|i| {
        let dir = sky_capture_direction(i);
        (
            dir,
            atmosphere_sky_light(luts, &lights, altitude_km, dir, steps),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tolerance: f32) -> bool {
        (a - b).abs() <= tolerance * a.abs().max(b.abs()).max(1e-6)
    }

    #[test]
    fn the_directions_are_unit_and_cover_the_sphere_evenly() {
        let mut mean = Vec3::ZERO;
        let mut up = 0;
        for i in 0..SKY_CAPTURE_DIRECTIONS {
            let d = sky_capture_direction(i);
            assert!((d.length() - 1.0).abs() < 1e-5, "{i}: {d:?}");
            mean += d;
            up += u32::from(d.y > 0.0);
        }
        mean *= 1.0 / SKY_CAPTURE_DIRECTIONS as f32;
        assert!(mean.length() < 2e-3, "{mean:?}");
        assert_eq!(up, SKY_CAPTURE_DIRECTIONS / 2);
    }

    fn even(f: impl Fn(Vec3) -> [f32; 3]) -> SkySh {
        SkySh::project((0..SKY_CAPTURE_DIRECTIONS).map(|i| {
            let d = sky_capture_direction(i);
            (d, f(d))
        }))
    }

    #[test]
    fn a_constant_sky_is_its_first_coefficient() {
        let sh = even(|_| [2.0, 1.0, 0.5]);
        // ∫ L Y00 dω = L √(4π).
        let dc = (4.0 * PI).sqrt();
        for c in 0..3 {
            assert!(close(sh.coefficients[0][c], [2.0, 1.0, 0.5][c] * dc, 1e-4));
        }
        for band in &sh.coefficients[1..] {
            assert!(band.iter().all(|v| v.abs() < 2e-3), "{band:?}");
        }
        let dir = Vec3::new(0.3, -0.5, 0.8).normalize_or_zero();
        let back = sh.radiance(dir);
        assert!(
            close(back[0], 2.0, 2e-3) && close(back[2], 0.5, 2e-3),
            "{back:?}"
        );
        // A constant L gives πL on any surface, and both hemispheres are L.
        let e = sh.irradiance(dir);
        assert!(close(e[1], PI, 2e-3), "{e:?}");
        let (upper, lower) = sh.hemispheres();
        for c in 0..3 {
            assert!(close(upper[c], [2.0, 1.0, 0.5][c], 2e-3));
            assert!(close(lower[c], [2.0, 1.0, 0.5][c], 2e-3));
        }
    }

    #[test]
    fn a_cosine_sky_gives_the_analytic_irradiance() {
        // L(ω) = max(ω·up, 0): irradiance facing up is 2π/3 exactly; L2 holds a clamped cosine
        // to within a few percent.
        let sh = even(|d| [d.y.max(0.0); 3]);
        let up = sh.irradiance(Vec3::Y)[0];
        assert!(close(up, 2.0 * PI / 3.0, 0.03), "{up}");
        let down = sh.irradiance(-Vec3::Y)[0];
        assert!(down < 0.05, "{down}");
        let (upper, lower) = sh.hemispheres();
        assert!(upper[0] > 10.0 * lower[0].max(1e-3), "{upper:?} {lower:?}");
        // A linear sky (L = 1 + ω·x) is exact in L1: irradiance facing x is π + 2π/3.
        let tilted = even(|d| [1.0 + d.x; 3]);
        let e = tilted.irradiance(Vec3::X)[0];
        assert!(close(e, PI + 2.0 * PI / 3.0, 1e-3), "{e}");
    }

    #[test]
    fn the_reference_sees_day_and_night_and_the_lit_ground() {
        let sky = AtmosphereSky::default();
        let luts = AtmosphereLuts::build(&sky.params);
        let day = SkyInputs::default();
        let night = SkyInputs {
            to_sun: Vec3::new(0.3, -0.5, 0.2).normalize_or_zero(),
            ..SkyInputs::default()
        };
        let lit = capture_sky(&sky, &day, &luts, 0.002, 12);
        let dark = capture_sky(&sky, &night, &luts, 0.002, 12);
        let (day_up, day_down) = lit.hemispheres();
        let (night_up, _) = dark.hemispheres();
        assert!(
            day_up[1] > 100.0 * night_up[1].max(1e-6),
            "{day_up:?} {night_up:?}"
        );
        // The day sky is blue overhead; below is the sunlit ground, about as bright as
        // straight down shows it (the air near the horizon adds a little).
        assert!(day_up[2] > day_up[0], "{day_up:?}");
        let lights = sky.lights(&day);
        let ground = atmosphere_sky_light(&luts, &lights, 0.002, -Vec3::Y, 12);
        assert!(
            close(day_down[1], ground[1], 0.1),
            "{day_down:?} {ground:?}"
        );
    }
}
