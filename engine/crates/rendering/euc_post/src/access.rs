//! Sharpening and the accessibility filters, with CPU references of what the GPU does.
//!
//! - Contrast-adaptive sharpening just before the grade: each pixel is pushed away from its four
//!   neighbours by an amount that shrinks where the neighbourhood is already near black or white,
//!   so edges get crisper without ringing past the display range. It works on the exposed colour
//!   squeezed into 0..1 by `x / (1 + x)` ([`sharpen_proxy`]), close enough to the display image
//!   for the same weights, so the grade is read once a pixel ([`cas_sharpen_hdr`]).
//! - Colour-vision filters in linear display RGB: a correction (daltonisation: the colour a
//!   person with that vision cannot tell apart is shifted into channels they can) at a strength,
//!   then an optional simulation at a severity for checking content, folded into one 3x3 matrix
//!   per simulation plane (Brettel's tritan has two), then a hue-preserving range step
//!   ([`fit_range`]) in place of a per-channel clamp.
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
/// `r.post.colorblind_simulation_severity`: how severe the simulated vision is, 0.1 to 1.
pub const COLORBLIND_SIMULATION_SEVERITY: &str = "r.post.colorblind_simulation_severity";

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

    /// Machado, Oliveira and Fernandes (2009)'s simulation matrix at full severity, in linear
    /// RGB, or the identity when off. The correction is built on it (kept by the 2026-12-08
    /// ruling); the tritan simulation itself is Brettel's ([`ColorVision::simulation`]).
    pub fn machado(self) -> Mat3 {
        match self {
            ColorVision::Off => IDENTITY,
            ColorVision::Protan => MACHADO_PROTAN[10],
            ColorVision::Deutan => MACHADO_DEUTAN[10],
            ColorVision::Tritan => [
                [1.255_528, -0.076_749, -0.178_779],
                [-0.078_411, 0.930_809, 0.147_602],
                [0.004_733, 0.691_367, 0.303_900],
            ],
        }
    }

    /// The simulation of this vision at `severity` (0 to 1; 1 is dichromacy, 0 the identity).
    ///
    /// Protan and deutan use Machado's published severity matrices, interpolated linearly
    /// between the 0.1 steps. Tritan uses Brettel, Viénot and Mollon (1997), two half-planes
    /// with a per-pixel choice ([`brettel_tritan`]), mixed with the identity by `severity`:
    /// POST-28's check found Machado's tritan matrix visibly off Brettel's (see
    /// `tritan_machado_and_brettel_disagree_visibly`).
    pub fn simulation(self, severity: f32) -> Simulation {
        let s = if severity.is_nan() {
            1.0
        } else {
            severity.clamp(0.0, 1.0)
        };
        let table = match self {
            ColorVision::Off => return Simulation::linear(IDENTITY),
            ColorVision::Protan => &MACHADO_PROTAN,
            ColorVision::Deutan => &MACHADO_DEUTAN,
            ColorVision::Tritan => {
                let b = brettel_tritan();
                return Simulation {
                    planes: b.planes.map(|m| lerp(IDENTITY, m, s)),
                    separation: b.separation,
                };
            }
        };
        let at = s * 10.0;
        let low = (at.floor() as usize).min(9);
        Simulation::linear(lerp(table[low], table[low + 1], at - low as f32))
    }

    /// The daltonisation correction at `strength` (0 to 1): the colour lost to this vision
    /// (the original minus Machado's full-severity simulation) is moved into the channels it
    /// can see, then mixed with the original by `strength`.
    ///
    /// The protan and deutan shift, lost red into green and blue at 0.7, is the
    /// error-modification matrix of Fidaner, Lin and Ozguven (2005). The tritan shift, lost
    /// blue into red and green at 0.7, is the engine's own analogue; nothing published is cited
    /// for it.
    pub fn correction(self, strength: f32) -> Mat3 {
        let shift: Mat3 = match self {
            ColorVision::Off => return IDENTITY,
            ColorVision::Protan | ColorVision::Deutan => {
                [[0.0, 0.0, 0.0], [0.7, 1.0, 0.0], [0.7, 0.0, 1.0]]
            }
            ColorVision::Tritan => [[1.0, 0.0, 0.7], [0.0, 1.0, 0.7], [0.0, 0.0, 0.0]],
        };
        let lost = sub(IDENTITY, self.machado());
        let full = add(IDENTITY, mul(shift, lost));
        let s = strength.clamp(0.0, 1.0);
        lerp(IDENTITY, full, s)
    }
}

/// Machado, Oliveira and Fernandes (2009), protanomaly, at severity 0, 0.1, ... 1: the
/// authors' published table, in linear RGB, row-major.
const MACHADO_PROTAN: [Mat3; 11] = [
    [
        [1.000_000, 0.000_000, 0.000_000],
        [0.000_000, 1.000_000, 0.000_000],
        [0.000_000, 0.000_000, 1.000_000],
    ],
    [
        [0.856_167, 0.182_038, -0.038_205],
        [0.029_342, 0.955_115, 0.015_544],
        [-0.002_880, -0.001_563, 1.004_443],
    ],
    [
        [0.734_766, 0.334_872, -0.069_637],
        [0.051_840, 0.919_198, 0.028_963],
        [-0.004_928, -0.004_209, 1.009_137],
    ],
    [
        [0.630_323, 0.465_641, -0.095_964],
        [0.069_181, 0.890_046, 0.040_773],
        [-0.006_308, -0.007_724, 1.014_032],
    ],
    [
        [0.539_009, 0.579_343, -0.118_352],
        [0.082_546, 0.866_121, 0.051_332],
        [-0.007_136, -0.011_959, 1.019_095],
    ],
    [
        [0.458_064, 0.679_578, -0.137_642],
        [0.092_785, 0.846_313, 0.060_902],
        [-0.007_494, -0.016_807, 1.024_301],
    ],
    [
        [0.385_450, 0.769_005, -0.154_455],
        [0.100_526, 0.829_802, 0.069_673],
        [-0.007_442, -0.022_190, 1.029_632],
    ],
    [
        [0.319_627, 0.849_633, -0.169_261],
        [0.106_241, 0.815_969, 0.077_790],
        [-0.007_025, -0.028_051, 1.035_076],
    ],
    [
        [0.259_411, 0.923_008, -0.182_420],
        [0.110_296, 0.804_340, 0.085_364],
        [-0.006_276, -0.034_346, 1.040_622],
    ],
    [
        [0.203_876, 0.990_338, -0.194_214],
        [0.112_975, 0.794_542, 0.092_483],
        [-0.005_222, -0.041_043, 1.046_265],
    ],
    [
        [0.152_286, 1.052_583, -0.204_868],
        [0.114_503, 0.786_281, 0.099_216],
        [-0.003_882, -0.048_116, 1.051_998],
    ],
];
/// Machado, Oliveira and Fernandes (2009), deuteranomaly, at severity 0, 0.1, ... 1: the
/// authors' published table, in linear RGB, row-major.
const MACHADO_DEUTAN: [Mat3; 11] = [
    [
        [1.000_000, 0.000_000, 0.000_000],
        [0.000_000, 1.000_000, 0.000_000],
        [0.000_000, 0.000_000, 1.000_000],
    ],
    [
        [0.866_435, 0.177_704, -0.044_139],
        [0.049_567, 0.939_063, 0.011_370],
        [-0.003_453, 0.007_233, 0.996_220],
    ],
    [
        [0.760_729, 0.319_078, -0.079_807],
        [0.090_568, 0.889_315, 0.020_117],
        [-0.006_027, 0.013_325, 0.992_702],
    ],
    [
        [0.675_425, 0.433_850, -0.109_275],
        [0.125_303, 0.847_755, 0.026_942],
        [-0.007_950, 0.018_572, 0.989_378],
    ],
    [
        [0.605_511, 0.528_560, -0.134_071],
        [0.155_318, 0.812_366, 0.032_316],
        [-0.009_376, 0.023_176, 0.986_200],
    ],
    [
        [0.547_494, 0.607_765, -0.155_259],
        [0.181_692, 0.781_742, 0.036_566],
        [-0.010_410, 0.027_275, 0.983_136],
    ],
    [
        [0.498_864, 0.674_741, -0.173_604],
        [0.205_199, 0.754_872, 0.039_929],
        [-0.011_131, 0.030_969, 0.980_162],
    ],
    [
        [0.457_771, 0.731_899, -0.189_670],
        [0.226_409, 0.731_012, 0.042_579],
        [-0.011_595, 0.034_333, 0.977_261],
    ],
    [
        [0.422_823, 0.781_057, -0.203_881],
        [0.245_752, 0.709_602, 0.044_646],
        [-0.011_843, 0.037_423, 0.974_421],
    ],
    [
        [0.392_952, 0.823_610, -0.216_562],
        [0.263_559, 0.690_210, 0.046_232],
        [-0.011_910, 0.040_281, 0.971_630],
    ],
    [
        [0.367_322, 0.860_646, -0.227_968],
        [0.280_085, 0.672_501, 0.047_413],
        [-0.011_820, 0.042_940, 0.968_881],
    ],
];

/// A colour-vision simulation: one of two matrices per pixel, `planes[0]` where
/// `dot(separation, rgb) >= 0` and `planes[1]` elsewhere. Machado's simulations are one matrix
/// (both planes the same, separation zero); Brettel's tritan has two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Simulation {
    pub planes: [Mat3; 2],
    pub separation: [f32; 3],
}

impl Simulation {
    /// One matrix for every pixel.
    pub fn linear(m: Mat3) -> Self {
        Self {
            planes: [m, m],
            separation: [0.0; 3],
        }
    }

    /// Simulates a linear RGB colour.
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        apply(&self.planes[self.plane(c)], c)
    }

    /// The plane `c` falls on: 0 or 1.
    pub fn plane(&self, c: [f32; 3]) -> usize {
        usize::from(dot(self.separation, c) < 0.0)
    }
}

/// Linear sRGB to CIE XYZ (IEC 61966-2-1, D65).
const SRGB_TO_XYZ: Mat3 = [
    [0.4124, 0.3576, 0.1805],
    [0.2126, 0.7152, 0.0722],
    [0.0193, 0.1192, 0.9505],
];
/// CIE XYZ to cone responses (Hunt-Pointer-Estevez).
const XYZ_TO_LMS: Mat3 = [
    [0.4002, 0.7076, -0.0808],
    [-0.2263, 1.1653, 0.0457],
    [0.0, 0.0, 0.9182],
];
/// The CIE 1931 2° colour matching functions at 485 nm and 660 nm, the wavelengths a
/// tritanope sees as an observer with normal vision does (Brettel, Viénot and Mollon 1997).
const XYZ_485NM: [f32; 3] = [0.05795, 0.1693, 0.6162];
const XYZ_660NM: [f32; 3] = [0.1649, 0.061, 0.0];

/// Brettel, Viénot and Mollon (1997)'s tritan simulation in linear RGB: a colour's S-cone
/// response is replaced so it lies on the half-plane through white and 485 nm, where its M:L
/// ratio is above white's, or the half-plane through white and 660 nm. Cone responses are
/// Hunt-Pointer-Estevez, scaled so white is (1, 1, 1); built from the published constants
/// above each time it is asked for.
pub fn brettel_tritan() -> Simulation {
    // Cone responses scaled so linear RGB white gives (1, 1, 1).
    let raw = mul(XYZ_TO_LMS, SRGB_TO_XYZ);
    let white = apply(&raw, [1.0; 3]);
    let scale = |v: [f32; 3]| [v[0] / white[0], v[1] / white[1], v[2] / white[2]];
    let to_lms = [
        scale(col(&raw, 0)),
        scale(col(&raw, 1)),
        scale(col(&raw, 2)),
    ];
    let to_lms = transpose(to_lms);
    let to_rgb = inverse(to_lms);
    let e = [1.0f32; 3];
    let plane = |xyz: [f32; 3]| {
        let a = scale(apply(&XYZ_TO_LMS, xyz));
        let n = cross(e, a);
        // S' = -(n.L L + n.M M) / n.S, L and M kept.
        let project: Mat3 = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-n[0] / n[2], -n[1] / n[2], 0.0],
        ];
        mul(to_rgb, mul(project, to_lms))
    };
    Simulation {
        planes: [plane(XYZ_485NM), plane(XYZ_660NM)],
        // M - L in cone space (white's M:L is 1): at or above 0 takes the 485 nm plane.
        separation: sub3(to_lms[1], to_lms[0]),
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn col(m: &Mat3, j: usize) -> [f32; 3] {
    [m[0][j], m[1][j], m[2][j]]
}

fn transpose(m: Mat3) -> Mat3 {
    [col(&m, 0), col(&m, 1), col(&m, 2)]
}

fn inverse(m: Mat3) -> Mat3 {
    let c0 = cross(m[1], m[2]);
    let c1 = cross(m[2], m[0]);
    let c2 = cross(m[0], m[1]);
    let det = dot(m[0], c0);
    transpose([c0, c1, c2]).map(|row| row.map(|v| v / det))
}

/// The hue-preserving range step after the colour-vision filter (POST-28), on the CPU as the
/// tonemap pass does it: when a channel is below 0, the colour is mixed towards its Rec.709
/// luminance just enough that its least channel is 0 (to black when the luminance is not above
/// 0); then, when a channel is above 1, the colour is scaled by 1 over its largest channel.
/// Mixing towards its own luminance keeps a colour's luminance and moves it straight towards
/// grey; scaling keeps its chromaticity. Colours already in 0..1 are unchanged.
pub fn fit_range(c: [f32; 3]) -> [f32; 3] {
    let mut c = c;
    let lo = c[0].min(c[1]).min(c[2]);
    if lo < 0.0 {
        let l = dot(c, crate::color::LUMA);
        if l <= 0.0 {
            return [0.0; 3];
        }
        let t = -lo / (l - lo);
        c = c.map(|v| v + (l - v) * t);
    }
    let hi = c[0].max(c[1]).max(c[2]);
    if hi > 1.0 {
        c = c.map(|v| v / hi);
    }
    c.map(|v| v.max(0.0))
}

/// The colour-vision filter the tonemap pass applies: the correction, then the simulation,
/// folded into one matrix per simulation plane, then [`fit_range`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorFilter {
    /// The simulation's planes, each times the correction.
    pub planes: [Mat3; 2],
    /// The simulation's separation, in the colour before correction: `separation × correction`.
    pub separation: [f32; 3],
}

impl ColorFilter {
    /// Filters a linear display RGB colour, as the GPU does.
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let plane = usize::from(dot(self.separation, c) < 0.0);
        fit_range(apply(&self.planes[plane], c))
    }

    /// The filter's colour before [`fit_range`].
    pub fn unfitted(&self, c: [f32; 3]) -> [f32; 3] {
        let plane = usize::from(dot(self.separation, c) < 0.0);
        apply(&self.planes[plane], c)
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
            // Exact at both ends: `t` 0 gives `a`, 1 gives `b`.
            out[i][j] = a[i][j] * (1.0 - t) + b[i][j] * t;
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
    /// How severe the simulated vision is, 0.1 (mild anomaly) to 1 (dichromacy).
    pub simulation_severity: f32,
}

impl Default for AccessSettings {
    fn default() -> Self {
        Self {
            sharpen: 0.2,
            flash_limiter: true,
            filter: ColorVision::Off,
            filter_strength: 1.0,
            simulation: ColorVision::Off,
            simulation_severity: 1.0,
        }
    }
}

impl AccessSettings {
    /// The filter the GPU applies: the correction, then the simulation, then the range step.
    pub fn color_filter(&self) -> ColorFilter {
        let correction = self.filter.correction(self.filter_strength);
        let sim = self.simulation.simulation(self.simulation_severity);
        let sep = sim.separation;
        ColorFilter {
            planes: sim.planes.map(|m| mul(m, correction)),
            separation: [0, 1, 2].map(|j| dot(sep, col(&correction, j))),
        }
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
            COLORBLIND_SIMULATION_SEVERITY => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(COLORBLIND_SIMULATION_SEVERITY, v))
                .is_some_and(|v| {
                    self.simulation_severity = v;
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
        assert_eq!(off.color_filter().planes, [IDENTITY; 2]);
        let red = [0.8, 0.1, 0.1];
        let green = [0.3, 0.45, 0.1];
        let sim = ColorVision::Protan.machado();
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

    /// Oklab (Ottosson 2020) of a linear RGB colour; negative channels keep their sign.
    fn oklab(c: [f32; 3]) -> [f32; 3] {
        let lms = apply(
            &[
                [0.412_221_46, 0.536_332_55, 0.051_445_995],
                [0.211_903_5, 0.680_699_5, 0.107_396_96],
                [0.088_302_46, 0.281_718_85, 0.629_978_7],
            ],
            c,
        )
        .map(f32::cbrt);
        apply(
            &[
                [0.210_454_26, 0.793_617_8, -0.004_072_047],
                [1.977_998_5, -2.428_592_2, 0.450_593_7],
                [0.025_904_037, 0.782_771_77, -0.808_675_77],
            ],
            lms,
        )
    }

    /// Oklab hue in degrees and chroma.
    fn hue(c: [f32; 3]) -> (f32, f32) {
        let [_, a, b] = oklab(c);
        (b.atan2(a).to_degrees(), a.hypot(b))
    }

    fn hue_gap(a: f32, b: f32) -> f32 {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    }

    const PRIMARIES: [[f32; 3]; 6] = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 0.0],
    ];

    /// The most the range step may move a colour's Oklab hue, in degrees. Mixing towards grey in
    /// linear RGB is a straight line there, not in Oklab, so the hue bends a little.
    const RANGE_HUE_BOUND_DEG: f32 = 6.0;

    #[test]
    fn the_range_step_keeps_the_hue_the_correction_makes() {
        let mut worst_fit = 0.0f32;
        let mut worst_clamp = 0.0f32;
        for vision in [
            ColorVision::Protan,
            ColorVision::Deutan,
            ColorVision::Tritan,
        ] {
            let m = vision.correction(1.0);
            for c in PRIMARIES {
                let raw = apply(&m, c);
                let fit = fit_range(raw);
                assert!(fit.iter().all(|v| (0.0..=1.0).contains(v)), "{fit:?}");
                let (h, chroma) = hue(raw);
                if chroma < 0.02 {
                    continue;
                }
                let gap = hue_gap(h, hue(fit).0);
                assert!(
                    gap <= RANGE_HUE_BOUND_DEG,
                    "{vision:?} {c:?}: {raw:?} -> {fit:?}, hue moved {gap}°"
                );
                worst_fit = worst_fit.max(gap);
                worst_clamp = worst_clamp.max(hue_gap(h, hue(raw.map(|v| v.clamp(0.0, 1.0))).0));
            }
        }
        eprintln!("hue moved by the range step at most {worst_fit}°, by a clamp {worst_clamp}°");
        assert!(worst_clamp > 2.0 * worst_fit, "the clamp was the worse");
        // Greys stay grey, colours in range are untouched, and the mix keeps luminance.
        for v in [0.0, 0.18, 0.5, 1.0] {
            for vision in [
                ColorVision::Protan,
                ColorVision::Deutan,
                ColorVision::Tritan,
            ] {
                let g = fit_range(apply(&vision.correction(1.0), [v; 3]));
                assert!(g.iter().all(|x| (x - v).abs() < 1e-3), "{vision:?} {g:?}");
            }
        }
        assert_eq!(fit_range([0.2, 0.5, 0.9]), [0.2, 0.5, 0.9]);
        let below = [0.6, 0.4, -0.3];
        let fit = fit_range(below);
        let luma = |c: [f32; 3]| dot(c, crate::color::LUMA);
        assert!(
            (luma(fit) - luma(below)).abs() < 1e-6 && fit[2].abs() < 1e-6,
            "{fit:?}"
        );
        assert_eq!(fit_range([2.0, 1.0, 0.5]), [1.0, 0.5, 0.25]);
        assert_eq!(fit_range([-1.0, -1.0, 0.5]), [0.0; 3], "no light left");
    }

    #[test]
    fn severity_runs_from_the_identity_to_full_dichromacy() {
        for vision in [ColorVision::Protan, ColorVision::Deutan] {
            let full = vision.simulation(1.0);
            assert_eq!(
                full,
                Simulation::linear(vision.machado()),
                "severity 1 is today's"
            );
            assert_eq!(vision.simulation(0.0), Simulation::linear(IDENTITY));
            // Between the 0.1 steps the table is interpolated.
            let table = match vision {
                ColorVision::Protan => &MACHADO_PROTAN,
                _ => &MACHADO_DEUTAN,
            };
            let half = vision.simulation(0.55).planes[0];
            let want = lerp(table[5], table[6], 0.5);
            for (r, w) in half.iter().zip(&want) {
                for (a, b) in r.iter().zip(w) {
                    assert!((a - b).abs() < 1e-5, "{half:?} vs {want:?}");
                }
            }
            assert_eq!(vision.simulation(0.5).planes[0], table[5]);
            // Every published matrix keeps grey grey: its rows sum to 1.
            for m in table {
                for row in m {
                    assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{row:?}");
                }
            }
        }
        assert_eq!(ColorVision::Tritan.simulation(1.0), brettel_tritan());
        let none = ColorVision::Tritan.simulation(0.0);
        assert_eq!(none.planes, [IDENTITY; 2]);
        assert_eq!(
            ColorVision::Off.simulation(0.3),
            Simulation::linear(IDENTITY)
        );
        let mut s = AccessSettings::default();
        assert_eq!(s.simulation_severity, 1.0);
        assert!(s.apply_setting(COLORBLIND_SIMULATION_SEVERITY, &SettingValue::Float(0.0)));
        assert_eq!(s.simulation_severity, 0.1, "clamped to the setting's range");
    }

    /// Clip 2 of the accessibility packet (blue against purple, yellow against pink), with the
    /// primaries and the browns and oranges of clip 1.
    const TRITAN_CLIPS: [(&str, [f32; 3]); 10] = [
        ("blue", [0.05, 0.1, 0.9]),
        ("purple", [0.4, 0.05, 0.8]),
        ("yellow", [0.9, 0.85, 0.05]),
        ("pink", [0.95, 0.4, 0.6]),
        ("red", [1.0, 0.0, 0.0]),
        ("green", [0.0, 1.0, 0.0]),
        ("orange", [1.0, 0.4, 0.05]),
        ("brown", [0.3, 0.15, 0.05]),
        ("cyan", [0.0, 1.0, 1.0]),
        ("magenta", [1.0, 0.0, 1.0]),
    ];

    /// POST-28 (c): Machado's tritan simulation against Brettel, Viénot and Mollon (1997).
    /// A tritanope sees two hues (the two half-planes), and Brettel's output keeps to them;
    /// Machado's tritan matrix has a determinant of 0.24, so it keeps a third dimension, and
    /// its yellow, purple, green and magenta land 25° to 50° of Oklab hue away from Brettel's,
    /// a visible difference. So the tritan simulation is Brettel's.
    #[test]
    fn tritan_machado_and_brettel_disagree_visibly() {
        let brettel = brettel_tritan();
        let machado = ColorVision::Tritan.machado();
        // Both keep white and grey.
        for v in [0.25, 1.0] {
            let g = brettel.apply([v; 3]);
            assert!(g.iter().all(|x| (x - v).abs() < 1e-4), "{g:?}");
        }
        // Each Brettel plane is flat: it loses one dimension.
        for m in brettel.planes {
            let det = dot(m[0], cross(m[1], m[2]));
            assert!(det.abs() < 1e-4, "{det}");
        }
        let det = dot(machado[0], cross(machado[1], machado[2]));
        assert!((det - 0.2356).abs() < 1e-3, "{det}");
        let mut brettel_hues = Vec::new();
        let mut worst = (0.0f32, "");
        for (name, c) in TRITAN_CLIPS {
            let b = brettel.apply(c).map(|v| v.max(0.0));
            let m = apply(&machado, c).map(|v| v.max(0.0));
            let (lb, lm) = (oklab(b), oklab(m));
            let d = ((lb[0] - lm[0]).powi(2) + (lb[1] - lm[1]).powi(2) + (lb[2] - lm[2]).powi(2))
                .sqrt();
            eprintln!(
                "{name:8} Machado {m:?} Brettel {b:?}: Oklab ΔE {d:.3}, hue {:.0}° vs {:.0}°",
                hue(m).0,
                hue(b).0
            );
            if d > worst.0 {
                worst = (d, name);
            }
            brettel_hues.push(hue(b).0);
        }
        // An Oklab difference of 0.02 is about one just-noticeable step; the worst is five.
        assert!(worst.0 > 0.1, "{worst:?}");
        // Brettel's hues fall into two groups, one per half-plane, about 150° apart.
        let near = |h: f32, at: f32| hue_gap(h, at) < 10.0;
        assert!(
            brettel_hues
                .iter()
                .all(|h| near(*h, 12.0) || near(*h, -138.0)),
            "{brettel_hues:?}"
        );
        let purple = hue(apply(&machado, TRITAN_CLIPS[1].1)).0;
        assert!(
            !near(purple, 12.0) && !near(purple, -138.0),
            "Machado: {purple}"
        );
    }

    #[test]
    fn the_filter_folds_the_correction_into_each_plane() {
        let s = AccessSettings {
            filter: ColorVision::Protan,
            simulation: ColorVision::Tritan,
            ..AccessSettings::default()
        };
        let f = s.color_filter();
        let corr = ColorVision::Protan.correction(1.0);
        let sim = brettel_tritan();
        for (_, c) in TRITAN_CLIPS {
            let want = fit_range(sim.apply(apply(&corr, c)));
            let got = f.apply(c);
            for (g, w) in got.iter().zip(&want) {
                assert!((g - w).abs() < 1e-5, "{c:?}: {got:?} vs {want:?}");
            }
        }
        assert_eq!(
            AccessSettings::default().color_filter().planes,
            [IDENTITY; 2]
        );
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
