//! The pipeline settings the code reads (`asset-pipeline.settings.ron`).

use std::collections::BTreeSet;
use std::path::Path;

use euc_reflect::settings::{SettingValue, Values};

use crate::{AssetError, Bc7Quality};

/// `cook.execution`: where cook steps run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CookExecution {
    /// This machine, or the farm for batches of more than [`FARM_BATCH_MISSES`] cache misses
    /// once a farm exists. There is no farm yet, so every batch cooks here.
    #[default]
    Auto,
    Local,
    /// The cook farm. There is none yet, so a cook that asks for it fails.
    Farm,
}

impl CookExecution {
    pub fn as_str(self) -> &'static str {
        match self {
            CookExecution::Auto => "auto",
            CookExecution::Local => "local",
            CookExecution::Farm => "farm",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(CookExecution::Auto),
            "local" => Some(CookExecution::Local),
            "farm" => Some(CookExecution::Farm),
            _ => None,
        }
    }
}

/// `cook.color_images`: how a colour image with no `usage` setting cooks (APIPE-19).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorImages {
    /// Block-compressed and mipped where the target asks: today's colour cook.
    #[default]
    Filtered,
    /// Exact texels: the colour fallback becomes [`TextureUsage::Pixel`](crate::TextureUsage).
    Exact,
}

impl ColorImages {
    pub fn as_str(self) -> &'static str {
        match self {
            ColorImages::Filtered => "filtered",
            ColorImages::Exact => "exact",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "filtered" => Some(ColorImages::Filtered),
            "exact" => Some(ColorImages::Exact),
            _ => None,
        }
    }
}

/// Cache misses past which `auto` would send a batch to the farm.
pub const FARM_BATCH_MISSES: usize = 500;

/// Pipeline settings from a project's saved values. Unset keys keep the spec's defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineSettings {
    /// `cook.max_memory_gb`: memory the cook steps running at once may use, by their
    /// estimates; 0 uses half of this machine's RAM.
    pub max_memory_gb: u32,
    /// `cook.execution`.
    pub execution: CookExecution,
    /// `cook.verify_sample_pct`: share of cooked sources cooked a second time, uncached, to
    /// check the output is identical.
    pub verify_sample_pct: u32,
    /// `cook.local_parallelism`: cook steps at once; 0 uses the core count minus 2.
    pub local_parallelism: u32,
    /// `cook.hot_reload_debounce_ms`: how long a changed file must stay still before reload.
    pub hot_reload_debounce_ms: u64,
    /// `ddc.local_max_gb`: the local cache's size cap.
    pub ddc_local_max_gb: u64,
    /// `cook.color_images`.
    pub color_images: ColorImages,
    /// `cook.bc7_quality`: how hard the BC7 encoder searches (APIPE-14).
    pub bc7_quality: Bc7Quality,
    /// `cook.vt_fallback_px`: the larger side, at most, of the ordinary texture a virtual
    /// texture cooks beside its pages (APIPE-43).
    pub vt_fallback_px: u32,
    /// `cook.web_range_chunk_kb`: the range chunk a `web-client` package is laid out in, in KiB
    /// (APIPE-38): a multiple of 4 from 64 to 65536.
    pub web_range_chunk_kb: u32,
    /// `cook.stream_tail_px`: a release package keeps a texture's mips whose larger side is at
    /// most this many pixels together as its level 0, and each larger mip as a level of its
    /// own that streams by distance (IO-06). 0 writes every texture as one level.
    pub stream_tail_px: u32,
    /// `cook.start_content`: the content paths a `web-client` package lays out first, with
    /// their hard dependency closure, and names as its start set, which a browser fetches
    /// before the game starts when the game names none (IO-20). Sorted, without repeats.
    pub start_content: Vec<String>,
    /// `ddc.shared_url`: the team's shared cache: a folder every machine can reach (a path or
    /// `file:///path`), an S3-compatible bucket (`s3://bucket/prefix`) or an HTTP cache
    /// (`https://host/path`). Empty uses the local cache only.
    pub ddc_shared_url: String,
    /// `ddc.shared_write`: whether this machine writes to the shared cache. CI and farm
    /// workers do; developer and agent machines read it only.
    pub ddc_shared_write: bool,
    /// `ddc.shared_timeout_ms`: a remote cache's connect, read and write timeout (APIPE-22).
    pub ddc_shared_timeout_ms: u64,
    /// `ddc.shared_connections`: connections a remote cache's batched lookup uses.
    pub ddc_shared_connections: u32,
    /// `ddc.shared_write_queue_mb`: shared writes a remote cache may hold back off the cook
    /// workers; past it a write is dropped. 0 writes on the worker.
    pub ddc_shared_write_queue_mb: u64,
    /// `ddc.shared_max_age_days`: a shared entry unused this long goes when someone prunes
    /// (APIPE-42).
    pub ddc_shared_max_age_days: u64,
    /// `ddc.shared_max_gb`: past this, a prune removes the least recently used shared entries;
    /// 0 for no size cap (APIPE-42).
    pub ddc_shared_max_gb: u64,
}

impl Default for PipelineSettings {
    fn default() -> Self {
        Self {
            max_memory_gb: 0,
            execution: CookExecution::Auto,
            verify_sample_pct: 0,
            local_parallelism: 0,
            hot_reload_debounce_ms: 100,
            ddc_local_max_gb: 200,
            color_images: ColorImages::Filtered,
            bc7_quality: Bc7Quality::Balanced,
            vt_fallback_px: 256,
            web_range_chunk_kb: 1024,
            stream_tail_px: euc_asset_format::DEFAULT_STREAM_TAIL_PX,
            start_content: Vec::new(),
            ddc_shared_url: String::new(),
            ddc_shared_write: false,
            ddc_shared_timeout_ms: 5000,
            ddc_shared_connections: 8,
            ddc_shared_write_queue_mb: 512,
            ddc_shared_max_age_days: 30,
            ddc_shared_max_gb: 0,
        }
    }
}

impl PipelineSettings {
    /// The project's saved values for this module, relative to the project root.
    pub const CONFIG_PATH: &'static str = "config/asset-pipeline.ron";

    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as u64)
        };
        let mut out = Self::default();
        if let Some(v) = int("cook.local_parallelism") {
            out.local_parallelism = v.min(256) as u32;
        }
        if let Some(v) = int("cook.hot_reload_debounce_ms") {
            out.hot_reload_debounce_ms = v.min(2000);
        }
        if let Some(v) = int("ddc.local_max_gb") {
            out.ddc_local_max_gb = v.clamp(1, 16384);
        }
        if let Some(v) = int("cook.max_memory_gb") {
            out.max_memory_gb = v.min(1024) as u32;
        }
        if let Some(v) = int("cook.verify_sample_pct") {
            out.verify_sample_pct = v.min(100) as u32;
        }
        if let Some(execution) = values.get("cook.execution").and_then(|v| match v {
            SettingValue::Text(text) => CookExecution::parse(text),
            _ => None,
        }) {
            out.execution = execution;
        }
        if let Some(color_images) = values.get("cook.color_images").and_then(|v| match v {
            SettingValue::Text(text) => ColorImages::parse(text),
            _ => None,
        }) {
            out.color_images = color_images;
        }
        if let Some(quality) = values.get("cook.bc7_quality").and_then(|v| match v {
            SettingValue::Text(text) => Bc7Quality::parse(text),
            _ => None,
        }) {
            out.bc7_quality = quality;
        }
        if let Some(v) = int("cook.vt_fallback_px") {
            out.vt_fallback_px = v.clamp(16, 4096) as u32;
        }
        if let Some(v) = int("cook.web_range_chunk_kb") {
            // A chunk is whole 4 KiB units, from one largest block (64 KiB) to 64 MiB.
            out.web_range_chunk_kb = (v.clamp(64, 65536) as u32) / 4 * 4;
        }
        if let Some(v) = int("cook.stream_tail_px") {
            out.stream_tail_px = v.min(4096) as u32;
        }
        if let Some(SettingValue::Text(paths)) = values.get("cook.start_content") {
            let paths: BTreeSet<String> = paths
                .split(',')
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_string)
                .collect();
            out.start_content = paths.into_iter().collect();
        }
        if let Some(SettingValue::Text(url)) = values.get("ddc.shared_url") {
            out.ddc_shared_url = url.trim().to_string();
        }
        if let Some(SettingValue::Bool(write)) = values.get("ddc.shared_write") {
            out.ddc_shared_write = *write;
        }
        if let Some(v) = int("ddc.shared_timeout_ms") {
            out.ddc_shared_timeout_ms = v.clamp(100, 600_000);
        }
        if let Some(v) = int("ddc.shared_connections") {
            out.ddc_shared_connections = v.clamp(1, 64) as u32;
        }
        if let Some(v) = int("ddc.shared_write_queue_mb") {
            out.ddc_shared_write_queue_mb = v.min(65_536);
        }
        if let Some(v) = int("ddc.shared_max_age_days") {
            out.ddc_shared_max_age_days = v.clamp(1, 3650);
        }
        if let Some(v) = int("ddc.shared_max_gb") {
            out.ddc_shared_max_gb = v.min(1_048_576);
        }
        out
    }

    /// Reads `config/asset-pipeline.ron` under the project root; defaults when absent.
    pub fn load(project_root: &Path) -> Result<Self, AssetError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| AssetError::Ron(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AssetError::Ron(format!("{}: {e}", path.display()))),
        }
    }

    /// Worker threads for cook steps.
    pub fn workers(&self) -> usize {
        match self.local_parallelism {
            0 => std::thread::available_parallelism()
                .map(|n| n.get().saturating_sub(2))
                .unwrap_or(1)
                .max(1),
            n => n as usize,
        }
    }

    /// The cook's memory cap in bytes: `cook.max_memory_gb`, or half of this machine's RAM
    /// (16 GB when it cannot be read) when that is 0.
    pub fn memory_cap_bytes(&self) -> u64 {
        match self.max_memory_gb {
            0 => system_memory_bytes().unwrap_or(32 << 30) / 2,
            gb => (gb as u64) << 30,
        }
    }

    pub fn ddc_max_bytes(&self) -> u64 {
        self.ddc_local_max_gb.saturating_mul(1 << 30)
    }

    /// What a prune of the shared cache keeps (`ddc.shared_max_age_days`, `ddc.shared_max_gb`).
    pub fn ddc_retention(&self) -> crate::ddc::RetentionPolicy {
        crate::ddc::RetentionPolicy::from_settings(
            self.ddc_shared_max_age_days,
            self.ddc_shared_max_gb,
        )
    }
}

/// Total RAM from `/proc/meminfo`, where there is one.
fn system_memory_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_are_read() {
        let values = Values::from_ron(
            r#"{"cook.local_parallelism": 3, "cook.hot_reload_debounce_ms": 40, "ddc.local_max_gb": 2}"#,
        )
        .unwrap();
        let s = PipelineSettings::from_values(&values);
        assert_eq!(s.workers(), 3);
        assert_eq!(s.hot_reload_debounce_ms, 40);
        assert_eq!(s.ddc_max_bytes(), 2 << 30);
        assert!(PipelineSettings::default().workers() >= 1);
        let cook = Values::from_ron(
            r#"{"cook.max_memory_gb": 3, "cook.execution": "local", "cook.verify_sample_pct": 250}"#,
        )
        .unwrap();
        let s = PipelineSettings::from_values(&cook);
        assert_eq!(s.memory_cap_bytes(), 3 << 30);
        assert_eq!(s.execution, CookExecution::Local);
        assert_eq!(s.verify_sample_pct, 100);
        assert!(PipelineSettings::default().memory_cap_bytes() > 0);
        assert_eq!(s.ddc_shared_url, "");
        assert!(!s.ddc_shared_write);
        let shared =
            Values::from_ron(r#"{"ddc.shared_url": " /mnt/team/ddc ", "ddc.shared_write": true}"#)
                .unwrap();
        let s = PipelineSettings::from_values(&shared);
        assert_eq!(s.ddc_shared_url, "/mnt/team/ddc");
        assert!(s.ddc_shared_write);
        assert_eq!(
            (
                s.ddc_shared_timeout_ms,
                s.ddc_shared_connections,
                s.ddc_shared_write_queue_mb
            ),
            (5000, 8, 512)
        );
        let remote = Values::from_ron(
            r#"{"ddc.shared_timeout_ms": 5, "ddc.shared_connections": 500, "ddc.shared_write_queue_mb": 0}"#,
        )
        .unwrap();
        let s = PipelineSettings::from_values(&remote);
        assert_eq!(
            (
                s.ddc_shared_timeout_ms,
                s.ddc_shared_connections,
                s.ddc_shared_write_queue_mb
            ),
            (100, 64, 0)
        );
        assert_eq!((s.ddc_shared_max_age_days, s.ddc_shared_max_gb), (30, 0));
        assert_eq!(s.ddc_retention().max_bytes, None);
        let retention =
            Values::from_ron(r#"{"ddc.shared_max_age_days": 0, "ddc.shared_max_gb": 3}"#).unwrap();
        let s = PipelineSettings::from_values(&retention);
        assert_eq!((s.ddc_shared_max_age_days, s.ddc_shared_max_gb), (1, 3));
        assert_eq!(s.ddc_retention().max_bytes, Some(3 << 30));
    }
}
