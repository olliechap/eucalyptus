//! The `repl.*` settings (`replication.settings.ron`). The server reads `repl.ring_ticks`
//! (REPL-04), `repl.relevancy_hysteresis` and `repl.despawn_grace_s` (REPL-06), and
//! `repl.budget_kbps_avg`, `repl.budget_kbps_peak` and `repl.change_boost` (REPL-07), and the
//! plugin reads `repl.replay.enabled` when it is built (REPL-09), and a recording's default
//! headroom is `repl.replay.headroom_s` (REPL-36); those rows are `live`.

use euc_reflect::settings::SettingValue;
use euc_reflect::CVarRegistry;

use crate::RelevancyMode;

const SEND_HZ_KEY: &str = "repl.send_hz";
const BUDGET_AVG_KEY: &str = "repl.budget_kbps_avg";
const BUDGET_PEAK_KEY: &str = "repl.budget_kbps_peak";
const BUDGET_UPSTREAM_KEY: &str = "repl.budget_upstream_kbps";
const CHANGE_BOOST_KEY: &str = "repl.change_boost";
const HYSTERESIS_KEY: &str = "repl.relevancy_hysteresis";
const DESPAWN_GRACE_KEY: &str = "repl.despawn_grace_s";
const DORMANCY_KEY: &str = "repl.dormancy_s";
const RING_TICKS_KEY: &str = "repl.ring_ticks";
const REPLAY_KEY: &str = "repl.replay.enabled";
const REPLAY_HEADROOM_KEY: &str = "repl.replay.headroom_s";
const KEYFRAME_EXT_KEY: &str = "repl.replay.keyframe_ext_max_bytes";
const BORDER_CELLS_KEY: &str = "repl.mesh.border_cells";
const HANDOFF_HYSTERESIS_KEY: &str = "repl.mesh.handoff_hysteresis_m";
const DESYNC_KEY: &str = "repl.desync_check";
const DEBUG_RELEVANCY_KEY: &str = "repl.debug_relevancy";

/// Replication's settings. The defaults are the settings file's.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ReplicationConfig {
    /// Snapshot sends per second; 0 sends every tick.
    pub send_hz: u16,
    pub budget_kbps_avg: u16,
    pub budget_kbps_peak: u16,
    pub budget_upstream_kbps: u16,
    pub change_boost: f32,
    pub relevancy_hysteresis: f32,
    pub despawn_grace_s: f32,
    pub dormancy_s: f32,
    pub ring_ticks: u16,
    pub replay_enabled: bool,
    /// Seconds a stalled replay sink may hold the writer before a recording stops (REPL-36).
    pub replay_headroom_s: u16,
    /// The most bytes one keyframe source writes into one keyframe (REPL-41).
    pub replay_keyframe_ext_max_bytes: u32,
    pub mesh_border_cells: u8,
    pub mesh_handoff_hysteresis_m: u8,
    pub desync_check: bool,
    pub debug_relevancy: bool,
    /// Not a setting: how the server picks each client's entities (REPL-06). `Spatial` unless
    /// the game or a test says otherwise.
    pub relevancy: RelevancyMode,
}

impl Default for ReplicationConfig {
    fn default() -> Self {
        Self {
            send_hz: 0,
            budget_kbps_avg: 64,
            budget_kbps_peak: 128,
            budget_upstream_kbps: 16,
            change_boost: 1.5,
            relevancy_hysteresis: 1.1,
            despawn_grace_s: 2.0,
            dormancy_s: 2.0,
            ring_ticks: 128,
            replay_enabled: true,
            replay_headroom_s: crate::REPLAY_HEADROOM_S,
            replay_keyframe_ext_max_bytes: crate::KEYFRAME_EXT_MAX_BYTES,
            mesh_border_cells: 2,
            mesh_handoff_hysteresis_m: 16,
            desync_check: false,
            debug_relevancy: false,
            relevancy: RelevancyMode::Spatial,
        }
    }
}

impl ReplicationConfig {
    /// See [`Self::relevancy`].
    pub fn with_relevancy(mut self, mode: RelevancyMode) -> Self {
        self.relevancy = mode;
        self
    }

    /// Reads every `repl.*` key through `get`. A value out of range or of the wrong kind keeps
    /// the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut c = Self::default();
        let number = |key: &str, min: f64, max: f64| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= min && *v <= max)
        };
        let whole = |key: &str, min: f64, max: f64| {
            get(key)
                .filter(|v| matches!(v, SettingValue::Int(_)))
                .and_then(|v| v.as_f64())
                .filter(|v| *v >= min && *v <= max)
        };
        let flag = |key: &str| get(key).and_then(|v| v.as_bool());
        if let Some(v) = whole(SEND_HZ_KEY, 0.0, 128.0) {
            c.send_hz = v as u16;
        }
        if let Some(v) = whole(BUDGET_AVG_KEY, 8.0, 256.0) {
            c.budget_kbps_avg = v as u16;
        }
        if let Some(v) = whole(BUDGET_PEAK_KEY, 16.0, 512.0) {
            c.budget_kbps_peak = v as u16;
        }
        if let Some(v) = whole(BUDGET_UPSTREAM_KEY, 4.0, 64.0) {
            c.budget_upstream_kbps = v as u16;
        }
        if let Some(v) = number(CHANGE_BOOST_KEY, 1.0, 4.0) {
            c.change_boost = v as f32;
        }
        if let Some(v) = number(HYSTERESIS_KEY, 1.0, 2.0) {
            c.relevancy_hysteresis = v as f32;
        }
        if let Some(v) = number(DESPAWN_GRACE_KEY, 0.0, 10.0) {
            c.despawn_grace_s = v as f32;
        }
        if let Some(v) = number(DORMANCY_KEY, 0.1, 60.0) {
            c.dormancy_s = v as f32;
        }
        if let Some(v) = whole(RING_TICKS_KEY, 32.0, 512.0) {
            c.ring_ticks = v as u16;
        }
        if let Some(v) = flag(REPLAY_KEY) {
            c.replay_enabled = v;
        }
        if let Some(v) = whole(REPLAY_HEADROOM_KEY, 1.0, 60.0) {
            c.replay_headroom_s = v as u16;
        }
        let ext = crate::KEYFRAME_EXT_MAX_BYTES_RANGE;
        if let Some(v) = whole(
            KEYFRAME_EXT_KEY,
            f64::from(*ext.start()),
            f64::from(*ext.end()),
        ) {
            c.replay_keyframe_ext_max_bytes = v as u32;
        }
        if let Some(v) = whole(BORDER_CELLS_KEY, 1.0, 8.0) {
            c.mesh_border_cells = v as u8;
        }
        if let Some(v) = whole(HANDOFF_HYSTERESIS_KEY, 0.0, 128.0) {
            c.mesh_handoff_hysteresis_m = v as u8;
        }
        if let Some(v) = flag(DESYNC_KEY) {
            c.desync_check = v;
        }
        if let Some(v) = flag(DEBUG_RELEVANCY_KEY) {
            c.debug_relevancy = v;
        }
        c
    }

    /// Reads every `repl.*` key from the CVar registry.
    pub fn from_cvars(cvars: &CVarRegistry) -> Self {
        Self::from_settings(|key| cvars.get::<SettingValue>(key).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reads_the_defaults() {
        assert_eq!(
            ReplicationConfig::from_settings(|_| None),
            ReplicationConfig::default()
        );
        let c = ReplicationConfig::from_settings(|key| match key {
            "repl.send_hz" => Some(SettingValue::Int(30)),
            "repl.ring_ticks" => Some(SettingValue::Int(1024)),
            "repl.change_boost" => Some(SettingValue::Float(2.5)),
            "repl.dormancy_s" => Some(SettingValue::Float(0.05)),
            "repl.budget_kbps_avg" => Some(SettingValue::Float(32.5)),
            "repl.desync_check" => Some(SettingValue::Bool(true)),
            "repl.replay.enabled" => Some(SettingValue::Text("off".into())),
            _ => None,
        });
        assert_eq!(c.send_hz, 30);
        assert_eq!(c.ring_ticks, 128, "out of range keeps the default");
        assert_eq!(c.change_boost, 2.5);
        assert_eq!(c.dormancy_s, 2.0, "out of range keeps the default");
        assert_eq!(
            c.budget_kbps_avg, 64,
            "a whole-number setting given a fraction"
        );
        assert!(c.desync_check);
        assert!(c.replay_enabled, "the wrong kind keeps the default");
    }

    /// The defaults here are the settings file's.
    #[test]
    fn defaults_match_the_settings_file() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../docs/game-engine/modules/networking/replication.settings.ron"
        );
        let text = std::fs::read_to_string(path).unwrap();
        let d = ReplicationConfig::default();
        let expected: [(&str, String); 16] = [
            (SEND_HZ_KEY, d.send_hz.to_string()),
            (BUDGET_AVG_KEY, d.budget_kbps_avg.to_string()),
            (BUDGET_PEAK_KEY, d.budget_kbps_peak.to_string()),
            (BUDGET_UPSTREAM_KEY, d.budget_upstream_kbps.to_string()),
            (CHANGE_BOOST_KEY, format!("{:?}", d.change_boost)),
            (HYSTERESIS_KEY, format!("{:?}", d.relevancy_hysteresis)),
            (DESPAWN_GRACE_KEY, format!("{:?}", d.despawn_grace_s)),
            (DORMANCY_KEY, format!("{:?}", d.dormancy_s)),
            (RING_TICKS_KEY, d.ring_ticks.to_string()),
            (REPLAY_KEY, d.replay_enabled.to_string()),
            (REPLAY_HEADROOM_KEY, d.replay_headroom_s.to_string()),
            (
                KEYFRAME_EXT_KEY,
                d.replay_keyframe_ext_max_bytes.to_string(),
            ),
            (BORDER_CELLS_KEY, d.mesh_border_cells.to_string()),
            (
                HANDOFF_HYSTERESIS_KEY,
                d.mesh_handoff_hysteresis_m.to_string(),
            ),
            (DESYNC_KEY, d.desync_check.to_string()),
            (DEBUG_RELEVANCY_KEY, d.debug_relevancy.to_string()),
        ];
        for (key, default) in expected {
            let at = text
                .find(&format!("key: \"{key}\""))
                .unwrap_or_else(|| panic!("{key} is not in the settings file"));
            let rest = &text[at..];
            let line = rest
                .lines()
                .find(|l| l.trim_start().starts_with("default:"))
                .unwrap();
            assert_eq!(
                line.trim()
                    .trim_start_matches("default:")
                    .trim()
                    .trim_end_matches(','),
                default,
                "{key}"
            );
        }
        assert_eq!(text.matches("key: \"repl.").count(), 16);
        // The server reads `ring_ticks` (REPL-04), the hysteresis and despawn grace (REPL-06),
        // the budget and change boost (REPL-07), and the plugin reads `replay.enabled` when it
        // is built, so a change needs a restart (REPL-09); the replay writer reads its headroom
        // when a recording starts (REPL-36), and its keyframe sources' cap (REPL-41); nothing
        // else is read yet.
        assert_eq!(text.matches("live: true").count(), 9);
        let at = text.find("key: \"repl.replay.enabled\"").unwrap();
        let end = text[at..].find("\n        ),").unwrap();
        assert!(text[at..at + end].contains("restart: true"));
        for key in [
            "repl.ring_ticks",
            "repl.relevancy_hysteresis",
            "repl.despawn_grace_s",
            "repl.budget_kbps_avg",
            "repl.budget_kbps_peak",
            "repl.change_boost",
            "repl.replay.enabled",
            "repl.replay.keyframe_ext_max_bytes",
        ] {
            let at = text.find(&format!("key: \"{key}\"")).unwrap();
            let end = text[at..].find("\n        ),").unwrap();
            assert!(text[at..at + end].contains("live: true"), "{key}");
        }
    }
}
