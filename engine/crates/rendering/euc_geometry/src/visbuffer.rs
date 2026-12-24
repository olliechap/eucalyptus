//! The visibility buffer geometry produces (GEOM-13).
//!
//! When the renderer runs the `visbuffer` pipeline ([`euc_renderer::visbuffer_active`]),
//! [`crate::CullingFeature`] writes `vis.clusters` and `vis.ids` for every instance an id raster
//! draws ([`euc_renderer::visbuffer::id_raster_draws`]), in place of the renderer's unculled
//! raster:
//!
//! - the instance cull writes, for each instance it keeps, the records of the LOD it chose:
//!   runs of [`VIS_CLUSTER_TRIANGLES`] triangles of that LOD's index range
//!   ([`euc_renderer::vis::clusters_of`] on the GPU), and two-pass occlusion's late cull does the
//!   same for what it finds visible;
//! - the meshlet cull ([`crate::meshlet`]) writes its survivors into the same record space, and
//!   instances with meshlets leave the instance cull in main views, so every instance has
//!   records from one place;
//! - records go into three regions of `vis.clusters`, one-sided, mirrored and two-sided, each
//!   [`VisFrame::capacity`] records long, counted by three indirect draws in [`VIS_DRAWS`];
//! - [`VIS_RASTER_PASS`] draws the first pass's records at `MaterialClassify`, after the
//!   G-buffer passes, so characters' depth hides what is behind them; the late cull's records
//!   follow each region's first-pass records and [`VIS_RASTER_LATE_PASS`] draws them after it,
//!   before the renderer classifies the tiles.
//!
//! Under the `deferred` pipeline only the meshlet cull writes records, and the raster runs at
//! `VisibilityBuffer` (GEOM-02). The capacity is an upper bound kept on the CPU: the meshlet work
//! items plus, per instance, the most records any of its LODs makes. It is worked out again only
//! when the scene's slots or geometries change ([`euc_renderer::GpuScene::draw_revision`],
//! [`euc_renderer::MeshPool::geometry_revision`]), so a frame's CPU cost does not grow with the
//! instance count. Before each raster a one-thread pass clamps the draws to their regions, so a
//! bound that is still too small drops records instead of drawing outside them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL, VIS_FETCH_WGSL};
use euc_renderer::vis::{
    vis_fetch_layout_desc, VisCluster, VIS_CLUSTER_STRIDE, VIS_CLUSTER_TRIANGLES,
};
use euc_renderer::{
    BufferRead, BufferWrite, InsertionPoint, PassKind, PrepareContext, RenderError, RenderGraph,
    ViewId, GBUFFER_DEPTH, VIS_CLUSTERS, VIS_IDS,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc, ComputePipelineDesc, CullMode,
    DepthState, Device, Format, FrontFace, GraphicsPipelineDesc, LoadOp, PipelineDesc,
    PipelineHandle, ShaderStages, StoreOp,
};

/// The graph buffer with the id raster's indirect draws: three `[384, records, 0, first]` for
/// the first pass's records (one-sided, mirrored, two-sided), then three for the late pass's,
/// then each group's records dropped at its region's end and a pad word.
pub const VIS_DRAWS: &str = "geometry.vis.draws";
/// Record groups: one-sided, one-sided mirrored (clockwise front faces), two-sided.
pub const VIS_GROUPS: u32 = 3;
/// The id raster of the first pass's records.
pub const VIS_RASTER_PASS: &str = "geometry.vis_raster";
/// The id raster of the late cull's records (two-pass occlusion, `visbuffer` only).
pub const VIS_RASTER_LATE_PASS: &str = "geometry.vis_raster_late";
/// `u32` words of [`VIS_DRAWS`].
pub(crate) const VIS_DRAW_WORDS: u64 = 28;
/// Corners drawn per record: [`VIS_CLUSTER_TRIANGLES`] × 3.
const CORNERS: u32 = VIS_CLUSTER_TRIANGLES * 3;

/// Whether an id raster draws a material, as `euc_renderer::visbuffer::id_raster_draws` says,
/// from the flags uploaded this frame. Both culls include it after the scene prelude.
pub(crate) const ID_RASTER_WGSL: &str = r#"
fn id_raster_draws(material: u32) -> bool {
    let f = material_flags(material);
    return (f & MATERIAL_TRANSLUCENT) == 0u
        && ((f & MATERIAL_FEATURE_DRAWN) == 0u || (f & MATERIAL_RESOLVED) != 0u);
}

// The record group: two-sided materials, then mirrored instances, then the rest.
fn vis_group(slot: u32, material: u32) -> u32 {
    if ((material_flags(material) & MATERIAL_TWO_SIDED) != 0u) {
        return 2u;
    }
    return select(0u, 1u, instance_mirrored(slot));
}
"#;

/// The id raster: `draw(384, n, 0, first)` per group, as `euc_renderer::vis` lays ids out.
const VIS_RASTER_WGSL: &str = r#"
struct VisOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) id: u32,
    // The impostor's share of a fading instance (`VisCluster::fade`, GEOM-26), or 0.
    @location(1) @interpolate(flat) fade: u32,
    // The instance's flags in a view that fades (REND-59), or 0.
    @location(2) @interpolate(flat) flags: u32,
};

@vertex
fn vs_vis(@builtin(vertex_index) corner: u32, @builtin(instance_index) cluster: u32) -> VisOut {
    var out: VisOut;
    out.clip = vis_cluster_clip(cluster, corner);
    out.id = ((cluster + 1u) << VIS_TRIANGLE_BITS) | (corner / 3u);
    out.fade = (vis_clusters[cluster].w >> 12u) & 15u;
    out.flags = 0u;
    if (view_fades()) {
        out.flags = instance_flags(vis_clusters[cluster].x);
    }
    return out;
}

@fragment
fn fs_vis(in: VisOut) -> @location(0) vec4<u32> {
    // A fading instance's mesh leaves the impostor's pixels, as the G-buffer raster does.
    if (mesh_faded_out(in.clip.xy, in.fade)) {
        discard;
    }
    if (view_faded_out(in.clip, in.flags)) {
        discard;
    }
    return vec4<u32>(in.id, 0u, 0u, 0u);
}
"#;

/// Keeps each draw inside its group's region, so a capacity worked out from a stale scene drops
/// records rather than draws another group's or reads past the buffer. The culls stop writing
/// at the capacity but count every record they meant to write.
const VIS_CLAMP_WGSL: &str = r#"
@group(0) @binding(0) var<storage, read_write> draws: array<u32>;

@compute @workgroup_size(1)
fn vis_clamp() {
    // Group 1's first-pass draw starts at the capacity (`initial_draws`).
    let capacity = draws[7];
    for (var g = 0u; g < 3u; g = g + 1u) {
        let wanted = draws[g * 4u + 1u];
        // Records past the region: counted, so a reader sees the bound was reached (GEOM-18).
        draws[24u + g] = draws[24u + g] + (wanted - min(wanted, capacity));
        draws[g * 4u + 1u] = min(wanted, capacity);
        let first = draws[12u + g * 4u + 3u];
        let end = (g + 1u) * capacity;
        let inside = first >= g * capacity && first < end;
        draws[12u + g * 4u + 1u] = select(0u, min(draws[12u + g * 4u + 1u], end - first), inside);
    }
}
"#;

/// One main view's records, read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisFrame {
    /// Every record per group (one-sided, mirrored, two-sided), first pass then late pass, in the
    /// order the GPU wrote them. Record `k` of group `g` is cluster `g * capacity + k` of
    /// `vis.clusters`.
    pub groups: [Vec<VisCluster>; 3],
    /// Of each group's records, how many the late cull wrote (the last ones).
    pub late: [u32; 3],
    /// Records each group's region holds.
    pub capacity: u32,
    /// Records each group's culls meant to write past its region's end, which no raster draws.
    /// Zero unless the record space met its bound ([`vis_record_capacity`]).
    pub dropped: [u32; 3],
    /// The indirect draws as the last raster read them: three `[384, records, 0, first]` for the
    /// first pass, then three for the late pass.
    pub draws: Vec<u32>,
}

impl VisFrame {
    /// The record a `vis.ids` cluster number names.
    pub fn cluster(&self, cluster: u32) -> Option<VisCluster> {
        let capacity = self.capacity.max(1);
        let group = self.groups.get((cluster / capacity) as usize)?;
        group.get((cluster % capacity) as usize).copied()
    }

    /// Every record, group by group.
    pub fn records(&self) -> impl Iterator<Item = &VisCluster> {
        self.groups.iter().flatten()
    }
}

/// One view's record space.
#[derive(Clone, Copy)]
pub(crate) struct VisTargets {
    pub(crate) clusters: Buffer,
    pub(crate) draws: Buffer,
    pub(crate) capacity: u32,
}

/// A shared handle to read each main view's records after a frame
/// ([`crate::CullingFeature::vis_reader`]).
#[derive(Clone, Default)]
pub struct VisReader(Arc<Mutex<HashMap<ViewId, VisTargets>>>);

impl VisReader {
    fn words(device: &Device, buffer: Buffer, offset: u64, size: u64) -> Option<Vec<u32>> {
        let bytes = device.read_buffer(buffer, offset, size).ok()?;
        Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect(),
        )
    }

    /// Reads `view`'s records back, waiting for the GPU. For tests and tools.
    pub fn read(&self, device: &Device, view: ViewId) -> Option<VisFrame> {
        let targets = *self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&view)?;
        let draws = Self::words(device, targets.draws, 0, VIS_DRAW_WORDS * 4)?;
        let capacity = targets.capacity;
        let mut frame = VisFrame {
            capacity,
            dropped: [draws[24], draws[25], draws[26]],
            draws: draws.clone(),
            ..VisFrame::default()
        };
        for g in 0..VIS_GROUPS as usize {
            let count = draws[g * 4 + 1].min(capacity);
            frame.late[g] = draws[12 + g * 4 + 1].min(count);
            if count == 0 {
                continue;
            }
            let offset = g as u64 * capacity as u64 * VIS_CLUSTER_STRIDE;
            let words = Self::words(
                device,
                targets.clusters,
                offset,
                count as u64 * VIS_CLUSTER_STRIDE,
            )?;
            frame.groups[g] = words
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| VisCluster::from_words(*w))
                .collect();
        }
        Some(frame)
    }

    /// The views that hold record space.
    pub(crate) fn views(&self) -> Vec<ViewId> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .copied()
            .collect()
    }

    /// Frees `view`'s record space: the view is gone (REND-46).
    pub(crate) fn forget(&self, device: &Device, view: ViewId) {
        let mut views = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = views.remove(&view) {
            device.destroy_buffer(old.clusters);
            device.destroy_buffer(old.draws);
        }
    }

    /// `view`'s record space with room for `capacity` records per group, growing it when it is
    /// smaller. A larger one from an earlier frame keeps its own size.
    pub(crate) fn ensure(
        &self,
        device: &Device,
        view: ViewId,
        capacity: u32,
    ) -> Option<VisTargets> {
        let mut views = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let capacity = capacity.max(1);
        if let Some(targets) = views.get(&view).filter(|t| t.capacity >= capacity) {
            return Some(*targets);
        }
        if let Some(old) = views.remove(&view) {
            device.destroy_buffer(old.clusters);
            device.destroy_buffer(old.draws);
        }
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
        let clusters = device
            .create_buffer(&BufferDesc::new(
                "geometry.vis.clusters",
                VIS_GROUPS as u64 * capacity as u64 * VIS_CLUSTER_STRIDE,
                usage,
            ))
            .ok()?;
        let draws = device
            .create_buffer(&BufferDesc::new(
                "geometry.vis.draws",
                VIS_DRAW_WORDS * 4,
                usage | BufferUsage::INDIRECT,
            ))
            .ok()?;
        let targets = VisTargets {
            clusters,
            draws,
            capacity,
        };
        views.insert(view, targets);
        Some(targets)
    }
}

/// The draws a frame starts from: no records, each group's first record at its region, none
/// dropped.
pub(crate) fn initial_draws(capacity: u32) -> Vec<u8> {
    (0..VIS_GROUPS)
        .flat_map(|g| [CORNERS, 0, 0, g * capacity])
        .chain((0..VIS_GROUPS).flat_map(|_| [CORNERS, 0, 0, 0]))
        .chain([0; 4])
        .flat_map(u32::to_le_bytes)
        .collect()
}

/// Records per group the record space holds for `wanted` (GEOM-18): `wanted`, or as many as
/// fit `binding_bytes` (the device's storage binding and buffer limits) across the three
/// groups, whichever is fewer. `wanted` is the upper bound kept on the CPU, every instance at
/// its largest LOD plus every meshlet; what culling keeps is far fewer, so a bounded space
/// still holds a frame's records, and the clamp drops (and counts) any past it rather than the
/// renderer's unculled raster taking over.
pub fn vis_record_capacity(wanted: u32, binding_bytes: u64) -> u32 {
    let fit = binding_bytes / (VIS_GROUPS as u64 * VIS_CLUSTER_STRIDE);
    wanted.max(1).min(fit.min(u32::MAX as u64) as u32).max(1)
}

/// The id raster's pipelines.
#[derive(Clone, Copy)]
pub(crate) struct VisRaster {
    /// One-sided, one-sided mirrored (clockwise front faces), two-sided.
    pipelines: [PipelineHandle; 3],
    fetch_layout: BindGroupLayout,
    clamp: PipelineHandle,
    clamp_layout: BindGroupLayout,
}

impl VisRaster {
    pub(crate) fn register(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let device = ctx.device;
        let fetch_layout = device.create_bind_group_layout(&vis_fetch_layout_desc())?;
        let clamp_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "geometry.vis_clamp",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::STORAGE_RW,
            )],
        ))?;
        let clamp = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "geometry.vis_clamp".to_string(),
                shader: ctx.shaders.stage(VIS_CLAMP_WGSL, "vis_clamp"),
                layouts: vec![clamp_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{VIS_FETCH_WGSL}{VIS_RASTER_WGSL}");
        let raster = |cull: CullMode, front_face: FrontFace, label: &str| {
            let mut desc = GraphicsPipelineDesc::new(label, ctx.shaders.stage(&source, "vs_vis"));
            desc.fragment = Some(ctx.shaders.stage(&source, "fs_vis"));
            desc.color_targets = vec![ColorTarget::new(Format::R32Uint)];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.raster.cull = cull;
            desc.raster.front_face = front_face;
            desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), fetch_layout];
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        Ok(Self {
            pipelines: [
                raster(CullMode::Back, FrontFace::Ccw, VIS_RASTER_PASS)?,
                raster(
                    CullMode::Back,
                    FrontFace::Cw,
                    "geometry.vis_raster.mirrored",
                )?,
                raster(
                    CullMode::None,
                    FrontFace::Ccw,
                    "geometry.vis_raster.two_sided",
                )?,
            ],
            fetch_layout,
            clamp,
            clamp_layout,
        })
    }

    /// Draws the first pass's records (`late` false: clears the ids first) or the late cull's
    /// (`late` true: over the first's) into `vis.ids` and `gbuffer.depth` at `point`.
    pub(crate) fn add(
        self,
        graph: &mut RenderGraph,
        point: InsertionPoint,
        late: bool,
        view_layout: BindGroupLayout,
        scene_group: euc_rhi::BindGroup,
        mesh_buffers: [Buffer; 3],
    ) {
        let (name, load, first_draw) = if late {
            (VIS_RASTER_LATE_PASS, LoadOp::Load, 12u64)
        } else {
            (VIS_RASTER_PASS, LoadOp::Clear([0.0; 4]), 0)
        };
        let (clamp, clamp_layout) = (self.clamp, self.clamp_layout);
        graph.add_pass(
            if late {
                "geometry.vis_clamp_late"
            } else {
                "geometry.vis_clamp"
            },
            point,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let draws = pass
                    .buffer(VIS_DRAWS)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                Box::new(move |ctx| {
                    let Some(draws) = draws.and_then(|b| ctx.buffer(b)) else {
                        return;
                    };
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("geometry.vis_clamp"));
                    ctx.encoder.set_pipeline(clamp);
                    ctx.bind_sequential(
                        0,
                        "geometry.vis_clamp",
                        clamp_layout,
                        [BindingResource::buffer(draws)],
                    );
                    ctx.encoder.dispatch(1, 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        graph.add_pass(name, point, PassKind::Raster, move |pass| {
            if let Some(ids) = pass.texture(VIS_IDS) {
                pass.color_target(0, ids, load, StoreOp::Store);
            }
            if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
            }
            let clusters = pass
                .buffer(VIS_CLUSTERS)
                .map(|b| pass.read_buffer(b, BufferRead::Storage));
            let draws = pass
                .buffer(VIS_DRAWS)
                .map(|b| pass.read_buffer(b, BufferRead::Indirect));
            Box::new(move |ctx| {
                let (Some(clusters), Some(draws), Some(view)) = (
                    clusters.and_then(|b| ctx.buffer(b)),
                    draws.and_then(|b| ctx.buffer(b)),
                    ctx.view_uniforms(),
                ) else {
                    return;
                };
                if !ctx.begin_render_pass() {
                    return;
                }
                for (group, pipeline) in self.pipelines.into_iter().enumerate() {
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "geometry.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(
                        2,
                        "geometry.vis_fetch",
                        self.fetch_layout,
                        [
                            BindingResource::buffer(clusters),
                            BindingResource::buffer(mesh_buffers[0]),
                            BindingResource::buffer(mesh_buffers[1]),
                            BindingResource::buffer(mesh_buffers[2]),
                        ],
                    );
                    ctx.encoder
                        .draw_indirect(draws, (first_draw + group as u64 * 4) * 4);
                }
                ctx.end_render_pass();
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_draws_point_at_each_region() {
        let words: Vec<u32> = initial_draws(100)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        assert_eq!(words.len() as u64, VIS_DRAW_WORDS);
        assert_eq!(words[..12], [384, 0, 0, 0, 384, 0, 0, 100, 384, 0, 0, 200]);
        assert_eq!(words[12..24], [384, 0, 0, 0, 384, 0, 0, 0, 384, 0, 0, 0]);
        assert_eq!(words[24..], [0; 4]);
    }

    #[test]
    fn the_record_space_stays_inside_the_binding() {
        let mib = 1u64 << 20;
        // A small scene keeps its upper bound.
        assert_eq!(vis_record_capacity(1_000, 128 * mib), 1_000);
        // GEOM-15's forest under the visbuffer wants about 2.8M records a group; three groups
        // of 16 B records fit 2,796,202 in WebGPU's 128 MiB.
        let capacity = vis_record_capacity(2_800_000, 128 * mib);
        assert_eq!(capacity, 2_796_202);
        assert!(VIS_GROUPS as u64 * capacity as u64 * VIS_CLUSTER_STRIDE <= 128 * mib);
        assert_eq!(vis_record_capacity(0, 128 * mib), 1);
        assert_eq!(vis_record_capacity(u32::MAX, u64::MAX), u32::MAX);
    }
}
