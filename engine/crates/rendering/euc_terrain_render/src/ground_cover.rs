//! Ground cover on the GPU (TERR-09): grass and small plants scattered around the camera by a
//! compute pass and drawn into the G-buffer as tufts of blades that sway with the wind.
//!
//! **What grows** is `euc_terrain`'s integer scatter ([`euc_terrain::scatter_ground_cover`] is
//! its CPU twin): [`SCATTER_WGSL`] runs the same arithmetic over the same words
//! ([`GroundCoverTile::words`], [`GroundCoverRules::rule_words`]), so a chunk's instances are the
//! CPU's bit for bit, on any GPU (the GPU writes them in another order). Nothing in it depends on
//! the camera, the frame or the time: the camera only decides which chunks exist.
//!
//! **The ring.** Chunks of 64 m within `foliage.groundcover_distance_m` plus [`RING_MARGIN_M`]
//! of the main view, measured on the ground plane, are wanted; a chunk is kept until it is
//! [`RING_KEEP_M`] further. New chunks are scattered nearest first, at most
//! [`MAX_SCATTERS_PER_FRAME`] a frame, each into a slot of the instance buffer as large as the
//! point tile; the pass counts its instances into the slot's `draw_indirect` arguments. A chunk
//! is scattered again, in place, when its tile changes or the density scale does. The tiles the
//! chunks read are copied into a small pool of the feature's own when their cells come near
//! ([`GroundCoverFeature::sync`], from the world's [`Terrain`] at extract).
//!
//! **The draw.** One `draw_indirect` a chunk in view, main views only, into the G-buffer: a tuft
//! is [`TUFT_VERTICES`] vertices (three blades of three segments) made in the vertex shader.
//! Between 60 % and 100 % of the cull distance a tuft shrinks and, by its hash, drops out
//! ([`ground_cover_fade`]). Blades lean with the wind at the tuft ([`ground_cover_sway`]): the
//! handle's one velocity, or the environment's wind volume read as `euc_vfx` reads it. The wind
//! reaches the feature as data through its [`GroundCoverHandle`]; there is no edge to the
//! environment crates. A game wires `EnvironmentHandle::wind_texture` and `wind_bounds` into a
//! [`GroundWindVolume`].
//!
//! Drawing needs `indirect_first_instance` (as geometry's meshlets do); without it nothing is
//! drawn and `ground_cover.unsupported` counts the frames.
//!
//! **Splines** (TERR-19): rules can measure distance from roads, rivers, paths and rails. The
//! splines reach the feature as data through [`GroundCoverHandle::set_splines`] (the cook's
//! `euc_terrain_cook::ground_cover_splines` makes them from a world's roads); each tile's view
//! then carries every sample's distance to them, and the ground cover is scattered again.
//!
//! **Competitive clamps** (TERR-19, module invariant 6): while `gameplay.competitive` is on, the
//! feature keeps the distance at least [`COMPETITIVE_MIN_GROUND_COVER_M`] and the density scale
//! at 1, whatever the two settings say, so no quality setting removes grass that can hide a
//! player. The settings' own rules ask the same; the feature holds it as well.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::World;
use euc_math::{Vec2, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::VIEW_WGSL;
use euc_renderer::{
    gbuffer_uses, BuildContext, InsertionPoint, Mat4Ext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, RenderWorld, ResourceUse, UseKind, View, ViewKind, GBUFFER_ALBEDO,
    GBUFFER_COLORS, GBUFFER_DEPTH,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc,
    ComputePipelineDesc, CullMode, DepthState, Device, Format, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, RasterState, SampleKind, ShaderStages, StoreOp, Texture,
    TextureDesc, TextureDimension, TextureUsage, ViewDimension,
};
use euc_terrain::{
    FoliageType, GroundCoverChunk, GroundCoverInstance, GroundCoverPoints, GroundCoverRules,
    GroundCoverSplines, GroundCoverTile, Terrain, TerrainError, GROUND_COVER_CHUNK_M,
    GROUND_COVER_RULES_HEADER, GROUND_COVER_RULE_WORDS,
};
use euc_world::{CellId, GridDesc};

/// The scatter pass, as it appears in timings: the budget's `foliage.scatter`.
pub const SCATTER_PASS: &str = "foliage.scatter";
/// The G-buffer pass: the budget's `foliage.draw`.
pub const GROUND_COVER_PASS: &str = "foliage.ground_cover";
/// `foliage.groundcover_distance_m` (live): how far ground cover grows around the camera.
pub const GROUND_COVER_DISTANCE: &str = "foliage.groundcover_distance_m";
/// `foliage.groundcover_density_scale` (live): multiplies every ground-cover rule's density.
pub const GROUND_COVER_DENSITY: &str = "foliage.groundcover_density_scale";
/// `gameplay.competitive` (live): competitive modes clamp ground cover (TERR-19).
pub const COMPETITIVE: &str = "gameplay.competitive";
/// The least ground-cover distance while `gameplay.competitive` is on, in metres: the
/// settings' rule `AtLeast("foliage.groundcover_distance_m", 80)`.
pub const COMPETITIVE_MIN_GROUND_COVER_M: f32 = 80.0;
/// `foliage.groundcover_distance_m`'s default, in metres.
pub const DEFAULT_GROUND_COVER_DISTANCE_M: f32 = 80.0;
/// Chunks this much past the distance are scattered already, so they are ready when seen.
pub const RING_MARGIN_M: f64 = 16.0;
/// A chunk is kept until it is this much further than it is wanted at.
pub const RING_KEEP_M: f64 = 32.0;
/// Most chunks scattered in one frame.
pub const MAX_SCATTERS_PER_FRAME: usize = 8;
/// Vertices of one tuft: three blades of five triangles.
pub const TUFT_VERTICES: u32 = BLADES * BLADE_VERTICES;

const BLADES: u32 = 3;
const BLADE_VERTICES: u32 = 15;
/// Tiles are kept this much past the chunks, so a camera that moved since the last extract
/// still finds its tiles.
const TILE_MARGIN_M: f64 = 64.0;
const TYPE_ROWS: usize = 3;

/// How one ground-cover type is drawn: a tuft of three blades.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundCoverTypeDraw {
    /// A blade's height and width at scale 1, in metres.
    pub height_m: f32,
    pub width_m: f32,
    /// The type's scale range ([`FoliageType::scale_range`]).
    pub scale_range: (f32, f32),
    /// Linear colour at the root and at the tip.
    pub base_colour: [f32; 3],
    pub tip_colour: [f32; 3],
    /// The wind speed in m/s at which a blade leans half way over.
    pub stiffness_m_s: f32,
    /// Not drawn from this distance on; 0 is `foliage.groundcover_distance_m`. Never further
    /// than that distance.
    pub cull_distance_m: f32,
}

impl GroundCoverTypeDraw {
    /// Grass of `ty`'s scale range and cull distance: blades 0.45 m tall and 5 cm wide, dark
    /// green at the root and yellow-green at the tip, half over in a 6 m/s wind.
    pub fn new(ty: &FoliageType) -> GroundCoverTypeDraw {
        GroundCoverTypeDraw {
            height_m: 0.45,
            width_m: 0.05,
            scale_range: ty.scale_range,
            base_colour: [0.05, 0.12, 0.03],
            tip_colour: [0.28, 0.42, 0.10],
            stiffness_m_s: 6.0,
            cull_distance_m: ty.cull_distance_m,
        }
    }
}

/// The environment's wind volume as ground cover reads it: a 3D `Rgba32Float` texture of
/// `[x, y, z, gust]` in m/s a texel, x fastest (the environment renderer's `WindTexture`),
/// covering `extent_m` from `min_corner` (`EnvironmentHandle::wind_bounds`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundWindVolume {
    pub texture: Texture,
    pub min_corner: WorldPos,
    pub extent_m: Vec3,
}

/// The wind ground cover sways in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GroundCoverWind {
    /// The wind everywhere, in m/s, where no volume is set.
    pub velocity_m_s: Vec3,
    /// The wind volume: read in place of the one velocity, blended between texels and held at
    /// its edges.
    pub volume: Option<GroundWindVolume>,
}

/// What the feature shares with the game and with tools.
#[derive(Default)]
struct Shared {
    wind: GroundCoverWind,
    /// The splines rules measure distance from, and a count of times they were set.
    splines: Arc<GroundCoverSplines>,
    splines_set: u64,
    /// Generated chunks and their slots.
    chunks: BTreeMap<GroundCoverChunk, u32>,
    instances: Option<Buffer>,
    args: Option<Buffer>,
    capacity: u32,
}

/// A handle on a [`GroundCoverFeature`] that stays with the game after the feature is given
/// to the renderer.
#[derive(Clone, Default)]
pub struct GroundCoverHandle(Arc<Mutex<Shared>>);

impl GroundCoverHandle {
    fn state(&self) -> MutexGuard<'_, Shared> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The wind from the next frame on.
    pub fn set_wind(&self, wind: GroundCoverWind) {
        self.state().wind = wind;
    }

    pub fn wind(&self) -> GroundCoverWind {
        self.state().wind
    }

    /// The splines ground-cover rules measure distance from, from the next frame on. Every
    /// near tile is viewed again and its chunks scattered again.
    pub fn set_splines(&self, splines: GroundCoverSplines) {
        let mut s = self.state();
        s.splines = Arc::new(splines);
        s.splines_set += 1;
    }

    /// The chunks scattered on the GPU, in order.
    pub fn chunks(&self) -> Vec<GroundCoverChunk> {
        self.state().chunks.keys().copied().collect()
    }

    /// Reads `chunk`'s instances back from the GPU, for tests and tools: sorted, so they
    /// compare with [`euc_terrain::scatter_ground_cover`]'s sorted. Waits for the GPU.
    pub fn read_instances(
        &self,
        device: &Device,
        chunk: GroundCoverChunk,
    ) -> Option<Vec<GroundCoverInstance>> {
        let (slot, instances, args, capacity) = {
            let s = self.state();
            (*s.chunks.get(&chunk)?, s.instances?, s.args?, s.capacity)
        };
        let words = |bytes: Vec<u8>| -> Vec<u32> {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| u32::from_le_bytes(*w))
                .collect()
        };
        let arg = words(device.read_buffer(args, u64::from(slot) * 16, 16).ok()?);
        let count = arg[1].min(capacity);
        if count == 0 {
            return Some(Vec::new());
        }
        let at = u64::from(slot) * u64::from(capacity) * 16;
        let data = words(
            device
                .read_buffer(instances, at, u64::from(count) * 16)
                .ok()?,
        );
        let mut out: Vec<GroundCoverInstance> = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| GroundCoverInstance::from_words(*w))
            .collect();
        out.sort_unstable();
        Some(out)
    }
}

/// Counts of what the feature does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroundCoverCounters {
    /// Tiles in the feature's pool.
    pub tiles: u64,
    /// Tiles the scatter cannot read (hero tiles, odd spacings), since the start.
    pub refused_tiles: u64,
    /// Chunks scattered and kept.
    pub chunks: u64,
    /// Chunks scattered since the start, again in place included.
    pub scatters: u64,
    /// Chunks drawn in the last main view.
    pub drawn: u64,
    /// Frames not drawn for want of `indirect_first_instance`.
    pub unsupported: u64,
}

/// The fraction of its height a tuft's tip is pushed sideways along world X and Z by `wind`
/// (m/s) and its `gust` (m/s), for blades of `stiffness_m_s`, at `time_s` and the tuft's
/// `phase` (0 to 1). The vertex shader's `gc_sway`, on the CPU.
///
/// The lean is `speed / (speed + stiffness)` along the wind, so a blade leans half over at its
/// stiffness and never lies flat; it breathes by a sixth at 0.7 Hz, and the gust flutters it by
/// up to a third more at 1.9 Hz.
pub fn ground_cover_sway(
    wind: Vec3,
    gust: f32,
    stiffness_m_s: f32,
    time_s: f32,
    phase: f32,
) -> Vec2 {
    let flat = Vec2::new(wind.x, wind.z);
    let speed = flat.length();
    if !(speed.is_finite() && speed > 1e-4) {
        return Vec2::ZERO;
    }
    let stiffness = stiffness_m_s.max(0.1);
    let lean = speed / (speed + stiffness);
    let gust = if gust.is_finite() { gust.abs() } else { 0.0 };
    let flutter = gust / (gust + stiffness);
    let tau = std::f32::consts::TAU;
    let a = (tau * (0.7 * time_s + phase)).sin();
    let b = (tau * (1.9 * time_s + 1.7 * phase)).sin();
    flat / speed * (lean * (1.0 + a / 6.0) + flutter * b / 3.0)
}

/// How a tuft `distance_m` from the camera is drawn when its type ends at `cull_m`: its scale
/// factor, or `None` when it is not drawn. From 60 % of the cull distance on a tuft shrinks to
/// half and drops out once its `threshold` (0 to 1, from its hash) is below how far it is into
/// the fade. The vertex shader's fade, on the CPU.
pub fn ground_cover_fade(distance_m: f32, cull_m: f32, threshold: f32) -> Option<f32> {
    let drawn = cull_m > 0.0 && distance_m < cull_m;
    if !drawn {
        return None;
    }
    let fade = ((distance_m / cull_m - 0.6) / 0.4).clamp(0.0, 1.0);
    (threshold >= fade).then_some(1.0 - 0.5 * fade)
}

/// Horizontal distance from `(x, z)` to the square of `chunk`.
fn chunk_distance(chunk: GroundCoverChunk, grid: &GridDesc, x: f64, z: f64) -> f64 {
    let min = chunk.min_corner(grid).0;
    let dx = (min.x - x).max(x - (min.x + GROUND_COVER_CHUNK_M)).max(0.0);
    let dz = (min.z - z).max(z - (min.z + GROUND_COVER_CHUNK_M)).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// The chunks within `radius_m` of `eye` on the ground plane, nearest first (then by `(x, z)`).
fn ring(grid: &GridDesc, eye: WorldPos, radius_m: f64) -> Vec<(GroundCoverChunk, f64)> {
    let (x, z) = (eye.0.x, eye.0.z);
    let corner = |s: f64| {
        WorldPos(euc_math::DVec3::new(
            x + s * radius_m,
            0.0,
            z + s * radius_m,
        ))
    };
    let lo = GroundCoverChunk::containing(corner(-1.0), grid);
    let hi = GroundCoverChunk::containing(corner(1.0), grid);
    let mut out = Vec::new();
    for cz in lo.z..=hi.z {
        for cx in lo.x..=hi.x {
            let chunk = GroundCoverChunk { x: cx, z: cz };
            let d = chunk_distance(chunk, grid, x, z);
            if d <= radius_m {
                out.push((chunk, d));
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    out
}

/// Slots a ring of `radius_m` can need, `side` metres a slot.
fn slots_for(radius_m: f64, side: f64) -> u32 {
    let n = (2.0 * radius_m / side).ceil() as u32 + 1;
    n * n
}

struct TileSlot {
    slot: u32,
    revision: u64,
    /// Lowest and highest ground in the tile, in metres.
    heights: (f64, f64),
}

struct ChunkSlot {
    slot: u32,
    /// Scattered from the tile and rules as they are now; false while a stale scatter is drawn.
    fresh: bool,
}

struct Gpu {
    scatter: PipelineHandle,
    scatter_layout: BindGroupLayout,
    draw: PipelineHandle,
    draw_layout: BindGroupLayout,
    no_wind: Texture,
    rules: Buffer,
    points: Buffer,
    jobs: Buffer,
    types: Buffer,
    uniform: Buffer,
    /// Sized by [`GroundCoverFeature::ensure_pools`].
    pools: Option<Pools>,
}

struct Pools {
    tile_slots: u32,
    chunk_slots: u32,
    tiles: Buffer,
    tile_params: Buffer,
    instances: Buffer,
    args: Buffer,
    origins: Buffer,
}

/// The ground-cover render feature: see the module documentation.
pub struct GroundCoverFeature {
    grid: GridDesc,
    rules: GroundCoverRules,
    rules_dirty: bool,
    draw: Vec<Option<GroundCoverTypeDraw>>,
    distance_m: f32,
    /// What the two settings ask for, before the competitive clamps.
    asked_distance_m: f32,
    asked_density: f32,
    competitive: bool,
    splines: Arc<GroundCoverSplines>,
    splines_set: u64,
    handle: GroundCoverHandle,
    terrain_id: Option<u64>,
    tiles: BTreeMap<CellId, TileSlot>,
    free_tiles: Vec<u32>,
    uploads: Vec<(u32, GroundCoverTile)>,
    chunks: BTreeMap<GroundCoverChunk, ChunkSlot>,
    free_chunks: Vec<u32>,
    eye: Option<WorldPos>,
    gpu: Option<Gpu>,
    capacity: u32,
    /// Chunks in view for the frame's main view: slot and chunk.
    visible: Vec<u32>,
    counters: GroundCoverCounters,
}

impl GroundCoverFeature {
    pub const NAME: &'static str = "terrain.ground_cover";

    /// Ground cover of `grid`'s terrain by `rules`, drawn with `draw` (by foliage type index; a
    /// type with no entry is scattered but not drawn). Refuses a grid whose leaf is not a whole
    /// number of 64 m chunks.
    pub fn new(
        grid: GridDesc,
        rules: GroundCoverRules,
        draw: Vec<Option<GroundCoverTypeDraw>>,
    ) -> Result<GroundCoverFeature, TerrainError> {
        if GroundCoverChunk::containing(WorldPos::ORIGIN, &grid)
            .offset_in_cell(&grid)
            .is_none()
        {
            return Err(TerrainError::BadTile(
                "the grid's leaf is not a whole number of 64 m chunks",
            ));
        }
        Ok(GroundCoverFeature {
            grid,
            rules,
            rules_dirty: true,
            draw,
            distance_m: DEFAULT_GROUND_COVER_DISTANCE_M,
            asked_distance_m: DEFAULT_GROUND_COVER_DISTANCE_M,
            asked_density: 1.0,
            competitive: false,
            splines: Arc::default(),
            splines_set: 0,
            handle: GroundCoverHandle::default(),
            terrain_id: None,
            tiles: BTreeMap::new(),
            free_tiles: Vec::new(),
            uploads: Vec::new(),
            chunks: BTreeMap::new(),
            free_chunks: Vec::new(),
            eye: None,
            gpu: None,
            capacity: GroundCoverPoints::get().points().len() as u32,
            visible: Vec::new(),
            counters: GroundCoverCounters::default(),
        })
    }

    pub fn handle(&self) -> GroundCoverHandle {
        self.handle.clone()
    }

    /// The distance in use: `foliage.groundcover_distance_m`, clamped in competitive modes.
    pub fn distance_m(&self) -> f32 {
        self.distance_m
    }

    /// The density scale in use: `foliage.groundcover_density_scale`, 1 in competitive modes.
    pub fn density_scale(&self) -> f32 {
        self.rules.density_scale()
    }

    /// Whether `gameplay.competitive` is on.
    pub fn competitive(&self) -> bool {
        self.competitive
    }

    /// Puts the asked distance and density through the competitive clamps.
    fn clamp_settings(&mut self) {
        let (distance, density) = if self.competitive {
            (
                self.asked_distance_m.max(COMPETITIVE_MIN_GROUND_COVER_M),
                1.0,
            )
        } else {
            (self.asked_distance_m, self.asked_density)
        };
        if distance != self.distance_m {
            self.distance_m = distance;
            // The type table holds the cull distances.
            self.rules_dirty = true;
        }
        let before = self.rules.density_scale();
        self.rules.set_density_scale(density);
        if self.rules.density_scale() != before {
            self.rules_dirty = true;
        }
    }

    pub fn counters(&self) -> GroundCoverCounters {
        GroundCoverCounters {
            tiles: self.tiles.len() as u64,
            chunks: self.chunks.len() as u64,
            ..self.counters
        }
    }

    fn keep_radius(&self) -> f64 {
        f64::from(self.distance_m) + RING_MARGIN_M + RING_KEEP_M
    }

    /// Copies the tiles of the cells near `eye` (or the last main view, at extract) out of
    /// `terrain` for the next frame, and lets go of the ones that left. Only tiles that are new
    /// or changed are copied.
    pub fn sync(&mut self, terrain: &Terrain, eye: Option<WorldPos>) {
        if let Some(eye) = eye {
            self.eye = Some(eye);
        }
        if self.terrain_id != Some(terrain.instance_id()) {
            self.terrain_id = Some(terrain.instance_id());
            for (_, tile) in std::mem::take(&mut self.tiles) {
                self.free_tiles.push(tile.slot);
            }
            self.uploads.clear();
            for chunk in self.chunks.values_mut() {
                chunk.fresh = false;
            }
        }
        let (splines, set) = {
            let s = self.handle.state();
            (Arc::clone(&s.splines), s.splines_set)
        };
        if set != self.splines_set {
            // View every tile again with the new distances: a revision no tile has.
            self.splines = splines;
            self.splines_set = set;
            for tile in self.tiles.values_mut() {
                tile.revision = u64::MAX;
            }
        }
        let Some(eye) = self.eye else {
            return;
        };
        let radius = self.keep_radius() + TILE_MARGIN_M;
        let mut wanted: Vec<CellId> = ring(&self.grid, eye, radius)
            .into_iter()
            .map(|(c, _)| c.cell(&self.grid))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let gone: Vec<CellId> = self
            .tiles
            .keys()
            .filter(|cell| {
                wanted.binary_search(cell).is_err() || terrain.tile_revision(**cell).is_none()
            })
            .copied()
            .collect();
        for cell in gone {
            if let Some(tile) = self.tiles.remove(&cell) {
                self.free_tiles.push(tile.slot);
                self.uploads.retain(|(slot, _)| *slot != tile.slot);
            }
            let grid = self.grid;
            let dropped: Vec<GroundCoverChunk> = self
                .chunks
                .keys()
                .filter(|c| c.cell(&grid) == cell)
                .copied()
                .collect();
            for chunk in dropped {
                self.drop_chunk(chunk);
            }
        }
        let tile_slots = slots_for(radius, self.grid.leaf_size_m);
        for cell in wanted {
            let (Some(tile), Some(revision)) = (terrain.tile(cell), terrain.tile_revision(cell))
            else {
                continue;
            };
            if self.tiles.get(&cell).map(|t| t.revision) == Some(revision) {
                continue;
            }
            let view = match GroundCoverTile::new(tile, &self.grid) {
                Ok(view) if self.splines.is_empty() => view,
                Ok(view) => view.with_splines(&self.splines, &self.grid),
                Err(_) => {
                    self.counters.refused_tiles += 1;
                    continue;
                }
            };
            let slot = match self.tiles.get(&cell) {
                Some(t) => t.slot,
                None => match self.take_tile_slot(tile_slots) {
                    Some(slot) => slot,
                    None => continue,
                },
            };
            let heights = tile.heights();
            let (lo, hi) = heights
                .iter()
                .fold((u16::MAX, 0u16), |(lo, hi), &h| (lo.min(h), hi.max(h)));
            let to_m = |q: u16| tile.height_offset_m() + f64::from(q) * tile.height_scale_m();
            self.tiles.insert(
                cell,
                TileSlot {
                    slot,
                    revision,
                    heights: (to_m(lo), to_m(hi)),
                },
            );
            self.uploads.retain(|(s, _)| *s != slot);
            self.uploads.push((slot, view));
            let grid = self.grid;
            for (c, chunk) in self.chunks.iter_mut() {
                if c.cell(&grid) == cell {
                    chunk.fresh = false;
                }
            }
        }
    }

    fn take_tile_slot(&mut self, limit: u32) -> Option<u32> {
        if let Some(slot) = self.free_tiles.pop() {
            return Some(slot);
        }
        let used = self.tiles.len() as u32;
        (used < limit).then_some(used)
    }

    fn drop_chunk(&mut self, chunk: GroundCoverChunk) {
        if let Some(c) = self.chunks.remove(&chunk) {
            self.free_chunks.push(c.slot);
            self.handle.state().chunks.remove(&chunk);
        }
    }

    /// Makes the pools large enough for the current distance; a pool that grows starts empty.
    fn ensure_pools(&mut self, device: &Device) -> Result<(), RenderError> {
        let keep = self.keep_radius();
        let tile_slots = slots_for(keep + TILE_MARGIN_M, self.grid.leaf_size_m);
        let chunk_slots = slots_for(keep, GROUND_COVER_CHUNK_M);
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        if let Some(p) = &gpu.pools
            && p.tile_slots >= tile_slots
            && p.chunk_slots >= chunk_slots
        {
            return Ok(());
        }
        let replaced = gpu.pools.is_some();
        if let Some(old) = gpu.pools.take() {
            for b in [
                old.tiles,
                old.tile_params,
                old.instances,
                old.args,
                old.origins,
            ] {
                device.destroy_buffer(b);
            }
        }
        let buffer = |label: &str, size: u64, usage: BufferUsage| {
            device.create_buffer(&BufferDesc::new(label, size.max(16), usage))
        };
        let store = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        gpu.pools = Some(Pools {
            tile_slots,
            chunk_slots,
            tiles: buffer(
                "ground_cover.tiles",
                u64::from(tile_slots) * GroundCoverTile::WORDS as u64 * 4,
                store,
            )?,
            tile_params: buffer(
                "ground_cover.tile_params",
                u64::from(tile_slots) * 32,
                store,
            )?,
            instances: buffer(
                "ground_cover.instances",
                u64::from(chunk_slots) * u64::from(self.capacity) * 16,
                store | BufferUsage::COPY_SRC,
            )?,
            args: buffer(
                "ground_cover.args",
                u64::from(chunk_slots) * 16,
                store | BufferUsage::INDIRECT | BufferUsage::COPY_SRC,
            )?,
            origins: buffer("ground_cover.origins", u64::from(chunk_slots) * 16, store)?,
        });
        let mut shared = self.handle.state();
        if replaced {
            // Everything is uploaded (from the next extract) and scattered again.
            self.tiles.clear();
            self.free_tiles.clear();
            self.uploads.clear();
            self.chunks.clear();
            self.free_chunks.clear();
            shared.chunks.clear();
        }
        shared.instances = gpu.pools.as_ref().map(|p| p.instances);
        shared.args = gpu.pools.as_ref().map(|p| p.args);
        shared.capacity = self.capacity;
        Ok(())
    }

    /// The type table's rows: `[height, width, stiffness, cull]`, `[base, scale low]`, `[tip,
    /// scale high]`.
    fn type_bytes(&self) -> Vec<u8> {
        let max_type = (0..self.rules.len())
            .map(|r| usize::from(self.rules.type_index(r)) + 1)
            .max()
            .unwrap_or(1)
            .max(self.draw.len())
            .max(1);
        let mut rows = vec![[0f32; 4]; max_type * TYPE_ROWS];
        for (k, draw) in self.draw.iter().enumerate() {
            let Some(d) = draw else {
                continue;
            };
            let cull = if d.cull_distance_m > 0.0 {
                d.cull_distance_m.min(self.distance_m)
            } else {
                self.distance_m
            };
            rows[k * TYPE_ROWS] = [d.height_m, d.width_m, d.stiffness_m_s, cull];
            let [r, g, b] = d.base_colour;
            rows[k * TYPE_ROWS + 1] = [r, g, b, d.scale_range.0];
            let [r, g, b] = d.tip_colour;
            rows[k * TYPE_ROWS + 2] = [r, g, b, d.scale_range.1];
        }
        rows.iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// The tallest a tuft can be, in metres.
    fn tallest_m(&self) -> f64 {
        self.draw
            .iter()
            .flatten()
            .map(|d| f64::from(d.height_m * d.scale_range.1.max(d.scale_range.0)))
            .fold(0.0, f64::max)
    }

    fn scatter(
        &mut self,
        device: &Device,
        jobs: &[(GroundCoverChunk, u32, u32)],
    ) -> Result<(), RenderError> {
        let (Some(gpu), true) = (&self.gpu, !jobs.is_empty()) else {
            return Ok(());
        };
        let Some(pools) = &gpu.pools else {
            return Ok(());
        };
        let mut job_words: Vec<u32> = Vec::with_capacity(jobs.len() * 8);
        for &(chunk, tile_slot, slot) in jobs {
            let local = chunk.offset_in_cell(&self.grid).unwrap_or([0, 0]);
            job_words.extend([tile_slot, chunk.x, chunk.z, slot]);
            job_words.extend([
                local[0],
                local[1],
                self.rules.chunk_hash(chunk),
                self.capacity,
            ]);
            let first = slot * self.capacity;
            device.write_buffer(
                pools.args,
                u64::from(slot) * 16,
                &words_bytes(&[TUFT_VERTICES, 0, 0, first]),
            )?;
        }
        device.write_buffer(gpu.jobs, 0, &words_bytes(&job_words))?;
        let group = BindGroupDesc::sequential(
            SCATTER_PASS,
            gpu.scatter_layout,
            vec![
                BindingResource::buffer(gpu.rules),
                BindingResource::buffer(pools.tiles),
                BindingResource::buffer(pools.tile_params),
                BindingResource::buffer(gpu.points),
                BindingResource::buffer(gpu.jobs),
                BindingResource::buffer(pools.instances),
                BindingResource::buffer(pools.args),
            ],
        );
        let pipeline = gpu.scatter;
        let groups_x = self.capacity.div_ceil(64);
        let count = jobs.len() as u32;
        device.submit_with(SCATTER_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(SCATTER_PASS));
            encoder.set_pipeline(pipeline);
            encoder.bind_transient(0, &group);
            encoder.dispatch(groups_x, count, 1);
            encoder.end_compute_pass();
        });
        self.counters.scatters += u64::from(count);
        Ok(())
    }
}

fn words_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn storage_layout(label: &str, stages: ShaderStages, kinds: &[BindingType]) -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        label,
        kinds
            .iter()
            .enumerate()
            .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
            .collect(),
    )
}

impl RenderFeature for GroundCoverFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify)
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let read = BindingType::STORAGE_READ;
        let scatter_layout = device.create_bind_group_layout(&storage_layout(
            SCATTER_PASS,
            ShaderStages::COMPUTE,
            &[
                read,
                read,
                read,
                read,
                read,
                BindingType::STORAGE_RW,
                BindingType::STORAGE_RW,
            ],
        ))?;
        let scatter = ready_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: SCATTER_PASS.to_string(),
                shader: ctx.shaders.stage(&scatter_wgsl(), "cs_scatter"),
                layouts: vec![scatter_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let draw_layout = device.create_bind_group_layout(&storage_layout(
            GROUND_COVER_PASS,
            ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            &[
                read,
                read,
                read,
                BindingType::UniformBuffer,
                BindingType::SampledTexture {
                    sample: SampleKind::Float { filterable: false },
                    dimension: ViewDimension::D3,
                    multisampled: false,
                },
            ],
        ))?;
        let source = format!("{VIEW_WGSL}{DRAW_WGSL}");
        let mut desc = GraphicsPipelineDesc::new(
            GROUND_COVER_PASS,
            ctx.shaders.stage(&source, "vs_ground_cover"),
        );
        desc.layouts = vec![ctx.view_layout, draw_layout];
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_ground_cover"));
        desc.color_targets = vec![
            ColorTarget::new(Format::Rgba8UnormSrgb),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rg16Float),
            ColorTarget::new(Format::R32Uint),
        ];
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        desc.raster = RasterState {
            cull: CullMode::None,
            ..RasterState::default()
        };
        let draw = ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        let mut wind = TextureDesc::d2(
            "ground_cover.no_wind",
            1,
            1,
            Format::Rgba32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        wind.dimension = TextureDimension::D3;
        let points: Vec<u32> = GroundCoverPoints::get()
            .points()
            .iter()
            .map(|p| u32::from(p[0]) | u32::from(p[1]) << 16)
            .collect();
        let buffer = |label: &str, size: u64, usage: BufferUsage| {
            device.create_buffer(&BufferDesc::new(label, size.max(16), usage))
        };
        let store = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let points_buffer = buffer("ground_cover.points", points.len() as u64 * 4, store)?;
        device.write_buffer(points_buffer, 0, &words_bytes(&points))?;
        let rule_bytes = (GROUND_COVER_RULES_HEADER
            + euc_terrain::MAX_GROUND_COVER_RULES * GROUND_COVER_RULE_WORDS)
            as u64
            * 4;
        self.gpu = Some(Gpu {
            scatter,
            scatter_layout,
            draw,
            draw_layout,
            no_wind: device.create_texture(&wind)?,
            rules: buffer("ground_cover.rules", rule_bytes, store)?,
            points: points_buffer,
            jobs: buffer(
                "ground_cover.jobs",
                MAX_SCATTERS_PER_FRAME as u64 * 32,
                store,
            )?,
            types: buffer("ground_cover.types", 256 * TYPE_ROWS as u64 * 16, store)?,
            uniform: buffer(
                "ground_cover.draw",
                DRAW_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            )?,
            pools: None,
        });
        self.rules_dirty = true;
        Ok(())
    }

    fn extract(&mut self, world: &World, _out: &mut RenderWorld) {
        if let Some(terrain) = world.resource::<Terrain>() {
            self.sync(terrain, None);
        }
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.visible.clear();
        if self.gpu.is_none() {
            return Ok(());
        }
        let eye = ctx
            .views
            .iter()
            .find(|view| view.kind == ViewKind::Main)
            .or(ctx.views.first())
            .map(|view| view.position);
        let Some(eye) = eye else {
            return Ok(());
        };
        self.eye = Some(eye);
        let device = ctx.device;
        self.ensure_pools(device)?;
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let Some(pools) = &gpu.pools else {
            return Ok(());
        };
        let (tiles_buf, params_buf, origins_buf) = (pools.tiles, pools.tile_params, pools.origins);
        let chunk_slots = pools.chunk_slots;
        let (rules_buf, types_buf, uniform_buf) = (gpu.rules, gpu.types, gpu.uniform);
        if std::mem::take(&mut self.rules_dirty) {
            device.write_buffer(rules_buf, 0, &words_bytes(&self.rules.rule_words()))?;
            device.write_buffer(types_buf, 0, &self.type_bytes())?;
            for chunk in self.chunks.values_mut() {
                chunk.fresh = false;
            }
        }
        for (slot, tile) in std::mem::take(&mut self.uploads) {
            let at = u64::from(slot) * GroundCoverTile::WORDS as u64 * 4;
            device.write_buffer(tiles_buf, at, &words_bytes(tile.words()))?;
            device.write_buffer(
                params_buf,
                u64::from(slot) * 32,
                &words_bytes(&tile.params()),
            )?;
        }

        // The ring: drop what is out of reach, then scatter the nearest missing or stale chunks.
        let keep = self.keep_radius();
        let far: Vec<GroundCoverChunk> = self
            .chunks
            .keys()
            .filter(|c| chunk_distance(**c, &self.grid, eye.0.x, eye.0.z) > keep)
            .copied()
            .collect();
        for chunk in far {
            self.drop_chunk(chunk);
        }
        let want = f64::from(self.distance_m) + RING_MARGIN_M;
        let mut jobs = Vec::new();
        for (chunk, _) in ring(&self.grid, eye, want) {
            if jobs.len() >= MAX_SCATTERS_PER_FRAME {
                break;
            }
            if self.chunks.get(&chunk).is_some_and(|c| c.fresh) {
                continue;
            }
            let Some(tile) = self.tiles.get(&chunk.cell(&self.grid)) else {
                continue;
            };
            let tile_slot = tile.slot;
            let slot = match self.chunks.get(&chunk) {
                Some(c) => c.slot,
                None => match self.free_chunks.pop() {
                    Some(slot) => slot,
                    None if (self.chunks.len() as u32) < chunk_slots => self.chunks.len() as u32,
                    None => continue,
                },
            };
            self.chunks.insert(chunk, ChunkSlot { slot, fresh: true });
            self.handle.state().chunks.insert(chunk, slot);
            jobs.push((chunk, tile_slot, slot));
        }
        self.scatter(device, &jobs)?;

        // Where each slot's chunk is, relative to the scene origin.
        let origin = ctx.scene.origin();
        let mut origins = vec![0f32; chunk_slots as usize * 4];
        for (chunk, c) in &self.chunks {
            let rel = chunk.min_corner(&self.grid).relative_to(origin);
            let o = &mut origins[c.slot as usize * 4..][..4];
            o.copy_from_slice(&[rel.x, rel.y, rel.z, 0.0]);
        }
        let bytes: Vec<u8> = origins.iter().flat_map(|v| v.to_le_bytes()).collect();
        device.write_buffer(origins_buf, 0, &bytes)?;

        let wind = self.handle.wind();
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let velocity = if finite(wind.velocity_m_s) {
            wind.velocity_m_s
        } else {
            Vec3::ZERO
        };
        let volume = wind.volume.filter(|v| {
            finite(v.extent_m) && v.extent_m.x.min(v.extent_m.y).min(v.extent_m.z) > 0.0
        });
        let mut u = [0f32; DRAW_UNIFORM_BYTES as usize / 4];
        u[..4].copy_from_slice(&[velocity.x, velocity.y, velocity.z, 0.0]);
        if let Some(v) = volume {
            let size = device
                .texture_desc(v.texture)
                .map(|d| d.extent)
                .unwrap_or([1, 1, 1]);
            let min = v.min_corner.relative_to(origin);
            u[3] = 1.0;
            u[4..8].copy_from_slice(&[min.x, min.y, min.z, 0.0]);
            u[8..12].copy_from_slice(&[
                size[0] as f32 / v.extent_m.x,
                size[1] as f32 / v.extent_m.y,
                size[2] as f32 / v.extent_m.z,
                0.0,
            ]);
        }
        u[12] = self.distance_m;
        u[13] = f32::from_bits(self.capacity);
        device.write_buffer(
            uniform_buf,
            0,
            &u.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>(),
        )?;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        let Some(pools) = &gpu.pools else {
            return;
        };
        if view.kind != ViewKind::Main || graph.texture(GBUFFER_ALBEDO).is_none() {
            return;
        }
        if !ctx.device.caps().indirect_first_instance {
            self.counters.unsupported += 1;
            return;
        }
        let origin = ctx.scene.origin();
        let planes = (view.jitter_matrix() * view.view_proj(origin)).frustum_planes();
        let tall = self.tallest_m() + 1.0;
        let reach = f64::from(self.distance_m);
        let eye = view.position.0;
        let mut slots = Vec::new();
        for (chunk, c) in &self.chunks {
            if chunk_distance(*chunk, &self.grid, eye.x, eye.z) > reach {
                continue;
            }
            let Some(tile) = self.tiles.get(&chunk.cell(&self.grid)) else {
                continue;
            };
            let min = chunk.min_corner(&self.grid);
            let lo = WorldPos(euc_math::DVec3::new(min.0.x, tile.heights.0 - 1.0, min.0.z))
                .relative_to(origin);
            let hi = WorldPos(euc_math::DVec3::new(
                min.0.x + GROUND_COVER_CHUNK_M,
                tile.heights.1 + tall,
                min.0.z + GROUND_COVER_CHUNK_M,
            ))
            .relative_to(origin);
            let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
            let inside = planes.iter().all(|p| {
                let mut d = p[3];
                for axis in 0..3 {
                    d += p[axis] * if p[axis] >= 0.0 { hi[axis] } else { lo[axis] };
                }
                d >= 0.0
            });
            if inside {
                slots.push(c.slot);
            }
        }
        self.counters.drawn = slots.len() as u64;
        if slots.is_empty() {
            return;
        }
        let pipeline = gpu.draw;
        let (layout, view_layout) = (gpu.draw_layout, ctx.view_layout);
        let wind_texture = self.handle.wind().volume.map_or(gpu.no_wind, |v| v.texture);
        let resources = vec![
            BindingResource::buffer(pools.instances),
            BindingResource::buffer(pools.origins),
            BindingResource::buffer(gpu.types),
            BindingResource::buffer(gpu.uniform),
            BindingResource::Texture(wind_texture),
        ];
        let args = pools.args;
        graph.add_pass(
            GROUND_COVER_PASS,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                for (slot, name) in GBUFFER_COLORS.iter().enumerate() {
                    if let Some(target) = pass.texture(name) {
                        pass.color_target(slot as u8, target, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "renderer.view",
                            view_layout,
                            vec![BindingResource::buffer(view)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        1,
                        &BindGroupDesc::sequential(GROUND_COVER_PASS, layout, resources),
                    );
                    for slot in slots {
                        ctx.encoder.draw_indirect(args, u64::from(slot) * 16);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[GROUND_COVER_DISTANCE, GROUND_COVER_DENSITY, COMPETITIVE]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            GROUND_COVER_DISTANCE => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                self.asked_distance_m = v.clamp(20.0, 250.0) as f32;
            }
            GROUND_COVER_DENSITY => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                self.asked_density = if v.is_nan() {
                    1.0
                } else {
                    v.clamp(0.0, 2.0) as f32
                };
            }
            COMPETITIVE => {
                let Some(on) = value.as_bool() else {
                    return false;
                };
                self.competitive = on;
            }
            _ => return false,
        }
        self.clamp_settings();
        true
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let c = GroundCoverFeature::counters(self);
        vec![
            ("ground_cover.tiles", c.tiles),
            ("ground_cover.refused_tiles", c.refused_tiles),
            ("ground_cover.chunks", c.chunks),
            ("ground_cover.scatters", c.scatters),
            ("ground_cover.drawn", c.drawn),
            ("ground_cover.unsupported", c.unsupported),
        ]
    }
}

const DRAW_UNIFORM_BYTES: u64 = 4 * 16;

/// The scatter: `euc_terrain::scatter_ground_cover` in WGSL, integers only. Group 0: the rules,
/// the tile pool's words and parameters, the point tile, the frame's jobs (two `vec4<u32>` a
/// chunk: tile slot, chunk x, chunk z, instance slot; offset in the cell x and z, the chunk's
/// hash, the slot's capacity), the instances and the `draw_indirect` arguments.
pub fn scatter_wgsl() -> String {
    format!(
        "const TILE_WORDS: u32 = {}u;\nconst WEIGHTS_AT: u32 = {}u;\nconst QUADS_AT: u32 = {}u;\nconst SPLINES_AT: u32 = {}u;\nconst RULES_HEADER: u32 = {}u;\nconst RULE_WORDS: u32 = {}u;\n{SCATTER_WGSL}",
        GroundCoverTile::WORDS,
        GroundCoverTile::WEIGHTS_AT,
        GroundCoverTile::QUADS_AT,
        GroundCoverTile::SPLINES_AT,
        GROUND_COVER_RULES_HEADER,
        GROUND_COVER_RULE_WORDS,
    )
}

/// The scatter's body; [`scatter_wgsl`] puts the layout constants in front of it.
pub const SCATTER_WGSL: &str = r#"
struct Job {
    a: vec4<u32>,
    b: vec4<u32>,
};
@group(0) @binding(0) var<storage, read> rules: array<u32>;
@group(0) @binding(1) var<storage, read> tiles: array<u32>;
@group(0) @binding(2) var<storage, read> tile_params: array<u32>;
@group(0) @binding(3) var<storage, read> points: array<u32>;
@group(0) @binding(4) var<storage, read> jobs: array<Job>;
@group(0) @binding(5) var<storage, read_write> instances: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read_write> args: array<atomic<u32>>;

const SAMPLES: u32 = 129u;
const QUADS: u32 = 128u;
const RULE_HEADER: u32 = 8u;
const CURVE_WORDS: u32 = 33u;

var<private> tile_base: u32;

fn fmix32(x: u32) -> u32 {
    var h = x;
    h = h ^ (h >> 16u);
    h = h * 0x85ebca6bu;
    h = h ^ (h >> 13u);
    h = h * 0xc2b2ae35u;
    return h ^ (h >> 16u);
}

fn hash2(a: u32, b: u32) -> u32 {
    return fmix32(a ^ fmix32(b + 0x9e3779b9u));
}

fn height(i: u32, j: u32) -> i32 {
    let k = j * SAMPLES + i;
    let w = tiles[tile_base + k / 2u];
    return i32(select(w >> 16u, w & 0xffffu, (k & 1u) == 0u));
}

fn weight(slot: u32, i: u32, j: u32) -> u32 {
    let w = tiles[tile_base + WEIGHTS_AT + (slot / 4u) * SAMPLES * SAMPLES + j * SAMPLES + i];
    return (w >> (8u * (slot % 4u))) & 255u;
}

fn spline_at(i: u32, j: u32, shift: u32) -> u32 {
    return (tiles[tile_base + SPLINES_AT + j * SAMPLES + i] >> shift) & 255u;
}

fn slot_of(pbase: u32, id: u32) -> u32 {
    for (var k = 0u; k < 8u; k = k + 1u) {
        if (((tile_params[pbase + 3u + k / 4u] >> (8u * (k % 4u))) & 255u) == id) {
            return k;
        }
    }
    return 255u;
}

fn curve_at(base: u32, x: i32) -> i32 {
    let n = rules[base];
    if (n == 0u) {
        return 32768;
    }
    if (x <= bitcast<i32>(rules[base + 1u])) {
        return bitcast<i32>(rules[base + 2u]);
    }
    for (var k = 0u; k + 1u < n; k = k + 1u) {
        let x0 = bitcast<i32>(rules[base + 1u + 2u * k]);
        let x1 = bitcast<i32>(rules[base + 3u + 2u * k]);
        if (x < x1) {
            var span = bitcast<u32>(x1 - x0);
            var dx = bitcast<u32>(x - x0);
            loop {
                if (span < 65536u) {
                    break;
                }
                span = span >> 1u;
                dx = dx >> 1u;
            }
            let t = bitcast<i32>((dx << 15u) / max(span, 1u));
            let y0 = bitcast<i32>(rules[base + 2u + 2u * k]);
            let y1 = bitcast<i32>(rules[base + 4u + 2u * k]);
            return y0 + (((y1 - y0) * t) >> 15u);
        }
    }
    return bitcast<i32>(rules[base + 2u * n]);
}

fn noise_axis(v: u32, period: u32) -> vec2<u32> {
    let cell = v / period;
    var span = period;
    var rem = v % period;
    loop {
        if (span < 2097152u) {
            break;
        }
        span = span >> 1u;
        rem = rem >> 1u;
    }
    let f = (rem << 10u) / span;
    return vec2<u32>(cell, (((f * f) >> 10u) * (3072u - 2u * f)) >> 10u);
}

fn noise_value(seed: u32, x: u32, z: u32) -> i32 {
    return i32(hash2(hash2(seed, x), z) & 0xffffu) - 32768;
}

fn noise_lerp(a: i32, b: i32, t: i32) -> i32 {
    return a + (((b - a) * t) >> 10u);
}

fn value_noise(seed: u32, period: u32, wx: u32, wz: u32) -> i32 {
    let ax = noise_axis(wx, period);
    let az = noise_axis(wz, period);
    let sx = i32(ax.y);
    let sz = i32(az.y);
    let near = noise_lerp(noise_value(seed, ax.x, az.x), noise_value(seed, ax.x + 1u, az.x), sx);
    let far = noise_lerp(noise_value(seed, ax.x, az.x + 1u), noise_value(seed, ax.x + 1u, az.x + 1u), sx);
    return noise_lerp(near, far, sz);
}

@compute @workgroup_size(64)
fn cs_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let job = jobs[gid.y];
    let index = gid.x;
    if (index >= job.b.w) {
        return;
    }
    tile_base = job.a.x * TILE_WORDS;
    let pbase = job.a.x * 8u;
    let packed = points[index];
    let px = packed & 0xffffu;
    let pz = packed >> 16u;
    let spacing = tile_params[pbase + 2u];
    let lx = job.b.x + px;
    let lz = job.b.y + pz;
    let qi = lx / spacing;
    let qj = lz / spacing;
    if (qi >= QUADS || qj >= QUADS) {
        return;
    }
    let fx = ((lx % spacing) << 10u) / spacing;
    let fz = ((lz % spacing) << 10u) / spacing;
    let quad = tiles[tile_base + QUADS_AT + qj * QUADS + qi];
    if ((quad & 0x8000u) != 0u) {
        return;
    }
    let fxi = i32(fx);
    let fzi = i32(fz);
    var hq: i32;
    var slope: u32;
    if (fx + fz <= 1024u) {
        let h00 = height(qi, qj);
        hq = h00 * 1024 + fxi * (height(qi + 1u, qj) - h00) + fzi * (height(qi, qj + 1u) - h00);
        slope = quad & 0x7fffu;
    } else {
        let h11 = height(qi + 1u, qj + 1u);
        hq = h11 * 1024 - (1024 - fxi) * (h11 - height(qi, qj + 1u)) - (1024 - fzi) * (h11 - height(qi + 1u, qj));
        slope = quad >> 16u;
    }
    let y = bitcast<i32>(tile_params[pbase]) + (hq >> tile_params[pbase + 1u]);
    let draw = hash2(job.b.z, index);
    let u = draw & 0xffffu;
    let wx = job.a.y * 65536u + px;
    let wz = job.a.z * 65536u + pz;
    var sum = 0u;
    let count = rules[0];
    for (var r = 0u; r < count; r = r + 1u) {
        let rb = RULES_HEADER + r * RULE_WORDS;
        let info = rules[rb + 1u];
        var chance = rules[rb];
        let layers = (info >> 16u) & 255u;
        if (layers > 0u) {
            var best = 0;
            for (var k = 0u; k < layers; k = k + 1u) {
                let id = (rules[rb + 5u] >> (8u * k)) & 255u;
                let slot = slot_of(pbase, id);
                var wq = 0;
                if (slot != 255u) {
                    let a = weight(slot, qi, qj) * (1024u - fx) + weight(slot, qi + 1u, qj) * fx;
                    let b = weight(slot, qi, qj + 1u) * (1024u - fx) + weight(slot, qi + 1u, qj + 1u) * fx;
                    wq = i32((a * (1024u - fz) + b * fz) >> 10u);
                }
                best = max(best, curve_at(rb + RULE_HEADER + k * CURVE_WORDS, wq));
            }
            chance = (chance * u32(best)) >> 15u;
        }
        chance = (chance * u32(curve_at(rb + RULE_HEADER + 4u * CURVE_WORDS, i32(slope)))) >> 15u;
        chance = (chance * u32(curve_at(rb + RULE_HEADER + 5u * CURVE_WORDS, y))) >> 15u;
        if (((info >> 24u) & 1u) != 0u) {
            let n = value_noise(rules[rb + 3u], rules[rb + 4u], wx, wz);
            chance = (chance * u32(curve_at(rb + RULE_HEADER + 6u * CURVE_WORDS, n))) >> 15u;
        }
        if (((info >> 25u) & 1u) != 0u) {
            let shift = 8u * ((info >> 26u) & 3u);
            let a = spline_at(qi, qj, shift) * (1024u - fx) + spline_at(qi + 1u, qj, shift) * fx;
            let b = spline_at(qi, qj + 1u, shift) * (1024u - fx) + spline_at(qi + 1u, qj + 1u, shift) * fx;
            let d = i32((a * (1024u - fz) + b * fz) >> 10u);
            chance = (chance * u32(curve_at(rb + RULE_HEADER + 7u * CURVE_WORDS, d))) >> 15u;
        }
        sum = sum + chance;
        if (u < sum) {
            let look = hash2(draw, rules[rb + 2u]);
            let at = atomicAdd(&args[job.a.w * 4u + 1u], 1u);
            instances[job.a.w * job.b.w + at] = vec4<u32>(
                px | (pz << 16u),
                bitcast<u32>(y),
                (info & 0xffffu) | (look & 0xffff0000u),
                hash2(look, 0x51edu),
            );
            return;
        }
    }
}
"#;

/// The tuft: group 1 holds the instances, each slot's chunk corner relative to the scene
/// origin, the type table, the draw uniform and the wind volume. Instance `i` of the draw is in
/// slot `i / capacity` (the draw's first instance is the slot's start).
const DRAW_WGSL: &str = r#"
struct GcDraw {
    // xyz: the one wind in m/s; w: 1 when the volume is read.
    wind: vec4<f32>,
    // The volume's minimum corner relative to the scene origin.
    wind_min: vec4<f32>,
    // Texels a metre along each axis.
    wind_scale: vec4<f32>,
    // x: distance in metres; y: a slot's capacity, as bits.
    info: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> gc_instances: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> gc_origins: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read> gc_types: array<vec4<f32>>;
@group(1) @binding(3) var<uniform> u_gc: GcDraw;
@group(1) @binding(4) var gc_wind_tex: texture_3d<f32>;

const GC_TAU: f32 = 6.2831853;

struct GcOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) colour: vec3<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
};

// The wind and gust at `x` (relative to the scene origin), as euc_vfx reads the volume.
fn gc_wind(x: vec3<f32>) -> vec4<f32> {
    if (u_gc.wind.w == 0.0) {
        return vec4<f32>(u_gc.wind.xyz, 0.0);
    }
    let top = vec3<f32>(textureDimensions(gc_wind_tex)) - vec3<f32>(1.0);
    let g = clamp((x - u_gc.wind_min.xyz) * u_gc.wind_scale.xyz - vec3<f32>(0.5), vec3<f32>(0.0), top);
    let i0 = vec3<i32>(floor(g));
    let i1 = min(i0 + vec3<i32>(1), vec3<i32>(top));
    let f = g - floor(g);
    let c000 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i0.y, i0.z), 0);
    let c100 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i0.y, i0.z), 0);
    let c010 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i1.y, i0.z), 0);
    let c110 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i1.y, i0.z), 0);
    let c001 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i0.y, i1.z), 0);
    let c101 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i0.y, i1.z), 0);
    let c011 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i1.y, i1.z), 0);
    let c111 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i1.y, i1.z), 0);
    let near = mix(mix(c000, c100, f.x), mix(c010, c110, f.x), f.y);
    let far = mix(mix(c001, c101, f.x), mix(c011, c111, f.x), f.y);
    return mix(near, far, f.z);
}

// ground_cover_sway in WGSL.
fn gc_sway(wind: vec3<f32>, gust: f32, stiffness: f32, t: f32, phase: f32) -> vec2<f32> {
    let flat = wind.xz;
    let speed = length(flat);
    if (!(speed > 1e-4) || speed > 1e30) {
        return vec2<f32>(0.0);
    }
    let s = max(stiffness, 0.1);
    let lean = speed / (speed + s);
    let g = abs(gust);
    let flutter = g / (g + s);
    let a = sin(GC_TAU * (0.7 * t + phase));
    let b = sin(GC_TAU * (1.9 * t + 1.7 * phase));
    return flat / speed * (lean * (1.0 + a / 6.0) + flutter * b / 3.0);
}

fn gc_hidden() -> GcOut {
    var out: GcOut;
    out.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = out.clip;
    out.normal = vec3<f32>(0.0, 1.0, 0.0);
    out.colour = vec3<f32>(0.0);
    return out;
}

@vertex
fn vs_ground_cover(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> GcOut {
    let capacity = max(bitcast<u32>(u_gc.info.y), 1u);
    let slot = instance / capacity;
    let p = gc_instances[instance];
    let kind = p.z & 0xffffu;
    let t0 = gc_types[kind * 3u];
    let t1 = gc_types[kind * 3u + 1u];
    let t2 = gc_types[kind * 3u + 2u];
    let corner = gc_origins[slot].xyz;
    let base = vec3<f32>(
        corner.x + f32(p.x & 0xffffu) / 1024.0,
        corner.y + f32(bitcast<i32>(p.y)) / 1024.0,
        corner.z + f32(p.x >> 16u) / 1024.0,
    );
    let distance = length((base - u_view.camera_pos.xyz).xz);
    let cull = t0.w;
    let threshold = f32(p.w & 0xffffu) / 65536.0;
    if (!(cull > 0.0) || !(distance < cull) || t0.x <= 0.0) {
        return gc_hidden();
    }
    let fade = clamp((distance / cull - 0.6) / 0.4, 0.0, 1.0);
    if (threshold < fade) {
        return gc_hidden();
    }
    let scale = mix(t1.w, t2.w, f32(p.z >> 24u) / 255.0) * (1.0 - 0.5 * fade);
    let height = t0.x * scale;
    let width = t0.y * scale;

    let blade = vertex / 15u;
    let tv = vertex % 15u;
    let tri = tv / 3u;
    let c = tv % 3u;
    var side = 0.0;
    var level = 0u;
    if (tri < 4u) {
        let seg = tri / 2u;
        if (tri % 2u == 0u) {
            // (L_s, R_s, L_s+1)
            side = select(select(-1.0, 1.0, c == 1u), -1.0, c == 2u);
            level = seg + select(0u, 1u, c == 2u);
        } else {
            // (R_s, R_s+1, L_s+1)
            side = select(1.0, -1.0, c == 2u);
            level = seg + select(0u, 1u, c != 0u);
        }
    } else {
        // (L_2, R_2, tip)
        side = select(select(-1.0, 1.0, c == 1u), 0.0, c == 2u);
        level = select(2u, 3u, c == 2u);
    }
    let h = f32(level) / 3.0;
    let yaw = f32((p.z >> 16u) & 255u) / 256.0 * GC_TAU + f32(blade) * GC_TAU / 6.0;
    let across = vec3<f32>(cos(yaw), 0.0, sin(yaw));
    let facing = vec3<f32>(-sin(yaw), 0.0, cos(yaw));
    let spread = f32(blade) * 2.1 + f32((p.w >> 24u) & 255u) / 40.0;
    let root = base + vec3<f32>(cos(spread), 0.0, sin(spread)) * width * 1.5;
    let wind = gc_wind(base + vec3<f32>(0.0, height * 0.5, 0.0));
    let phase = f32((p.w >> 16u) & 255u) / 256.0;
    let sway = gc_sway(wind.xyz, wind.w, t0.z, u_view.params.z, phase);
    let bend = sway * h * h * height;
    let rise = height * h / sqrt(1.0 + dot(sway, sway));
    let world = root + across * side * 0.5 * width * (1.0 - h) + vec3<f32>(bend.x, rise, bend.y);

    var out: GcOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(world, 1.0);
    out.normal = normalize(mix(facing, vec3<f32>(0.0, 1.0, 0.0), 0.6));
    let tint = 0.85 + 0.3 * f32((p.w >> 8u) & 255u) / 255.0;
    out.colour = mix(t1.xyz, t2.xyz, h) * tint;
    return out;
}

struct GcGBuffer {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

fn gc_oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

fn gc_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    return select(gc_oct_wrap(p), p, n.z >= 0.0);
}

@fragment
fn fs_ground_cover(in: GcOut, @builtin(front_facing) front: bool) -> GcGBuffer {
    var n = normalize(in.normal);
    if (!front) {
        n = vec3<f32>(-n.x, n.y, -n.z);
    }
    var out: GcGBuffer;
    out.albedo = vec4<f32>(in.colour, 1.0);
    // Rough, not metallic; the standard model (word 0); no instance of the GPU scene.
    out.normal_material = vec4<f32>(gc_oct_encode(n), 0.85, 0.0);
    out.emissive = vec4<f32>(0.0);
    let cur = in.cur_clip.xy / in.cur_clip.w;
    let prev = in.prev_clip.xy / in.prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    out.ids = 0u;
    return out;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(euc_math::DVec3::new(x, 0.0, z))
    }

    #[test]
    fn sway_leans_downwind_more_in_stronger_wind_and_less_when_stiff() {
        assert_eq!(
            ground_cover_sway(Vec3::ZERO, 3.0, 6.0, 1.0, 0.2),
            Vec2::ZERO
        );
        assert_eq!(
            ground_cover_sway(Vec3::new(f32::NAN, 0.0, 0.0), 0.0, 6.0, 1.0, 0.2),
            Vec2::ZERO
        );
        // Steady wind, no gust, at a time the breathing is zero: exactly the lean.
        let s = ground_cover_sway(Vec3::new(6.0, 4.0, 0.0), 0.0, 6.0, 0.0, 0.0);
        assert!((s - Vec2::new(0.5, 0.0)).length() < 1e-6, "{s:?}");
        let mut last = 0.0;
        for speed in [1.0, 3.0, 6.0, 12.0, 40.0] {
            let s = ground_cover_sway(Vec3::new(0.0, 0.0, -speed), 0.0, 6.0, 0.0, 0.0);
            assert!(s.x.abs() < 1e-6 && s.y < -last, "{speed}: {s:?}");
            last = -s.y;
            assert!(last < 1.0);
            let stiff = ground_cover_sway(Vec3::new(0.0, 0.0, -speed), 0.0, 20.0, 0.0, 0.0);
            assert!(-stiff.y < last);
        }
        // Over time it breathes about the lean, and a gust widens the swing.
        let swing = |gust: f32| {
            (0..200)
                .map(|k| ground_cover_sway(Vec3::X * 6.0, gust, 6.0, k as f32 * 0.037, 0.3).x)
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let (calm, gusty) = (swing(0.0), swing(8.0));
        assert!(calm.0 > 0.0 && calm.1 < 0.6);
        assert!(gusty.1 - gusty.0 > calm.1 - calm.0 + 0.2);
    }

    #[test]
    fn tufts_fade_out_between_sixty_and_one_hundred_percent_of_the_cull_distance() {
        assert_eq!(ground_cover_fade(10.0, 80.0, 0.0), Some(1.0));
        assert_eq!(ground_cover_fade(48.0, 80.0, 0.0), Some(1.0));
        assert_eq!(ground_cover_fade(80.0, 80.0, 1.0), None);
        assert_eq!(ground_cover_fade(10.0, 0.0, 1.0), None);
        // Half way into the fade: half the tufts (by threshold) remain, at three quarters size.
        assert_eq!(ground_cover_fade(64.0, 80.0, 0.49), None);
        assert_eq!(ground_cover_fade(64.0, 80.0, 0.51), Some(0.75));
        let kept = (0..1000)
            .filter(|k| ground_cover_fade(72.0, 80.0, *k as f32 / 1000.0).is_some())
            .count();
        assert!((240..=260).contains(&kept), "{kept}");
    }

    #[test]
    fn the_ring_is_nearest_first_and_kept_with_hysteresis() {
        let g = grid();
        let r = ring(&g, at(10.0, 10.0), 96.0);
        // The chunk under the eye first, then by distance.
        assert_eq!(r[0].0, GroundCoverChunk::containing(at(10.0, 10.0), &g));
        assert_eq!(r[0].1, 0.0);
        assert!(r.windows(2).all(|w| w[0].1 <= w[1].1));
        assert!(r
            .iter()
            .all(|(c, d)| *d <= 96.0 && chunk_distance(*c, &g, 10.0, 10.0) == *d));
        assert!(r.len() <= slots_for(96.0, GROUND_COVER_CHUNK_M) as usize);
        // Every chunk within the radius is there.
        let n = ring(&g, at(10.0, 10.0), 500.0)
            .iter()
            .filter(|(_, d)| *d <= 96.0)
            .count();
        assert_eq!(n, r.len());

        let rules = GroundCoverRules::new(1, &[], &[]).unwrap();
        let f = GroundCoverFeature::new(g, rules, Vec::new()).unwrap();
        assert_eq!(f.keep_radius(), 80.0 + RING_MARGIN_M + RING_KEEP_M);
        // A grid whose leaf is not whole chunks is refused.
        let odd = GridDesc::new(96.0, 3, 4, 64.0).unwrap();
        let rules = GroundCoverRules::new(1, &[], &[]).unwrap();
        assert!(GroundCoverFeature::new(odd, rules, Vec::new()).is_err());
    }

    #[test]
    fn competitive_modes_clamp_the_distance_and_the_density() {
        let rules = GroundCoverRules::new(1, &[], &[]).unwrap();
        let mut f =
            GroundCoverFeature::new(GridDesc::new(128.0, 3, 4, 64.0).unwrap(), rules, Vec::new())
                .unwrap();
        assert!(f.settings().contains(&COMPETITIVE));
        assert!(f.apply_setting(GROUND_COVER_DISTANCE, &SettingValue::Int(40)));
        assert!(f.apply_setting(GROUND_COVER_DENSITY, &SettingValue::Float(0.25)));
        assert_eq!((f.distance_m(), f.density_scale()), (40.0, 0.25));
        // On: at least 80 m and the full density, whatever the two settings say.
        assert!(f.apply_setting(COMPETITIVE, &SettingValue::Bool(true)));
        assert!(f.competitive());
        assert_eq!((f.distance_m(), f.density_scale()), (80.0, 1.0));
        assert!(f.apply_setting(GROUND_COVER_DENSITY, &SettingValue::Float(0.0)));
        assert!(f.apply_setting(GROUND_COVER_DISTANCE, &SettingValue::Int(20)));
        assert_eq!((f.distance_m(), f.density_scale()), (80.0, 1.0));
        // Further than the clamp, and a denser scale, are a machine's own business only off.
        assert!(f.apply_setting(GROUND_COVER_DISTANCE, &SettingValue::Int(120)));
        assert!(f.apply_setting(GROUND_COVER_DENSITY, &SettingValue::Float(2.0)));
        assert_eq!((f.distance_m(), f.density_scale()), (120.0, 1.0));
        // Off again: what was asked.
        assert!(f.apply_setting(COMPETITIVE, &SettingValue::Bool(false)));
        assert_eq!((f.distance_m(), f.density_scale()), (120.0, 2.0));
        assert!(!f.apply_setting(COMPETITIVE, &SettingValue::Float(1.0)));
        assert!(!f.apply_setting("foliage.other", &SettingValue::Float(1.0)));
    }

    #[test]
    fn the_shader_meets_the_layout_it_is_given() {
        let s = scatter_wgsl();
        assert!(s.contains(&format!(
            "const TILE_WORDS: u32 = {}u;",
            GroundCoverTile::WORDS
        )));
        assert!(s.contains("fn cs_scatter("));
        assert!(s.contains(&format!(
            "const SPLINES_AT: u32 = {}u;",
            GroundCoverTile::SPLINES_AT
        )));
        // No float type in the scatter: every decision is in integers.
        assert!(!s.contains("f32"), "the scatter must not use floats");
        assert!(
            DRAW_WGSL.contains("fn vs_ground_cover(") && DRAW_WGSL.contains("fn fs_ground_cover(")
        );
    }
}
