//! Sharpening and the accessibility filters, with CPU references of what the GPU does.
//!
//! - Contrast-adaptive sharpening just before the grade: each pixel is pushed away from its four
//!   neighbours by an amount that shrinks where the neighbourhood is already near black or white,
//!   so edges get crisper without ringing past the display range. It works on the exposed colour
//!   squeezed into 0..1 by `x / (1 + x)` ([`sharpen_proxy`]), close enough to the display image
//!   for the same weights, so the grade is read once a pixel ([`cas_sharpen_hdr`]).
//! - Colour-vision filters as one 3x3 matrix in linear display RGB: a correction (daltonisation:
//!   the colour a person with that vision cannot tell apart is shifted into channels they can) at
//!   a strength, then an optional simulation for checking content.
//! - The flash limiter: the mean displayed luminance may rise by at most a share per frame;
//!   above that the frame is dimmed. Only rises are limited, and the first frame after a reset is
//!   not.

use euc_reflect::settings::SettingValue;

/// `r.post.sharpen`: contrast-adaptive sharpening strength, 0 to 1.
pub const SHARPEN: &str = "r.post.sharpen";
/// `r.post.flash_limiter`: the photosensitivity flash limiter.
pub const FLASH_LIMITER: &str = "r.post.flash_limiter";
/// `r.post.colorblind_filter`: the colour-vision correction.
pub const COLORBLIND_FILTER: &str = "r.post.colorblind_filter";
/// `r.post.colorblind_strength`: how much of the correction applies, 0 to 1.
pub const COLORBLIND_STRENGTH: &str = "r.post.colorblind_strength";
/// `r.post.colorblind_simulation`: shows the image as a kind of colour vision sees it.
pub const COLORBLIND_SIMULATION: &str = "r.post.colorblind_simulation";

/// The most the mean displayed luminance may rise in one frame, as a share, with the flash
/// limiter on. Chosen so a full-screen flash takes about a quarter of a second at 60 Hz to reach
/// four times the brightness; the threshold needs a person's review against the Harding test.
pub const FLASH_MAX_RISE: f32 = 0.1;

/// A kind of colour vision a filter corrects for or simulates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorVision {
    #[default]
    Off,
    Protan,
    Deutan,
    Tritan,
}

impl ColorVision {
    /// Reads `off`, `protan`, `deutan` or `tritan`.
    pub fn parse(text: &str) -> Option<ColorVision> {
        Some(match text {
            "off" => ColorVision::Off,
            "protan" => ColorVision::Protan,
            "deutan" => ColorVision::Deutan,
            "tritan" => ColorVision::Tritan,
            _ => return None,
        })
    }

    /// The simulation matrix in linear RGB (Machado, Oliveira and Fernandes 2009, full
    /// severity), or the identity when off.
    pub fn simulation(self) -> Mat3 {
        match self {
            ColorVision::Off => IDENTITY,
            ColorVision::Protan => [
                [0.152_286, 1.052_583, -0.204_868],
                [0.114_503, 0.786_281, 0.099_216],
                [-0.003_882, -0.048_116, 1.051_998],
            ],
            ColorVision::Deutan => [
                [0.367_322, 0.860_646, -0.227_968],
                [0.280_085, 0.672_501, 0.047_413],
                [-0.011_820, 0.042_940, 0.968_881],
            ],
            ColorVision::Tritan => [
                [1.255_528, -0.076_749, -0.178_779],
                [-0.078_411, 0.930_809, 0.147_602],
                [0.004_733, 0.691_367, 0.303_900],
            ],
        }
    }

    /// The daltonisation correction at `strength` (0 to 1): the colour lost to this vision
    /// (the original minus its simulation) is moved into the channels it can see, then mixed
    /// with the original by `strength`.
    pub fn correction(self, strength: f32) -> Mat3 {
        let shift: Mat3 = match self {
            ColorVision::Off => return IDENTITY,
            ColorVision::Protan | ColorVision::Deutan => {
                [[0.0, 0.0, 0.0], [0.7, 1.0, 0.0], [0.7, 0.0, 1.0]]
            }
            ColorVision::Tritan => [[1.0, 0.0, 0.7], [0.0, 1.0, 0.7], [0.0, 0.0, 0.0]],
        };
        let lost = sub(IDENTITY, self.simulation());
        let full = add(IDENTITY, mul(shift, lost));
        let s = strength.clamp(0.0, 1.0);
        lerp(IDENTITY, full, s)
    }
}

/// A row-major 3x3 matrix.
pub type Mat3 = [[f32; 3]; 3];

/// The identity matrix.
pub const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn mul(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn add(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = a;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] += b[i][j];
        }
    }
    out
}

fn sub(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = a;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] -= b[i][j];
        }
    }
    out
}

fn lerp(a: Mat3, b: Mat3, t: f32) -> Mat3 {
    let mut out = a;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][j] + (b[i][j] - a[i][j]) * t;
        }
    }
    out
}

/// Applies a matrix to a colour.
pub fn apply(m: &Mat3, c: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * c[0] + m[0][1] * c[1] + m[0][2] * c[2],
        m[1][0] * c[0] + m[1][1] * c[1] + m[1][2] * c[2],
        m[2][0] * c[0] + m[2][1] * c[1] + m[2][2] * c[2],
    ]
}

/// The accessibility and sharpening settings a post stack carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccessSettings {
    /// Contrast-adaptive sharpening, 0 (off) to 1.
    pub sharpen: f32,
    pub flash_limiter: bool,
    pub filter: ColorVision,
    pub filter_strength: f32,
    pub simulation: ColorVision,
}

impl Default for AccessSettings {
    fn default() -> Self {
        Self {
            sharpen: 0.2,
            flash_limiter: true,
            filter: ColorVision::Off,
            filter_strength: 1.0,
            simulation: ColorVision::Off,
        }
    }
}

impl AccessSettings {
    /// The one matrix the GPU applies: the correction, then the simulation.
    pub fn filter_matrix(&self) -> Mat3 {
        mul(
            self.simulation.simulation(),
            self.filter.correction(self.filter_strength),
        )
    }

    /// Whether the matrix does anything.
    pub fn filters(&self) -> bool {
        self.filter != ColorVision::Off || self.simulation != ColorVision::Off
    }

    /// Applies one of this module's settings. True when the key is one of them and the value
    /// fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            SHARPEN => value.as_f64().is_some_and(|v| {
                self.sharpen = (v as f32).clamp(0.0, 1.0);
                true
            }),
            FLASH_LIMITER => value.as_bool().is_some_and(|v| {
                self.flash_limiter = v;
                true
            }),
            COLORBLIND_FILTER => value
                .as_str()
                .and_then(ColorVision::parse)
                .is_some_and(|v| {
                    self.filter = v;
                    true
                }),
            COLORBLIND_STRENGTH => value.as_f64().is_some_and(|v| {
                self.filter_strength = (v as f32).clamp(0.0, 1.0);
                true
            }),
            COLORBLIND_SIMULATION => value
                .as_str()
                .and_then(ColorVision::parse)
                .is_some_and(|v| {
                    self.simulation = v;
                    true
                }),
            _ => false,
        }
    }
}

/// The weight contrast-adaptive sharpening gives a pixel's four neighbours (negative), from the
/// neighbourhood's darkest and brightest values in 0..1 and the strength.
pub fn cas_weight(min: f32, max: f32, strength: f32) -> f32 {
    let amp = (min.min(1.0 - max) / max.max(1e-5)).clamp(0.0, 1.0).sqrt();
    let peak = -1.0 / (8.0 + (5.0 - 8.0) * strength.clamp(0.0, 1.0));
    amp * peak
}

/// The 0..1 value sharpening works on for an exposed colour channel: `x / (1 + x)`.
pub fn sharpen_proxy(x: f32) -> f32 {
    let x = x.max(0.0);
    x / (1.0 + x)
}

/// The exposed colour channel a [`sharpen_proxy`] value stands for.
pub fn sharpen_unproxy(y: f32) -> f32 {
    y / (1.0 - y).max(1e-6)
}

/// Contrast-adaptive sharpening of an exposed linear image (row-major) before the grade, as the
/// GPU does it: [`cas_sharpen`] on the [`sharpen_proxy`] values, mapped back.
pub fn cas_sharpen_hdr(
    image: &[[f32; 3]],
    width: u32,
    height: u32,
    strength: f32,
) -> Vec<[f32; 3]> {
    if strength <= 0.0 {
        return image.to_vec();
    }
    let proxy: Vec<[f32; 3]> = image.iter().map(|c| c.map(sharpen_proxy)).collect();
    cas_sharpen(&proxy, width, height, strength)
        .into_iter()
        .map(|c| c.map(sharpen_unproxy))
        .collect()
}

/// Contrast-adaptive sharpening of an image with values 0..1 (row-major), per channel, with
/// edge texels repeated.
pub fn cas_sharpen(image: &[[f32; 3]], width: u32, height: u32, strength: f32) -> Vec<[f32; 3]> {
    let (w, h) = (width as i64, height as i64);
    if strength <= 0.0 || image.len() as i64 != w * h {
        return image.to_vec();
    }
    let at = |x: i64, y: i64| image[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
    let mut out = Vec::with_capacity(image.len());
    for y in 0..h {
        for x in 0..w {
            let c = at(x, y);
            let n = [at(x, y - 1), at(x, y + 1), at(x + 1, y), at(x - 1, y)];
            let mut px = [0.0; 3];
            for ch in 0..3 {
                let mn = n.iter().fold(c[ch], |m, v| m.min(v[ch]));
                let mx = n.iter().fold(c[ch], |m, v| m.max(v[ch]));
                let wgt = cas_weight(mn, mx, strength);
                let sum: f32 = n.iter().map(|v| v[ch]).sum();
                px[ch] = ((c[ch] + wgt * sum) / (1.0 + 4.0 * wgt)).clamp(0.0, 1.0);
            }
            out.push(px);
        }
    }
    out
}

/// The flash limiter's state: the mean displayed luminance it last allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlashLimiter {
    pub max_rise: f32,
    last: Option<f32>,
}

impl FlashLimiter {
    pub fn new(max_rise: f32) -> Self {
        Self {
            max_rise: max_rise.max(0.0),
            last: None,
        }
    }

    /// The gain for a frame whose mean displayed luminance would be `mean`: 1, or less when it
    /// rose faster than allowed. The GPU's exposure pass runs the same step.
    pub fn step(&mut self, mean: f32) -> f32 {
        let gain = match self.last {
            Some(last) if last > 0.0 && mean > last * (1.0 + self.max_rise) => {
                last * (1.0 + self.max_rise) / mean
            }
            _ => 1.0,
        };
        self.last = Some(mean * gain);
        gain
    }

    /// Forgets the last frame (a cut or a history reset).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharpening_raises_edge_contrast_and_leaves_flat_areas() {
        let (w, h) = (8, 4);
        let image: Vec<[f32; 3]> = (0..w * h)
            .map(|i| if i % w < 4 { [0.3; 3] } else { [0.6; 3] })
            .collect();
        let out = cas_sharpen(&image, w, h, 1.0);
        assert!((out[1][0] - 0.3).abs() < 1e-6, "flat stays flat");
        assert!(
            out[3][0] < 0.3 && out[4][0] > 0.6,
            "{:?} {:?}",
            out[3],
            out[4]
        );
        assert!(out
            .iter()
            .all(|p| p.iter().all(|v| (0.0..=1.0).contains(v))));
        assert_eq!(cas_sharpen(&image, w, h, 0.0), image);
        // Before the grade: the proxy round-trips, strength 0 changes nothing, flat stays flat.
        for x in [0.0, 0.18, 1.0, 40.0] {
            assert!((sharpen_unproxy(sharpen_proxy(x)) - x).abs() <= 1e-4 * x.max(1.0));
        }
        let hdr: Vec<[f32; 3]> = image.iter().map(|c| c.map(|v| v * 8.0)).collect();
        assert_eq!(cas_sharpen_hdr(&hdr, w, h, 0.0), hdr);
        let flat = vec![[2.0f32; 3]; (w * h) as usize];
        for (got, want) in cas_sharpen_hdr(&flat, w, h, 1.0).iter().zip(&flat) {
            assert!((got[0] - want[0]).abs() < 1e-4);
        }
        // Near white there is little headroom, so less is added.
        assert!(cas_weight(0.3, 0.95, 1.0).abs() < cas_weight(0.3, 0.6, 1.0).abs());
    }

    #[test]
    fn colour_filters_are_identity_off_and_separate_red_from_green_for_protan() {
        let off = AccessSettings::default();
        assert!(!off.filters());
        assert_eq!(off.filter_matrix(), IDENTITY);
        let red = [0.8, 0.1, 0.1];
        let green = [0.3, 0.45, 0.1];
        let sim = ColorVision::Protan.simulation();
        let gap =
            |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f32>();
        let before = gap(apply(&sim, red), apply(&sim, green));
        let corr = ColorVision::Protan.correction(1.0);
        let after = gap(
            apply(&sim, apply(&corr, red)),
            apply(&sim, apply(&corr, green)),
        );
        assert!(
            after > before,
            "the corrected pair is easier to tell apart: {before} -> {after}"
        );
        assert_eq!(ColorVision::Deutan.correction(0.0), IDENTITY);
        // Grey stays grey through correction (rows of the lost colour sum to about zero).
        let g = apply(&ColorVision::Deutan.correction(1.0), [0.5; 3]);
        assert!(g.iter().all(|v| (v - 0.5).abs() < 0.01), "{g:?}");
        let mut s = AccessSettings::default();
        assert!(s.apply_setting(COLORBLIND_FILTER, &SettingValue::Text("tritan".into())));
        assert!(s.apply_setting(COLORBLIND_STRENGTH, &SettingValue::Float(0.5)));
        assert!(s.apply_setting(SHARPEN, &SettingValue::Float(3.0)));
        assert_eq!(
            (s.filter, s.filter_strength, s.sharpen),
            (ColorVision::Tritan, 0.5, 1.0)
        );
        assert!(!s.apply_setting(COLORBLIND_FILTER, &SettingValue::Text("x".into())));
    }

    #[test]
    fn the_flash_limiter_caps_rises_only() {
        let mut f = FlashLimiter::new(0.1);
        assert_eq!(f.step(0.2), 1.0, "the first frame is not limited");
        let g = f.step(2.0);
        assert!((2.0 * g - 0.22).abs() < 1e-6, "dimmed to a 10% rise");
        let g = f.step(2.0);
        assert!((2.0 * g - 0.242).abs() < 1e-6, "and climbs 10% a frame");
        assert_eq!(f.step(0.05), 1.0, "falls are not limited");
        f.reset();
        assert_eq!(f.step(5.0), 1.0);
    }
}
