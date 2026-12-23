//! The IO settings the code reads (`io-streaming.settings.ron`).

use std::path::Path;
use std::time::Duration;

use std::sync::Arc;

use euc_platform::ReadBackendChoice;
use euc_reflect::settings::{SettingValue, Values};

use crate::package::VerifyMode;
use crate::residency::StreamCategory;
use crate::sched::IoConfig;
use crate::streaming::StreamSettings;
use crate::{FileReads, IoError};

const MB: u64 = 1024 * 1024;

/// IO settings from a game's saved values. Unset keys keep the spec's defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IoSettings {
    /// `io.queue_depth`: reads outstanding at once. 0 picks 4 for the portable backend.
    pub queue_depth: u32,
    pub critical_reserve_pct: u32,
    pub promote_ms: u64,
    pub max_wait_ms: u64,
    pub max_in_flight_mb: u64,
    pub coalesce_gap_kb: u64,
    pub prefetch_bandwidth_pct: u32,
    pub streaming_pool_mb: u64,
    /// `io.budget_*_mb` by category; 0 takes the category's share of the pool.
    pub budgets_mb: [u64; 7],
    pub verify_blocks: VerifyMode,
    /// `io.zstd_level`: the level the cook compresses package blocks at; 0 stores them raw.
    pub zstd_level: u8,
    /// `io.backend`: what package files are read with (IO-07).
    pub backend: ReadBackendChoice,
    /// `io.web_chunk_budget_mb`: a browser's budget for a package's fetched chunks (IO-21).
    pub web_chunk_budget_mb: u64,
    /// `io.web_fetches_in_flight`: a browser's range fetches at once (IO-21).
    pub web_fetches_in_flight: u32,
    /// `io.stream_*`: the level streamer's thresholds (IO-06).
    pub stream: StreamSettings,
}

impl Default for IoSettings {
    fn default() -> Self {
        Self {
            queue_depth: 0,
            critical_reserve_pct: 25,
            promote_ms: 250,
            max_wait_ms: 2000,
            max_in_flight_mb: 512,
            coalesce_gap_kb: 256,
            prefetch_bandwidth_pct: 30,
            streaming_pool_mb: 10240,
            budgets_mb: [0; 7],
            verify_blocks: VerifyMode::FirstRead,
            zstd_level: 9,
            backend: ReadBackendChoice::Auto,
            web_chunk_budget_mb: 768,
            web_fetches_in_flight: 8,
            stream: StreamSettings::default(),
        }
    }
}

/// Reads per IO thread when `io.queue_depth` is 0. The portable backend has no device
/// probe yet.
pub const AUTO_QUEUE_DEPTH: u32 = 4;

impl IoSettings {
    /// The project's saved values for this module, relative to a game folder.
    pub const CONFIG_PATH: &'static str = "config/io-streaming.ron";

    /// The budget setting of a category.
    pub fn budget_key(category: StreamCategory) -> &'static str {
        match category {
            StreamCategory::Textures => "io.budget_textures_mb",
            StreamCategory::Geometry => "io.budget_geometry_mb",
            StreamCategory::Audio => "io.budget_audio_mb",
            StreamCategory::Animation => "io.budget_animation_mb",
            StreamCategory::Collision => "io.budget_collision_mb",
            StreamCategory::World => "io.budget_world_mb",
            StreamCategory::Misc => "io.budget_misc_mb",
        }
    }

    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
                .map(|value| value as u64)
        };
        let mut out = Self::default();
        if let Some(value) = int("io.queue_depth") {
            out.queue_depth = value.min(256) as u32;
        }
        if let Some(value) = int("io.critical_reserve_pct") {
            out.critical_reserve_pct = value.clamp(1, 90) as u32;
        }
        if let Some(value) = int("io.promote_ms") {
            out.promote_ms = value;
        }
        if let Some(value) = int("io.max_wait_ms") {
            out.max_wait_ms = value.max(100);
        }
        if let Some(value) = int("io.max_in_flight_mb") {
            out.max_in_flight_mb = value.max(32);
        }
        if let Some(value) = int("io.coalesce_gap_kb") {
            out.coalesce_gap_kb = value.min(4096);
        }
        if let Some(value) = int("io.prefetch_bandwidth_pct") {
            out.prefetch_bandwidth_pct = value.min(100) as u32;
        }
        if let Some(value) = int("io.streaming_pool_mb") {
            out.streaming_pool_mb = value.max(256);
        }
        for category in StreamCategory::ALL {
            if let Some(value) = int(Self::budget_key(category)) {
                out.budgets_mb[category as usize] = value;
            }
        }
        if let Some(value) = int("io.web_chunk_budget_mb") {
            out.web_chunk_budget_mb = value.clamp(64, 3072);
        }
        if let Some(value) = int("io.web_fetches_in_flight") {
            out.web_fetches_in_flight = value.clamp(1, 64) as u32;
        }
        if let Some(value) = int("io.stream_detail_pct") {
            out.stream.detail_pct = value.clamp(25, 1600) as u32;
        }
        if let Some(value) = int("io.stream_hysteresis_pct") {
            out.stream.hysteresis_pct = value.min(200) as u32;
        }
        if let Some(value) = int("io.stream_lookahead_ms") {
            out.stream.lookahead_ms = value.min(10_000) as u32;
        }
        if let Some(value) = int("io.stream_feedback_frames") {
            out.stream.feedback_frames = value.clamp(1, 600) as u32;
        }
        if let Some(value) = int("io.stream_max_requests") {
            out.stream.max_requests = value.clamp(1, 4096) as u32;
        }
        if let Some(value) = int("io.zstd_level") {
            out.zstd_level = value.min(u64::from(crate::package::MAX_ZSTD_LEVEL)) as u8;
        }
        if let Some(backend) = values
            .get("io.backend")
            .and_then(SettingValue::as_str)
            .and_then(ReadBackendChoice::parse)
        {
            out.backend = backend;
        }
        if let Some(mode) = values
            .get("io.verify_blocks")
            .and_then(SettingValue::as_str)
        {
            out.verify_blocks = match mode {
                "always" => VerifyMode::Always,
                _ => VerifyMode::FirstRead,
            };
        }
        out
    }

    /// Reads `config/io-streaming.ron` under `game_dir`; defaults when it is absent.
    pub fn load(game_dir: &Path) -> Result<Self, IoError> {
        let path = game_dir.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|reason| IoError::Read {
                    path: path.display().to_string(),
                    message: reason,
                }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(IoError::Read {
                path: path.display().to_string(),
                message: err.to_string(),
            }),
        }
    }

    /// Budgets in bytes, in [`StreamCategory::ALL`] order.
    pub fn budgets(&self) -> [u64; 7] {
        std::array::from_fn(|index| {
            let category = StreamCategory::ALL[index];
            match self.budgets_mb[index] {
                0 => self.streaming_pool_mb * MB * category.default_share_pct() / 100,
                mb => mb * MB,
            }
        })
    }

    /// The process's read pool for `io.backend`. `native` where the OS refuses it is an
    /// error; `auto` falls back to the portable backend.
    pub fn file_reads(&self) -> Result<Arc<FileReads>, IoError> {
        FileReads::shared(self.backend)
    }

    /// How much of a package read over HTTP is held and fetched at once (IO-21).
    pub fn ranged_limits(&self) -> crate::ranged::RangedLimits {
        crate::ranged::RangedLimits {
            budget_bytes: self.web_chunk_budget_mb * MB,
            max_fetches: self.web_fetches_in_flight as usize,
        }
    }

    pub fn io_config(&self) -> IoConfig {
        IoConfig {
            threads: match self.queue_depth {
                0 => AUTO_QUEUE_DEPTH as usize,
                depth => depth as usize,
            },
            critical_reserve_pct: self.critical_reserve_pct,
            promote: Duration::from_millis(self.promote_ms),
            max_wait: Duration::from_millis(self.max_wait_ms),
            max_in_flight_bytes: self.max_in_flight_mb * MB,
            coalesce_gap_bytes: self.coalesce_gap_kb * 1024,
            prefetch_bandwidth_pct: self.prefetch_bandwidth_pct,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_reach_the_scheduler_and_budgets() {
        let values = Values::from_ron(
            r#"{
                "io.queue_depth": 2,
                "io.critical_reserve_pct": 50,
                "io.promote_ms": 100,
                "io.max_wait_ms": 500,
                "io.max_in_flight_mb": 64,
                "io.coalesce_gap_kb": 16,
                "io.prefetch_bandwidth_pct": 10,
                "io.streaming_pool_mb": 1000,
                "io.budget_textures_mb": 300,
                "io.verify_blocks": "always",
                "io.zstd_level": 25,
                "io.backend": "portable",
                "io.web_chunk_budget_mb": 10,
                "io.web_fetches_in_flight": 3,
                "io.stream_detail_pct": 5,
                "io.stream_hysteresis_pct": 50,
                "io.stream_lookahead_ms": 250,
                "io.stream_feedback_frames": 0,
                "io.stream_max_requests": 16,
            }"#,
        )
        .unwrap();
        let settings = IoSettings::from_values(&values);
        let config = settings.io_config();
        assert_eq!(config.threads, 2);
        assert_eq!(config.critical_reserve(), 1);
        assert_eq!(config.promote, Duration::from_millis(100));
        assert_eq!(config.max_wait, Duration::from_millis(500));
        assert_eq!(config.max_in_flight_bytes, 64 * MB);
        assert_eq!(config.coalesce_gap_bytes, 16 * 1024);
        assert_eq!(config.prefetch_bandwidth_pct, 10);
        let budgets = settings.budgets();
        assert_eq!(budgets[0], 300 * MB, "explicit texture budget");
        assert_eq!(
            budgets[1],
            1000 * MB * 25 / 100,
            "geometry share of the pool"
        );
        assert_eq!(settings.verify_blocks, VerifyMode::Always);
        assert_eq!(settings.zstd_level, 19, "levels past 19 are not offered");
        assert_eq!(IoSettings::default().zstd_level, 9);
        assert_eq!(settings.backend, ReadBackendChoice::Portable);
        assert_eq!(IoSettings::default().backend, ReadBackendChoice::Auto);
        assert_eq!(IoSettings::default().io_config().threads, 4);
        let limits = settings.ranged_limits();
        assert_eq!(limits.budget_bytes, 64 * MB, "the budget's floor");
        assert_eq!(limits.max_fetches, 3);
        assert_eq!(
            IoSettings::default().ranged_limits(),
            crate::ranged::RangedLimits::default()
        );
        assert_eq!(
            settings.stream,
            StreamSettings {
                detail_pct: 25,
                hysteresis_pct: 50,
                lookahead_ms: 250,
                feedback_frames: 1,
                max_requests: 16,
            },
            "the detail and feedback floors"
        );
        assert_eq!(IoSettings::default().stream, StreamSettings::default());
        let shares: u64 = StreamCategory::ALL
            .iter()
            .map(|c| c.default_share_pct())
            .sum();
        assert_eq!(shares, 100);
    }

    /// Every category's budget has a setting that overrides its share, `World` too (IO-39).
    #[test]
    fn every_category_takes_its_budget_setting() {
        let budgets =
            |text: &str| IoSettings::from_values(&Values::from_ron(text).unwrap()).budgets();
        let world = StreamCategory::World as usize;
        let shares = budgets(r#"{ "io.streaming_pool_mb": 1000 }"#);
        assert_eq!(shares[world], 50 * MB, "5% of the pool by default");
        for text in [
            r#"{ "io.streaming_pool_mb": 1000, "io.budget_world_mb": 0 }"#,
            r#"{ "io.streaming_pool_mb": 1000, "io.budget_world_mb": -1 }"#,
        ] {
            assert_eq!(budgets(text), shares, "{text} takes the share");
        }
        for category in StreamCategory::ALL {
            let key = IoSettings::budget_key(category);
            let got = budgets(&format!(
                r#"{{ "io.streaming_pool_mb": 1000, "{key}": 700 }}"#
            ));
            let mut want = shares;
            want[category as usize] = 700 * MB;
            assert_eq!(got, want, "{key} moves its own category alone");
        }
    }
}
