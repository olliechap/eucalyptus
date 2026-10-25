//! `VisHarness`: an id raster pulled from cluster records, with every tile in every bin. It
//! stands in for REND-06's GPU raster and classification, which MAT-03 does not build.
//! Mirrored one-sided instances draw with clockwise front faces, as the renderer's own
//! mirrored draw bins do (REND-13).

use std::collections::BTreeMap;

use euc_materials::SharedRuntime;
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL, VIS_FETCH_WGSL};
use euc_renderer::vis::{
    clusters_of, pack_tile, tile_count, vis_fetch_layout_desc, MaterialBin, VertexSource,
    VisCluster, VIS_CLUSTER_STRIDE,
};
use euc_renderer::{
    BufferRead, BuildContext, GraphTextureDesc, InsertionPoint, PassKind, PrepareContext,
    RenderError, RenderFeature, RenderGraph, ResourceUse, UseKind, View, ViewKind, FLAG_HIDDEN,
    FLAG_MIRRORED, GBUFFER_DEPTH, MATERIAL_BINS, MATERIAL_TILES, VIS_CLUSTERS, VIS_IDS,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindingResource, Buffer, BufferDesc, BufferUsage,
    ColorTarget, CullMode, DepthState, Device, Format, FrontFace, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, PipelineStatus, StoreOp,
};

/// Corners drawn per cluster: `VIS_CLUSTER_TRIANGLES` × 3.
const CORNERS: u32 = 384;

const ENTRIES_WGSL: &str = r#"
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

/// A persistent buffer that grows to what a frame needs.
struct Persistent {
    label: &'static str,
    usage: BufferUsage,
    buffer: Option<(Buffer, u64)>,
}

impl Persistent {
    fn new(label: &'static str, usage: BufferUsage) -> Self {
        Self {
            label,
            usage,
            buffer: None,
        }
    }

    fn write(&mut self, device: &Device, bytes: &[u8]) -> Option<Buffer> {
        let size = (bytes.len() as u64).max(16).next_multiple_of(16);
        if self.buffer.is_none_or(|(_, s)| s < size) {
            if let Some((old, _)) = self.buffer.take() {
                device.destroy_buffer(old);
            }
            let buffer = device
                .create_buffer(&BufferDesc::new(self.label, size, self.usage))
                .ok()?;
            self.buffer = Some((buffer, size));
        }
        let (buffer, _) = self.buffer?;
        if !bytes.is_empty() {
            device.write_buffer(buffer, 0, bytes).ok()?;
        }
        Some(buffer)
    }
}

pub struct VisHarness {
    runtime: SharedRuntime,
    pipelines: Option<[PipelineHandle; 3]>,
    view_layout: Option<BindGroupLayout>,
    fetch_layout: Option<BindGroupLayout>,
    clusters: Persistent,
    bins: Persistent,
    tiles: Persistent,
    /// Clusters drawn last frame: one-sided, one-sided mirrored, two-sided.
    pub drawn: [u32; 3],
}

impl VisHarness {
    pub const NAME: &'static str = "test.vis_harness";

    pub fn new(runtime: SharedRuntime) -> Self {
        let usage = BufferUsage::STORAGE | BufferUsage::INDIRECT | BufferUsage::COPY_DST;
        Self {
            runtime,
            pipelines: None,
            view_layout: None,
            fetch_layout: None,
            clusters: Persistent::new("test.vis.clusters", usage),
            bins: Persistent::new("test.vis.bins", usage),
            tiles: Persistent::new("test.vis.tiles", usage),
            drawn: [0; 3],
        }
    }
}

impl RenderFeature for VisHarness {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::creates(VIS_IDS),
            ResourceUse::creates(VIS_CLUSTERS),
            ResourceUse::creates(MATERIAL_BINS),
            ResourceUse::creates(MATERIAL_TILES),
            ResourceUse::new(
                InsertionPoint::VisibilityBuffer,
                GBUFFER_DEPTH,
                UseKind::Modify,
            ),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let fetch = device.create_bind_group_layout(&vis_fetch_layout_desc())?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{VIS_FETCH_WGSL}{ENTRIES_WGSL}");
        let cache = device.pipeline_cache();
        let pipeline = |cull: CullMode, front_face: FrontFace| {
            let mut desc =
                GraphicsPipelineDesc::new("test.vis_raster", ctx.shaders.stage(&source, "vs_vis"));
            desc.fragment = Some(ctx.shaders.stage(&source, "fs_vis"));
            desc.color_targets = vec![ColorTarget::new(Format::R32Uint)];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.raster.cull = cull;
            desc.raster.front_face = front_face;
            desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), fetch];
            let handle = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), ctx.shaders);
            assert_eq!(
                cache.status(handle),
                PipelineStatus::Ready,
                "{:?}",
                cache.error(handle)
            );
            handle
        };
        self.pipelines = Some([
            pipeline(CullMode::Back, FrontFace::Ccw),
            pipeline(CullMode::Back, FrontFace::Cw),
            pipeline(CullMode::None, FrontFace::Ccw),
        ]);
        self.view_layout = Some(ctx.view_layout);
        self.fetch_layout = Some(fetch);
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let (Some(pipelines), Some(view_layout), Some(fetch_layout)) =
            (self.pipelines, self.view_layout, self.fetch_layout)
        else {
            return;
        };
        let Some(depth_desc) = graph
            .texture(GBUFFER_DEPTH)
            .and_then(|t| graph.texture_desc(t))
        else {
            return;
        };
        let (width, height) = (depth_desc.width, depth_desc.height);
        // Materials resolved this frame, and whether they are two-sided.
        let resolved: BTreeMap<u32, bool> = match self.runtime.lock() {
            Ok(runtime) => runtime
                .frame_draws()
                .iter()
                .filter(|d| d.resolve.is_some())
                .map(|d| (d.material.0, d.two_sided))
                .collect(),
            Err(_) => return,
        };
        let scene = ctx.scene;
        let mut sided: [Vec<VisCluster>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for (slot, geometry, flags) in scene.draw_items() {
            if flags & FLAG_HIDDEN != 0 {
                continue;
            }
            let Some(two_sided) = scene
                .slot_material(slot)
                .and_then(|m| resolved.get(&m.0).copied())
            else {
                continue;
            };
            let Some(range) = scene.meshes().lod_range(geometry, 0) else {
                continue;
            };
            let source = if range.skinned {
                VertexSource::Skinned
            } else {
                VertexSource::Static
            };
            let group = match (two_sided, flags & FLAG_MIRRORED != 0) {
                (true, _) => 2,
                (false, mirrored) => usize::from(mirrored),
            };
            sided[group].extend(clusters_of(slot, 0, range, source));
        }
        self.drawn = sided.each_ref().map(|s| s.len() as u32);
        let records: Vec<u8> = sided.iter().flatten().flat_map(|c| c.to_bytes()).collect();
        debug_assert_eq!(
            records.len() as u64,
            self.drawn.iter().sum::<u32>() as u64 * VIS_CLUSTER_STRIDE
        );
        let (tx, ty) = tile_count(width, height);
        let tiles: Vec<u8> = (0..ty)
            .flat_map(|y| (0..tx).map(move |x| pack_tile(x, y)))
            .flat_map(u32::to_le_bytes)
            .collect();
        let all = MaterialBin {
            tiles: tx * ty,
            first_tile: 0,
        };
        let bins: Vec<u8> = (0..scene.material_count().max(1))
            .flat_map(|m| {
                if resolved.contains_key(&m) {
                    all.to_bytes()
                } else {
                    MaterialBin::default().to_bytes()
                }
            })
            .collect();
        let device = ctx.device;
        let (Some(clusters), Some(bins), Some(tiles)) = (
            self.clusters.write(device, &records),
            self.bins.write(device, &bins),
            self.tiles.write(device, &tiles),
        ) else {
            return;
        };
        graph.import_buffer(VIS_CLUSTERS, clusters, AccessScope::SHADER_READ);
        graph.import_buffer(MATERIAL_BINS, bins, AccessScope::SHADER_READ);
        graph.import_buffer(MATERIAL_TILES, tiles, AccessScope::SHADER_READ);
        graph.create_texture(
            VIS_IDS,
            GraphTextureDesc::new(width, height, Format::R32Uint),
        );
        let meshes = scene.meshes();
        let mesh_buffers = [
            meshes.static_vertices(),
            meshes.skinned_vertices(),
            meshes.indices(),
        ];
        let scene_group = ctx.scene_group;
        let [one_sided, mirrored, two_sided] = self.drawn;
        graph.add_pass(
            "test.vis_raster",
            InsertionPoint::VisibilityBuffer,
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
                        (pipelines[0], one_sided, 0),
                        (pipelines[1], mirrored, one_sided),
                        (pipelines[2], two_sided, one_sided + mirrored),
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
                                "test.vis_fetch",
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
}
