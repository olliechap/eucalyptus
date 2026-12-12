//! Darkness and pools of light (ISO-14): an ambient colour over the finished picture and a few
//! point lights in world metres, so dusk dims and cools the scene and soft pools of light open
//! round a torch or a flare, squashed by the projection for free.

use euc_kernel::JobSystem;
use euc_math::{Vec2, Vec3};

use crate::frame::{world_point, IsoFrame, Texel, BAND_ROWS};
use crate::projection::{IsoBasis, IsoProjection};
use crate::shade::bayer_threshold;

/// A light in the world: full strength inside `inner × radius` metres of `position`, fading
/// smoothly to nothing at `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub position: Vec3,
    /// Metres to the pool's edge.
    pub radius: f32,
    /// The share of the radius at full strength, 0 (a soft pool) to 1 (a hard disc).
    pub inner: f32,
    /// What the light multiplies the colour by at full strength, per channel (1 leaves it as
    /// it is; above 1 brightens).
    pub color: [f32; 3],
}

impl PointLight {
    /// A white light of `radius` metres, full strength in its inner quarter.
    pub fn new(position: Vec3, radius: f32) -> Self {
        Self {
            position,
            radius,
            inner: 0.25,
            color: [1.0; 3],
        }
    }

    pub fn with_color(self, color: [f32; 3]) -> Self {
        Self { color, ..self }
    }

    pub fn with_inner(self, inner: f32) -> Self {
        Self { inner, ..self }
    }

    /// The light's strength (0 to 1) at world point `p`.
    pub fn strength(&self, p: Vec3) -> f32 {
        if self.radius.is_nan() || self.radius <= 0.0 {
            return 0.0;
        }
        let d = (p - self.position).length();
        let inner = self.inner.clamp(0.0, 1.0) * self.radius;
        if d <= inner {
            return 1.0;
        }
        let t = ((self.radius - d) / (self.radius - inner).max(1e-6)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// A whole-scene grade (ISO-35): each channel `c × mul + add`, `add` in bytes, for night or
/// any mood. It stacks after [`IsoLights::ambient`], adding the offset a multiply cannot, and
/// pools of light fade it out toward their centres. Texels painted with a code in `keep`
/// ([`crate::Paint::code`]: a ramp, such as lamp glass or paper) are not graded; every flat
/// paint shares one code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneGrade {
    pub mul: [f32; 3],
    pub add: [f32; 3],
    pub keep: Vec<u16>,
}

impl SceneGrade {
    /// A grade of `mul` and `add` that keeps no paint.
    pub fn new(mul: [f32; 3], add: [f32; 3]) -> Self {
        Self {
            mul,
            add,
            keep: Vec::new(),
        }
    }

    /// The grade, leaving texels painted with `codes` ungraded.
    pub fn keeping(self, codes: impl IntoIterator<Item = u16>) -> Self {
        let mut keep = self.keep;
        keep.extend(codes);
        Self { keep, ..self }
    }

    /// Whether the grade changes nothing: `mul` 1 and `add` 0.
    pub fn is_identity(&self) -> bool {
        self.mul.iter().all(|m| *m == 1.0) && self.add.iter().all(|a| *a == 0.0)
    }

    /// `v` (a colour byte already lit, unrounded) graded on channel `i`, faded by `s`, the
    /// strongest pool's banded strength there: `v × (mul + (1 − mul) × s) + add × (1 − s)`. A
    /// factor that is not finite counts as 1 for `mul` and 0 for `add`.
    pub(crate) fn channel(&self, v: f32, i: usize, s: f32) -> f32 {
        let mul = if self.mul[i].is_finite() {
            self.mul[i]
        } else {
            1.0
        };
        let add = if self.add[i].is_finite() {
            self.add[i]
        } else {
            0.0
        };
        v * (mul + (1.0 - mul) * s) + add * (1.0 - s)
    }

    /// Colour `c` graded with no pools: each channel `c × mul + add`, rounded and clamped.
    fn apply(&self, c: [u8; 4]) -> [u8; 4] {
        let ch = |i: usize| {
            self.channel(f32::from(c[i]), i, 0.0)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        [ch(0), ch(1), ch(2), c[3]]
    }
}

/// The light over a scene: an ambient colour everything gets and the point lights that open
/// pools in it. Each pixel takes, per channel, the brightest of the ambient and every light at
/// its strength there; its colour is multiplied by that. A [`SceneGrade`] (ISO-35) then maps
/// each channel, faded out by the pools.
#[derive(Clone, Debug, PartialEq)]
pub struct IsoLights {
    /// What every pixel's colour is multiplied by away from the lights, per channel: 1 is
    /// daylight; a dark blue such as (0.25, 0.3, 0.45) is a cool night.
    pub ambient: [f32; 3],
    pub lights: Vec<PointLight>,
    /// Steps a pool's falloff is cut into, dithered between on the world-fixed Bayer matrix
    /// for a pixel-art edge; 0 keeps it smooth.
    pub bands: u8,
    /// The scene's grade (ISO-35), if any.
    pub grade: Option<SceneGrade>,
}

impl Default for IsoLights {
    fn default() -> Self {
        Self::new([1.0; 3])
    }
}

impl IsoLights {
    /// No lights yet, under `ambient`.
    pub fn new(ambient: [f32; 3]) -> Self {
        Self {
            ambient,
            lights: Vec::new(),
            bands: 0,
            grade: None,
        }
    }

    /// The lights with a scene grade (ISO-35).
    pub fn with_grade(self, grade: SceneGrade) -> Self {
        Self {
            grade: Some(grade),
            ..self
        }
    }

    pub fn with_bands(self, bands: u8) -> Self {
        Self { bands, ..self }
    }

    pub fn add(&mut self, light: PointLight) {
        self.lights.push(light);
    }

    /// Whether lighting changes nothing: a white ambient, no light above 1 and no grade but
    /// the identity.
    pub fn is_daylight(&self) -> bool {
        self.ambient.iter().all(|a| *a == 1.0)
            && self
                .lights
                .iter()
                .all(|l| l.color.iter().all(|c| *c <= 1.0))
            && self.grade.as_ref().is_none_or(SceneGrade::is_identity)
    }

    /// What a pixel at world point `p` is multiplied by, per channel. `threshold` (0 to 1, the
    /// pixel's Bayer threshold) dithers between [`IsoLights::bands`]; `None` rounds.
    pub fn at(&self, p: Vec3, threshold: Option<f32>) -> [f32; 3] {
        self.at_with_strength(p, threshold).0
    }

    /// [`IsoLights::at`], and the strongest light's banded strength there (0 to 1), which fades
    /// the grade (ISO-35).
    pub(crate) fn at_with_strength(&self, p: Vec3, threshold: Option<f32>) -> ([f32; 3], f32) {
        let mut m = self.ambient;
        let mut strongest = 0.0f32;
        for light in &self.lights {
            let mut k = light.strength(p);
            if k <= 0.0 {
                continue;
            }
            if self.bands > 0 {
                let b = f32::from(self.bands);
                let f = k * b;
                let lo = f.floor();
                let up = match threshold {
                    Some(th) => f - lo > th,
                    None => f - lo >= 0.5,
                };
                k = ((lo + f32::from(u8::from(up))) / b).min(1.0);
            }
            strongest = strongest.max(k);
            for (out, c) in m.iter_mut().zip(light.color) {
                *out = out.max(c * k);
            }
        }
        (m, strongest)
    }

    /// The grade to apply to a texel painted with `paint`, if any.
    fn grade_for(&self, paint: Option<u16>) -> Option<&SceneGrade> {
        self.grade
            .as_ref()
            .filter(|g| paint.is_none_or(|code| !g.keep.contains(&code)))
    }

    /// Lights (and grades) colour `c` painted with `paint` (`None`: no depth, no paint) at
    /// world point `p`.
    fn apply(&self, c: [u8; 4], paint: Option<u16>, p: Vec3, threshold: Option<f32>) -> [u8; 4] {
        let (m, s) = self.at_with_strength(p, threshold);
        let Some(grade) = self.grade_for(paint) else {
            return scale(c, m);
        };
        let ch = |i: usize| {
            let v = grade.channel(f32::from(c[i]) * m[i], i, s);
            v.round().clamp(0.0, 255.0) as u8
        };
        [ch(0), ch(1), ch(2), c[3]]
    }
}

fn scale(c: [u8; 4], m: [f32; 3]) -> [u8; 4] {
    let ch = |v: u8, k: f32| (f32::from(v) * k).round().clamp(0.0, 255.0) as u8;
    [ch(c[0], m[0]), ch(c[1], m[1]), ch(c[2], m[2]), c[3]]
}

fn floored(proj: &IsoProjection) -> [i32; 2] {
    [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32]
}

/// Lights the rows of a frame's top layer starting at row `y0`.
fn light_rows(
    texels: &mut [Texel],
    y0: usize,
    width: usize,
    basis: &IsoBasis,
    origin: [i32; 2],
    lights: &IsoLights,
) {
    for (i, t) in texels.iter_mut().enumerate() {
        if t.is_empty() {
            continue;
        }
        let (x, y) = ((i % width) as u32, (y0 + i / width) as u32);
        let p = world_point(basis, x, y, t.depth);
        let threshold = (lights.bands > 0).then(|| bayer_threshold(x, y, origin));
        t.color = lights.apply(t.color, Some(t.paint), p, threshold);
    }
}

impl IsoFrame {
    /// Darkens the finished picture to `lights.ambient` and opens its pools of light, each
    /// pixel lit at its own world point, so a pool lies on the ground and climbs the walls
    /// beside it. With a [`SceneGrade`] (ISO-35) every texel whose paint the grade does not
    /// keep is then graded, the grade fading toward the pools' centres by their banded
    /// strength, so a pool lifts the graded colour back toward the ungraded one. Call last,
    /// after the shading, edges and exploration mask, and draw the HUD after it. Empty pixels
    /// stay empty.
    pub fn light(&mut self, proj: &IsoProjection, lights: &IsoLights) {
        if lights.is_daylight() || self.width() == 0 {
            return;
        }
        let (basis, origin, width) = (proj.basis(), floored(proj), self.width() as usize);
        light_rows(self.texels_mut(), 0, width, &basis, origin, lights);
    }

    /// [`IsoFrame::light`] with the rows split into bands over `jobs`; the same result in every
    /// kernel mode.
    pub fn light_parallel(&mut self, jobs: &JobSystem, proj: &IsoProjection, lights: &IsoLights) {
        if lights.is_daylight() || self.width() == 0 {
            return;
        }
        let (basis, origin, width) = (proj.basis(), floored(proj), self.width() as usize);
        let basis = &basis;
        jobs.parallel_rows(width, BAND_ROWS, self.texels_mut(), |y0, band| {
            light_rows(band, y0, width, basis, origin, lights);
        });
    }

    /// Grades the finished picture by `grade` with no [`IsoLights`] (ISO-45), for a game that
    /// lights its frame itself: each channel of every drawn texel whose paint `grade.keep` does
    /// not hold becomes `c × mul + add`, rounded and clamped to a byte. The same result, bit for
    /// bit, as [`IsoFrame::light`] under a white ambient with no pools and this grade. Call it
    /// where [`IsoFrame::light`] would go: after the shading, edges and exploration mask. An
    /// identity grade changes nothing; empty pixels stay empty.
    pub fn grade(&mut self, grade: &SceneGrade) {
        if grade.is_identity() {
            return;
        }
        for t in self.texels_mut() {
            if t.is_empty() || grade.keep.contains(&t.paint) {
                continue;
            }
            t.color = grade.apply(t.color);
        }
    }
}

/// Lights an RGBA8 picture `width` pixels wide drawn with `proj` that has no depth, such as
/// figures a game draws itself over an [`IsoFrame`]: each pixel is lit at the point of the plane
/// `height` metres up under it. Pixels with no alpha are skipped. A grade (ISO-35) grades every
/// pixel: the picture has no paints to keep.
pub fn light_rgba(
    rgba: &mut [u8],
    width: u32,
    proj: &IsoProjection,
    height: f32,
    lights: &IsoLights,
) {
    if lights.is_daylight() || width == 0 {
        return;
    }
    let (basis, origin) = (proj.basis(), floored(proj));
    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if px[3] == 0 {
            continue;
        }
        let (x, y) = (i as u32 % width, i as u32 / width);
        let g = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), height);
        let p = Vec3::new(g.x, g.y, height);
        let threshold = (lights.bands > 0).then(|| bayer_threshold(x, y, origin));
        *px = lights.apply(*px, None, p, threshold);
    }
}
