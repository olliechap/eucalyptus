//! The lighting settings the feature reads, by key, from `lighting-gi.settings.ron`.

use euc_reflect::settings::SettingValue;
use euc_renderer::QualityTier;

pub const GI_METHOD: &str = "r.gi.method";
pub const AO_METHOD: &str = "r.gi.ao";
pub const MAX_PER_FROXEL: &str = "r.light.max_per_froxel";
pub const SHADOW_RESOLUTION: &str = "r.shadow.resolution";
pub const SHADOW_CASCADES: &str = "r.shadow.cascades";
pub const SHADOW_DISTANCE: &str = "r.shadow.distance_m";
pub const PCF_SAMPLES: &str = "r.shadow.pcf_samples";
pub const LOCAL_RESOLUTION: &str = "r.shadow.local_resolution";
pub const MAX_LOCAL_LIGHTS: &str = "r.shadow.max_local_lights";
pub const AO_DIRECTIONS: &str = "r.gi.ao_directions";
pub const AO_STEPS: &str = "r.gi.ao_steps";
pub const AO_RADIUS: &str = "r.gi.ao_radius_m";
pub const SCREEN_RAYS: &str = "r.gi.screen_rays";
pub const SCREEN_STEPS: &str = "r.gi.screen_steps";
pub const DENOISE_PASSES: &str = "r.gi.denoise_passes";

/// Every key [`LightingSettings::apply`] understands.
pub const KEYS: &[&str] = &[
    GI_METHOD,
    AO_METHOD,
    MAX_PER_FROXEL,
    SHADOW_RESOLUTION,
    SHADOW_CASCADES,
    SHADOW_DISTANCE,
    PCF_SAMPLES,
    LOCAL_RESOLUTION,
    MAX_LOCAL_LIGHTS,
    AO_DIRECTIONS,
    AO_STEPS,
    AO_RADIUS,
    SCREEN_RAYS,
    SCREEN_STEPS,
    DENOISE_PASSES,
];

/// How diffuse indirect light is found (`r.gi.method`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GiMethod {
    /// The probe volume, or the sky light where there is none.
    Baked,
    /// Screen-space rays, falling back to the probes on a miss.
    #[default]
    Screen,
}

impl GiMethod {
    /// Parses `r.gi.method`. Methods not built yet (`sdf`, `hwrt`, `path_traced`) run as
    /// [`GiMethod::Screen`].
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "baked" => Some(GiMethod::Baked),
            "screen" | "sdf" | "hwrt" | "path_traced" => Some(GiMethod::Screen),
            _ => None,
        }
    }
}

/// Ambient occlusion (`r.gi.ao`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AoMethod {
    Off,
    /// GTAO; `from_gi`, not built yet, runs as this.
    #[default]
    Gtao,
}

impl AoMethod {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(AoMethod::Off),
            "gtao" | "from_gi" => Some(AoMethod::Gtao),
            _ => None,
        }
    }
}

/// Everything the lighting feature reads from settings. Defaults are the High preset, as in the
/// settings file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightingSettings {
    pub gi_method: GiMethod,
    pub ao: AoMethod,
    pub max_per_froxel: u32,
    pub shadow_resolution: u32,
    pub cascades: u32,
    pub shadow_distance_m: f32,
    pub pcf_samples: u32,
    pub local_resolution: u32,
    pub max_local_lights: u32,
    pub ao_directions: u32,
    pub ao_steps: u32,
    pub ao_radius_m: f32,
    pub screen_rays: u32,
    pub screen_steps: u32,
    pub denoise_passes: u32,
}

impl Default for LightingSettings {
    fn default() -> Self {
        Self::for_tier(QualityTier::High)
    }
}

impl LightingSettings {
    /// The values the settings file gives each preset. `Cinematic` uses Ultra's.
    pub fn for_tier(tier: QualityTier) -> Self {
        // (low, medium, high, ultra)
        let pick = |values: [u32; 4]| match tier {
            QualityTier::Low => values[0],
            QualityTier::Medium => values[1],
            QualityTier::High => values[2],
            QualityTier::Ultra | QualityTier::Cinematic => values[3],
        };
        Self {
            gi_method: if tier == QualityTier::Low {
                GiMethod::Baked
            } else {
                GiMethod::Screen
            },
            ao: AoMethod::Gtao,
            max_per_froxel: 256,
            shadow_resolution: pick([1024, 2048, 2048, 4096]),
            cascades: pick([2, 3, 4, 4]),
            shadow_distance_m: pick([60, 100, 150, 250]) as f32,
            pcf_samples: pick([4, 8, 16, 16]),
            local_resolution: pick([512, 512, 1024, 2048]),
            max_local_lights: pick([1, 2, 4, 8]),
            ao_directions: pick([1, 2, 3, 4]),
            ao_steps: pick([4, 6, 8, 8]),
            ao_radius_m: 1.0,
            screen_rays: pick([1, 2, 4, 8]),
            screen_steps: pick([8, 12, 16, 24]),
            denoise_passes: pick([1, 2, 3, 4]),
        }
    }

    /// Applies one setting. Returns false for an unknown key or a value of the wrong kind;
    /// numbers are clamped to the ranges in the settings file.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        let int = |min: u32, max: u32| {
            value
                .as_f64()
                .map(|v| (v.round().max(0.0) as u32).clamp(min, max))
        };
        let set = |slot: &mut u32, v: Option<u32>| v.map(|v| *slot = v).is_some();
        match key {
            GI_METHOD => value
                .as_str()
                .and_then(GiMethod::parse)
                .map(|m| self.gi_method = m)
                .is_some(),
            AO_METHOD => value
                .as_str()
                .and_then(AoMethod::parse)
                .map(|m| self.ao = m)
                .is_some(),
            MAX_PER_FROXEL => set(&mut self.max_per_froxel, int(16, 1024)),
            SHADOW_RESOLUTION => set(&mut self.shadow_resolution, int(256, 8192)),
            SHADOW_CASCADES => set(&mut self.cascades, int(1, 4)),
            SHADOW_DISTANCE => int(10, 2000)
                .map(|v| self.shadow_distance_m = v as f32)
                .is_some(),
            PCF_SAMPLES => set(&mut self.pcf_samples, int(1, 32)),
            LOCAL_RESOLUTION => set(&mut self.local_resolution, int(128, 4096)),
            MAX_LOCAL_LIGHTS => set(&mut self.max_local_lights, int(0, 16)),
            AO_DIRECTIONS => set(&mut self.ao_directions, int(1, 8)),
            AO_STEPS => set(&mut self.ao_steps, int(2, 16)),
            AO_RADIUS => value
                .as_f64()
                .map(|v| self.ao_radius_m = (v as f32).clamp(0.1, 5.0))
                .is_some(),
            SCREEN_RAYS => set(&mut self.screen_rays, int(1, 16)),
            SCREEN_STEPS => set(&mut self.screen_steps, int(4, 64)),
            DENOISE_PASSES => set(&mut self.denoise_passes, int(0, 5)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::settings::{ModuleSettings, Tier};

    fn module() -> ModuleSettings {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../docs/game-engine/modules/rendering/lighting-gi.settings.ron"
        );
        let text = std::fs::read_to_string(path).expect("settings file");
        ModuleSettings::from_ron(&text).expect("settings parse")
    }

    #[test]
    fn tiers_match_the_settings_file() {
        let module = module();
        for (tier, quality) in [
            (Tier::Low, QualityTier::Low),
            (Tier::Medium, QualityTier::Medium),
            (Tier::High, QualityTier::High),
            (Tier::Ultra, QualityTier::Ultra),
        ] {
            let mut from_file = LightingSettings::for_tier(QualityTier::Medium);
            for key in KEYS {
                let setting = module
                    .settings
                    .iter()
                    .find(|s| s.key == *key)
                    .unwrap_or_else(|| panic!("{key} missing from the settings file"));
                assert!(setting.live, "{key} is read but not live");
                assert!(from_file.apply(key, setting.at_tier(tier)), "{key}");
            }
            assert_eq!(from_file, LightingSettings::for_tier(quality), "{tier:?}");
        }
    }

    #[test]
    fn methods_not_built_fall_back_and_bad_values_are_ignored() {
        let mut s = LightingSettings::default();
        assert!(s.apply(GI_METHOD, &SettingValue::Text("hwrt".into())));
        assert_eq!(s.gi_method, GiMethod::Screen);
        assert!(s.apply(GI_METHOD, &SettingValue::Text("baked".into())));
        assert_eq!(s.gi_method, GiMethod::Baked);
        assert!(!s.apply(GI_METHOD, &SettingValue::Text("nonsense".into())));
        assert!(s.apply(AO_METHOD, &SettingValue::Text("from_gi".into())));
        assert_eq!(s.ao, AoMethod::Gtao);
        assert!(s.apply(SHADOW_CASCADES, &SettingValue::Int(9)));
        assert_eq!(s.cascades, 4);
        assert!(!s.apply(SHADOW_CASCADES, &SettingValue::Text("x".into())));
        assert!(!s.apply("r.unknown", &SettingValue::Int(1)));
    }
}
