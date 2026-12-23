//! The anti-cheat settings (`anti-cheat.settings.ron`).

use euc_reflect::settings::{SettingValue, Values};

use crate::case::CasePolicy;

/// Anti-cheat settings from a game's saved values. Unset or out-of-range keys keep the spec's
/// defaults or are clamped to the declared range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AntiCheatSettings {
    /// `anticheat.movement_slack`, 1 to 1.5.
    pub movement_slack: f32,
    /// `anticheat.los_sample_n`, 1 to 16.
    pub los_sample_n: u32,
    /// `anticheat.los_max_per_tick`, 1 to 1024.
    pub los_max_per_tick: u32,
    /// `anticheat.visibility_hysteresis_ms`, 0 to 1000.
    pub visibility_hysteresis_ms: u32,
    /// `anticheat.visibility_hearing_m`, 0 to 200: close presence, the minimum hearing radius.
    pub visibility_hearing_m: f32,
    /// `anticheat.visibility_noise_memory_ms`, 0 to 1000: how long a noise keeps its source heard.
    pub visibility_noise_memory_ms: u32,
    /// `anticheat.visibility_rejudge_ticks`, 1 to 4.
    pub visibility_rejudge_ticks: u32,
    /// `anticheat.visibility_max_rays`, 8 to 4096.
    pub visibility_max_rays: u32,
    /// `anticheat.model_threshold`, 0 to 1.
    pub model_threshold: f32,
    /// `anticheat.integrity_required`.
    pub integrity_required: bool,
    /// `anticheat.heartbeat_s`, 5 to 120.
    pub heartbeat_s: u32,
    /// `anticheat.auto_restrict`.
    pub auto_restrict: bool,
    /// `anticheat.event_interval_s`, 0.1 to 10.
    pub event_interval_s: f32,
    /// `anticheat.strike_window_s`, 0.5 to 10.
    pub strike_window_s: f32,
    /// `anticheat.view_strikes`, 1 to 60.
    pub view_strikes: u32,
    /// `anticheat.stick_slack`, 0 to 0.2.
    pub stick_slack: f32,
    /// `anticheat.stick_count`, 1 to 600.
    pub stick_count: u32,
    /// `anticheat.ahead_count`, 1 to 600.
    pub ahead_count: u32,
    /// `anticheat.tap_strikes`, 1 to 60.
    pub tap_strikes: u32,
    /// `anticheat.flood_allowance`, 0 to 10000.
    pub flood_allowance: u32,
    /// `anticheat.max_synth_ratio`, 0.01 to 1.
    pub max_synth_ratio: f32,
    /// `anticheat.synth_window_s`, 1 to 17.
    pub synth_window_s: f32,
    /// `anticheat.warmup_s`, 0 to 60.
    pub warmup_s: f32,
    /// `anticheat.rpc_rate_strikes`, 1 to 1000.
    pub rpc_rate_strikes: u32,
    /// `anticheat.unmatched_window_s`, 1 to 60.
    pub unmatched_window_s: f32,
    /// `anticheat.unmatched_share`, 0.01 to 1.
    pub unmatched_share: f32,
}

impl Default for AntiCheatSettings {
    fn default() -> Self {
        Self {
            movement_slack: 1.05,
            los_sample_n: 4,
            los_max_per_tick: 16,
            visibility_hysteresis_ms: 150,
            visibility_hearing_m: 4.0,
            visibility_noise_memory_ms: 500,
            visibility_rejudge_ticks: 2,
            visibility_max_rays: 64,
            model_threshold: 0.97,
            integrity_required: false,
            heartbeat_s: 30,
            auto_restrict: true,
            event_interval_s: 1.0,
            strike_window_s: 1.0,
            view_strikes: 3,
            stick_slack: 0.02,
            stick_count: 10,
            ahead_count: 10,
            tap_strikes: 3,
            flood_allowance: 32,
            max_synth_ratio: 0.25,
            synth_window_s: 10.0,
            warmup_s: 5.0,
            rpc_rate_strikes: 5,
            unmatched_window_s: 10.0,
            unmatched_share: 0.3,
        }
    }
}

impl AntiCheatSettings {
    /// The project's saved values for this module, relative to a game folder.
    pub const CONFIG_PATH: &'static str = "config/anti-cheat.ron";

    pub fn from_values(values: &Values) -> Self {
        let num = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        let flag = |key: &str| values.get(key).and_then(SettingValue::as_bool);
        let mut out = Self::default();
        if let Some(v) = num("anticheat.movement_slack", 1.0, 1.5) {
            out.movement_slack = v as f32;
        }
        if let Some(v) = num("anticheat.los_sample_n", 1.0, 16.0) {
            out.los_sample_n = v as u32;
        }
        if let Some(v) = num("anticheat.los_max_per_tick", 1.0, 1024.0) {
            out.los_max_per_tick = v as u32;
        }
        if let Some(v) = num("anticheat.visibility_hysteresis_ms", 0.0, 1000.0) {
            out.visibility_hysteresis_ms = v as u32;
        }
        if let Some(v) = num("anticheat.visibility_hearing_m", 0.0, 200.0) {
            out.visibility_hearing_m = v as f32;
        }
        if let Some(v) = num("anticheat.visibility_noise_memory_ms", 0.0, 1000.0) {
            out.visibility_noise_memory_ms = v as u32;
        }
        if let Some(v) = num("anticheat.visibility_rejudge_ticks", 1.0, 4.0) {
            out.visibility_rejudge_ticks = v as u32;
        }
        if let Some(v) = num("anticheat.visibility_max_rays", 8.0, 4096.0) {
            out.visibility_max_rays = v as u32;
        }
        if let Some(v) = num("anticheat.model_threshold", 0.0, 1.0) {
            out.model_threshold = v as f32;
        }
        if let Some(v) = flag("anticheat.integrity_required") {
            out.integrity_required = v;
        }
        if let Some(v) = num("anticheat.heartbeat_s", 5.0, 120.0) {
            out.heartbeat_s = v as u32;
        }
        if let Some(v) = flag("anticheat.auto_restrict") {
            out.auto_restrict = v;
        }
        if let Some(v) = num("anticheat.event_interval_s", 0.1, 10.0) {
            out.event_interval_s = v as f32;
        }
        if let Some(v) = num("anticheat.strike_window_s", 0.5, 10.0) {
            out.strike_window_s = v as f32;
        }
        if let Some(v) = num("anticheat.view_strikes", 1.0, 60.0) {
            out.view_strikes = v as u32;
        }
        if let Some(v) = num("anticheat.stick_slack", 0.0, 0.2) {
            out.stick_slack = v as f32;
        }
        if let Some(v) = num("anticheat.stick_count", 1.0, 600.0) {
            out.stick_count = v as u32;
        }
        if let Some(v) = num("anticheat.ahead_count", 1.0, 600.0) {
            out.ahead_count = v as u32;
        }
        if let Some(v) = num("anticheat.tap_strikes", 1.0, 60.0) {
            out.tap_strikes = v as u32;
        }
        if let Some(v) = num("anticheat.flood_allowance", 0.0, 10000.0) {
            out.flood_allowance = v as u32;
        }
        if let Some(v) = num("anticheat.max_synth_ratio", 0.01, 1.0) {
            out.max_synth_ratio = v as f32;
        }
        if let Some(v) = num("anticheat.synth_window_s", 1.0, 17.0) {
            out.synth_window_s = v as f32;
        }
        if let Some(v) = num("anticheat.warmup_s", 0.0, 60.0) {
            out.warmup_s = v as f32;
        }
        if let Some(v) = num("anticheat.rpc_rate_strikes", 1.0, 1000.0) {
            out.rpc_rate_strikes = v as u32;
        }
        if let Some(v) = num("anticheat.unmatched_window_s", 1.0, 60.0) {
            out.unmatched_window_s = v as f32;
        }
        if let Some(v) = num("anticheat.unmatched_share", 0.01, 1.0) {
            out.unmatched_share = v as f32;
        }
        out
    }

    /// What the input validator reads, with the game's view caps and stick pairs in `limits`.
    pub fn input_thresholds(&self) -> crate::InputThresholds {
        crate::InputThresholds {
            strike_window_s: self.strike_window_s,
            view_strikes: self.view_strikes,
            stick_slack: self.stick_slack,
            stick_count: self.stick_count,
            ahead_count: self.ahead_count,
            tap_strikes: self.tap_strikes,
            flood_allowance: self.flood_allowance,
            max_synth_ratio: self.max_synth_ratio,
            synth_window_s: self.synth_window_s,
            warmup_s: self.warmup_s,
            event_interval_s: self.event_interval_s,
        }
    }

    /// What the RPC counter reads.
    pub fn rpc_thresholds(&self) -> crate::RpcThresholds {
        crate::RpcThresholds {
            strike_window_s: self.strike_window_s,
            rate_strikes: self.rpc_rate_strikes,
        }
    }

    /// What the unmatched-claim check reads (ACHT-02).
    pub fn unmatched_thresholds(&self) -> crate::UnmatchedThresholds {
        crate::UnmatchedThresholds {
            window_s: self.unmatched_window_s,
            share: self.unmatched_share,
        }
    }

    /// What the case book reads.
    pub fn case_policy(&self) -> CasePolicy {
        CasePolicy {
            model_threshold: self.model_threshold,
            auto_restrict: self.auto_restrict,
        }
    }
}
