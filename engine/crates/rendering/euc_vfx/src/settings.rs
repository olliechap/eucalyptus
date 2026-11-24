//! The `vfx.*` settings this crate reads. They are declared in `vfx.settings.ron`.

use euc_reflect::settings::SettingValue;

use crate::world::{BYTES_PER_PARTICLE, PAGE_PARTICLES};
use euc_vfx_graph::VfxCategory;

/// Effect detail by quality preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VfxTier {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
}

impl VfxTier {
    /// Multiplier on spawn counts and capacities.
    pub fn scale(self) -> f64 {
        match self {
            VfxTier::Low => 0.25,
            VfxTier::Medium => 0.5,
            VfxTier::High | VfxTier::Ultra => 1.0,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "low" => Some(VfxTier::Low),
            "medium" => Some(VfxTier::Medium),
            "high" => Some(VfxTier::High),
            "ultra" => Some(VfxTier::Ultra),
            _ => None,
        }
    }
}

/// Every key [`VfxSettings::apply`] reads.
pub const SETTING_KEYS: &[&str] = &[
    "vfx.tier",
    "vfx.heap_mb",
    "vfx.decal_pool",
    "vfx.budget.weapons.particles",
    "vfx.budget.impacts.particles",
    "vfx.budget.explosions.particles",
    "vfx.budget.ambient.particles",
    "vfx.budget.weather.particles",
    "vfx.budget.cinematic.particles",
    "vfx.competitive_smoke_floor",
    "vfx.occluding_particles",
    "vfx.cpu_collision_queries",
];

/// `vfx.cpu_collision_queries`' default: the scene field's rays a frame (VFX-20).
pub const DEFAULT_CPU_COLLISION_QUERIES: u32 = 256;

/// `vfx.occluding_particles`' default.
pub const DEFAULT_OCCLUDING_PARTICLES: u32 = 200_000;

/// The settings the runtime uses, with the High preset's values by default.
#[derive(Clone, Debug, PartialEq)]
pub struct VfxSettings {
    pub tier: VfxTier,
    /// GPU memory for live particles.
    pub heap_mb: u32,
    /// Most live particles per category, by [`VfxCategory::index`]. `None` has no cap.
    pub budgets: [Option<u32>; 7],
    /// Most impact decals alive at once ([`crate::DecalPool`]).
    pub decal_pool: u32,
    /// `vfx.competitive_smoke_floor`: occluding smoke's opacity as a fraction of its gameplay
    /// volume's, from 0 to 1 (VFX-11).
    pub smoke_floor: f32,
    /// `vfx.occluding_particles`: most live particles painting occluding smoke, whatever the
    /// tier (VFX-22). Over it an occluding effect runs with no paint; its volume still draws.
    pub occluding_particles: u32,
    /// `vfx.cpu_collision_queries`: most rays the scene field casts a frame (VFX-20).
    pub cpu_collision_queries: u32,
}

impl Default for VfxSettings {
    fn default() -> Self {
        Self {
            tier: VfxTier::High,
            heap_mb: 256,
            budgets: [
                Some(300_000),
                Some(300_000),
                Some(500_000),
                Some(300_000),
                Some(400_000),
                Some(200_000),
                None,
            ],
            decal_pool: crate::DEFAULT_DECAL_POOL,
            smoke_floor: 1.0,
            occluding_particles: DEFAULT_OCCLUDING_PARTICLES,
            cpu_collision_queries: DEFAULT_CPU_COLLISION_QUERIES,
        }
    }
}

impl VfxSettings {
    /// Applies one setting. Returns false for a key or value this crate does not read.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        if key == "vfx.tier" {
            return match value.as_str().and_then(VfxTier::from_name) {
                Some(tier) => {
                    self.tier = tier;
                    true
                }
                None => false,
            };
        }
        let Some(number) = value.as_f64().filter(|v| v.is_finite() && *v >= 0.0) else {
            return false;
        };
        if key == "vfx.competitive_smoke_floor" {
            self.smoke_floor = number.min(1.0) as f32;
            return true;
        }
        let number = number.min(u32::MAX as f64) as u32;
        if key == "vfx.decal_pool" {
            self.decal_pool = number.clamp(1024, 16384);
            return true;
        }
        if key == "vfx.occluding_particles" {
            self.occluding_particles = number.min(4_000_000);
            return true;
        }
        if key == "vfx.cpu_collision_queries" {
            self.cpu_collision_queries = number.min(1024);
            return true;
        }
        if key == "vfx.heap_mb" {
            self.heap_mb = number.max(1);
            return true;
        }
        for category in VfxCategory::ALL {
            if category.budget_key() == Some(key) {
                self.budgets[category.index()] = Some(number);
                return true;
            }
        }
        false
    }

    /// Pages of [`PAGE_PARTICLES`] particles that fit in the heap.
    pub fn heap_pages(&self) -> u32 {
        let bytes = self.heap_mb as u64 * (1 << 20);
        (bytes / (PAGE_PARTICLES as u64 * BYTES_PER_PARTICLE)).clamp(1, u32::MAX as u64) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_apply_by_key() {
        let mut s = VfxSettings::default();
        assert!(s.apply("vfx.tier", &SettingValue::Text("low".into())));
        assert_eq!(s.tier.scale(), 0.25);
        assert!(!s.apply("vfx.tier", &SettingValue::Text("huge".into())));
        assert!(s.apply("vfx.heap_mb", &SettingValue::Int(8)));
        assert_eq!(s.heap_pages(), 39);
        assert!(s.apply("vfx.budget.weather.particles", &SettingValue::Int(10)));
        assert_eq!(s.budgets[VfxCategory::Weather.index()], Some(10));
        assert!(s.apply("vfx.decal_pool", &SettingValue::Int(10)));
        assert_eq!(s.decal_pool, 1024, "clamped to the setting's range");
        assert!(s.apply("vfx.decal_pool", &SettingValue::Int(4096)));
        assert_eq!(s.decal_pool, 4096);
        assert!(s.apply("vfx.competitive_smoke_floor", &SettingValue::Float(0.5)));
        assert_eq!(s.smoke_floor, 0.5);
        assert!(s.apply("vfx.competitive_smoke_floor", &SettingValue::Float(3.0)));
        assert_eq!(s.smoke_floor, 1.0, "clamped to the setting's range");
        assert!(!s.apply("vfx.competitive_smoke_floor", &SettingValue::Float(-1.0)));
        assert_eq!(s.cpu_collision_queries, 256);
        assert!(s.apply("vfx.cpu_collision_queries", &SettingValue::Int(4000)));
        assert_eq!(
            s.cpu_collision_queries, 1024,
            "clamped to the setting's range"
        );
        assert!(s.apply("vfx.cpu_collision_queries", &SettingValue::Int(0)));
        assert_eq!(s.cpu_collision_queries, 0);
        // The default heap holds the spec's High budget of about 2M live particles twice over.
        assert!(VfxSettings::default().heap_pages() * PAGE_PARTICLES > 4_000_000);
    }
}
