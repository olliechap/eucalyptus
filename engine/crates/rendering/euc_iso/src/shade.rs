//! Pixel-art shading: colour ramps, light from one sun into ramp steps, and an ordered dither
//! between steps.

use euc_math::Vec3;
use euc_reflect::settings::SettingValue;

use crate::frame::{IsoFrame, Rgba8};
use crate::projection::IsoProjection;

/// `iso.dither`: blends neighbouring ramp steps with a 4×4 Bayer dither. Off shows hard bands.
pub const DITHER: &str = "iso.dither";

/// The most steps a ramp holds.
pub const MAX_RAMP_STEPS: usize = 16;

/// The 4×4 Bayer matrix, row by row.
pub const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// A material's colours from darkest to lightest: a few steps, built by hand or generated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ramp {
    steps: Vec<Rgba8>,
}

impl Ramp {
    /// `None` without steps or with more than [`MAX_RAMP_STEPS`].
    pub fn new(steps: Vec<Rgba8>) -> Option<Self> {
        (!steps.is_empty() && steps.len() <= MAX_RAMP_STEPS).then_some(Self { steps })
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
        Self { steps: out }
    }

    pub fn steps(&self) -> &[Rgba8] {
        &self.steps
    }

    /// The step for a light level in 0 to 1, dithered by `threshold` (0 to 1, from the Bayer
    /// matrix) or rounded when `threshold` is `None`.
    pub fn pick(&self, light: f32, threshold: Option<f32>) -> Rgba8 {
        let n = self.steps.len();
        let f = light.clamp(0.0, 1.0) * (n - 1) as f32;
        let lo = f.floor();
        let i = match threshold {
            Some(th) if f - lo > th => lo as usize + 1,
            Some(_) => lo as usize,
            None => f.round() as usize,
        };
        self.steps[i.min(n - 1)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// The direction toward the sun; normalised when used.
    pub direction: Vec3,
    /// The light level (0 to 1) a surface facing away from the sun, or in shadow, keeps.
    pub ambient: f32,
}

impl Default for Sun {
    fn default() -> Self {
        Self {
            direction: Vec3::new(0.1, 0.6, 0.8),
            ambient: 0.25,
        }
    }
}

impl Sun {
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoShading {
    /// [`DITHER`].
    pub dither: bool,
}

impl Default for IsoShading {
    fn default() -> Self {
        Self { dither: true }
    }
}

impl IsoShading {
    /// Applies one of this module's shading settings. True when the key is one of them and the
    /// value fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            DITHER => value.as_bool().is_some_and(|v| {
                self.dither = v;
                true
            }),
            _ => false,
        }
    }
}

/// The Bayer threshold (0 to 1) of a pixel, fixed to the world: `x`, `y` are canvas pixels and
/// `origin` the projection's origin, so a camera that moves by whole pixels moves the pattern
/// with the picture.
pub fn bayer_threshold(x: u32, y: u32, origin: [i32; 2]) -> f32 {
    let wx = (x as i32 - origin[0]).rem_euclid(4) as usize;
    let wy = (y as i32 - origin[1]).rem_euclid(4) as usize;
    (BAYER4[wy][wx] as f32 + 0.5) / 16.0
}

impl IsoFrame {
    /// Colours every ramp-painted pixel from its normal and `sun`: the light level picks a step
    /// of its ramp, dithered with [`BAYER4`] when `shading.dither` is on. Pixels marked in
    /// shadow get the ambient level. Flat and sprite pixels keep their colour. A pixel whose
    /// ramp is not in `palette` turns magenta, so a missing ramp shows.
    pub fn shade(
        &mut self,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
    ) {
        let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
        let width = self.width();
        for (i, t) in self.texels_mut().iter_mut().enumerate() {
            let Some(ramp) = t.ramp() else { continue };
            let Some(ramp) = palette.ramps.get(ramp as usize) else {
                t.color = [255, 0, 255, 255];
                continue;
            };
            let (x, y) = (i as u32 % width, i as u32 / width);
            let light = sun.light(t.normal(), !t.shadowed);
            let threshold = shading.dither.then(|| bayer_threshold(x, y, origin));
            t.color = ramp.pick(light, threshold);
        }
    }
}
