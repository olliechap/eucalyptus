//! The `nav.*` settings navigation reads, from a game's resolved values
//! (`docs/game-engine/modules/game-ai/navigation.settings.ron`).

use euc_reflect::settings::{SettingValue, Values};

use crate::{HierarchyConfig, NavDebugFlags};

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
    /// `nav.flowfield_min_agents`: crowd agents sharing a goal from which one flow field serves
    /// them all.
    pub flowfield_min_agents: u32,
    /// `nav.flowfield_nodes_per_tick`: steps a crowd's flow field searches take
    /// per tick.
    pub flowfield_nodes_per_tick: u32,
    /// `nav.flowfield_max_cost_m`: the path cost a crowd's flow fields reach out to.
    pub flowfield_max_cost_m: f32,
    /// `nav.flight_nodes_per_tick`: steps the searches of a crowd of flyers take per tick.
    pub flight_nodes_per_tick: u32,
    /// `nav.flight_voxel_size_m`: voxel size of baked flight volumes.
    pub flight_voxel_size_m: f32,
    /// `nav.orca_max_neighbours`: neighbours each agent avoids at full crowd LOD.
    pub orca_max_neighbours: u32,
    /// `nav.crowd_lod_distances.lod0` to `lod2`: the farthest an agent may be from the
    /// nearest viewer and still get full avoidance, reduced avoidance, and separation.
    pub crowd_lod_distances_m: [f32; 3],
    /// `nav.rebuild_budget_ms`: tile rebuild time per tick, spent against a fixed cost per tile.
    pub rebuild_budget_ms: f32,
    /// `nav.hierarchy_level2_min_m` and `nav.hierarchy_window_tiles`: how hierarchical path
    /// queries choose their level and refine (NAV-08).
    pub hierarchy: HierarchyConfig,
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
            flowfield_min_agents: 32,
            flowfield_nodes_per_tick: 2048,
            flowfield_max_cost_m: 300.0,
            flight_nodes_per_tick: 2048,
            flight_voxel_size_m: 0.5,
            orca_max_neighbours: 10,
            crowd_lod_distances_m: [40.0, 120.0, 300.0],
            rebuild_budget_ms: 2.0,
            hierarchy: HierarchyConfig::default(),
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
        if let Some(v) = num("nav.flowfield_min_agents", 2.0, 1024.0) {
            out.flowfield_min_agents = v as u32;
        }
        if let Some(v) = num("nav.flowfield_nodes_per_tick", 64.0, 65536.0) {
            out.flowfield_nodes_per_tick = v as u32;
        }
        if let Some(v) = num("nav.flowfield_max_cost_m", 16.0, 4096.0) {
            out.flowfield_max_cost_m = v as f32;
        }
        if let Some(v) = num("nav.flight_nodes_per_tick", 64.0, 65536.0) {
            out.flight_nodes_per_tick = v as u32;
        }
        if let Some(v) = num("nav.flight_voxel_size_m", 0.1, 4.0) {
            out.flight_voxel_size_m = v as f32;
        }
        if let Some(v) = num("nav.rebuild_budget_ms", 0.1, 10.0) {
            out.rebuild_budget_ms = v as f32;
        }
        if let Some(v) = num("nav.hierarchy_level2_min_m", 64.0, 8192.0) {
            out.hierarchy.level2_min_m = v as f32;
        }
        if let Some(v) = num("nav.hierarchy_window_tiles", 1.0, 32.0) {
            out.hierarchy.window_tiles = v as u32;
        }
        if let Some(v) = num("nav.orca_max_neighbours", 1.0, 32.0) {
            out.orca_max_neighbours = v as u32;
        }
        for (i, (key, hi)) in [
            ("nav.crowd_lod_distances.lod0", 1000.0),
            ("nav.crowd_lod_distances.lod1", 2000.0),
            ("nav.crowd_lod_distances.lod2", 5000.0),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(v) = num(key, 5.0, hi) {
                out.crowd_lod_distances_m[i] = v as f32;
            }
        }
        // Each band reaches at least as far as the one inside it.
        let l = &mut out.crowd_lod_distances_m;
        l[1] = l[1].max(l[0]);
        l[2] = l[2].max(l[1]);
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

/// The lane graph's settings (NAV-06): routing costs, the lane cook, and the pure-pursuit
/// follower.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneSettings {
    /// `nav.lane_lookahead_s`: the follower looks this many seconds of travel ahead.
    pub lookahead_s: f32,
    /// `nav.lane_lookahead_min_m`: and never less than this.
    pub lookahead_min_m: f32,
    /// `nav.lane_junction_penalty_s`: seconds a route pays for each junction it crosses.
    pub junction_penalty_s: f32,
    /// `nav.lane_change_length_m`: distance a lane change blends over.
    pub change_length_m: f32,
    /// `nav.lane_change_penalty_s`: seconds a route pays for each lane change.
    pub change_penalty_s: f32,
    /// `nav.lane_stop_decel_mps2`: the deceleration the advised speed plans for.
    pub stop_decel_mps2: f32,
    /// `nav.lane_lateral_accel_mps2`: the sideways acceleration the advised speed allows on
    /// curves.
    pub lateral_accel_mps2: f32,
    /// `nav.lane_connector_step_m`: the cook samples junction curves this often.
    pub connector_step_m: f32,
    /// `nav.lane_u_turns`: the cook joins an arm's incoming lanes to its own outgoing lanes.
    pub u_turns: bool,
}

impl Default for LaneSettings {
    fn default() -> Self {
        Self {
            lookahead_s: 0.8,
            lookahead_min_m: 4.0,
            junction_penalty_s: 2.0,
            change_length_m: 20.0,
            change_penalty_s: 1.0,
            stop_decel_mps2: 3.0,
            lateral_accel_mps2: 3.0,
            connector_step_m: 1.0,
            u_turns: false,
        }
    }
}

impl LaneSettings {
    /// Reads the settings from resolved values, keeping each default where a value is missing
    /// or out of its declared range.
    pub fn from_values(values: &Values) -> Self {
        let num = |key: &str, lo: f64, hi: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite() && *v >= lo && *v <= hi)
                .map(|v| v as f32)
        };
        let mut out = Self::default();
        for (key, lo, hi, slot) in [
            ("nav.lane_lookahead_s", 0.1, 5.0, &mut out.lookahead_s),
            (
                "nav.lane_lookahead_min_m",
                0.5,
                50.0,
                &mut out.lookahead_min_m,
            ),
            (
                "nav.lane_junction_penalty_s",
                0.0,
                60.0,
                &mut out.junction_penalty_s,
            ),
            (
                "nav.lane_change_length_m",
                5.0,
                200.0,
                &mut out.change_length_m,
            ),
            (
                "nav.lane_change_penalty_s",
                0.0,
                60.0,
                &mut out.change_penalty_s,
            ),
            (
                "nav.lane_stop_decel_mps2",
                0.5,
                10.0,
                &mut out.stop_decel_mps2,
            ),
            (
                "nav.lane_lateral_accel_mps2",
                0.5,
                10.0,
                &mut out.lateral_accel_mps2,
            ),
            (
                "nav.lane_connector_step_m",
                0.25,
                10.0,
                &mut out.connector_step_m,
            ),
        ] {
            if let Some(v) = num(key, lo, hi) {
                *slot = v;
            }
        }
        if let Some(v) = values
            .get("nav.lane_u_turns")
            .and_then(SettingValue::as_bool)
        {
            out.u_turns = v;
        }
        out
    }
}

#[cfg(test)]
mod lane_settings_tests {
    use super::*;

    #[test]
    fn lane_settings_read_their_keys_and_keep_defaults_out_of_range() {
        let mut values = Values::default();
        values.set("nav.lane_lookahead_s", SettingValue::Float(1.2));
        values.set("nav.lane_change_length_m", SettingValue::Float(1.0));
        values.set("nav.lane_u_turns", SettingValue::Bool(true));
        let s = LaneSettings::from_values(&values);
        assert_eq!(s.lookahead_s, 1.2);
        assert_eq!(s.change_length_m, 20.0);
        assert!(s.u_turns);
        assert_eq!(
            LaneSettings::from_values(&Values::default()),
            LaneSettings::default()
        );
    }
}
