//! The colour pipeline on the CPU: tonemappers, the grade, the 3D LUT bake the GPU samples, and
//! `.cube` LUTs. [`grade_color`] is the direct evaluation; [`bake_lut`] stores it in a
//! [`Lut3d`] over a log2 shaper, so the GPU's grade-and-tonemap pass costs one 3D lookup.

use std::sync::Arc;

use crate::PostError;

/// Scene-linear middle grey.
pub const MIDDLE_GREY: f32 = 0.18;
/// Lowest stop the LUT shaper covers, relative to middle grey (AgX's log2 range).
pub const LUT_MIN_EV: f32 = -10.0;
/// Highest stop the LUT shaper covers, relative to middle grey.
pub const LUT_MAX_EV: f32 = 6.5;
/// Rec. 709 luminance weights.
pub const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// LUT coordinate (0..1) of an exposed scene-linear value: log2 around middle grey.
pub fn lut_encode(x: f32) -> f32 {
    let ev = (x.max(1e-10) / MIDDLE_GREY).log2();
    ((ev - LUT_MIN_EV) / (LUT_MAX_EV - LUT_MIN_EV)).clamp(0.0, 1.0)
}

/// The scene-linear value at LUT coordinate `u`.
pub fn lut_decode(u: f32) -> f32 {
    MIDDLE_GREY * (LUT_MIN_EV + u.clamp(0.0, 1.0) * (LUT_MAX_EV - LUT_MIN_EV)).exp2()
}

/// The curve that maps scene light to the display (`r.post.tonemapper`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tonemapper {
    /// AgX (Troy Sobotka's open configuration): highlights desaturate smoothly. The default.
    #[default]
    Agx,
    /// Stephen Hill's fit of the ACES reference and output transforms.
    AcesFitted,
    /// Khronos PBR Neutral: keeps base colours, compresses only the top.
    Neutral,
}

impl Tonemapper {
    /// Parses an `r.post.tonemapper` value.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "agx" => Some(Tonemapper::Agx),
            "aces" => Some(Tonemapper::AcesFitted),
            "neutral" => Some(Tonemapper::Neutral),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tonemapper::Agx => "agx",
            Tonemapper::AcesFitted => "aces",
            Tonemapper::Neutral => "neutral",
        }
    }

    /// Display-linear 0..1 from exposed scene-linear colour.
    pub fn apply(self, c: [f32; 3]) -> [f32; 3] {
        match self {
            Tonemapper::Agx => agx(c),
            Tonemapper::AcesFitted => aces_fitted(c),
            Tonemapper::Neutral => pbr_neutral(c),
        }
    }
}

fn mat3(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// AgX base look: inset, log2 encoding, sigmoid, outset, then the 2.2 display EOTF.
pub fn agx(c: [f32; 3]) -> [f32; 3] {
    const INSET: [[f32; 3]; 3] = [
        [0.842_479_06, 0.078_433_6, 0.079_223_745],
        [0.042_328_242, 0.878_468_6, 0.079_166_13],
        [0.042_375_655, 0.078_433_6, 0.879_143],
    ];
    const OUTSET: [[f32; 3]; 3] = [
        [1.196_879, -0.098_020_88, -0.099_029_74],
        [-0.052_896_85, 1.151_903_1, -0.098_961_18],
        [-0.052_971_635, -0.098_043_45, 1.151_073_7],
    ];
    let v = mat3(&INSET, c.map(|x| x.max(0.0)));
    let v = v.map(|x| {
        let t = lut_encode(x);
        // Sixth-order fit of the AgX sigmoid.
        let t2 = t * t;
        let t4 = t2 * t2;
        15.5 * t4 * t2 - 40.14 * t4 * t + 31.96 * t4 - 6.868 * t2 * t + 0.4298 * t2 + 0.1191 * t
            - 0.00232
    });
    mat3(&OUTSET, v).map(|x| x.max(0.0).powf(2.2).min(1.0))
}

/// ACES fitted (Stephen Hill): input matrix, RRT and ODT fit, output matrix.
pub fn aces_fitted(c: [f32; 3]) -> [f32; 3] {
    const INPUT: [[f32; 3]; 3] = [
        [0.597_19, 0.354_58, 0.048_23],
        [0.076, 0.908_34, 0.015_66],
        [0.028_4, 0.133_83, 0.837_77],
    ];
    const OUTPUT: [[f32; 3]; 3] = [
        [1.604_75, -0.531_08, -0.073_67],
        [-0.102_08, 1.108_13, -0.006_05],
        [-0.003_27, -0.072_76, 1.076_02],
    ];
    let v = mat3(&INPUT, c.map(|x| x.max(0.0)));
    let v = v.map(|x| {
        (x * (x + 0.024_578_6) - 0.000_090_537) / (x * (0.983_729 * x + 0.432_951) + 0.238_081)
    });
    mat3(&OUTPUT, v).map(|x| x.clamp(0.0, 1.0))
}

/// Khronos PBR Neutral.
pub fn pbr_neutral(c: [f32; 3]) -> [f32; 3] {
    const START: f32 = 0.8 - 0.04;
    const DESATURATION: f32 = 0.15;
    let mut c = c.map(|x| x.max(0.0));
    let x = c[0].min(c[1]).min(c[2]);
    let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    c = c.map(|v| v - offset);
    let peak = c[0].max(c[1]).max(c[2]);
    if peak < START {
        return c.map(|v| v.clamp(0.0, 1.0));
    }
    let d = 1.0 - START;
    let new_peak = 1.0 - d * d / (peak + d - START);
    c = c.map(|v| v * new_peak / peak);
    let g = 1.0 - 1.0 / (DESATURATION * (peak - new_peak) + 1.0);
    c.map(|v| (v + (new_peak - v) * g).clamp(0.0, 1.0))
}

/// sRGB encoding of a display-linear value.
pub fn srgb_encode(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Display-linear value of an sRGB-encoded one.
pub fn srgb_decode(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear sRGB colour of a blackbody at `kelvin`, with luminance 1 (Kang et al. 2002 locus).
pub fn blackbody(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1667.0, 25000.0);
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.266_123_9e9 / t3 - 0.234_358_9e6 / t2 + 0.877_695_6e3 / t + 0.179_910
    } else {
        -3.025_846_9e9 / t3 + 2.107_038e6 / t2 + 222.634_7 / t + 0.240_390
    };
    let (x2, x3) = (x * x, x * x * x);
    let y = if t <= 2222.0 {
        -1.106_381_4 * x3 - 1.348_110_2 * x2 + 2.185_558_3 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x3 - 1.374_186 * x2 + 2.091_37 * x - 0.167_488_7
    } else {
        3.081_758 * x3 - 5.873_387 * x2 + 3.751_13 * x - 0.370_014_8
    };
    let (big_x, big_z) = (x / y, (1.0 - x - y) / y);
    [
        3.240_454_2 * big_x - 1.537_138_5 - 0.498_531_4 * big_z,
        -0.969_266 * big_x + 1.876_010_8 + 0.041_556 * big_z,
        0.055_643_4 * big_x - 0.204_025_9 + 1.057_225_2 * big_z,
    ]
}

/// A 3D colour LUT: `size³` RGB entries, red fastest, then green, then blue.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3d {
    pub size: u32,
    pub data: Vec<[f32; 3]>,
}

impl Lut3d {
    /// Trilinear lookup of `coord` in 0..1 per channel.
    pub fn sample(&self, coord: [f32; 3]) -> [f32; 3] {
        let n = self.size.max(1) as usize;
        let max = (n - 1) as f32;
        let mut base = [0usize; 3];
        let mut frac = [0.0f32; 3];
        for i in 0..3 {
            let p = coord[i].clamp(0.0, 1.0) * max;
            let b = (p.floor() as usize).min(n.saturating_sub(2));
            base[i] = b;
            frac[i] = if n > 1 { p - b as f32 } else { 0.0 };
        }
        let at = |r: usize, g: usize, b: usize| -> [f32; 3] {
            let (r, g, b) = (r.min(n - 1), g.min(n - 1), b.min(n - 1));
            self.data
                .get((b * n + g) * n + r)
                .copied()
                .unwrap_or([0.0; 3])
        };
        let mut out = [0.0; 3];
        for corner in 0..8 {
            let (dr, dg, db) = (corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
            let w = [dr, dg, db]
                .iter()
                .enumerate()
                .map(|(i, &d)| if d == 1 { frac[i] } else { 1.0 - frac[i] })
                .product::<f32>();
            let v = at(base[0] + dr, base[1] + dg, base[2] + db);
            for c in 0..3 {
                out[c] += v[c] * w;
            }
        }
        out
    }

    /// The table as `Rgba16Float` texels, alpha 1.
    pub fn to_rgba16f(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * 8);
        for texel in &self.data {
            for v in [texel[0], texel[1], texel[2], 1.0] {
                out.extend(euc_rhi::f32_to_f16(v).to_le_bytes());
            }
        }
        out
    }
}

/// An authored LUT read from a `.cube` file (Adobe / Resolve format).
#[derive(Clone, Debug, PartialEq)]
pub struct CubeLut {
    pub title: String,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub table: Lut3d,
}

impl CubeLut {
    /// Largest `LUT_3D_SIZE` accepted.
    pub const MAX_SIZE: u32 = 129;

    /// Parses `.cube` text: `TITLE`, `LUT_3D_SIZE`, `DOMAIN_MIN`, `DOMAIN_MAX`, then `size³`
    /// rows of three numbers, red fastest. 1D LUTs are refused.
    pub fn parse(text: &str) -> Result<Self, PostError> {
        let bad = |line: usize, what: &str| PostError::InvalidLut(format!("line {line}: {what}"));
        let mut title = String::new();
        let mut size = None;
        let mut domain_min = [0.0; 3];
        let mut domain_max = [1.0; 3];
        let mut data = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut words = line.split_whitespace();
            let first = words.next().unwrap_or("");
            let three = |words: std::str::SplitWhitespace<'_>| -> Option<[f32; 3]> {
                let v: Vec<f32> = words
                    .map(|w| w.parse::<f32>().ok())
                    .collect::<Option<_>>()?;
                (v.len() == 3 && v.iter().all(|x| x.is_finite())).then(|| [v[0], v[1], v[2]])
            };
            match first {
                "TITLE" => title = line["TITLE".len()..].trim().trim_matches('"').to_string(),
                "LUT_3D_SIZE" => {
                    let n: u32 = words
                        .next()
                        .and_then(|w| w.parse().ok())
                        .ok_or_else(|| bad(line_no, "LUT_3D_SIZE needs a number"))?;
                    if !(2..=Self::MAX_SIZE).contains(&n) {
                        return Err(bad(line_no, "LUT_3D_SIZE must be 2 to 129"));
                    }
                    size = Some(n);
                    data.reserve((n * n * n) as usize);
                }
                "LUT_1D_SIZE" => return Err(bad(line_no, "1D LUTs are not supported")),
                "DOMAIN_MIN" => {
                    domain_min = three(words).ok_or_else(|| bad(line_no, "bad DOMAIN_MIN"))?
                }
                "DOMAIN_MAX" => {
                    domain_max = three(words).ok_or_else(|| bad(line_no, "bad DOMAIN_MAX"))?
                }
                _ if first.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
                _ => {
                    let n = size.ok_or_else(|| bad(line_no, "data before LUT_3D_SIZE"))?;
                    if data.len() >= (n * n * n) as usize {
                        return Err(bad(line_no, "more rows than LUT_3D_SIZE³"));
                    }
                    let row = three(line.split_whitespace())
                        .ok_or_else(|| bad(line_no, "a row needs three numbers"))?;
                    data.push(row);
                }
            }
        }
        let size = size.ok_or_else(|| PostError::InvalidLut("no LUT_3D_SIZE".into()))?;
        if data.len() != (size * size * size) as usize {
            return Err(PostError::InvalidLut(format!(
                "{} rows for a {size}³ LUT",
                data.len()
            )));
        }
        if (0..3).any(|i| domain_max[i] <= domain_min[i]) {
            return Err(PostError::InvalidLut("empty domain".into()));
        }
        Ok(Self {
            title,
            domain_min,
            domain_max,
            table: Lut3d { size, data },
        })
    }

    /// Looks up an input colour in the LUT's domain.
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let coord = [0, 1, 2]
            .map(|i| (c[i] - self.domain_min[i]) / (self.domain_max[i] - self.domain_min[i]));
        self.table.sample(coord)
    }
}

/// Colour grading parameters. [`bake_lut`] turns them into one 3D LUT whenever they change.
///
/// The chain: white balance, contrast and saturation on exposed scene-linear colour, the
/// tonemapper, then lift, gamma and gain on the sRGB-encoded image (the same formula as the CPU
/// [`crate::grade`]), then the authored LUT on the sRGB-encoded image, blended by `lut_weight`.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorGrade {
    /// White point the camera balances to, in kelvin. 6500 changes nothing; lower is cooler.
    pub white_balance_k: f32,
    /// Green (negative) to magenta (positive), -1..1.
    pub tint: f32,
    /// Added before gamma, per channel; `w` adds to every channel.
    pub lift: [f32; 4],
    /// Per channel; `w` multiplies every channel.
    pub gamma: [f32; 4],
    /// Per channel; `w` multiplies every channel.
    pub gain: [f32; 4],
    pub saturation: f32,
    /// Contrast around middle grey in log space.
    pub contrast: f32,
    /// An authored LUT applied after the tonemapper.
    pub lut: Option<Arc<CubeLut>>,
    pub lut_weight: f32,
    pub tonemapper: Tonemapper,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            white_balance_k: 6500.0,
            tint: 0.0,
            lift: [0.0; 4],
            gamma: [1.0; 4],
            gain: [1.0; 4],
            saturation: 1.0,
            contrast: 1.0,
            lut: None,
            lut_weight: 1.0,
            tonemapper: Tonemapper::Agx,
        }
    }
}

impl ColorGrade {
    /// Per-channel gains for the white balance and tint, keeping luminance.
    pub fn white_balance_gains(&self) -> [f32; 3] {
        let reference = blackbody(6500.0);
        let white = blackbody(self.white_balance_k);
        let mut gains = [0, 1, 2].map(|i| reference[i] / white[i].max(1e-4));
        gains[1] *= 1.0 - 0.2 * self.tint.clamp(-1.0, 1.0);
        let l = dot(gains, LUMA).max(1e-4);
        gains.map(|g| g / l)
    }
}

/// The full grade of one exposed scene-linear colour, to display-linear 0..1.
pub fn grade_color(grade: &ColorGrade, c: [f32; 3]) -> [f32; 3] {
    let gains = grade.white_balance_gains();
    grade_with_gains(grade, gains, c)
}

fn grade_with_gains(grade: &ColorGrade, gains: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let mut c = [0, 1, 2].map(|i| (c[i] * gains[i]).max(0.0));
    if grade.contrast != 1.0 {
        c = c.map(|x| MIDDLE_GREY * (x / MIDDLE_GREY).max(0.0).powf(grade.contrast.max(0.0)));
    }
    if grade.saturation != 1.0 {
        let l = dot(c, LUMA);
        c = c.map(|x| (l + (x - l) * grade.saturation.max(0.0)).max(0.0));
    }
    let display = grade.tonemapper.apply(c);
    let mut encoded = [0, 1, 2].map(|i| {
        let lift = grade.lift[i] + grade.lift[3];
        let gamma = (grade.gamma[i] * grade.gamma[3]).max(0.01);
        let gain = grade.gain[i] * grade.gain[3];
        let x = (srgb_encode(display[i]) + lift).clamp(0.0, 1.0);
        (x.powf(1.0 / gamma) * gain).clamp(0.0, 1.0)
    });
    if let Some(lut) = &grade.lut {
        let w = grade.lut_weight.clamp(0.0, 1.0);
        let looked = lut.apply(encoded);
        encoded = [0, 1, 2].map(|i| (encoded[i] + (looked[i] - encoded[i]) * w).clamp(0.0, 1.0));
    }
    encoded.map(srgb_decode)
}

/// Bakes the grade into a `size³` LUT indexed by [`lut_encode`] of exposed scene-linear colour.
pub fn bake_lut(grade: &ColorGrade, size: u32) -> Lut3d {
    let n = size.clamp(2, CubeLut::MAX_SIZE);
    let gains = grade.white_balance_gains();
    let axis: Vec<f32> = (0..n)
        .map(|i| lut_decode(i as f32 / (n - 1) as f32))
        .collect();
    let mut data = Vec::with_capacity((n * n * n) as usize);
    for b in 0..n as usize {
        for g in 0..n as usize {
            for r in 0..n as usize {
                data.push(grade_with_gains(grade, gains, [axis[r], axis[g], axis[b]]));
            }
        }
    }
    Lut3d { size: n, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaper_round_trips_and_covers_middle_grey() {
        for x in [0.001f32, 0.05, 0.18, 1.0, 10.0] {
            let back = lut_decode(lut_encode(x));
            assert!((back - x).abs() / x < 1e-4, "{x} -> {back}");
        }
        assert!(lut_encode(0.0) == 0.0 && lut_encode(1e6) == 1.0);
    }

    #[test]
    fn tonemappers_are_monotone_and_bounded() {
        for t in [Tonemapper::Agx, Tonemapper::AcesFitted, Tonemapper::Neutral] {
            let mut last = -1.0;
            for i in 0..200 {
                let x = 0.001 * 1.08f32.powi(i);
                let y = t.apply([x; 3])[0];
                assert!((0.0..=1.0).contains(&y), "{t:?} {x} {y}");
                assert!(y >= last - 1e-5, "{t:?} not monotone at {x}");
                last = y;
            }
            assert!(t.apply([0.0; 3])[0] < 0.01);
            assert!(t.apply([100.0; 3])[0] > 0.9, "{t:?}");
        }
        // AgX maps middle grey near the display's middle grey.
        let grey = agx([MIDDLE_GREY; 3]);
        assert!((0.12..0.25).contains(&grey[0]), "{grey:?}");
        // Highlights desaturate: a saturated bright red goes toward white.
        let hot = agx([40.0, 2.0, 2.0]);
        assert!(hot[1] > 0.3, "{hot:?}");
    }

    #[test]
    fn white_balance_at_6500_is_neutral_and_lower_is_cooler() {
        let neutral = ColorGrade::default().white_balance_gains();
        assert!(
            neutral.iter().all(|g| (g - 1.0).abs() < 0.03),
            "{neutral:?}"
        );
        let tungsten = ColorGrade {
            white_balance_k: 3200.0,
            ..ColorGrade::default()
        }
        .white_balance_gains();
        assert!(tungsten[2] > tungsten[0] * 1.5, "{tungsten:?}");
    }

    #[test]
    fn lift_gamma_gain_match_the_cpu_grade() {
        let grade = ColorGrade {
            lift: [0.05, 0.0, 0.0, 0.0],
            gamma: [1.0, 1.4, 1.0, 1.0],
            gain: [1.0, 1.0, 0.8, 1.0],
            tonemapper: Tonemapper::Neutral,
            ..ColorGrade::default()
        };
        let input = [0.3, 0.3, 0.3];
        let display = Tonemapper::Neutral.apply(input);
        let pixel: Vec<u8> = display
            .iter()
            .map(|&v| (srgb_encode(v) * 255.0).round() as u8)
            .chain([255])
            .collect();
        // The CPU grade on 8-bit pixels with one lift, gamma and gain per call.
        let mut channels = Vec::new();
        for (i, (l, g, k)) in [(0.05, 1.0, 1.0), (0.0, 1.4, 1.0), (0.0, 1.0, 0.8)]
            .iter()
            .enumerate()
        {
            let mut p = pixel.clone();
            crate::grade(&mut p, *l, *g, *k);
            channels.push(p[i]);
        }
        let ours = grade_color(&grade, input).map(|v| srgb_encode(v) * 255.0);
        for i in 0..3 {
            assert!(
                (ours[i] - channels[i] as f32).abs() <= 1.5,
                "{i}: {ours:?} {channels:?}"
            );
        }
    }

    #[test]
    fn baked_lut_matches_direct_evaluation() {
        let grade = ColorGrade {
            saturation: 1.2,
            contrast: 1.1,
            white_balance_k: 5000.0,
            ..ColorGrade::default()
        };
        let worst_at = |size: u32| {
            let lut = bake_lut(&grade, size);
            let mut worst = 0.0f32;
            let mut seed = 1u32;
            for _ in 0..500 {
                let mut next = || {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 8) as f32 / (1u32 << 24) as f32
                };
                let c = [next(), next(), next()].map(|u| 0.01 * 400.0f32.powf(u));
                let direct = grade_color(&grade, c).map(srgb_encode);
                let looked = lut.sample(c.map(lut_encode)).map(srgb_encode);
                for i in 0..3 {
                    worst = worst.max((direct[i] - looked[i]).abs());
                }
            }
            worst
        };
        // Worst case in the encoded range: under ten 8-bit steps at 33, and the 65 LUT is more
        // than twice as close.
        let (coarse, fine) = (worst_at(33), worst_at(65));
        assert!(coarse < 0.04, "33: {coarse}");
        assert!(fine < 0.02 && fine < coarse / 2.0, "65: {fine}");
    }

    #[test]
    fn cube_files_parse_and_bad_ones_fail() {
        let mut text = String::from("# swap red and blue\nTITLE \"swap\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{b} {g} {r}\n"));
                }
            }
        }
        let lut = CubeLut::parse(&text).unwrap();
        assert_eq!(lut.title, "swap");
        let out = lut.apply([0.8, 0.5, 0.1]);
        assert!(
            (out[0] - 0.1).abs() < 1e-5 && (out[2] - 0.8).abs() < 1e-5,
            "{out:?}"
        );
        for bad in [
            "",
            "LUT_3D_SIZE 2\n0 0 0\n",
            "LUT_1D_SIZE 4\n",
            "LUT_3D_SIZE 1000\n",
            "0 0 0\nLUT_3D_SIZE 2\n",
            "LUT_3D_SIZE 2\n0 0 x\n",
            "LUT_3D_SIZE 2\nDOMAIN_MIN 1 1 1\nDOMAIN_MAX 0 0 0\n",
        ] {
            assert!(CubeLut::parse(bad).is_err(), "{bad:?}");
        }
    }
}
