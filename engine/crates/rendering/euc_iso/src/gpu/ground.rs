//! The ground pass on the GPU (ISO-13, from ISO-10): a plane under everything, coloured per
//! pixel by the game, with animated ground recoloured each frame.
//!
//! The game's colour function is Rust, so it runs on the CPU: [`GroundPaints`] asks it once a
//! pixel, as [`IsoFrame::draw_ground`](crate::IsoFrame::draw_ground) does, and keeps the plane's
//! depth beside each answer. [`IsoGpu::draw_over_ground`] writes those texels into a frame and
//! draws primitives over them; [`IsoGpu::repaint_animated`] writes the animated ones again after
//! [`GroundPaints::repaint`] has asked the function for their new colour.

use euc_math::{Vec2, Vec3};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, CompareFunction,
    DepthAttachment, DepthState, Device, Format, GraphicsPipelineDesc, PipelineDesc,
    PipelineHandle, PipelineStatus, RenderPassDesc, RhiError, ShaderLibrary, ShaderStages, Texture,
    TextureDesc, TextureRegion, TextureUsage,
};

use super::{
    gpu_instances, invalid, DepthRange, IsoGpu, IsoGpuFrame, IsoGpuReport, COLOR_FORMAT,
    DEPTH_FORMAT, SURFACE_FORMAT,
};
use crate::bake::Decal;
use crate::frame::{world_point_at, Draw, Paint, Texel};
use crate::ground::{GroundPaint, GroundSample};
use crate::projection::IsoBasis;
use crate::projection::IsoProjection;

/// The shader: one vertex entry (`vs`) and one fragment entry (`fs`).
pub const GROUND_SHADER: &str = include_str!("ground.wgsl");

/// The game's ground under every pixel of a frame, worked out on the CPU (ISO-13): per pixel
/// the plane's depth, the paint the game gave and the texel's flags ([`Texel::GROUND`], and
/// [`Texel::ANIMATED`] when asked), and the sample it was asked with.
#[derive(Clone, Debug, PartialEq)]
pub struct GroundPaints {
    width: u32,
    height: u32,
    /// Per pixel: the depth's bits, the colour as RGBA8 (red low), the paint code with the
    /// flags above bit 16, and 1 where the game gave a paint.
    texels: Vec<[u32; 4]>,
    /// The animated pixels, by index, and the samples they were asked with.
    animated: Vec<(usize, GroundSample)>,
    /// The lowest and highest depth drawn.
    pub(super) span: (f32, f32),
}

fn texel(paint: Paint, flags: u8, depth: f32) -> [u32; 4] {
    [
        depth.to_bits(),
        u32::from_le_bytes(paint.color()),
        u32::from(paint.code()) | (u32::from(flags) << 16),
        1,
    ]
}

impl GroundPaints {
    /// Asks `color` for the ground at `ground_height` under each pixel of a `width` by `height`
    /// frame seen through `proj`, as [`IsoFrame::draw_ground`](crate::IsoFrame::draw_ground)
    /// does with the same samples. It asks at every pixel: the CPU pass skips pixels a nearer
    /// texel already covers, which a frame on the GPU cannot tell here.
    pub fn new(
        proj: &IsoProjection,
        width: u32,
        height: u32,
        ground_height: f32,
        mut color: impl FnMut(GroundSample) -> Option<GroundPaint>,
    ) -> Self {
        let basis = proj.basis();
        let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
        let n = width as usize * height as usize;
        let mut out = Self {
            width,
            height,
            texels: vec![[0; 4]; n],
            animated: Vec::new(),
            span: (f32::INFINITY, f32::NEG_INFINITY),
        };
        for i in 0..n {
            let (x, y) = ((i % width as usize) as u32, (i / width as usize) as u32);
            let g = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), ground_height);
            if !g.x.is_finite() || !g.y.is_finite() {
                continue;
            }
            let depth = basis.depth(Vec3::new(g.x, g.y, ground_height));
            let sample = GroundSample {
                world: g,
                pixel: [x as i32 - origin[0], y as i32 - origin[1]],
            };
            let Some(gp) = color(sample) else { continue };
            let flags = Texel::GROUND | if gp.animated { Texel::ANIMATED } else { 0 };
            out.texels[i] = texel(gp.paint, flags, depth);
            if gp.animated {
                out.animated.push((i, sample));
            }
            out.span = (out.span.0.min(depth), out.span.1.max(depth));
        }
        out
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// How many pixels hold animated ground.
    pub fn animated(&self) -> u32 {
        u32::try_from(self.animated.len()).unwrap_or(u32::MAX)
    }

    /// Asks `color` again for every animated pixel, with the sample it was first asked with,
    /// and keeps the new paints, as
    /// [`IsoFrame::repaint_animated`](crate::IsoFrame::repaint_animated) does for the texels it
    /// finds flagged. Then [`IsoGpu::repaint_animated`] writes them into a frame. Returns how
    /// many pixels took a new paint (a `None` keeps the old one).
    pub fn repaint(&mut self, mut color: impl FnMut(GroundSample) -> Option<Paint>) -> u32 {
        let mut count = 0;
        for (i, sample) in &self.animated {
            let Some(paint) = color(*sample) else {
                continue;
            };
            let t = &mut self.texels[*i];
            let flags = (t[2] >> 16) as u8;
            *t = texel(paint, flags, f32::from_bits(t[0]));
            count += 1;
        }
        count
    }

    /// Paints `decal` into the pixels of the rectangle `rect` (the raster's pixels) it covers,
    /// as the CPU's `Baked::apply_decal` paints a ground texel there (ISO-25): `basis` is the
    /// cache's projection with a zero origin and `at` the raster's corner. A painted pixel is no
    /// longer animated, so [`GroundPaints::repaint`] and the repaint leave it. Returns the
    /// pixels painted.
    pub(super) fn paint_decal(
        &mut self,
        basis: &IsoBasis,
        at: [i32; 2],
        rect: [i32; 4],
        decal: &Decal,
    ) -> u32 {
        let [x0, y0, x1, y1] = rect;
        let w = self.width as usize;
        let mut painted = 0;
        for y in y0.max(0)..y1.min(self.height as i32) {
            for x in x0.max(0)..x1.min(self.width as i32) {
                let t = &mut self.texels[y as usize * w + x as usize];
                if t[3] == 0 {
                    continue;
                }
                let p = world_point_at(
                    basis,
                    (at[0] + x) as f32 + 0.5,
                    (at[1] + y) as f32 + 0.5,
                    f32::from_bits(t[0]),
                );
                if p.z > decal.max_height {
                    continue;
                }
                if let Some((color, code)) = decal.paint_at(Vec2::new(p.x, p.y)) {
                    let flags = (t[2] >> 16) & !u32::from(Texel::ANIMATED | Texel::SHADED);
                    t[1] = u32::from_le_bytes(color);
                    t[2] = u32::from(code) | (flags << 16);
                    painted += 1;
                }
            }
        }
        if painted > 0 {
            let texels = &self.texels;
            self.animated
                .retain(|(i, _)| (texels[*i][2] >> 16) & u32::from(Texel::ANIMATED) != 0);
        }
        painted
    }

    /// Bytes it keeps: its texels and its animated pixels' samples.
    pub(super) fn kept_bytes(&self) -> usize {
        self.texels.len() * std::mem::size_of::<[u32; 4]>()
            + self.animated.len() * std::mem::size_of::<(usize, GroundSample)>()
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        self.texels
            .iter()
            .flat_map(|t| t.iter().flat_map(|w| w.to_le_bytes()))
            .collect()
    }
}

/// The two pipelines: the ground under a frame, and its animated pixels again.
pub(crate) struct GroundPipes {
    draw: PipelineHandle,
    repaint: PipelineHandle,
    pub(super) layout: BindGroupLayout,
}

/// The ground shader's uniforms: the canvas, 1 to write only animated pixels, and the depth
/// range.
pub(super) fn ground_uniform(width: u32, height: u32, repaint: bool, range: DepthRange) -> Vec<u8> {
    let words: [u32; 8] = [
        width,
        height,
        u32::from(repaint),
        0,
        range.lo.to_bits(),
        range.scale.to_bits(),
        0,
        0,
    ];
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

impl GroundPipes {
    pub(crate) fn new(device: &Device) -> Result<Self, RhiError> {
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "iso.gpu.ground",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::UniformBuffer),
                BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D_UINT),
            ],
        ))?;
        let library = ShaderLibrary::new();
        let pipe = |label: &str, compare, write: bool| {
            let mut desc = GraphicsPipelineDesc::new(label, library.stage(GROUND_SHADER, "vs"));
            desc.fragment = Some(library.stage(GROUND_SHADER, "fs"));
            // A repaint keeps the surface's fourth word, so a baked shadow mark under animated
            // ground stays (ISO-25); the ground pass writes all four.
            let mut surface = ColorTarget::new(SURFACE_FORMAT);
            if !write {
                surface.write_mask = 0b0111;
            }
            desc.color_targets = vec![ColorTarget::new(COLOR_FORMAT), surface];
            desc.depth = Some(DepthState {
                format: DEPTH_FORMAT,
                write,
                compare,
                bias: 0,
                bias_slope_scale: 0.0,
            });
            desc.layouts = vec![layout];
            let cache = device.pipeline_cache();
            let handle = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
            if cache.status(handle) == PipelineStatus::Failed {
                return Err(RhiError::Pipeline(
                    cache
                        .error(handle)
                        .unwrap_or_else(|| format!("{label} failed")),
                ));
            }
            Ok(handle)
        };
        Ok(Self {
            draw: pipe("iso.gpu.ground", CompareFunction::Greater, true)?,
            repaint: pipe("iso.gpu.ground.repaint", CompareFunction::Equal, false)?,
            layout,
        })
    }
}

/// `ground` uploaded as a texture the ground shader reads.
fn paints_texture(device: &Device, ground: &GroundPaints) -> Result<Texture, RhiError> {
    let paints: Texture = device.create_texture(&TextureDesc::d2(
        "iso.gpu.ground.paints",
        ground.width,
        ground.height,
        Format::Rgba32Uint,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    ))?;
    let written = device.write_texture(
        paints,
        &TextureRegion::full(ground.width, ground.height),
        &ground.bytes(),
        None,
    );
    if let Err(e) = written {
        device.destroy_texture(paints);
        return Err(e);
    }
    Ok(paints)
}

fn check_size(frame: &IsoGpuFrame, ground: &GroundPaints) -> Result<(), RhiError> {
    if (frame.width(), frame.height()) != (ground.width, ground.height) {
        return Err(invalid("ground paints must match their frame's size"));
    }
    Ok(())
}

impl IsoGpu {
    /// Clears `frame`, draws `ground` into it, then `draws` over it, with one depth range over
    /// both: [`IsoFrame::draw_ground`](crate::IsoFrame::draw_ground) then
    /// [`IsoFrame::draw`](crate::IsoFrame::draw) on the CPU. On a depth tie the ground, drawn
    /// first, wins. A layered frame (ISO-23) gets every layer it keeps, its ground layer the
    /// paints themselves.
    pub fn draw_over_ground(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        ground: &GroundPaints,
        draws: &[Draw<'_>],
    ) -> Result<IsoGpuReport, RhiError> {
        check_size(frame, ground)?;
        if frame.layered.is_some() {
            return self.draw_layered(frame, proj, Some(ground), draws);
        }
        let basis = proj.basis();
        let built = gpu_instances(&basis, draws, frame.width(), frame.height());
        let (lo, hi) = DepthRange::span(&built.instances);
        let range = DepthRange::new(lo.min(ground.span.0), hi.max(ground.span.1));
        let targets = (frame.color, frame.surface, frame.depth);
        self.write_ground(frame, targets, ground, range, false)?;
        self.record(frame, &basis, &built, range, false)
    }

    /// Writes the animated pixels of `ground` into `frame` again where the frame's depth still
    /// equals the ground's, so ground a primitive covers stays hidden: call
    /// [`GroundPaints::repaint`] first. `frame` must have been drawn by
    /// [`IsoGpu::draw_over_ground`] with these paints. A layered frame (ISO-23) is repainted in
    /// its under layer the same way, and its ground layer takes the new paints.
    pub fn repaint_animated(
        &self,
        frame: &mut IsoGpuFrame,
        ground: &GroundPaints,
    ) -> Result<(), RhiError> {
        check_size(frame, ground)?;
        let range = frame
            .range
            .ok_or_else(|| invalid("repaint_animated needs a frame drawn over its ground"))?;
        if ground.animated.is_empty() {
            return Ok(());
        }
        let targets = (frame.color, frame.surface, frame.depth);
        self.write_ground(frame, targets, ground, range, true)?;
        let Some(layered) = frame.layered.as_deref() else {
            return Ok(());
        };
        let under = layered
            .under
            .as_ref()
            .map(|u| (u.color, u.surface, u.depth));
        let layer = layered.ground;
        if let Some(targets) = under {
            self.write_ground(frame, targets, ground, range, true)?;
        }
        if let Some(g) = layer {
            self.repaint_layer(g, ground)?;
        }
        Ok(())
    }

    /// Writes the animated pixels of `ground` into a layered frame's ground layer `target`,
    /// keeping each texel's fourth word (drawn, and a baked shadow mark) (ISO-25).
    fn repaint_layer(&self, target: Texture, ground: &GroundPaints) -> Result<(), RhiError> {
        let pipeline = self.layered_pipes()?.ground_layer;
        let device = &self.device;
        let paints = paints_texture(device, ground)?;
        let bytes = ground_uniform(ground.width, ground.height, true, DepthRange::new(0.0, 0.0));
        let uniform = match device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.ground.layer_repaint",
                bytes.len() as u64,
                BufferUsage::UNIFORM,
            ),
            &bytes,
        ) {
            Ok(u) => u,
            Err(e) => {
                device.destroy_texture(paints);
                return Err(e);
            }
        };
        device.submit_with("iso.gpu.ground.layer_repaint", |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.ground.layer_repaint".into(),
                color: vec![ColorAttachment::load(target)],
                depth: None,
                timestamps: None,
            });
            enc.set_pipeline(pipeline);
            enc.bind_transient(
                0,
                &BindGroupDesc::sequential(
                    "iso.gpu.ground.layer_repaint",
                    self.ground.layout,
                    vec![
                        BindingResource::Buffer {
                            buffer: uniform,
                            offset: 0,
                            size: None,
                        },
                        BindingResource::Texture(paints),
                    ],
                ),
            );
            enc.draw(3, 1, 0, 0);
            enc.end_render_pass();
        });
        device.destroy_buffer(uniform);
        device.destroy_texture(paints);
        Ok(())
    }

    /// Writes `ground` into `targets` (colour, surface and depth of `frame` or of its under
    /// layer) under `range`: cleared first and depth-tested Greater, or only its animated
    /// pixels where the depth is equal.
    fn write_ground(
        &self,
        frame: &mut IsoGpuFrame,
        targets: (Texture, Texture, Texture),
        ground: &GroundPaints,
        range: DepthRange,
        repaint: bool,
    ) -> Result<(), RhiError> {
        let device = &self.device;
        let paints = paints_texture(device, ground)?;
        let bytes = ground_uniform(frame.width(), frame.height(), repaint, range);
        let uniform = match device.create_buffer_init(
            &BufferDesc::new("iso.gpu.ground", bytes.len() as u64, BufferUsage::UNIFORM),
            &bytes,
        ) {
            Ok(u) => u,
            Err(e) => {
                device.destroy_texture(paints);
                return Err(e);
            }
        };
        let pipes = &self.ground;
        frame.range = Some(range);
        let (color, surface, depth) = targets;
        device.submit_with("iso.gpu.ground", |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.ground".into(),
                color: if repaint {
                    vec![ColorAttachment::load(color), ColorAttachment::load(surface)]
                } else {
                    vec![
                        ColorAttachment::clear(color, [0.0; 4]),
                        ColorAttachment::clear(surface, [0.0; 4]),
                    ]
                },
                depth: Some(if repaint {
                    DepthAttachment::load(depth)
                } else {
                    DepthAttachment::clear(depth, 0.0)
                }),
                timestamps: None,
            });
            enc.set_pipeline(if repaint { pipes.repaint } else { pipes.draw });
            enc.bind_transient(
                0,
                &BindGroupDesc::sequential(
                    "iso.gpu.ground",
                    pipes.layout,
                    vec![
                        BindingResource::Buffer {
                            buffer: uniform,
                            offset: 0,
                            size: None,
                        },
                        BindingResource::Texture(paints),
                    ],
                ),
            );
            enc.draw(3, 1, 0, 0);
            enc.end_render_pass();
        });
        device.destroy_buffer(uniform);
        device.destroy_texture(paints);
        Ok(())
    }
}
