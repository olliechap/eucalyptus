//! Sky light capture (ENV-04): the atmosphere's sky as L2 spherical harmonics, for lighting.
//!
//! The GPU pass `env.sky_capture` evaluates the sky the sky pass draws, without the sun and
//! moon discs, in [`SKY_CAPTURE_DIRECTIONS`] directions spread evenly over the sphere
//! ([`sky_capture_direction`]) and projects them onto the nine real SH basis functions
//! ([`SkySh::basis`]). [`capture_sky`] is its CPU reference: the same directions, marched.
//! [`SkySh::hemispheres`] gives the two radiances lighting's `SkyLight` holds.
//!
//! The sky cubemap (ENV-14): `env.sky_cubemap` draws the same sky into a
//! [`SKY_CUBEMAP_SIZE`]² cube a face a frame, every mip prefiltered for GGX roughness
//! ([`cube_mip_roughness`]) as lighting's split-sum specular expects. [`cube_face_direction`]
//! is the GPU's face convention and [`prefilter_sky`] the CPU twin of a prefiltered texel.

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

/// Texels across a face of the sky cubemap's sharpest mip.
pub const SKY_CUBEMAP_SIZE: u32 = 128;
/// Mips of the sky cubemap: 128² down to 1².
pub const SKY_CUBEMAP_MIPS: u32 = 8;
/// GGX samples per prefiltered texel.
pub const SKY_PREFILTER_SAMPLES: u32 = 64;

/// The unit direction through `(u, v)` (each 0 to 1, `v` down the face's rows) of cube face
/// `face`: 0 to 5 are +X, −X, +Y, −Y, +Z and −Z, laid out as Vulkan, D3D and so wgpu sample a
/// cube texture.
pub fn cube_face_direction(face: u32, u: f32, v: f32) -> Vec3 {
    let s = 2.0 * u - 1.0;
    let t = 2.0 * v - 1.0;
    let d = match face {
        0 => Vec3::new(1.0, -t, -s),
        1 => Vec3::new(-1.0, -t, s),
        2 => Vec3::new(s, 1.0, t),
        3 => Vec3::new(s, -1.0, -t),
        4 => Vec3::new(s, -t, 1.0),
        _ => Vec3::new(-s, -t, -1.0),
    };
    d.normalize_or_zero()
}

/// Texels across a face of mip `mip` of the sky cubemap.
pub fn cube_mip_size(mip: u32) -> u32 {
    (SKY_CUBEMAP_SIZE >> mip.min(31)).max(1)
}

/// The direction through the centre of texel `(x, y)` of mip `mip` of face `face`.
pub fn cube_texel_direction(face: u32, mip: u32, x: u32, y: u32) -> Vec3 {
    let n = cube_mip_size(mip) as f32;
    cube_face_direction(face, (x as f32 + 0.5) / n, (y as f32 + 0.5) / n)
}

/// The GGX roughness mip `mip` is prefiltered for: `mip / (mips − 1)`, so mip 0 is a mirror
/// and the last mip roughness 1. Lighting reads mip `roughness × (mips − 1)`.
pub fn cube_mip_roughness(mip: u32) -> f32 {
    mip.min(SKY_CUBEMAP_MIPS - 1) as f32 / (SKY_CUBEMAP_MIPS - 1) as f32
}

/// The `i`th of `n` points of the Hammersley set: `(i / n, radical inverse of i)`.
fn hammersley(i: u32, n: u32) -> (f32, f32) {
    (
        i as f32 / n as f32,
        i.reverse_bits() as f32 * 2.328_306_4e-10,
    )
}

/// The `i`th GGX half-vector about `n` for `roughness` (α = roughness²), from the Hammersley
/// set, as the shader draws it.
fn ggx_half_vector(i: u32, n: Vec3, roughness: f32) -> Vec3 {
    let (xi_x, xi_y) = hammersley(i, SKY_PREFILTER_SAMPLES);
    let a = roughness * roughness;
    let phi = 2.0 * PI * xi_x;
    let cos_t = ((1.0 - xi_y) / (1.0 + (a * a - 1.0) * xi_y))
        .max(0.0)
        .sqrt();
    let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
    let up = if n.z.abs() < 0.999 { Vec3::Z } else { Vec3::X };
    let tx = up.cross(n).normalize_or_zero();
    let ty = n.cross(tx);
    (tx * (sin_t * phi.cos()) + ty * (sin_t * phi.sin()) + n * cos_t).normalize_or_zero()
}

/// The CPU twin of a prefiltered texel of the sky cubemap: [`SKY_PREFILTER_SAMPLES`] GGX
/// importance samples about `n` (taking the view and the reflection along `n`, as the
/// split-sum approximation does) of `radiance`, each weighted by n·l. Roughness 0 is
/// `radiance(n)`.
pub fn prefilter_sky(radiance: impl Fn(Vec3) -> [f32; 3], n: Vec3, roughness: f32) -> [f32; 3] {
    if roughness <= 0.0 {
        return radiance(n);
    }
    let mut sum = [0.0f64; 3];
    let mut weight = 0.0f64;
    for i in 0..SKY_PREFILTER_SAMPLES {
        let h = ggx_half_vector(i, n, roughness);
        let l = h * (2.0 * n.dot(h)) - n;
        let nl = n.dot(l);
        if nl > 0.0 {
            let c = radiance(l.normalize_or_zero());
            for k in 0..3 {
                sum[k] += f64::from(c[k] * nl);
            }
            weight += f64::from(nl);
        }
    }
    if weight <= 0.0 {
        return radiance(n);
    }
    sum.map(|c| (c / weight) as f32)
}

/// CPU reference of a texel of the sky cubemap: the sky without the discs, marched with
/// `steps` samples, prefiltered for the mip's roughness.
#[allow(clippy::too_many_arguments)]
pub fn sky_cube_texel(
    sky: &AtmosphereSky,
    inputs: &SkyInputs,
    luts: &AtmosphereLuts,
    altitude_km: f32,
    steps: u32,
    face: u32,
    mip: u32,
    (x, y): (u32, u32),
) -> [f32; 3] {
    let lights = sky.lights(inputs);
    prefilter_sky(
        |d| atmosphere_sky_light(luts, &lights, altitude_km, d, steps),
        cube_texel_direction(face, mip, x, y),
        cube_mip_roughness(mip),
    )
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

    #[test]
    fn the_cube_faces_cover_the_sphere_once() {
        let axes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        for (face, axis) in axes.iter().enumerate() {
            let centre = cube_face_direction(face as u32, 0.5, 0.5);
            assert!((centre - *axis).length() < 1e-6, "face {face}: {centre:?}");
            // Every texel's direction has this face's axis as its major axis.
            for (x, y) in [(0, 0), (127, 0), (0, 127), (127, 127), (64, 3)] {
                let d = cube_texel_direction(face as u32, 0, x, y);
                assert!((d.length() - 1.0).abs() < 1e-5);
                assert!(d.dot(*axis) >= d.x.abs().max(d.y.abs()).max(d.z.abs()) - 1e-6);
            }
        }
        // Faces meet at their edges: a corner or an edge shared by faces is one direction.
        let c = |f, u, v| cube_face_direction(f, u, v);
        assert!((c(0, 0.0, 0.0) - c(2, 1.0, 1.0)).length() < 1e-6);
        assert!((c(0, 0.0, 0.0) - c(4, 1.0, 0.0)).length() < 1e-6);
        assert!((c(5, 0.0, 1.0) - c(0, 1.0, 1.0)).length() < 1e-6);
        assert!((c(1, 1.0, 0.5) - c(4, 0.0, 0.5)).length() < 1e-6);
        assert_eq!(cube_mip_size(0), 128);
        assert_eq!(cube_mip_size(SKY_CUBEMAP_MIPS - 1), 1);
        assert_eq!(cube_mip_roughness(0), 0.0);
        assert_eq!(cube_mip_roughness(SKY_CUBEMAP_MIPS - 1), 1.0);
    }

    #[test]
    fn the_prefilter_keeps_a_constant_and_blurs_a_step_more_when_rougher() {
        let constant = |_: Vec3| [3.0, 2.0, 1.0];
        let n = Vec3::new(0.3, 0.8, -0.2).normalize_or_zero();
        for mip in 0..SKY_CUBEMAP_MIPS {
            let got = prefilter_sky(constant, n, cube_mip_roughness(mip));
            for (g, w) in got.iter().zip([3.0, 2.0, 1.0]) {
                assert!(close(*g, w, 1e-5), "mip {mip}: {got:?}");
            }
        }
        let linear = |d: Vec3| [d.y + 2.0; 3];
        assert_eq!(prefilter_sky(linear, n, 0.0), [n.y + 2.0; 3]);
        // A sky bright above the horizon and dark below, seen just above it: the rougher the
        // lobe, the more of the dark ground it takes in.
        let step = |d: Vec3| if d.y >= 0.0 { [1.0; 3] } else { [0.0; 3] };
        let low = Vec3::new(1.0, 0.1, 0.0).normalize_or_zero();
        let at = |mip: u32| prefilter_sky(step, low, cube_mip_roughness(mip))[0];
        assert_eq!(at(0), 1.0);
        // 64 samples are not exact at every roughness, so the trend is checked, not each step.
        assert!(
            at(1) > 0.95 && at(3) < at(1) && at(7) < at(3) && at(7) < 0.7,
            "{:?}",
            (0..SKY_CUBEMAP_MIPS).map(at).collect::<Vec<_>>()
        );
        // Every sample lies in the hemisphere about n, and the mirror is n itself.
        for i in 0..SKY_PREFILTER_SAMPLES {
            let h = ggx_half_vector(i, n, 0.5);
            assert!(h.dot(n) > 0.0 && (h.length() - 1.0).abs() < 1e-5);
        }
    }
}
