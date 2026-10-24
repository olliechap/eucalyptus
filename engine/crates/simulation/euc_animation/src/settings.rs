//! Animation settings this crate reads (`animation.settings.ron`).

use euc_ecs::Resource;
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;

use crate::AnimLodDistances;

/// Settings this crate reads by key.
pub const SETTING_KEYS: [&str; 6] = [
    "anim.root_motion",
    "anim.ik_budget_per_tick",
    "anim.deterministic",
    "anim.lod_distances_m.full",
    "anim.lod_distances_m.half",
    "anim.lod_distances_m.quarter",
];

/// Runtime switches for the animation systems.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimConfig {
    /// `anim.root_motion`: take root motion out of root-motion clips for gameplay.
    pub root_motion: bool,
    /// `anim.ik_budget_per_tick`: most IK solves a tick across all characters (a foot rig
    /// is two). Characters past the budget skip IK that tick, in entity order.
    pub ik_budget_per_tick: u32,
    /// `anim.deterministic`: evaluate characters on the calling thread in entity order. Off,
    /// they run as kernel jobs; results are the same either way, this only removes threading.
    pub deterministic: bool,
    /// `anim.lod_distances_m.*`: where the full, half and quarter rates end.
    pub lod: AnimLodDistances,
}

impl Default for AnimConfig {
    fn default() -> Self {
        Self {
            root_motion: true,
            ik_budget_per_tick: 32,
            deterministic: false,
            lod: AnimLodDistances::default(),
        }
    }
}

impl Resource for AnimConfig {}

impl AnimConfig {
    /// The defaults with every setting in [`SETTING_KEYS`] that `values` holds applied.
    pub fn from_settings(values: &Resolved) -> Self {
        let mut config = Self::default();
        config.apply_settings(values);
        config
    }

    pub fn apply_settings(&mut self, values: &Resolved) {
        self.apply_from(|key| values.get(key).cloned());
    }

    /// Applies cvars with the same names as the settings.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        self.apply_from(|key| cvars.get::<SettingValue>(key).ok());
    }

    /// Applies the settings `get` returns a value for, by key.
    pub fn apply_from(&mut self, get: impl Fn(&str) -> Option<SettingValue>) {
        if let Some(on) = get("anim.root_motion").and_then(|v| v.as_bool()) {
            self.root_motion = on;
        }
        if let Some(n) = get("anim.ik_budget_per_tick")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.ik_budget_per_tick = n.clamp(0.0, 256.0) as u32;
        }
        if let Some(on) = get("anim.deterministic").and_then(|v| v.as_bool()) {
            self.deterministic = on;
        }
        for (key, slot) in [
            ("anim.lod_distances_m.full", &mut self.lod.full),
            ("anim.lod_distances_m.half", &mut self.lod.half),
            ("anim.lod_distances_m.quarter", &mut self.lod.quarter),
        ] {
            if let Some(m) = get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite()) {
                *slot = m.clamp(1.0, 2000.0) as f32;
            }
        }
    }
}
