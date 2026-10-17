//! The game's numbers: `content/tuning.ron`, read through `mer_reflect`, each number also a cvar
//! named `spd.<section>.<field>` (such as `spd.fall.steer_accel_m_s2`).

use mer_gameplay::MovementParams;
use mer_reflect::settings::SettingValue;
use mer_reflect::CVarRegistry;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::scene::{CLIMBABLE_BIT, LADDER_BIT};

pub const TUNING_VERSION: u16 = 1;
/// The shipped tuning file.
pub const TUNING_RON: &str = include_str!("../content/tuning.ron");
/// Prefix of every tuning cvar.
pub const CVAR_PREFIX: &str = "spd";

#[derive(Debug, thiserror::Error)]
pub enum TuningError {
    #[error("tuning parse: {0}")]
    Parse(String),
    #[error("tuning version {0} is newer than this build reads")]
    Version(u16),
    #[error("tuning {0} must be a finite number of 0 or more")]
    Bad(String),
    #[error("tuning: {0}")]
    Invalid(String),
}

/// Moves from the mechanics table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Moves {
    pub walk_half_stick_m_s: f32,
    pub run_m_s: f32,
    pub turn_rate_deg_s: f32,
    pub stop_time_s: f32,
    pub sprint_m_s: f32,
    pub jump_apex_m: f32,
    pub crouch_m_s: f32,
    pub slide_time_s: f32,
    pub vault_min_m: f32,
    pub vault_max_m: f32,
    /// Interact grabs a ladder or the mast this close.
    pub grab_reach_m: f32,
    pub ladder_m_s: f32,
    pub mast_climb_m_s: f32,
}

impl Default for Moves {
    fn default() -> Self {
        Self {
            walk_half_stick_m_s: 2.0,
            run_m_s: 4.5,
            turn_rate_deg_s: 720.0,
            stop_time_s: 0.1,
            sprint_m_s: 6.5,
            jump_apex_m: 1.1,
            crouch_m_s: 1.6,
            slide_time_s: 1.0,
            vault_min_m: 0.5,
            vault_max_m: 1.2,
            grab_reach_m: 0.6,
            ladder_m_s: 1.5,
            mast_climb_m_s: 1.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stamina {
    pub max: f32,
    pub climb_drain_per_s: f32,
    /// Holding still on a ladder or the mast.
    pub hold_drain_per_s: f32,
    pub footing_regen_per_s: f32,
    pub hang_regen_per_s: f32,
    pub resume_at: f32,
}

impl Default for Stamina {
    fn default() -> Self {
        Self {
            max: 100.0,
            climb_drain_per_s: 8.0,
            hold_drain_per_s: 2.0,
            footing_regen_per_s: 25.0,
            hang_regen_per_s: 6.0,
            resume_at: 25.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beam {
    pub max_speed_m_s: f32,
    /// Sideways push per m/s of crosswind.
    pub wind_push_per_m_s: f32,
    pub crouch_push_scale: f32,
    /// After slipping off, the beam is ignored this long so the fall clears it.
    pub slip_grace_s: f32,
}

impl Default for Beam {
    fn default() -> Self {
        Self {
            max_speed_m_s: 2.0,
            wind_push_per_m_s: 0.12,
            crouch_push_scale: 0.5,
            slip_grace_s: 0.6,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fall {
    pub gravity_m_s2: f32,
    pub steer_accel_m_s2: f32,
    pub max_drift_m_s: f32,
    /// Drift acceleration per m/s of wind.
    pub wind_drift_per_m_s: f32,
    pub terminal_m_s: f32,
    pub tuck_terminal_m_s: f32,
    /// Steering and wind drift scale while tucked.
    pub tuck_scale: f32,
    pub spread_cap_m_s: f32,
    pub spread_steer_scale: f32,
    /// How fast a spread slows a faster fall to the cap.
    pub spread_brake_m_s2: f32,
    pub max_tilt_deg: f32,
    pub tilt_rate_deg_s: f32,
    pub upright_rate_deg_s: f32,
    /// Horizontal speed never passes this in the fall.
    pub max_horizontal_m_s: f32,
    /// The game takes a fall over from the engine once the ground is this far below.
    pub takeover_height_m: f32,
}

impl Default for Fall {
    fn default() -> Self {
        Self {
            gravity_m_s2: 9.81,
            steer_accel_m_s2: 6.0,
            max_drift_m_s: 7.0,
            wind_drift_per_m_s: 0.15,
            terminal_m_s: 50.0,
            tuck_terminal_m_s: 70.0,
            tuck_scale: 0.5,
            spread_cap_m_s: 18.0,
            spread_steer_scale: 1.5,
            spread_brake_m_s2: 20.0,
            max_tilt_deg: 45.0,
            tilt_rate_deg_s: 120.0,
            upright_rate_deg_s: 90.0,
            max_horizontal_m_s: 12.0,
            takeover_height_m: 2.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Landing {
    /// A landing faster than this on anything but water is a slab.
    pub slab_speed_m_s: f32,
    /// Thud and dust before the fade.
    pub slab_hold_s: f32,
    pub fade_s: f32,
    /// After a water landing, the score card shows this long before the round ends.
    pub card_s: f32,
}

impl Default for Landing {
    fn default() -> Self {
        Self {
            slab_speed_m_s: 8.0,
            slab_hold_s: 0.6,
            fade_s: 0.4,
            card_s: 3.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Score {
    pub out_of: f32,
    pub line_loss: f32,
    pub speed_loss: f32,
    pub speed_full_m_s: f32,
    pub tilt_loss: f32,
    pub tilt_full_deg: f32,
    pub ten_at: f32,
}

impl Default for Score {
    fn default() -> Self {
        Self {
            out_of: 10.0,
            line_loss: 4.0,
            speed_loss: 3.0,
            speed_full_m_s: 7.0,
            tilt_loss: 3.0,
            tilt_full_deg: 45.0,
            ten_at: 9.5,
        }
    }
}

/// One round's wind, from the mechanics table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoundWind {
    /// Mean speed at the round's walk height.
    pub base_m_s: f32,
    /// Direction the wind blows toward: 0 is east (+x), 90 is south (+z).
    pub toward_deg: f32,
    /// Largest gust, as a share of the mean.
    pub gust_max: f32,
    pub gust_every_min_s: f32,
    pub gust_every_max_s: f32,
}

impl Default for RoundWind {
    fn default() -> Self {
        Self {
            base_m_s: 3.0,
            toward_deg: 90.0,
            gust_max: 0.3,
            gust_every_min_s: 20.0,
            gust_every_max_s: 40.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wind {
    /// `(height_m, factor)` points; see `mer_weather::WindProfile::height_profile`.
    pub height_profile: Vec<[f32; 2]>,
    pub gust_rise_s: f32,
    pub gust_hold_s: f32,
    pub gust_fall_s: f32,
    /// The whistle leads a gust by this much.
    pub gust_warning_s: f32,
    /// The field's own small gust noise and turbulence, as shares of the mean.
    pub noise_gust: f32,
    pub noise_turbulence: f32,
    pub tier_one: RoundWind,
    pub tier_two: RoundWind,
    pub tier_three: RoundWind,
    pub night_run: RoundWind,
}

impl Default for Wind {
    fn default() -> Self {
        Self {
            height_profile: mer_weather::WindProfile::default().height_profile,
            gust_rise_s: 1.0,
            gust_hold_s: 1.0,
            gust_fall_s: 1.0,
            gust_warning_s: 0.5,
            noise_gust: 0.05,
            noise_turbulence: 0.04,
            tier_one: RoundWind::default(),
            tier_two: RoundWind {
                base_m_s: 8.0,
                toward_deg: 270.0,
                gust_max: 0.5,
                gust_every_min_s: 6.0,
                gust_every_max_s: 10.0,
            },
            tier_three: RoundWind {
                base_m_s: 13.0,
                toward_deg: 90.0,
                gust_max: 0.6,
                gust_every_min_s: 4.0,
                gust_every_max_s: 8.0,
            },
            night_run: RoundWind {
                base_m_s: 11.0,
                toward_deg: 270.0,
                gust_max: 0.4,
                gust_every_min_s: 6.0,
                gust_every_max_s: 10.0,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hoist {
    pub speed_m_s: f32,
    /// Holding Interact after the round has been landed once.
    pub fast_scale: f32,
}

impl Default for Hoist {
    fn default() -> Self {
        Self {
            speed_m_s: 12.0,
            fast_scale: 2.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    pub follow_distance_m: f32,
    pub shoulder_m: f32,
    pub beam_distance_m: f32,
    pub beam_height_m: f32,
    pub beam_fov_min_deg: f32,
    pub beam_fov_max_deg: f32,
    pub beam_blend_s: f32,
    pub fall_pitch_deg: f32,
    pub fall_distance_m: f32,
    /// The fall camera leads the drift by this many seconds of drift.
    pub fall_lead_s: f32,
    /// Beam sway in metres per m/s of wind.
    pub sway_m_per_m_s: f32,
    pub beat_length_s: f32,
    /// At the jump spot: how far back the camera pulls out, how high above Troy's pivot it
    /// sits, how far it pitches down and how wide it sees.
    pub jump_distance_m: f32,
    pub jump_height_m: f32,
    pub jump_pitch_deg: f32,
    pub jump_fov_deg: f32,
    /// At a jump spot inside a lattice (the jib's truss, right above the pool): how far to the
    /// side of the lattice's centre line the camera keeps, so it looks past the truss.
    pub jump_side_m: f32,
    /// Troy fades out as the camera comes within `fade_near_m` of him and is gone at
    /// `fade_gone_m`, should a wall ever push it that close.
    pub fade_near_m: f32,
    pub fade_gone_m: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            follow_distance_m: 3.2,
            shoulder_m: 0.55,
            beam_distance_m: 6.0,
            beam_height_m: 1.5,
            beam_fov_min_deg: 70.0,
            beam_fov_max_deg: 78.0,
            beam_blend_s: 0.6,
            fall_pitch_deg: 50.0,
            fall_distance_m: 9.0,
            fall_lead_s: 0.3,
            sway_m_per_m_s: 0.004,
            beat_length_s: 4.0,
            jump_distance_m: 5.0,
            jump_height_m: 4.0,
            jump_pitch_deg: 55.0,
            jump_fov_deg: 78.0,
            jump_side_m: 2.5,
            fade_near_m: 1.0,
            fade_gone_m: 0.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crowd {
    pub day_people: u32,
    pub night_people: u32,
    pub walk_m_s: f32,
    /// Seconds a person waits before picking a new spot.
    pub idle_s: f32,
}

impl Default for Crowd {
    fn default() -> Self {
        Self {
            day_people: 3,
            night_people: 24,
            walk_m_s: 1.2,
            idle_s: 4.0,
        }
    }
}

/// Every number the game tunes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    pub version: u16,
    pub moves: Moves,
    pub stamina: Stamina,
    pub beam: Beam,
    pub fall: Fall,
    pub landing: Landing,
    pub score: Score,
    pub wind: Wind,
    pub hoist: Hoist,
    pub camera: Camera,
    pub crowd: Crowd,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            version: TUNING_VERSION,
            moves: Moves::default(),
            stamina: Stamina::default(),
            beam: Beam::default(),
            fall: Fall::default(),
            landing: Landing::default(),
            score: Score::default(),
            wind: Wind::default(),
            hoist: Hoist::default(),
            camera: Camera::default(),
            crowd: Crowd::default(),
        }
    }
}

/// Walks a JSON tree and yields `(dotted.name, number)` for every number outside a list.
fn numbers(prefix: &str, value: &Json, out: &mut Vec<(String, f64)>) {
    match value {
        Json::Object(map) => {
            for (k, v) in map {
                numbers(&format!("{prefix}.{k}"), v, out);
            }
        }
        Json::Number(n) => {
            if let Some(v) = n.as_f64() {
                out.push((prefix.to_string(), v));
            }
        }
        _ => {}
    }
}

fn set_number(value: &mut Json, path: &[&str], v: f64) -> bool {
    match path {
        [] => false,
        [last] => match value.get_mut(*last) {
            Some(slot) if slot.is_number() => {
                let new = if slot.is_u64() {
                    Json::from(v.max(0.0).round() as u64)
                } else {
                    Json::from(v)
                };
                let changed = *slot != new;
                *slot = new;
                changed
            }
            _ => false,
        },
        [head, rest @ ..] => value
            .get_mut(*head)
            .is_some_and(|child| set_number(child, rest, v)),
    }
}

impl Tuning {
    pub fn from_ron(text: &str) -> Result<Self, TuningError> {
        let t: Self = mer_reflect::from_ron(text).map_err(|e| TuningError::Parse(e.to_string()))?;
        if t.version > TUNING_VERSION {
            return Err(TuningError::Version(t.version));
        }
        t.validate()?;
        Ok(t)
    }

    /// The shipped `content/tuning.ron`.
    pub fn shipped() -> Result<Self, TuningError> {
        Self::from_ron(TUNING_RON)
    }

    pub fn to_ron(&self) -> Result<String, TuningError> {
        mer_reflect::to_ron(self).map_err(|e| TuningError::Parse(e.to_string()))
    }

    /// Every tunable number as `(cvar name, value)`, in name order.
    pub fn cvar_values(&self) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        if let Ok(json) = serde_json::to_value(self) {
            numbers(CVAR_PREFIX, &json, &mut out);
        }
        out.retain(|(name, _)| name != "spd.version");
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Every number finite and not negative; ranges ordered; the movement params valid.
    pub fn validate(&self) -> Result<(), TuningError> {
        for (name, v) in self.cvar_values() {
            if !(v.is_finite() && v >= 0.0) {
                return Err(TuningError::Bad(name));
            }
        }
        for r in self.rounds_wind() {
            if r.gust_every_min_s > r.gust_every_max_s || r.gust_every_min_s <= 0.0 {
                return Err(TuningError::Invalid(
                    "gust_every_min_s must be above 0 and not above gust_every_max_s".into(),
                ));
            }
        }
        let c = &self.camera;
        if c.fade_gone_m >= c.fade_near_m || c.jump_pitch_deg >= 90.0 || c.jump_fov_deg >= 179.0 {
            return Err(TuningError::Invalid(
                "camera: fade_gone_m must be below fade_near_m, jump_pitch_deg below 90 and \
                 jump_fov_deg below 179"
                    .into(),
            ));
        }
        if self.moves.walk_half_stick_m_s >= self.moves.run_m_s {
            return Err(TuningError::Invalid(
                "walk_half_stick_m_s must be below run_m_s".into(),
            ));
        }
        let wind = mer_weather::WindProfile {
            height_profile: self.wind.height_profile.clone(),
            ..mer_weather::WindProfile::default()
        };
        wind.validate()
            .map_err(|e| TuningError::Invalid(e.to_string()))?;
        self.movement_params()
            .validate()
            .map_err(|e| TuningError::Invalid(e.to_string()))
    }

    pub fn rounds_wind(&self) -> [&RoundWind; 4] {
        [
            &self.wind.tier_one,
            &self.wind.tier_two,
            &self.wind.tier_three,
            &self.wind.night_run,
        ]
    }

    /// Writes every number as a cvar (`SettingValue::Float`).
    pub fn register_cvars(&self, cvars: &mut CVarRegistry) {
        for (name, v) in self.cvar_values() {
            let _ = cvars.set(name, "SettingValue", &SettingValue::Float(v));
        }
    }

    /// Reads the `spd.*` cvars back. A set of values that would not validate is ignored.
    /// Returns the cvars that changed a number.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) -> Vec<String> {
        let Ok(mut json) = serde_json::to_value(&*self) else {
            return Vec::new();
        };
        let mut changed = Vec::new();
        for (name, _) in self.cvar_values() {
            let Ok(value) = cvars.get::<SettingValue>(&name) else {
                continue;
            };
            let Some(v) = value.as_f64() else { continue };
            let path: Vec<&str> = name.split('.').skip(1).collect();
            if set_number(&mut json, &path, v) {
                changed.push(name);
            }
        }
        match serde_json::from_value::<Self>(json) {
            Ok(next) if next.validate().is_ok() => {
                *self = next;
                changed
            }
            _ => Vec::new(),
        }
    }

    /// Stick curve: speed is `run_m_s * stick^exponent`, so half stick walks at
    /// `walk_half_stick_m_s`.
    pub fn stick_exponent(&self) -> f32 {
        let ratio = (self.moves.walk_half_stick_m_s / self.moves.run_m_s).clamp(0.01, 0.99);
        ratio.ln() / 0.5f32.ln()
    }

    /// The engine's movement params for Troy.
    pub fn movement_params(&self) -> MovementParams {
        let m = &self.moves;
        let s = &self.stamina;
        MovementParams {
            walk_speed: m.run_m_s,
            sprint_speed: m.sprint_m_s,
            crouch_speed: m.crouch_m_s,
            stop_time: m.stop_time_s,
            jump_height: m.jump_apex_m,
            slide_max_time: m.slide_time_s,
            vault_min_height: m.vault_min_m,
            vault_max_height: m.vault_max_m,
            climb_speed: m.mast_climb_m_s,
            climb_lateral_speed: m.mast_climb_m_s,
            ladder_speed: m.ladder_m_s,
            gravity: self.fall.gravity_m_s2,
            max_fall_speed: self.fall.terminal_m_s,
            stamina_max: s.max,
            stamina_drain_moving: s.climb_drain_per_s,
            stamina_drain_idle: s.hold_drain_per_s,
            ladder_drain_moving: s.climb_drain_per_s,
            ladder_drain_idle: s.hold_drain_per_s,
            hang_regen: s.hang_regen_per_s,
            stamina_resume: s.resume_at,
            stamina_ground_regen: s.footing_regen_per_s,
            climbable_tag: CLIMBABLE_BIT,
            ladder_tag: LADDER_BIT,
            ..MovementParams::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_tuning_matches_the_mechanics_page() {
        let t = Tuning::shipped().unwrap();
        assert_eq!(
            t,
            Tuning::default(),
            "content/tuning.ron and Default differ"
        );
        assert_eq!(t.moves.run_m_s, 4.5);
        assert_eq!(t.beam.wind_push_per_m_s, 0.12);
        assert_eq!(t.fall.spread_cap_m_s, 18.0);
        assert_eq!(t.wind.tier_three.base_m_s, 13.0);
        let p = t.movement_params();
        assert_eq!(p.ladder_speed, 1.5);
        assert_eq!(p.stamina_max, 100.0);
        // Half stick walks at 2.0 m/s.
        let half = t.moves.run_m_s * 0.5f32.powf(t.stick_exponent());
        assert!((half - 2.0).abs() < 1e-4);
    }

    #[test]
    fn cvars_round_trip_and_refuse_bad_values() {
        let mut t = Tuning::default();
        let mut cvars = CVarRegistry::new();
        t.register_cvars(&mut cvars);
        let names: Vec<String> = cvars.names().map(str::to_string).collect();
        assert!(names.contains(&"spd.fall.steer_accel_m_s2".to_string()));
        assert!(names.contains(&"spd.wind.night_run.base_m_s".to_string()));
        assert!(names.contains(&"spd.crowd.night_people".to_string()));
        assert!(t.apply_cvars(&cvars).is_empty());
        cvars
            .set(
                "spd.fall.steer_accel_m_s2",
                "SettingValue",
                &SettingValue::Float(7.5),
            )
            .unwrap();
        assert_eq!(t.apply_cvars(&cvars), vec!["spd.fall.steer_accel_m_s2"]);
        assert_eq!(t.fall.steer_accel_m_s2, 7.5);
        cvars
            .set(
                "spd.stamina.max",
                "SettingValue",
                &SettingValue::Float(-1.0),
            )
            .unwrap();
        assert!(t.apply_cvars(&cvars).is_empty());
        assert_eq!(t.stamina.max, 100.0);
    }
}
