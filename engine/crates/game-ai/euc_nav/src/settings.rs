//! The `nav.*` settings navigation reads, from a game's resolved values
//! (`docs/game-engine/modules/game-ai/navigation.settings.ron`).

use euc_reflect::settings::{SettingValue, Values};

use crate::NavDebugFlags;

/// How a tile's walkable area is split into regions before contours are traced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RegionPartition {
    /// Distance field and watershed flooding: tidy regions for open areas; the cook default.
    Watershed,
    /// Row sweeps: faster, used for tiles rebuilt at runtime.
    #[default]
    Monotone,
}

/// Navigation's settings, with the spec's defaults for anything not saved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavSettings {
    /// `nav.tile_size_m`: width of a tile.
    pub tile_size_m: f32,
    /// `nav.voxel_size_m`: horizontal voxel size for bakes.
    pub voxel_size_m: f32,
    /// `nav.runtime_partition`: region partitioning for runtime rebuilds.
    pub runtime_partition: RegionPartition,
    /// `nav.query_budget_ms`: path query time per tick.
    pub query_budget_ms: f32,
    /// `nav.slice_max_nodes`: A* expansions per slice.
    pub slice_max_nodes: u32,
    /// `nav.orca_max_neighbours`: neighbours each agent avoids at full crowd LOD.
    pub orca_max_neighbours: u32,
    /// `nav.debug_draw.*`: debug overlays.
    pub debug: NavDebugFlags,
}

impl Default for NavSettings {
    fn default() -> Self {
        Self {
            tile_size_m: 32.0,
            voxel_size_m: 0.15,
            runtime_partition: RegionPartition::Monotone,
            query_budget_ms: 0.8,
            slice_max_nodes: 512,
            orca_max_neighbours: 10,
            debug: NavDebugFlags::default(),
        }
    }
}

impl NavSettings {
    /// Reads the settings from resolved values, keeping each default where a value is missing
    /// or out of its declared range.
    pub fn from_values(values: &Values) -> Self {
        let num = |key: &str, lo: f64, hi: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite() && *v >= lo && *v <= hi)
        };
        let flag = |key: &str| values.get(key).and_then(SettingValue::as_bool);
        let mut out = Self::default();
        if let Some(v) = num("nav.tile_size_m", 8.0, 128.0) {
            out.tile_size_m = v as f32;
        }
        if let Some(v) = num("nav.voxel_size_m", 0.05, 1.0) {
            out.voxel_size_m = v as f32;
        }
        match values
            .get("nav.runtime_partition")
            .and_then(SettingValue::as_str)
        {
            Some("watershed") => out.runtime_partition = RegionPartition::Watershed,
            Some("monotone") => out.runtime_partition = RegionPartition::Monotone,
            _ => {}
        }
        if let Some(v) = num("nav.query_budget_ms", 0.1, 5.0) {
            out.query_budget_ms = v as f32;
        }
        if let Some(v) = num("nav.slice_max_nodes", 32.0, 8192.0) {
            out.slice_max_nodes = v as u32;
        }
        if let Some(v) = num("nav.orca_max_neighbours", 1.0, 32.0) {
            out.orca_max_neighbours = v as u32;
        }
        let d = &mut out.debug;
        for (key, slot) in [
            ("nav.debug_draw.navmesh", &mut d.navmesh),
            ("nav.debug_draw.tiles", &mut d.tiles),
            ("nav.debug_draw.areas", &mut d.areas),
            ("nav.debug_draw.links", &mut d.links),
            ("nav.debug_draw.corridors", &mut d.corridors),
            ("nav.debug_draw.avoidance", &mut d.avoidance),
            ("nav.debug_draw.heatmap", &mut d.heatmap),
        ] {
            if let Some(v) = flag(key) {
                *slot = v;
            }
        }
        out
    }
}
