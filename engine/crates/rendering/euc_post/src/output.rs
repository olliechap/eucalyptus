//! The output transform (POST-08): how the graded, display-linear image becomes what the
//! display is sent. SDR is the sRGB encoding it always was. HDR keeps the graded image up to
//! paper white and expands its highlights to the display's peak, then encodes it for the
//! target: scRGB (linear, 1.0 at 80 nits, on a float target) or HDR10 (Rec. 2020 primaries
//! with the PQ curve, on a 10-bit target). This module holds the settings and the CPU
//! reference of what the tonemap pass does.

use euc_rhi::{Format, FormatClass};

/// `r.post.hdr_mode`: `sdr`, `hdr10` or `scrgb`.
pub const HDR_MODE: &str = "r.post.hdr_mode";
/// `r.post.hdr_peak_nits`: the brightest value the HDR curve reaches; 0 uses the display's.
pub const HDR_PEAK_NITS: &str = "r.post.hdr_peak_nits";

/// The luminance of 1.0 in scRGB.
pub const SCRGB_WHITE_NITS: f32 = 80.0;
/// The luminance of 1.0 in the PQ curve.
pub const PQ_PEAK_NITS: f32 = 10_000.0;
/// The power of the highlight expansion: how late in the SDR range the expansion starts.
/// At 4, middle grey moves by under half a percent at a headroom of five.
pub const HIGHLIGHT_POWER: f32 = 4.0;
/// The peak assumed for a display that has not reported one.
pub const DEFAULT_DISPLAY_PEAK_NITS: f32 = 1000.0;

/// Linear Rec. 709 to linear Rec. 2020 (both D65), by rows.
pub const REC709_TO_REC2020: [[f32; 3]; 3] = [
    [0.627_403_9, 0.329_283, 0.043_313_06],
    [0.069_097_29, 0.919_540_4, 0.011_362_32],
    [0.016_391_44, 0.088_013_31, 0.895_595_3],
];
/// Linear Rec. 2020 to linear Rec. 709, by rows.
pub const REC2020_TO_REC709: [[f32; 3]; 3] = [
    [1.660_491, -0.587_641_1, -0.072_849_86],
    [-0.124_550_5, 1.132_9, -0.008_349_42],
    [-0.018_150_76, -0.100_578_9, 1.118_729_7],
];

pub(crate) fn mat3(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// How the final image is sent to the display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OutputMode {
    /// sRGB, 0..1.
    #[default]
    Sdr,
    /// Rec. 2020 primaries, PQ curve, for a 10-bit target (`Rgb10a2Unorm`).
    Hdr10Pq,
    /// Linear Rec. 709 primaries, 1.0 at 80 nits, for a float target.
    ScRgb,
}

impl OutputMode {
    pub fn key(self) -> &'static str {
        match self {
            OutputMode::Sdr => "sdr",
            OutputMode::Hdr10Pq => "hdr10",
            OutputMode::ScRgb => "scrgb",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "sdr" => Some(OutputMode::Sdr),
            "hdr10" => Some(OutputMode::Hdr10Pq),
            "scrgb" => Some(OutputMode::ScRgb),
            _ => None,
        }
    }

    /// Whether a target of `format` can carry this mode: HDR10 needs the 10-bit format, scRGB
    /// a float one, and SDR fits anything.
    pub fn fits(self, format: Format) -> bool {
        match self {
            OutputMode::Sdr => true,
            OutputMode::Hdr10Pq => format == Format::Rgb10a2Unorm,
            OutputMode::ScRgb => {
                matches!(format.class(), FormatClass::Float16 | FormatClass::Float32)
            }
        }
    }
}

/// The HDR output settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HdrOutput {
    /// The mode asked for (`r.post.hdr_mode`). The mode used is [`Self::mode_for`] the target.
    pub mode: OutputMode,
    /// The brightest value the highlight expansion reaches, in nits (`r.post.hdr_peak_nits`);
    /// 0 uses [`Self::display_peak_nits`].
    pub peak_nits: f32,
    /// White in the UI and paper-white scene values, in nits (`r.post.paper_white`).
    pub paper_white_nits: f32,
    /// The peak the display reports, set by whoever owns the swapchain; 1000 until it is.
    pub display_peak_nits: f32,
}

impl Default for HdrOutput {
    fn default() -> Self {
        Self {
            mode: OutputMode::Sdr,
            peak_nits: 0.0,
            paper_white_nits: 200.0,
            display_peak_nits: DEFAULT_DISPLAY_PEAK_NITS,
        }
    }
}

impl HdrOutput {
    /// The mode a target of `format` gets: the one asked for when the format can carry it,
    /// SDR otherwise, so asking for HDR on an SDR target changes nothing.
    pub fn mode_for(&self, format: Format) -> OutputMode {
        if self.mode.fits(format) {
            self.mode
        } else {
            OutputMode::Sdr
        }
    }

    /// The peak in nits: the setting, or the display's when the setting is 0; never under
    /// paper white.
    pub fn peak(&self) -> f32 {
        let peak = if self.peak_nits > 0.0 {
            self.peak_nits
        } else {
            self.display_peak_nits
        };
        peak.max(self.paper_white())
    }

    pub fn paper_white(&self) -> f32 {
        self.paper_white_nits.clamp(1.0, PQ_PEAK_NITS)
    }

    /// How many times brighter than paper white the display can go, at least 1.
    pub fn headroom(&self) -> f32 {
        (self.peak() / self.paper_white()).max(1.0)
    }

    /// The highlight expansion: a graded display-linear colour (0..1, 1 being SDR white) to a
    /// colour relative to paper white, up to [`Self::headroom`]. The gain is
    /// `1 + (headroom − 1)·m⁴` of the largest channel `m`, so the dark and middle of the image
    /// are the SDR image at paper white and only its highlights rise, with hue kept.
    pub fn expand(&self, c: [f32; 3]) -> [f32; 3] {
        let c = c.map(|x| x.clamp(0.0, 1.0));
        let m = c[0].max(c[1]).max(c[2]);
        let gain = 1.0 + (self.headroom() - 1.0) * m.powf(HIGHLIGHT_POWER);
        c.map(|x| x * gain)
    }

    /// The luminance-scaled colour the display should show, in nits per channel.
    pub fn nits(&self, c: [f32; 3]) -> [f32; 3] {
        self.expand(c).map(|x| x * self.paper_white())
    }

    /// What is written to a target in `mode` for a graded display-linear colour: the sRGB
    /// encoding for SDR, nits over 80 for scRGB, and Rec. 2020 PQ for HDR10.
    pub fn encode(&self, mode: OutputMode, c: [f32; 3]) -> [f32; 3] {
        match mode {
            OutputMode::Sdr => c.map(crate::color::srgb_encode),
            OutputMode::ScRgb => self.nits(c).map(|n| n / SCRGB_WHITE_NITS),
            OutputMode::Hdr10Pq => mat3(&REC709_TO_REC2020, self.nits(c)).map(pq_encode),
        }
    }
}

const PQ_M1: f32 = 0.159_301_76;
const PQ_M2: f32 = 78.843_75;
const PQ_C1: f32 = 0.835_937_5;
const PQ_C2: f32 = 18.851_563;
const PQ_C3: f32 = 18.687_5;

/// The PQ (SMPTE ST 2084) signal, 0..1, for a luminance in nits.
pub fn pq_encode(nits: f32) -> f32 {
    let y = (nits.max(0.0) / PQ_PEAK_NITS).min(1.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y)).powf(PQ_M2)
}

/// The luminance in nits of a PQ signal.
pub fn pq_decode(signal: f32) -> f32 {
    let p = signal.clamp(0.0, 1.0).powf(1.0 / PQ_M2);
    let y = ((p - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * p)).powf(1.0 / PQ_M1);
    y * PQ_PEAK_NITS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pq_matches_the_standards_reference_points_and_round_trips() {
        // ST 2084 reference levels: 100 nits is about 0.508, 1000 about 0.752, 10000 is 1.
        assert!(
            (pq_encode(100.0) - 0.508).abs() < 1e-3,
            "{}",
            pq_encode(100.0)
        );
        assert!(
            (pq_encode(1000.0) - 0.752).abs() < 1e-3,
            "{}",
            pq_encode(1000.0)
        );
        assert!((pq_encode(10_000.0) - 1.0).abs() < 1e-5);
        assert!(pq_encode(0.0) < 1e-6);
        for nits in [0.05f32, 1.0, 80.0, 203.0, 1000.0, 4000.0] {
            let back = pq_decode(pq_encode(nits));
            assert!((back - nits).abs() / nits < 2e-3, "{nits} -> {back}");
        }
        let mut last = -1.0;
        for i in 0..100 {
            let v = pq_encode(i as f32 * 100.0);
            assert!(v > last);
            last = v;
        }
    }

    #[test]
    fn the_primaries_matrices_keep_white_and_invert_each_other() {
        let white = mat3(&REC709_TO_REC2020, [1.0; 3]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-5), "{white:?}");
        for c in [[1.0, 0.0, 0.0], [0.2, 0.7, 0.1], [0.0, 0.0, 1.0]] {
            let back = mat3(&REC2020_TO_REC709, mat3(&REC709_TO_REC2020, c));
            for i in 0..3 {
                assert!((back[i] - c[i]).abs() < 1e-4, "{c:?} -> {back:?}");
            }
        }
        // Rec. 709 red sits inside Rec. 2020: every coordinate is positive.
        assert!(mat3(&REC709_TO_REC2020, [1.0, 0.0, 0.0])
            .iter()
            .all(|v| *v > 0.0));
    }

    #[test]
    fn modes_parse_and_fall_back_to_sdr_on_a_target_that_cannot_carry_them() {
        for mode in [OutputMode::Sdr, OutputMode::Hdr10Pq, OutputMode::ScRgb] {
            assert_eq!(OutputMode::parse(mode.key()), Some(mode));
        }
        assert_eq!(OutputMode::parse("dolby"), None);
        let ask = |mode| HdrOutput {
            mode,
            ..HdrOutput::default()
        };
        let srgb8 = Format::Rgba8UnormSrgb;
        assert_eq!(ask(OutputMode::ScRgb).mode_for(srgb8), OutputMode::Sdr);
        assert_eq!(ask(OutputMode::Hdr10Pq).mode_for(srgb8), OutputMode::Sdr);
        assert_eq!(
            ask(OutputMode::ScRgb).mode_for(Format::Rgba16Float),
            OutputMode::ScRgb
        );
        assert_eq!(
            ask(OutputMode::Hdr10Pq).mode_for(Format::Rgba16Float),
            OutputMode::Sdr
        );
        assert_eq!(
            ask(OutputMode::Hdr10Pq).mode_for(Format::Rgb10a2Unorm),
            OutputMode::Hdr10Pq
        );
        assert_eq!(
            ask(OutputMode::Sdr).mode_for(Format::Rgba16Float),
            OutputMode::Sdr
        );
    }

    #[test]
    fn the_expansion_keeps_the_middle_and_reaches_the_peak() {
        let hdr = HdrOutput {
            mode: OutputMode::ScRgb,
            peak_nits: 1000.0,
            paper_white_nits: 200.0,
            ..HdrOutput::default()
        };
        assert_eq!(hdr.headroom(), 5.0);
        // SDR white becomes the peak; black stays black.
        assert_eq!(hdr.nits([1.0; 3]), [1000.0; 3]);
        assert_eq!(hdr.nits([0.0; 3]), [0.0; 3]);
        // Middle grey is the SDR image at paper white, to under half a percent.
        let grey = hdr.nits([0.18; 3])[0];
        assert!((grey / (0.18 * 200.0) - 1.0).abs() < 0.005, "{grey}");
        // Monotone, and hue kept: the channels keep their ratios.
        let mut last = -1.0;
        for i in 0..=100 {
            let v = hdr.nits([i as f32 / 100.0; 3])[0];
            assert!(v > last || i == 0);
            last = v;
        }
        let c = hdr.expand([0.9, 0.45, 0.225]);
        assert!((c[0] / c[1] - 2.0).abs() < 1e-5 && (c[1] / c[2] - 2.0).abs() < 1e-5);
        // A peak at or under paper white is no expansion: the SDR image at paper white.
        let flat = HdrOutput {
            peak_nits: 100.0,
            ..hdr
        };
        assert_eq!(flat.headroom(), 1.0);
        assert_eq!(flat.nits([1.0; 3]), [200.0; 3]);
        // No peak set: the display's, 1000 until it reports.
        let auto = HdrOutput {
            peak_nits: 0.0,
            display_peak_nits: 600.0,
            ..hdr
        };
        assert_eq!(auto.peak(), 600.0);
        assert_eq!(HdrOutput::default().peak(), DEFAULT_DISPLAY_PEAK_NITS);
    }

    #[test]
    fn each_mode_encodes_for_its_target() {
        let hdr = HdrOutput {
            mode: OutputMode::ScRgb,
            peak_nits: 1000.0,
            paper_white_nits: 200.0,
            ..HdrOutput::default()
        };
        // scRGB: paper white is 200 / 80, the peak 1000 / 80.
        assert_eq!(hdr.encode(OutputMode::ScRgb, [1.0; 3]), [12.5; 3]);
        let dim = hdr.encode(OutputMode::ScRgb, [0.1; 3])[0];
        assert!((dim - 0.1 * 2.5).abs() < 1e-3, "{dim}");
        // HDR10: white is equal PQ signals at the peak; red lands inside Rec. 2020.
        let white = hdr.encode(OutputMode::Hdr10Pq, [1.0; 3]);
        assert!(white.iter().all(|v| (v - pq_encode(1000.0)).abs() < 1e-4));
        let red = hdr.encode(OutputMode::Hdr10Pq, [1.0, 0.0, 0.0]);
        assert!(
            red[0] > red[1] && red[1] > red[2] && red[2] > 0.0,
            "{red:?}"
        );
        // SDR: the sRGB encoding, whatever the HDR numbers say.
        let sdr = hdr.encode(OutputMode::Sdr, [0.5; 3])[0];
        assert!((sdr - crate::color::srgb_encode(0.5)).abs() < 1e-7);
    }
}
