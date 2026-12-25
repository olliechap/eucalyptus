//! Movement tuning held in data: a RON asset, cvars and one setting.

use euc_ecs::Component;
use euc_physics::{
    BodyHandle, CharacterContact, CharacterContacts, CharacterShape, MoveSettings, QueryFilter,
};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;
use serde::{Deserialize, Serialize};

use crate::GameplayError;

/// Settings this crate reads by key.
pub const SETTING_KEYS: &[&str] = &[
    "gameplay.move.step_height_m",
    "gameplay.save.autosave_interval_secs",
];

/// Every feel number for a character. The `Default` values are the engine's template defaults
/// from the feel spec. A game ships its own `.move.ron`; missing fields keep the defaults.
/// Distances are metres, speeds metres per second, times seconds, angles degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MovementParams {
    // Capsule.
    pub radius: f32,
    pub standing_half_height: f32,
    pub crouch_half_height: f32,
    pub skin: f32,
    // Ground.
    pub max_slope_deg: f32,
    pub step_height_m: f32,
    pub snap_down: f32,
    // Ground speeds.
    pub walk_speed: f32,
    pub sprint_speed: f32,
    pub crouch_speed: f32,
    /// Time to reach sprint speed from rest.
    pub accel_time: f32,
    /// Time to stop from sprint speed once input is released. 0 stops on the same tick.
    pub stop_time: f32,
    /// Braking when the stick points against the motion: twice sprint speed per `turn_time`.
    /// Once the pawn moves the new way it speeds up at the `accel_time` rate.
    pub turn_time: f32,
    // Air.
    pub gravity: f32,
    pub max_fall_speed: f32,
    /// Share of ground acceleration available in the air.
    pub air_control: f32,
    /// The most a pawn can change its velocity while a throw still carries it, m/s²
    /// (`carry_s` on `MovementVolume` and `MovementPush`).
    pub thrown_accel: f32,
    // Water.
    /// Speed at the surface and under it.
    pub swim_speed: f32,
    /// Speed with sprint held.
    pub swim_sprint_speed: f32,
    /// How hard water lets the pawn change its velocity, m/s²: starting, stopping, and a plunge.
    pub swim_accel: f32,
    /// How deep water must be to swim in, as a share of standing height from the feet up.
    pub swim_depth: f32,
    /// How much of the pawn is under water when it floats, as a share of standing height. At
    /// least `swim_depth`. Above 0.88 the mouth is under, and `Breath` runs out at the surface.
    pub swim_float: f32,
    // Jump.
    pub jump_height: f32,
    pub coyote_time: f32,
    pub jump_buffer: f32,
    // Slide.
    pub slide_min_speed: f32,
    pub slide_boost: f32,
    pub slide_friction: f32,
    pub slide_end_speed: f32,
    pub slide_max_time: f32,
    // Vault and mantle.
    pub vault_min_height: f32,
    pub vault_max_height: f32,
    /// Deepest obstacle that is vaulted over. Deeper ones are mantled onto.
    pub vault_max_depth: f32,
    /// How far ahead of the capsule a jump looks for something to vault.
    pub vault_probe_distance: f32,
    pub vault_duration: f32,
    pub mantle_duration: f32,
    /// Gap kept between the feet and the obstacle top while crossing it.
    pub vault_clearance: f32,
    // Climb.
    pub climb_speed: f32,
    pub climb_lateral_speed: f32,
    pub stamina_max: f32,
    pub stamina_drain_moving: f32,
    pub stamina_drain_idle: f32,
    /// Stamina regained per second while hanging.
    pub hang_regen: f32,
    /// Stamina needed to climb again after hanging.
    pub stamina_resume: f32,
    pub stamina_ground_regen: f32,
    // Ladder.
    pub ladder_speed: f32,
    pub ladder_snap_time: f32,
    /// Distance below the ladder top at which climbing up steps off onto the top.
    pub ladder_exit_margin: f32,
    /// Stamina used per second while moving on a ladder. 0, the default, makes ladders free.
    pub ladder_drain_moving: f32,
    /// Stamina used per second while holding still on a ladder.
    pub ladder_drain_idle: f32,
    // Surface tags on `euc_physics` colliders.
    pub climbable_tag: u32,
    pub ladder_tag: u32,
    // How the pawn meets other characters (PHYS-37): `CharacterContacts` as numbers.
    /// Pawns with the same number, 0 to 255, are of one group: a team, a squad. Every client is sent it, so never put
    /// a hidden role in it.
    pub contact_group: u32,
    /// How it meets its own group: 0 solid, 1 soft (they push each other apart), 2 pass through. Of the two pawns'
    /// choices the softer holds.
    pub contact_same: u32,
    /// How it meets every other pawn, as [`Self::contact_same`].
    pub contact_other: u32,
    // Loudness (GAME-42): how far each noise carries, for NPC hearing, audio and anti-cheat's
    // visibility policy.
    /// A walking footstep's radius.
    pub footstep_walk_m: f32,
    /// A sprinting footstep's radius.
    pub footstep_sprint_m: f32,
    /// A crouched footstep's radius.
    pub footstep_crouch_m: f32,
    /// A sliding pawn's radius, once a stride.
    pub footstep_slide_m: f32,
    /// Ground distance per footstep.
    pub stride_m: f32,
    /// A landing's radius.
    pub landing_m: f32,
    /// The downward speed below which a landing makes no noise: a step down or a hop is silent.
    pub landing_min_speed: f32,
}

impl Default for MovementParams {
    fn default() -> Self {
        Self {
            radius: 0.35,
            standing_half_height: 0.55,
            crouch_half_height: 0.2,
            skin: 0.02,
            max_slope_deg: 50.0,
            step_height_m: 0.45,
            snap_down: 0.3,
            walk_speed: 4.0,
            sprint_speed: 6.5,
            crouch_speed: 2.0,
            accel_time: 0.1,
            stop_time: 0.08,
            turn_time: 0.15,
            gravity: 9.81,
            max_fall_speed: 50.0,
            air_control: 0.3,
            thrown_accel: 6.0,
            swim_speed: 2.0,
            swim_sprint_speed: 3.0,
            swim_accel: 12.0,
            swim_depth: 0.65,
            swim_float: 0.75,
            jump_height: 1.1,
            coyote_time: 0.12,
            jump_buffer: 0.12,
            slide_min_speed: 5.0,
            slide_boost: 1.0,
            slide_friction: 4.0,
            slide_end_speed: 2.5,
            slide_max_time: 1.0,
            vault_min_height: 0.3,
            vault_max_height: 1.2,
            vault_max_depth: 1.0,
            vault_probe_distance: 0.8,
            vault_duration: 0.45,
            mantle_duration: 0.6,
            vault_clearance: 0.1,
            climb_speed: 1.5,
            climb_lateral_speed: 1.0,
            stamina_max: 10.0,
            stamina_drain_moving: 1.0,
            stamina_drain_idle: 0.25,
            hang_regen: 0.5,
            stamina_resume: 2.0,
            stamina_ground_regen: 2.0,
            ladder_speed: 2.0,
            ladder_snap_time: 0.15,
            ladder_exit_margin: 0.3,
            ladder_drain_moving: 0.0,
            ladder_drain_idle: 0.0,
            climbable_tag: 1,
            ladder_tag: 2,
            contact_group: 0,
            contact_same: 0,
            contact_other: 0,
            footstep_walk_m: 12.0,
            footstep_sprint_m: 25.0,
            footstep_crouch_m: 4.0,
            footstep_slide_m: 15.0,
            stride_m: 1.6,
            landing_m: 20.0,
            landing_min_speed: 4.0,
        }
    }
}

impl Component for MovementParams {}

impl MovementParams {
    /// Parses a `.move.ron` asset and validates it.
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let params: Self =
            euc_reflect::from_ron(text).map_err(|e| GameplayError::InvalidParams(e.to_string()))?;
        params.validate()?;
        Ok(params)
    }

    pub fn to_ron(&self) -> Result<String, GameplayError> {
        euc_reflect::to_ron(self).map_err(|e| GameplayError::InvalidParams(e.to_string()))
    }

    /// Every number finite, sizes positive, ranges ordered.
    pub fn validate(&self) -> Result<(), GameplayError> {
        let json =
            serde_json::to_value(self).map_err(|e| GameplayError::InvalidParams(e.to_string()))?;
        if let Some(map) = json.as_object() {
            for (name, value) in map {
                match value.as_f64() {
                    Some(v) if v.is_finite() && v >= 0.0 => {}
                    _ => {
                        return Err(GameplayError::InvalidParams(format!(
                            "{name} must be a finite number of 0 or more"
                        )))
                    }
                }
            }
        }
        let positive = [
            ("radius", self.radius),
            ("standing_half_height", self.standing_half_height),
            ("skin", self.skin),
            ("walk_speed", self.walk_speed),
            ("sprint_speed", self.sprint_speed),
            ("crouch_speed", self.crouch_speed),
            ("gravity", self.gravity),
            ("max_fall_speed", self.max_fall_speed),
            ("swim_accel", self.swim_accel),
            ("swim_depth", self.swim_depth),
            ("vault_duration", self.vault_duration),
            ("mantle_duration", self.mantle_duration),
            ("stamina_max", self.stamina_max),
            ("stride_m", self.stride_m),
        ];
        for (name, v) in positive {
            if v <= 0.0 {
                return Err(GameplayError::InvalidParams(format!(
                    "{name} must be above 0"
                )));
            }
        }
        if self.crouch_half_height > self.standing_half_height {
            return Err(GameplayError::InvalidParams(
                "crouch_half_height must not exceed standing_half_height".into(),
            ));
        }
        if self.vault_min_height > self.vault_max_height {
            return Err(GameplayError::InvalidParams(
                "vault_min_height must not exceed vault_max_height".into(),
            ));
        }
        if self.swim_float < self.swim_depth {
            return Err(GameplayError::InvalidParams(
                "swim_float must not be below swim_depth".into(),
            ));
        }
        if self.max_slope_deg > 89.0 {
            return Err(GameplayError::InvalidParams(
                "max_slope_deg must be 89 or less".into(),
            ));
        }
        let most = [
            ("contact_group", self.contact_group, 255),
            ("contact_same", self.contact_same, 2),
            ("contact_other", self.contact_other, 2),
        ];
        for (name, v, most) in most {
            if v > most {
                return Err(GameplayError::InvalidParams(format!(
                    "{name} must be {most} or less"
                )));
            }
        }
        if self.skin >= self.radius {
            return Err(GameplayError::InvalidParams(
                "skin must be smaller than radius".into(),
            ));
        }
        Ok(())
    }

    /// Applies the settings in [`SETTING_KEYS`] that tune movement.
    pub fn apply_settings(&mut self, values: &Resolved) {
        if let Some(v) = values
            .get("gameplay.move.step_height_m")
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            self.step_height_m = v as f32;
        }
    }

    /// Applies cvars named `gameplay.move.<field>`, such as `gameplay.move.climb_speed`. A value
    /// that would make the params invalid is ignored. Returns the fields changed.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) -> Vec<String> {
        let mut changed = Vec::new();
        let Ok(serde_json::Value::Object(mut map)) = serde_json::to_value(&*self) else {
            return changed;
        };
        for (name, slot) in map.iter_mut() {
            let Ok(value) = cvars.get::<SettingValue>(&format!("gameplay.move.{name}")) else {
                continue;
            };
            if let Some(v) = value.as_f64() {
                let new = if slot.is_u64() {
                    serde_json::Value::from(v.max(0.0) as u64)
                } else {
                    serde_json::Value::from(v)
                };
                if *slot != new {
                    *slot = new;
                    changed.push(name.clone());
                }
            }
        }
        match serde_json::from_value::<Self>(serde_json::Value::Object(map)) {
            Ok(next) if next.validate().is_ok() => {
                *self = next;
                changed
            }
            _ => Vec::new(),
        }
    }

    /// How the pawn meets other characters.
    pub fn contacts(&self) -> CharacterContacts {
        let contact = |v| match v {
            0 => CharacterContact::Solid,
            1 => CharacterContact::Soft,
            _ => CharacterContact::PassThrough,
        };
        CharacterContacts {
            group: self.contact_group.min(255) as u8,
            same: contact(self.contact_same),
            other: contact(self.contact_other),
        }
    }

    /// What the pawn's own moves and probes hit: every solid but its own `body` and the characters that are not solid to
    /// it. Soft characters do not push it: the step's one main move adds that.
    pub fn pawn_filter(&self, body: Option<BodyHandle>) -> QueryFilter {
        let filter = QueryFilter::default().as_character(self.contacts(), 0.0);
        match body {
            Some(body) => filter.exclude_body(body),
            None => filter,
        }
    }

    /// The capsule for standing or crouching.
    pub fn shape(&self, crouched: bool) -> CharacterShape {
        CharacterShape {
            radius: self.radius,
            half_height: if crouched {
                self.crouch_half_height
            } else {
                self.standing_half_height
            },
            skin: self.skin,
        }
    }

    /// Controller settings on the ground.
    pub fn ground_settings(&self) -> MoveSettings {
        MoveSettings {
            max_slope_rad: self.max_slope_deg.to_radians(),
            step_height: self.step_height_m,
            snap_down: self.snap_down,
            max_iterations: 4,
        }
    }

    /// Controller settings in the air, on walls and on ladders: no step-up and no snapping.
    pub fn free_settings(&self) -> MoveSettings {
        MoveSettings {
            step_height: 0.0,
            snap_down: 0.0,
            ..self.ground_settings()
        }
    }

    /// Standing height of the capsule, feet to top.
    pub fn standing_height(&self) -> f32 {
        self.shape(false).height()
    }
}
