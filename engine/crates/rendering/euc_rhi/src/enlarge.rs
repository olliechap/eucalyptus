//! Draws a frame into a texture smaller than the screen and then enlarges it to fill the screen's
//! image: what a cap on the output size needs where the window system will not enlarge a
//! swapchain itself (POST-40). A browser enlarges its canvas, so a page never needs this.

use crate::binding::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, SamplerKind,
};
use crate::command::{ColorAttachment, RenderPassDesc};
use crate::pipeline::{
    ColorTarget, GraphicsPipelineDesc, PipelineDesc, PipelineHandle, PipelineStatus, ShaderLibrary,
};
use crate::types::{AddressMode, Format, SamplerDesc, ShaderStages, TextureDesc, TextureUsage};
use crate::{Device, RhiError, Sampler, Texture};

/// A smaller image to draw a frame into, and the pass that enlarges it over a target. The image is
/// kept from frame to frame and made again only when its size changes.
pub struct Enlarger {
    device: Device,
    format: Format,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    sampler: Sampler,
    /// The image and its size.
    image: Option<(Texture, [u32; 2])>,
}

impl Enlarger {
    /// An enlarger for targets of `format`, such as the swapchain's. Its one small pipeline
    /// compiles before this returns.
    pub fn new(device: &Device, format: Format) -> Result<Self, RhiError> {
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "euc_rhi.enlarge",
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
        let mut desc = GraphicsPipelineDesc::new("euc_rhi.enlarge", library.stage(SHADER, "vs"));
        desc.fragment = Some(library.stage(SHADER, "fs"));
        desc.color_targets = vec![ColorTarget::new(format)];
        desc.layouts = vec![layout];
        let cache = device.pipeline_cache();
        let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
        if cache.status(pipeline) == PipelineStatus::Failed {
            return Err(RhiError::Pipeline(
                cache
                    .error(pipeline)
                    .unwrap_or_else(|| "the enlarging pipeline failed".into()),
            ));
        }
        let sampler = device.create_sampler(&SamplerDesc {
            address: AddressMode::ClampToEdge,
            ..SamplerDesc::linear("euc_rhi.enlarge")
        })?;
        Ok(Self {
            device: device.clone(),
            format,
            pipeline,
            layout,
            sampler,
            image: None,
        })
    }

    /// The image to draw this frame into, `size` pixels (at least 1 by 1).
    pub fn image(&mut self, size: [u32; 2]) -> Result<Texture, RhiError> {
        let size = size.map(|side| side.max(1));
        if let Some((image, made)) = self.image {
            if made == size {
                return Ok(image);
            }
            self.device.destroy_texture(image);
            self.image = None;
        }
        let image = self.device.create_texture(&TextureDesc::d2(
            "euc_rhi.enlarge.image",
            size[0],
            size[1],
            self.format,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        ))?;
        self.image = Some((image, size));
        Ok(image)
    }

    /// Fills `target` with the image, blending between its pixels. Nothing is drawn before the
    /// first [`Enlarger::image`].
    pub fn enlarge(&self, target: Texture) {
        let Some((image, _)) = self.image else {
            return;
        };
        self.device.submit_with("euc_rhi.enlarge", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "euc_rhi.enlarge".into(),
                color: vec![ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            encoder.set_pipeline(self.pipeline);
            encoder.bind_transient(
                0,
                &BindGroupDesc::sequential(
                    "euc_rhi.enlarge",
                    self.layout,
                    vec![
                        BindingResource::Texture(image),
                        BindingResource::Sampler(self.sampler),
                    ],
                ),
            );
            encoder.draw(3, 1, 0, 0);
            encoder.end_render_pass();
        });
    }
}

impl Drop for Enlarger {
    fn drop(&mut self) {
        if let Some((image, _)) = self.image.take() {
            self.device.destroy_texture(image);
        }
        self.device.destroy_sampler(self.sampler);
    }
}

const SHADER: &str = r#"
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    // One triangle over the whole target.
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var linear_clamp: sampler;
@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(image, linear_clamp, in.uv, 0.0).rgb, 1.0);
}
"#;
