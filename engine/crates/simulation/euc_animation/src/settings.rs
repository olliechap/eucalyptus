//! Animation settings this crate reads (`animation.settings.ron`).

use euc_ecs::Resource;
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;

use crate::AnimLodDistances;

/// Settings this crate reads by key.
pub const SETTING_KEYS: [&str; 10] = [
    "anim.root_motion",
    "anim.net_restore_fade_s",
    "anim.ik_budget_per_tick",
    "anim.deterministic",
    "anim.lod_distances_m.full",
    "anim.lod_distances_m.half",
    "anim.lod_distances_m.quarter",
    "anim.crowd_demote_margin_m",
    "anim.crowd_promotions_per_tick",
    "anim.motion_queries_per_tick",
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
    /// `anim.net_restore_fade_s`: seconds a networked instance fades from its drawn pose when
    /// [`crate::AnimGraphInstance::restore`] corrects it.
    pub net_restore_fade_s: f32,
    /// `anim.crowd_demote_margin_m`: a crowd character with a graph goes back to a clip phase
    /// only this far past the quarter-rate distance (ANIM-11).
    pub crowd_demote_margin_m: f32,
    /// `anim.crowd_promotions_per_tick`: most crowd characters given a graph in one tick,
    /// nearest first.
    pub crowd_promotions_per_tick: u32,
    /// `anim.motion_queries_per_tick`: most motion-matching searches in one tick (0 to 8; 0
    /// means none). Forced first, then the longest waiting (ANIM-10).
    pub motion_queries_per_tick: u32,
}

impl Default for AnimConfig {
    fn default() -> Self {
        Self {
            root_motion: true,
            ik_budget_per_tick: 32,
            deterministic: false,
            lod: AnimLodDistances::default(),
            net_restore_fade_s: 0.25,
            crowd_demote_margin_m: 16.0,
            crowd_promotions_per_tick: 8,
            motion_queries_per_tick: 8,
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
        if let Some(s) = get("anim.net_restore_fade_s")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.net_restore_fade_s = s.clamp(0.0, 1.0) as f32;
        }
        if let Some(m) = get("anim.crowd_demote_margin_m")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.crowd_demote_margin_m = m.clamp(0.0, 200.0) as f32;
        }
        if let Some(n) = get("anim.crowd_promotions_per_tick")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.crowd_promotions_per_tick = n.clamp(1.0, 256.0) as u32;
        }
        if let Some(n) = get("anim.motion_queries_per_tick")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.motion_queries_per_tick = n.clamp(0.0, 8.0) as u32;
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
