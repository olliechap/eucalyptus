//! A textured, alpha-blended quad list on the RHI, used by the studio overlay path and by the
//! renderer's 2D feature.

use std::sync::Arc;

use crate::binding::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, SamplerKind,
};
use crate::command::{ColorAttachment, CommandEncoder, RenderPassDesc, TextureRegion};
use crate::pipeline::{
    BlendMode, ColorTarget, GraphicsPipelineDesc, PipelineDesc, PipelineHandle, PipelineStatus,
    ShaderLibrary, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};
use crate::types::{
    BufferDesc, BufferUsage, Format, SamplerDesc, ShaderStages, TextureDesc, TextureUsage,
};
use crate::{Buffer, Device, RhiError, Sampler, Texture};

#[derive(Clone, Debug)]
pub struct SpriteVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// Quads in clip space plus the RGBA atlas they sample.
#[derive(Clone, Debug)]
pub struct SpriteDraw {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub vertices: Vec<SpriteVertex>,
}

impl SpriteVertex {
    /// The bytes of one vertex in the sprite pipeline's vertex buffer.
    pub const STRIDE: u64 = 32;

    /// Appends this vertex's [`Self::STRIDE`] bytes to `out`, as the sprite pipeline reads them.
    pub fn write_bytes(&self, out: &mut Vec<u8>) {
        for value in self.pos.into_iter().chain(self.uv).chain(self.color) {
            out.extend(value.to_le_bytes());
        }
    }
}

impl SpriteDraw {
    fn vertex_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.vertices.len() * SpriteVertex::STRIDE as usize);
        for vertex in &self.vertices {
            vertex.write_bytes(&mut bytes);
        }
        bytes
    }

    fn drawable(&self) -> bool {
        !self.vertices.is_empty()
            && self.width > 0
            && self.height > 0
            && self.rgba.len() >= self.width as usize * self.height as usize * 4
    }
}

/// The sprite pipeline for one target format.
#[derive(Clone)]
pub struct SpriteRenderer {
    device: Device,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    /// Shared by the renderer's clones and freed with the last of them (REND-52).
    sampler: Arc<OwnedSampler>,
    format: Format,
}

/// A sampler destroyed when dropped.
struct OwnedSampler {
    device: Device,
    sampler: Sampler,
}

impl Drop for OwnedSampler {
    fn drop(&mut self) {
        self.device.destroy_sampler(self.sampler);
    }
}

impl SpriteRenderer {
    pub fn new(device: &Device, format: Format) -> Result<Self, RhiError> {
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "euc_rhi.sprite",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry::new(
                    1,
                    ShaderStages::FRAGMENT,
                    BindingType::Sampler(SamplerKind::Filtering),
                ),
            ],
        ))?;
        let library = ShaderLibrary::new();
        let mut desc = GraphicsPipelineDesc::new("euc_rhi.sprite", library.stage(SHADER, "vs"));
        desc.fragment = Some(library.stage(SHADER, "fs"));
        desc.vertex_buffers = vec![VertexBufferLayout {
            stride: SpriteVertex::STRIDE,
            step: VertexStepMode::Vertex,
            attributes: vec![
                VertexAttribute {
                    location: 0,
                    format: VertexFormat::Float32x2,
                    offset: 0,
                },
                VertexAttribute {
                    location: 1,
                    format: VertexFormat::Float32x2,
                    offset: 8,
                },
                VertexAttribute {
                    location: 2,
                    format: VertexFormat::Float32x4,
                    offset: 16,
                },
            ],
        }];
        desc.color_targets = vec![ColorTarget::blended(format, BlendMode::Alpha)];
        desc.layouts = vec![layout];
        let pipeline = device
            .pipeline_cache()
            .get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
        // On a WebGPU page a new pipeline is `Pending` until a later poll reads its error scopes
        // (RHI-34); only `Failed` is an error here.
        if device.pipeline_cache().status(pipeline) == PipelineStatus::Failed {
            return Err(RhiError::Pipeline(
                device
                    .pipeline_cache()
                    .error(pipeline)
                    .unwrap_or_else(|| "sprite pipeline failed".into()),
            ));
        }
        let sampler = device.create_sampler(&SamplerDesc::nearest("euc_rhi.sprite"))?;
        Ok(Self {
            device: device.clone(),
            pipeline,
            layout,
            sampler: Arc::new(OwnedSampler {
                device: device.clone(),
                sampler,
            }),
            format,
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// Records the draw into the open render pass. The atlas and vertex buffer are created for
    /// this frame and destroyed once the GPU is done with them.
    pub fn record(&self, encoder: &mut CommandEncoder, draw: &SpriteDraw) -> Result<(), RhiError> {
        if !draw.drawable() {
            return Ok(());
        }
        let atlas = self.device.create_texture(&TextureDesc::d2(
            "euc_rhi.sprite.atlas",
            draw.width,
            draw.height,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let texels = draw.width as usize * draw.height as usize * 4;
        self.device.write_texture(
            atlas,
            &TextureRegion::full(draw.width, draw.height),
            &draw.rgba[..texels],
            None,
        )?;
        let bytes = draw.vertex_bytes();
        let vertices = self.device.create_buffer_init(
            &BufferDesc::new(
                "euc_rhi.sprite.vertices",
                bytes.len() as u64,
                BufferUsage::VERTEX,
            ),
            &bytes,
        )?;
        self.record_kept(encoder, atlas, vertices, draw.vertices.len() as u32);
        self.device.destroy_texture(atlas);
        self.device.destroy_buffer(vertices);
        Ok(())
    }

    /// Records `count` vertices of `vertices` sampling `atlas` into the open render pass, both
    /// kept by the caller across frames (PKG-28). The caller keeps three things true: `atlas`
    /// is an `Rgba8Unorm` texture created with `SAMPLED`; `vertices` is a `VERTEX` buffer laid
    /// out as [`SpriteVertex::write_bytes`] writes; and `count` vertices fit in it, `count` ×
    /// [`SpriteVertex::STRIDE`] bytes or fewer. A rewrite of `vertices` with
    /// `Device::write_buffer` between submits is safe: its copy runs at the start of the next
    /// submit, after the GPU work already submitted.
    pub fn record_kept(
        &self,
        encoder: &mut CommandEncoder,
        atlas: Texture,
        vertices: Buffer,
        count: u32,
    ) {
        if count == 0 {
            return;
        }
        encoder.set_pipeline(self.pipeline);
        encoder.bind_transient(
            0,
            &BindGroupDesc::sequential(
                "euc_rhi.sprite",
                self.layout,
                vec![
                    BindingResource::Texture(atlas),
                    BindingResource::Sampler(self.sampler.sampler),
                ],
            ),
        );
        encoder.set_vertex_buffer(0, vertices, 0);
        encoder.draw(count, 1, 0, 0);
    }
}

/// Draws sprites into a black `width`×`height` RGBA8 image on a headless device.
pub fn render_offscreen(draw: &SpriteDraw, width: u32, height: u32) -> Result<Vec<u8>, RhiError> {
    let device = Device::headless()?;
    let sprites = SpriteRenderer::new(&device, Format::Rgba8Unorm)?;
    let target = device.create_texture(&TextureDesc::d2(
        "euc_rhi.sprite.offscreen",
        width.max(1),
        height.max(1),
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
    ))?;
    let mut result = Ok(());
    device.submit_with("euc_rhi.sprite.offscreen", |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "euc_rhi.sprite.offscreen".into(),
            color: vec![ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0])],
            ..RenderPassDesc::default()
        });
        result = sprites.record(encoder, draw);
        encoder.end_render_pass();
    });
    result?;
    let rgba = device.read_texture_rgba8(target)?;
    device.destroy_texture(target);
    Ok(rgba)
}

const SHADER: &str = r#"
struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
}
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}
@vertex
fn vs(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, in.uv) * in.color;
}
"#;
