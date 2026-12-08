//! The `visbuffer` pipeline (REND-06): an id raster, material classification into 8 × 8 tile
//! bins, and the default material's resolve into the G-buffer. The contract the passes share is
//! [`crate::vis`].
//!
//! Per main view, [`VisBufferFeature`]:
//!
//! 1. unless another feature produces the ids (below), builds cluster records ([`crate::vis::clusters_of`]) for every instance an id raster draws:
//!    not hidden, not translucent, and either a default material or one a feature resolves this
//!    frame ([`crate::MATERIAL_FLAG_RESOLVED`]). Materials a feature still raster-draws stay out,
//!    so their feature draws them as before. Two-sided materials draw without culling, mirrored
//!    instances with clockwise front faces (REND-13);
//! 2. `renderer.vis_raster` draws the records into [`VIS_IDS`] and `gbuffer.depth`. It runs at
//!    `MaterialClassify`, after every pass that draws into the G-buffer at `VisibilityBuffer`
//!    (characters), so their depth hides what is behind them and no resolve writes over them;
//! 3. `renderer.vis_classify` (also at `MaterialClassify`) bins every 8 × 8 tile once per material
//!    that has a pixel in it, in three compute dispatches: count, prefix sum, write. Bins are
//!    indexed by `MaterialId` up to `GpuScene::material_slots`, and bin `material_slots` (one
//!    past the highest material) holds the tiles with any pixel of a default material, for the
//!    default resolve;
//! 4. `renderer.vis_resolve` (at `MaterialResolve`, before features that add to the G-buffer
//!    there) draws that bin's tiles and writes the default material's G-buffer texel from the
//!    visibility buffer, with [`crate::shaders::GBUFFER_PIXEL_WGSL`], the raster's own text.
//!
//! Material features resolve their bins themselves (`euc_materials`). The deferred feature still
//! clears the G-buffer and draws shadow views, lighting and tonemap; it leaves its G-buffer
//! raster empty while this feature is active ([`visbuffer_active`]).
//!
//! **Producers.** A feature that declares it creates [`VIS_IDS`] ([`BuildContext::creates`])
//! builds before this one and may produce the ids and [`VIS_CLUSTERS`] for every instance an id
//! raster draws ([`id_raster_draws`]), at `MaterialClassify` before the classification, with
//! records in any order; geometry's `CullingFeature` does, from its culled lists and meshlets
//! (GEOM-13). When the view's graph holds both after the producers built, this feature skips
//! steps 1 and 2 and classifies and resolves the producer's ids. Otherwise, with no producer or
//! one that made nothing this frame, its own raster draws every instance at LOD 0, unculled, as
//! the CPU direct draws do for deferred. The pipeline needs compute and indirect draws with a
//! first instance (`DeviceCaps::gpu_driven`); without them [`visbuffer_active`] is false for
//! every feature alike, this one adds nothing, and the deferred raster draws the scene.

use std::collections::HashMap;

use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc,
    ComputePipelineDesc, CullMode, DepthState, Device, Format, FrontFace, GraphicsPipelineDesc,
    LoadOp, PipelineDesc, PipelineHandle, ShaderStages, StoreOp,
};

use crate::deferred::{
    create_pipeline, GBUFFER_ALBEDO, GBUFFER_COLORS, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS,
    GBUFFER_MOTION, GBUFFER_NORMAL,
};
use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::graph::{
    BufferRead, BufferWrite, GraphBufferDesc, GraphTextureDesc, InsertionPoint, PassKind,
    RenderGraph, TextureRead,
};
use crate::scene::{
    GpuScene, FLAG_HIDDEN, FLAG_MIRRORED, MATERIAL_FLAG_FEATURE_DRAWN, MATERIAL_FLAG_RESOLVED,
    MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TWO_SIDED,
};
use crate::shaders::{GBUFFER_PIXEL_WGSL, SCENE_WGSL, VIEW_WGSL, VIS_FETCH_WGSL, VIS_RESOLVE_WGSL};
use crate::view::{View, ViewId, ViewKind};
use crate::vis::{
    clusters_of, tile_count, vis_fetch_layout_desc, vis_resolve_layout_desc, VertexSource,
    VisCluster, MATERIAL_BINS, MATERIAL_BIN_STRIDE, MATERIAL_TILES, VIS_CLUSTERS,
    VIS_CLUSTER_STRIDE, VIS_CLUSTER_TRIANGLES, VIS_IDS, VIS_TILE_SIZE,
};
use crate::RenderError;

/// The feature's name, which [`visbuffer_active`] looks for.
pub const VISBUFFER_FEATURE: &str = "renderer.visbuffer";
/// The id raster, at `MaterialClassify` (see the module docs).
pub const VIS_RASTER_PASS: &str = "renderer.vis_raster";
/// The tile classification, at `MaterialClassify`.
pub const VIS_CLASSIFY_PASS: &str = "renderer.vis_classify";
/// The default material's resolve, at `MaterialResolve`.
pub const VIS_RESOLVE_PASS: &str = "renderer.vis_resolve";
/// Per view, storage: one cursor per bin while the classification writes tiles.
const VIS_CURSORS: &str = "renderer.vis.cursors";
/// Corners drawn per record: [`VIS_CLUSTER_TRIANGLES`] × 3.
const CORNERS: u32 = VIS_CLUSTER_TRIANGLES * 3;

/// True when the `visbuffer` pipeline draws this frame's opaque scene: [`VisBufferFeature`] is
/// enabled and the device can run it. Every feature asks this before it builds, so they agree:
/// the deferred feature leaves its G-buffer raster empty when it is true and draws as ever when
/// it is false, and a producer of [`VIS_IDS`] (see the module docs) may draw every instance into
/// them when it is true.
pub fn visbuffer_active(ctx: &BuildContext<'_>) -> bool {
    ctx.has_feature(VISBUFFER_FEATURE) && ctx.device.caps().gpu_driven()
}

/// The bin of the tiles with any pixel of a default material: one past the highest material
/// (`GpuScene::material_slots`).
pub fn default_bin(material_slots: u32) -> u32 {
    material_slots.max(1)
}

/// Entries the tile list needs for a render size and `GpuScene::material_slots`, at most:
/// every tile in every bin a tile can be in.
pub fn tile_capacity(width: u32, height: u32, material_slots: u32) -> u32 {
    let (tx, ty) = tile_count(width, height);
    // A tile holds at most one pixel's worth of materials each, and joins the default bin.
    tx * ty * (material_slots.clamp(1, VIS_TILE_SIZE * VIS_TILE_SIZE) + 1)
}

/// True when an id raster draws instances of a material with these flags (as uploaded this
/// frame): not translucent, and drawn by default or resolved by a feature this frame.
pub fn id_raster_draws(flags: u32) -> bool {
    flags & MATERIAL_FLAG_TRANSLUCENT == 0
        && (flags & MATERIAL_FLAG_FEATURE_DRAWN == 0 || flags & MATERIAL_FLAG_RESOLVED != 0)
}

/// The cluster records of one view's id raster, grouped one-sided, one-sided mirrored, then
/// two-sided, and each group's record count.
pub fn raster_clusters(scene: &GpuScene) -> (Vec<VisCluster>, [u32; 3]) {
    let mut groups: [Vec<VisCluster>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (slot, geometry, flags) in scene.draw_items() {
        if flags & FLAG_HIDDEN != 0 {
            continue;
        }
        let Some(material) = scene.slot_material(slot) else {
            continue;
        };
        let material_flags = scene.uploaded_material_flags(material);
        if !id_raster_draws(material_flags) {
            continue;
        }
        let Some(range) = scene.meshes().lod_range(geometry, 0) else {
            continue;
        };
        let source = if range.skinned {
            VertexSource::Skinned
        } else {
            VertexSource::Static
        };
        let group = if material_flags & MATERIAL_FLAG_TWO_SIDED != 0 {
            2
        } else {
            usize::from(flags & FLAG_MIRRORED != 0)
        };
        groups[group].extend(clusters_of(slot, 0, range, source));
    }
    let counts = groups.each_ref().map(|g| g.len() as u32);
    (groups.into_iter().flatten().collect(), counts)
}

/// The CPU twin of `renderer.vis_classify`: each bin's tiles ([`crate::vis::pack_tile`]),
/// sorted, for a visibility buffer `ids` of `width` × `height`, the view's `records`, each
/// slot's material and each material's flags. Bin [`default_bin`] holds the tiles with a pixel
/// of a material that no feature draws. The GPU writes a bin's tiles in any order.
pub fn classify_tiles(
    ids: &[u32],
    width: u32,
    height: u32,
    records: &[VisCluster],
    material_of_slot: impl Fn(u32) -> Option<u32>,
    flags_of: impl Fn(u32) -> u32,
    material_slots: u32,
) -> Vec<Vec<u32>> {
    let default = default_bin(material_slots);
    let mut bins = vec![Vec::new(); default as usize + 1];
    let (tiles_x, tiles_y) = tile_count(width, height);
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let mut materials = Vec::new();
            let mut any_default = false;
            for y in ty * VIS_TILE_SIZE..((ty + 1) * VIS_TILE_SIZE).min(height) {
                for x in tx * VIS_TILE_SIZE..((tx + 1) * VIS_TILE_SIZE).min(width) {
                    let id = ids[(y * width + x) as usize];
                    let Some((cluster, _)) = crate::vis::decode_vis_id(id) else {
                        continue;
                    };
                    let Some(m) = records
                        .get(cluster as usize)
                        .and_then(|c| material_of_slot(c.slot))
                        .filter(|&m| m < default)
                    else {
                        continue;
                    };
                    any_default |= flags_of(m) & MATERIAL_FLAG_FEATURE_DRAWN == 0;
                    if !materials.contains(&m) {
                        materials.push(m);
                    }
                }
            }
            let tile = crate::vis::pack_tile(tx, ty);
            for m in materials {
                bins[m as usize].push(tile);
            }
            if any_default {
                bins[default as usize].push(tile);
            }
        }
    }
    for bin in &mut bins {
        bin.sort_unstable();
    }
    bins
}

const RASTER_WGSL: &str = r#"
struct VisOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) id: u32,
};

@vertex
fn vs_vis(@builtin(vertex_index) corner: u32, @builtin(instance_index) cluster: u32) -> VisOut {
    var out: VisOut;
    out.clip = vis_cluster_clip(cluster, corner);
    out.id = ((cluster + 1u) << VIS_TRIANGLE_BITS) | (corner / 3u);
    return out;
}

@fragment
fn fs_vis(in: VisOut) -> @location(0) vec4<u32> {
    return vec4<u32>(in.id, 0u, 0u, 0u);
}
"#;

/// Group 2 of the classification: the ids, the records, the bins, the cursors, the tiles and
/// `(bins, default bin, tile capacity, 0)`.
const CLASSIFY_WGSL: &str = r#"
@group(2) @binding(0) var vis_ids: texture_2d<u32>;
@group(2) @binding(1) var<storage, read> vis_clusters: array<vec4<u32>>;
@group(2) @binding(2) var<storage, read_write> bins: array<atomic<u32>>;
@group(2) @binding(3) var<storage, read_write> cursors: array<atomic<u32>>;
@group(2) @binding(4) var<storage, read_write> tiles: array<u32>;
@group(2) @binding(5) var<uniform> params: vec4<u32>;

const NO_BIN: u32 = 0xffffffffu;
var<workgroup> tile_bins: array<u32, 64>;
var<workgroup> tile_default: atomic<u32>;

// The material of the pixel's triangle, or NO_BIN.
fn pixel_material(p: vec2<u32>) -> u32 {
    // The render rectangle: the ids may be allocated larger (POST-18).
    let size = vec2<u32>(u_view.viewport.xy);
    if (p.x >= size.x || p.y >= size.y) {
        return NO_BIN;
    }
    let id = textureLoad(vis_ids, vec2<i32>(p), 0).x;
    if (id == 0u) {
        return NO_BIN;
    }
    let cluster = (id >> 7u) - 1u;
    if (cluster >= arrayLength(&vis_clusters)) {
        return NO_BIN;
    }
    let material = instance_material(vis_clusters[cluster].x & SLOT_MASK);
    if (material >= params.x) {
        return NO_BIN;
    }
    return material;
}

// Gathers the tile's materials. Returns the pixel's material when this pixel is the first of
// it in the tile, else NO_BIN; `tile_default` says whether any pixel is a default material's.
fn gather(wg: vec2<u32>, i: u32) -> u32 {
    let m = pixel_material(wg * 8u + vec2<u32>(i % 8u, i / 8u));
    tile_bins[i] = m;
    if (i == 0u) {
        atomicStore(&tile_default, 0u);
    }
    workgroupBarrier();
    if (m == NO_BIN) {
        return NO_BIN;
    }
    if ((material_flags(m) & MATERIAL_FEATURE_DRAWN) == 0u) {
        atomicMax(&tile_default, 1u);
    }
    for (var j = 0u; j < i; j = j + 1u) {
        if (tile_bins[j] == m) {
            return NO_BIN;
        }
    }
    return m;
}

@compute @workgroup_size(64)
fn cs_count(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    let first = gather(wg.xy, i);
    if (first != NO_BIN) {
        atomicAdd(&bins[first * 4u + 1u], 1u);
    }
    workgroupBarrier();
    if (i == 0u && atomicLoad(&tile_default) != 0u) {
        atomicAdd(&bins[params.y * 4u + 1u], 1u);
    }
}

// One invocation: each bin's first tile is the tiles of the bins before it.
@compute @workgroup_size(1)
fn cs_scan() {
    var offset = 0u;
    for (var b = 0u; b <= params.y; b = b + 1u) {
        atomicStore(&bins[b * 4u + 3u], offset);
        atomicStore(&cursors[b], offset);
        offset = offset + atomicLoad(&bins[b * 4u + 1u]);
    }
}

fn put(bin: u32, wg: vec2<u32>) {
    let at = atomicAdd(&cursors[bin], 1u);
    if (at < params.z) {
        tiles[at] = wg.x | (wg.y << 16u);
    }
}

@compute @workgroup_size(64)
fn cs_write(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    let first = gather(wg.xy, i);
    if (first != NO_BIN) {
        put(first, wg.xy);
    }
    workgroupBarrier();
    if (i == 0u && atomicLoad(&tile_default) != 0u) {
        put(params.y, wg.xy);
    }
}
"#;

/// The default material's resolve over the default bin's tiles: the pixel's triangle rebuilt
/// from the visibility buffer, and the raster's G-buffer texel for it.
const RESOLVE_WGSL: &str = r#"
@vertex
fn vs_resolve(@builtin(vertex_index) corner: u32, @builtin(instance_index) tile: u32) -> @builtin(position) vec4<f32> {
    return vis_tile_corner(tile, corner);
}

@fragment
fn fs_resolve(@builtin(position) pos: vec4<f32>) -> GBufferOut {
    let id = vis_id_at(vec2<i32>(pos.xy));
    if (id == 0u) {
        discard;
    }
    let ct = vis_decode(id);
    if (ct.x >= arrayLength(&vis_clusters)) {
        discard;
    }
    let c = vis_cluster(ct.x);
    // A feature resolves its own materials.
    if ((material_flags(instance_material(c.slot)) & (MATERIAL_FEATURE_DRAWN | MATERIAL_TRANSLUCENT)) != 0u) {
        discard;
    }
    let tri = vis_triangle(c, ct.y);
    let v0 = vis_world_vertex(c.slot, c.source, tri.x);
    let v1 = vis_world_vertex(c.slot, c.source, tri.y);
    let v2 = vis_world_vertex(c.slot, c.source, tri.z);
    let c0 = u_view.view_proj * vec4<f32>(v0.world, 1.0);
    let c1 = u_view.view_proj * vec4<f32>(v1.world, 1.0);
    let c2 = u_view.view_proj * vec4<f32>(v2.world, 1.0);
    let bary = vis_barycentrics(c0, c1, c2, pos.xy);
    if (!bary.ok) {
        discard;
    }
    let b = bary.b;
    // A mirrored instance's outer faces wind clockwise (REND-13).
    let front = bary.front != instance_mirrored(c.slot);
    let prev = vis_interp4(
        b,
        u_view.prev_view_proj * vec4<f32>(v0.prev_world, 1.0),
        u_view.prev_view_proj * vec4<f32>(v1.prev_world, 1.0),
        u_view.prev_view_proj * vec4<f32>(v2.prev_world, 1.0),
    );
    return gbuffer_pixel(
        c.slot,
        c.lod,
        vis_interp3(b, v0.normal, v1.normal, v2.normal),
        front,
        vis_interp2(b, v0.uv, v1.uv, v2.uv),
        vis_interp4(b, c0, c1, c2),
        prev,
    );
}
"#;

struct VisGpu {
    /// One-sided, one-sided mirrored, two-sided.
    raster: [PipelineHandle; 3],
    classify: [PipelineHandle; 3],
    resolve: PipelineHandle,
    fetch_layout: BindGroupLayout,
    classify_layout: BindGroupLayout,
    resolve_layout: BindGroupLayout,
}

/// A buffer kept per view that grows to what a frame needs.
struct ViewBuffer {
    buffer: Buffer,
    size: u64,
}

/// The `visbuffer` pipeline's id raster, classification and default resolve (see the module
/// docs).
#[derive(Default)]
pub struct VisBufferFeature {
    gpu: Option<VisGpu>,
    /// Each view's cluster records and classification parameters.
    clusters: HashMap<ViewId, ViewBuffer>,
    params: HashMap<ViewId, Buffer>,
    /// Records drawn for the last main view built: one-sided, mirrored, two-sided.
    drawn: [u32; 3],
    /// The pipeline ran for the last main view built.
    active: bool,
    /// Another feature produced the last main view's ids.
    produced: bool,
}

impl VisBufferFeature {
    pub const NAME: &'static str = VISBUFFER_FEATURE;

    pub fn new() -> Self {
        Self::default()
    }

    /// The view's record buffer, grown to `bytes` and filled with them.
    fn write_clusters(
        &mut self,
        device: &Device,
        view: ViewId,
        bytes: &[u8],
    ) -> Result<Buffer, RenderError> {
        let size = (bytes.len() as u64)
            .max(VIS_CLUSTER_STRIDE)
            .next_power_of_two();
        let current = self.clusters.get(&view).filter(|b| b.size >= size);
        let buffer = match current {
            Some(b) => b.buffer,
            None => {
                if let Some(old) = self.clusters.remove(&view) {
                    device.destroy_buffer(old.buffer);
                }
                let buffer = device.create_buffer(&BufferDesc::new(
                    "renderer.vis.clusters",
                    size,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                self.clusters.insert(view, ViewBuffer { buffer, size });
                buffer
            }
        };
        if !bytes.is_empty() {
            device.write_buffer(buffer, 0, bytes)?;
        }
        Ok(buffer)
    }

    fn write_params(
        &mut self,
        device: &Device,
        view: ViewId,
        words: [u32; 4],
    ) -> Result<Buffer, RenderError> {
        let buffer = match self.params.get(&view) {
            Some(b) => *b,
            None => {
                let b = device.create_buffer(&BufferDesc::new(
                    "renderer.vis.params",
                    16,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                ))?;
                self.params.insert(view, b);
                b
            }
        };
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        device.write_buffer(buffer, 0, &bytes)?;
        Ok(buffer)
    }
}

fn storage(binding: u32, stages: ShaderStages, read_only: bool) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry::new(
        binding,
        stages,
        if read_only {
            BindingType::STORAGE_READ
        } else {
            BindingType::STORAGE_RW
        },
    )
}

impl RenderFeature for VisBufferFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the gone view's cluster records and classification parameters (REND-46).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(old) = self.clusters.remove(&view) {
            device.destroy_buffer(old.buffer);
        }
        if let Some(old) = self.params.remove(&view) {
            device.destroy_buffer(old);
        }
    }

    /// Frees every view's cluster records and parameters, in view order (REND-52).
    fn destroy(&mut self, device: &Device) {
        let mut views: Vec<ViewId> = self
            .clusters
            .keys()
            .chain(self.params.keys())
            .copied()
            .collect();
        views.sort_unstable();
        views.dedup();
        for view in views {
            self.forget_view(device, view);
        }
    }

    /// Creates the visibility resources; draws ids and depth after the G-buffer passes; resolves
    /// the default material first at `MaterialResolve`, before features that add to the
    /// G-buffer there, so a surface they draw in front is never overwritten.
    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = vec![
            // A producer (geometry's culling) creates the ids and records; this feature builds
            // after it then and classifies what it drew (see `build`).
            ResourceUse::new(InsertionPoint::MaterialClassify, VIS_IDS, UseKind::Fallback),
            ResourceUse::new(
                InsertionPoint::MaterialClassify,
                VIS_CLUSTERS,
                UseKind::Fallback,
            ),
            ResourceUse::creates(MATERIAL_BINS),
            ResourceUse::creates(MATERIAL_TILES),
            ResourceUse::new(
                InsertionPoint::MaterialClassify,
                GBUFFER_DEPTH,
                UseKind::Modify,
            ),
        ];
        uses.extend(
            GBUFFER_COLORS.iter().map(|name| {
                ResourceUse::new(InsertionPoint::MaterialResolve, name, UseKind::Write)
            }),
        );
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        if !device.caps().gpu_driven() {
            return Ok(());
        }
        let shaders = ctx.shaders;
        let fetch_layout = device.create_bind_group_layout(&vis_fetch_layout_desc())?;
        let resolve_layout = device.create_bind_group_layout(&vis_resolve_layout_desc())?;
        let compute = ShaderStages::COMPUTE;
        let classify_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "renderer.vis_classify",
            vec![
                BindGroupLayoutEntry::new(0, compute, BindingType::TEXTURE_2D_UINT),
                storage(1, compute, true),
                storage(2, compute, false),
                storage(3, compute, false),
                storage(4, compute, false),
                BindGroupLayoutEntry::new(5, compute, BindingType::UniformBuffer),
            ],
        ))?;
        let scene_layout = ctx.scene.layout();
        let raster_source = format!("{VIEW_WGSL}{SCENE_WGSL}{VIS_FETCH_WGSL}{RASTER_WGSL}");
        let raster = |cull: CullMode, front_face: FrontFace, label: &str| {
            let mut desc =
                GraphicsPipelineDesc::new(label, shaders.stage(&raster_source, "vs_vis"));
            desc.fragment = Some(shaders.stage(&raster_source, "fs_vis"));
            desc.color_targets = vec![ColorTarget::new(Format::R32Uint)];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.raster.cull = cull;
            desc.raster.front_face = front_face;
            desc.layouts = vec![ctx.view_layout, scene_layout, fetch_layout];
            create_pipeline(device, shaders, PipelineDesc::Graphics(desc))
        };
        let raster = [
            raster(CullMode::Back, FrontFace::Ccw, "renderer.vis_raster")?,
            raster(
                CullMode::Back,
                FrontFace::Cw,
                "renderer.vis_raster.mirrored",
            )?,
            raster(
                CullMode::None,
                FrontFace::Ccw,
                "renderer.vis_raster.two_sided",
            )?,
        ];
        let classify_source = format!("{VIEW_WGSL}{SCENE_WGSL}{CLASSIFY_WGSL}");
        let classify = |entry: &str| {
            create_pipeline(
                device,
                shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: format!("renderer.vis_classify.{entry}"),
                    shader: shaders.stage(&classify_source, entry),
                    layouts: vec![ctx.view_layout, scene_layout, classify_layout],
                    push_constant_bytes: 0,
                }),
            )
        };
        let classify = [
            classify("cs_count")?,
            classify("cs_scan")?,
            classify("cs_write")?,
        ];
        let resolve_source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{VIS_FETCH_WGSL}{VIS_RESOLVE_WGSL}{GBUFFER_PIXEL_WGSL}{RESOLVE_WGSL}"
        );
        let mut desc = GraphicsPipelineDesc::new(
            VIS_RESOLVE_PASS,
            shaders.stage(&resolve_source, "vs_resolve"),
        );
        desc.fragment = Some(shaders.stage(&resolve_source, "fs_resolve"));
        desc.color_targets = vec![
            ColorTarget::new(Format::Rgba8UnormSrgb),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rg16Float),
            ColorTarget::new(Format::R32Uint),
        ];
        desc.raster.cull = CullMode::None;
        desc.layouts = vec![ctx.view_layout, scene_layout, resolve_layout];
        let resolve = create_pipeline(device, shaders, PipelineDesc::Graphics(desc))?;
        self.gpu = Some(VisGpu {
            raster,
            classify,
            resolve,
            fetch_layout,
            classify_layout,
            resolve_layout,
        });
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        self.active = visbuffer_active(ctx);
        // A producer builds first (its `Create` orders it before this feature's `Fallback`), so
        // whether it made the ids this frame is in the graph; one that declares them and makes
        // nothing leaves the raster to this feature.
        self.produced =
            self.active && graph.texture(VIS_IDS).is_some() && graph.buffer(VIS_CLUSTERS).is_some();
        self.drawn = [0; 3];
        if !self.active {
            return;
        }
        let Some(gpu) = &self.gpu else { return };
        let (raster, classify, resolve) = (gpu.raster, gpu.classify, gpu.resolve);
        let (fetch_layout, classify_layout, resolve_layout) =
            (gpu.fetch_layout, gpu.classify_layout, gpu.resolve_layout);
        let Some(depth_desc) = graph
            .texture(GBUFFER_DEPTH)
            .and_then(|t| graph.texture_desc(t))
        else {
            return;
        };
        // Buffers sized for the allocation, so a dynamic-resolution step keeps them; tiles
        // cover the rectangle drawn this frame (POST-18).
        let (alloc_w, alloc_h) = (depth_desc.width, depth_desc.height);
        let [width, height] = depth_desc.drawn_size();
        let scene = ctx.scene;
        let bins = default_bin(scene.material_slots());
        let capacity = tile_capacity(alloc_w, alloc_h, scene.material_slots());
        let device = ctx.device;
        let params = match self.write_params(device, view.id, [bins, bins, capacity, 0]) {
            Ok(params) => params,
            Err(e) => {
                eprintln!("renderer: the visibility buffer is off this frame: {e}");
                return;
            }
        };
        if !self.produced {
            let (records, groups) = raster_clusters(scene);
            self.drawn = groups;
            let bytes: Vec<u8> = records.iter().flat_map(|c| c.to_bytes()).collect();
            let clusters = match self.write_clusters(device, view.id, &bytes) {
                Ok(clusters) => clusters,
                Err(e) => {
                    eprintln!("renderer: the visibility buffer is off this frame: {e}");
                    return;
                }
            };
            graph.import_buffer(VIS_CLUSTERS, clusters, AccessScope::COPY_DST);
            graph.create_texture(
                VIS_IDS,
                GraphTextureDesc {
                    format: Format::R32Uint,
                    mips: 1,
                    layers: 1,
                    ..depth_desc
                },
            );
        }
        graph.create_buffer(
            MATERIAL_BINS,
            GraphBufferDesc {
                size: u64::from(bins + 1) * MATERIAL_BIN_STRIDE,
            },
        );
        graph.create_buffer(
            VIS_CURSORS,
            GraphBufferDesc {
                size: u64::from(bins + 1) * 4,
            },
        );
        graph.create_buffer(
            MATERIAL_TILES,
            GraphBufferDesc {
                size: u64::from(capacity.max(1)) * 4,
            },
        );

        let meshes = scene.meshes();
        let mesh_buffers = [
            meshes.static_vertices(),
            meshes.skinned_vertices(),
            meshes.indices(),
        ];
        let scene_group = ctx.scene_group;
        let view_layout = ctx.view_layout;
        let [one_sided, mirrored, two_sided] = self.drawn;
        if !self.produced {
            graph.add_pass(
                VIS_RASTER_PASS,
                InsertionPoint::MaterialClassify,
                PassKind::Raster,
                move |pass| {
                    if let Some(ids) = pass.texture(VIS_IDS) {
                        pass.color_target(0, ids, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    }
                    if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
                    let clusters = pass
                        .buffer(VIS_CLUSTERS)
                        .map(|b| pass.read_buffer(b, BufferRead::Storage));
                    Box::new(move |ctx| {
                        let (Some(clusters), Some(view)) =
                            (clusters.and_then(|b| ctx.buffer(b)), ctx.view_uniforms())
                        else {
                            return;
                        };
                        if !ctx.begin_render_pass() {
                            return;
                        }
                        for (pipeline, count, first) in [
                            (raster[0], one_sided, 0),
                            (raster[1], mirrored, one_sided),
                            (raster[2], two_sided, one_sided + mirrored),
                        ] {
                            if count == 0 {
                                continue;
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
                            ctx.encoder.set_bind_group(1, scene_group);
                            ctx.encoder.bind_transient(
                                2,
                                &BindGroupDesc::sequential(
                                    "renderer.vis_fetch",
                                    fetch_layout,
                                    vec![
                                        BindingResource::buffer(clusters),
                                        BindingResource::buffer(mesh_buffers[0]),
                                        BindingResource::buffer(mesh_buffers[1]),
                                        BindingResource::buffer(mesh_buffers[2]),
                                    ],
                                ),
                            );
                            ctx.encoder.draw(CORNERS, count, 0, first);
                        }
                        ctx.end_render_pass();
                    })
                },
            );
        }

        let (tiles_x, tiles_y) = tile_count(width, height);
        let bin_init: Vec<u8> = (0..=bins)
            .flat_map(|_| [6u32, 0, 0, 0])
            .flat_map(u32::to_le_bytes)
            .collect();
        graph.add_pass(
            VIS_CLASSIFY_PASS,
            InsertionPoint::MaterialClassify,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let ids = pass
                    .texture(VIS_IDS)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let clusters = pass
                    .buffer(VIS_CLUSTERS)
                    .map(|b| pass.read_buffer(b, BufferRead::Storage));
                let mut write = |name: &str| {
                    pass.buffer(name)
                        .map(|b| pass.write_buffer(b, BufferWrite::Storage))
                };
                let (bins_out, cursors, tiles) = (
                    write(MATERIAL_BINS),
                    write(VIS_CURSORS),
                    write(MATERIAL_TILES),
                );
                Box::new(move |ctx| {
                    let (
                        Some(ids),
                        Some(clusters),
                        Some(bins),
                        Some(cursors),
                        Some(tiles),
                        Some(view),
                    ) = (
                        ids.and_then(|t| ctx.texture(t)),
                        clusters.and_then(|b| ctx.buffer(b)),
                        bins_out.and_then(|b| ctx.buffer(b)),
                        cursors.and_then(|b| ctx.buffer(b)),
                        tiles.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    )
                    else {
                        return;
                    };
                    ctx.encoder.update_buffer(bins, 0, &bin_init);
                    let group = BindGroupDesc::sequential(
                        "renderer.vis_classify",
                        classify_layout,
                        vec![
                            BindingResource::Texture(ids),
                            BindingResource::buffer(clusters),
                            BindingResource::buffer(bins),
                            BindingResource::buffer(cursors),
                            BindingResource::buffer(tiles),
                            BindingResource::buffer(params),
                        ],
                    );
                    // One compute pass per step, so each sees the last one's writes.
                    for (step, (pipeline, x, y)) in [
                        (classify[0], tiles_x, tiles_y),
                        (classify[1], 1, 1),
                        (classify[2], tiles_x, tiles_y),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if x == 0 || y == 0 {
                            continue;
                        }
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new(format!(
                                "{VIS_CLASSIFY_PASS}.{step}"
                            )));
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "renderer.view",
                                view_layout,
                                vec![BindingResource::buffer(view)],
                            ),
                        );
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.encoder.bind_transient(2, &group);
                        ctx.encoder.dispatch(x, y, 1);
                        ctx.encoder.end_compute_pass();
                    }
                })
            },
        );

        let targets = [
            GBUFFER_ALBEDO,
            GBUFFER_NORMAL,
            GBUFFER_EMISSIVE,
            GBUFFER_MOTION,
            GBUFFER_IDS,
        ];
        let default_offset = u64::from(bins) * MATERIAL_BIN_STRIDE;
        graph.add_pass(
            VIS_RESOLVE_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                for (slot, name) in targets.iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                let ids = pass
                    .texture(VIS_IDS)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let mut read = |name: &str, usage: BufferRead| {
                    pass.buffer(name).map(|b| pass.read_buffer(b, usage))
                };
                let clusters = read(VIS_CLUSTERS, BufferRead::Storage);
                let tiles = read(MATERIAL_TILES, BufferRead::Storage);
                let bins = read(MATERIAL_BINS, BufferRead::Indirect);
                Box::new(move |ctx| {
                    let (Some(ids), Some(clusters), Some(tiles), Some(bins), Some(view)) = (
                        ids.and_then(|t| ctx.texture(t)),
                        clusters.and_then(|b| ctx.buffer(b)),
                        tiles.and_then(|b| ctx.buffer(b)),
                        bins.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(resolve);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "renderer.view",
                            view_layout,
                            vec![BindingResource::buffer(view)],
                        ),
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.encoder.bind_transient(
                        2,
                        &BindGroupDesc::sequential(
                            "renderer.vis_resolve",
                            resolve_layout,
                            vec![
                                BindingResource::buffer(clusters),
                                BindingResource::buffer(mesh_buffers[0]),
                                BindingResource::buffer(mesh_buffers[1]),
                                BindingResource::buffer(mesh_buffers[2]),
                                BindingResource::Texture(ids),
                                BindingResource::buffer(tiles),
                            ],
                        ),
                    );
                    ctx.encoder.draw_indirect(bins, default_offset);
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let [one_sided, mirrored, two_sided] = self.drawn.map(u64::from);
        vec![
            ("active", u64::from(self.active)),
            ("produced", u64::from(self.produced)),
            ("clusters", one_sided + mirrored + two_sided),
            ("clusters.mirrored", mirrored),
            ("clusters.two_sided", two_sided),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_rasters_draw_default_and_resolved_opaque_materials() {
        assert!(id_raster_draws(0));
        assert!(id_raster_draws(MATERIAL_FLAG_TWO_SIDED));
        assert!(!id_raster_draws(MATERIAL_FLAG_FEATURE_DRAWN));
        assert!(id_raster_draws(
            MATERIAL_FLAG_FEATURE_DRAWN | MATERIAL_FLAG_RESOLVED
        ));
        assert!(!id_raster_draws(MATERIAL_FLAG_TRANSLUCENT));
        assert!(!id_raster_draws(
            MATERIAL_FLAG_TRANSLUCENT | MATERIAL_FLAG_FEATURE_DRAWN | MATERIAL_FLAG_RESOLVED
        ));
    }

    #[test]
    fn tile_capacity_covers_every_bin_a_tile_can_join() {
        // 16 × 12 tiles; three materials and the default bin.
        assert_eq!(tile_capacity(128, 92, 3), 16 * 12 * 4);
        // At most 64 materials in one tile, plus the default bin.
        assert_eq!(tile_capacity(8, 8, 500), 65);
        assert_eq!(default_bin(0), 1);
        assert_eq!(default_bin(7), 7);
    }
}
