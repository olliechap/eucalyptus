//! Exposure: EV100 maths, the auto-exposure settings and the CPU reference of the adaptation the
//! GPU runs.
//!
//! Scene radiance is in nits. Exposure maps the metered luminance to middle grey (0.18):
//! `exposure = 0.18 / L`, with `L = 2^EV100 / 8` the luminance a meter reads at that EV100
//! (ISO 100, K = 12.5). The physical camera gives EV100 from aperture, shutter and ISO and uses
//! the same mapping, so manual, physical and auto exposure agree.

use crate::color::MIDDLE_GREY;

/// Bins of the GPU luminance histogram.
pub const HISTOGRAM_BINS: u32 = 256;
/// EV100 at the first histogram bin.
pub const HISTOGRAM_MIN_EV: f32 = -10.0;
/// EV100 past the last histogram bin.
pub const HISTOGRAM_MAX_EV: f32 = 20.0;

/// EV100 a meter reads for luminance `nits`.
pub fn ev100_from_luminance(nits: f32) -> f32 {
    (nits.max(1e-10) * 100.0 / 12.5).log2()
}

/// Luminance a meter reads at `ev100`.
pub fn luminance_from_ev100(ev100: f32) -> f32 {
    ev100.exp2() * 12.5 / 100.0
}

/// EV100 of a physical camera: `log2(N² / t × 100 / S)`.
pub fn ev100_from_camera(aperture_f: f32, shutter_s: f32, iso: f32) -> f32 {
    let n = aperture_f.max(0.5);
    (n * n / shutter_s.max(1e-6) * 100.0 / iso.max(1.0)).log2()
}

/// The multiplier that maps luminance at `ev100` to middle grey, after `compensation_ev` stops.
pub fn exposure_from_ev100(ev100: f32, compensation_ev: f32) -> f32 {
    MIDDLE_GREY / luminance_from_ev100(ev100) * compensation_ev.exp2()
}

/// Where the meter looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Metering {
    #[default]
    Average,
    /// Weighted toward the centre of the view.
    CenterWeighted,
    /// Only the central tenth of the view.
    Spot,
}

impl Metering {
    pub(crate) fn code(self) -> u32 {
        match self {
            Metering::Average => 0,
            Metering::CenterWeighted => 1,
            Metering::Spot => 2,
        }
    }
}

/// A physical camera. Only aperture, shutter and ISO set exposure today.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalCamera {
    pub iso: f32,
    pub shutter_s: f32,
    pub aperture_f: f32,
    pub focal_length_mm: f32,
    pub sensor_mm: [f32; 2],
}

impl Default for PhysicalCamera {
    /// Sunny 16: f/16, 1/100 s, ISO 100 (EV100 about 14.6).
    fn default() -> Self {
        Self {
            iso: 100.0,
            shutter_s: 0.01,
            aperture_f: 16.0,
            focal_length_mm: 35.0,
            sensor_mm: [36.0, 24.0],
        }
    }
}

/// How exposure is chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExposureMode {
    /// From the luminance histogram, adapting at `speed_up` stops per second toward a brighter
    /// scene and `speed_down` toward a darker one, within `min_ev100..=max_ev100`.
    Auto {
        min_ev100: f32,
        max_ev100: f32,
        speed_up: f32,
        speed_down: f32,
    },
    Manual {
        ev100: f32,
    },
    PhysicalCamera(PhysicalCamera),
}

impl Default for ExposureMode {
    fn default() -> Self {
        ExposureMode::Auto {
            min_ev100: -6.0,
            max_ev100: 18.0,
            speed_up: 3.0,
            speed_down: 1.0,
        }
    }
}

/// Exposure settings of a [`crate::PostStack`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExposureSettings {
    pub mode: ExposureMode,
    /// Stops added after metering (`r.post.exposure_compensation`).
    pub compensation_ev: f32,
    pub metering: Metering,
    /// Darkest share of metered pixels the average ignores, 0..1.
    pub low_percent: f32,
    /// Brightest share ignored, 0..1.
    pub high_percent: f32,
}

impl Default for ExposureSettings {
    fn default() -> Self {
        Self {
            mode: ExposureMode::default(),
            compensation_ev: 0.0,
            metering: Metering::Average,
            low_percent: 0.1,
            high_percent: 0.05,
        }
    }
}

impl ExposureSettings {
    /// The fixed EV100 of manual and physical-camera modes; `None` for auto.
    pub fn fixed_ev100(&self) -> Option<f32> {
        match self.mode {
            ExposureMode::Auto { .. } => None,
            ExposureMode::Manual { ev100 } => Some(ev100),
            ExposureMode::PhysicalCamera(c) => {
                Some(ev100_from_camera(c.aperture_f, c.shutter_s, c.iso))
            }
        }
    }
}

/// One adaptation step, as the GPU runs it: moves `current` toward `target` at the up or down
/// speed for `dt_s` seconds, exponentially.
pub fn adapt_ev(current: f32, target: f32, dt_s: f32, speed_up: f32, speed_down: f32) -> f32 {
    let speed = if target > current {
        speed_up
    } else {
        speed_down
    };
    current + (target - current) * (1.0 - (-dt_s.clamp(0.0, 1.0) * speed.max(0.0)).exp())
}

/// The EV100 the histogram meters: the weighted mean of the bins between the low and high
/// shares. `counts` has [`HISTOGRAM_BINS`] entries. `None` when nothing was counted.
pub fn metered_ev100(counts: &[u32], low_percent: f32, high_percent: f32) -> Option<f32> {
    let total: f64 = counts.iter().map(|&c| f64::from(c)).sum();
    if total <= 0.0 {
        return None;
    }
    let low = total * f64::from(low_percent.clamp(0.0, 0.99));
    let high = total * (1.0 - f64::from(high_percent.clamp(0.0, 0.99)));
    let (mut seen, mut sum, mut weight) = (0.0f64, 0.0f64, 0.0f64);
    for (bin, &c) in counts.iter().enumerate() {
        let c = f64::from(c);
        let start = seen;
        seen += c;
        let take = (seen.min(high) - start.max(low)).max(0.0);
        sum += take * f64::from(bin_ev100(bin as u32));
        weight += take;
    }
    (weight > 0.0).then(|| (sum / weight) as f32)
}

/// EV100 at the centre of histogram bin `bin`.
pub fn bin_ev100(bin: u32) -> f32 {
    HISTOGRAM_MIN_EV
        + (bin as f32 + 0.5) / HISTOGRAM_BINS as f32 * (HISTOGRAM_MAX_EV - HISTOGRAM_MIN_EV)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ev100_maths() {
        // Sunny 16 is about EV100 15.
        let sunny = ev100_from_camera(16.0, 1.0 / 125.0, 100.0);
        assert!((sunny - 15.0).abs() < 0.05, "{sunny}");
        let l = 1234.0;
        assert!((luminance_from_ev100(ev100_from_luminance(l)) - l).abs() / l < 1e-4);
        // Exposure maps the metered luminance to middle grey, and +1 EV doubles it.
        let ev = ev100_from_luminance(500.0);
        assert!((exposure_from_ev100(ev, 0.0) * 500.0 - MIDDLE_GREY).abs() < 1e-4);
        assert!((exposure_from_ev100(ev, 1.0) / exposure_from_ev100(ev, 0.0) - 2.0).abs() < 1e-4);
    }

    #[test]
    fn adaptation_moves_toward_the_target_at_each_speed() {
        let up = adapt_ev(0.0, 10.0, 0.1, 3.0, 1.0);
        let down = adapt_ev(10.0, 0.0, 0.1, 3.0, 1.0);
        assert!(up > 0.0 && up < 10.0 && down < 10.0 && down > 0.0);
        assert!(up > 10.0 - down, "brightening is faster: {up} {down}");
        let mut ev = 0.0;
        for _ in 0..300 {
            ev = adapt_ev(ev, 8.0, 1.0 / 60.0, 3.0, 1.0);
        }
        assert!((ev - 8.0).abs() < 0.01);
    }

    #[test]
    fn metering_trims_the_ends() {
        let mut counts = vec![0u32; HISTOGRAM_BINS as usize];
        counts[100] = 80;
        counts[255] = 5; // a few very bright pixels, trimmed by the high share
        counts[0] = 15; // dark pixels, trimmed by the low share
        let ev = metered_ev100(&counts, 0.15, 0.05).unwrap();
        assert!((ev - bin_ev100(100)).abs() < 1e-3, "{ev}");
        assert!(metered_ev100(&[0; 4], 0.1, 0.1).is_none());
    }
}
