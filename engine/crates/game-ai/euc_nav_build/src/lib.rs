//! Navmesh generation for `euc_nav`, Recast-class: rasterise collision triangles into a span
//! heightfield per tile (plus a border), filter by slope, step and clearance, erode by the
//! agent radius, mark areas, partition into regions (watershed or monotone), trace and
//! simplify contours, triangulate and merge into convex polygons of up to six vertices, add a
//! detail mesh for surface heights, and find drops, jumps, mantles and climbs for off-mesh
//! links.
//!
//! [`TileCache`] keeps each tile's compact heightfield so obstacles (doors, barricades,
//! parked vehicles) carve tiles at runtime without voxelising again.
//!
//! [`bake_flight`] makes the space flying agents move in from the same triangles.
//!
//! Bakes are deterministic: no hash-map iteration decides output order, and the same input
//! gives the same tile bytes.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod cache;
mod contour;
mod detail;
mod flight;
mod heightgrid;
mod ladders;
mod lanes;
mod links;
#[cfg(feature = "physics")]
mod physics;
mod polymesh;
mod raster;
mod region;
mod source;
pub mod test_maps;

use euc_math::{Vec3, WorldPos};
use euc_nav::{
    AgentProfile, AreaId, DetailMesh, NavError, NavLink, NavPoly, NavSettings, NavTile, NavTileKey,
    RegionPartition, TileParts, MAX_VERTS_PER_POLY,
};

#[cfg(feature = "tools")]
pub use agent_surface::NavSurface;
pub use cache::{AreaMarkId, ObstacleId, RebuildBudget, TileCache, TILE_REBUILD_COST_MS};
pub use flight::{bake_flight, FlightBuildConfig};
pub use heightgrid::HeightGrid;
pub use lanes::{
    cook_lane_cell, cook_lane_chunks, crossing_connectors, ConnectorCrossing, JunctionArmInput,
    JunctionInput, LaneCellInput, LaneRunInput, LaneTravel,
};
#[cfg(feature = "physics")]
pub use physics::PhysicsSource;
pub use source::NavGeometrySource;

/// Bake parameters that are not part of the agent.
#[derive(Clone, Debug, PartialEq)]
pub struct NavBuildConfig {
    /// Horizontal voxel size in metres (`nav.voxel_size_m`).
    pub voxel_size_m: f32,
    /// Vertical voxel size in metres.
    pub voxel_height_m: f32,
    /// Width of a tile in metres (`nav.tile_size_m`).
    pub tile_size_m: f32,
    /// Partitioning for cooked tiles.
    pub partition: RegionPartition,
    /// Partitioning for tiles the tile cache rebuilds (`nav.runtime_partition`).
    pub runtime_partition: RegionPartition,
    /// Islands of regions smaller than this many cells are dropped.
    pub min_region_area: u32,
    /// Regions smaller than this many cells merge into a neighbour.
    pub merge_region_area: u32,
    /// Most a simplified wall may stray from the traced one, in cells.
    pub max_edge_error: f32,
    /// Longest wall edge, in metres.
    pub max_edge_len_m: f32,
    /// Spacing of detail height samples, in metres.
    pub detail_sample_dist_m: f32,
    /// Height error the detail mesh allows, in metres.
    pub detail_max_error_m: f32,
    pub auto_links: AutoLinkConfig,
}

impl Default for NavBuildConfig {
    fn default() -> Self {
        Self {
            voxel_size_m: 0.15,
            voxel_height_m: 0.1,
            tile_size_m: 32.0,
            partition: RegionPartition::Watershed,
            runtime_partition: RegionPartition::Monotone,
            min_region_area: 8,
            merge_region_area: 20,
            max_edge_error: 1.3,
            max_edge_len_m: 12.0,
            detail_sample_dist_m: 0.9,
            detail_max_error_m: 0.1,
            auto_links: AutoLinkConfig::default(),
        }
    }
}

impl NavBuildConfig {
    /// The defaults with navigation's settings applied: tile size, voxel size and runtime
    /// partitioning.
    pub fn from_settings(settings: &NavSettings) -> Self {
        Self {
            voxel_size_m: settings.voxel_size_m,
            tile_size_m: settings.tile_size_m,
            runtime_partition: settings.runtime_partition,
            ..Self::default()
        }
    }

    /// How far past a tile's edges a bake for `profile` reads geometry, in metres: what a
    /// streamed cell's input needs beyond the cell.
    pub fn border_m(&self, profile: &AgentProfile) -> f32 {
        border(profile, self, self.voxel_size_m) as f32 * self.voxel_size_m
    }

    fn validate(&self) -> Result<(), NavError> {
        let pos = |v: f32| v.is_finite() && v > 0.0;
        if !(pos(self.voxel_size_m) && pos(self.voxel_height_m) && pos(self.tile_size_m)) {
            return Err(NavError::BadConfig(
                "voxel and tile sizes must be positive".into(),
            ));
        }
        let cells = self.tile_size_m / self.voxel_size_m;
        if !(2.0..=4096.0).contains(&cells) {
            return Err(NavError::BadConfig(format!(
                "a tile of {} m is {cells:.0} voxels across; keep it between 2 and 4096",
                self.tile_size_m
            )));
        }
        if !(self.max_edge_error.is_finite() && self.max_edge_error >= 0.0) {
            return Err(NavError::BadConfig(
                "max_edge_error must be 0 or more".into(),
            ));
        }
        let l = &self.auto_links;
        if l.climbs && !(pos(l.max_climb_m) && pos(l.spacing_m)) {
            return Err(NavError::BadConfig(
                "max_climb_m and spacing_m must be positive".into(),
            ));
        }
        Ok(())
    }
}

/// The automatic link pass: drops off ledges, jumps over gaps, mantles up onto ledges and climbs
/// over walls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoLinkConfig {
    pub drops: bool,
    pub jumps: bool,
    pub mantles: bool,
    /// Climbs up walls that have somewhere to stand behind them: a ledge or a roof, with a
    /// parapet or without, or the ground past a fence. A mantle is made instead where one will
    /// do. An agent whose filter leaves [`euc_nav::NavLinkKind::Climb`] out does not take them.
    pub climbs: bool,
    /// Highest drop, in metres (the spec's 4 m).
    pub max_drop_m: f32,
    /// Highest ledge an agent mantles onto, in metres above its feet.
    pub max_mantle_m: f32,
    /// Highest climb, in metres from the lower side to the highest point it passes over.
    pub max_climb_m: f32,
    /// Widest gap, in metres (the spec's 2 m).
    pub max_jump_gap_m: f32,
    /// Spacing of links along one ledge.
    pub spacing_m: f32,
}

impl AutoLinkConfig {
    /// True when any automatic link is on.
    pub fn any(&self) -> bool {
        self.drops || self.jumps || self.mantles || self.climbs
    }
}

impl Default for AutoLinkConfig {
    fn default() -> Self {
        Self {
            drops: false,
            jumps: false,
            mantles: false,
            climbs: false,
            max_drop_m: 4.0,
            max_mantle_m: 2.0,
            max_climb_m: 6.0,
            max_jump_gap_m: 2.0,
            spacing_m: 2.0,
        }
    }
}

/// Triangle soup in level-local metres, from collision geometry, never render meshes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavGeometry {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// Area per triangle; all walkable ground when empty.
    pub areas: Vec<AreaId>,
}

impl NavGeometry {
    /// Appends a quad as two triangles.
    pub fn add_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        self.add_quad_area(a, b, c, d, AreaId::WALKABLE);
    }

    /// Appends a quad of `area` as two triangles.
    pub fn add_quad_area(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, area: AreaId) {
        if self.areas.len() < self.triangles.len() {
            self.areas.resize(self.triangles.len(), AreaId::WALKABLE);
        }
        let base = self.vertices.len() as u32;
        self.vertices.extend([a, b, c, d]);
        self.triangles.push([base, base + 1, base + 2]);
        self.triangles.push([base, base + 2, base + 3]);
        self.areas.extend([area, area]);
    }

    /// Appends a flat floor from `(x0, z0)` to `(x1, z1)` at height `y`.
    pub fn add_floor(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y: f32) {
        self.add_quad(
            Vec3::new(x0, y, z0),
            Vec3::new(x0, y, z1),
            Vec3::new(x1, y, z1),
            Vec3::new(x1, y, z0),
        );
    }

    /// Appends the six faces of an axis-aligned box.
    pub fn add_box(&mut self, min: Vec3, max: Vec3) {
        let p = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { max.x } else { min.x },
                if y { max.y } else { min.y },
                if z { max.z } else { min.z },
            )
        };
        let (f, t) = (false, true);
        self.add_quad(p(f, t, f), p(f, t, t), p(t, t, t), p(t, t, f));
        self.add_quad(p(f, f, f), p(t, f, f), p(t, f, t), p(f, f, t));
        self.add_quad(p(f, f, f), p(f, f, t), p(f, t, t), p(f, t, f));
        self.add_quad(p(t, f, f), p(t, t, f), p(t, t, t), p(t, f, t));
        self.add_quad(p(f, f, f), p(f, t, f), p(t, t, f), p(t, f, f));
        self.add_quad(p(f, f, t), p(t, f, t), p(t, t, t), p(f, t, t));
    }

    fn area_of(&self, tri: usize) -> AreaId {
        self.areas.get(tri).copied().unwrap_or(AreaId::WALKABLE)
    }
}

/// A box marking an area on the walkable surface; [`AreaId::NULL`] cuts it out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaVolume {
    pub min: Vec3,
    pub max: Vec3,
    pub area: AreaId,
}

/// What stands on the ground and is not ground, carved out of the tiles in level-local metres: by a
/// bake ([`NavInput::obstacles`]), and while the game runs by the [`TileCache`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Obstacle {
    /// Standing on `center` (its base), `height` tall.
    Cylinder {
        center: Vec3,
        radius: f32,
        height: f32,
    },
    Box {
        min: Vec3,
        max: Vec3,
    },
    /// A box turned about up. `center` is the middle of its base. Its own x axis points along
    /// `(cos yaw, 0, -sin yaw)`, so a yaw of 0 is along the axes.
    Turned {
        center: Vec3,
        half_x: f32,
        half_z: f32,
        yaw_rad: f32,
        height: f32,
    },
}

impl Obstacle {
    /// Why nothing can be carved with it, if nothing can.
    fn problem(&self) -> Option<&'static str> {
        let finite = |v: &Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let size = |v: f32| v.is_finite() && v >= 0.0;
        let good = match self {
            Obstacle::Cylinder {
                center,
                radius,
                height,
            } => finite(center) && size(*radius) && size(*height),
            Obstacle::Box { min, max } => {
                let across = *max - *min;
                finite(min) && finite(max) && size(across.x) && size(across.y) && size(across.z)
            }
            Obstacle::Turned {
                center,
                half_x,
                half_z,
                yaw_rad,
                height,
            } => {
                finite(center)
                    && size(*half_x)
                    && size(*half_z)
                    && yaw_rad.is_finite()
                    && size(*height)
            }
        };
        (!good).then_some("every number is finite, and no size is below 0")
    }

    /// Its base and its top.
    fn upright(&self) -> (f32, f32) {
        match *self {
            Obstacle::Cylinder { center, height, .. } | Obstacle::Turned { center, height, .. } => {
                (center.y, center.y + height)
            }
            Obstacle::Box { min, max } => (min.y, max.y),
        }
    }

    /// Its extent on x and z.
    fn extent(&self) -> ((f32, f32), (f32, f32)) {
        let around = |c: Vec3, x: f32, z: f32| ((c.x - x, c.z - z), (c.x + x, c.z + z));
        match *self {
            Obstacle::Cylinder { center, radius, .. } => around(center, radius, radius),
            Obstacle::Box { min, max } => ((min.x, min.z), (max.x, max.z)),
            Obstacle::Turned {
                center,
                half_x,
                half_z,
                yaw_rad,
                ..
            } => {
                let (s, c) = (euc_math::det::sin(yaw_rad), euc_math::det::cos(yaw_rad));
                let (s, c) = (s.abs(), c.abs());
                around(center, half_x * c + half_z * s, half_x * s + half_z * c)
            }
        }
    }
}

/// Refuses obstacles that cannot be, by their place in the input.
pub(crate) fn check_obstacles(obstacles: &[Obstacle]) -> Result<(), NavError> {
    for (i, o) in obstacles.iter().enumerate() {
        if let Some(why) = o.problem() {
            return Err(NavError::BadGeometry(format!("obstacle {i}: {why}")));
        }
    }
    Ok(())
}

/// Everything a level bakes from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavInput {
    pub geometry: NavGeometry,
    pub volumes: Vec<AreaVolume>,
    /// Authored links in world positions; each goes into the tile holding its start.
    pub links: Vec<NavLink>,
    /// Ladders, which the bake turns into ladder links between the floors they join.
    pub ladders: Vec<NavLadder>,
    /// What stands on the ground and is not ground: trees, rocks, posts. The bake cuts them out,
    /// grown by the agent's radius, and no automatic link crosses them. Unlike triangles, one
    /// that falls gives its ground back ([`TileCache::baked_obstacle`]).
    pub obstacles: Vec<Obstacle>,
}

/// A ladder's bounds in level-local metres: thin along the axis it is climbed from, its foot at
/// `min.y` and its top at `max.y`. The bake finds the floor at its foot on one side and the
/// ledge at its top on the other and joins them with a two-way [`euc_nav::NavLinkKind::Ladder`] link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavLadder {
    pub min: Vec3,
    pub max: Vec3,
}

/// Counts from a bake.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BakeStats {
    pub tiles: usize,
    pub polys: usize,
    pub verts: usize,
    pub detail_tris: usize,
    pub regions: usize,
    /// Regions split again because they had holes.
    pub split_regions: usize,
    /// Contours that could not be triangulated.
    pub dropped_contours: usize,
    pub auto_links: usize,
}

impl BakeStats {
    fn add(&mut self, o: &BakeStats) {
        self.tiles += o.tiles;
        self.polys += o.polys;
        self.verts += o.verts;
        self.detail_tris += o.detail_tris;
        self.regions += o.regions;
        self.split_regions += o.split_regions;
        self.dropped_contours += o.dropped_contours;
        self.auto_links += o.auto_links;
    }
}

/// A baked level.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedLevel {
    pub tiles: Vec<NavTile>,
    pub stats: BakeStats,
}

impl BakedLevel {
    /// A navmesh holding every tile.
    pub fn into_mesh(self) -> Result<euc_nav::NavMesh, NavError> {
        let mut mesh = euc_nav::NavMesh::new();
        for t in self.tiles {
            mesh.add_tile(std::sync::Arc::new(t))?;
        }
        Ok(mesh)
    }
}

/// Checked triangles with their areas, and the level's height range.
pub(crate) struct Prepared {
    tris: Vec<([Vec3; 3], u8)>,
    lo: Vec3,
    hi: Vec3,
}

pub(crate) fn prepare(geometry: &NavGeometry) -> Result<Prepared, NavError> {
    let mut tris = Vec::with_capacity(geometry.triangles.len());
    for (i, t) in geometry.triangles.iter().enumerate() {
        let get = |k: u32| {
            geometry.vertices.get(k as usize).copied().ok_or_else(|| {
                NavError::BadGeometry(format!(
                    "index {k} past {} vertices",
                    geometry.vertices.len()
                ))
            })
        };
        let tri = [get(t[0])?, get(t[1])?, get(t[2])?];
        let area = geometry.area_of(i);
        if usize::from(area.0) >= AreaId::COUNT {
            return Err(NavError::BadGeometry(format!(
                "triangle {i} has area {}",
                area.0
            )));
        }
        if tri
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        {
            tris.push((tri, area.0));
        }
    }
    let first = tris.first().ok_or(NavError::EmptyGeometry)?.0[0];
    let (mut lo, mut hi) = (first, first);
    for (tri, _) in &tris {
        for v in tri {
            lo = Vec3::new(lo.x.min(v.x), lo.y.min(v.y), lo.z.min(v.z));
            hi = Vec3::new(hi.x.max(v.x), hi.y.max(v.y), hi.z.max(v.z));
        }
    }
    Ok(Prepared { tris, lo, hi })
}

impl Prepared {
    /// Tile coordinates covering the geometry.
    fn tile_range(&self, size: f32) -> (i32, i32, i32, i32) {
        let t = |v: f32| (v / size).floor() as i32;
        (
            t(self.lo.x),
            t(self.lo.z),
            t(self.hi.x - 1e-4),
            t(self.hi.z - 1e-4),
        )
    }
}

/// Cells kept round a tile: enough to erode by the agent's radius, and with climbs on, to see
/// past a wall on the tile's edge to where the agent stands behind it.
fn border(profile: &AgentProfile, config: &NavBuildConfig, cs: f32) -> i32 {
    let radius = (profile.radius_m / cs).ceil() as i32;
    let past_wall = if config.auto_links.climbs {
        ((profile.radius_m * 2.0 + links::LEDGE_REACH_M) / cs).ceil() as i32
    } else {
        0
    };
    radius + 3 + past_wall
}

struct Sizes {
    cs: f32,
    ch: f32,
    climb: i32,
    height: i32,
    radius: i32,
    inner: i32,
    border: i32,
}

fn sizes(profile: &AgentProfile, config: &NavBuildConfig) -> Sizes {
    let inner = (config.tile_size_m / config.voxel_size_m).round().max(2.0) as i32;
    let cs = config.tile_size_m / inner as f32;
    let ch = config.voxel_height_m;
    let radius = (profile.radius_m / cs).ceil() as i32;
    Sizes {
        cs,
        ch,
        climb: (profile.max_step_m / ch).floor() as i32,
        height: (profile.height_m / ch).ceil() as i32,
        radius,
        inner,
        border: border(profile, config, cs),
    }
}

/// Rasterises, filters, erodes and marks one tile; `None` when nothing in it is walkable.
pub(crate) fn voxelise(
    prep: &Prepared,
    volumes: &[AreaVolume],
    tx: i32,
    tz: i32,
    profile: &AgentProfile,
    config: &NavBuildConfig,
) -> Option<raster::Compact> {
    let s = sizes(profile, config);
    let w = s.inner + 2 * s.border;
    let y0 = (prep.lo.y / s.ch).floor() * s.ch - s.ch;
    let spec = raster::GridSpec {
        w,
        d: w,
        min: Vec3::new(
            tx as f32 * config.tile_size_m - s.border as f32 * s.cs,
            y0,
            tz as f32 * config.tile_size_m - s.border as f32 * s.cs,
        ),
        cs: s.cs,
        ch: s.ch,
        border: s.border,
        inner: s.inner,
    };
    let (gx1, gz1) = (spec.min.x + w as f32 * s.cs, spec.min.z + w as f32 * s.cs);
    let cos_slope = euc_math::det::cos(profile.max_slope_rad);
    let mut columns: Vec<Vec<raster::Span>> = vec![Vec::new(); (w * w) as usize];
    let mut any = false;
    for (tri, area) in &prep.tris {
        let lo_x = tri[0].x.min(tri[1].x).min(tri[2].x);
        let hi_x = tri[0].x.max(tri[1].x).max(tri[2].x);
        let lo_z = tri[0].z.min(tri[1].z).min(tri[2].z);
        let hi_z = tri[0].z.max(tri[1].z).max(tri[2].z);
        if hi_x < spec.min.x || lo_x > gx1 || hi_z < spec.min.z || lo_z > gz1 {
            continue;
        }
        any = true;
        raster::rasterise(tri, *area, &spec, s.climb, cos_slope, &mut columns);
    }
    if !any {
        return None;
    }
    raster::filter(&mut columns, s.climb, s.height);
    let mut grid = raster::compact(&columns, spec, s.climb, s.height);
    raster::erode(&mut grid, s.radius);
    raster::mark_volumes(&mut grid, volumes);
    grid.any_interior().then_some(grid)
}

/// Cuts `obstacles` out of a voxelised tile; `None` when nothing in it is walkable any more. With
/// `auto`, no automatic link crosses them.
pub(crate) fn cut_out(
    mut grid: raster::Compact,
    obstacles: &[Obstacle],
    profile: &AgentProfile,
    auto: bool,
) -> Option<raster::Compact> {
    if obstacles.is_empty() {
        return Some(grid);
    }
    for o in obstacles {
        raster::carve(&mut grid, o, profile.radius_m, profile.height_m);
        if auto {
            raster::wall_off(&mut grid, o);
        }
    }
    grid.any_interior().then_some(grid)
}

/// The tile's key and origin.
pub(crate) fn tile_place(
    origin: WorldPos,
    tx: i32,
    tz: i32,
    profile: &AgentProfile,
    config: &NavBuildConfig,
) -> (NavTileKey, WorldPos) {
    (
        NavTileKey {
            x: tx,
            z: tz,
            layer: profile.layer,
        },
        origin.offset(Vec3::new(
            tx as f32 * config.tile_size_m,
            0.0,
            tz as f32 * config.tile_size_m,
        )),
    )
}

/// Steps 4 to 9 of the pipeline on a (possibly carved) compact heightfield.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_tile(
    grid: &raster::Compact,
    key: NavTileKey,
    origin: WorldPos,
    profile: &AgentProfile,
    config: &NavBuildConfig,
    partition: RegionPartition,
    authored: &[NavLink],
    auto: bool,
) -> Result<(NavTile, Vec<NavLink>, BakeStats), NavError> {
    let mut stats = BakeStats {
        tiles: 1,
        ..BakeStats::default()
    };
    let mut reg = region::start(grid);
    let mut next = 1u16;
    match partition {
        RegionPartition::Watershed => region::watershed(grid, &mut reg, &mut next),
        RegionPartition::Monotone => {
            let snapshot = reg.clone();
            let group = |c: u32| {
                let cell = &grid.cells[c as usize];
                (grid.alive(c) && snapshot[c as usize] == 0 && grid.spec.interior(cell.x, cell.z))
                    .then_some(u32::from(cell.area))
            };
            region::monotone(grid, &mut reg, &group, &mut next);
        }
    }
    let count = region::merge_and_filter(
        grid,
        &mut reg,
        config.min_region_area,
        config.merge_region_area,
    );
    let (mut contours, loops) = contour::trace(grid, &reg);
    let bad: Vec<u16> = loops
        .iter()
        .filter(|&(_, &n)| n > 1)
        .map(|(&r, _)| r)
        .collect();
    let mut regions = usize::from(count);
    if !bad.is_empty() {
        stats.split_regions = bad.len();
        let snapshot = reg.clone();
        let group = |c: u32| {
            let r = snapshot[c as usize];
            bad.contains(&r).then_some(u32::from(r))
        };
        let mut next = count.saturating_add(1);
        region::monotone(grid, &mut reg, &group, &mut next);
        regions = usize::from(region::renumber(&mut reg));
        contours = contour::trace(grid, &reg).0;
    }
    stats.regions = regions;
    let max_len = (config.max_edge_len_m / grid.spec.cs).round() as i32;
    for c in &mut contours {
        contour::simplify(c, config.max_edge_error, max_len);
    }
    let pm = polymesh::build(&contours, &grid.spec);
    stats.dropped_contours = pm.dropped;
    if pm.polys.len() > usize::from(u16::MAX) || pm.verts.len() > usize::from(u16::MAX) {
        return Err(NavError::TooLarge(format!(
            "{} polygons in tile {key:?}; use smaller tiles",
            pm.polys.len()
        )));
    }
    let s = grid.spec;
    let local = |v: [i32; 3]| {
        [
            (v[0] - s.border) as f32 * s.cs,
            s.min.y + v[1] as f32 * s.ch,
            (v[2] - s.border) as f32 * s.cs,
        ]
    };
    let mut parts = TileParts {
        key: Some(key),
        origin,
        agent: profile.clone(),
        size_m: config.tile_size_m,
        verts: pm.verts.iter().map(|v| local(*v)).collect(),
        ..TileParts::default()
    };
    for (p, poly) in pm.polys.iter().enumerate() {
        let mut verts = [0u16; MAX_VERTS_PER_POLY];
        verts[..poly.len()].copy_from_slice(poly);
        parts.polys.push(NavPoly {
            verts,
            neis: pm.neis[p],
            vert_count: poly.len() as u8,
            area: AreaId(pm.areas[p]),
        });
        let pts: Vec<Vec3> = poly
            .iter()
            .map(|&i| {
                let v = parts.verts[usize::from(i)];
                Vec3::new(v[0], v[1], v[2])
            })
            .collect();
        let d = detail::build(
            grid,
            &pts,
            config.detail_sample_dist_m,
            config.detail_max_error_m,
        );
        parts.detail_meshes.push(DetailMesh {
            vert_base: parts.detail_verts.len() as u32,
            vert_count: d.verts.len() as u16,
            tri_base: parts.detail_tris.len() as u32,
            tri_count: d.tris.len() as u16,
        });
        parts.detail_verts.extend(d.verts);
        parts.detail_tris.extend(d.tris);
    }
    parts.links.extend(authored_in(authored, origin, config));
    let mut found = Vec::new();
    if auto {
        found = links::find(grid, &parts, &config.auto_links, profile);
        stats.auto_links = found.len();
        parts.links.extend(found.iter().cloned());
    }
    stats.polys = parts.polys.len();
    stats.verts = parts.verts.len();
    stats.detail_tris = parts.detail_tris.len();
    Ok((NavTile::from_parts(parts)?, found, stats))
}

/// The authored links that start in the tile at `origin`.
pub(crate) fn authored_in(
    authored: &[NavLink],
    origin: WorldPos,
    config: &NavBuildConfig,
) -> Vec<NavLink> {
    let size = config.tile_size_m;
    let starts_here = |l: &&NavLink| {
        let p = l.start.relative_to(origin);
        p.x >= 0.0 && p.x < size && p.z >= 0.0 && p.z < size
    };
    authored.iter().filter(starts_here).cloned().collect()
}

/// Tile coordinates `(x0, z0, x1, z1)` covering the input's geometry.
pub fn tile_range(
    input: &NavInput,
    config: &NavBuildConfig,
) -> Result<(i32, i32, i32, i32), NavError> {
    config.validate()?;
    Ok(prepare(&input.geometry)?.tile_range(config.tile_size_m))
}

/// Bakes the tile at grid `(tx, tz)`; geometry is relative to `origin`, and the tile covers
/// `[tx, tx + 1) * tile_size` on x (likewise z). `None` when nothing in it is walkable.
pub fn bake_tile(
    input: &NavInput,
    origin: WorldPos,
    tx: i32,
    tz: i32,
    profile: &AgentProfile,
    config: &NavBuildConfig,
) -> Result<Option<NavTile>, NavError> {
    profile.validate()?;
    config.validate()?;
    let prep = prepare(&input.geometry)?;
    check_obstacles(&input.obstacles)?;
    let auto = config.auto_links.any();
    let Some(grid) = voxelise(&prep, &input.volumes, tx, tz, profile, config)
        .and_then(|grid| cut_out(grid, &input.obstacles, profile, auto))
    else {
        return Ok(None);
    };
    let (key, tile_origin) = tile_place(origin, tx, tz, profile, config);
    let authored = ladders::authored_links(input, origin, profile);
    let (tile, _, _) = build_tile(
        &grid,
        key,
        tile_origin,
        profile,
        config,
        config.partition,
        &authored,
        auto,
    )?;
    Ok(Some(tile))
}

/// Bakes every tile the geometry touches, in tile order.
pub fn bake_level(
    input: &NavInput,
    origin: WorldPos,
    profile: &AgentProfile,
    config: &NavBuildConfig,
) -> Result<BakedLevel, NavError> {
    profile.validate()?;
    config.validate()?;
    let prep = prepare(&input.geometry)?;
    check_obstacles(&input.obstacles)?;
    let (x0, z0, x1, z1) = prep.tile_range(config.tile_size_m);
    let auto = config.auto_links.any();
    let authored = ladders::authored_links(input, origin, profile);
    let mut tiles = Vec::new();
    let mut stats = BakeStats::default();
    for tz in z0..=z1 {
        for tx in x0..=x1 {
            let Some(grid) = voxelise(&prep, &input.volumes, tx, tz, profile, config)
                .and_then(|grid| cut_out(grid, &input.obstacles, profile, auto))
            else {
                continue;
            };
            let (key, tile_origin) = tile_place(origin, tx, tz, profile, config);
            let (tile, _, s) = build_tile(
                &grid,
                key,
                tile_origin,
                profile,
                config,
                config.partition,
                &authored,
                auto,
            )?;
            stats.add(&s);
            tiles.push(tile);
        }
    }
    if tiles.is_empty() {
        return Err(NavError::EmptyGeometry);
    }
    Ok(BakedLevel { tiles, stats })
}

/// Bakes the `tiles.0` by `tiles.1` tiles of a block whose minimum corner is `origin`: a
/// streamed cell, baked from its own corner so the input stays in small `f32` metres however
/// far the cell is from the world's origin. The input is in metres from that corner and may
/// reach beyond the block, which the tiles at its edges need for their borders.
///
/// The tile at `(i, j)` of the block gets the key `(key_base.0 + i, key_base.1 + j)`, so
/// blocks keyed from one grid stitch to each other in a `NavMesh` like tiles of one bake.
/// Tiles come in block order, Z rows; a tile with nothing walkable is left out, and an empty
/// result is not an error.
pub fn bake_block(
    input: &NavInput,
    origin: WorldPos,
    key_base: (i32, i32),
    tiles: (u32, u32),
    profile: &AgentProfile,
    config: &NavBuildConfig,
) -> Result<Vec<NavTile>, NavError> {
    profile.validate()?;
    config.validate()?;
    if tiles.0 > 4096 || tiles.1 > 4096 {
        return Err(NavError::TooLarge(
            "a block of more than 4096 tiles a side".into(),
        ));
    }
    let mut out = Vec::new();
    if input.geometry.triangles.is_empty() {
        return Ok(out);
    }
    let prep = prepare(&input.geometry)?;
    check_obstacles(&input.obstacles)?;
    let auto = config.auto_links.any();
    let authored = ladders::authored_links(input, origin, profile);
    for tz in 0..tiles.1 as i32 {
        for tx in 0..tiles.0 as i32 {
            let Some(grid) = voxelise(&prep, &input.volumes, tx, tz, profile, config)
                .and_then(|grid| cut_out(grid, &input.obstacles, profile, auto))
            else {
                continue;
            };
            let (local, tile_origin) = tile_place(origin, tx, tz, profile, config);
            let key = NavTileKey {
                x: key_base.0.wrapping_add(local.x),
                z: key_base.1.wrapping_add(local.z),
                layer: local.layer,
            };
            let (tile, _, _) = build_tile(
                &grid,
                key,
                tile_origin,
                profile,
                config,
                config.partition,
                &authored,
                auto,
            )?;
            out.push(tile);
        }
    }
    Ok(out)
}
