//! The one consumer this crate wires: a test material that draws a plane textured with a
//! virtual texture, into a colour target with `vt_sample` and into the feedback target with
//! `vt_feedback`. It records its own passes; the render graph and the material system take
//! virtual textures in REND-39.

use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ColorAttachment, ColorTarget,
    CommandEncoder, Device, Format, GraphicsPipelineDesc, PipelineDesc, PipelineHandle,
    PipelineStatus, RenderPassDesc, ShaderLibrary, ShaderStages, Texture,
};

use crate::gpu::FeedbackTarget;
use crate::shader::VT_WGSL;
use crate::VtError;

const MATERIAL_WGSL: &str = r#"
struct Plane {
    view_proj: mat4x4<f32>,
    origin: vec4<f32>,
    axis_u: vec4<f32>,
    axis_v: vec4<f32>,
    uv_scale: vec4<f32>,
    feedback_jitter: vec4<f32>,
};
@group(0) @binding(0) var<uniform> plane: Plane;
@group(1) @binding(0) var<uniform> vt: VtParams;
@group(1) @binding(1) var vt_table: texture_2d<u32>;
@group(1) @binding(2) var vt_atlas: texture_2d<f32>;
@group(1) @binding(3) var vt_samp: sampler;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

fn plane_vertex(i: u32) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = corners[i];
    let pos = plane.origin.xyz + plane.axis_u.xyz * c.x + plane.axis_v.xyz * c.y;
    var out: Out;
    out.clip = plane.view_proj * vec4<f32>(pos, 1.0);
    out.uv = plane.uv_scale.xy * c + plane.uv_scale.zw;
    return out;
}

@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    return plane_vertex(i);
}

@vertex fn vs_feedback(@builtin(vertex_index) i: u32) -> Out {
    var out = plane_vertex(i);
    out.clip = vec4<f32>(out.clip.xy + plane.feedback_jitter.xy * out.clip.w, out.clip.zw);
    return out;
}

@fragment fn fs_color(in: Out) -> @location(0) vec4<f32> {
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    return vt_sample(vt, vt_table, vt_atlas, vt_samp, in.uv, ddx, ddy);
}

@fragment fn fs_feedback(in: Out) -> @location(0) vec2<u32> {
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    return vt_feedback(vt, in.uv, ddx, ddy);
}
"#;

/// A plane in world space and how its texture coordinates run across it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TestPlane {
    /// Column-major.
    pub view_proj: [f32; 16],
    pub origin: [f32; 3],
    pub axis_u: [f32; 3],
    pub axis_v: [f32; 3],
    /// UV at a corner `(u, v)` in 0..1 is `scale * (u, v) + offset`.
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    /// Clip-space offset of the feedback pass this frame: [`FeedbackTarget::clip_jitter`].
    pub feedback_jitter: [f32; 2],
}

impl TestPlane {
    fn to_bytes(self) -> Vec<u8> {
        let mut floats = Vec::with_capacity(32);
        floats.extend(self.view_proj);
        for v in [self.origin, self.axis_u, self.axis_v] {
            floats.extend(v);
            floats.push(0.0);
        }
        floats.extend(self.uv_scale);
        floats.extend(self.uv_offset);
        floats.extend(self.feedback_jitter);
        floats.extend([0.0, 0.0]);
        floats.iter().flat_map(|f| f.to_le_bytes()).collect()
    }
}

/// The test material's pipelines and its plane uniform.
pub struct VtTestMaterial {
    color: PipelineHandle,
    feedback: PipelineHandle,
    uniform: Buffer,
    group: BindGroup,
}

impl VtTestMaterial {
    /// `vt_layout` is [`crate::VtGpu::bind_group_layout`]; `color_format` the colour target's.
    pub fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        vt_layout: BindGroupLayout,
        color_format: Format,
    ) -> Result<Self, VtError> {
        let rhi = |e: euc_rhi::RhiError| VtError::Gpu(e.to_string());
        let plane_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "vt.test_material.plane",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::VERTEX_FRAGMENT,
                    BindingType::UniformBuffer,
                )],
            ))
            .map_err(rhi)?;
        let source = format!("{VT_WGSL}\n{MATERIAL_WGSL}");
        let pipeline = |label: &str,
                        vs: &str,
                        entry: &str,
                        format: Format|
         -> Result<PipelineHandle, VtError> {
            let mut desc = GraphicsPipelineDesc::new(label, shaders.stage(&source, vs));
            desc.fragment = Some(shaders.stage(&source, entry));
            desc.color_targets = vec![ColorTarget::new(format)];
            desc.layouts = vec![plane_layout, vt_layout];
            let handle = device
                .pipeline_cache()
                .get_or_create_blocking(&PipelineDesc::Graphics(desc), shaders);
            match device.pipeline_cache().status(handle) {
                PipelineStatus::Ready => Ok(handle),
                _ => Err(VtError::Gpu(format!(
                    "{label}: {:?}",
                    device.pipeline_cache().error(handle)
                ))),
            }
        };
        let color = pipeline("vt.test_material.color", "vs", "fs_color", color_format)?;
        let feedback = pipeline(
            "vt.test_material.feedback",
            "vs_feedback",
            "fs_feedback",
            Format::Rg32Uint,
        )?;
        let uniform = device
            .create_buffer(&BufferDesc::new(
                "vt.test_material.plane",
                144,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .map_err(rhi)?;
        let group = device
            .create_bind_group(&BindGroupDesc::sequential(
                "vt.test_material.plane",
                plane_layout,
                vec![BindingResource::buffer(uniform)],
            ))
            .map_err(rhi)?;
        Ok(Self {
            color,
            feedback,
            uniform,
            group,
        })
    }

    /// Sets the plane both passes draw; lands before the next submit.
    pub fn set_plane(&self, device: &Device, plane: &TestPlane) -> Result<(), VtError> {
        device
            .write_buffer(self.uniform, 0, &plane.to_bytes())
            .map_err(|e| VtError::Gpu(e.to_string()))
    }

    /// Clears `target` to `clear` and draws the plane into it.
    pub fn draw_color(
        &self,
        encoder: &mut CommandEncoder,
        target: Texture,
        clear: [f64; 4],
        vt: BindGroup,
    ) {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "vt.test_material.color".into(),
            color: vec![ColorAttachment::clear(target, clear)],
            depth: None,
            timestamps: None,
        });
        encoder.set_pipeline(self.color);
        encoder.set_bind_group(0, self.group);
        encoder.set_bind_group(1, vt);
        encoder.draw(6, 1, 0, 0);
        encoder.end_render_pass();
    }

    /// Clears the feedback target to "no texture" and draws the plane's requests into it.
    pub fn draw_feedback(
        &self,
        encoder: &mut CommandEncoder,
        target: &FeedbackTarget,
        vt: BindGroup,
    ) {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "vt.test_material.feedback".into(),
            color: vec![ColorAttachment::clear(target.texture(), [0.0; 4])],
            depth: None,
            timestamps: None,
        });
        encoder.set_pipeline(self.feedback);
        encoder.set_bind_group(0, self.group);
        encoder.set_bind_group(1, vt);
        encoder.draw(6, 1, 0, 0);
        encoder.end_render_pass();
    }
}
