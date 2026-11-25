//! The competitive cue bar: HRTF for a voice budget, distance bands, ducking with the
//! competitive 3 dB cap, direct-path occlusion through a raycast callback, and the
//! event-to-device latency marker.
//!
//! The HRTF here is a spherical-head model rather than measured filters: each ear gets an
//! interaural time difference (Woodworth's formula), a level difference and a head-shadow
//! low-pass on the far side, plus a gentle low-pass for sources behind. It runs per voice on the
//! audio thread from a fixed delay line, for the most audible voices up to `snd.hrtf_voices`
//! (threat cues first). Measured SOFA sets with partitioned convolution are a later step.

use euc_ecs::Entity;
use euc_math::{Vec3, WorldPos};

use crate::event::SwitchId;
use crate::spatial::SPEED_OF_SOUND_M_S;
use crate::BusId;

/// The most a competitive mix lets one bus duck another, in dB.
pub const COMPETITIVE_DUCK_CAP_DB: f32 = 3.0;
/// The latency marker's name: from a post to its first sample reaching the device.
pub const LATENCY_MARKER: &str = "euc.audio.event_to_device";
/// The latency budget for a local event on the default buffer, in milliseconds.
pub const LATENCY_BUDGET_MS: f32 = 30.0;
/// Frames in each voice's HRTF delay line; the interaural delay is at most this minus two.
pub const HRTF_DELAY_FRAMES: usize = 128;
/// The head radius the HRTF model uses, in metres.
pub const HEAD_RADIUS_M: f32 = 0.0875;
/// Beyond this distance a 3D event starts late by the time its sound takes to arrive.
pub const SPEED_OF_SOUND_FROM_M: f32 = 50.0;

/// Per-ear parameters for one HRTF voice: delay in frames and a one-pole low-pass coefficient
/// (1 is open), left then right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HrtfParams {
    pub delay: [f32; 2],
    pub shadow: [f32; 2],
}

fn one_pole(cutoff_hz: f32, sample_rate: f32) -> f32 {
    if !cutoff_hz.is_finite() || cutoff_hz >= 0.45 * sample_rate {
        return 1.0;
    }
    (1.0 - (-2.0 * std::f32::consts::PI * cutoff_hz.max(10.0) / sample_rate).exp()).clamp(0.0, 1.0)
}

/// The HRTF for a source at `local` (listener axes: x right, y up, z forward): each ear's gain
/// (unit power together), delay and shadow at `sample_rate`.
pub fn hrtf_for(local: Vec3, sample_rate: f32) -> ([f32; 2], HrtfParams) {
    let flat = (local.x * local.x + local.z * local.z).sqrt();
    if flat < 1e-5 {
        let g = std::f32::consts::FRAC_1_SQRT_2;
        return (
            [g, g],
            HrtfParams {
                delay: [0.0; 2],
                shadow: [1.0; 2],
            },
        );
    }
    // Azimuth from straight ahead, positive to the right, in -pi..pi.
    let azimuth = local.x.atan2(local.z);
    let lateral = azimuth.sin().abs();
    // Woodworth: the far ear hears a / c (theta + sin theta) later, theta folded to the front.
    let theta = lateral.asin();
    let itd_s = HEAD_RADIUS_M / SPEED_OF_SOUND_M_S * (theta + theta.sin());
    let itd = (itd_s * sample_rate).clamp(0.0, (HRTF_DELAY_FRAMES - 2) as f32);
    let far_gain = 1.0 - 0.6 * lateral;
    let norm = (1.0 + far_gain * far_gain).sqrt();
    let (near, far) = (1.0 / norm, far_gain / norm);
    let shadow_far = one_pole(16_000.0 + (1_500.0 - 16_000.0) * lateral, sample_rate);
    // Sources behind lose some top end at both ears (the pinna's shadow).
    let behind = (-local.z / (flat + 1e-6)).clamp(0.0, 1.0);
    let rear = one_pole(20_000.0 + (6_000.0 - 20_000.0) * behind, sample_rate);
    let right = azimuth > 0.0;
    let (gains, delay, shadow) = if right {
        ([far, near], [itd, 0.0], [shadow_far.min(rear), rear])
    } else {
        ([near, far], [0.0, itd], [rear, shadow_far.min(rear)])
    };
    (gains, HrtfParams { delay, shadow })
}

/// Distance bands for weapon-style events: an event's switch on `group` is set to the band of
/// the emitter's distance when it is posted, so its layers pick near, mid, far or very far
/// samples.
#[derive(Clone, Debug, PartialEq)]
pub struct DistanceBands {
    pub group: SwitchId,
    /// Upper distances of the near, mid and far bands, in metres; beyond is very far.
    pub limits_m: [f32; 3],
    /// The switch values of the four bands.
    pub values: [SwitchId; 4],
}

impl Default for DistanceBands {
    /// `distance_band` with `near` to 50 m, `mid` to 150 m, `far` to 300 m (the competitive
    /// rule's range for distance-band samples) and `very_far` beyond.
    fn default() -> Self {
        Self {
            group: SwitchId::from_name("distance_band"),
            limits_m: [50.0, 150.0, 300.0],
            values: [
                SwitchId::from_name("near"),
                SwitchId::from_name("mid"),
                SwitchId::from_name("far"),
                SwitchId::from_name("very_far"),
            ],
        }
    }
}

impl DistanceBands {
    /// The band value for a distance.
    pub fn band(&self, distance_m: f32) -> SwitchId {
        let i = self
            .limits_m
            .iter()
            .position(|limit| distance_m <= *limit)
            .unwrap_or(3);
        self.values[i]
    }
}

/// While anything plays on `trigger`, `target` ducks by `depth_db`, moving at `attack_ms` and
/// `release_ms`. With the competitive mix on, the total ducking any bus takes is capped at
/// [`COMPETITIVE_DUCK_CAP_DB`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuckRule {
    pub trigger: BusId,
    pub target: BusId,
    pub depth_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
}

/// The ducking applied to `total_db` of requested ducks: all of it, or at most the cap in a
/// competitive mix.
pub fn capped_duck_db(total_db: f32, competitive: bool) -> f32 {
    let total = total_db.max(0.0);
    if competitive {
        total.min(COMPETITIVE_DUCK_CAP_DB)
    } else {
        total
    }
}

/// One acoustic ray, from the listener to a point at or near an emitter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AcousticRay {
    pub from: WorldPos,
    pub to: WorldPos,
    /// The emitter the ray is cast for, so the query can ignore the emitter's own body. `None`
    /// ignores nothing, so an emitter's own collider occludes its sound; set it for any emitter
    /// that has a body (AUD-16).
    pub emitter: Option<Entity>,
}

/// What a ray met: the share of sound that gets through (1 for a clear path), the low-pass the
/// surfaces put on it (20 kHz or more is open), and how many surfaces it crossed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OcclusionResult {
    pub transmission: f32,
    pub lowpass_hz: f32,
    pub hits: u8,
}

impl OcclusionResult {
    /// A clear path.
    pub const CLEAR: OcclusionResult = OcclusionResult {
        transmission: 1.0,
        lowpass_hz: 20_000.0,
        hits: 0,
    };
}

/// The game's physics, asked about acoustic rays in batches. Any `FnMut(&AcousticRay) ->
/// OcclusionResult` is one, so a raycast callback can be passed as it is.
pub trait AcousticQuery {
    fn occlusion_batch(&mut self, rays: &[AcousticRay], out: &mut [OcclusionResult]);
}

impl<F: FnMut(&AcousticRay) -> OcclusionResult> AcousticQuery for F {
    fn occlusion_batch(&mut self, rays: &[AcousticRay], out: &mut [OcclusionResult]) {
        for (ray, result) in rays.iter().zip(out.iter_mut()) {
            *result = self(ray);
        }
    }
}

/// The rays for one emitter: the direct path and four around the emitter, half a metre to each
/// side and up and down across the line of sight.
pub fn occlusion_rays(
    listener: WorldPos,
    emitter: WorldPos,
    source: Option<Entity>,
) -> [AcousticRay; 5] {
    let dir = emitter.relative_to(listener).normalize_or_zero();
    let mut side = dir.cross(Vec3::UP).normalize_or_zero();
    if side == Vec3::ZERO {
        side = Vec3::new(1.0, 0.0, 0.0);
    }
    let up = side.cross(dir).normalize_or_zero();
    let at = |offset: Vec3| AcousticRay {
        from: listener,
        to: emitter.offset(offset),
        emitter: source,
    };
    [
        at(Vec3::ZERO),
        at(side * 0.5),
        at(side * -0.5),
        at(up * 0.5),
        at(up * -0.5),
    ]
}

/// One emitter's occlusion from its rays: the mean transmission, and the lowest low-pass among
/// rays that hit something.
pub fn combine_rays(results: &[OcclusionResult]) -> OcclusionResult {
    if results.is_empty() {
        return OcclusionResult::CLEAR;
    }
    let n = results.len() as f32;
    let transmission = results
        .iter()
        .map(|r| r.transmission.clamp(0.0, 1.0))
        .sum::<f32>()
        / n;
    let lowpass_hz = results
        .iter()
        .filter(|r| r.hits > 0)
        .map(|r| r.lowpass_hz)
        .fold(20_000.0f32, f32::min);
    let hits = results.iter().map(|r| r.hits).max().unwrap_or(0);
    OcclusionResult {
        transmission,
        lowpass_hz,
        hits,
    }
}

/// The start delay for a 3D event `distance_m` away: none within
/// [`SPEED_OF_SOUND_FROM_M`], then the travel time, capped at `cap_ms` (0 turns it off).
pub fn speed_of_sound_delay_ms(distance_m: f32, cap_ms: u32) -> f32 {
    if cap_ms == 0 || distance_m <= SPEED_OF_SOUND_FROM_M || !distance_m.is_finite() {
        return 0.0;
    }
    (distance_m / SPEED_OF_SOUND_M_S * 1000.0).min(cap_ms as f32)
}

/// The latency marker's figures: from a post to its first sample at the device.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatencyMarker {
    pub count: u64,
    pub last_ms: f32,
    pub max_ms: f32,
    pub mean_ms: f32,
}

impl LatencyMarker {
    pub(crate) fn record(&mut self, ms: f32) {
        if !ms.is_finite() {
            return;
        }
        self.count += 1;
        self.last_ms = ms;
        self.max_ms = self.max_ms.max(ms);
        self.mean_ms += (ms - self.mean_ms) / self.count as f32;
    }

    /// Whether the worst sample is inside [`LATENCY_BUDGET_MS`].
    pub fn within_budget(&self) -> bool {
        self.max_ms <= LATENCY_BUDGET_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hrtf_delays_and_shadows_the_far_ear() {
        let (gains, p) = hrtf_for(Vec3::new(1.0, 0.0, 0.0), 48_000.0);
        assert!(gains[1] > gains[0], "right source: louder right");
        assert!((gains[0] * gains[0] + gains[1] * gains[1] - 1.0).abs() < 1e-5);
        assert_eq!(p.delay[1], 0.0);
        // a/c (pi/2 + 1) at 48 kHz is about 31.5 frames.
        assert!((p.delay[0] - 31.5).abs() < 0.5, "{:?}", p.delay);
        assert!(p.shadow[0] < p.shadow[1], "far ear darker");
        let (front, f) = hrtf_for(Vec3::new(0.0, 0.0, 1.0), 48_000.0);
        assert!((front[0] - front[1]).abs() < 1e-6 && f.delay == [0.0, 0.0]);
        let (_, back) = hrtf_for(Vec3::new(0.0, 0.0, -1.0), 48_000.0);
        assert!(
            back.shadow[0] < 1.0 && back.shadow[1] < 1.0,
            "behind: duller"
        );
        let (left, l) = hrtf_for(Vec3::new(-1.0, 0.0, 0.2), 48_000.0);
        assert!(left[0] > left[1] && l.delay[1] > 0.0);
    }

    #[test]
    fn bands_ducks_rays_and_delays() {
        let b = DistanceBands::default();
        assert_eq!(b.band(10.0), SwitchId::from_name("near"));
        assert_eq!(b.band(150.0), SwitchId::from_name("mid"));
        assert_eq!(b.band(299.0), SwitchId::from_name("far"));
        assert_eq!(b.band(1000.0), SwitchId::from_name("very_far"));
        assert_eq!(capped_duck_db(9.0, true), 3.0);
        assert_eq!(capped_duck_db(9.0, false), 9.0);
        let rays = occlusion_rays(
            WorldPos::ORIGIN,
            WorldPos::ORIGIN.offset(Vec3::new(0.0, 0.0, 10.0)),
            None,
        );
        assert_eq!(
            rays[0].to,
            WorldPos::ORIGIN.offset(Vec3::new(0.0, 0.0, 10.0))
        );
        assert!((rays[1].to.relative_to(rays[0].to).length() - 0.5).abs() < 1e-5);
        let wall = OcclusionResult {
            transmission: 0.2,
            lowpass_hz: 800.0,
            hits: 1,
        };
        let c = combine_rays(&[wall, wall, OcclusionResult::CLEAR, wall, wall]);
        assert!((c.transmission - 0.36).abs() < 1e-5 && c.lowpass_hz == 800.0 && c.hits == 1);
        assert_eq!(speed_of_sound_delay_ms(30.0, 300), 0.0);
        assert!((speed_of_sound_delay_ms(68.6, 300) - 200.0).abs() < 0.01);
        assert_eq!(speed_of_sound_delay_ms(1000.0, 300), 300.0);
        assert_eq!(speed_of_sound_delay_ms(1000.0, 0), 0.0);
    }
}
