//! Where the sea stays out of a lower basin (ENV-42): a lock, a dry dock or a sunken pool by the
//! shore.
//!
//! The sea has no outline, so its surface runs straight across water that a query prefers to it and
//! that stands lower than its crests. Such [`Basin`]s by the eye are drawn from above into
//! [`SEA_MASK`], and the sea leaves out the pixels that are over them. Without one there is no pass,
//! no texture, and the sea's own pipeline.

use std::collections::HashMap;

use euc_math::WorldPos;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{
    BuildContext, GraphTextureDesc, InsertionPoint, PassKind, PrepareContext, RenderError,
    RenderGraph, ViewId,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, ColorTarget, Device, Format, GraphicsPipelineDesc, IndexFormat, LoadOp, PipelineDesc,
    PipelineHandle, ShaderStages, StoreOp, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexStepMode,
};

use crate::river::VERTEX_FLOATS;
use crate::water::MAX_BODIES;
use crate::water_gpu::view_buffer;

/// Draws the basins from above.
pub const SEA_MASK_PASS: &str = "env.sea_mask";
/// 1 over a basin the sea stays out of.
pub(crate) const SEA_MASK: &str = "env.sea_mask";

/// Texels along a side of the mask.
const MASK_RES: u32 = 1024;
/// Basins farther from the eye than this are not looked for. A little under 256 m, so that at half a
/// metre a texel the mask holds them all.
const REACH_M: f64 = 255.0;

const MASK_WGSL: &str = r#"
struct MaskFrame {
    // Clip units a metre.
    scale: vec4<f32>,
    // Each basin's origin from the mask's corner, and how far it has risen.
    origins: array<vec4<f32>, 64>,
};
@group(0) @binding(0) var<uniform> frame: MaskFrame;

struct MaskVertex {
    @builtin(position) clip: vec4<f32>,
    // How far across a river, from bank to bank -1 to 1; the depth on its centre line; its rise.
    @location(0) wet: vec3<f32>,
};

fn mask_vertex(x: f32, z: f32, basin: u32, across: f32, depth: f32) -> MaskVertex {
    let origin = frame.origins[basin];
    let at = (origin.xy + vec2<f32>(x, z)) * frame.scale.x;
    // The mask's first row is its corner's.
    return MaskVertex(vec4<f32>(at.x - 1.0, 1.0 - at.y, 0.5, 1.0), vec3<f32>(across, depth, origin.z));
}

@vertex
fn vs_mask(@location(0) x: f32, @location(1) z: f32, @builtin(instance_index) basin: u32) -> MaskVertex {
    return mask_vertex(x, z, basin, 0.0, 1.0);
}

@vertex
fn vs_mask_river(@location(0) x: f32, @location(1) z: f32, @location(2) across: f32, @location(3) depth: f32, @builtin(instance_index) basin: u32) -> MaskVertex {
    return mask_vertex(x, z, basin, across, depth);
}

@fragment
fn fs_mask(in: MaskVertex) -> @location(0) vec4<f32> {
    // A fallen river has left its banks to the sea, as a query says and `fs_river` draws.
    let rise = in.wet.z;
    if (rise < 0.0 && in.wet.y * (1.0 - in.wet.x * in.wet.x) + rise <= 0.0) {
        discard;
    }
    return vec4<f32>(1.0);
}
"#;

/// The sea's side: whether it stays out of the place `q` metres from the anchor.
pub(crate) const SEA_KEPT_OUT_WGSL: &str = r#"
@group(1) @binding(10) var sea_mask: texture_2d<f32>;

fn sea_kept_out(q: vec2<f32>) -> bool {
    let at = vec2<i32>(floor((q - ocean.mask.xy) * ocean.mask.z));
    if (any(at < vec2<i32>(0)) || any(at >= vec2<i32>(textureDimensions(sea_mask)))) {
        return false;
    }
    return textureLoad(sea_mask, at, 0).x > 0.5;
}
"#;

/// A body lower than the sea's crests that a query prefers to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Basin {
    /// Its corners and where its points are measured from, `[x, z]` in the world.
    pub low: [f64; 2],
    pub high: [f64; 2],
    pub origin: [f64; 2],
    pub points: Buffer,
    /// How far a river has risen; `None` for a lake or pool, whose points hold less.
    pub river_rise_m: Option<f64>,
    pub indices: Buffer,
    pub count: u32,
}

/// Where a mask lies: its corner in the world and its texels' size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lie {
    corner: [f64; 2],
    texel_m: f64,
}

/// The basins by the eye, the nearest first and no more than a view draws, and a square that has all
/// of them, or their parts within [`REACH_M`]. Its texels are a power of two of a metre and lie on
/// the world's grid of them, so that they do not creep as the eye moves.
fn by_the_eye(basins: &[Basin], eye: WorldPos) -> Option<(Vec<Basin>, Lie)> {
    let eye = [eye.0.x, eye.0.z];
    let far = |b: &Basin| {
        let off = [0, 1].map(|a| (b.low[a] - eye[a]).max(eye[a] - b.high[a]).max(0.0));
        off[0].hypot(off[1])
    };
    let mut near: Vec<Basin> = basins
        .iter()
        .filter(|b| far(b) < REACH_M)
        .copied()
        .collect();
    near.sort_by(|a, b| far(a).total_cmp(&far(b)));
    near.truncate(MAX_BODIES);
    if near.is_empty() {
        return None;
    }
    let edge = |of: &dyn Fn(&Basin) -> f64, pick: fn(f64, f64) -> f64, at: f64| {
        (near.iter().map(of).reduce(pick).unwrap_or(at)).clamp(at - REACH_M, at + REACH_M)
    };
    let low = [0, 1].map(|a| edge(&|b| b.low[a], f64::min, eye[a]));
    let high = [0, 1].map(|a| edge(&|b| b.high[a], f64::max, eye[a]));
    let size = (high[0] - low[0]).max(high[1] - low[1]);
    let mut texel_m = 1.0 / 64.0;
    while texel_m * f64::from(MASK_RES - 2) < size {
        texel_m *= 2.0;
    }
    let corner = low.map(|v| (v / texel_m).floor() * texel_m);
    Some((near, Lie { corner, texel_m }))
}

/// The pass's pipelines, for lakes' points and for rivers', and each view's uniform.
#[derive(Default)]
pub(crate) struct SeaMask {
    shared: Option<(BindGroupLayout, [PipelineHandle; 2])>,
    views: HashMap<ViewId, Buffer>,
}

const UNIFORM_BYTES: u64 = 16 * (1 + MAX_BODIES as u64);

impl SeaMask {
    /// Makes what the pass needs, the first time there is a basin anywhere; without one, frees every
    /// view's uniform.
    pub fn make(&mut self, ctx: &PrepareContext<'_>, any: bool) -> Result<(), RenderError> {
        if !any {
            for (_, buffer) in self.views.drain() {
                ctx.device.destroy_buffer(buffer);
            }
            return Ok(());
        }
        if self.shared.is_some() {
            return Ok(());
        }
        const _: () = assert!(MAX_BODIES == 64, "MaskFrame.origins");
        let entry = BindGroupLayoutEntry::new(0, ShaderStages::VERTEX, BindingType::UniformBuffer);
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(SEA_MASK_PASS, vec![entry]))?;
        // Where in a point the stage's numbers are, and how many of them a point has.
        let pipeline = |entry: &str, floats: usize, at: &[usize]| {
            let mut desc =
                GraphicsPipelineDesc::new(SEA_MASK_PASS, ctx.shaders.stage(MASK_WGSL, entry));
            desc.fragment = Some(ctx.shaders.stage(MASK_WGSL, "fs_mask"));
            let attribute = |(location, float): (usize, &usize)| VertexAttribute {
                location: location as _,
                offset: (4 * float) as _,
                format: VertexFormat::Float32,
            };
            desc.vertex_buffers = vec![VertexBufferLayout {
                stride: (4 * floats) as _,
                step: VertexStepMode::Vertex,
                attributes: at.iter().enumerate().map(attribute).collect(),
            }];
            desc.color_targets = vec![ColorTarget::new(Format::R8Unorm)];
            desc.layouts = vec![layout];
            create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let pipelines = [
            pipeline("vs_mask", 2, &[0, 1])?,
            pipeline("vs_mask_river", VERTEX_FLOATS, &[0, 2, 3, 8])?,
        ];
        self.shared = Some((layout, pipelines));
        Ok(())
    }

    /// `env.sea_mask` for a view with basins by its eye: what `OceanView` says of it, its corner from
    /// `anchor` and texels a metre.
    pub fn build(
        &mut self,
        basins: &[Basin],
        (view, eye): (ViewId, WorldPos),
        anchor: [f64; 2],
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
    ) -> Option<[f32; 4]> {
        let (layout, pipelines) = self.shared?;
        let (near, lie) = by_the_eye(basins, eye)?;
        let uniform = view_buffer(
            &mut self.views,
            ctx.device,
            view,
            SEA_MASK_PASS,
            UNIFORM_BYTES,
        )?;
        let from =
            |origin: [f64; 2], corner: [f64; 2]| [0, 1].map(|a| (origin[a] - corner[a]) as f32);
        let scale = 2.0 / (lie.texel_m * f64::from(MASK_RES));
        let mut lanes = vec![[scale as f32, 0.0, 0.0, 0.0]];
        lanes.extend(near.iter().map(|b| {
            let [x, z] = from(b.origin, lie.corner);
            [x, z, b.river_rise_m.unwrap_or(0.0) as f32, 0.0]
        }));
        lanes.resize(1 + MAX_BODIES, [0.0; 4]);
        let bytes: Vec<u8> = (lanes.iter().flatten())
            .flat_map(|v| v.to_le_bytes())
            .collect();
        graph.create_texture(
            SEA_MASK,
            GraphTextureDesc {
                width: MASK_RES,
                height: MASK_RES,
                format: Format::R8Unorm,
                mips: 1,
                layers: 1,
                viewport: None,
            },
        );
        graph.add_pass(
            SEA_MASK_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                if let Some(t) = pass.texture(SEA_MASK) {
                    pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    ctx.encoder.update_buffer(uniform, 0, &bytes);
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    for (i, basin) in near.iter().enumerate() {
                        ctx.encoder
                            .set_pipeline(pipelines[usize::from(basin.river_rise_m.is_some())]);
                        ctx.bind_sequential(
                            0,
                            SEA_MASK_PASS,
                            layout,
                            [BindingResource::buffer(uniform)],
                        );
                        ctx.encoder.set_vertex_buffer(0, basin.points, 0);
                        ctx.encoder
                            .set_index_buffer(basin.indices, 0, IndexFormat::U32);
                        ctx.encoder.draw_indexed(basin.count, 1, 0, 0, i as u32);
                    }
                    ctx.end_render_pass();
                })
            },
        );
        let [x, z] = from(lie.corner, anchor);
        Some([x, z, (1.0 / lie.texel_m) as f32, 0.0])
    }

    pub fn views(&self) -> impl Iterator<Item = &ViewId> {
        self.views.keys()
    }

    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }
}
