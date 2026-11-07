//! Recoil and spread (GAME-08): deterministic from the weapon's seed and the shot's sequence
//! number, so a client and a server compute the same shot without sending recoil state.
//!
//! Recoil is a per-weapon pattern of `(pitch, yaw)` kicks in degrees, one per shot in a spray,
//! plus seeded noise; it adds up while the trigger is held and recovers toward zero at
//! `recovery_deg_per_s` once released, and the spray starts over when it is back at zero.
//! Spread is a cone whose half-angle starts at `base_deg`, grows by `per_shot_deg` a shot up to
//! `max_deg` and shrinks at `recovery_deg_per_s` once the trigger is released; aiming multiplies
//! it. Each shot's direction
//! inside the cone comes from the shot's own seeded stream.

use euc_math::{det, Rng, StreamId, Vec3};
use serde::{Deserialize, Serialize};

/// A weapon's recoil pattern.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecoilPattern {
    /// `(pitch up, yaw right)` in degrees for each shot of a spray; the last repeats.
    #[serde(default)]
    pub kicks: Vec<(f32, f32)>,
    /// Up to this many degrees of seeded noise on each kick, each axis.
    #[serde(default)]
    pub noise_deg: f32,
    /// How fast the offset returns once the trigger is released, degrees per second.
    #[serde(default)]
    pub recovery_deg_per_s: f32,
}

/// A weapon's spread cone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpreadModel {
    pub base_deg: f32,
    pub per_shot_deg: f32,
    pub max_deg: f32,
    pub recovery_deg_per_s: f32,
    /// Multiplies the cone while aiming.
    pub aim_multiplier: f32,
}

impl Default for SpreadModel {
    fn default() -> Self {
        Self {
            base_deg: 0.0,
            per_shot_deg: 0.0,
            max_deg: 0.0,
            recovery_deg_per_s: 0.0,
            aim_multiplier: 1.0,
        }
    }
}

/// Where a weapon's recoil and spread are now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RecoilState {
    /// Accumulated offset from the view, degrees.
    pub pitch_deg: f32,
    pub yaw_deg: f32,
    /// Spread added by the shots so far, degrees.
    pub bloom_deg: f32,
    /// The shot's place in the current spray.
    pub spray_index: u32,
}

/// The seeded stream for one shot of a weapon.
pub fn shot_rng(seed: u64, shot_seq: u32) -> Rng {
    Rng::stream(seed, StreamId(0x5807_0000_0000_0000 | u64::from(shot_seq)))
}

/// The seed pellet `pellet` of a shot draws its spread from: the weapon's own for pellet 0, so a
/// one-pellet weapon is unchanged, and a different stream for each other pellet.
pub fn pellet_seed(seed: u64, pellet: u8) -> u64 {
    if pellet == 0 {
        seed
    } else {
        seed ^ u64::from(pellet).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }
}

/// A symmetric draw in `-1..1`.
fn signed(rng: &mut Rng) -> f32 {
    rng.f32() * 2.0 - 1.0
}

impl RecoilState {
    /// The cone half-angle for the next shot.
    pub fn spread_deg(&self, model: &SpreadModel, aiming: bool) -> f32 {
        let cone = (model.base_deg + self.bloom_deg).min(model.max_deg.max(model.base_deg));
        if aiming {
            cone * model.aim_multiplier
        } else {
            cone
        }
    }

    /// Adds one shot's kick and bloom.
    pub fn kick(
        &mut self,
        pattern: &RecoilPattern,
        spread: &SpreadModel,
        seed: u64,
        shot_seq: u32,
    ) {
        let mut rng = shot_rng(seed, shot_seq);
        // The spread draws come first in the stream; the kick noise after them.
        let _ = (rng.f32(), rng.f32());
        let (p, y) = pattern
            .kicks
            .get(self.spray_index as usize)
            .or(pattern.kicks.last())
            .copied()
            .unwrap_or((0.0, 0.0));
        self.pitch_deg += p + signed(&mut rng) * pattern.noise_deg;
        self.yaw_deg += y + signed(&mut rng) * pattern.noise_deg;
        self.bloom_deg =
            (self.bloom_deg + spread.per_shot_deg).min((spread.max_deg - spread.base_deg).max(0.0));
        self.spray_index += 1;
    }

    /// One tick of recovery. Both recoil and bloom recover only with the trigger released.
    pub fn recover(
        &mut self,
        pattern: &RecoilPattern,
        spread: &SpreadModel,
        dt: f32,
        holding: bool,
    ) {
        let toward = |v: f32, step: f32| {
            if v.abs() <= step {
                0.0
            } else {
                v - step * v.signum()
            }
        };
        if !holding {
            let len = (self.pitch_deg * self.pitch_deg + self.yaw_deg * self.yaw_deg).sqrt();
            let step = pattern.recovery_deg_per_s * dt;
            if len <= step || len == 0.0 {
                self.pitch_deg = 0.0;
                self.yaw_deg = 0.0;
            } else {
                let k = (len - step) / len;
                self.pitch_deg *= k;
                self.yaw_deg *= k;
            }
            if self.pitch_deg == 0.0 && self.yaw_deg == 0.0 {
                self.spray_index = 0;
            }
            self.bloom_deg = toward(self.bloom_deg, spread.recovery_deg_per_s * dt);
        }
    }
}

/// `v` turned by `radians` about the unit `axis`, with [`det`] trigonometry so strict mode gives
/// the same bits on every platform.
fn rotate(v: Vec3, axis: Vec3, radians: f32) -> Vec3 {
    let (s, c) = (det::sin(radians), det::cos(radians));
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}

/// The direction of shot `shot_seq`: `view` turned by the recoil offset, then a seeded point in
/// a cone of `spread_deg`. The same inputs give the same bits everywhere in
/// [`det::set_strict`] mode.
pub fn shot_direction(
    view: Vec3,
    recoil: &RecoilState,
    spread_deg: f32,
    seed: u64,
    shot_seq: u32,
) -> Vec3 {
    let view = view.normalize_or_zero();
    if view == Vec3::ZERO {
        return view;
    }
    let up = if view.y.abs() > 0.999 {
        Vec3::new(0.0, 0.0, -1.0)
    } else {
        Vec3::UP
    };
    let right = view.cross(up).normalize_or_zero();
    let true_up = right.cross(view).normalize_or_zero();
    let pitched = rotate(view, right, recoil.pitch_deg.to_radians());
    let kicked = rotate(pitched, true_up, -recoil.yaw_deg.to_radians()).normalize_or_zero();
    if spread_deg <= 0.0 {
        return kicked;
    }
    let mut rng = shot_rng(seed, shot_seq);
    // Uniform over the cone's cap: the cosine off the axis by area, then the angle around it.
    let (u, v) = (rng.f32(), rng.f32());
    let cos_off = 1.0 - u * (1.0 - det::cos(spread_deg.to_radians()));
    let sin_off = (1.0 - cos_off * cos_off).max(0.0).sqrt();
    let around = v * std::f32::consts::TAU;
    let k_right = kicked.cross(true_up).normalize_or_zero();
    let k_up = k_right.cross(kicked).normalize_or_zero();
    let side = k_right * det::cos(around) + k_up * det::sin(around);
    (kicked * cos_off + side * sin_off).normalize_or_zero()
}
