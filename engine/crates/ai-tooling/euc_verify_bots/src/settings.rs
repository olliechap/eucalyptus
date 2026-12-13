//! The bot and detector settings, from `verification.settings.ron` and the project's saved values
//! in `config/verification.ron`.

use std::path::Path;

use euc_reflect::settings::files::{config_dir, load_catalogue, load_values};
use euc_reflect::settings::{Scope, SettingValue};

pub const BOT_ACT_BUDGET_US: &str = "verify.bot_act_budget_us";
pub const EXPLORER_COVERAGE_TARGET: &str = "verify.explorer_coverage_target";
pub const EXPLORER_COVERAGE_MIN: &str = "verify.explorer_coverage_min";
pub const STUCK_S: &str = "verify.detect.stuck_s";
pub const STUCK_VARIANCE_M2: &str = "verify.detect.stuck_variance_m2";
pub const FALL_BELOW_M: &str = "verify.detect.fall_below_m";
pub const OUT_OF_BOUNDS_S: &str = "verify.detect.out_of_bounds_s";
pub const EXPLOSION_SPEED_MPS: &str = "verify.detect.explosion_speed_mps";
pub const EXPLOSION_ENERGY_RATIO: &str = "verify.detect.explosion_energy_ratio";
pub const HITCH_RATIO: &str = "verify.detect.hitch_ratio";
pub const SOFT_LOCK_S: &str = "verify.detect.soft_lock_s";
pub const SOAK_UDP_PROBE_P99_MS: &str = "verify.soak_udp.probe_p99_ms";
pub const SOAK_UDP_PROBE_MAX_MS: &str = "verify.soak_udp.probe_max_ms";
pub const SOAK_UDP_STEAL_PCT: &str = "verify.soak_udp.steal_pct";
pub const SOAK_UDP_SESSION_CPU_SHARE: &str = "verify.soak_udp.session_cpu_share";
pub const SOAK_UDP_BROWSER_LOSS_SLACK_PCT: &str = "verify.soak_udp.browser_loss_slack_pct";
pub const SOAK_UDP_BROWSER_RTT_P50_SLACK_MS: &str = "verify.soak_udp.browser_rtt_p50_slack_ms";
pub const SOAK_UDP_BROWSER_RTT_P95_SLACK_MS: &str = "verify.soak_udp.browser_rtt_p95_slack_ms";

/// When the net soak over UDP is inconclusive because of its host (MCP-23 C8): the thresholds
/// set by the VER-18 ruling (`reviews/ver18-host-rule-ruling.md`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct HostRule {
    pub probe_p99_ms: f64,
    pub probe_max_ms: f64,
    pub steal_pct: f64,
    pub session_cpu_share: f64,
}

impl Default for HostRule {
    fn default() -> Self {
        Self {
            probe_p99_ms: 3.0,
            probe_max_ms: 100.0,
            steal_pct: 2.0,
            session_cpu_share: 0.5,
        }
    }
}

impl HostRule {
    /// The rule by key; a key `lookup` does not know keeps its default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let d = Self::default();
        let number = |key: &str, default: f64| {
            lookup(key)
                .and_then(|value| value.as_f64())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(default)
        };
        Self {
            probe_p99_ms: number(SOAK_UDP_PROBE_P99_MS, d.probe_p99_ms),
            probe_max_ms: number(SOAK_UDP_PROBE_MAX_MS, d.probe_max_ms),
            steal_pct: number(SOAK_UDP_STEAL_PCT, d.steal_pct),
            session_cpu_share: number(SOAK_UDP_SESSION_CPU_SHARE, d.session_cpu_share),
        }
    }

    /// The project's effective values, as [`BotSettings::load`] reads its own.
    pub fn load(project_root: &Path) -> Self {
        resolved(project_root).map_or_else(Self::default, |resolved| {
            Self::from_lookup(&|key| resolved.get(key).cloned())
        })
    }
}

/// How far a browser client of the net soak over UDP may fall behind the native clients of the
/// same run (VER-34, the #1046 review's C4): added loss, each way, in percentage points, and the
/// round trip's median and p95, in milliseconds. Set by qa-lead (delegated) from five runs of the
/// nightly step (VER-61, reviews/ver61-bounds-ruling.md).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct BrowserBounds {
    pub loss_slack_pct: f64,
    pub rtt_p50_slack_ms: f64,
    pub rtt_p95_slack_ms: f64,
}

impl Default for BrowserBounds {
    fn default() -> Self {
        Self {
            loss_slack_pct: 0.1,
            rtt_p50_slack_ms: 17.0,
            rtt_p95_slack_ms: 34.0,
        }
    }
}

impl BrowserBounds {
    /// The bounds by key; a key `lookup` does not know keeps its default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let d = Self::default();
        let number = |key: &str, default: f64| {
            lookup(key)
                .and_then(|value| value.as_f64())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(default)
        };
        Self {
            loss_slack_pct: number(SOAK_UDP_BROWSER_LOSS_SLACK_PCT, d.loss_slack_pct),
            rtt_p50_slack_ms: number(SOAK_UDP_BROWSER_RTT_P50_SLACK_MS, d.rtt_p50_slack_ms),
            rtt_p95_slack_ms: number(SOAK_UDP_BROWSER_RTT_P95_SLACK_MS, d.rtt_p95_slack_ms),
        }
    }

    /// The project's effective values, as [`HostRule::load`] reads its own.
    pub fn load(project_root: &Path) -> Self {
        resolved(project_root).map_or_else(Self::default, |resolved| {
            Self::from_lookup(&|key| resolved.get(key).cloned())
        })
    }
}

/// The project's resolved settings, or `None` when the files do not read.
fn resolved(project_root: &Path) -> Option<euc_reflect::settings::Resolved> {
    let loaded = load_catalogue(project_root).ok()?;
    let catalogue = loaded.catalogue;
    let dir = config_dir(Scope::Project, None)
        .map(|dir| project_root.join(dir))
        .unwrap_or_else(|| project_root.join("config"));
    let (saved, _) = load_values(&dir, &catalogue);
    Some(catalogue.resolve(&saved, None))
}

/// What bots and detectors read, with the spec's defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BotSettings {
    /// A bot's time to choose its input each tick, in microseconds.
    pub bot_act_budget_us: u64,
    /// Share of a map's navigable cells explorers should visit.
    pub explorer_coverage_target: f64,
    /// Coverage below which a map gets a finding.
    pub explorer_coverage_min: f64,
    /// Seconds of active input with the pawn in one place before it counts as stuck.
    pub stuck_s: f64,
    /// Position variance, in m², under which the pawn counts as in one place.
    pub stuck_variance_m2: f64,
    /// Metres below the ground under the pawn at which it has fallen through.
    pub fall_below_m: f64,
    /// Seconds outside the authored bounds before it is a finding.
    pub out_of_bounds_s: f64,
    /// A non-vehicle body faster than this has exploded.
    pub explosion_speed_mps: f64,
    /// A body whose kinetic energy grows by more than this in one tick has exploded.
    pub explosion_energy_ratio: f64,
    /// A tick slower than this many times its budget is a hitch.
    pub hitch_ratio: f64,
    /// Seconds an active objective can stay unreachable before it is a soft-lock.
    pub soft_lock_s: f64,
}

impl Default for BotSettings {
    fn default() -> Self {
        Self {
            bot_act_budget_us: 50,
            explorer_coverage_target: 0.95,
            explorer_coverage_min: 0.8,
            stuck_s: 30.0,
            stuck_variance_m2: 0.25,
            fall_below_m: 2.0,
            out_of_bounds_s: 2.0,
            explosion_speed_mps: 100.0,
            explosion_energy_ratio: 50.0,
            hitch_ratio: 2.0,
            soft_lock_s: 120.0,
        }
    }
}

impl BotSettings {
    /// Settings by key; a key `lookup` does not know keeps its default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let d = Self::default();
        let number = |key: &str, default: f64| {
            lookup(key)
                .and_then(|value| value.as_f64())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(default)
        };
        Self {
            bot_act_budget_us: number(BOT_ACT_BUDGET_US, d.bot_act_budget_us as f64) as u64,
            explorer_coverage_target: number(EXPLORER_COVERAGE_TARGET, d.explorer_coverage_target),
            explorer_coverage_min: number(EXPLORER_COVERAGE_MIN, d.explorer_coverage_min),
            stuck_s: number(STUCK_S, d.stuck_s),
            stuck_variance_m2: number(STUCK_VARIANCE_M2, d.stuck_variance_m2),
            fall_below_m: number(FALL_BELOW_M, d.fall_below_m),
            out_of_bounds_s: number(OUT_OF_BOUNDS_S, d.out_of_bounds_s),
            explosion_speed_mps: number(EXPLOSION_SPEED_MPS, d.explosion_speed_mps),
            explosion_energy_ratio: number(EXPLOSION_ENERGY_RATIO, d.explosion_energy_ratio),
            hitch_ratio: number(HITCH_RATIO, d.hitch_ratio),
            soft_lock_s: number(SOFT_LOCK_S, d.soft_lock_s),
        }
    }

    /// The project's effective values: the declared defaults and anything saved in
    /// `config/verification.ron`. Files that do not read leave the defaults.
    pub fn load(project_root: &Path) -> Self {
        let Ok(loaded) = load_catalogue(project_root) else {
            return Self::default();
        };
        let catalogue = loaded.catalogue;
        let dir = config_dir(Scope::Project, None)
            .map(|dir| project_root.join(dir))
            .unwrap_or_else(|| project_root.join("config"));
        let (saved, _) = load_values(&dir, &catalogue);
        let resolved = catalogue.resolve(&saved, None);
        Self::from_lookup(&|key| resolved.get(key).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_project_declares_the_defaults_the_code_assumes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let loaded = load_catalogue(&root).unwrap().catalogue;
        let resolved = loaded.resolve(&Default::default(), None);
        let from_files = BotSettings::from_lookup(&|key| resolved.get(key).cloned());
        assert_eq!(from_files, BotSettings::default());
        let rule = HostRule::from_lookup(&|key| resolved.get(key).cloned());
        assert_eq!(rule, HostRule::default());
        let bounds = BrowserBounds::from_lookup(&|key| resolved.get(key).cloned());
        assert_eq!(bounds, BrowserBounds::default());
        let quick =
            BotSettings::from_lookup(&|key| (key == STUCK_S).then_some(SettingValue::Int(2)));
        assert_eq!(quick.stuck_s, 2.0);
    }
}
