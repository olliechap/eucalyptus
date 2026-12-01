//! Layered frames on the GPU (ISO-23): beside its top surface, a frame keeps each texel's object
//! (its anchor, or the draw that made it), the under layer of ISO-08 and the ground layer of
//! ISO-19, so [`IsoGpuLayerPasses`](super::IsoGpuLayerPasses) can let pixels fall through as
//! [`reveal_anchors`](crate::reveal_anchors) and [`IsoFrame::cut_away`](crate::IsoFrame::cut_away)
//! do on the CPU.
//!
//! The under layer is drawn by peeling: after the top pass, the same instances (and the ground
//! before them) are drawn again into the under targets, discarding every fragment whose object
//! is the top's at its pixel, so the nearest of the rest wins the depth test. That is the CPU's
//! `insert` rule, which does not depend on the order texels arrive in, but for ties.

use std::collections::BTreeMap;

use euc_math::Vec2;
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, CompareFunction,
    DepthAttachment, DepthState, Device, Format, GraphicsPipelineDesc, PipelineDesc,
    PipelineHandle, PipelineStatus, RenderPassDesc, RhiError, ShaderLibrary, ShaderStages, Texture,
    TextureDesc, TextureRegion, TextureUsage, VertexBufferLayout, VertexStepMode,
};

use super::ground::{ground_uniform, GroundPaints, GROUND_SHADER};
use super::instances::instances_with;
use super::{
    attribute, globals, invalid, DepthRange, IsoGpu, IsoGpuFrame, IsoGpuReport, COLOR_FORMAT,
    DEPTH_FORMAT, DRAWN, FLAGS_SHIFT, GLOBALS_BYTES, INSTANCE_BYTES, MARK, SURFACE_FORMAT,
};
use crate::frame::{Draw, Texel};
use crate::projection::IsoProjection;

/// The object target's format (ISO-23): one id a pixel.
pub const OBJECT_FORMAT: Format = Format::R32Uint;

/// The iso shader with the layered entries (`fs_layered`, `fs_under`) appended.
pub(crate) const LAYERED_SHADER: &str =
    concat!(include_str!("iso.wgsl"), include_str!("layered.wgsl"));

/// The object id of the ground pass's texels.
pub(crate) const GROUND_OBJECT: u32 = u32::MAX;
/// The bit an unanchored draw's id carries above its draw index; an anchored draw's id is its
/// anchor's index plus 1, below it.
pub(crate) const UNANCHORED: u32 = 1 << 31;

/// Which layers a layered frame keeps besides its top and object targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoGpuLayers {
    /// The under layer of ISO-08: under each pixel's top, the nearest surface of another object.
    pub under: bool,
    /// The ground layer of ISO-19: the ground pass's texel under every pixel. Only
    /// [`IsoGpu::draw_over_ground`] fills it.
    pub ground: bool,
}

impl IsoGpuLayers {
    /// Only the objects: texels carry their anchors, as a plain CPU frame's do.
    pub const ANCHORS: Self = Self {
        under: false,
        ground: false,
    };
    /// The under layer.
    pub const UNDER: Self = Self {
        under: true,
        ground: false,
    };
    /// The under and ground layers.
    pub const ALL: Self = Self {
        under: true,
        ground: true,
    };
}

/// A layered frame read back: every layer it keeps, row by row, as an
/// [`IsoFrame`](crate::IsoFrame) holds them before shading.
#[derive(Clone, Debug, PartialEq)]
pub struct IsoGpuTexels {
    pub top: Vec<Texel>,
    pub under: Option<Vec<Texel>>,
    pub ground: Option<Vec<Texel>>,
}

/// The under layer's targets.
pub(crate) struct UnderTargets {
    pub(crate) color: Texture,
    pub(crate) surface: Texture,
    pub(crate) object: Texture,
    pub(crate) depth: Texture,
}

/// What a layered frame keeps beside the plain targets.
pub(crate) struct Layered {
    pub(crate) layers: IsoGpuLayers,
    pub(crate) object: Texture,
    pub(crate) under: Option<UnderTargets>,
    /// The ground layer, as [`GroundPaints`] holds it: depth bits, RGBA8, code and flags, drawn.
    pub(crate) ground: Option<Texture>,
    /// Where the layer passes copy the top's surface and object, and the under's surface, aside:
    /// made the first time a pass needs them (ISO-24), so a baked raster holds only its targets.
    pub(crate) copies: Option<Copies>,
    /// The anchors the object ids number, by id less 1.
    pub(crate) anchors: Vec<Vec2>,
}

/// The copies the layer passes read while they write the layers.
#[derive(Clone, Copy)]
pub(crate) struct Copies {
    pub(crate) surface: Texture,
    pub(crate) object: Texture,
    pub(crate) under: Option<Texture>,
}

impl Layered {
    fn textures(&self) -> Vec<Texture> {
        let mut out = vec![self.object];
        if let Some(u) = &self.under {
            out.extend([u.color, u.surface, u.object, u.depth]);
        }
        out.extend(self.ground);
        if let Some(c) = &self.copies {
            out.extend([c.surface, c.object]);
            out.extend(c.under);
        }
        out
    }

    /// The copies, made on `device` for a `width` by `height` frame when there are none yet.
    pub(crate) fn copies(
        &mut self,
        device: &Device,
        width: u32,
        height: u32,
    ) -> Result<Copies, RhiError> {
        if let Some(c) = self.copies {
            return Ok(c);
        }
        let mut made: Vec<Texture> = Vec::new();
        let under = self.under.is_some();
        let result = (|| {
            let mut target = |label: &str, format| {
                let t = device.create_texture(&TextureDesc::d2(
                    label,
                    width,
                    height,
                    format,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                ))?;
                made.push(t);
                Ok::<_, RhiError>(t)
            };
            Ok(Copies {
                surface: target("iso.gpu.layers.surface", SURFACE_FORMAT)?,
                object: target("iso.gpu.layers.object", OBJECT_FORMAT)?,
                under: if under {
                    Some(target("iso.gpu.layers.under", SURFACE_FORMAT)?)
                } else {
                    None
                },
            })
        })();
        match result {
            Ok(c) => {
                self.copies = Some(c);
                Ok(c)
            }
            Err(e) => {
                made.into_iter().for_each(|t| device.destroy_texture(t));
                Err(e)
            }
        }
    }
}

/// The layered draw's pipelines, built the first time a layered frame is made.
#[derive(Clone, Copy)]
pub(crate) struct LayeredPipes {
    pub(crate) top: PipelineHandle,
    pub(crate) under: PipelineHandle,
    pub(crate) under_layout: BindGroupLayout,
    ground_top: PipelineHandle,
    ground_under: PipelineHandle,
    ground_under_layout: BindGroupLayout,
    /// The ground layer's repaint, keeping each texel's fourth word (ISO-25).
    pub(crate) ground_layer: PipelineHandle,
}

pub(crate) fn built(
    device: &Device,
    desc: GraphicsPipelineDesc,
    library: &ShaderLibrary,
) -> Result<PipelineHandle, RhiError> {
    let label = desc.label.clone();
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), library);
    if cache.status(handle) == PipelineStatus::Failed {
        return Err(RhiError::Pipeline(
            cache
                .error(handle)
                .unwrap_or_else(|| format!("{label} failed")),
        ));
    }
    Ok(handle)
}

pub(crate) fn layered_targets() -> Vec<ColorTarget> {
    vec![
        ColorTarget::new(COLOR_FORMAT),
        ColorTarget::new(SURFACE_FORMAT),
        ColorTarget::new(OBJECT_FORMAT),
    ]
}

pub(crate) fn greater() -> DepthState {
    DepthState {
        format: DEPTH_FORMAT,
        write: true,
        compare: CompareFunction::Greater,
        bias: 0,
        bias_slope_scale: 0.0,
    }
}

impl LayeredPipes {
    fn new(gpu: &IsoGpu) -> Result<Self, RhiError> {
        let device = &gpu.device;
        let library = ShaderLibrary::new();
        let with_top = |label: &str, first: BindingType| {
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(
                label,
                vec![
                    BindGroupLayoutEntry::new(
                        0,
                        ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                        BindingType::UniformBuffer,
                    ),
                    BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, first),
                    BindGroupLayoutEntry::new(
                        2,
                        ShaderStages::FRAGMENT,
                        BindingType::TEXTURE_2D_UINT,
                    ),
                ],
            ))
        };
        let under_layout = with_top("iso.gpu.prims.under", BindingType::TEXTURE_2D_UINT)?;
        let ground_under_layout = with_top("iso.gpu.ground.under", BindingType::TEXTURE_2D_UINT)?;
        let prims = |label: &str, entry: &str, layout| {
            let mut desc = GraphicsPipelineDesc::new(label, library.stage(LAYERED_SHADER, "vs"));
            desc.fragment = Some(library.stage(LAYERED_SHADER, entry));
            let mut attributes = vec![
                attribute(0, euc_rhi::VertexFormat::Float32x4, 0),
                attribute(1, euc_rhi::VertexFormat::Uint32x4, 16),
                attribute(2, euc_rhi::VertexFormat::Float32x4, 32),
            ];
            for i in 0..6u32 {
                attributes.push(attribute(
                    3 + i,
                    euc_rhi::VertexFormat::Float32x4,
                    48 + 16 * i,
                ));
            }
            attributes.push(attribute(9, euc_rhi::VertexFormat::Uint32x4, 144));
            desc.vertex_buffers = vec![VertexBufferLayout {
                stride: INSTANCE_BYTES as u64,
                step: VertexStepMode::Instance,
                attributes,
            }];
            desc.color_targets = layered_targets();
            desc.depth = Some(greater());
            desc.layouts = vec![layout];
            built(device, desc, &library)
        };
        let ground = |label: &str, entry: &str, layout| {
            let mut desc = GraphicsPipelineDesc::new(label, library.stage(GROUND_SHADER, "vs"));
            desc.fragment = Some(library.stage(GROUND_SHADER, entry));
            desc.color_targets = layered_targets();
            desc.depth = Some(greater());
            desc.layouts = vec![layout];
            built(device, desc, &library)
        };
        Ok(Self {
            top: prims("iso.gpu.prims.layered", "fs_layered", gpu.layout)?,
            under: prims("iso.gpu.prims.under", "fs_under", under_layout)?,
            under_layout,
            ground_top: ground("iso.gpu.ground.layered", "fs_layered", gpu.ground.layout)?,
            ground_under: ground("iso.gpu.ground.under", "fs_under", ground_under_layout)?,
            ground_under_layout,
            ground_layer: {
                let mut desc = GraphicsPipelineDesc::new(
                    "iso.gpu.ground.layer_repaint",
                    library.stage(GROUND_SHADER, "vs"),
                );
                desc.fragment = Some(library.stage(GROUND_SHADER, "fs_layer_repaint"));
                let mut target = ColorTarget::new(SURFACE_FORMAT);
                target.write_mask = 0b0111;
                desc.color_targets = vec![target];
                desc.layouts = vec![gpu.ground.layout];
                built(device, desc, &library)?
            },
        })
    }
}

/// Numbers `draws`' objects: an anchor's index plus 1 for an anchored draw (anchors equal under
/// `==` share one, as [`Texel::same_object`] compares them), and [`UNANCHORED`] plus the draw's
/// index for an unanchored one. Returns the ids by draw and the anchors by id less 1.
pub(crate) fn objects(draws: &[Draw<'_>]) -> Result<(Vec<u32>, Vec<Vec2>), RhiError> {
    let mut objects = Objects::default();
    let ids = objects.number(draws)?;
    Ok((ids, objects.anchors))
}

/// A frame's object numbering, built up from several sources: the draws of one frame
/// ([`objects`]), or the rasters a chunk cache composes and the dynamic draws over them
/// (ISO-24). Anchors equal under `==` share an id; unanchored ids run on from source to source.
#[derive(Default)]
pub(crate) struct Objects {
    seen: BTreeMap<(u32, u32), u32>,
    /// The anchors, by id less 1.
    pub(crate) anchors: Vec<Vec2>,
    /// Unanchored ids handed out so far.
    unanchored: u32,
}

impl Objects {
    /// The id of anchor `a`.
    pub(crate) fn anchor(&mut self, a: Vec2) -> u32 {
        // -0 equals 0 under `==`; NaN equals nothing, so each NaN anchor is its own object.
        let key = |v: f32| if v == 0.0 { 0 } else { v.to_bits() };
        let anchors = &mut self.anchors;
        let mut new = || {
            anchors.push(a);
            anchors.len() as u32
        };
        if a.x.is_nan() || a.y.is_nan() {
            new()
        } else {
            *self.seen.entry((key(a.x), key(a.y))).or_insert_with(new)
        }
    }

    /// Hands out `n` unanchored ids and returns the first's index: ids `UNANCHORED | (base + i)`
    /// for `i` below `n`.
    pub(crate) fn reserve(&mut self, n: usize) -> Result<u32, RhiError> {
        // An unanchored id stays under the ground's.
        let limit = (GROUND_OBJECT & !UNANCHORED) as usize;
        let base = self.unanchored;
        if base as usize + n >= limit {
            return Err(invalid("too many draws for a layered iso frame"));
        }
        self.unanchored = base + n as u32;
        Ok(base)
    }

    /// Numbers `draws`: by anchor, or a fresh unanchored id each.
    pub(crate) fn number(&mut self, draws: &[Draw<'_>]) -> Result<Vec<u32>, RhiError> {
        let base = self.reserve(draws.len())?;
        Ok(draws
            .iter()
            .enumerate()
            .map(|(i, d)| match d.anchor {
                Some(a) => self.anchor(a),
                None => UNANCHORED | (base + i as u32),
            })
            .collect())
    }
}

/// A texel from a surface word set, its colour and its anchor.
pub(crate) fn texel(color: [u8; 4], s: [u32; 4], anchor: Option<Vec2>) -> Texel {
    if s[3] & DRAWN == 0 {
        return Texel::EMPTY;
    }
    let [nx, ny, nz, _] = s[1].to_le_bytes();
    Texel {
        color,
        depth: f32::from_bits(s[0]),
        normal: [nx as i8, ny as i8, nz as i8],
        paint: u16::try_from(s[2]).unwrap_or(u16::MAX),
        flags: (s[3] >> FLAGS_SHIFT) as u8,
        shadowed: s[3] & MARK != 0,
        anchor,
        ..Texel::EMPTY
    }
}

impl IsoGpu {
    pub(crate) fn layered_pipes(&self) -> Result<LayeredPipes, RhiError> {
        let mut kept = self
            .layered
            .lock()
            .map_err(|_| invalid("the layered pipelines' lock is poisoned"))?;
        if let Some(p) = *kept {
            return Ok(p);
        }
        let p = LayeredPipes::new(self)?;
        *kept = Some(p);
        Ok(p)
    }

    /// Makes the targets for a `width` by `height` canvas that keeps each texel's object and
    /// the `layers` asked for (ISO-23). [`IsoGpu::draw`] and [`IsoGpu::draw_over_ground`] fill
    /// every layer it keeps. The layered pipelines are built the first time this is called.
    pub fn layered_frame(
        &self,
        width: u32,
        height: u32,
        layers: IsoGpuLayers,
    ) -> Result<IsoGpuFrame, RhiError> {
        self.layered_pipes()?;
        let mut frame = self.frame(width, height)?;
        let mut made: Vec<Texture> = Vec::new();
        let result = (|| {
            let mut target = |label: &str, format, usage| {
                let t = self
                    .device
                    .create_texture(&TextureDesc::d2(label, width, height, format, usage))?;
                made.push(t);
                Ok::<_, RhiError>(t)
            };
            let drawn = TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC;
            let object = target("iso.gpu.object", OBJECT_FORMAT, drawn)?;
            let under = if layers.under {
                Some(UnderTargets {
                    color: target("iso.gpu.under.color", COLOR_FORMAT, drawn)?,
                    surface: target("iso.gpu.under.surface", SURFACE_FORMAT, drawn)?,
                    object: target("iso.gpu.under.object", OBJECT_FORMAT, drawn)?,
                    depth: target(
                        "iso.gpu.under.depth",
                        DEPTH_FORMAT,
                        TextureUsage::DEPTH_STENCIL,
                    )?,
                })
            } else {
                None
            };
            let ground = if layers.ground {
                Some(target(
                    "iso.gpu.ground.layer",
                    SURFACE_FORMAT,
                    drawn | TextureUsage::COPY_DST,
                )?)
            } else {
                None
            };
            Ok(Layered {
                layers,
                object,
                under,
                ground,
                copies: None,
                anchors: Vec::new(),
            })
        })();
        match result {
            Ok(l) => {
                frame.layered = Some(Box::new(l));
                Ok(frame)
            }
            Err(e) => {
                for t in made {
                    self.device.destroy_texture(t);
                }
                self.destroy_frame(frame);
                Err(e)
            }
        }
    }

    /// Clears a layered `frame` and draws `draws`, over `ground` when given, into every layer
    /// it keeps: [`IsoFrame::draw_ground`](crate::IsoFrame::draw_ground) (when given) then
    /// [`IsoFrame::draw`](crate::IsoFrame::draw) on a CPU frame with the same layers.
    pub(crate) fn draw_layered(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        ground: Option<&GroundPaints>,
        draws: &[Draw<'_>],
    ) -> Result<IsoGpuReport, RhiError> {
        let pipes = self.layered_pipes()?;
        let basis = proj.basis();
        let (ids, anchors) = objects(draws)?;
        let built = instances_with(&basis, draws, frame.width, frame.height, &|i| ids[i]);
        let (lo, hi) = DepthRange::span(&built.instances);
        let range = match ground {
            Some(g) => DepthRange::new(lo.min(g.span.0), hi.max(g.span.1)),
            None => DepthRange::new(lo, hi),
        };
        let report = IsoGpuReport {
            instances: built.instances.len(),
            skipped_sprites: built.skipped_sprites,
        };
        let device = &self.device;
        let Some(layered) = frame.layered.as_deref_mut() else {
            return Err(invalid("draw_layered needs a layered frame"));
        };
        layered.anchors = anchors;
        let (w, h) = (frame.width, frame.height);

        // Everything this draw makes, freed at the end whatever happens.
        let mut buffers = Vec::new();
        let mut textures = Vec::new();
        let result = (|| {
            let mut bytes = Vec::with_capacity(built.instances.len() * INSTANCE_BYTES);
            for i in &built.instances {
                i.write_bytes(&mut bytes);
            }
            let atlas = self.atlas_texture(&built.atlas)?;
            let globals = globals(&basis, w, h, range);
            let uniform = device.create_buffer_init(
                &BufferDesc::new(
                    "iso.gpu.globals",
                    GLOBALS_BYTES as u64,
                    BufferUsage::UNIFORM,
                ),
                &globals,
            )?;
            buffers.push(uniform);
            let vertices = if bytes.is_empty() {
                None
            } else {
                let v = device.create_buffer_init(
                    &BufferDesc::new("iso.gpu.instances", bytes.len() as u64, BufferUsage::VERTEX),
                    &bytes,
                )?;
                buffers.push(v);
                Some(v)
            };
            // The ground's paints: the frame's ground layer when it keeps one.
            let paints = match ground {
                None => None,
                Some(g) => {
                    let tex = match layered.ground {
                        Some(t) => t,
                        None => {
                            let t = device.create_texture(&TextureDesc::d2(
                                "iso.gpu.ground.paints",
                                w,
                                h,
                                SURFACE_FORMAT,
                                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                            ))?;
                            textures.push(t);
                            t
                        }
                    };
                    device.write_texture(tex, &TextureRegion::full(w, h), &g.bytes(), None)?;
                    let u = device.create_buffer_init(
                        &BufferDesc::new("iso.gpu.ground", 32, BufferUsage::UNIFORM),
                        &ground_uniform(w, h, false, range),
                    )?;
                    buffers.push(u);
                    Some((tex, u))
                }
            };
            Ok((uniform, vertices, atlas, paints))
        })();
        let (uniform, vertices, atlas, paints) = match result {
            Ok(v) => v,
            Err(e) => {
                buffers.into_iter().for_each(|b| device.destroy_buffer(b));
                textures.into_iter().for_each(|t| device.destroy_texture(t));
                return Err(e);
            }
        };
        let count = built.instances.len() as u32;
        let object = layered.object;
        let ground_layer = if ground.is_none() {
            layered.ground
        } else {
            None
        };
        let ground_layout = self.ground.layout;
        frame.range = Some(range);
        let (color, surface, depth) = (frame.color, frame.surface, frame.depth);
        let under = layered.under.as_ref();
        let prims_group = |layout, top: Option<Texture>| {
            let mut res = vec![
                BindingResource::Buffer {
                    buffer: uniform,
                    offset: 0,
                    size: None,
                },
                BindingResource::Texture(atlas),
            ];
            res.extend(top.map(BindingResource::Texture));
            BindGroupDesc::sequential("iso.gpu.layered", layout, res)
        };
        let ground_group = |layout, paints: (Texture, euc_rhi::Buffer), top: Option<Texture>| {
            let mut res = vec![
                BindingResource::Buffer {
                    buffer: paints.1,
                    offset: 0,
                    size: None,
                },
                BindingResource::Texture(paints.0),
            ];
            res.extend(top.map(BindingResource::Texture));
            BindGroupDesc::sequential("iso.gpu.ground.layered", layout, res)
        };
        device.submit_with("iso.gpu.draw.layered", |enc| {
            // The top layer and its objects: the ground first, then the primitives over it.
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.prims.layered".into(),
                color: vec![
                    ColorAttachment::clear(color, [0.0; 4]),
                    ColorAttachment::clear(surface, [0.0; 4]),
                    ColorAttachment::clear(object, [0.0; 4]),
                ],
                depth: Some(DepthAttachment::clear(depth, 0.0)),
                timestamps: None,
            });
            if let Some(p) = paints {
                enc.set_pipeline(pipes.ground_top);
                enc.bind_transient(0, &ground_group(ground_layout, p, None));
                enc.draw(3, 1, 0, 0);
            }
            if let Some(v) = vertices {
                enc.set_pipeline(pipes.top);
                enc.bind_transient(0, &prims_group(self.layout, None));
                enc.set_vertex_buffer(0, v, 0);
                enc.draw(6, count, 0, 0);
            }
            enc.end_render_pass();
            // The under layer: the same again, but the top's own object at each pixel.
            if let Some(u) = under {
                enc.begin_render_pass(&RenderPassDesc {
                    label: "iso.gpu.prims.under".into(),
                    color: vec![
                        ColorAttachment::clear(u.color, [0.0; 4]),
                        ColorAttachment::clear(u.surface, [0.0; 4]),
                        ColorAttachment::clear(u.object, [0.0; 4]),
                    ],
                    depth: Some(DepthAttachment::clear(u.depth, 0.0)),
                    timestamps: None,
                });
                if let Some(p) = paints {
                    enc.set_pipeline(pipes.ground_under);
                    enc.bind_transient(
                        0,
                        &ground_group(pipes.ground_under_layout, p, Some(object)),
                    );
                    enc.draw(3, 1, 0, 0);
                }
                if let Some(v) = vertices {
                    enc.set_pipeline(pipes.under);
                    enc.bind_transient(0, &prims_group(pipes.under_layout, Some(object)));
                    enc.set_vertex_buffer(0, v, 0);
                    enc.draw(6, count, 0, 0);
                }
                enc.end_render_pass();
            }
            // A ground layer with no ground drawn holds none, as on the CPU.
            if let Some(g) = ground_layer {
                enc.begin_render_pass(&RenderPassDesc {
                    label: "iso.gpu.ground.layer.clear".into(),
                    color: vec![ColorAttachment::clear(g, [0.0; 4])],
                    depth: None,
                    timestamps: None,
                });
                enc.end_render_pass();
            }
        });
        buffers.into_iter().for_each(|b| device.destroy_buffer(b));
        textures.into_iter().for_each(|t| device.destroy_texture(t));
        Ok(report)
    }

    /// Reads every layer of `frame` back, row by row, as the texels an unshaded
    /// [`IsoFrame`](crate::IsoFrame) with the same layers holds, anchors included. A plain frame
    /// reads back its top only, as [`IsoGpu::read_texels`] does. Blocks until the GPU is done.
    pub fn read_layers(&self, frame: &IsoGpuFrame) -> Result<IsoGpuTexels, RhiError> {
        let Some(layered) = frame.layered.as_deref() else {
            return Ok(IsoGpuTexels {
                top: self.read_texels(frame)?,
                under: None,
                ground: None,
            });
        };
        let n = frame.width as usize * frame.height as usize;
        let words = |t: Texture, per: usize| -> Result<Vec<u32>, RhiError> {
            let w = self
                .device
                .read_texture(t, 0, 0)?
                .to_u32()
                .ok_or(RhiError::Unsupported("iso layer readback"))?;
            if w.len() != n * per {
                return Err(RhiError::Readback(format!(
                    "iso layer readback of {} words for {n} pixels",
                    w.len()
                )));
            }
            Ok(w)
        };
        let anchor = |id: u32| {
            (id != 0 && id < UNANCHORED)
                .then(|| layered.anchors.get(id as usize - 1).copied())
                .flatten()
        };
        let layer = |color: Texture, surface: Texture, object: Texture| {
            let c = self.device.read_texture(color, 0, 0)?.bytes;
            if c.len() != n * 4 {
                return Err(RhiError::Readback(format!(
                    "iso layer readback of {} colour bytes for {n} pixels",
                    c.len()
                )));
            }
            let s = words(surface, 4)?;
            let o = words(object, 1)?;
            Ok::<_, RhiError>(
                c.as_chunks::<4>()
                    .0
                    .iter()
                    .zip(s.as_chunks::<4>().0)
                    .zip(&o)
                    .map(|((c, s), o)| texel(*c, *s, anchor(*o)))
                    .collect::<Vec<_>>(),
            )
        };
        let top = layer(frame.color, frame.surface, layered.object)?;
        let under = match &layered.under {
            Some(u) => Some(layer(u.color, u.surface, u.object)?),
            None => None,
        };
        let ground = match layered.ground {
            Some(g) => Some(
                words(g, 4)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|t| {
                        if t[3] == 0 {
                            return Texel::EMPTY;
                        }
                        Texel {
                            color: t[1].to_le_bytes(),
                            depth: f32::from_bits(t[0]),
                            normal: [0, 0, 127],
                            paint: (t[2] & 0xffff) as u16,
                            flags: (t[2] >> 16) as u8,
                            shadowed: t[3] & MARK != 0,
                            ..Texel::EMPTY
                        }
                    })
                    .collect(),
            ),
            None => None,
        };
        Ok(IsoGpuTexels { top, under, ground })
    }
}

/// Frees a layered frame's own targets on `device`.
pub(crate) fn destroy_layered_on(device: &Device, layered: &Layered) {
    for t in layered.textures() {
        device.destroy_texture(t);
    }
}
