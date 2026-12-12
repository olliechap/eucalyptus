//! Pixel-art shading: colour ramps, light from one sun into ramp steps, and an ordered dither
//! between steps.

use euc_math::{Noise, Vec2, Vec3};

use euc_kernel::JobSystem;

use crate::frame::{world_point, IsoFrame, Rgba8, Texel, BAND_ROWS};
use crate::passes::{contact_tint, ContactMark};
use crate::projection::{IsoBasis, IsoProjection};

/// `iso.dither`: blends neighbouring ramp steps with a 4×4 Bayer dither. Off shows hard bands.
pub const DITHER: &str = "iso.dither";

/// `iso.dither_amount`: how wide a band of light, in ramp steps, the dither blends across
/// (ISO-26). 1 is the full step; 0 rounds to the nearest step.
pub const DITHER_AMOUNT: &str = "iso.dither_amount";

/// The most steps a ramp holds.
pub const MAX_RAMP_STEPS: usize = 16;

/// The 4×4 Bayer matrix, row by row.
pub const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Surface texture on a ramp (ISO-18): noise on the surface nudges which step
/// [`IsoFrame::shade`] picks, so planks, tile courses and bark read as grain rather than an even
/// checker.
///
/// The noise lies on the surface itself, fixed to the world: along the face (the horizontal
/// direction across an upright or sloped face, or world `x` on a flat one) by `cell.x` metres a
/// noise cell, and up the face (world `y` on a flat one) by `cell.y`. So `cell` (2, 0.2) gives
/// planks that run along any wall at any yaw, and tile courses along a roof's ridge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grain {
    /// Metres a noise cell along and up the surface. A side of 0 or less turns the grain off.
    pub cell: Vec2,
    /// The most the step moves either way, in ramp steps (1 moves a texel up to one step).
    pub strength: f32,
    pub seed: u64,
}

impl Grain {
    pub fn new(cell: Vec2, strength: f32) -> Self {
        Self {
            cell,
            strength,
            seed: 0,
        }
    }

    pub fn with_seed(self, seed: u64) -> Self {
        Self { seed, ..self }
    }

    /// The step offset (-strength to strength) at world point `p` on a surface facing
    /// `normal`.
    pub fn offset(&self, p: Vec3, normal: Vec3) -> f32 {
        if !(self.cell.x > 0.0 && self.cell.y > 0.0) || self.strength == 0.0 {
            return 0.0;
        }
        let z = Vec3::new(0.0, 0.0, 1.0);
        let mut along = z.cross(normal).normalize_or_zero();
        if along == Vec3::ZERO {
            along = Vec3::new(1.0, 0.0, 0.0);
        }
        let up = normal.cross(along).normalize_or_zero();
        let up = if up == Vec3::ZERO {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            up
        };
        let q = Vec2::new(p.dot(along) / self.cell.x, p.dot(up) / self.cell.y);
        Noise::new(self.seed).value2(q) * self.strength
    }

    /// The key `Noise::new(seed)` hashes its lattice with, for the GPU's shade pass (ISO-13),
    /// which hashes the same lattice. `gpu_grain_key_is_the_noise_key` checks it against
    /// [`Noise::value2`].
    pub(crate) fn noise_key(&self) -> u64 {
        euc_math::mix64(self.seed ^ 0x6e6f_6973_655f_6b65)
    }
}

/// One step of a ramp recipe (ISO-27): the base colour scaled by `scale`, then mixed toward
/// `toward` by `mix` (0 keeps the scaled base, 1 is `toward`), per channel in sRGB bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampStep {
    pub scale: f32,
    pub toward: Rgba8,
    pub mix: f32,
}

impl RampStep {
    pub const fn new(scale: f32, toward: Rgba8, mix: f32) -> Self {
        Self { scale, toward, mix }
    }

    /// The step's colour for `base`: `base × scale + (toward − base × scale) × mix` on each of
    /// red, green and blue, rounded and clamped to a byte, with the base's alpha. A scale or mix
    /// that is not finite counts as 1 and 0.
    pub fn apply(&self, base: Rgba8) -> Rgba8 {
        let scale = if self.scale.is_finite() {
            self.scale
        } else {
            1.0
        };
        let mix = if self.mix.is_finite() {
            self.mix.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ch = |i: usize| {
            let scaled = base[i] as f32 * scale;
            let v = scaled + (self.toward[i] as f32 - scaled) * mix;
            v.round().clamp(0.0, 255.0) as u8
        };
        [ch(0), ch(1), ch(2), base[3]]
    }
}

/// A highlight on a ramp (ISO-32): a lit texel whose light level is above `above` takes
/// `color`, undithered, so a sphere or capsule shows a glint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gloss {
    /// The light level (0 to 1, after the ambient, occlusion and grain) above which the
    /// highlight shows.
    pub above: f32,
    pub color: Rgba8,
}

impl Gloss {
    pub fn new(above: f32, color: Rgba8) -> Self {
        Self { above, color }
    }
}

/// Light bounced up from the ground onto a ramp's undersides (ISO-32): a texel whose normal
/// points down keeps at least `floor + grow × (−n.z)` of light, so the lower half of a rounded
/// surface reads as round rather than flat dark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounce {
    pub floor: f32,
    pub grow: f32,
}

impl Bounce {
    pub fn new(floor: f32, grow: f32) -> Self {
        Self { floor, grow }
    }

    /// The least light a texel facing `normal` keeps: `None` for one that does not face down.
    pub fn level(&self, normal: Vec3) -> Option<f32> {
        (normal.z < 0.0).then(|| self.floor + self.grow * -normal.z)
    }
}

/// A material's colours from darkest to lightest: a few steps, built by hand or generated.
#[derive(Clone, Debug, PartialEq)]
pub struct Ramp {
    steps: Vec<Rgba8>,
    grain: Option<Grain>,
    /// The ramp's own dither amount (ISO-26), in place of the scene's.
    dither: Option<f32>,
    /// The lowest step the ramp picks (ISO-26).
    lowest: usize,
    /// A highlight (ISO-32).
    gloss: Option<Gloss>,
    /// Light bounced onto the undersides (ISO-32).
    bounce: Option<Bounce>,
}

impl Ramp {
    /// `None` without steps or with more than [`MAX_RAMP_STEPS`].
    pub fn new(steps: Vec<Rgba8>) -> Option<Self> {
        (!steps.is_empty() && steps.len() <= MAX_RAMP_STEPS).then_some(Self {
            steps,
            grain: None,
            dither: None,
            lowest: 0,
            gloss: None,
            bounce: None,
        })
    }

    /// A ramp built from `base` by a recipe (ISO-27), one step per [`RampStep`], darkest first:
    /// for styles that define their ramps by a formula in sRGB. `None` for an empty recipe or
    /// one longer than [`MAX_RAMP_STEPS`].
    pub fn from_recipe(base: Rgba8, recipe: &[RampStep]) -> Option<Self> {
        Self::new(recipe.iter().map(|s| s.apply(base)).collect())
    }

    /// The ramp with a surface grain (ISO-18).
    pub fn with_grain(self, grain: Grain) -> Self {
        Self {
            grain: Some(grain),
            ..self
        }
    }

    pub fn grain(&self) -> Option<&Grain> {
        self.grain.as_ref()
    }

    /// The ramp with a dither amount of its own (ISO-26), used in place of
    /// [`IsoShading::dither_amount`] when the scene dithers: 1 is the full step, 0 rounds. A
    /// value that is not finite is ignored; others are clamped to 0 to 1.
    pub fn with_dither(self, amount: f32) -> Self {
        Self {
            dither: amount.is_finite().then(|| amount.clamp(0.0, 1.0)),
            ..self
        }
    }

    /// The ramp never picks a step below `step` (ISO-26): light still spreads over every step,
    /// and the levels that would pick a lower one pick `step`. Clamped to the top step.
    pub fn with_lowest_step(self, step: usize) -> Self {
        Self {
            lowest: step.min(self.steps.len() - 1),
            ..self
        }
    }

    /// A solid finish for figures (ISO-26): no dither and never the darkest step.
    pub fn solid(self) -> Self {
        self.with_dither(0.0).with_lowest_step(1)
    }

    /// The ramp's own dither amount, if it has one.
    pub fn dither(&self) -> Option<f32> {
        self.dither
    }

    /// The lowest step the ramp picks.
    pub fn lowest_step(&self) -> usize {
        self.lowest
    }

    /// The ramp with a highlight (ISO-32). A gloss whose level is not finite is ignored.
    pub fn with_gloss(self, gloss: Gloss) -> Self {
        Self {
            gloss: gloss.above.is_finite().then_some(gloss),
            ..self
        }
    }

    /// The ramp with light bounced onto its undersides (ISO-32). A bounce that is not finite is
    /// ignored.
    pub fn with_bounce(self, bounce: Bounce) -> Self {
        let ok = bounce.floor.is_finite() && bounce.grow.is_finite();
        Self {
            bounce: ok.then_some(bounce),
            ..self
        }
    }

    pub fn gloss(&self) -> Option<&Gloss> {
        self.gloss.as_ref()
    }

    pub fn bounce(&self) -> Option<&Bounce> {
        self.bounce.as_ref()
    }

    /// `steps` colours (2 to [`MAX_RAMP_STEPS`]) around `base`, from a dark shadow to a light
    /// highlight with even steps of perceived lightness (OKLab), the hue turned by up to
    /// `hue_shift` radians toward cool blue in the shadows and toward warm yellow in the
    /// lights. Colour is cosmetic, so this uses the platform's `powf` and `cbrt`.
    pub fn generate(base: Rgba8, steps: usize, hue_shift: f32) -> Self {
        let steps = steps.clamp(2, MAX_RAMP_STEPS);
        let [l, a, b] = oklab_from_srgb(base);
        let chroma = (a * a + b * b).sqrt();
        let hue = b.atan2(a);
        // OKLab hues of a cool blue and a warm yellow.
        const COOL: f32 = -1.9;
        const WARM: f32 = 1.5;
        let (lo, hi) = ((l * 0.35).max(0.08), (l + (1.0 - l) * 0.55).min(0.97));
        let out = (0..steps)
            .map(|i| {
                let t = i as f32 / (steps - 1) as f32;
                let li = lo + (hi - lo) * t;
                let (target, amount) = if t < 0.5 {
                    (COOL, (0.5 - t) * 2.0)
                } else {
                    (WARM, (t - 0.5) * 2.0)
                };
                let h = turn_toward(hue, target, hue_shift.abs() * amount);
                // Chroma fades a little at the ends. A tint toward the target hue lets greys
                // shift too. Then the chroma gives way to the gamut, keeping L.
                let c = chroma * (1.0 - 0.3 * (2.0 * t - 1.0).abs());
                let tint = 0.04 * hue_shift.abs().min(1.0) * amount;
                let (ta, tb) = (
                    c * h.cos() + tint * target.cos(),
                    c * h.sin() + tint * target.sin(),
                );
                let mut k = 1.0f32;
                loop {
                    let rgb = linear_from_oklab([li, ta * k, tb * k]);
                    if rgb.iter().all(|v| (-1e-4..=1.0001).contains(v)) || k < 1e-3 {
                        let [r, g, b] = rgb.map(srgb_byte);
                        return [r, g, b, 255];
                    }
                    k *= 0.9;
                }
            })
            .collect();
        Self {
            steps: out,
            grain: None,
            dither: None,
            lowest: 0,
            gloss: None,
            bounce: None,
        }
    }

    pub fn steps(&self) -> &[Rgba8] {
        &self.steps
    }

    /// The step for a light level in 0 to 1, dithered by `threshold` (0 to 1, from the Bayer
    /// matrix) or rounded when `threshold` is `None`, never below [`Ramp::lowest_step`].
    pub fn pick(&self, light: f32, threshold: Option<f32>) -> Rgba8 {
        let n = self.steps.len();
        let f = light.clamp(0.0, 1.0) * (n - 1) as f32;
        let lo = f.floor();
        let i = match threshold {
            Some(th) if f - lo > th => lo as usize + 1,
            Some(_) => lo as usize,
            None => f.round() as usize,
        };
        self.steps[i.clamp(self.lowest, n - 1)]
    }
}

/// Perceived lightness (OKLab L, 0 to 1) of an sRGB colour.
pub fn lightness(c: Rgba8) -> f32 {
    oklab_from_srgb(c)[0]
}

fn turn_toward(from: f32, to: f32, max: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut d = (to - from) % tau;
    if d > std::f32::consts::PI {
        d -= tau;
    } else if d < -std::f32::consts::PI {
        d += tau;
    }
    from + d.clamp(-max, max)
}

fn srgb_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_byte(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let c = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

fn oklab_from_srgb(c: Rgba8) -> [f32; 3] {
    let [r, g, b] = [c[0], c[1], c[2]].map(srgb_to_linear);
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn linear_from_oklab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3,
        -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
    ]
}

/// The ramps [`Paint::Ramp`](crate::Paint::Ramp) indexes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Palette {
    pub ramps: Vec<Ramp>,
}

impl Palette {
    /// Adds a ramp and returns its index for `Paint::Ramp`.
    pub fn add(&mut self, ramp: Ramp) -> u16 {
        self.ramps.push(ramp);
        (self.ramps.len() - 1) as u16
    }
}

/// One sun and an ambient floor.
///
/// Build one with [`Sun::new`] and the `with_*` builders, or with `..Sun::default()` after the
/// fields you set: later rounds add fields, and a literal without it stops compiling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// The direction toward the sun; normalised when used.
    pub direction: Vec3,
    /// The light level (0 to 1) a surface facing away from the sun, or in shadow, keeps.
    pub ambient: f32,
    /// The slope-scaled part of the shadow bias (ISO-40), `k` in `(2 + k × tan θ)` sun texels,
    /// θ the angle between a receiver's normal and the sun, `tan θ` capped at
    /// [`MAX_SLOPE`]: a wall lit at a grazing angle takes no false shadow. 0 (the default) is
    /// the fixed bias of two sun texels; 1 is what a low sun wants.
    pub slope_bias: f32,
    /// What shadowed texels are multiplied by (ISO-30); `None` keeps today's shading, where a
    /// shadow only drops a ramp texel to the ambient level.
    pub tint: Option<ShadowTint>,
    /// The ground offset of a shadow per metre of height (ISO-31), when shadows fall in a
    /// direction of their own: longer and flatter than the face light's, say. `None` casts
    /// along [`Sun::direction`].
    pub shadow: Option<Vec2>,
}

/// A shadow's colour as a multiply (ISO-30), so a style can give shadows a hue rather than only
/// the ambient step of a ramp. Shadows do not stack: a texel is in shadow or not, and is
/// tinted once.
///
/// Build one with [`ShadowTint::new`] and the `with_*` builders, or with
/// `..ShadowTint::new(flat)` after the fields you set: later rounds add fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowTint {
    /// What a shadowed flat texel's colour (flat paint, ground painted per pixel, sprites) is
    /// multiplied by, per channel.
    pub flat: [f32; 3],
    /// What a shadowed ramp texel's picked step is multiplied by, when set; the ambient step
    /// still applies under it.
    pub ramps: Option<[f32; 3]>,
    /// What a shadowed ground texel ([`ShadowTint::is_ground`]), flat or ramp, is multiplied
    /// by in place of `flat` or `ramps`, when set (ISO-43): a tint strong enough to cool sunlit
    /// ground need not turn walls and trunks with it. `None` tints ground as any other texel.
    pub ground: Option<[f32; 3]>,
}

impl ShadowTint {
    /// A tint of flat texels only.
    pub fn new(flat: [f32; 3]) -> Self {
        Self {
            flat,
            ramps: None,
            ground: None,
        }
    }

    /// The tint with ramp texels multiplied by `ramps` too.
    pub fn with_ramps(self, ramps: [f32; 3]) -> Self {
        Self {
            ramps: Some(ramps),
            ..self
        }
    }

    /// The tint with shadowed ground texels, flat or ramp, multiplied by `ground` in place of
    /// the others (ISO-43).
    pub fn with_ground(self, ground: [f32; 3]) -> Self {
        Self {
            ground: Some(ground),
            ..self
        }
    }

    /// Whether `t` takes [`ShadowTint::ground`]: the ground pass drew it ([`Texel::GROUND`]),
    /// or its normal faces up, z at least [`GROUND_NORMAL_Z`] of 127 (a floor tile, a box's
    /// top, a gentle slope). Walls, trunks and figures' sides do not.
    pub fn is_ground(t: &Texel) -> bool {
        t.is_ground() || t.normal[2] >= GROUND_NORMAL_Z
    }

    /// The multiply of a shadowed flat texel; `ground` from [`ShadowTint::is_ground`].
    fn flat_for(&self, ground: bool) -> [f32; 3] {
        match self.ground {
            Some(g) if ground => g,
            _ => self.flat,
        }
    }

    /// The multiply of a shadowed ramp texel, if any; `ground` from [`ShadowTint::is_ground`].
    fn ramps_for(&self, ground: bool) -> Option<[f32; 3]> {
        match self.ground {
            Some(g) if ground => Some(g),
            _ => self.ramps,
        }
    }
}

/// The least z of a texel's normal (in 127ths, as [`Texel::normal`] stores it) that counts as
/// facing up for [`ShadowTint::ground`] (ISO-43): about 25° from straight up.
pub const GROUND_NORMAL_Z: i8 = 115;

/// The most `tan θ` the slope-scaled shadow bias ([`Sun::slope_bias`]) counts (ISO-40).
pub const MAX_SLOPE: f32 = 8.0;

impl Default for Sun {
    fn default() -> Self {
        Self {
            direction: Vec3::new(0.1, 0.6, 0.8),
            ambient: 0.25,
            slope_bias: 0.0,
            tint: None,
            shadow: None,
        }
    }
}

impl Sun {
    /// The default sun lighting from `direction` (ISO-42): with the `with_*` builders, a game
    /// builds a sun that keeps compiling when later rounds add fields.
    pub fn new(direction: Vec3) -> Self {
        Self {
            direction,
            ..Self::default()
        }
    }

    /// The sun with an ambient floor of `ambient` (0 to 1).
    pub fn with_ambient(self, ambient: f32) -> Self {
        Self { ambient, ..self }
    }

    /// The sun with a slope-scaled shadow bias of `k` (ISO-40), in every shadow pass that
    /// takes it, live and baked, CPU and GPU. A `k` that is not positive and finite is 0.
    pub fn with_slope_bias(self, k: f32) -> Self {
        Self {
            slope_bias: if k.is_finite() && k > 0.0 { k } else { 0.0 },
            ..self
        }
    }

    /// The sun with shadows tinted by `tint` (ISO-30).
    pub fn with_tint(self, tint: ShadowTint) -> Self {
        Self {
            tint: Some(tint),
            ..self
        }
    }

    /// The sun with shadows cast along their own ground offset (ISO-31): a point `h` metres up
    /// shadows the ground `per_metre × h` away from it, while faces keep the light of
    /// [`Sun::direction`]. Live and baked shadows both take it. An offset that is not finite
    /// is ignored.
    pub fn with_shadow_offset(self, per_metre: Vec2) -> Self {
        Self {
            shadow: (per_metre.x.is_finite() && per_metre.y.is_finite()).then_some(per_metre),
            ..self
        }
    }

    /// The direction toward the sun that shadows are cast along: from
    /// [`Sun::shadow`] when set, else [`Sun::direction`]. Not normalised.
    pub fn shadow_direction(&self) -> Vec3 {
        match self.shadow {
            Some(o) if o.x.is_finite() && o.y.is_finite() => Vec3::new(-o.x, -o.y, 1.0),
            _ => self.direction,
        }
    }

    /// The light level (0 to 1) of a surface facing `normal`, lit or in shadow.
    pub fn light(&self, normal: Vec3, lit: bool) -> f32 {
        let ambient = self.ambient.clamp(0.0, 1.0);
        if !lit {
            return ambient;
        }
        let d = normal.dot(self.direction.normalize_or_zero()).max(0.0);
        ambient + (1.0 - ambient) * d
    }
}

/// How [`IsoFrame::shade`] works, from the module's settings.
///
/// Build one with `IsoShading::default()` and the `with_*` builders, or with
/// `..IsoShading::default()` after the fields you set (ISO-42): later rounds add fields, and a
/// literal without it stops compiling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoShading {
    /// [`DITHER`].
    pub dither: bool,
    /// [`crate::EDGE_OUTLINES`]: [`IsoFrame::edges`] does nothing when off.
    pub edge_outlines: bool,
    /// [`DITHER_AMOUNT`] (ISO-26): the width, in ramp steps, of the band the dither blends
    /// across, 0 to 1. A ramp's own [`Ramp::with_dither`] wins over it. Keep it a number:
    /// shading reads NaN as 0, but a NaN never equals itself, so
    /// [`ChunkCache::shade_baked`](crate::ChunkCache::shade_baked) would shade every chunk on
    /// every call. `apply_setting` refuses one.
    pub dither_amount: f32,
}

impl Default for IsoShading {
    fn default() -> Self {
        Self {
            dither: true,
            edge_outlines: true,
            dither_amount: 1.0,
        }
    }
}

impl IsoShading {
    /// The shading with [`IsoShading::dither`] set (ISO-42).
    pub fn with_dither(self, dither: bool) -> Self {
        Self { dither, ..self }
    }

    /// The shading with [`IsoShading::edge_outlines`] set.
    pub fn with_edge_outlines(self, edge_outlines: bool) -> Self {
        Self {
            edge_outlines,
            ..self
        }
    }

    /// The shading with [`IsoShading::dither_amount`] set; a value that is not finite keeps the
    /// current amount, for the reason that field gives.
    pub fn with_dither_amount(self, amount: f32) -> Self {
        if !amount.is_finite() {
            return self;
        }
        Self {
            dither_amount: amount.clamp(0.0, 1.0),
            ..self
        }
    }
}

/// The threshold a Bayer `threshold` becomes with a dither `amount` (ISO-26): the band the
/// dither spans narrows round the midpoint between two steps, `0.5 + (threshold - 0.5) ×
/// amount`. An amount of 1 keeps the threshold, and one of 0 or less (or not finite) gives
/// `None`, which rounds, so it picks exactly the steps [`DITHER`] off picks.
pub fn dither_threshold(threshold: f32, amount: f32) -> Option<f32> {
    if !(amount.is_finite() && amount > 0.0) {
        return None;
    }
    if amount >= 1.0 {
        return Some(threshold);
    }
    Some(0.5 + (threshold - 0.5) * amount)
}

/// The Bayer threshold (0 to 1) of a pixel, fixed to the world: `x`, `y` are canvas pixels and
/// `origin` the projection's origin, so a camera that moves by whole pixels moves the pattern
/// with the picture.
pub fn bayer_threshold(x: u32, y: u32, origin: [i32; 2]) -> f32 {
    let wx = (x as i32 - origin[0]).rem_euclid(4) as usize;
    let wy = (y as i32 - origin[1]).rem_euclid(4) as usize;
    (BAYER4[wy][wx] as f32 + 0.5) / 16.0
}

/// A game's own step offset for [`IsoFrame::shade_with`]: given a texel's ramp, world point and
/// normal, how many ramp steps to move it (ISO-18).
pub type StepOffset<'a> = &'a (dyn Fn(u16, Vec3, Vec3) -> f32 + Sync);

impl IsoFrame {
    /// Colours every ramp-painted pixel from its normal and `sun`: the light level picks a step
    /// of its ramp, dithered with [`BAYER4`] when `shading.dither` is on. Pixels marked in
    /// shadow get the ambient level, and ambient occlusion dims the level. A ramp with a
    /// [`Grain`] moves the step by the grain at the texel's world point. Flat and sprite pixels
    /// keep their colour, unless the sun has a [`ShadowTint`] (ISO-30): then a shadowed one is
    /// multiplied by its `flat` once and flagged [`Texel::SHADED`], so a second shade does not
    /// tint it again (draw or compose the frame again before shading it under other shadows). A
    /// pixel whose ramp is not in `palette` turns magenta, so a missing ramp shows. Texels
    /// already [`Texel::SHADED`] (ISO-22) keep their colour.
    pub fn shade(
        &mut self,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
    ) {
        self.shade_inner(proj, palette, sun, shading, None);
    }

    /// [`IsoFrame::shade`], with `offset` adding the game's own step offset to every ramp
    /// texel, from its ramp, world point and normal (ISO-18): a callback in place of, or on top
    /// of, a ramp's [`Grain`].
    pub fn shade_with(
        &mut self,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: StepOffset<'_>,
    ) {
        self.shade_inner(proj, palette, sun, shading, Some(offset));
    }

    /// [`IsoFrame::shade`] with the frame's rows split into bands of [`BAND_ROWS`] over `jobs`
    /// (ISO-21). Each texel is shaded on its own, so the frame is the same as
    /// [`IsoFrame::shade`]'s in every kernel mode.
    pub fn shade_parallel(
        &mut self,
        jobs: &JobSystem,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
    ) {
        self.shade_parallel_inner(jobs, proj, palette, sun, shading, None);
    }

    /// [`IsoFrame::shade_with`] over `jobs`, as [`IsoFrame::shade_parallel`] (ISO-21).
    pub fn shade_with_parallel(
        &mut self,
        jobs: &JobSystem,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: StepOffset<'_>,
    ) {
        self.shade_parallel_inner(jobs, proj, palette, sun, shading, Some(offset));
    }

    fn shade_inner(
        &mut self,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: Option<StepOffset<'_>>,
    ) {
        let width = self.width() as usize;
        let contacts = std::mem::take(&mut self.contacts);
        let at = ShadeAt::new(proj, palette, sun, shading, offset).with_contacts(&contacts);
        shade_rows(self.texels_mut(), 0, width, &at, false);
        self.contacts = contacts;
    }

    fn shade_parallel_inner(
        &mut self,
        jobs: &JobSystem,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: Option<StepOffset<'_>>,
    ) {
        let width = self.width() as usize;
        if width == 0 {
            return;
        }
        let contacts = std::mem::take(&mut self.contacts);
        let at = &ShadeAt::new(proj, palette, sun, shading, offset).with_contacts(&contacts);
        jobs.parallel_rows(width, BAND_ROWS, self.texels_mut(), |y0, band| {
            shade_rows(band, y0, width, at, false);
        });
        self.contacts = contacts;
    }
}

/// What shading a texel reads besides the texel: the projection it was drawn with, the
/// ramps, the sun and the settings.
pub(crate) struct ShadeAt<'a> {
    basis: IsoBasis,
    origin: [i32; 2],
    palette: &'a Palette,
    sun: &'a Sun,
    dither: bool,
    dither_amount: f32,
    offset: Option<StepOffset<'a>>,
    /// The frame's contact marks (ISO-31), for texels flagged [`Texel::CONTACT`].
    contacts: &'a [ContactMark],
}

impl<'a> ShadeAt<'a> {
    pub(crate) fn new(
        proj: &IsoProjection,
        palette: &'a Palette,
        sun: &'a Sun,
        shading: &IsoShading,
        offset: Option<StepOffset<'a>>,
    ) -> Self {
        Self {
            basis: proj.basis(),
            origin: [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32],
            palette,
            sun,
            dither: shading.dither,
            dither_amount: shading.dither_amount,
            offset,
            contacts: &[],
        }
    }

    /// Reads `contacts` for the texels flagged [`Texel::CONTACT`] (ISO-31).
    pub(crate) fn with_contacts(self, contacts: &'a [ContactMark]) -> Self {
        Self { contacts, ..self }
    }

    /// Shades texel `t` at pixel (`x`, `y`). With `mark`, a shaded texel is flagged
    /// [`Texel::SHADED`]; a texel whose ramp is missing is left for a later shade.
    ///
    /// A flat texel takes the sun's [`ShadowTint::flat`] only on a frame (without `mark`): the
    /// chunk caches compose their flat texels fresh each frame, so the frame's shadow mark,
    /// which a live pass may change, decides. A texel in a contact mark (ISO-31) takes the
    /// mark's tint in place of the shadow's, and a ramp texel there the ambient level.
    #[inline]
    pub(crate) fn shade(&self, t: &mut Texel, x: u32, y: u32, mark: bool) {
        let contact = if t.flags & Texel::CONTACT != 0 {
            contact_tint(self.contacts, &self.basis, t, x, y)
        } else {
            None
        };
        let Some(id) = t.ramp() else {
            if mark || t.is_empty() || t.is_shaded() {
                return;
            }
            let shadow = t.shadowed.then(|| {
                self.sun
                    .tint
                    .map(|tint| tint.flat_for(ShadowTint::is_ground(t)))
            });
            if let Some(m) = contact.or(shadow.flatten()) {
                t.color = tinted(t.color, m);
                t.flags |= Texel::SHADED;
            }
            return;
        };
        let Some(ramp) = self.palette.ramps.get(id as usize) else {
            if !mark {
                t.color = [255, 0, 255, 255];
            }
            return;
        };
        let lit = !t.shadowed && contact.is_none();
        let mut light = self.sun.light(t.normal(), lit) * (1.0 - t.occlusion as f32 / 255.0);
        if ramp.grain.is_some() || self.offset.is_some() {
            let p = world_point(&self.basis, x, y, t.depth);
            let n = t.normal();
            let mut steps = ramp.grain.map_or(0.0, |g| g.offset(p, n));
            if let Some(f) = self.offset {
                steps += f(id, p, n);
            }
            let span = (ramp.steps.len().max(2) - 1) as f32;
            if steps.is_finite() {
                light += steps / span;
            }
        }
        if let Some(floor) = ramp.bounce.and_then(|b| b.level(t.normal())) {
            light = light.max(floor);
        }
        if let Some(g) = ramp.gloss
            && lit
            && light > g.above
        {
            t.color = g.color;
            if mark {
                t.flags |= Texel::SHADED;
            }
            return;
        }
        let threshold = if self.dither {
            let amount = ramp.dither.unwrap_or(self.dither_amount);
            dither_threshold(bayer_threshold(x, y, self.origin), amount)
        } else {
            None
        };
        t.color = ramp.pick(light, threshold);
        let shadow = t.shadowed.then(|| {
            self.sun
                .tint
                .and_then(|tint| tint.ramps_for(ShadowTint::is_ground(t)))
        });
        if let Some(m) = contact.or(shadow.flatten()) {
            t.color = tinted(t.color, m);
        }
        if mark {
            t.flags |= Texel::SHADED;
        }
    }
}

/// `c` times `m` on red, green and blue, each rounded half away from zero and clamped to a byte;
/// alpha kept. A factor that is not finite counts as 0 (the GPU's `scaled` does the same).
pub(crate) fn tinted(c: Rgba8, m: [f32; 3]) -> Rgba8 {
    let ch = |v: u8, k: f32| {
        let k = if k.is_finite() { k } else { 0.0 };
        (f32::from(v) * k).round().clamp(0.0, 255.0) as u8
    };
    [ch(c[0], m[0]), ch(c[1], m[1]), ch(c[2], m[2]), c[3]]
}

/// Shades a band of rows starting at row `y0` of a `width`-wide raster. Without `mark`, texels
/// already [`Texel::SHADED`] keep their colour; with it, every ramp texel is shaded and marked.
pub(crate) fn shade_rows(
    texels: &mut [Texel],
    y0: usize,
    width: usize,
    at: &ShadeAt<'_>,
    mark: bool,
) {
    if width == 0 {
        return;
    }
    for (i, t) in texels.iter_mut().enumerate() {
        if t.is_shaded() && !mark {
            continue;
        }
        at.shade(t, (i % width) as u32, (y0 + i / width) as u32, mark);
    }
}
