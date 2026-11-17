//! The terrain render feature: a GPU pool of resident tiles and one instanced draw of CDLOD
//! patches for each view.

use std::collections::BTreeMap;

use euc_ecs::World;
use euc_math::WorldPos;
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{ready_pipeline, GBUFFER_MODEL_WGSL};
use euc_renderer::shaders::VIEW_WGSL;
use euc_renderer::{
    gbuffer_uses, BuildContext, InsertionPoint, Mat4Ext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, RenderWorld, ResourceUse, UseKind, View, ViewKind, GBUFFER_ALBEDO,
    GBUFFER_COLORS, GBUFFER_DEPTH, SHADOW_DEPTH,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, CullMode, DepthState, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, RasterState, SampleKind,
    ShaderStages, StoreOp, Texture, TextureAspect, TextureDesc, TextureRegion, TextureUsage,
    ViewDimension,
};
use euc_terrain::{
    HeightfieldTile, Terrain, TerrainLayer, TerrainLayerId, MAX_TILE_LAYERS, MAX_WORLD_LAYERS,
    TILE_RESOLUTION,
};
use euc_world::{CellId, GridDesc};

use crate::select::{select_patches, LodConfig, Patch, PatchSource};
use crate::shader::{PATCH_VERTICES, TERRAIN_WGSL};

/// The G-buffer pass's name: its GPU time is the terrain budget's `terrain.draw`.
pub const TERRAIN_PASS: &str = "terrain.draw";
/// The depth pass's name on shadow views.
pub const TERRAIN_SHADOW_PASS: &str = "terrain.shadow_depth";

const LOD_RANGES_M: &str = "terrain.lod_ranges_m";
const MORPH_RATIO: &str = "terrain.morph_ratio";
const TILE_POOL_SLOTS: &str = "terrain.tile_pool_slots";
/// The settings the feature reads.
pub const KEYS: &[&str] = &[LOD_RANGES_M, MORPH_RATIO, TILE_POOL_SLOTS];

const TILE: u32 = TILE_RESOLUTION as u32;
const TILE_QUADS: u32 = TILE - 1;
/// Most window cells per side: the tile table's size.
const MAX_WINDOW_CELLS: i64 = 128;
/// Most patches drawn in one frame, over all views.
const MAX_PATCHES: usize = 16_384;
const NO_TILE: u32 = u32::MAX;
const PARAMS_BYTES: u64 = 80;
const LAYER_BYTES: u64 = MAX_WORLD_LAYERS as u64 * 32;

/// What the terrain pass shows in place of the ground's colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TerrainDebugView {
    #[default]
    Off,
    /// Each patch in the colour of its level of detail.
    Lod,
    /// The weights of each tile's first three layer slots as red, green and blue.
    Weights,
}

/// How the feature is set up. Settings applied before it is added to a renderer override
/// these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainRenderConfig {
    /// Tiles the GPU pool holds (`terrain.tile_pool_slots`). Fixed once the feature is
    /// registered.
    pub pool_slots: u32,
    pub lod: LodConfig,
    pub debug_view: TerrainDebugView,
}

impl Default for TerrainRenderConfig {
    fn default() -> Self {
        TerrainRenderConfig {
            pool_slots: 1024,
            lod: LodConfig::default(),
            debug_view: TerrainDebugView::Off,
        }
    }
}

/// A tile in the pool.
#[derive(Clone, Copy, Debug)]
struct Pooled {
    slot: u32,
    revision: u64,
    /// World height of quantised 0 and metres per step.
    offset_m: f64,
    scale_m: f64,
    /// Lowest and highest world height.
    min_m: f64,
    max_m: f64,
    /// The tile's layer slots, unused ones the unused marker.
    layer_ids: [TerrainLayerId; MAX_TILE_LAYERS],
}

/// A tile's texels on their way to the pool.
struct Upload {
    slot: u32,
    heights: Vec<u8>,
    normals: Vec<u8>,
    quads: Vec<u8>,
    /// The two weight planes, one after the other.
    weights: Vec<u8>,
}

struct Gpu {
    gbuffer: PipelineHandle,
    depth: PipelineHandle,
    layout: BindGroupLayout,
    heights: Texture,
    normals: Texture,
    quads: Texture,
    weights: [Texture; 2],
    layers: Buffer,
    params: Buffer,
    patches: Buffer,
    table: Buffer,
    slots: Buffer,
    pool_slots: u32,
}

/// This frame's window of terrain around the eye.
#[derive(Clone, Copy, Debug, Default)]
struct Window {
    /// False when there is nothing to draw this frame.
    live: bool,
    /// Cells per side.
    cells: i32,
    /// The anchor corner relative to the scene origin, on the ground plane.
    anchor: [f32; 3],
    /// The eye levels of detail are measured from, relative to the anchor.
    eye: [f32; 3],
    spacing_m: f32,
}

/// Draws the resident tiles of a [`Terrain`] with continuous levels of detail (CDLOD).
///
/// [`TerrainFeature::sync`] mirrors the terrain's tiles into a pool of GPU textures: one
/// array layer per tile for heights, normals and quad flags. Each frame the feature picks a
/// window of cells around the main view, and for each view selects patches on the CPU into
/// a reused buffer and draws them in one instanced call, into the G-buffer at
/// [`TERRAIN_PASS`] or into the shadow depth at [`TERRAIN_SHADOW_PASS`]. Nothing is
/// allocated per frame once the buffers have grown.
pub struct TerrainFeature {
    config: TerrainRenderConfig,
    grid: GridDesc,
    pooled: BTreeMap<CellId, Pooled>,
    free_slots: Vec<u32>,
    next_slot: u32,
    uploads: Vec<Upload>,
    /// The world's layer table, as of the last sync.
    layers: Vec<TerrainLayer>,
    seen_revision: Option<u64>,
    dropped: u64,
    gpu: Option<Gpu>,
    window: Window,
    /// Height bounds of each window cell relative to the scene origin, row by row.
    cell_bounds: Vec<Option<(f32, f32)>>,
    patches: Vec<Patch>,
    bytes: Vec<u8>,
    patch_cursor: usize,
    patches_drawn: u64,
}

impl TerrainFeature {
    pub fn new(config: TerrainRenderConfig) -> TerrainFeature {
        TerrainFeature {
            config,
            grid: GridDesc::default(),
            pooled: BTreeMap::new(),
            free_slots: Vec::new(),
            next_slot: 0,
            uploads: Vec::new(),
            layers: Vec::new(),
            seen_revision: None,
            dropped: 0,
            gpu: None,
            window: Window::default(),
            cell_bounds: Vec::new(),
            patches: Vec::new(),
            bytes: Vec::new(),
            patch_cursor: 0,
            patches_drawn: 0,
        }
    }

    pub fn config(&self) -> &TerrainRenderConfig {
        &self.config
    }

    pub fn set_lod(&mut self, lod: LodConfig) {
        self.config.lod = lod;
    }

    pub fn set_debug_view(&mut self, view: TerrainDebugView) {
        self.config.debug_view = view;
    }

    /// Tiles in the pool.
    pub fn pooled_tiles(&self) -> usize {
        self.pooled.len()
    }

    /// Resident tiles the pool had no slot for at the last sync.
    pub fn dropped_tiles(&self) -> u64 {
        self.dropped
    }

    /// Brings the pool in line with `terrain`'s resident tiles. Does nothing when the
    /// terrain has not changed since the last call; `extract` calls it with the world's
    /// `Terrain` resource.
    pub fn sync(&mut self, terrain: &Terrain) {
        if self.seen_revision == Some(terrain.revision()) && self.grid == *terrain.grid() {
            return;
        }
        self.seen_revision = Some(terrain.revision());
        self.grid = *terrain.grid();
        if self.layers != terrain.layers() {
            self.layers = terrain.layers().to_vec();
        }
        // Tiles that left or were replaced give their slots back.
        let stale: Vec<CellId> = self
            .pooled
            .iter()
            .filter(|(cell, pooled)| terrain.tile_revision(**cell) != Some(pooled.revision))
            .map(|(cell, _)| *cell)
            .collect();
        for cell in stale {
            if let Some(pooled) = self.pooled.remove(&cell) {
                self.free_slots.push(pooled.slot);
                self.uploads.retain(|upload| upload.slot != pooled.slot);
            }
        }
        self.dropped = 0;
        for cell in terrain.resident_cells() {
            if self.pooled.contains_key(&cell) {
                continue;
            }
            let (Some(tile), Some(revision)) = (terrain.tile(cell), terrain.tile_revision(cell))
            else {
                continue;
            };
            let slot = match self.free_slots.pop() {
                Some(slot) => slot,
                None if self.next_slot < self.config.pool_slots => {
                    self.next_slot += 1;
                    self.next_slot - 1
                }
                None => {
                    self.dropped += 1;
                    continue;
                }
            };
            let (upload, low, high) = stage(tile, slot);
            self.uploads.push(upload);
            self.pooled.insert(
                cell,
                Pooled {
                    slot,
                    revision,
                    offset_m: tile.height_offset_m(),
                    scale_m: tile.height_scale_m(),
                    min_m: tile.height_offset_m() + f64::from(low) * tile.height_scale_m(),
                    max_m: tile.height_offset_m() + f64::from(high) * tile.height_scale_m(),
                    layer_ids: {
                        let mut ids = [TerrainLayerId::NONE; MAX_TILE_LAYERS];
                        ids[..tile.layer_ids().len()].copy_from_slice(tile.layer_ids());
                        ids
                    },
                },
            );
        }
    }

    /// Picks this frame's window around `eye` and fills the tile table and each slot's
    /// height parameters, all relative to the scene `origin`.
    fn place_window(&mut self, eye: WorldPos, origin: WorldPos, pool_slots: u32) -> bool {
        self.window.live = false;
        if self.pooled.is_empty() {
            return false;
        }
        let spacing = self.grid.leaf_size_m / f64::from(TILE_QUADS);
        let half = self.grid.world_half_extent_m;
        // The window is a whole number of coarsest nodes and of cells, centred on the node
        // (or cell) under the eye, reaching at least the last range each way.
        let lattice = i64::from(self.config.lod.top_node_samples()).max(i64::from(TILE_QUADS));
        let lattice_cells = lattice / i64::from(TILE_QUADS);
        let far = f64::from(self.config.lod.range_m(usize::MAX));
        let most = ((MAX_WINDOW_CELLS / lattice_cells - 1) / 2).max(1);
        let reach = ((far / (lattice as f64 * spacing)).ceil() as i64).clamp(1, most);
        let cells = ((2 * reach + 1) * lattice_cells).min(MAX_WINDOW_CELLS);
        let node_of = |v: f64| ((v + half) / spacing / lattice as f64).floor() as i64;
        let anchor_x = (node_of(eye.0.x) - reach) * lattice;
        let anchor_z = (node_of(eye.0.z) - reach) * lattice;
        let corner_x = anchor_x as f64 * spacing - half;
        let corner_z = anchor_z as f64 * spacing - half;
        self.window = Window {
            live: true,
            cells: cells as i32,
            anchor: [
                (corner_x - origin.0.x) as f32,
                0.0,
                (corner_z - origin.0.z) as f32,
            ],
            eye: [
                (eye.0.x - corner_x) as f32,
                (eye.0.y - origin.0.y) as f32,
                (eye.0.z - corner_z) as f32,
            ],
            spacing_m: spacing as f32,
        };

        let count = (cells * cells) as usize;
        self.cell_bounds.clear();
        self.cell_bounds.resize(count, None);
        // The table, then the slot parameters, in one scratch buffer.
        let table_bytes = count * 4;
        let slot_bytes = pool_slots as usize * 16;
        self.bytes.clear();
        self.bytes.resize(table_bytes + slot_bytes, 0);
        for entry in self.bytes[..table_bytes].as_chunks_mut::<4>().0 {
            entry.copy_from_slice(&NO_TILE.to_le_bytes());
        }
        let (anchor_cell_x, anchor_cell_z) = (
            anchor_x / i64::from(TILE_QUADS),
            anchor_z / i64::from(TILE_QUADS),
        );
        for (cell, pooled) in &self.pooled {
            let cx = i64::from(cell.x()) - anchor_cell_x;
            let cz = i64::from(cell.y()) - anchor_cell_z;
            let at = table_bytes + pooled.slot as usize * 16;
            let offset = (pooled.offset_m - origin.0.y) as f32;
            self.bytes[at..at + 4].copy_from_slice(&offset.to_le_bytes());
            self.bytes[at + 4..at + 8].copy_from_slice(&(pooled.scale_m as f32).to_le_bytes());
            // Each layer slot's place in the world's table, a byte each; 255 for an unused
            // slot or a layer the table lacks.
            for (slot, id) in pooled.layer_ids.iter().enumerate() {
                let index = self
                    .layers
                    .iter()
                    .position(|layer| layer.id == *id)
                    .map_or(u8::MAX, |index| index as u8);
                self.bytes[at + 8 + slot] = index;
            }
            if (0..cells).contains(&cx) && (0..cells).contains(&cz) {
                let index = (cz * cells + cx) as usize;
                self.bytes[index * 4..index * 4 + 4].copy_from_slice(&pooled.slot.to_le_bytes());
                self.cell_bounds[index] = Some((
                    (pooled.min_m - origin.0.y) as f32,
                    (pooled.max_m - origin.0.y) as f32,
                ));
            }
        }
        true
    }

    /// The layer table as the shader reads it: two rows of four floats a layer.
    fn layer_bytes(&self) -> [u8; LAYER_BYTES as usize] {
        let mut out = [0u8; LAYER_BYTES as usize];
        for (layer, rows) in self.layers.iter().zip(out.as_chunks_mut::<32>().0) {
            let values = [
                layer.base_color[0],
                layer.base_color[1],
                layer.base_color[2],
                layer.roughness,
                layer.height_blend_contrast,
                layer.tiling_m,
                0.0,
                0.0,
            ];
            for (chunk, value) in rows.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                *chunk = value.to_le_bytes();
            }
        }
        out
    }

    fn params_bytes(&self) -> [u8; PARAMS_BYTES as usize] {
        let mut out = [0u8; PARAMS_BYTES as usize];
        let lod = &self.config.lod;
        let mut floats = [0f32; 16];
        floats[..3].copy_from_slice(&self.window.anchor);
        floats[3] = self.window.spacing_m;
        floats[4..7].copy_from_slice(&self.window.eye);
        floats[7] = lod.morph_ratio();
        for (slot, range) in floats[8..].iter_mut().zip(lod.ranges_m()) {
            *slot = *range;
        }
        for (chunk, value) in out.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        let info = [
            lod.levels() as u32,
            self.window.cells as u32,
            match self.config.debug_view {
                TerrainDebugView::Off => 0,
                TerrainDebugView::Lod => 1,
                TerrainDebugView::Weights => 2,
            },
            0,
        ];
        for (chunk, value) in out[64..].as_chunks_mut::<4>().0.iter_mut().zip(info) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        out
    }
}

/// A tile's texels for the pool, and its lowest and highest quantised height. A hero tile
/// is drawn at the standard density: every fourth sample.
fn stage(tile: &HeightfieldTile, slot: u32) -> (Upload, u16, u16) {
    let n = usize::from(tile.resolution());
    let stride = (n - 1) / TILE_QUADS as usize;
    let side = TILE as usize;
    let mut heights = Vec::with_capacity(side * side * 2);
    let mut normals = Vec::with_capacity(side * side * 2);
    let (mut low, mut high) = (u16::MAX, 0);
    for j in 0..side {
        for i in 0..side {
            let at = j * stride * n + i * stride;
            let q = tile.heights()[at];
            low = low.min(q);
            high = high.max(q);
            heights.extend_from_slice(&q.to_le_bytes());
            normals.extend_from_slice(&tile.normals()[at].0.to_le_bytes());
        }
    }
    // A hero tile's finer samples can rise above and fall below the ones drawn; the bounds
    // only steer selection and culling, so the drawn samples' are enough.
    let quads_per_side = TILE_QUADS as usize;
    let mut quads = Vec::with_capacity(quads_per_side * quads_per_side);
    for qz in 0..quads_per_side {
        for qx in 0..quads_per_side {
            let (x, z) = ((qx * stride) as u16, (qz * stride) as u16);
            let material = tile.quad_material()[usize::from(z) * (n - 1) + usize::from(x)];
            quads.push(material | u8::from(tile.is_hole(x, z)) << 7);
        }
    }
    let mut weights = Vec::with_capacity(side * side * 8);
    for plane in 0..2 {
        let texels = tile.weights(plane);
        for j in 0..side {
            for i in 0..side {
                weights.extend_from_slice(&texels[j * stride * n + i * stride]);
            }
        }
    }
    (
        Upload {
            slot,
            heights,
            normals,
            quads,
            weights,
        },
        low,
        high,
    )
}

/// The window's height bounds and one view's frustum, for patch selection.
struct WindowSource<'a> {
    bounds: &'a [Option<(f32, f32)>],
    cells: i32,
    anchor: [f32; 3],
    planes: [[f32; 4]; 6],
}

impl PatchSource for WindowSource<'_> {
    fn height_bounds(&self, x: i32, z: i32, size: i32) -> Option<(f32, f32)> {
        let quads = TILE_QUADS as i32;
        let mut found: Option<(f32, f32)> = None;
        for cz in z.div_euclid(quads)..=(z + size - 1).div_euclid(quads) {
            for cx in x.div_euclid(quads)..=(x + size - 1).div_euclid(quads) {
                if !(0..self.cells).contains(&cx) || !(0..self.cells).contains(&cz) {
                    continue;
                }
                if let Some((low, high)) = self.bounds[(cz * self.cells + cx) as usize] {
                    found = Some(match found {
                        Some((l, h)) => (l.min(low), h.max(high)),
                        None => (low, high),
                    });
                }
            }
        }
        found
    }

    fn visible(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        // Against each plane, the corner of the box furthest along the plane's normal.
        self.planes.iter().all(|plane| {
            let mut distance = plane[3];
            for axis in 0..3 {
                let corner = if plane[axis] >= 0.0 {
                    max[axis]
                } else {
                    min[axis]
                };
                distance += plane[axis] * (corner + self.anchor[axis]);
            }
            distance >= 0.0
        })
    }
}

impl RenderFeature for TerrainFeature {
    fn name(&self) -> &'static str {
        "terrain"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify);
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            SHADOW_DEPTH,
            UseKind::Modify,
        ));
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let array = |sample| BindingType::SampledTexture {
            sample,
            dimension: ViewDimension::D2Array,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "terrain.data",
            vec![
                BindGroupLayoutEntry::new(0, stages, BindingType::UniformBuffer),
                BindGroupLayoutEntry::new(1, ShaderStages::VERTEX, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(2, stages, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(3, stages, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(4, ShaderStages::VERTEX, array(SampleKind::Uint)),
                BindGroupLayoutEntry::new(
                    5,
                    ShaderStages::FRAGMENT,
                    array(SampleKind::Float { filterable: false }),
                ),
                BindGroupLayoutEntry::new(
                    6,
                    ShaderStages::FRAGMENT,
                    array(SampleKind::Float { filterable: false }),
                ),
                BindGroupLayoutEntry::new(
                    7,
                    ShaderStages::FRAGMENT,
                    array(SampleKind::Float { filterable: false }),
                ),
                BindGroupLayoutEntry::new(
                    8,
                    ShaderStages::FRAGMENT,
                    array(SampleKind::Float { filterable: false }),
                ),
                BindGroupLayoutEntry::new(9, ShaderStages::FRAGMENT, BindingType::UniformBuffer),
            ],
        ))?;
        let source = format!("{VIEW_WGSL}{GBUFFER_MODEL_WGSL}{TERRAIN_WGSL}");
        let make = |label: &str, gbuffer: bool| {
            let mut desc =
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(&source, "vs_terrain"));
            desc.layouts = vec![ctx.view_layout, layout];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            if gbuffer {
                desc.fragment = Some(ctx.shaders.stage(&source, "fs_terrain"));
                desc.color_targets = vec![
                    ColorTarget::new(Format::Rgba8UnormSrgb),
                    ColorTarget::new(Format::Rgba16Float),
                    ColorTarget::new(Format::Rgba16Float),
                    ColorTarget::new(Format::Rg16Float),
                    ColorTarget::new(Format::R32Uint),
                ];
                desc.raster = RasterState {
                    cull: CullMode::Back,
                    ..RasterState::default()
                };
            } else {
                // Shadows see the ground from any side.
                desc.fragment = Some(ctx.shaders.stage(&source, "fs_terrain_depth"));
                desc.raster = RasterState {
                    cull: CullMode::None,
                    ..RasterState::default()
                };
            }
            ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let gbuffer = make("terrain.gbuffer", true)?;
        let depth = make("terrain.depth", false)?;

        // At least two layers, so the textures are arrays.
        let pool_slots = self.config.pool_slots.clamp(2, u32::from(u16::MAX));
        self.config.pool_slots = pool_slots;
        let pool = |label: &str, side: u32, format: Format| {
            device.create_texture(
                &TextureDesc::d2(
                    label,
                    side,
                    side,
                    format,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                )
                .with_layers(pool_slots as u16),
            )
        };
        let storage = |label: &str, size: u64| {
            device.create_buffer(&BufferDesc::new(
                label,
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
        };
        self.gpu = Some(Gpu {
            gbuffer,
            depth,
            layout,
            heights: pool("terrain.heights", TILE, Format::R16Uint)?,
            normals: pool("terrain.normals", TILE, Format::Rg8Unorm)?,
            quads: pool("terrain.quads", TILE_QUADS, Format::R8Unorm)?,
            weights: [
                pool("terrain.weights_a", TILE, Format::Rgba8Unorm)?,
                pool("terrain.weights_b", TILE, Format::Rgba8Unorm)?,
            ],
            layers: device.create_buffer(&BufferDesc::new(
                "terrain.layers",
                LAYER_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            params: device.create_buffer(&BufferDesc::new(
                "terrain.params",
                PARAMS_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            patches: storage("terrain.patches", MAX_PATCHES as u64 * 16)?,
            table: storage(
                "terrain.tile_table",
                (MAX_WINDOW_CELLS * MAX_WINDOW_CELLS * 4) as u64,
            )?,
            slots: storage("terrain.slots", u64::from(pool_slots) * 16)?,
            pool_slots,
        });
        Ok(())
    }

    fn extract(&mut self, world: &World, _out: &mut RenderWorld) {
        if let Some(terrain) = world.resource::<Terrain>() {
            self.sync(terrain);
        }
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let (heights, normals, quads) = (gpu.heights, gpu.normals, gpu.quads);
        let (weights, layers) = (gpu.weights, gpu.layers);
        let (params, table, slots, pool_slots) = (gpu.params, gpu.table, gpu.slots, gpu.pool_slots);
        for upload in self.uploads.drain(..) {
            if upload.slot >= pool_slots {
                continue;
            }
            let layer = |side: u32| TextureRegion {
                mip: 0,
                origin: [0, 0, upload.slot],
                extent: [side, side, 1],
                aspect: TextureAspect::All,
            };
            ctx.device
                .write_texture(heights, &layer(TILE), &upload.heights, Some(TILE * 2))?;
            ctx.device
                .write_texture(normals, &layer(TILE), &upload.normals, Some(TILE * 2))?;
            ctx.device
                .write_texture(quads, &layer(TILE_QUADS), &upload.quads, Some(TILE_QUADS))?;
            let plane_bytes = upload.weights.len() / 2;
            for (plane, texture) in weights.into_iter().enumerate() {
                ctx.device.write_texture(
                    texture,
                    &layer(TILE),
                    &upload.weights[plane * plane_bytes..][..plane_bytes],
                    Some(TILE * 4),
                )?;
            }
        }
        self.patch_cursor = 0;
        self.patches_drawn = 0;
        // Levels of detail are measured from the main view for every view of the frame, so
        // a shadow view draws the same surface the camera sees.
        let eye = ctx
            .views
            .iter()
            .find(|view| view.kind == ViewKind::Main)
            .or(ctx.views.first())
            .map(|view| view.position);
        let Some(eye) = eye else {
            self.window.live = false;
            return Ok(());
        };
        if !self.place_window(eye, ctx.scene.origin(), pool_slots) {
            return Ok(());
        }
        let table_bytes = (self.window.cells * self.window.cells) as usize * 4;
        ctx.device
            .write_buffer(table, 0, &self.bytes[..table_bytes])?;
        ctx.device
            .write_buffer(slots, 0, &self.bytes[table_bytes..])?;
        ctx.device.write_buffer(params, 0, &self.params_bytes())?;
        ctx.device.write_buffer(layers, 0, &self.layer_bytes())?;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if !self.window.live {
            return;
        }
        let shadow = view.kind == ViewKind::Shadow;
        if !shadow && graph.texture(GBUFFER_ALBEDO).is_none() {
            return;
        }
        let source = WindowSource {
            bounds: &self.cell_bounds,
            cells: self.window.cells,
            anchor: self.window.anchor,
            planes: (view.jitter_matrix() * view.view_proj(ctx.scene.origin())).frustum_planes(),
        };
        self.patches.clear();
        select_patches(
            &self.config.lod,
            self.window.spacing_m,
            self.window.eye,
            self.window.cells * TILE_QUADS as i32,
            &source,
            &mut self.patches,
        );
        let room = MAX_PATCHES - self.patch_cursor;
        self.patches.truncate(room);
        if self.patches.is_empty() {
            return;
        }
        self.bytes.clear();
        for patch in &self.patches {
            for word in [patch.x, patch.level as i32, patch.z, 0] {
                self.bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        let first = self.patch_cursor as u32;
        let count = self.patches.len() as u32;
        if ctx
            .device
            .write_buffer(gpu.patches, u64::from(first) * 16, &self.bytes)
            .is_err()
        {
            return;
        }
        self.patch_cursor += self.patches.len();
        self.patches_drawn += u64::from(count);

        let pipeline = if shadow { gpu.depth } else { gpu.gbuffer };
        let (layout, view_layout) = (gpu.layout, ctx.view_layout);
        let resources = vec![
            BindingResource::buffer(gpu.params),
            BindingResource::buffer(gpu.patches),
            BindingResource::buffer(gpu.table),
            BindingResource::buffer(gpu.slots),
            BindingResource::Texture(gpu.heights),
            BindingResource::Texture(gpu.normals),
            BindingResource::Texture(gpu.quads),
            BindingResource::Texture(gpu.weights[0]),
            BindingResource::Texture(gpu.weights[1]),
            BindingResource::buffer(gpu.layers),
        ];
        let name = if shadow {
            TERRAIN_SHADOW_PASS
        } else {
            TERRAIN_PASS
        };
        graph.add_pass(
            name,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                if shadow {
                    if let Some(depth) = pass.texture(SHADOW_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
                } else {
                    for (slot, name) in GBUFFER_COLORS.iter().enumerate() {
                        if let Some(target) = pass.texture(name) {
                            pass.color_target(slot as u8, target, LoadOp::Load, StoreOp::Store);
                        }
                    }
                    if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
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
                        &BindGroupDesc::sequential("terrain.data", layout, resources),
                    );
                    ctx.encoder.draw(PATCH_VERTICES, count, 0, first);
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        KEYS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            LOD_RANGES_M => {
                let parsed = value
                    .as_str()
                    .and_then(|text| LodConfig::parse(text, self.config.lod.morph_ratio()));
                if let Some(lod) = parsed {
                    self.config.lod = lod;
                }
                parsed.is_some()
            }
            MORPH_RATIO => match value.as_f64() {
                Some(ratio) => {
                    self.config.lod = self.config.lod.with_morph_ratio(ratio as f32);
                    true
                }
                None => false,
            },
            TILE_POOL_SLOTS => match value.as_f64() {
                Some(slots) => {
                    // The pool is made when the feature is registered: a later change
                    // waits for a restart.
                    if self.gpu.is_none() {
                        self.config.pool_slots = slots.clamp(256.0, 8192.0) as u32;
                    }
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("terrain.tiles_pooled", self.pooled.len() as u64),
            ("terrain.tiles_dropped", self.dropped),
            ("terrain.patches_drawn", self.patches_drawn),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DVec3, OctNormal16, Vec3};
    use euc_terrain::{TerrainLayerId, TileParts};

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    /// A tile whose quantised height at `(i, j)` is `height(i, j)`, in steps of 1/16 m from
    /// 10 m below zero.
    fn tile(
        cx: u32,
        cz: u32,
        resolution: u16,
        height: impl Fn(usize, usize) -> u16,
    ) -> HeightfieldTile {
        let n = usize::from(resolution);
        let q = n - 1;
        let mut heights = Vec::with_capacity(n * n);
        for j in 0..n {
            for i in 0..n {
                heights.push(height(i, j));
            }
        }
        let mut holes = vec![0u8; q * q / 8];
        holes[0] = 1;
        HeightfieldTile::new(TileParts {
            cell: CellId::new(0, cx, cz, 0).unwrap(),
            resolution,
            spacing_m: 128.0 / q as f32,
            height_scale_log2: -4,
            height_offset_steps: -160,
            heights,
            normals: vec![OctNormal16::encode(Vec3::Y); n * n],
            weights: vec![[0; 4]; 2 * n * n],
            layer_ids: vec![TerrainLayerId(1), TerrainLayerId(2)],
            holes,
            quad_material: vec![1; q * q],
        })
        .unwrap()
    }

    fn feature(pool_slots: u32) -> TerrainFeature {
        TerrainFeature::new(TerrainRenderConfig {
            pool_slots,
            ..TerrainRenderConfig::default()
        })
    }

    #[test]
    fn sync_mirrors_the_terrain_and_reuses_slots() {
        let mut terrain = Terrain::new(grid());
        let mut f = feature(8);
        f.sync(&terrain);
        assert_eq!(f.pooled_tiles(), 0);
        terrain
            .insert_tile(tile(8, 8, 129, |i, _| i as u16))
            .unwrap();
        terrain
            .insert_tile(tile(9, 8, 129, |_, j| j as u16))
            .unwrap();
        f.sync(&terrain);
        assert_eq!((f.pooled_tiles(), f.uploads.len()), (2, 2));
        let first = f.pooled[&CellId::new(0, 8, 8, 0).unwrap()];
        assert_eq!((first.min_m, first.max_m), (-10.0, -2.0));
        assert_eq!((first.offset_m, first.scale_m), (-10.0, 0.0625));
        // Nothing changed: nothing is staged again.
        f.uploads.clear();
        f.sync(&terrain);
        assert!(f.uploads.is_empty());
        // A replaced tile is staged again in a free slot; a removed one gives its slot up.
        terrain.insert_tile(tile(8, 8, 129, |_, _| 400)).unwrap();
        terrain.remove_tile(CellId::new(0, 9, 8, 0).unwrap());
        f.sync(&terrain);
        assert_eq!((f.pooled_tiles(), f.uploads.len()), (1, 1));
        let again = f.pooled[&CellId::new(0, 8, 8, 0).unwrap()];
        assert_eq!((again.min_m, again.max_m), (15.0, 15.0));
        assert!(again.slot < 2 && f.free_slots.len() == 1);
        assert_eq!(f.next_slot, 2);
    }

    #[test]
    fn a_full_pool_drops_tiles_and_counts_them() {
        let mut terrain = Terrain::new(grid());
        for cx in 0..5 {
            terrain.insert_tile(tile(cx, 0, 129, |_, _| 0)).unwrap();
        }
        let mut f = feature(3);
        f.sync(&terrain);
        assert_eq!((f.pooled_tiles(), f.dropped_tiles()), (3, 2));
        // Room appears when a pooled tile leaves.
        terrain.remove_tile(CellId::new(0, 0, 0, 0).unwrap());
        f.sync(&terrain);
        assert_eq!((f.pooled_tiles(), f.dropped_tiles()), (3, 1));
        let counters = f.counters();
        assert_eq!(counters[0], ("terrain.tiles_pooled", 3));
        assert_eq!(counters[1], ("terrain.tiles_dropped", 1));
    }

    #[test]
    fn tiles_are_staged_as_the_pool_stores_them() {
        let (upload, low, high) = stage(&tile(1, 1, 129, |i, j| (i + 2 * j) as u16), 5);
        assert_eq!(upload.slot, 5);
        assert_eq!((low, high), (0, 384));
        assert_eq!(upload.heights.len(), 129 * 129 * 2);
        assert_eq!(upload.normals.len(), 129 * 129 * 2);
        assert_eq!(upload.quads.len(), 128 * 128);
        // Both weight planes, four bytes a sample.
        assert_eq!(upload.weights.len(), 2 * 129 * 129 * 4);
        // Sample (3, 2) is 7, little-endian.
        assert_eq!(&upload.heights[(2 * 129 + 3) * 2..][..2], &[7, 0]);
        // Quad 0 is a hole in layer slot 1; the others are just slot 1.
        assert_eq!(&upload.quads[..2], &[0x81, 1]);
        // A hero tile is staged at every fourth sample.
        let (hero, _, high) = stage(&tile(1, 1, 513, |i, j| (i + 2 * j) as u16), 0);
        assert_eq!(hero.heights.len(), 129 * 129 * 2);
        assert_eq!(&hero.heights[(2 * 129 + 3) * 2..][..2], &[28, 0]);
        assert_eq!(high, 1536);
        assert_eq!(hero.quads.len(), 128 * 128);
        assert_eq!(hero.quads[0], 0x81);
    }

    #[test]
    fn the_window_is_whole_nodes_around_the_eye_relative_to_the_origin() {
        let mut terrain = Terrain::new(grid());
        terrain.insert_tile(tile(8, 8, 129, |_, _| 160)).unwrap();
        terrain.insert_tile(tile(3, 12, 129, |_, _| 0)).unwrap();
        let mut f = feature(4);
        // Three levels: the coarsest node is 128 samples, one cell; the last range 300 m.
        f.set_lod(LodConfig::new(&[50.0, 120.0, 300.0], 0.3).unwrap());
        f.sync(&terrain);
        let eye = WorldPos(DVec3::new(10.0, 30.0, 70.0));
        let origin = WorldPos(DVec3::new(8.0, 20.0, 64.0));
        assert!(f.place_window(eye, origin, 4));
        // The eye is in cell (8, 8); three cells each way.
        assert_eq!(f.window.cells, 7);
        assert_eq!(f.window.spacing_m, 1.0);
        // The anchor is the corner of cell (5, 5), at world (-384, -384).
        assert_eq!(f.window.anchor, [-392.0, 0.0, -448.0]);
        assert_eq!(f.window.eye, [394.0, 10.0, 454.0]);
        // Cell (8, 8) is window cell (3, 3); its tile is flat at world height 0.
        let slot = f.pooled[&CellId::new(0, 8, 8, 0).unwrap()].slot;
        let table_at = |index: usize| {
            u32::from_le_bytes(f.bytes[index * 4..index * 4 + 4].try_into().unwrap())
        };
        assert_eq!(table_at(3 * 7 + 3), slot);
        assert_eq!(table_at(0), NO_TILE);
        assert_eq!(f.cell_bounds[3 * 7 + 3], Some((-20.0, -20.0)));
        // Cell (3, 12) is outside the window: not in the table, but its slot still has its
        // height parameters.
        assert_eq!(f.cell_bounds.iter().flatten().count(), 1);
        let params = &f.bytes[49 * 4 + slot as usize * 16..][..8];
        assert_eq!(params[..4], (-30.0f32).to_le_bytes());
        assert_eq!(params[4..], 0.0625f32.to_le_bytes());
        // The uniform block: anchor, spacing, eye, ratio, ranges, then the counts.
        let block = f.params_bytes();
        assert_eq!(block[12..16], 1.0f32.to_le_bytes());
        assert_eq!(block[28..32], 0.3f32.to_le_bytes());
        assert_eq!(block[40..44], 300.0f32.to_le_bytes());
        assert_eq!(block[64..68], 3u32.to_le_bytes());
        assert_eq!(block[68..72], 7u32.to_le_bytes());
        // With no tiles there is no window.
        assert!(!feature(4).place_window(eye, origin, 4));
    }

    #[test]
    fn layers_reach_the_shader_by_their_place_in_the_worlds_table() {
        let mut terrain = Terrain::new(grid());
        // The test tile's layer slots are layers 1 and 2.
        terrain.insert_tile(tile(8, 8, 129, |_, _| 0)).unwrap();
        let rock = TerrainLayer {
            roughness: 0.6,
            height_blend_contrast: 0.25,
            tiling_m: 3.0,
            ..TerrainLayer::new(TerrainLayerId(2), "rock", [0.4, 0.5, 0.6])
        };
        terrain
            .set_layers(vec![
                TerrainLayer::new(TerrainLayerId(7), "sand", [0.8, 0.7, 0.5]),
                rock,
            ])
            .unwrap();
        let mut f = feature(4);
        f.sync(&terrain);
        assert_eq!(f.layers.len(), 2);
        // The table: two rows of four floats a layer.
        let table = f.layer_bytes();
        let float = |at: usize| f32::from_le_bytes(table[at * 4..at * 4 + 4].try_into().unwrap());
        assert_eq!(
            [float(0), float(1), float(2), float(3)],
            [0.8, 0.7, 0.5, 0.9]
        );
        assert_eq!(
            [float(8), float(9), float(10), float(11)],
            [0.4, 0.5, 0.6, 0.6]
        );
        assert_eq!([float(12), float(13)], [0.25, 3.0]);
        assert!(table[64..].iter().all(|b| *b == 0));
        // The slot's layer bytes: layer 1 is not in the table, layer 2 is its row 1, and
        // the six unused slots have none.
        assert!(f.place_window(WorldPos::ORIGIN, WorldPos::ORIGIN, 4));
        let slot = f.pooled[&CellId::new(0, 8, 8, 0).unwrap()].slot as usize;
        let cells = (f.window.cells * f.window.cells) as usize;
        let bytes = &f.bytes[cells * 4 + slot * 16 + 8..][..8];
        assert_eq!(bytes, &[255, 1, 255, 255, 255, 255, 255, 255]);
        // A new table is picked up at the next sync, with no tile staged again.
        f.uploads.clear();
        terrain
            .set_layers(vec![TerrainLayer::new(
                TerrainLayerId(1),
                "mud",
                [0.2, 0.1, 0.1],
            )])
            .unwrap();
        f.sync(&terrain);
        assert!(f.uploads.is_empty());
        assert!(f.place_window(WorldPos::ORIGIN, WorldPos::ORIGIN, 4));
        assert_eq!(&f.bytes[cells * 4 + slot * 16 + 8..][..2], &[0, 255]);
    }

    #[test]
    fn the_default_window_fits_the_tile_table() {
        let mut terrain = Terrain::new(GridDesc::default());
        let centre = GridDesc::default().cells_per_side(0) / 2;
        terrain
            .insert_tile(tile(centre, centre, 129, |_, _| 0))
            .unwrap();
        let mut f = feature(4);
        f.sync(&terrain);
        assert!(f.place_window(WorldPos::ORIGIN, WorldPos::ORIGIN, 4));
        // Seven levels: nodes of 16 cells, one node each way.
        assert_eq!(f.window.cells, 48);
        // Eight levels: nodes of 32 cells.
        f.set_lod(
            LodConfig::new(
                &[32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0, 9000.0],
                0.3,
            )
            .unwrap(),
        );
        assert!(f.place_window(WorldPos::ORIGIN, WorldPos::ORIGIN, 4));
        assert_eq!(f.window.cells, 96);
    }

    #[test]
    fn settings_change_the_levels_and_the_pool_until_it_exists() {
        let mut f = feature(1024);
        assert_eq!(f.settings(), KEYS);
        assert!(f.apply_setting(LOD_RANGES_M, &SettingValue::Text("[16, 32, 64]".into())));
        assert_eq!(f.config().lod.ranges_m(), &[16.0, 32.0, 64.0]);
        assert!(!f.apply_setting(LOD_RANGES_M, &SettingValue::Text("[64, 32]".into())));
        assert!(!f.apply_setting(LOD_RANGES_M, &SettingValue::Float(3.0)));
        assert_eq!(f.config().lod.levels(), 3);
        assert!(f.apply_setting(MORPH_RATIO, &SettingValue::Float(0.5)));
        assert_eq!(f.config().lod.morph_ratio(), 0.5);
        assert!(f.apply_setting(TILE_POOL_SLOTS, &SettingValue::Int(4096)));
        assert_eq!(f.config().pool_slots, 4096);
        assert!(f.apply_setting(TILE_POOL_SLOTS, &SettingValue::Int(5)));
        assert_eq!(f.config().pool_slots, 256);
        assert!(!f.apply_setting("terrain.vt_cache_size", &SettingValue::Int(1)));
        f.set_debug_view(TerrainDebugView::Lod);
        assert_eq!(f.params_bytes()[72..76], 1u32.to_le_bytes());
    }
}
