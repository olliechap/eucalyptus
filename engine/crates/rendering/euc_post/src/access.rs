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
//! - The flash limiter: the mean displayed luminance may rise by at most a share per sixtieth of
//!   a second, and never by more than that share in one frame, and once the last second holds
//!   the most flashes allowed a
//!   rise that would start another is held below a flash; above either the frame is dimmed. Only
//!   rises are limited. The first frame after a reset skips the rate limit but not the count.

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

/// The most the mean displayed luminance may rise in a sixtieth of a second
/// ([`FLASH_RISE_REFERENCE_HZ`]), as a share, with the flash limiter on. A frame may rise by
/// `(1 + FLASH_MAX_RISE)^(dt × 60)`, and never by more than `1 + FLASH_MAX_RISE`: from 60 fps up
/// the limit is the same at every frame rate (a full-screen change to four times the brightness
/// takes about 0.24 s), and below 60 fps it stays the old 10% a frame, which a person must rule on
/// before it is loosened (POST-16 review F6).
pub const FLASH_MAX_RISE: f32 = 0.1;
/// The rate [`FLASH_MAX_RISE`] is given at: a share per `1 / FLASH_RISE_REFERENCE_HZ` seconds.
pub const FLASH_RISE_REFERENCE_HZ: f32 = 60.0;
/// The longest frame time the rate limit counts, so a hitch does not allow a large rise.
pub const FLASH_MAX_STEP_S: f32 = 0.1;
/// The smallest relative change the limiter counts as half a flash: a rise or fall of the mean by
/// 12.5%. The Harding test and ITU-R BT.1702 count a flash as a pair of opposing changes of at
/// least 20 cd/m² with the darker state below 160 cd/m²; the limiter sees relative values, not
/// cd/m², so it takes the smallest share such a change can be, 20 / 160.
pub const FLASH_MIN_CHANGE: f32 = 0.125;
/// How long the limiter counts flashes over, in seconds.
pub const FLASH_WINDOW_S: f32 = 1.0;
/// The most flashes the limiter lets through in [`FLASH_WINDOW_S`]. The guidelines fail more than
/// three a second.
pub const FLASH_MAX_PER_WINDOW: u32 = 3;
/// The changes (half flashes) kept: the most a window can hold.
const FLASH_TURNS: usize = 2 * FLASH_MAX_PER_WINDOW as usize;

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
            SHARPEN => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(SHARPEN, v))
                .is_some_and(|v| {
                    self.sharpen = v;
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
            COLORBLIND_STRENGTH => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(COLORBLIND_STRENGTH, v))
                .is_some_and(|v| {
                    self.filter_strength = v;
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

/// The flash limiter's state: the mean displayed luminance it last allowed, and the changes it
/// let through, to count flashes. The GPU's exposure pass (`cs_exposure`) keeps the same state in
/// the view's exposure buffer and runs the same step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlashLimiter {
    /// The most the mean may rise in a sixtieth of a second, as a share.
    pub max_rise: f32,
    last: Option<f32>,
    /// Seconds since the limiter was made.
    time: f32,
    /// The brightest value since the last fall began, and the darkest since the last rise began.
    peak: f32,
    trough: f32,
    /// The direction of the last counted change: 1 a rise, -1 a fall, 0 none yet.
    dir: i8,
    /// When the last changes were counted, newest last, and how many are held.
    turns: [f32; FLASH_TURNS],
    count: usize,
}

impl FlashLimiter {
    pub fn new(max_rise: f32) -> Self {
        Self {
            max_rise: max_rise.max(0.0),
            ..Self::default()
        }
    }

    /// The gain for a frame `dt` seconds after the last whose mean displayed luminance would be
    /// `mean`: 1, or less when it rose faster than allowed or would start a flash past the most a
    /// second allows.
    pub fn step(&mut self, mean: f32, dt: f32) -> f32 {
        // A `dt` of 0 or less allows no rise and does not age the count.
        self.time += dt.max(0.0);
        let mut allowed = f32::INFINITY;
        if let Some(last) = self.last.filter(|last| *last > 0.0) {
            let frames = dt.clamp(0.0, FLASH_MAX_STEP_S) * FLASH_RISE_REFERENCE_HZ;
            let per_time = (1.0 + self.max_rise).powf(frames);
            allowed = last * per_time.min(1.0 + self.max_rise);
        }
        if self.peak > 0.0 && self.dir <= 0 && self.recent() + 1 >= FLASH_TURNS {
            // One more change, a rise and the fall after it, would make a flash past the most a
            // window allows: hold this frame just below a change.
            allowed = allowed.min(self.trough * (1.0 + 0.99 * FLASH_MIN_CHANGE));
        }
        let gain = if mean > allowed { allowed / mean } else { 1.0 };
        let shown = mean * gain;
        self.last = Some(shown);
        self.track(shown);
        gain
    }

    /// Changes counted in the last [`FLASH_WINDOW_S`].
    fn recent(&self) -> usize {
        self.turns[FLASH_TURNS - self.count..]
            .iter()
            .filter(|at| self.time - **at < FLASH_WINDOW_S)
            .count()
    }

    /// Counts a rise or fall of at least [`FLASH_MIN_CHANGE`] since the last turning point.
    fn track(&mut self, shown: f32) {
        if self.peak <= 0.0 {
            (self.peak, self.trough) = (shown, shown);
            return;
        }
        let ratio = 1.0 + FLASH_MIN_CHANGE;
        if self.dir >= 0 {
            self.peak = self.peak.max(shown);
            if shown * ratio < self.peak {
                self.turn(-1, shown);
            } else if self.dir == 0 && shown > self.trough * ratio {
                self.turn(1, shown);
            }
        } else {
            self.trough = self.trough.min(shown);
            if shown > self.trough * ratio {
                self.turn(1, shown);
            }
        }
    }

    fn turn(&mut self, dir: i8, shown: f32) {
        self.dir = dir;
        (self.peak, self.trough) = (shown, shown);
        self.turns.rotate_left(1);
        self.turns[FLASH_TURNS - 1] = self.time;
        self.count = (self.count + 1).min(FLASH_TURNS);
    }

    /// Forgets the last frame (a cut or a history reset), so the next is not rate limited. The
    /// flashes counted are kept: cutting back and forth between a dark and a bright view still
    /// counts.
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

    const AT_60: f32 = 1.0 / 60.0;

    #[test]
    fn the_flash_limiter_caps_rises_only() {
        let mut f = FlashLimiter::new(0.1);
        assert_eq!(f.step(0.2, AT_60), 1.0, "the first frame is not limited");
        let g = f.step(2.0, AT_60);
        assert!((2.0 * g - 0.22).abs() < 1e-6, "dimmed to a 10% rise");
        let g = f.step(2.0, AT_60);
        assert!((2.0 * g - 0.242).abs() < 1e-6, "and climbs 10% a frame");
        assert_eq!(f.step(0.05, AT_60), 1.0, "falls are not limited");
        f.reset();
        assert_eq!(
            f.step(5.0, AT_60),
            1.0,
            "the frame after a reset is not rate limited"
        );
    }

    /// The limited means of a full-screen square wave between 0.05 and 1.0 at `hz`, drawn at
    /// `fps` for `seconds`.
    fn square_wave(hz: f32, fps: f32, seconds: f32) -> Vec<f32> {
        let mut f = FlashLimiter::new(FLASH_MAX_RISE);
        (0..(fps * seconds) as u32)
            .map(|n| {
                let bright = (n as f32 * hz / fps).fract() < 0.5;
                let mean = if bright { 1.0 } else { 0.05 };
                mean * f.step(mean, 1.0 / fps)
            })
            .collect()
    }

    /// The most changes of at least [`FLASH_MIN_CHANGE`] in any one second of `means`, after the
    /// first, found apart from the limiter's own count.
    fn most_changes_a_second(means: &[f32], fps: f32) -> usize {
        let ratio = 1.0 + FLASH_MIN_CHANGE;
        let (mut peak, mut trough, mut dir, mut at) = (means[0], means[0], 0, Vec::new());
        for (n, &v) in means.iter().enumerate() {
            if dir >= 0 {
                peak = peak.max(v);
                if v * ratio < peak || (dir == 0 && v > trough * ratio) {
                    dir = if v * ratio < peak { -1 } else { 1 };
                    (peak, trough) = (v, v);
                    at.push(n);
                }
            } else {
                trough = trough.min(v);
                if v > trough * ratio {
                    dir = 1;
                    (peak, trough) = (v, v);
                    at.push(n);
                }
            }
        }
        let window = fps as usize;
        at.iter()
            .filter(|n| **n >= window)
            .map(|n| at.iter().filter(|m| **m <= *n && *m + window > *n).count())
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn the_rise_limit_is_the_same_at_every_frame_rate() {
        // A 3 Hz full-screen square wave swings about 2.6:1 from 60 fps up. Limited per frame
        // it swung 9.8:1 at 144 fps and was not limited at all at 240 fps.
        for fps in [60.0, 144.0, 240.0] {
            let means = square_wave(3.0, fps, 4.0);
            let settled = &means[(fps * 2.0) as usize..];
            let bright = settled.iter().copied().fold(0.0, f32::max);
            assert!(
                (2.4..2.8).contains(&(bright / 0.05)),
                "{fps} fps: brightest {bright}, a swing of {}",
                bright / 0.05
            );
        }
        // Below 60 fps the old 10% a frame still holds: 1.6:1 at 30 fps, never looser (F6).
        let means = square_wave(3.0, 30.0, 4.0);
        let bright = means[60..].iter().copied().fold(0.0, f32::max);
        assert!(bright / 0.05 < 1.65, "30 fps: a swing of {}", bright / 0.05);
        let mut f = FlashLimiter::new(FLASH_MAX_RISE);
        f.step(0.2, 1.0 / 20.0);
        let g = f.step(2.0, 1.0 / 20.0);
        assert!(
            (2.0 * g - 0.22).abs() < 1e-6,
            "at most 10% in one frame, at 20 fps too"
        );
        // A single change to four times the brightness takes about a quarter of a second.
        for fps in [60.0, 240.0] {
            let mut f = FlashLimiter::new(FLASH_MAX_RISE);
            f.step(0.2, 1.0 / fps);
            let frames = (1..)
                .find(|_| 0.8 * f.step(0.8, 1.0 / fps) >= 0.8 * 0.999)
                .unwrap();
            let seconds = frames as f32 / fps;
            assert!((0.22..0.27).contains(&seconds), "{fps} fps: {seconds} s");
        }
    }

    #[test]
    fn no_more_than_three_flashes_a_second_pass() {
        for fps in [30.0, 60.0, 144.0, 240.0] {
            for hz in [3.0, 4.0, 5.0, 10.0, 20.0] {
                if hz * 2.0 > fps {
                    continue;
                }
                let means = square_wave(hz, fps, 6.0);
                let most = most_changes_a_second(&means, fps);
                assert!(
                    most <= 2 * FLASH_MAX_PER_WINDOW as usize,
                    "{hz} Hz at {fps} fps: {most} changes in a second"
                );
            }
        }
    }

    #[test]
    fn a_frame_at_the_same_time_allows_no_rise() {
        let mut f = FlashLimiter::new(FLASH_MAX_RISE);
        f.step(0.2, AT_60);
        assert!(
            (0.8 * f.step(0.8, 0.0) - 0.2).abs() < 1e-6,
            "no time, no rise"
        );
        assert!(
            (0.8 * f.step(0.8, -1.0) - 0.2).abs() < 1e-6,
            "nor going back"
        );
    }

    #[test]
    fn the_gpu_limiter_uses_the_same_numbers() {
        let wgsl = crate::shaders::EXPOSURE_WGSL;
        for line in [
            format!("const FLASH_RISE_REFERENCE_HZ: f32 = {FLASH_RISE_REFERENCE_HZ:.1};"),
            format!("const FLASH_MAX_STEP_S: f32 = {FLASH_MAX_STEP_S:.1};"),
            format!("const FLASH_WINDOW_S: f32 = {FLASH_WINDOW_S:.1};"),
        ] {
            assert!(wgsl.contains(&line), "the exposure shader lacks {line}");
        }
        assert_eq!(FLASH_TURNS, 6, "the shader holds six changes");
        assert!(crate::shaders::COMMON_WGSL.contains("flash_turns: array<f32, 6>,"));
        assert_eq!(
            crate::feature::EXPOSURE_BYTES,
            80,
            "20 f32s, the size of `ExposureState`"
        );
    }

    #[test]
    fn cutting_back_and_forth_still_counts_flashes() {
        // A reset each frame turns the rate limit off, but not the count.
        let fps = 60.0;
        let mut f = FlashLimiter::new(FLASH_MAX_RISE);
        let means: Vec<f32> = (0..360)
            .map(|n| {
                f.reset();
                let mean = if (n / 6) % 2 == 0 { 1.0 } else { 0.05 };
                mean * f.step(mean, 1.0 / fps)
            })
            .collect();
        let most = most_changes_a_second(&means, fps);
        assert!(most <= 6, "{most} changes in a second");
        assert!(
            means.iter().any(|m| *m >= 0.99),
            "a flash the count allows is shown in full"
        );
    }
}
