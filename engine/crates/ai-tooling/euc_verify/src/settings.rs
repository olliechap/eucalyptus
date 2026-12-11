//! The verification settings the gates read, from `verification.settings.ron` and the project's
//! saved values in `config/verification.ron`.

use std::path::Path;

use euc_knowledge::settings::{config_dir, load_catalogue, load_values};
use euc_reflect::settings::{Scope, SettingValue};

pub const PERF_SAMPLES: &str = "verify.perf_samples";
pub const PERF_TOLERANCE_PCT: &str = "verify.perf_tolerance_pct";
pub const PERF_P_VALUE: &str = "verify.perf_p_value";
pub const FLAKE_RETRIES: &str = "verify.flake_retries";
pub const IMAGE_MEAN_MAX: &str = "verify.golden.image_mean_max";
pub const IMAGE_P99_MAX: &str = "verify.golden.image_p99_max";
/// The web smoke's golden on a hardware adapter (VER-43): the fixture was taken on SwiftShader,
/// so a GPU's rasteriser and blending get limits of their own. `euc-verify flip --hardware` uses
/// them.
pub const HARDWARE_IMAGE_MEAN_MAX: &str = "verify.golden.hardware_image_mean_max";
pub const HARDWARE_IMAGE_P99_MAX: &str = "verify.golden.hardware_image_p99_max";
pub const DETERMINISM_SMOKE_TICKS: &str = "verify.determinism_smoke_ticks";
/// The web budget's link and web-play.md's targets (VER-52). `xtask web-budget` reads them from
/// the project's settings and judges each figure against them; it never gates.
pub const WEB_LINK_MBIT: &str = "verify.web.link_mbit";
pub const WEB_LINK_RTT_MS: &str = "verify.web.link_rtt_ms";
pub const WEB_FIRST_FRAME_3D_S: &str = "verify.web.first_frame_3d_s";
pub const WEB_FPS_3D: &str = "verify.web.fps_3d";
pub const WEB_CANVAS_HEIGHT_3D_PX: &str = "verify.web.canvas_height_3d_px";
pub const WEB_TAB_MEMORY_3D_MIB: &str = "verify.web.tab_memory_3d_mib";
pub const WEB_DOWNLOAD_2D_MB: &str = "verify.web.download_2d_mb";
pub const WEB_FIRST_FRAME_2D_S: &str = "verify.web.first_frame_2d_s";
/// Ticks each trace covers in the determinism step's comparison across builds (VER-14). `xtask`
/// reads it from the project's settings for the trace tests it runs.
pub const CROSS_BUILD_TICKS: &str = "verify.cross_build_ticks";
/// Seconds each fuzz target runs in the nightly gate, and seconds one input may take before it
/// counts as a hang (VER-07). `xtask fuzz` reads both from the project's settings and passes the
/// hang time to the harness (`euc_verify_harness::fuzz::HANG_ENV`).
pub const FUZZ_SECONDS: &str = "verify.fuzz_seconds";
pub const FUZZ_HANG_S: &str = "verify.fuzz_hang_s";
/// Seconds each `engine/fuzz` target runs under `cargo fuzz` in the nightly `gate.cargo_fuzz`
/// (VER-45). `xtask cargo-fuzz` reads it from the project's settings, with `verify.fuzz_hang_s`
/// as libFuzzer's per-input timeout.
pub const CARGO_FUZZ_SECONDS: &str = "verify.cargo_fuzz_seconds";
/// The nightly mutation run (VER-37): the share of mutants in changed code a crate's tests may let
/// survive, the wall minutes and the most mutants a run spends, and a mutant's test timeout as a
/// multiple of the unmutated run. `xtask mutants` reads them from the project's settings;
/// `euc_verify::mutation` reads its verdict from the lines it prints.
pub const MUTATION_SURVIVAL_MAX: &str = "verify.mutation_survival_max";
pub const MUTATION_MINUTES: &str = "verify.mutation_minutes";
pub const MUTATION_MAX_MUTANTS: &str = "verify.mutation_max_mutants";
pub const MUTATION_TIMEOUT_FACTOR: &str = "verify.mutation_timeout_factor";
pub const SCENARIO_STEP_TICKS: &str = "verify.scenario_step_ticks";
pub const FINDING_LOG_LINES: &str = "verify.finding_log_lines";
pub const QUARANTINE_AFTER: &str = "verify.quarantine_after";
pub const QUARANTINE_WINDOW_DAYS: &str = "verify.quarantine_window_days";
pub const REPRO_RETENTION_DAYS: &str = "verify.repro_retention_days";

/// The settings verification reads, with the spec's defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerifySettings {
    /// Samples a perf gate needs per benchmark.
    pub perf_samples: u32,
    /// Median slowdown, in percent, a significant regression may reach before it fails.
    pub perf_tolerance_pct: f64,
    /// Mann-Whitney p-value below which a slowdown counts.
    pub perf_p_value: f64,
    /// Reruns after a failure, to tell a flake from a failure.
    pub flake_retries: u32,
    /// Mean perceptual difference an image golden accepts.
    pub image_mean_max: f64,
    /// 99th-percentile perceptual difference an image golden accepts.
    pub image_p99_max: f64,
    /// Mean perceptual difference the web smoke's golden accepts from a hardware adapter (VER-43).
    pub hardware_image_mean_max: f64,
    /// 99th-percentile perceptual difference the web smoke's golden accepts from a hardware
    /// adapter (VER-43).
    pub hardware_image_p99_max: f64,
    /// Ticks of the determinism smoke run.
    pub determinism_smoke_ticks: u64,
    /// Ticks each trace covers when two builds are compared (VER-14).
    pub cross_build_ticks: u64,
    /// Ticks a scenario steps between assertion checks.
    pub scenario_step_ticks: u64,
    /// Seconds a fuzz target runs in the nightly gate (VER-07).
    pub fuzz_seconds: u64,
    /// Seconds one fuzz input may take before it is a hang (VER-07).
    pub fuzz_hang_s: u64,
    /// Log lines kept with a finding.
    pub finding_log_lines: usize,
    /// Flakes within the window that quarantine a gate.
    pub quarantine_after: u32,
    /// Days flakes are counted over.
    pub quarantine_window_days: u32,
    /// Days run folders, with the logs and artefacts findings point at, are kept.
    pub repro_retention_days: u32,
}

impl Default for VerifySettings {
    fn default() -> Self {
        Self {
            perf_samples: 15,
            perf_tolerance_pct: 5.0,
            perf_p_value: 0.01,
            flake_retries: 2,
            image_mean_max: 0.01,
            image_p99_max: 0.1,
            hardware_image_mean_max: 0.02,
            hardware_image_p99_max: 0.2,
            determinism_smoke_ticks: 1000,
            cross_build_ticks: 600,
            scenario_step_ticks: 60,
            fuzz_seconds: 30,
            fuzz_hang_s: 10,
            finding_log_lines: 200,
            quarantine_after: 3,
            quarantine_window_days: 7,
            repro_retention_days: 90,
        }
    }
}

impl VerifySettings {
    /// Settings by key; a key `lookup` does not know keeps its default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let d = Self::default();
        let number = |key: &str, default: f64| {
            lookup(key)
                .and_then(|value| value.as_f64())
                .filter(|value| value.is_finite())
                .unwrap_or(default)
        };
        let whole = |key: &str, default: u64| number(key, default as f64).max(0.0) as u64;
        Self {
            perf_samples: whole(PERF_SAMPLES, d.perf_samples.into()) as u32,
            perf_tolerance_pct: number(PERF_TOLERANCE_PCT, d.perf_tolerance_pct),
            perf_p_value: number(PERF_P_VALUE, d.perf_p_value),
            flake_retries: whole(FLAKE_RETRIES, d.flake_retries.into()) as u32,
            image_mean_max: number(IMAGE_MEAN_MAX, d.image_mean_max),
            image_p99_max: number(IMAGE_P99_MAX, d.image_p99_max),
            hardware_image_mean_max: number(HARDWARE_IMAGE_MEAN_MAX, d.hardware_image_mean_max),
            hardware_image_p99_max: number(HARDWARE_IMAGE_P99_MAX, d.hardware_image_p99_max),
            determinism_smoke_ticks: whole(DETERMINISM_SMOKE_TICKS, d.determinism_smoke_ticks),
            cross_build_ticks: whole(CROSS_BUILD_TICKS, d.cross_build_ticks).max(1),
            scenario_step_ticks: whole(SCENARIO_STEP_TICKS, d.scenario_step_ticks).max(1),
            fuzz_seconds: whole(FUZZ_SECONDS, d.fuzz_seconds).max(1),
            fuzz_hang_s: whole(FUZZ_HANG_S, d.fuzz_hang_s).max(1),
            finding_log_lines: whole(FINDING_LOG_LINES, d.finding_log_lines as u64) as usize,
            quarantine_after: whole(QUARANTINE_AFTER, d.quarantine_after.into()).max(1) as u32,
            quarantine_window_days: whole(QUARANTINE_WINDOW_DAYS, d.quarantine_window_days.into())
                .max(1) as u32,
            repro_retention_days: whole(REPRO_RETENTION_DAYS, d.repro_retention_days.into()) as u32,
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
        let from_files = VerifySettings::from_lookup(&|key| resolved.get(key).cloned());
        assert_eq!(from_files, VerifySettings::default());
        let tighter = VerifySettings::from_lookup(&|key| {
            (key == FLAKE_RETRIES).then_some(SettingValue::Int(0))
        });
        assert_eq!(tighter.flake_retries, 0);
        // VER-43: the hardware limits are their own keys, not the software golden's.
        let hardware = VerifySettings::from_lookup(&|key| {
            (key == HARDWARE_IMAGE_MEAN_MAX).then_some(SettingValue::Float(0.05))
        });
        assert_eq!(hardware.hardware_image_mean_max, 0.05);
        assert_eq!(
            hardware.image_mean_max,
            VerifySettings::default().image_mean_max
        );
    }
}
