//! The GPU path (ISO-07a): the analytic primitives drawn as instanced quads whose fragment
//! shader traces each pixel's ray, with depth, into offscreen targets of canvas size.
//!
//! The CPU rasteriser ([`IsoFrame::draw`](crate::IsoFrame::draw)) is the reference: this path
//! traces the same rays from the same instance data, and its tests compare the two pixel by
//! pixel. It writes what an [`IsoFrame`](crate::IsoFrame) holds before shading: a colour, the
//! depth, the coarse normal and the paint code, which [`IsoGpu::read_texels`] reads back as
//! [`Texel`]s. Upright sprites read their texels from an atlas the draw packs and uploads
//! when the images change (ISO-07b). [`IsoGpuCanvas`] shows a frame in the canvas pass
//! through a painted canvas texture (ISO-07c).

mod canvas;
mod chunks;
mod ground;
mod instances;
mod layered;
mod layers;
mod marks;
mod passes;

use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, CompareFunction,
    DepthAttachment, DepthState, Device, Format, GraphicsPipelineDesc, PipelineDesc,
    PipelineHandle, PipelineStatus, RenderPassDesc, RhiError, RhiValidationError, ShaderLibrary,
    ShaderStages, Texture, TextureDesc, TextureRegion, TextureUsage, ValidationKind,
    VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

pub use canvas::IsoGpuCanvas;
pub use chunks::{gpu_baked_texel_bytes, GpuChunkCache, CHUNKS_SHADER, GPU_BAKED_TEXEL_BYTES};
pub use ground::{GroundPaints, GROUND_SHADER};
pub use instances::{
    gpu_instances, IsoInstance, IsoInstances, SpriteAtlas, INSTANCE_BYTES, MAX_ATLAS_SIDE,
};
pub use layered::{IsoGpuLayers, IsoGpuTexels, OBJECT_FORMAT};
pub use layers::{IsoGpuLayerPasses, LAYERS_SHADER};
pub use passes::{IsoGpuLight, IsoGpuPasses, IsoGpuSunView, LIGHT_FORMAT, PASSES_SHADER};

use crate::frame::{Draw, Texel};
use crate::projection::{IsoBasis, IsoProjection, MIN_PITCH};

/// The shader: one vertex entry (`vs`) and one fragment entry (`fs`).
pub const ISO_SHADER: &str = include_str!("iso.wgsl");

/// The colour target's format: straight-alpha RGBA8, as [`Texel::color`] holds it.
pub const COLOR_FORMAT: Format = Format::Rgba8Unorm;
/// The surface target's format: depth bits, packed normal, paint code and a drawn flag.
pub const SURFACE_FORMAT: Format = Format::Rgba32Uint;
/// The depth-test target's format. Depth is mapped into 0..1 over the frame's depth range.
pub const DEPTH_FORMAT: Format = Format::Depth32Float;

const GLOBALS_BYTES: usize = 64;

/// The surface target's fourth word: bit 0 is set where something was drawn, and the texel's
/// [`Texel::flags`] sit above [`FLAGS_SHIFT`] (ISO-13).
pub(crate) const DRAWN: u32 = 1;
pub(crate) const FLAGS_SHIFT: u32 = 8;
/// A baked shadow mark (ISO-25): bit 16 of a texel's fourth surface word, the bit above its
/// flags, and of a ground-layer texel's fourth word. Readback reads it as [`Texel::shadowed`].
pub(crate) const MARK: u32 = 1 << 16;

/// The pipeline that draws analytic primitives, on one device.
pub struct IsoGpu {
    device: Device,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    /// The uploaded sprite atlas and its hash, kept while the images stay the same.
    atlas: std::sync::Mutex<Option<(u64, Texture)>>,
    /// The ground pass and its repaint (ISO-13).
    ground: ground::GroundPipes,
    /// The layered draw's pipelines (ISO-23), built with the first layered frame.
    layered: std::sync::Mutex<Option<layered::LayeredPipes>>,
}

/// Offscreen targets of canvas size that [`IsoGpu::draw`] fills.
pub struct IsoGpuFrame {
    width: u32,
    height: u32,
    color: Texture,
    surface: Texture,
    depth: Texture,
    /// The depth range the frame was last drawn with, which a pass that tests against its
    /// depth target must map by too.
    range: Option<DepthRange>,
    /// The objects, the under and ground layers of a layered frame (ISO-23).
    layered: Option<Box<layered::Layered>>,
    /// The frame an x-ray draws its primitives into, kept for the next (ISO-23).
    scratch: Option<Box<IsoGpuFrame>>,
}

impl IsoGpuFrame {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The colour target ([`COLOR_FORMAT`]), sampleable.
    pub fn color(&self) -> Texture {
        self.color
    }

    /// The surface target ([`SURFACE_FORMAT`]): per pixel the depth's bits, the normal as
    /// three signed bytes (x in the low byte), the paint code, and 1 where drawn.
    pub fn surface(&self) -> Texture {
        self.surface
    }

    /// The depth-test target ([`DEPTH_FORMAT`]).
    pub fn depth(&self) -> Texture {
        self.depth
    }

    /// The depths the depth target maps into 0..1, once something was drawn.
    pub fn depth_range(&self) -> Option<DepthRange> {
        self.range
    }

    /// The layers a layered frame keeps ([`IsoGpu::layered_frame`]); `None` for a plain one.
    pub fn layers(&self) -> Option<IsoGpuLayers> {
        self.layered.as_ref().map(|l| l.layers)
    }

    /// A layered frame's object target ([`OBJECT_FORMAT`]).
    pub fn object(&self) -> Option<Texture> {
        self.layered.as_ref().map(|l| l.object)
    }
}

/// What one [`IsoGpu::draw`] drew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IsoGpuReport {
    /// Instances drawn: draws that land on the canvas.
    pub instances: usize,
    /// Upright sprites left out because the atlas would pass [`MAX_ATLAS_SIDE`].
    pub skipped_sprites: usize,
}

impl IsoGpu {
    /// Whether every pipeline on the device has settled (REND-47). Natively always: pipelines
    /// are `Ready` or `Failed` when made. On a page they are `Pending` until a later
    /// [`Device::poll`] (RHI-34), and a pending pipeline's draws are skipped, so a caller on a
    /// page draws its first iso frame once this is true. A pipeline that fails is an error where
    /// it is made, or a skipped draw and a validation error after its poll.
    pub fn ready(&self) -> bool {
        self.device.pipeline_cache().stats().pending == 0
    }

    /// Builds the pipeline on `device`. On a page its pipelines may still be `Pending`
    /// ([`Self::ready`]); only one that has `Failed` is an error.
    pub fn new(device: &Device) -> Result<Self, RhiError> {
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "iso.gpu",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    BindingType::UniformBuffer,
                ),
                BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D_UINT),
            ],
        ))?;
        let library = ShaderLibrary::new();
        let mut desc = GraphicsPipelineDesc::new("iso.gpu.prims", library.stage(ISO_SHADER, "vs"));
        desc.fragment = Some(library.stage(ISO_SHADER, "fs"));
        let mut attributes = vec![
            attribute(0, VertexFormat::Float32x4, 0),
            attribute(1, VertexFormat::Uint32x4, 16),
            attribute(2, VertexFormat::Float32x4, 32),
        ];
        for i in 0..6u32 {
            attributes.push(attribute(3 + i, VertexFormat::Float32x4, 48 + 16 * i));
        }
        attributes.push(attribute(9, VertexFormat::Uint32x4, 144));
        desc.vertex_buffers = vec![VertexBufferLayout {
            stride: INSTANCE_BYTES as u64,
            step: VertexStepMode::Instance,
            attributes,
        }];
        desc.color_targets = vec![
            ColorTarget::new(COLOR_FORMAT),
            ColorTarget::new(SURFACE_FORMAT),
        ];
        desc.depth = Some(DepthState {
            format: DEPTH_FORMAT,
            write: true,
            compare: CompareFunction::Greater,
            bias: 0,
            bias_slope_scale: 0.0,
        });
        desc.layouts = vec![layout];
        let cache = device.pipeline_cache();
        let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
        if cache.status(pipeline) == PipelineStatus::Failed {
            return Err(RhiError::Pipeline(
                cache
                    .error(pipeline)
                    .unwrap_or_else(|| "iso.gpu.prims failed".into()),
            ));
        }
        Ok(Self {
            device: device.clone(),
            pipeline,
            layout,
            atlas: std::sync::Mutex::new(None),
            ground: ground::GroundPipes::new(device)?,
            layered: std::sync::Mutex::new(None),
        })
    }

    /// The atlas texture for `atlas`, uploading it only when it differs from the last one.
    fn atlas_texture(&self, atlas: &SpriteAtlas) -> Result<Texture, RhiError> {
        let hash = atlas.hash();
        let mut kept = self
            .atlas
            .lock()
            .map_err(|_| invalid("the sprite atlas lock is poisoned"))?;
        if let Some((h, tex)) = *kept {
            if h == hash {
                return Ok(tex);
            }
            self.device.destroy_texture(tex);
            *kept = None;
        }
        let tex = self.device.create_texture(&TextureDesc::d2(
            "iso.gpu.atlas",
            atlas.width,
            atlas.height,
            Format::R32Uint,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let bytes: Vec<u8> = atlas.texels.iter().flat_map(|t| t.to_le_bytes()).collect();
        self.device.write_texture(
            tex,
            &TextureRegion::full(atlas.width, atlas.height),
            &bytes,
            None,
        )?;
        *kept = Some((hash, tex));
        Ok(tex)
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Makes the targets for a `width` by `height` canvas.
    pub fn frame(&self, width: u32, height: u32) -> Result<IsoGpuFrame, RhiError> {
        if width == 0 || height == 0 {
            return Err(invalid("an iso frame needs a size above 0"));
        }
        let target = |label: &str, format, usage| {
            self.device
                .create_texture(&TextureDesc::d2(label, width, height, format, usage))
        };
        let color = target(
            "iso.gpu.color",
            COLOR_FORMAT,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        )?;
        let surface = target(
            "iso.gpu.surface",
            SURFACE_FORMAT,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        )?;
        let depth = target("iso.gpu.depth", DEPTH_FORMAT, TextureUsage::DEPTH_STENCIL)?;
        Ok(IsoGpuFrame {
            width,
            height,
            color,
            surface,
            depth,
            range: None,
            layered: None,
            scratch: None,
        })
    }

    /// Frees a frame's targets.
    pub fn destroy_frame(&self, frame: IsoGpuFrame) {
        destroy_frame_on(&self.device, frame);
    }

    /// Clears `frame` and draws `draws` in order into it, as a fresh
    /// [`IsoFrame::draw`](crate::IsoFrame::draw) would; into every layer a layered frame keeps
    /// (ISO-23), its ground layer left empty.
    pub fn draw(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        draws: &[Draw<'_>],
    ) -> Result<IsoGpuReport, RhiError> {
        if frame.layered.is_some() {
            return self.draw_layered(frame, proj, None, draws);
        }
        let basis = proj.basis();
        let built = gpu_instances(&basis, draws, frame.width, frame.height);
        let range = DepthRange::of(&built.instances);
        self.record(frame, &basis, &built, range, true)
    }

    /// Draws `built` into `frame` with the depth test mapping `range` into 0..1, clearing
    /// first or drawing over what the frame holds (whose depths must be mapped by the same
    /// range).
    pub(crate) fn record(
        &self,
        frame: &mut IsoGpuFrame,
        basis: &IsoBasis,
        built: &IsoInstances,
        range: DepthRange,
        clear: bool,
    ) -> Result<IsoGpuReport, RhiError> {
        if frame.layered.is_some() {
            return Err(invalid(
                "a layered iso frame is drawn by IsoGpu::draw or draw_over_ground",
            ));
        }
        let report = IsoGpuReport {
            instances: built.instances.len(),
            skipped_sprites: built.skipped_sprites,
        };
        let mut bytes = Vec::with_capacity(built.instances.len() * INSTANCE_BYTES);
        for i in &built.instances {
            i.write_bytes(&mut bytes);
        }
        let atlas = self.atlas_texture(&built.atlas)?;
        let globals = globals(basis, frame.width, frame.height, range);
        let uniform = self.device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.globals",
                GLOBALS_BYTES as u64,
                BufferUsage::UNIFORM,
            ),
            &globals,
        )?;
        let vertices = if bytes.is_empty() {
            None
        } else {
            Some(self.device.create_buffer_init(
                &BufferDesc::new("iso.gpu.instances", bytes.len() as u64, BufferUsage::VERTEX),
                &bytes,
            )?)
        };
        let count = built.instances.len() as u32;
        frame.range = Some(range);
        self.device.submit_with("iso.gpu.draw", |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.prims".into(),
                color: if clear {
                    vec![
                        ColorAttachment::clear(frame.color, [0.0; 4]),
                        ColorAttachment::clear(frame.surface, [0.0; 4]),
                    ]
                } else {
                    vec![
                        ColorAttachment::load(frame.color),
                        ColorAttachment::load(frame.surface),
                    ]
                },
                depth: Some(if clear {
                    DepthAttachment::clear(frame.depth, 0.0)
                } else {
                    DepthAttachment::load(frame.depth)
                }),
                timestamps: None,
            });
            if let Some(vertices) = vertices {
                enc.set_pipeline(self.pipeline);
                enc.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        "iso.gpu",
                        self.layout,
                        vec![
                            BindingResource::Buffer {
                                buffer: uniform,
                                offset: 0,
                                size: None,
                            },
                            BindingResource::Texture(atlas),
                        ],
                    ),
                );
                enc.set_vertex_buffer(0, vertices, 0);
                enc.draw(6, count, 0, 0);
            }
            enc.end_render_pass();
        });
        self.device.destroy_buffer(uniform);
        if let Some(vertices) = vertices {
            self.device.destroy_buffer(vertices);
        }
        Ok(report)
    }

    /// Reads `frame` back as the texels an unshaded [`IsoFrame`](crate::IsoFrame) holds, row
    /// by row. Blocks until the GPU is done.
    pub fn read_texels(&self, frame: &IsoGpuFrame) -> Result<Vec<Texel>, RhiError> {
        let color = self.device.read_texture(frame.color, 0, 0)?.bytes;
        let surface = self
            .device
            .read_texture(frame.surface, 0, 0)?
            .to_u32()
            .ok_or(RhiError::Unsupported("surface readback"))?;
        let n = frame.width as usize * frame.height as usize;
        if color.len() != n * 4 || surface.len() != n * 4 {
            return Err(RhiError::Readback(format!(
                "iso readback of {} colour bytes and {} surface words for {n} pixels",
                color.len(),
                surface.len()
            )));
        }
        let texels = color
            .as_chunks::<4>()
            .0
            .iter()
            .zip(surface.as_chunks::<4>().0)
            .map(|(c, s)| {
                if s[3] & DRAWN == 0 {
                    return Texel::EMPTY;
                }
                let [nx, ny, nz, _] = s[1].to_le_bytes();
                Texel {
                    color: *c,
                    depth: f32::from_bits(s[0]),
                    normal: [nx as i8, ny as i8, nz as i8],
                    paint: u16::try_from(s[2]).unwrap_or(u16::MAX),
                    shadowed: s[3] & MARK != 0,
                    occlusion: 0,
                    flags: (s[3] >> FLAGS_SHIFT) as u8,
                    ..Texel::EMPTY
                }
            })
            .collect();
        Ok(texels)
    }
}

/// Frees a frame's targets on `device`, which made them.
pub(crate) fn destroy_frame_on(device: &Device, frame: IsoGpuFrame) {
    device.destroy_texture(frame.color);
    device.destroy_texture(frame.surface);
    device.destroy_texture(frame.depth);
    if let Some(l) = &frame.layered {
        layered::destroy_layered_on(device, l);
    }
    if let Some(s) = frame.scratch {
        destroy_frame_on(device, *s);
    }
}

fn invalid(message: &str) -> RhiError {
    RhiError::Validation(RhiValidationError::new(ValidationKind::Backend, message))
}

fn attribute(location: u32, format: VertexFormat, offset: u32) -> VertexAttribute {
    VertexAttribute {
        location,
        format,
        offset: u64::from(offset),
    }
}

/// The shader's uniforms: the basis, the view, the direction toward the camera, and the
/// canvas size with the depth range the depth test maps into 0..1.
/// The depths a frame's depth test maps into 0..1: `lo` maps to 0 (the cleared value) and
/// `lo + 1 / scale` to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthRange {
    pub lo: f32,
    pub scale: f32,
}

impl DepthRange {
    /// A range over `lo` to `hi` with a metre of margin each side, which keeps every drawn
    /// depth above the cleared 0.
    pub fn new(lo: f32, hi: f32) -> Self {
        let (lo, hi) = (lo - 1.0, hi + 1.0);
        if lo.is_finite() && hi.is_finite() && hi > lo {
            Self {
                lo,
                scale: 1.0 / (hi - lo),
            }
        } else {
            Self {
                lo: 0.0,
                scale: 1.0,
            }
        }
    }

    /// The range every instance's depths fall in.
    pub fn of(instances: &[IsoInstance]) -> Self {
        let (lo, hi) = Self::span(instances);
        Self::new(lo, hi)
    }

    /// The lowest and highest depths `instances` can reach, before any margin; infinities the
    /// wrong way round for none.
    pub(crate) fn span(instances: &[IsoInstance]) -> (f32, f32) {
        let lo = instances
            .iter()
            .map(IsoInstance::floor_depth)
            .fold(f32::INFINITY, f32::min);
        let hi = instances
            .iter()
            .map(|i| i.extra[0])
            .fold(f32::NEG_INFINITY, f32::max);
        (lo, hi)
    }
}

fn globals(basis: &IsoBasis, width: u32, height: u32, range: DepthRange) -> Vec<u8> {
    // As IsoBasis::screen_to_plane clamps it.
    let sin_pitch = if basis.sin_pitch.abs() < MIN_PITCH {
        MIN_PITCH.copysign(basis.sin_pitch)
    } else {
        basis.sin_pitch
    };
    let toward = basis.toward_camera();
    let (lo, scale) = (range.lo, range.scale);
    let values: [f32; 16] = [
        basis.cos_yaw,
        basis.sin_yaw,
        basis.cos_pitch,
        basis.sin_pitch,
        basis.pixels_per_metre,
        basis.origin.x,
        basis.origin.y,
        sin_pitch,
        toward.x,
        toward.y,
        toward.z,
        0.0,
        width as f32,
        height as f32,
        lo,
        scale,
    ];
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod chunk_layers_tests;
#[cfg(test)]
mod chunk_marks_tests;
#[cfg(test)]
mod chunks_tests;
#[cfg(test)]
mod layers_tests;
#[cfg(test)]
mod round3_tests;
#[cfg(test)]
mod round5_tests;
#[cfg(test)]
mod sprite_tests;
#[cfg(test)]
mod tufts_tests;
