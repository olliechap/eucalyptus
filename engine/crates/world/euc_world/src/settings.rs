//! The partition's settings, read from a game's resolved values (WPART-14).
//!
//! These are the `world.*` keys the runtime reads. Grid settings (`world.leaf_size_m` and the
//! rest) are fixed when a world is cooked and come from the manifest, not from here.

use euc_memory::CellArenaConfig;
use euc_reflect::settings::Resolved;

use crate::{
    HlodConfig, InteriorConfig, OriginConfig, PartitionRole, PlannerConfig, StreamConfig,
    WorldError,
};

/// Load radius of each of the first four levels, in metres.
pub const LOAD_RADIUS_SETTINGS: [&str; 4] = [
    "world.load_radius_l0_m",
    "world.load_radius_l1_m",
    "world.load_radius_l2_m",
    "world.load_radius_l3_m",
];
pub const LOOKAHEAD_SETTING: &str = "world.lookahead_s";
pub const STREAM_INFLIGHT_SETTING: &str = "world.stream_inflight_mb";
pub const MAX_RESIDENT_CELLS_SETTING: &str = "world.max_resident_cells";
pub const ACTIVATE_SLICE_SETTING: &str = "world.activate_slice_entities";
pub const HLOD_HYSTERESIS_SETTING: &str = "world.hlod_hysteresis";
pub const REBASE_DISTANCE_SETTING: &str = "world.rebase_distance_m";
/// The interior radii (WPART-15).
pub const INTERIOR_STREAM_RADIUS_SETTING: &str = "world.interior_stream_radius_m";
pub const INTERIOR_ACTIVATE_RADIUS_SETTING: &str = "world.interior_activate_radius_m";
/// How far from a source its view through portals may start (WPART-40).
pub const PORTAL_VIEW_MARGIN_SETTING: &str = "world.portal_view_margin_m";
/// Memory's keys for the cell arenas the partition keeps (WPART-22).
pub use euc_memory::{
    CELL_ARENA_COMMIT_SETTING, CELL_ARENA_RESERVE_SETTING, WEB_CELL_ARENA_RESERVE_SETTING,
};

/// Everything a [`crate::WorldPartition`] is configured with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PartitionSettings {
    pub role: PartitionRole,
    pub planner: PlannerConfig,
    pub stream: StreamConfig,
    pub hlod: HlodConfig,
    pub origin: OriginConfig,
    /// How each cell's arena is made: `MemTag::World`, with memory's
    /// `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb` (WPART-22), capped in a browser
    /// build by `mem.web_cell_arena_reserve_mb` (WPART-34).
    pub cell_arenas: CellArenaConfig,
    /// The interior stream and activate radii (WPART-15) and the view margin (WPART-40).
    pub interiors: InteriorConfig,
}

impl PartitionSettings {
    /// The defaults for a process of `role`. A server looks ahead one second, keeps no
    /// proxies and never moves its origin.
    pub fn defaults(role: PartitionRole) -> Self {
        let mut planner = PlannerConfig::default();
        let mut hlod = HlodConfig::default();
        if role == PartitionRole::Server {
            planner.lookahead_s = planner.lookahead_s.min(1.0);
            planner.air_lookahead_s = planner.air_lookahead_s.min(1.0);
            hlod.radius_m = [-1.0; 16];
        }
        Self {
            role,
            planner,
            stream: StreamConfig::default(),
            hlod,
            origin: OriginConfig {
                role,
                ..OriginConfig::default()
            },
            cell_arenas: CellArenaConfig::default(),
            interiors: InteriorConfig::default(),
        }
    }

    /// The settings for a process of `role` running at `tick_hz`, from a game's resolved
    /// values. A key the game does not set keeps its default; a value that is not a usable
    /// number is an error that names the key.
    pub fn from_settings(
        values: &Resolved,
        role: PartitionRole,
        tick_hz: u32,
    ) -> Result<Self, WorldError> {
        let mut settings = Self::defaults(role);
        settings.planner.tick_hz = tick_hz.max(1);
        let number = |key: &'static str, min: f64, max: f64| -> Result<Option<f64>, WorldError> {
            match values.get(key) {
                None => Ok(None),
                Some(value) => match value.as_f64() {
                    Some(n) if n.is_finite() && n >= min && n <= max => Ok(Some(n)),
                    _ => Err(WorldError::BadSetting {
                        key,
                        value: value.to_json().to_string(),
                    }),
                },
            }
        };
        for (level, key) in LOAD_RADIUS_SETTINGS.into_iter().enumerate() {
            if let Some(radius) = number(key, 0.0, 1.0e6)? {
                settings.planner.load_radius_m[level] = radius as f32;
            }
        }
        if let Some(seconds) = number(LOOKAHEAD_SETTING, 0.0, 60.0)? {
            // Aircraft look twice as far, as the defaults do. A server keeps its one second.
            let cap = if role == PartitionRole::Server {
                1.0
            } else {
                f64::MAX
            };
            settings.planner.lookahead_s = seconds.min(cap) as f32;
            settings.planner.air_lookahead_s = (seconds * 2.0).min(cap) as f32;
        }
        if let Some(megabytes) = number(STREAM_INFLIGHT_SETTING, 1.0, 1.0e9)? {
            settings.planner.stream_inflight_bytes = (megabytes * 1024.0 * 1024.0) as u64;
        }
        if let Some(cells) = number(MAX_RESIDENT_CELLS_SETTING, 1.0, f64::from(u32::MAX))? {
            settings.planner.max_resident_cells = cells as u32;
        }
        if let Some(entities) = number(ACTIVATE_SLICE_SETTING, 1.0, f64::from(u32::MAX))? {
            settings.stream.activate_slice_entities = entities as u32;
        }
        if let Some(share) = number(HLOD_HYSTERESIS_SETTING, 0.0, 1.0)? {
            settings.hlod.hysteresis = share as f32;
        }
        if let Some(megabytes) = number(CELL_ARENA_RESERVE_SETTING, 1.0, 4096.0)? {
            settings.cell_arenas.reserve_bytes = (megabytes as usize) << 20;
        }
        if let Some(kilobytes) = number(CELL_ARENA_COMMIT_SETTING, 0.0, 16384.0)? {
            settings.cell_arenas.commit_step_bytes = (kilobytes as usize) << 10;
        }
        if let Some(megabytes) = number(WEB_CELL_ARENA_RESERVE_SETTING, 1.0, 1024.0)? {
            settings.cell_arenas.web_reserve_bytes = (megabytes as usize) << 20;
        }
        if let Some(metres) = number(REBASE_DISTANCE_SETTING, 2.0, 1.0e9)? {
            settings.origin = OriginConfig::for_rebase_distance(metres, role);
            settings.origin.validate()?;
        }
        if let Some(metres) = number(INTERIOR_STREAM_RADIUS_SETTING, 5.0, 200.0)? {
            settings.interiors.stream_radius_m = metres;
        }
        if let Some(metres) = number(INTERIOR_ACTIVATE_RADIUS_SETTING, 2.0, 100.0)? {
            settings.interiors.activate_radius_m = metres;
        }
        if let Some(metres) = number(PORTAL_VIEW_MARGIN_SETTING, 0.0, 20.0)? {
            settings.interiors.view_margin_m = metres;
        }
        // An interior is live within the activate radius, so it must be loaded there too.
        if settings.interiors.activate_radius_m > settings.interiors.stream_radius_m {
            return Err(WorldError::BadSetting {
                key: INTERIOR_ACTIVATE_RADIUS_SETTING,
                value: format!(
                    "{} (above {INTERIOR_STREAM_RADIUS_SETTING}, {})",
                    settings.interiors.activate_radius_m, settings.interiors.stream_radius_m
                ),
            });
        }
        Ok(settings)
    }
}
