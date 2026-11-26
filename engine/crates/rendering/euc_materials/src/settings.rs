//! The `mat.*` and `r.mat.*` settings this crate reads, from `materials-shaders.settings.ron`.

use euc_reflect::settings::{Resolved, SettingValue};

use crate::compile::CostLimits;

/// `mat.max_permutations`: most static permutations one material module may compile.
pub const MAX_PERMUTATIONS: &str = "mat.max_permutations";
/// `mat.surface_permutation_budget`: most Surface-domain permutations in one cook.
pub const SURFACE_PERMUTATION_BUDGET: &str = "mat.surface_permutation_budget";
/// `mat.decal_permutation_budget`: most Decal-domain permutations in one cook.
pub const DECAL_PERMUTATION_BUDGET: &str = "mat.decal_permutation_budget";
/// `mat.particle_permutation_budget`: most Particle-domain permutations (times registered
/// particle stages) in one cook.
pub const PARTICLE_PERMUTATION_BUDGET: &str = "mat.particle_permutation_budget";
/// `mat.terrain_permutation_budget`: most Terrain-domain permutations (times registered
/// terrain stages) in one cook.
pub const TERRAIN_PERMUTATION_BUDGET: &str = "mat.terrain_permutation_budget";
/// `mat.post_permutation_budget`: most PostProcess-domain permutations in one cook.
pub const POST_PERMUTATION_BUDGET: &str = "mat.post_permutation_budget";
/// `mat.ui_permutation_budget`: most Ui-domain permutations (times registered UI target
/// formats) in one cook.
pub const UI_PERMUTATION_BUDGET: &str = "mat.ui_permutation_budget";
/// `mat.volume_permutation_budget`: most Volume-domain permutations (times registered volume
/// stages) in one cook.
pub const VOLUME_PERMUTATION_BUDGET: &str = "mat.volume_permutation_budget";
/// `mat.cost_samples_max`: most texture samples a Surface material may take.
pub const COST_SAMPLES_MAX: &str = "mat.cost_samples_max";
/// `mat.cost_alu_max`: most estimated arithmetic operations of a Surface material.
pub const COST_ALU_MAX: &str = "mat.cost_alu_max";
/// `mat.param_buffer_mb`: size of the material parameter buffer. Read when the runtime starts.
pub const PARAM_BUFFER_MB: &str = "mat.param_buffer_mb";
/// `mat.uber_fallback`: draw with the default material while a pipeline compiles.
pub const UBER_FALLBACK: &str = "mat.uber_fallback";
/// `mat.hot_reload`: recompile changed graphs and includes and swap at the frame boundary.
pub const HOT_RELOAD: &str = "mat.hot_reload";
/// `r.mat.debug_bins`: colour the G-buffer by material bin.
pub const DEBUG_BINS: &str = "r.mat.debug_bins";

/// `r.mat.anisotropy`: anisotropic filtering of material textures sampled without a sampler
/// parameter of their own (1 is off).
pub const ANISOTROPY: &str = "r.mat.anisotropy";

/// Every key, in the order of the settings file.
pub const MATERIAL_SETTINGS: [&str; 15] = [
    MAX_PERMUTATIONS,
    SURFACE_PERMUTATION_BUDGET,
    DECAL_PERMUTATION_BUDGET,
    PARTICLE_PERMUTATION_BUDGET,
    TERRAIN_PERMUTATION_BUDGET,
    POST_PERMUTATION_BUDGET,
    UI_PERMUTATION_BUDGET,
    VOLUME_PERMUTATION_BUDGET,
    COST_SAMPLES_MAX,
    COST_ALU_MAX,
    PARAM_BUFFER_MB,
    UBER_FALLBACK,
    HOT_RELOAD,
    DEBUG_BINS,
    ANISOTROPY,
];

/// Material settings with their defaults from the settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialSettings {
    pub max_permutations: u32,
    pub surface_permutation_budget: u32,
    pub decal_permutation_budget: u32,
    pub particle_permutation_budget: u32,
    pub terrain_permutation_budget: u32,
    pub post_permutation_budget: u32,
    pub ui_permutation_budget: u32,
    pub volume_permutation_budget: u32,
    pub cost_samples_max: u32,
    pub cost_alu_max: u32,
    pub param_buffer_mb: u32,
    pub uber_fallback: bool,
    pub hot_reload: bool,
    pub debug_bins: bool,
    /// Anisotropy of the default material sampler, 1 to 16 (`r.mat.anisotropy`).
    pub anisotropy: u8,
}

impl Default for MaterialSettings {
    fn default() -> Self {
        Self {
            max_permutations: 16,
            surface_permutation_budget: 4096,
            decal_permutation_budget: 512,
            particle_permutation_budget: 1024,
            terrain_permutation_budget: 64,
            post_permutation_budget: 32,
            ui_permutation_budget: 32,
            volume_permutation_budget: 32,
            cost_samples_max: 16,
            cost_alu_max: 256,
            param_buffer_mb: 64,
            uber_fallback: true,
            hot_reload: true,
            debug_bins: false,
            anisotropy: 8,
        }
    }
}

impl MaterialSettings {
    /// Reads every key through `lookup`; missing or malformed values keep the default, and
    /// numbers clamp to the ranges the settings file declares.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let mut out = Self::default();
        for key in MATERIAL_SETTINGS {
            if let Some(value) = lookup(key) {
                out.apply(key, &value);
            }
        }
        out
    }

    pub fn from_resolved(resolved: &Resolved) -> Self {
        Self::from_lookup(&|key| resolved.get(key).cloned())
    }

    /// Applies one setting. Returns false for an unknown key or a value of the wrong kind.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        let int = |min: f64, max: f64| value.as_f64().map(|v| v.clamp(min, max) as u32);
        let slot = match key {
            MAX_PERMUTATIONS => (&mut self.max_permutations, int(1.0, 16.0)),
            SURFACE_PERMUTATION_BUDGET => {
                (&mut self.surface_permutation_budget, int(256.0, 4096.0))
            }
            DECAL_PERMUTATION_BUDGET => (&mut self.decal_permutation_budget, int(32.0, 512.0)),
            PARTICLE_PERMUTATION_BUDGET => {
                (&mut self.particle_permutation_budget, int(64.0, 1024.0))
            }
            TERRAIN_PERMUTATION_BUDGET => (&mut self.terrain_permutation_budget, int(4.0, 64.0)),
            POST_PERMUTATION_BUDGET => (&mut self.post_permutation_budget, int(4.0, 64.0)),
            UI_PERMUTATION_BUDGET => (&mut self.ui_permutation_budget, int(4.0, 64.0)),
            VOLUME_PERMUTATION_BUDGET => (&mut self.volume_permutation_budget, int(4.0, 64.0)),
            COST_SAMPLES_MAX => (&mut self.cost_samples_max, int(1.0, 24.0)),
            COST_ALU_MAX => (&mut self.cost_alu_max, int(32.0, 384.0)),
            PARAM_BUFFER_MB => (&mut self.param_buffer_mb, int(16.0, 96.0)),
            ANISOTROPY => {
                let Some(v) = int(1.0, 16.0) else {
                    return false;
                };
                self.anisotropy = v as u8;
                return true;
            }
            UBER_FALLBACK | HOT_RELOAD | DEBUG_BINS => {
                let Some(on) = value.as_bool() else {
                    return false;
                };
                match key {
                    UBER_FALLBACK => self.uber_fallback = on,
                    HOT_RELOAD => self.hot_reload = on,
                    _ => self.debug_bins = on,
                }
                return true;
            }
            _ => return false,
        };
        match slot {
            (field, Some(v)) => {
                *field = v;
                true
            }
            (_, None) => false,
        }
    }

    /// The cost limits a deferred material must stay under.
    pub fn cost_limits(&self) -> CostLimits {
        CostLimits {
            texture_samples: self.cost_samples_max,
            alu: self.cost_alu_max,
        }
    }

    /// Bytes of the parameter buffer.
    pub fn param_buffer_bytes(&self) -> u64 {
        u64::from(self.param_buffer_mb) * 1024 * 1024
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_known_keys_clamp_and_keep_defaults() {
        let lookup = |key: &str| match key {
            "mat.max_permutations" => Some(SettingValue::Int(40)),
            "mat.param_buffer_mb" => Some(SettingValue::Int(16)),
            "mat.uber_fallback" => Some(SettingValue::Bool(false)),
            "r.mat.debug_bins" => Some(SettingValue::Text("yes".into())),
            "mat.cost_alu_max" => Some(SettingValue::Int(100)),
            "mat.decal_permutation_budget" => Some(SettingValue::Int(9000)),
            "mat.particle_permutation_budget" => Some(SettingValue::Int(1)),
            "mat.terrain_permutation_budget" => Some(SettingValue::Int(500)),
            "mat.post_permutation_budget" => Some(SettingValue::Int(2)),
            "mat.ui_permutation_budget" => Some(SettingValue::Int(40)),
            "mat.volume_permutation_budget" => Some(SettingValue::Int(100)),
            _ => None,
        };
        let settings = MaterialSettings::from_lookup(&lookup);
        assert_eq!(settings.max_permutations, 16);
        assert_eq!(settings.param_buffer_mb, 16);
        assert!(!settings.uber_fallback);
        assert!(!settings.debug_bins);
        assert!(settings.hot_reload);
        assert_eq!(settings.cost_limits().alu, 100);
        assert_eq!(settings.param_buffer_bytes(), 16 << 20);
        assert_eq!(settings.decal_permutation_budget, 512);
        assert_eq!(settings.particle_permutation_budget, 64);
        assert_eq!(settings.terrain_permutation_budget, 64);
        assert_eq!(settings.post_permutation_budget, 4);
        assert_eq!(settings.ui_permutation_budget, 40);
        assert_eq!(settings.volume_permutation_budget, 64);
        let mut other = settings;
        assert!(!other.apply("mat.unknown", &SettingValue::Int(1)));
        assert!(other.apply(DEBUG_BINS, &SettingValue::Bool(true)));
        assert!(other.debug_bins);
        assert_eq!(other.anisotropy, 8);
        assert!(other.apply(ANISOTROPY, &SettingValue::Int(40)));
        assert_eq!(other.anisotropy, 16);
        assert!(other.apply(ANISOTROPY, &SettingValue::Int(0)));
        assert_eq!(other.anisotropy, 1);
    }

    #[test]
    fn every_key_is_in_the_settings_file() {
        let text = include_str!(
            "../../../../../docs/game-engine/modules/rendering/materials-shaders.settings.ron"
        );
        for key in MATERIAL_SETTINGS {
            assert!(text.contains(&format!("key: \"{key}\"")), "{key}");
        }
    }
}
