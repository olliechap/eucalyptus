//! Listener and emitter poses, speaker layouts, VBAP panning and Doppler.

use euc_math::{Vec3, WorldPos};

/// Most output channels any layout has (7.1.4).
pub const MAX_CHANNELS: usize = 12;

/// Per-output-channel gains.
pub type ChannelGains = [f32; MAX_CHANNELS];

/// Speed of sound used for Doppler, in m/s.
pub const SPEED_OF_SOUND_M_S: f32 = 343.0;

/// The output speaker layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutputProfile {
    #[default]
    Stereo,
    /// FL, FR, FC, LFE, SL, SR.
    Surround51,
    /// FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR.
    Surround714,
    /// Stereo panning for now. HRTF comes in phase 3.
    Headphones,
}

impl OutputProfile {
    pub fn channels(self) -> usize {
        match self {
            OutputProfile::Stereo | OutputProfile::Headphones => 2,
            OutputProfile::Surround51 => 6,
            OutputProfile::Surround714 => 12,
        }
    }

    /// The `snd.output` value for this profile.
    pub fn as_setting(self) -> &'static str {
        match self {
            OutputProfile::Stereo => "stereo",
            OutputProfile::Surround51 => "surround_51",
            OutputProfile::Surround714 => "surround_714",
            OutputProfile::Headphones => "headphones",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value {
            "stereo" => Some(OutputProfile::Stereo),
            "surround_51" => Some(OutputProfile::Surround51),
            "surround_714" => Some(OutputProfile::Surround714),
            "headphones" => Some(OutputProfile::Headphones),
            _ => None,
        }
    }

    /// `(channel, azimuth_deg)` of ear-level speakers. Azimuth 0 is front, positive is right.
    fn ear_ring(self) -> &'static [(usize, f32)] {
        match self {
            OutputProfile::Stereo | OutputProfile::Headphones => &[(0, -30.0), (1, 30.0)],
            OutputProfile::Surround51 => {
                &[(4, -110.0), (0, -30.0), (2, 0.0), (1, 30.0), (5, 110.0)]
            }
            OutputProfile::Surround714 => &[
                (4, -150.0),
                (6, -90.0),
                (0, -30.0),
                (2, 0.0),
                (1, 30.0),
                (7, 90.0),
                (5, 150.0),
            ],
        }
    }

    /// `(channel, azimuth_deg)` of height speakers, all at 45 degrees up.
    fn height_ring(self) -> &'static [(usize, f32)] {
        match self {
            OutputProfile::Surround714 => &[(10, -135.0), (8, -45.0), (9, 45.0), (11, 135.0)],
            _ => &[],
        }
    }
}

/// Where the listener is and which way it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenerPose {
    pub position: WorldPos,
    pub forward: Vec3,
    pub up: Vec3,
    pub velocity: Vec3,
}

impl Default for ListenerPose {
    fn default() -> Self {
        Self {
            position: WorldPos::ORIGIN,
            forward: Vec3::FORWARD,
            up: Vec3::UP,
            velocity: Vec3::ZERO,
        }
    }
}

impl ListenerPose {
    /// A listener looking straight down on a 2D game's ground plane (`z` up) from `position`
    /// (AUD-13): `screen_up` is the ground direction that is up the screen (for a camera with
    /// no yaw, `+y` or `-y`), so a sound to the screen's right pans right. Its distance gain
    /// is measured in the plane, so place it at the player's height.
    pub fn overhead(position: WorldPos, screen_up: Vec3) -> Self {
        let up = Vec3::new(screen_up.x, screen_up.y, 0.0).normalize_or_zero();
        Self {
            position,
            forward: Vec3::new(0.0, 0.0, -1.0),
            up: if up == Vec3::ZERO {
                Vec3::new(0.0, 1.0, 0.0)
            } else {
                up
            },
            velocity: Vec3::ZERO,
        }
    }

    /// `world` (a direction or offset) in listener axes: x right, y up, z forward.
    pub fn to_local(&self, world: Vec3) -> Vec3 {
        let forward = self.forward.normalize_or_zero();
        let forward = if forward == Vec3::ZERO {
            Vec3::FORWARD
        } else {
            forward
        };
        let mut right = forward.cross(self.up).normalize_or_zero();
        if right == Vec3::ZERO {
            right = forward.cross(Vec3::Z).normalize_or_zero();
        }
        let up = right.cross(forward);
        Vec3::new(world.dot(right), world.dot(up), world.dot(forward))
    }
}

/// Where an emitter is, how it moves and which way it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmitterPose {
    pub position: WorldPos,
    pub velocity: Vec3,
    pub forward: Vec3,
    /// Size of the source. Near a large source the image widens.
    pub size_m: f32,
}

impl Default for EmitterPose {
    fn default() -> Self {
        Self {
            position: WorldPos::ORIGIN,
            velocity: Vec3::ZERO,
            forward: Vec3::FORWARD,
            size_m: 0.0,
        }
    }
}

impl EmitterPose {
    pub fn at(position: WorldPos) -> Self {
        Self {
            position,
            ..Self::default()
        }
    }
}

fn wrap_deg(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a <= -180.0 {
        a += 360.0;
    }
    a
}

/// 2D VBAP over a ring sorted by azimuth. Adds unit-power gains into `out`, scaled by `scale`.
fn vbap_ring(ring: &[(usize, f32)], azimuth_deg: f32, scale: f32, out: &mut ChannelGains) {
    if ring.is_empty() {
        return;
    }
    if ring.len() == 1 {
        out[ring[0].0] += scale;
        return;
    }
    let az = wrap_deg(azimuth_deg);
    for i in 0..ring.len() {
        let (ca, a) = ring[i];
        let (cb, b) = ring[(i + 1) % ring.len()];
        let arc = wrap_deg(b - a).rem_euclid(360.0);
        let offset = (az - a).rem_euclid(360.0);
        if offset > arc {
            continue;
        }
        // Solve p = g1 * l1 + g2 * l2 with l = (sin az, cos az).
        let (sa, cosa) = a.to_radians().sin_cos();
        let (sb, cosb) = b.to_radians().sin_cos();
        let (sp, cp) = az.to_radians().sin_cos();
        let det = sa * cosb - sb * cosa;
        let (mut g1, mut g2) = if det.abs() < 1e-6 {
            (0.5f32.sqrt(), 0.5f32.sqrt())
        } else {
            ((sp * cosb - sb * cp) / det, (sa * cp - sp * cosa) / det)
        };
        g1 = g1.max(0.0);
        g2 = g2.max(0.0);
        let norm = (g1 * g1 + g2 * g2).sqrt();
        if norm > 0.0 {
            out[ca] += g1 / norm * scale;
            out[cb] += g2 / norm * scale;
        }
        return;
    }
}

/// Speaker gains with unit total power for a direction in listener axes (x right, y up,
/// z forward). `spread` from 0 (a point) to 1 (all around) blends toward even gains.
pub fn pan(profile: OutputProfile, local_dir: Vec3, spread: f32) -> ChannelGains {
    let mut gains = [0.0; MAX_CHANNELS];
    let dir = local_dir.normalize_or_zero();
    let horizontal = (dir.x * dir.x + dir.z * dir.z).sqrt();
    let azimuth = if horizontal > 1e-6 {
        dir.x.atan2(dir.z).to_degrees()
    } else {
        0.0
    };
    match profile {
        OutputProfile::Stereo | OutputProfile::Headphones => {
            // Constant-power pan on the left-right component; a stereo pair has no rear.
            let pan = dir.x.clamp(-1.0, 1.0);
            let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
            gains[0] = angle.cos();
            gains[1] = angle.sin();
        }
        _ => {
            let height = profile.height_ring();
            let elevation = dir.y.clamp(-1.0, 1.0).asin().to_degrees();
            let t = if height.is_empty() {
                0.0
            } else {
                (elevation / 45.0).clamp(0.0, 1.0)
            };
            let (h, e) = (t * std::f32::consts::FRAC_PI_2).sin_cos();
            vbap_ring(profile.ear_ring(), azimuth, e, &mut gains);
            if h > 0.0 {
                let mut top = [0.0; MAX_CHANNELS];
                vbap_ring(height, azimuth, 1.0, &mut top);
                // Straight overhead, the height ring shares the sound evenly.
                let overhead = ((elevation - 45.0) / 45.0).clamp(0.0, 1.0);
                let even = 1.0 / (height.len() as f32).sqrt();
                for &(ch, _) in height {
                    let g = top[ch];
                    gains[ch] += h * ((1.0 - overhead) * g * g + overhead * even * even).sqrt();
                }
            }
        }
    }
    let spread = if spread.is_finite() {
        spread.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if spread > 0.0 {
        let speakers: Vec<usize> = match profile {
            OutputProfile::Stereo | OutputProfile::Headphones => vec![0, 1],
            _ => profile
                .ear_ring()
                .iter()
                .chain(profile.height_ring())
                .map(|(ch, _)| *ch)
                .collect(),
        };
        let even = 1.0 / (speakers.len() as f32).sqrt();
        for ch in speakers {
            let g = gains[ch];
            gains[ch] = ((1.0 - spread) * g * g + spread * even * even).sqrt();
        }
    }
    gains
}

/// Pitch ratio from relative motion. `offset` is emitter minus listener. `amount` scales the
/// effect (0 off, 1 physical). Clamped to half and double pitch.
pub fn doppler_pitch(offset: Vec3, listener_vel: Vec3, emitter_vel: Vec3, amount: f32) -> f32 {
    if amount <= 0.0 || !amount.is_finite() {
        return 1.0;
    }
    let dist = offset.length();
    if dist < 1e-4 || !dist.is_finite() {
        return 1.0;
    }
    // Unit vector from the emitter toward the listener.
    let toward = offset * (-1.0 / dist);
    let c = SPEED_OF_SOUND_M_S;
    let listener_closing = (-listener_vel.dot(toward) * amount).clamp(-0.5 * c, 0.5 * c);
    let emitter_closing = (emitter_vel.dot(toward) * amount).clamp(-0.5 * c, 0.5 * c);
    let ratio = (c + listener_closing) / (c - emitter_closing);
    if ratio.is_finite() {
        ratio.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

/// Angular size in degrees of a source of `size_m` seen from `distance_m`.
pub fn apparent_spread_deg(size_m: f32, distance_m: f32) -> f32 {
    if size_m <= 0.0 || !size_m.is_finite() {
        return 0.0;
    }
    let d = distance_m.max(1e-3);
    (2.0 * (size_m * 0.5).atan2(d)).to_degrees().min(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power(g: &ChannelGains) -> f32 {
        g.iter().map(|g| g * g).sum()
    }

    #[test]
    fn stereo_pans_by_side_with_constant_power() {
        let right = pan(OutputProfile::Stereo, Vec3::X, 0.0);
        assert!(right[1] > 0.99 && right[0] < 0.01);
        let front = pan(OutputProfile::Stereo, Vec3::Z, 0.0);
        assert!((front[0] - front[1]).abs() < 1e-6);
        assert!((power(&front) - 1.0).abs() < 1e-5);
        let wide = pan(OutputProfile::Stereo, Vec3::X, 1.0);
        assert!((wide[0] - wide[1]).abs() < 1e-5, "full spread is even");
    }

    #[test]
    fn surround_vbap_finds_the_right_speakers() {
        // 5.1: hard left-rear lands between SL (-110) and FL (-30), nearer SL.
        let dir = Vec3::new(-0.94, 0.0, -0.34); // about -110 degrees
        let g = pan(OutputProfile::Surround51, dir, 0.0);
        assert!(g[4] > 0.95, "{g:?}");
        assert_eq!(g[3], 0.0, "LFE gets nothing");
        assert!((power(&g) - 1.0).abs() < 1e-4);
        // Straight ahead is the centre speaker.
        let c = pan(OutputProfile::Surround51, Vec3::Z, 0.0);
        assert!(c[2] > 0.999);
        // 7.1.4: a source up and to the right uses the top-front-right speaker.
        let up = Vec3::new(0.5, 0.75, 0.5);
        let g = pan(OutputProfile::Surround714, up, 0.0);
        assert!(g[9] > 0.5, "{g:?}");
        assert!((power(&g) - 1.0).abs() < 1e-3);
        // Straight overhead spreads over the height ring.
        let g = pan(OutputProfile::Surround714, Vec3::Y, 0.0);
        assert!((g[8] - g[11]).abs() < 1e-4 && g[8] > 0.4);
        // Behind on 7.1.4 is between the back speakers.
        let g = pan(OutputProfile::Surround714, Vec3::new(0.0, 0.0, -1.0), 0.0);
        assert!((g[4] - g[5]).abs() < 1e-4 && g[4] > 0.6);
    }

    #[test]
    fn listener_axes_and_doppler() {
        let listener = ListenerPose::default();
        let local = listener.to_local(Vec3::new(3.0, 0.0, 0.0));
        assert!(
            (local.x - 3.0).abs() < 1e-6,
            "+x is to the right when facing -z"
        );
        let turned = ListenerPose {
            forward: Vec3::X,
            ..ListenerPose::default()
        };
        assert!(turned.to_local(Vec3::new(3.0, 0.0, 0.0)).z > 2.99);
        // An emitter closing at 34.3 m/s is about 10% higher.
        let up = doppler_pitch(
            Vec3::new(0.0, 0.0, -100.0),
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 34.3),
            1.0,
        );
        assert!((up - 1.0 / 0.9).abs() < 1e-3, "{up}");
        let down = doppler_pitch(
            Vec3::new(0.0, 0.0, -100.0),
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, -34.3),
            1.0,
        );
        assert!(down < 1.0);
        assert_eq!(
            doppler_pitch(Vec3::Z, Vec3::ZERO, Vec3::Z * 100.0, 0.0),
            1.0
        );
        assert!(apparent_spread_deg(10.0, 1.0) > apparent_spread_deg(10.0, 50.0));
    }
}
