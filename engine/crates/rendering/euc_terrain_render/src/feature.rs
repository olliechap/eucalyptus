//! The terrain render feature: a GPU pool of resident tiles and one instanced draw of CDLOD
//! patches for each view. The G-buffer draw goes through `euc_materials`' terrain domain
//! (MAT-10): the feature registers [`terrain_stage`] with the material runtime and draws
//! with the pipeline and instance of the terrain material it was given, or of
//! `standard.terrain`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::World;
use euc_materials::{MaterialRuntime, SharedRuntime, TerrainStage, TerrainStageId};
use euc_math::WorldPos;
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::VIEW_WGSL;
use euc_renderer::{
    gbuffer_uses, BuildContext, InsertionPoint, Mat4Ext, MaterialId, PassKind, PrepareContext,
    RenderError, RenderFeature, RenderGraph, RenderWorld, ResourceUse, UseKind, View, ViewKind,
    GBUFFER_ALBEDO, GBUFFER_COLORS, GBUFFER_DEPTH, SHADOW_DEPTH,
};
use euc_renderer_vt::{VirtualTextures, VtFeedbackHeader, VtParams, VtRegion};
use euc_rhi::{
    AddressMode, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, CullMode, DepthState, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, PrimitiveTopology, RasterState,
    RhiError, SampleKind, Sampler, SamplerDesc, SamplerKind, ShaderStages, StoreOp, Texture,
    TextureAspect, TextureDesc, TextureRegion, TextureUsage, ViewDimension,
};
use euc_terrain::{
    HeightfieldTile, Terrain, TerrainLayer, TerrainLayerId, MAX_TILE_LAYERS, MAX_WORLD_LAYERS,
    TILE_RESOLUTION,
};
use euc_world::{CellId, GridDesc};

use crate::maps::{mip_chain, TerrainLayerMaps, TerrainMapError, LAYER_MAPS};
use crate::select::{select_patches, LodConfig, Patch, PatchSource};
use crate::shader::{terrain_wgsl, LAYER_ROWS, PATCH_VERTICES, TERRAIN_GEOMETRY_WGSL};
use crate::vt::{
    compose_params, lock, terrain_vt_stages, texture_descs, ComposeBinds, ComposeShared,
    SharedCompose, TerrainProducer, TerrainVtStats, VtArea, TERRAIN_VT_NAMES,
};

/// The G-buffer pass's name: its GPU time is the terrain budget's `terrain.draw`.
pub const TERRAIN_PASS: &str = "terrain.draw";
/// The depth pass's name on shadow views.
pub const TERRAIN_SHADOW_PASS: &str = "terrain.shadow_depth";

const LOD_RANGES_M: &str = "terrain.lod_ranges_m";
const MORPH_RATIO: &str = "terrain.morph_ratio";
const TILE_POOL_SLOTS: &str = "terrain.tile_pool_slots";

/// The most tiles the GPU pool can hold: its textures' array layers are counted in 16 bits.
pub const MAX_POOL_SLOTS: u32 = u16::MAX as u32;
const LAYER_MAP_SIZE: &str = "terrain.layer_map_size";
const VT: &str = "terrain.vt";
const VT_TEXELS_PER_M: &str = "terrain.vt_texels_per_m";
const VT_PAGES_PER_FRAME: &str = "terrain.vt_pages_per_frame";
/// The settings the feature reads.
pub const KEYS: &[&str] = &[
    LOD_RANGES_M,
    MORPH_RATIO,
    TILE_POOL_SLOTS,
    LAYER_MAP_SIZE,
    VT,
    VT_TEXELS_PER_M,
    VT_PAGES_PER_FRAME,
];

/// The name the feature's stage has in the material runtime, and in pipeline labels
/// (`materials.<material>.terrain.cdlod`).
pub const TERRAIN_STAGE: &str = "cdlod";
/// A terrain material's `s.uv` is the ground in metres, wrapped this often so it stays exact
/// far from the world's origin. A material that scales it by a whole number over this tiles
/// without a seam.
pub const GROUND_WRAP_M: f64 = 1024.0;

const TILE: u32 = TILE_RESOLUTION as u32;
const TILE_QUADS: u32 = TILE - 1;
/// Most window cells per side: the tile table's size.
const MAX_WINDOW_CELLS: i64 = 128;
/// Most patches drawn in one frame, over all views.
const MAX_PATCHES: usize = 16_384;
const NO_TILE: u32 = u32::MAX;
const PARAMS_BYTES: u64 = 112;
/// Most cells a side of the composer's table.
const MAX_COMPOSE_CELLS: u32 = 1024;
const LAYER_BYTES: u64 = (MAX_WORLD_LAYERS * LAYER_ROWS * 16) as u64;
/// The formats of a layer's three maps, in the terrain domain's order: colour, normal,
/// surface.
const MAP_FORMATS: [Format; LAYER_MAPS] = [
    Format::Rgba8UnormSrgb,
    Format::Rgba8Unorm,
    Format::Rgba8Unorm,
];
const MAP_LABELS: [&str; LAYER_MAPS] = [
    "terrain.layer_base_color",
    "terrain.layer_normal",
    "terrain.layer_surface",
];

/// Group 1 of the terrain pipelines: the tiles.
pub(crate) fn data_layout_desc() -> BindGroupLayoutDesc {
    let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
    let array = |sample| BindingType::SampledTexture {
        sample,
        dimension: ViewDimension::D2Array,
        multisampled: false,
    };
    let unfiltered = array(SampleKind::Float { filterable: false });
    BindGroupLayoutDesc::new(
        "terrain.data",
        vec![
            BindGroupLayoutEntry::new(0, stages, BindingType::UniformBuffer),
            BindGroupLayoutEntry::new(1, ShaderStages::VERTEX, BindingType::STORAGE_READ),
            BindGroupLayoutEntry::new(2, stages, BindingType::STORAGE_READ),
            BindGroupLayoutEntry::new(3, stages, BindingType::STORAGE_READ),
            BindGroupLayoutEntry::new(4, ShaderStages::VERTEX, array(SampleKind::Uint)),
            BindGroupLayoutEntry::new(5, ShaderStages::FRAGMENT, unfiltered),
            BindGroupLayoutEntry::new(6, ShaderStages::FRAGMENT, unfiltered),
            BindGroupLayoutEntry::new(7, ShaderStages::FRAGMENT, unfiltered),
            BindGroupLayoutEntry::new(8, ShaderStages::FRAGMENT, unfiltered),
        ],
    )
}

/// Group 1 of the G-buffer pipeline that reads the virtual textures (TERR-06): the tiles,
/// then the atlas sampler, the resolve's feedback buffer, the three textures' `VtParams` and
/// indirection textures, and the sRGB and linear atlases.
pub(crate) fn vt_data_layout_desc() -> BindGroupLayoutDesc {
    let mut desc = data_layout_desc();
    desc.label = "terrain.vt_data".into();
    let fragment = ShaderStages::FRAGMENT;
    let mut entry = |binding, ty| {
        desc.entries
            .push(BindGroupLayoutEntry::new(binding, fragment, ty))
    };
    entry(9, BindingType::Sampler(SamplerKind::Filtering));
    entry(10, BindingType::STORAGE_RW);
    for k in 0..3 {
        entry(11 + k, BindingType::UniformBuffer);
    }
    for k in 0..3 {
        entry(14 + k, BindingType::TEXTURE_2D_UINT);
    }
    entry(17, BindingType::TEXTURE_2D);
    entry(18, BindingType::TEXTURE_2D);
    desc
}

/// Group 2 of the G-buffer pipelines: the world's layer table, every layer's three maps as
/// array textures, and their sampler.
pub(crate) fn layers_layout_desc() -> BindGroupLayoutDesc {
    let fragment = ShaderStages::FRAGMENT;
    let maps = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: true },
        dimension: ViewDimension::D2Array,
        multisampled: false,
    };
    BindGroupLayoutDesc::new(
        "terrain.layers",
        vec![
            BindGroupLayoutEntry::new(0, fragment, BindingType::UniformBuffer),
            BindGroupLayoutEntry::new(1, fragment, maps),
            BindGroupLayoutEntry::new(2, fragment, maps),
            BindGroupLayoutEntry::new(3, fragment, maps),
            BindGroupLayoutEntry::new(4, fragment, BindingType::Sampler(SamplerKind::Filtering)),
        ],
    )
}

/// The stage the feature registers with the material runtime: CDLOD patches of the tile
/// pool, shaded layer by layer by a Terrain-domain material. A cook that has no device
/// gives it to `PsoCook::add_terrain_stage`, so the terrain pipelines are in the payload.
pub fn terrain_stage() -> TerrainStage {
    TerrainStage {
        name: TERRAIN_STAGE.into(),
        wgsl: terrain_wgsl(),
        vertex_entry: "vs_terrain".into(),
        fragment_entry: "fs_terrain".into(),
        layout: data_layout_desc(),
        layers_layout: layers_layout_desc(),
        topology: PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
        targets: None,
    }
}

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
    /// registered. The pool is one texture array, so the feature holds it to
    /// 2..=[`MAX_POOL_SLOTS`].
    pub pool_slots: u32,
    pub lod: LodConfig,
    pub debug_view: TerrainDebugView,
    /// Texels per side of the layers' maps on the GPU (`terrain.layer_map_size`): a power
    /// of two. Fixed once a layer has maps.
    pub layer_map_size: u32,
    /// Shade from the virtual textures (`terrain.vt`, TERR-06). Fixed once the feature is
    /// registered; off, nothing is made and the ground blends per pixel.
    pub vt: bool,
    /// The textures' texels a metre at mip 0 (`terrain.vt_texels_per_m`): their area is
    /// [`crate::VT_TEXELS`] over this a side.
    pub vt_texels_per_m: u32,
    /// Most pages a texture composes in a frame (`terrain.vt_pages_per_frame`).
    pub vt_pages_per_frame: u32,
}

impl Default for TerrainRenderConfig {
    fn default() -> Self {
        TerrainRenderConfig {
            pool_slots: 1024,
            lod: LodConfig::default(),
            debug_view: TerrainDebugView::Off,
            layer_map_size: 512,
            vt: true,
            vt_texels_per_m: 128,
            vt_pages_per_frame: 64,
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

/// Where a layer's maps are in the pool, and which of the three it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MapSlot {
    /// The array layer.
    slice: u8,
    /// Bit `n` for map `n` of the terrain domain's order.
    has: u8,
}

/// One map's levels on their way to the pool.
struct MapUpload {
    slice: u8,
    map: usize,
    /// Largest first, each half the side of the one before.
    levels: Vec<Vec<u8>>,
}

/// What the ground is drawn with: the terrain material and the layers' maps.
struct SurfaceState {
    /// The terrain material's instance, or `None` for `standard.terrain`.
    material: Option<MaterialId>,
    /// Texels per side of the map pool.
    map_size: u32,
    /// Layers with maps and their place in the pool.
    map_slots: BTreeMap<TerrainLayerId, MapSlot>,
    free_slices: Vec<u8>,
    map_uploads: Vec<MapUpload>,
    /// Whether ground changes are kept for the virtual textures: only while they exist.
    vt_on: bool,
    /// Ground rectangles (min x, min z, max x, max z) whose pages are composed again.
    vt_dirty: Vec<[f64; 4]>,
    /// Every page is composed again: the material, the layer table or a layer's maps changed.
    vt_redo_all: bool,
}

/// A handle on what a [`TerrainFeature`] draws the ground with, for the game and tools once
/// the feature is the renderer's: the terrain material and each world layer's maps. Cloning
/// it gives another handle on the same feature.
#[derive(Clone)]
pub struct TerrainSurface(Arc<Mutex<SurfaceState>>);

impl TerrainSurface {
    fn new(map_size: u32) -> TerrainSurface {
        TerrainSurface(Arc::new(Mutex::new(SurfaceState {
            material: None,
            map_size,
            map_slots: BTreeMap::new(),
            free_slices: (0..MAX_WORLD_LAYERS as u8).rev().collect(),
            map_uploads: Vec::new(),
            vt_on: false,
            vt_dirty: Vec::new(),
            vt_redo_all: false,
        })))
    }

    fn state(&self) -> MutexGuard<'_, SurfaceState> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The Terrain-domain material instance the ground is drawn with: the id
    /// `MaterialRuntime::add_instance` gave for it. `None` (the default) draws with
    /// `standard.terrain`: each layer's colour and roughness over its maps. While the
    /// instance's pipeline compiles the ground is drawn with `standard.terrain`, and an id
    /// that names no terrain material draws nothing.
    pub fn set_material(&self, material: Option<MaterialId>) {
        let mut state = self.state();
        if state.material != material {
            state.vt_redo_all = true;
        }
        state.material = material;
    }

    /// Composes the virtual textures' pages over the ground `min..max` again (x and z; `y` is
    /// not used): a paint or road edit, a re-cook. Nothing while there are no virtual
    /// textures, since the per-pixel blend reads the tiles as they are.
    pub fn invalidate_ground(&self, min: WorldPos, max: WorldPos) {
        let mut state = self.state();
        if state.vt_on {
            state.vt_dirty.push([min.0.x, min.0.z, max.0.x, max.0.z]);
        }
    }

    pub fn material(&self) -> Option<MaterialId> {
        self.state().material
    }

    /// Gives a world layer its maps, replacing any it had. They are uploaded at the next
    /// frame. A layer keeps its maps when the world's table changes; a layer the table lacks
    /// keeps them for when it returns.
    pub fn set_layer_maps(
        &self,
        layer: TerrainLayerId,
        maps: &TerrainLayerMaps<'_>,
    ) -> Result<(), TerrainMapError> {
        let mut state = self.state();
        let pool = state.map_size;
        maps.check(pool)?;
        let slice = match state.map_slots.get(&layer) {
            Some(slot) => slot.slice,
            None => state.free_slices.pop().ok_or(TerrainMapError::PoolFull)?,
        };
        state.map_uploads.retain(|upload| upload.slice != slice);
        let mut has = 0;
        for (map, (_, texels)) in maps.each().into_iter().enumerate() {
            let Some(texels) = texels else {
                continue;
            };
            has |= 1 << map;
            state.map_uploads.push(MapUpload {
                slice,
                map,
                levels: mip_chain(texels, maps.size, pool, MAP_FORMATS[map].is_srgb()),
            });
        }
        state.map_slots.insert(layer, MapSlot { slice, has });
        state.vt_redo_all = true;
        Ok(())
    }

    /// Takes a layer's maps away: it is its colour and roughness again.
    pub fn clear_layer_maps(&self, layer: TerrainLayerId) {
        let mut state = self.state();
        if let Some(slot) = state.map_slots.remove(&layer) {
            state
                .map_uploads
                .retain(|upload| upload.slice != slot.slice);
            state.free_slices.push(slot.slice);
            state.vt_redo_all = true;
        }
    }

    /// Layers that have maps.
    pub fn layers_with_maps(&self) -> usize {
        self.state().map_slots.len()
    }
}

struct Gpu {
    stage: TerrainStageId,
    depth: PipelineHandle,
    layout: BindGroupLayout,
    layers_layout: BindGroupLayout,
    /// The layers' maps: one texel a side until a layer has maps, then `layer_map_size`.
    maps: [Texture; LAYER_MAPS],
    map_size: u32,
    sampler: Sampler,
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
    /// The virtual textures' side, while `terrain.vt` is on.
    vt: Option<VtGpu>,
}

/// The G-buffer's virtual texture bindings and the composer's buffers (TERR-06).
struct VtGpu {
    /// Group 1 of the G-buffer stage that reads the textures.
    layout: BindGroupLayout,
    compose_stages: [TerrainStageId; 3],
    /// The composer's `TerrainParams`, table of the cells under the area, and layer table.
    params: Buffer,
    table: Buffer,
    table_entries: u64,
    layers: Buffer,
    /// What the G-buffer binds until the renderer's textures exist.
    dummy_params: Buffer,
    dummy_table: Texture,
    dummy_atlas: Texture,
    dummy_sampler: Sampler,
    dummy_feedback: Buffer,
}

/// The feature's side of the virtual textures.
struct VtSide {
    /// The renderer's virtual textures ([`TerrainFeature::set_virtual_textures`]).
    handle: Option<VirtualTextures>,
    shared: SharedCompose,
    /// The ground the textures hold, once made.
    area: Option<VtArea>,
    /// The textures' generation: a producer of another draws nothing.
    generation: u64,
    /// The cap the textures were made with.
    made_cap: u32,
    /// The composer's table needs filling again.
    table_dirty: bool,
    /// Where the composer's table starts (x, z) and its cells a side.
    corner: [f64; 2],
    cells: u32,
    bytes: Vec<u8>,
    /// The G-buffer reads the textures this frame.
    live: bool,
}

impl VtSide {
    fn new() -> Self {
        VtSide {
            handle: None,
            shared: Arc::new(Mutex::new(ComposeShared::default())),
            area: None,
            generation: 0,
            made_cap: 0,
            table_dirty: true,
            corner: [0.0; 2],
            cells: 0,
            bytes: Vec::new(),
            live: false,
        }
    }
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
    /// The anchor corner in the world, on the ground plane (x, z).
    corner: [f64; 2],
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
    /// `None` only in this file's tests of the CPU side.
    runtime: Option<SharedRuntime>,
    surface: TerrainSurface,
    fallback_draws: u64,
    config: TerrainRenderConfig,
    grid: GridDesc,
    pooled: BTreeMap<CellId, Pooled>,
    free_slots: Vec<u32>,
    next_slot: u32,
    uploads: Vec<Upload>,
    /// The world's layer table, as of the last sync.
    layers: Vec<TerrainLayer>,
    /// The [`Terrain::instance_id`] and [`Terrain::revision`] of the last sync.
    seen: Option<(u64, u64)>,
    dropped: u64,
    gpu: Option<Gpu>,
    window: Window,
    /// Height bounds of each window cell relative to the scene origin, row by row.
    cell_bounds: Vec<Option<(f32, f32)>>,
    patches: Vec<Patch>,
    bytes: Vec<u8>,
    patch_cursor: usize,
    patches_drawn: u64,
    vt: VtSide,
}

impl TerrainFeature {
    /// A feature that draws the ground with `runtime`'s terrain materials.
    pub fn new(runtime: SharedRuntime, config: TerrainRenderConfig) -> TerrainFeature {
        Self::with_runtime(Some(runtime), config)
    }

    fn with_runtime(runtime: Option<SharedRuntime>, mut config: TerrainRenderConfig) -> Self {
        // A slot past the pool's last array layer would be written out of bounds.
        config.pool_slots = config.pool_slots.clamp(2, MAX_POOL_SLOTS);
        TerrainFeature {
            runtime,
            surface: TerrainSurface::new(config.layer_map_size),
            fallback_draws: 0,
            config,
            grid: GridDesc::default(),
            pooled: BTreeMap::new(),
            free_slots: Vec::new(),
            next_slot: 0,
            uploads: Vec::new(),
            layers: Vec::new(),
            seen: None,
            dropped: 0,
            gpu: None,
            window: Window::default(),
            cell_bounds: Vec::new(),
            patches: Vec::new(),
            bytes: Vec::new(),
            patch_cursor: 0,
            patches_drawn: 0,
            vt: VtSide::new(),
        }
    }

    /// The renderer's virtual textures, which the ground is read from while `terrain.vt` is on
    /// (TERR-06): usually `VirtualTextureFeature::handle`. The feature adds its three
    /// textures ([`TERRAIN_VT_NAMES`]) at the first frame with a view. Without it the ground
    /// blends per pixel.
    pub fn set_virtual_textures(&mut self, vt: VirtualTextures) {
        self.vt.handle = Some(vt);
        self.vt.area = None;
    }

    /// What the virtual texture composer has done.
    pub fn vt_stats(&self) -> TerrainVtStats {
        lock(&self.vt.shared).stats
    }

    /// [`TerrainSurface::invalidate_ground`].
    pub fn invalidate_ground(&self, min: WorldPos, max: WorldPos) {
        self.surface.invalidate_ground(min, max);
    }

    /// Notes ground whose pages are composed again: a tile came, went or changed.
    fn vt_note_cell(&mut self, cell: CellId) {
        self.vt.table_dirty = true;
        let leaf = self.grid.leaf_size_m;
        let half = self.grid.world_half_extent_m;
        let x = f64::from(cell.x()) * leaf - half;
        let z = f64::from(cell.y()) * leaf - half;
        let mut surface = self.surface.state();
        if surface.vt_on {
            surface.vt_dirty.push([x, z, x + leaf, z + leaf]);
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

    /// A handle on the terrain material and the layers' maps that outlives handing the
    /// feature to a renderer.
    pub fn surface(&self) -> TerrainSurface {
        self.surface.clone()
    }

    /// [`TerrainSurface::set_material`].
    pub fn set_material(&mut self, material: Option<MaterialId>) {
        self.surface.set_material(material);
    }

    /// [`TerrainSurface::set_layer_maps`].
    pub fn set_layer_maps(
        &mut self,
        layer: TerrainLayerId,
        maps: &TerrainLayerMaps<'_>,
    ) -> Result<(), TerrainMapError> {
        self.surface.set_layer_maps(layer, maps)
    }

    /// [`TerrainSurface::clear_layer_maps`].
    pub fn clear_layer_maps(&mut self, layer: TerrainLayerId) {
        self.surface.clear_layer_maps(layer);
    }

    /// Layers that have maps.
    pub fn layers_with_maps(&self) -> usize {
        self.surface.layers_with_maps()
    }

    fn runtime(&self) -> Option<MutexGuard<'_, MaterialRuntime>> {
        let runtime = self.runtime.as_ref()?;
        Some(
            runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// Tiles in the pool.
    pub fn pooled_tiles(&self) -> usize {
        self.pooled.len()
    }

    /// Resident tiles the pool had no slot for at the last sync.
    pub fn dropped_tiles(&self) -> u64 {
        self.dropped
    }

    /// Brings the pool in line with `terrain`'s resident tiles. Does nothing when it is the
    /// same terrain as last time and it has not changed since; `extract` calls it with the
    /// world's `Terrain` resource. Another terrain (a replaced resource) is mirrored afresh,
    /// whatever its revision.
    pub fn sync(&mut self, terrain: &Terrain) {
        let seen = (terrain.instance_id(), terrain.revision());
        if self.seen == Some(seen) && self.grid == *terrain.grid() {
            return;
        }
        if self.seen.map(|(instance, _)| instance) != Some(seen.0) {
            // Tile revisions are counted per terrain, so none of the pool can be kept.
            self.clear_pool();
        }
        self.seen = Some(seen);
        self.grid = *terrain.grid();
        if self.layers != terrain.layers() {
            self.layers = terrain.layers().to_vec();
            self.surface.state().vt_redo_all = true;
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
                self.vt_note_cell(cell);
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
            self.vt_note_cell(cell);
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

    /// Forgets every pooled tile, so the next sync stages each resident tile again.
    fn clear_pool(&mut self) {
        self.pooled.clear();
        self.free_slots.clear();
        self.next_slot = 0;
        self.uploads.clear();
        self.seen = None;
        self.vt.table_dirty = true;
        self.surface.state().vt_redo_all = true;
    }

    /// Fixes the pool's size as the GPU pool is made. A sync before then may have handed out
    /// slots a smaller pool lacks (a setting changed in between): the mirror starts again.
    fn settle_pool_slots(&mut self) -> u32 {
        let pool_slots = self.config.pool_slots.clamp(2, MAX_POOL_SLOTS);
        self.config.pool_slots = pool_slots;
        if self.next_slot > pool_slots {
            self.clear_pool();
        }
        pool_slots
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
            corner: [corner_x, corner_z],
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

    /// The layer table as the shader reads it: three rows of four floats a layer. The
    /// second row ends with where the window's anchor is in the layer's tiling, in repeats,
    /// taken in the world's precision so the layer's maps stay put as the window moves; the
    /// third starts with the layer's maps, as bits: which it has, whether it refuses water (bit 3)
    /// or snow (bit 4), then the maps' array layer.
    fn layer_bytes(&self, corner: [f64; 2]) -> [u8; LAYER_BYTES as usize] {
        let mut out = [0u8; LAYER_BYTES as usize];
        let surface = self.surface.state();
        for (layer, rows) in self.layers.iter().zip(out.as_chunks_mut::<48>().0) {
            let tiling = f64::from(layer.tiling_m);
            let place = corner.map(|c| (c / tiling).rem_euclid(1.0) as f32);
            let maps = surface
                .map_slots
                .get(&layer.id)
                .map_or(0, |slot| u32::from(slot.has) | u32::from(slot.slice) << 8);
            let values = [
                layer.base_color[0],
                layer.base_color[1],
                layer.base_color[2],
                layer.roughness,
                layer.height_blend_contrast,
                layer.tiling_m,
                place[0],
                place[1],
                f32::from_bits(
                    maps | u32::from(!layer.accepts_wetness) << 3
                        | u32::from(!layer.accepts_snow) << 4,
                ),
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
            u32::from(self.vt.live),
        ];
        for (chunk, value) in out[64..80].as_chunks_mut::<4>().0.iter_mut().zip(info) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        let ground = self
            .window
            .corner
            .map(|c| c.rem_euclid(GROUND_WRAP_M) as f32);
        out[80..84].copy_from_slice(&ground[0].to_le_bytes());
        out[84..88].copy_from_slice(&ground[1].to_le_bytes());
        // The virtual textures: the window's anchor in the area's coordinates and one over
        // its side, then (in `ground.zw`) where the area starts in the textures, which wrap.
        if let Some(area) = &self.vt.area {
            let rel = [0, 1].map(|a| ((self.window.corner[a] - area.min[a]) / area.side_m) as f32);
            let start = area.min.map(|m| area.texture_coord(m) as f32);
            let words = [rel[0], rel[1], (1.0 / area.side_m) as f32, 0.0];
            for (chunk, value) in out[96..112].as_chunks_mut::<4>().0.iter_mut().zip(words) {
                chunk.copy_from_slice(&value.to_le_bytes());
            }
            out[88..92].copy_from_slice(&start[0].to_le_bytes());
            out[92..96].copy_from_slice(&start[1].to_le_bytes());
        }
        out
    }

    /// The renderer's bindings for the three textures, when all of them exist: the sampler,
    /// the feedback buffer, then each texture's parameters and table, then the sRGB and the
    /// linear atlas.
    fn vt_bindings(&self) -> Option<Vec<BindingResource>> {
        let handle = self.vt.handle.as_ref()?;
        self.vt.area?;
        let table = handle.bindings();
        let table = table.lock().unwrap_or_else(|p| p.into_inner());
        let (sampler, feedback) = (table.sampler?, table.feedback?);
        let bound: Vec<_> = TERRAIN_VT_NAMES
            .iter()
            .map(|name| table.textures.get(*name))
            .collect::<Option<_>>()?;
        let mut out = vec![
            BindingResource::Sampler(sampler),
            BindingResource::buffer(feedback),
        ];
        out.extend(bound.iter().map(|b| BindingResource::buffer(b.params)));
        out.extend(bound.iter().map(|b| BindingResource::Texture(b.table)));
        out.push(BindingResource::Texture(bound[0].atlas));
        out.push(BindingResource::Texture(bound[1].atlas));
        Some(out)
    }

    /// The virtual textures' side of a frame (TERR-06): makes or moves the area around the
    /// eye, composes again the pages whose ground changed, fills the composer's table,
    /// parameters and layer table, and hands the producers what they bind.
    fn prepare_vt(
        &mut self,
        ctx: &mut PrepareContext<'_>,
        eye: WorldPos,
    ) -> Result<(), RenderError> {
        self.vt.live = false;
        let (Some(gpu), Some(handle)) = (&self.gpu, self.vt.handle.clone()) else {
            return Ok(());
        };
        let Some(vgpu) = &gpu.vt else {
            return Ok(());
        };
        let (params, layers) = (vgpu.params, vgpu.layers);
        let side = VtArea::side_for(self.config.vt_texels_per_m);
        let area = VtArea::around([eye.0.x, eye.0.z], side);
        let cap = self.config.vt_pages_per_frame.max(1);
        let mut regions: Vec<VtRegion> = Vec::new();
        let remake = self.vt.area.is_none_or(|old| old.side_m != side) || self.vt.made_cap != cap;
        if remake {
            // The textures are made (again) at this area: every page is new.
            self.vt.generation += 1;
            for name in TERRAIN_VT_NAMES {
                handle.remove(name);
            }
            for (k, desc) in texture_descs(&area, cap).iter().enumerate() {
                let producer = TerrainProducer::new(k, self.vt.generation, self.vt.shared.clone());
                if let Err(e) = handle.add_runtime(TERRAIN_VT_NAMES[k], desc, Box::new(producer)) {
                    euc_rhi::report!("terrain: the virtual textures are off: {e}");
                    for name in TERRAIN_VT_NAMES {
                        handle.remove(name);
                    }
                    self.vt.handle = None;
                    return Ok(());
                }
            }
            self.vt.made_cap = cap;
            self.vt.table_dirty = true;
            let mut surface = self.surface.state();
            surface.vt_on = true;
            surface.vt_dirty.clear();
            surface.vt_redo_all = false;
        } else if let Some(old) = self.vt.area
            && old != area
        {
            regions.extend(area.entering(&old));
            lock(&self.vt.shared).stats.recentres += 1;
            self.vt.table_dirty = true;
        }
        self.vt.area = Some(area);

        // Ground that changed since the last frame.
        let material = {
            let mut surface = self.surface.state();
            if std::mem::take(&mut surface.vt_redo_all) {
                regions.push(VtRegion::WHOLE);
            }
            for r in surface.vt_dirty.drain(..) {
                regions.extend(area.regions([r[0], r[1]], [r[2], r[3]]));
            }
            surface.material
        };
        {
            let mut shared = lock(&self.vt.shared);
            shared.generation = self.vt.generation;
            shared.material = material;
            shared.stages = Some(vgpu.compose_stages);
            shared.runtime = self.runtime.clone();
            shared.view_layout = Some(ctx.view_layout);
            // Pages drawn with `standard.terrain` while the material compiled are drawn again
            // once its own pipeline is ready.
            if shared.fallback_drawn
                && let Some(runtime) = &self.runtime
                && runtime
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .terrain_draw(material, vgpu.compose_stages[0])
                    .is_some_and(|d| {
                        !d.fallback
                            && ctx.device.pipeline_cache().status(d.pipeline)
                                == euc_rhi::PipelineStatus::Ready
                    })
            {
                shared.fallback_drawn = false;
                regions.push(VtRegion::WHOLE);
            }
        }
        if regions.contains(&VtRegion::WHOLE) {
            regions.clear();
            regions.push(VtRegion::WHOLE);
        }
        for region in &regions {
            for name in TERRAIN_VT_NAMES {
                handle.invalidate(name, *region);
            }
        }

        // The composer's table: the pool slot of every cell under the area.
        let leaf = self.grid.leaf_size_m;
        let half = self.grid.world_half_extent_m;
        let corner = area.min.map(|m| ((m + half) / leaf).floor() * leaf - half);
        let cells = (((area.side_m + area.min[0] - corner[0]) / leaf).ceil() as u32 + 1)
            .min(MAX_COMPOSE_CELLS);
        let mut rebind =
            self.vt.table_dirty && (self.vt.corner != corner || self.vt.cells != cells);
        if self.vt.table_dirty {
            self.vt.table_dirty = false;
            self.vt.corner = corner;
            self.vt.cells = cells;
            let entries = u64::from(cells) * u64::from(cells);
            if let Some(vgpu) = self.gpu.as_mut().and_then(|g| g.vt.as_mut())
                && vgpu.table_entries < entries
            {
                let table = ctx.device.create_buffer(&BufferDesc::new(
                    "terrain.vt_table",
                    entries * 4,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                ctx.device
                    .destroy_buffer(std::mem::replace(&mut vgpu.table, table));
                vgpu.table_entries = entries;
                rebind = true;
            }
            self.vt.bytes.clear();
            self.vt.bytes.resize(entries as usize * 4, 0xff);
            let (cx0, cz0) = (
                ((corner[0] + half) / leaf).round() as i64,
                ((corner[1] + half) / leaf).round() as i64,
            );
            for (cell, pooled) in &self.pooled {
                let cx = i64::from(cell.x()) - cx0;
                let cz = i64::from(cell.y()) - cz0;
                let n = i64::from(cells);
                if (0..n).contains(&cx) && (0..n).contains(&cz) {
                    let at = (cz * n + cx) as usize * 4;
                    self.vt.bytes[at..at + 4].copy_from_slice(&pooled.slot.to_le_bytes());
                }
            }
            if let Some(vgpu) = self.gpu.as_ref().and_then(|g| g.vt.as_ref()) {
                ctx.device.write_buffer(vgpu.table, 0, &self.vt.bytes)?;
            }
        }
        let mut bytes = [0u8; PARAMS_BYTES as usize];
        let spacing = (leaf / f64::from(TILE_QUADS)) as f32;
        compose_params(&area, corner, cells, spacing, GROUND_WRAP_M, &mut bytes);
        ctx.device.write_buffer(params, 0, &bytes)?;
        ctx.device
            .write_buffer(layers, 0, &self.layer_bytes(corner))?;

        let mut shared = lock(&self.vt.shared);
        if rebind || shared.binds.is_none() {
            let gpu = self.gpu.as_ref().expect("checked above");
            let vgpu = gpu.vt.as_ref().expect("checked above");
            shared.binds = Some(ComposeBinds {
                layout: gpu.layout,
                layers_layout: gpu.layers_layout,
                data: vec![
                    BindingResource::buffer(vgpu.params),
                    BindingResource::buffer(gpu.patches),
                    BindingResource::buffer(vgpu.table),
                    BindingResource::buffer(gpu.slots),
                    BindingResource::Texture(gpu.heights),
                    BindingResource::Texture(gpu.normals),
                    BindingResource::Texture(gpu.quads),
                    BindingResource::Texture(gpu.weights[0]),
                    BindingResource::Texture(gpu.weights[1]),
                ],
                layers: vec![
                    BindingResource::buffer(vgpu.layers),
                    BindingResource::Texture(gpu.maps[0]),
                    BindingResource::Texture(gpu.maps[1]),
                    BindingResource::Texture(gpu.maps[2]),
                    BindingResource::Sampler(gpu.sampler),
                ],
            });
        }
        drop(shared);
        self.vt.live = self.vt_bindings().is_some();
        Ok(())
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

/// The three map arrays at `size` texels a side with every level, a layer for each world
/// layer.
fn map_pool(device: &Device, size: u32) -> Result<[Texture; LAYER_MAPS], RhiError> {
    let make = |map: usize| {
        device.create_texture(
            &TextureDesc::d2(
                MAP_LABELS[map],
                size,
                size,
                MAP_FORMATS[map],
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )
            .with_mips(TextureDesc::full_mip_count(size, size))
            .with_layers(MAX_WORLD_LAYERS as u16),
        )
    };
    Ok([make(0)?, make(1)?, make(2)?])
}

/// The virtual textures' layout, the composer's buffers, and what the G-buffer binds until
/// the renderer's textures exist.
fn vt_gpu(device: &Device, compose_stages: [TerrainStageId; 3]) -> Result<VtGpu, RhiError> {
    let uniform = |label: &str, size: u64| {
        device.create_buffer(&BufferDesc::new(
            label,
            size,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))
    };
    let texture = |label: &str, format: Format, texel: &[u8]| -> Result<Texture, RhiError> {
        let t = device.create_texture(&TextureDesc::d2(
            label,
            1,
            1,
            format,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(t, &TextureRegion::full(1, 1), texel, None)?;
        Ok(t)
    };
    let entries = 64u64;
    let feedback = VtFeedbackHeader {
        enabled: 0,
        ..VtFeedbackHeader::default()
    };
    let mut feedback_bytes = feedback.to_bytes().to_vec();
    feedback_bytes.extend([0u8; 8]);
    Ok(VtGpu {
        layout: device.create_bind_group_layout(&vt_data_layout_desc())?,
        compose_stages,
        params: uniform("terrain.vt_params", PARAMS_BYTES)?,
        table: device.create_buffer(&BufferDesc::new(
            "terrain.vt_table",
            entries * 4,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))?,
        table_entries: entries,
        layers: uniform("terrain.vt_layers", LAYER_BYTES)?,
        dummy_params: device.create_buffer_init(
            &BufferDesc::new(
                "terrain.vt_dummy_params",
                VtParams::BYTES,
                BufferUsage::UNIFORM,
            ),
            &VtParams {
                size: [1, 1],
                page_texels: 1,
                border: 0,
                mips: 1,
                vt_index: 0,
                slot_texels: 1,
                slots_per_side: 1,
                atlas_texels: 1.0,
                lod_bias: 0.0,
                feedback_bias: 0.0,
                address: 0,
                fallback: [0.35, 0.35, 0.35, 0.5],
                anisotropy: 1,
            }
            .to_bytes(),
        )?,
        dummy_table: texture("terrain.vt_dummy_table", Format::R32Uint, &[0; 4])?,
        dummy_atlas: texture(
            "terrain.vt_dummy_atlas",
            Format::Rgba8Unorm,
            &[128, 128, 128, 255],
        )?,
        dummy_sampler: device.create_sampler(&SamplerDesc::linear("terrain.vt_dummy"))?,
        dummy_feedback: device.create_buffer_init(
            &BufferDesc::new(
                "terrain.vt_dummy_feedback",
                feedback_bytes.len() as u64,
                BufferUsage::STORAGE,
            ),
            &feedback_bytes,
        )?,
    })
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

    /// Frees the tile pool's textures, the layer maps and sampler, and the patch, slot and
    /// parameter buffers (REND-55). The stage stays with the material runtime.
    fn destroy(&mut self, device: &Device) {
        if let Some(gpu) = self.gpu.take() {
            let textures = gpu
                .maps
                .into_iter()
                .chain([gpu.heights, gpu.normals, gpu.quads])
                .chain(gpu.weights);
            for texture in textures {
                device.destroy_texture(texture);
            }
            device.destroy_sampler(gpu.sampler);
            for buffer in [gpu.layers, gpu.params, gpu.patches, gpu.table, gpu.slots] {
                device.destroy_buffer(buffer);
            }
            if let Some(vt) = gpu.vt {
                for buffer in [
                    vt.params,
                    vt.table,
                    vt.layers,
                    vt.dummy_params,
                    vt.dummy_feedback,
                ] {
                    device.destroy_buffer(buffer);
                }
                device.destroy_texture(vt.dummy_table);
                device.destroy_texture(vt.dummy_atlas);
                device.destroy_sampler(vt.dummy_sampler);
            }
        }
        if let Some(handle) = &self.vt.handle {
            for name in TERRAIN_VT_NAMES {
                handle.remove(name);
            }
        }
        self.vt.area = None;
        lock(&self.vt.shared).binds = None;
        self.pooled.clear();
        self.seen = None;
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
        let error = |what: String| RenderError::Rhi(RhiError::Device(format!("terrain: {what}")));
        // With `terrain.vt` on, the G-buffer stage reads the virtual textures and three more
        // stages compose their pages (TERR-06).
        let (stage, compose_stages) = {
            let Some(mut runtime) = self.runtime() else {
                return Err(error("no material runtime".into()));
            };
            let mut ensure = |stage: TerrainStage| match runtime.terrain_stage(&stage.name) {
                Some(id) => Ok(id),
                None => runtime
                    .add_terrain_stage(stage)
                    .map_err(|err| error(err.to_string())),
            };
            if self.config.vt {
                let [read, a, n, o] = terrain_vt_stages();
                (ensure(read)?, Some([ensure(a)?, ensure(n)?, ensure(o)?]))
            } else {
                (ensure(terrain_stage())?, None)
            }
        };
        let layout = device.create_bind_group_layout(&data_layout_desc())?;
        let layers_layout = device.create_bind_group_layout(&layers_layout_desc())?;
        // Shadows see the ground from any side, and need nothing of the material.
        let source = format!("{VIEW_WGSL}{TERRAIN_GEOMETRY_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new("terrain.depth", ctx.shaders.stage(&source, "vs_terrain"));
        desc.layouts = vec![ctx.view_layout, layout];
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_terrain_depth"));
        desc.raster = RasterState {
            cull: CullMode::None,
            ..RasterState::default()
        };
        let depth = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        // At least two layers, so the textures are arrays.
        let pool_slots = self.settle_pool_slots();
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
            stage,
            depth,
            layout,
            layers_layout,
            maps: map_pool(device, 1)?,
            map_size: 1,
            sampler: device.create_sampler(&SamplerDesc {
                address: AddressMode::Repeat,
                anisotropy: 8,
                ..SamplerDesc::linear("terrain.layers")
            })?,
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
            vt: match compose_stages {
                Some(stages) => Some(vt_gpu(device, stages)?),
                None => None,
            },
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
        // The map pool is made at its real size when the first map arrives.
        let (map_uploads, size) = {
            let mut surface = self.surface.state();
            (std::mem::take(&mut surface.map_uploads), surface.map_size)
        };
        if !map_uploads.is_empty() {
            if let Some(gpu) = &mut self.gpu
                && gpu.map_size != size
            {
                let maps = map_pool(ctx.device, size)?;
                for old in std::mem::replace(&mut gpu.maps, maps) {
                    ctx.device.destroy_texture(old);
                }
                gpu.map_size = size;
                // The composer binds the new maps.
                lock(&self.vt.shared).binds = None;
            }
            let maps = self.gpu.as_ref().map(|gpu| gpu.maps);
            for upload in map_uploads {
                let Some(maps) = maps else {
                    break;
                };
                let mut side = size;
                for (mip, level) in upload.levels.iter().enumerate() {
                    ctx.device.write_texture(
                        maps[upload.map],
                        &TextureRegion {
                            mip: mip as u32,
                            origin: [0, 0, u32::from(upload.slice)],
                            extent: [side, side, 1],
                            aspect: TextureAspect::All,
                        },
                        level,
                        Some(side * 4),
                    )?;
                    side = (side / 2).max(1);
                }
            }
        }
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
        let placed = self.place_window(eye, ctx.scene.origin(), pool_slots);
        self.prepare_vt(ctx, eye)?;
        if !placed {
            return Ok(());
        }
        let table_bytes = (self.window.cells * self.window.cells) as usize * 4;
        ctx.device
            .write_buffer(table, 0, &self.bytes[..table_bytes])?;
        ctx.device
            .write_buffer(slots, 0, &self.bytes[table_bytes..])?;
        ctx.device.write_buffer(params, 0, &self.params_bytes())?;
        ctx.device
            .write_buffer(layers, 0, &self.layer_bytes(self.window.corner))?;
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

        // The material's pipeline and instance, valid for this frame.
        let draw = if shadow {
            None
        } else {
            let draw = self
                .runtime()
                .and_then(|mut runtime| runtime.terrain_draw(self.surface.material(), gpu.stage));
            let Some(draw) = draw else {
                // The id names no terrain material, or its pipeline compiles with the
                // fallback off.
                self.patch_cursor -= self.patches.len();
                self.patches_drawn -= u64::from(count);
                return;
            };
            self.fallback_draws += u64::from(draw.fallback);
            Some(draw)
        };
        let pipeline = draw.map_or(gpu.depth, |draw| draw.pipeline);
        let material_group = draw.map(|draw| draw.bind_group);
        let (layout, view_layout) = (gpu.layout, ctx.view_layout);
        let layers_layout = gpu.layers_layout;
        let layer_resources = vec![
            BindingResource::buffer(gpu.layers),
            BindingResource::Texture(gpu.maps[0]),
            BindingResource::Texture(gpu.maps[1]),
            BindingResource::Texture(gpu.maps[2]),
            BindingResource::Sampler(gpu.sampler),
        ];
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
        ];
        // The G-buffer stage that reads the virtual textures binds them after the tiles, or
        // stand-ins until the renderer has made them.
        let (layout, resources) = match (&gpu.vt, shadow) {
            (Some(vt), false) => {
                let mut resources = resources;
                resources.extend(self.vt_bindings().unwrap_or_else(|| {
                    let mut out = vec![
                        BindingResource::Sampler(vt.dummy_sampler),
                        BindingResource::buffer(vt.dummy_feedback),
                    ];
                    out.extend(std::iter::repeat_n(
                        BindingResource::buffer(vt.dummy_params),
                        3,
                    ));
                    out.extend(std::iter::repeat_n(
                        BindingResource::Texture(vt.dummy_table),
                        3,
                    ));
                    out.extend(std::iter::repeat_n(
                        BindingResource::Texture(vt.dummy_atlas),
                        2,
                    ));
                    out
                }));
                (vt.layout, resources)
            }
            _ => (layout, resources),
        };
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
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.bind_sequential(1, "terrain.data", layout, resources);
                    if let Some(material_group) = material_group {
                        ctx.bind_sequential(2, "terrain.layers", layers_layout, layer_resources);
                        ctx.encoder.set_bind_group(3, material_group);
                    }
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
            LAYER_MAP_SIZE => match value.as_f64() {
                Some(size) => {
                    // The map pool is sized when the first layer gets maps.
                    let mut surface = self.surface.state();
                    if surface.map_slots.is_empty() {
                        let size = (size.clamp(64.0, 2048.0) as u32).next_power_of_two();
                        self.config.layer_map_size = size;
                        surface.map_size = size;
                    }
                    true
                }
                None => false,
            },
            VT => match value.as_bool() {
                Some(on) => {
                    // The stages are chosen when the feature is registered.
                    if self.gpu.is_none() {
                        self.config.vt = on;
                    }
                    true
                }
                None => false,
            },
            VT_TEXELS_PER_M => match value.as_f64() {
                Some(texels) => {
                    // Read when the textures are made, before the first frame.
                    if self.vt.area.is_none() {
                        self.config.vt_texels_per_m = texels.clamp(16.0, 256.0) as u32;
                    }
                    true
                }
                None => false,
            },
            VT_PAGES_PER_FRAME => match value.as_f64() {
                Some(pages) => {
                    // Live: the textures are made again with the new cap at the next frame.
                    self.config.vt_pages_per_frame = pages.clamp(1.0, 256.0) as u32;
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let vt = self.vt_stats();
        vec![
            ("terrain.tiles_pooled", self.pooled.len() as u64),
            ("terrain.tiles_dropped", self.dropped),
            ("terrain.patches_drawn", self.patches_drawn),
            (
                "terrain.layers_with_maps",
                self.surface.layers_with_maps() as u64,
            ),
            ("terrain.fallback_draws", self.fallback_draws),
            ("terrain.vt_composed", vt.composed),
            ("terrain.vt_recomposed", vt.recomposed),
            ("terrain.vt_recentres", vt.recentres),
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

    /// A feature with no material runtime: the CPU side only.
    fn feature(pool_slots: u32) -> TerrainFeature {
        TerrainFeature::with_runtime(
            None,
            TerrainRenderConfig {
                pool_slots,
                layer_map_size: 4,
                ..TerrainRenderConfig::default()
            },
        )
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
    fn a_replaced_terrain_of_equal_revision_is_mirrored_afresh() {
        let mut old = Terrain::new(grid());
        old.insert_tile(tile(8, 8, 129, |_, _| 0)).unwrap();
        old.insert_tile(tile(9, 8, 129, |_, _| 0)).unwrap();
        let mut new = Terrain::new(grid());
        new.insert_tile(tile(3, 4, 129, |_, _| 400)).unwrap();
        new.insert_tile(tile(9, 8, 129, |_, _| 400)).unwrap();
        assert_eq!(old.revision(), new.revision());
        assert_eq!(
            old.tile_revision(CellId::new(0, 9, 8, 0).unwrap()),
            new.tile_revision(CellId::new(0, 9, 8, 0).unwrap())
        );
        let mut f = feature(8);
        f.sync(&old);
        f.uploads.clear();
        f.sync(&new);
        // Both of the new terrain's tiles are staged, the shared cell's too; the old ones left.
        let cells: Vec<CellId> = f.pooled.keys().copied().collect();
        assert_eq!(cells, new.resident_cells());
        assert_eq!(f.uploads.len(), 2);
        let shared = f.pooled[&CellId::new(0, 9, 8, 0).unwrap()];
        assert_eq!((shared.min_m, shared.max_m), (15.0, 15.0));
        assert_eq!(f.next_slot, 2);
        // A clone is another terrain too.
        f.uploads.clear();
        f.sync(&new.clone());
        assert_eq!(f.uploads.len(), 2);
    }

    #[test]
    fn the_pool_never_has_more_slots_than_its_array_layers() {
        assert_eq!(feature(u32::MAX).config().pool_slots, MAX_POOL_SLOTS);
        assert_eq!(feature(0).config().pool_slots, 2);
        // A sync before register that handed out slots the pool then lacks is forgotten.
        let mut terrain = Terrain::new(grid());
        for cx in 0..4 {
            terrain.insert_tile(tile(cx, 0, 129, |_, _| 0)).unwrap();
        }
        let mut f = feature(4);
        f.sync(&terrain);
        assert_eq!(f.next_slot, 4);
        f.config.pool_slots = 2;
        assert_eq!(f.settle_pool_slots(), 2);
        f.sync(&terrain);
        assert_eq!((f.pooled_tiles(), f.dropped_tiles()), (2, 2));
        assert!(f.pooled.values().all(|pooled| pooled.slot < 2));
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
        // The table: three rows of four floats a layer.
        let table = f.layer_bytes(f.window.corner);
        let float = |at: usize| f32::from_le_bytes(table[at * 4..at * 4 + 4].try_into().unwrap());
        assert_eq!(
            [float(0), float(1), float(2), float(3)],
            [0.8, 0.7, 0.5, 0.9]
        );
        assert_eq!(
            [float(12), float(13), float(14), float(15)],
            [0.4, 0.5, 0.6, 0.6]
        );
        assert_eq!([float(16), float(17)], [0.25, 3.0]);
        // No layer has maps.
        assert_eq!([float(8).to_bits(), float(20).to_bits()], [0, 0]);
        assert!(table[96..].iter().all(|b| *b == 0));
        // The slot's layer bytes: layer 1 is not in the table, layer 2 is its row 1, and
        // the six unused slots have none.
        assert!(f.place_window(WorldPos::ORIGIN, WorldPos::ORIGIN, 4));
        let slot = f.pooled[&CellId::new(0, 8, 8, 0).unwrap()].slot as usize;
        let cells = (f.window.cells * f.window.cells) as usize;
        let bytes = &f.bytes[cells * 4 + slot * 16 + 8..][..8];
        assert_eq!(bytes, &[255, 1, 255, 255, 255, 255, 255, 255]);
        // Where the window's anchor is in each layer's tiling, in repeats, and on the
        // wrapped ground. With two short levels the window's corner is at world
        // (-128, -128): a whole number of the sand's 4 m repeats, and a third of a repeat
        // into the rock's 3 m.
        f.set_lod(LodConfig::new(&[50.0, 120.0], 0.3).unwrap());
        let eye = WorldPos(DVec3::new(10.0, 0.0, 70.0));
        assert!(f.place_window(eye, WorldPos::ORIGIN, 4));
        assert_eq!(f.window.corner, [-128.0, -128.0]);
        let table = f.layer_bytes(f.window.corner);
        let float = |at: usize| f32::from_le_bytes(table[at * 4..at * 4 + 4].try_into().unwrap());
        assert_eq!([float(6), float(7)], [0.0, 0.0]);
        // -128 / 3 is -42 and two thirds: a third of a repeat past the one before.
        assert!((float(18) - 1.0 / 3.0).abs() < 1e-6 && (float(19) - 1.0 / 3.0).abs() < 1e-6);
        let block = f.params_bytes();
        assert_eq!(block[80..84], 896.0f32.to_le_bytes());
        assert_eq!(block[84..88], 896.0f32.to_le_bytes());
        f.set_lod(LodConfig::default());
        assert!(f.place_window(WorldPos::ORIGIN, WorldPos::ORIGIN, 4));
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
        // The map pool's side is a power of two, until a layer has maps.
        assert!(f.apply_setting(LAYER_MAP_SIZE, &SettingValue::Int(300)));
        assert_eq!(f.config().layer_map_size, 512);
        assert!(f.apply_setting(LAYER_MAP_SIZE, &SettingValue::Int(8)));
        assert_eq!(f.config().layer_map_size, 64);
        let texels = vec![255u8; 64 * 64 * 4];
        let maps = TerrainLayerMaps {
            size: 64,
            base_color: Some(&texels),
            ..TerrainLayerMaps::default()
        };
        f.set_layer_maps(TerrainLayerId(1), &maps).unwrap();
        assert!(f.apply_setting(LAYER_MAP_SIZE, &SettingValue::Int(1024)));
        assert_eq!(f.config().layer_map_size, 64);
        f.set_debug_view(TerrainDebugView::Lod);
        assert_eq!(f.params_bytes()[72..76], 1u32.to_le_bytes());
    }

    fn uploads(f: &TerrainFeature) -> usize {
        f.surface.state().map_uploads.len()
    }

    fn all_uploads(f: &TerrainFeature, check: impl Fn(&MapUpload) -> bool) -> bool {
        f.surface.state().map_uploads.iter().all(check)
    }

    #[test]
    fn layer_maps_take_a_place_in_the_pool_and_reach_the_table() {
        let mut terrain = Terrain::new(grid());
        terrain.insert_tile(tile(8, 8, 129, |_, _| 0)).unwrap();
        terrain
            .set_layers(vec![
                TerrainLayer::new(TerrainLayerId(7), "sand", [0.8, 0.7, 0.5]),
                TerrainLayer::new(TerrainLayerId(2), "rock", [0.4, 0.5, 0.6]),
            ])
            .unwrap();
        let mut f = feature(4);
        f.sync(&terrain);
        // The pool is 4 texels a side here; an 8 texel map is stored from its second level.
        let colour = vec![200u8; 8 * 8 * 4];
        let surface = vec![100u8; 4 * 4 * 4];
        f.set_layer_maps(
            TerrainLayerId(2),
            &TerrainLayerMaps {
                size: 8,
                base_color: Some(&colour),
                ..TerrainLayerMaps::default()
            },
        )
        .unwrap();
        assert_eq!(f.layers_with_maps(), 1);
        assert_eq!(uploads(&f), 1);
        {
            let surface = f.surface.state();
            let upload = &surface.map_uploads[0];
            assert_eq!((upload.slice, upload.map), (0, 0));
            assert_eq!(
                upload.levels.iter().map(Vec::len).collect::<Vec<_>>(),
                [64, 16, 4]
            );
        }
        // The rock's row says: a colour map, in array layer 0. The sand has none.
        let bits = |f: &TerrainFeature, layer: usize| {
            let table = f.layer_bytes(f.window.corner);
            u32::from_le_bytes(table[layer * 48 + 32..][..4].try_into().unwrap())
        };
        assert_eq!((bits(&f, 0), bits(&f, 1)), (0, 0b001));
        // A second layer takes the next array layer; new maps for the first replace its
        // uploads and keep its place.
        f.set_layer_maps(
            TerrainLayerId(7),
            &TerrainLayerMaps {
                size: 4,
                normal: Some(&surface),
                surface: Some(&surface),
                ..TerrainLayerMaps::default()
            },
        )
        .unwrap();
        assert_eq!((bits(&f, 0), bits(&f, 1)), (0b110 | 1 << 8, 0b001));
        f.set_layer_maps(
            TerrainLayerId(2),
            &TerrainLayerMaps {
                size: 4,
                surface: Some(&surface),
                ..TerrainLayerMaps::default()
            },
        )
        .unwrap();
        assert_eq!(bits(&f, 1), 0b100);
        assert_eq!(uploads(&f), 3);
        assert!(all_uploads(&f, |u| u.slice != 0 || u.map == 2));
        // Bad maps change nothing.
        let before = uploads(&f);
        assert!(matches!(
            f.set_layer_maps(
                TerrainLayerId(2),
                &TerrainLayerMaps {
                    size: 2,
                    ..TerrainLayerMaps::default()
                }
            ),
            Err(TerrainMapError::BadSize { size: 2, pool: 4 })
        ));
        assert_eq!((uploads(&f), bits(&f, 1)), (before, 0b100));
        // A handle taken from the feature is the same surface.
        let handle = f.surface();
        handle.set_material(Some(MaterialId(7)));
        assert_eq!(f.surface().material(), Some(MaterialId(7)));
        assert_eq!(handle.layers_with_maps(), 2);
        // Cleared maps give the place back; the pool holds sixteen layers and no more.
        f.clear_layer_maps(TerrainLayerId(2));
        assert_eq!((f.layers_with_maps(), bits(&f, 1)), (1, 0));
        assert!(all_uploads(&f, |u| u.slice == 1));
        let none = TerrainLayerMaps {
            size: 4,
            ..TerrainLayerMaps::default()
        };
        for id in 100..115 {
            f.set_layer_maps(TerrainLayerId(id), &none).unwrap();
        }
        assert_eq!(
            f.set_layer_maps(TerrainLayerId(200), &none),
            Err(TerrainMapError::PoolFull)
        );
        // A layer that already has a place can still be given new maps.
        assert_eq!(f.set_layer_maps(TerrainLayerId(7), &none), Ok(()));
        assert_eq!(f.counters()[3], ("terrain.layers_with_maps", 16));
    }

    #[test]
    fn the_stage_meets_the_terrain_domains_contract() {
        let stage = terrain_stage();
        assert_eq!(stage.name, TERRAIN_STAGE);
        // Groups 1 and 2 only; the texel function the material's map node calls.
        assert!(!stage.wgsl.contains("@group(0)") && !stage.wgsl.contains("@group(3)"));
        assert!(stage
            .wgsl
            .contains("fn terrain_layer_texel(map: u32, layer: u32,"));
        assert!(stage.wgsl.contains(&format!("fn {}(", stage.vertex_entry)));
        assert!(stage
            .wgsl
            .contains(&format!("fn {}(", stage.fragment_entry)));
        assert_eq!(stage.layout.entries.len(), 9);
        assert_eq!(stage.layers_layout.entries.len(), 5);
        // The table's size in the shader is the feature's.
        assert!(stage.wgsl.contains(&format!(
            "rows: array<vec4<f32>, {}>",
            MAX_WORLD_LAYERS * LAYER_ROWS
        )));
        // A cook with no device takes the stage: the standard pipeline and one for each
        // terrain material.
        let mut cook = euc_materials::PsoCook::new(euc_materials::MaterialSettings::default());
        cook.add_terrain_stage(stage.clone()).unwrap();
        assert!(cook.add_terrain_stage(stage).is_err());
        let mut material = euc_materials::standard_terrain_material();
        material.name = "ground".into();
        cook.add_material(material).unwrap();
        let labels: Vec<String> = cook
            .manifest()
            .unwrap()
            .records
            .into_iter()
            .map(|record| record.label)
            .collect();
        assert_eq!(
            labels,
            [
                "materials.ground.terrain.cdlod",
                "materials.fallback.terrain.cdlod"
            ]
        );
    }
}
