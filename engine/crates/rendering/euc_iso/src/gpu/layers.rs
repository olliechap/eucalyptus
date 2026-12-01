//! The layer passes on the GPU (ISO-23): [`reveal_anchors`](crate::reveal_anchors),
//! [`IsoFrame::cut_away`](crate::IsoFrame::cut_away), the anchor-aware
//! [`draw_explore_mask`](crate::draw_explore_mask) and [`IsoFrame::xray`](crate::IsoFrame::xray)
//! as full-screen fragment passes over an [`IsoGpuFrame`].
//!
//! The CPU passes are the reference: each pass here follows the same rules from the same
//! parameters, and the tests compare the two pixel by pixel. Run them where the CPU's are run:
//! [`IsoGpuLayerPasses::reveal_anchors`] and [`IsoGpuLayerPasses::cut_away`] after drawing and
//! before the shading passes, [`IsoGpuLayerPasses::draw_explore_mask`] and
//! [`IsoGpuLayerPasses::xray`] after them.

use euc_math::Vec2;
use euc_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ColorAttachment, ColorTarget,
    CompareFunction, DepthAttachment, DepthState, Device, Format, GraphicsPipelineDesc,
    PipelineDesc, PipelineHandle, PipelineStatus, RenderPassDesc, RhiError, ShaderLibrary,
    ShaderStages, Texture, TextureDesc, TextureRegion, TextureUsage,
};
use euc_tilemap::ExploreMask;

use super::layered::OBJECT_FORMAT;
use super::passes::canvas_volume;
use super::{invalid, IsoGpu, IsoGpuFrame, COLOR_FORMAT, DEPTH_FORMAT, SURFACE_FORMAT};
use crate::frame::{Draw, Rgba8};
use crate::layers::{CutAway, XRay};
use crate::projection::{IsoBasis, IsoProjection, MIN_PITCH};

/// The layer passes' shader: one vertex entry (`vs`, a full-screen triangle) and the fragment
/// entries `fs_top`, `fs_under`, `fs_plain`, `fs_mask` and `fs_xray`.
pub const LAYERS_SHADER: &str = include_str!("layers.wgsl");

const PARAM_WORDS: usize = 40;
const MODE_REVEAL: u32 = 0;
const MODE_CUT: u32 = 1;
const HAS_UNDER: u32 = 1;
const HAS_GROUND: u32 = 2;
const HAS_OBJECTS: u32 = 4;
/// The widest the mask's cells under a canvas may be, a side: a texture's limit.
const MAX_CELLS_SIDE: u32 = 8192;

struct Pass {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
}

/// The layer passes' pipelines, on one device.
pub struct IsoGpuLayerPasses {
    device: Device,
    /// Writes the chosen texel into the top layer (reveal and cut).
    top: Pass,
    /// Empties the under texels that fell.
    under: Pass,
    /// Empties the cut pixels of a frame without layers.
    plain: Pass,
    mask: Pass,
    xray: Pass,
    /// One-texel stand-ins for the textures a frame does not keep: RGBA8, four `u32`s, one.
    dummy_color: Texture,
    dummy_surface: Texture,
    dummy_object: Texture,
}

impl Drop for IsoGpuLayerPasses {
    fn drop(&mut self) {
        for t in [self.dummy_color, self.dummy_surface, self.dummy_object] {
            self.device.destroy_texture(t);
        }
    }
}

/// Bindings of the passes that choose between layers.
const CHOOSE: [(u32, BindingType); 8] = [
    (0, BindingType::UniformBuffer),
    (1, BindingType::TEXTURE_2D_UINT),
    (2, BindingType::TEXTURE_2D_UINT),
    (3, BindingType::TEXTURE_2D_UNFILTERED),
    (4, BindingType::TEXTURE_2D_UINT),
    (5, BindingType::TEXTURE_2D_UINT),
    (6, BindingType::TEXTURE_2D_UINT),
    (7, BindingType::STORAGE_READ),
];

fn always() -> DepthState {
    DepthState {
        format: DEPTH_FORMAT,
        write: true,
        compare: CompareFunction::Always,
        bias: 0,
        bias_slope_scale: 0.0,
    }
}

fn pass(
    device: &Device,
    library: &ShaderLibrary,
    name: &str,
    bindings: &[(u32, BindingType)],
    targets: &[Format],
    depth: Option<DepthState>,
) -> Result<Pass, RhiError> {
    let label = format!("iso.gpu.layers.{name}");
    let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
        label.clone(),
        bindings
            .iter()
            .map(|(b, ty)| BindGroupLayoutEntry::new(*b, ShaderStages::FRAGMENT, *ty))
            .collect(),
    ))?;
    let mut desc = GraphicsPipelineDesc::new(label.clone(), library.stage(LAYERS_SHADER, "vs"));
    desc.fragment = Some(library.stage(LAYERS_SHADER, &format!("fs_{name}")));
    desc.color_targets = targets.iter().map(|f| ColorTarget::new(*f)).collect();
    desc.depth = depth;
    desc.layouts = vec![layout];
    let cache = device.pipeline_cache();
    let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), library);
    if cache.status(pipeline) == PipelineStatus::Failed {
        return Err(RhiError::Pipeline(
            cache
                .error(pipeline)
                .unwrap_or_else(|| format!("{label} failed")),
        ));
    }
    Ok(Pass { pipeline, layout })
}

/// The shader's uniforms (`Params` in `layers.wgsl`): ten vec4s.
struct Params {
    words: [u32; PARAM_WORDS],
}

impl Params {
    /// The view, the canvas and the Bayer origin every pass reads.
    fn new(proj: &IsoProjection, w: u32, h: u32) -> Self {
        let basis: IsoBasis = proj.basis();
        // As IsoBasis::screen_to_plane clamps it.
        let sin_pitch = if basis.sin_pitch.abs() < MIN_PITCH {
            MIN_PITCH.copysign(basis.sin_pitch)
        } else {
            basis.sin_pitch
        };
        let toward = basis.toward_camera();
        let mut p = Self {
            words: [0; PARAM_WORDS],
        };
        p.vec4f(
            0,
            [
                basis.cos_yaw,
                basis.sin_yaw,
                basis.cos_pitch,
                basis.sin_pitch,
            ],
        );
        p.vec4f(
            1,
            [
                basis.pixels_per_metre,
                basis.origin.x,
                basis.origin.y,
                sin_pitch,
            ],
        );
        p.vec4f(2, [toward.x, toward.y, toward.z, 0.0]);
        p.vec4u(3, [w, h, 0, 0]);
        let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
        p.vec4i(4, [origin[0], origin[1], 0, 0]);
        p
    }

    fn vec4u(&mut self, slot: usize, v: [u32; 4]) {
        self.words[slot * 4..slot * 4 + 4].copy_from_slice(&v);
    }

    fn vec4f(&mut self, slot: usize, v: [f32; 4]) {
        self.vec4u(slot, v.map(f32::to_bits));
    }

    fn vec4i(&mut self, slot: usize, v: [i32; 4]) {
        self.vec4u(slot, v.map(|i| i as u32));
    }

    fn bytes(&self) -> Vec<u8> {
        self.words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}

/// The colour and depth attachments of one pass.
struct Targets {
    colors: Vec<Texture>,
    depth: Option<Texture>,
}

impl IsoGpuLayerPasses {
    /// Builds the pipelines on `device`.
    pub fn new(device: &Device) -> Result<Self, RhiError> {
        use BindingType as B;
        let library = ShaderLibrary::new();
        let top = pass(
            device,
            &library,
            "top",
            &CHOOSE,
            &[COLOR_FORMAT, SURFACE_FORMAT, OBJECT_FORMAT],
            Some(always()),
        )?;
        let under = pass(
            device,
            &library,
            "under",
            &CHOOSE,
            &[SURFACE_FORMAT],
            Some(always()),
        )?;
        let plain = pass(
            device,
            &library,
            "plain",
            &CHOOSE,
            &[COLOR_FORMAT, SURFACE_FORMAT],
            Some(always()),
        )?;
        let mask = pass(
            device,
            &library,
            "mask",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (2, B::TEXTURE_2D_UINT),
                (7, B::STORAGE_READ),
                (8, B::TEXTURE_2D_UINT),
            ],
            &[COLOR_FORMAT],
            None,
        )?;
        let xray = pass(
            device,
            &library,
            "xray",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (9, B::TEXTURE_2D_UINT),
            ],
            &[COLOR_FORMAT],
            None,
        )?;
        let one = |label: &str, format| {
            device.create_texture(&TextureDesc::d2(label, 1, 1, format, TextureUsage::SAMPLED))
        };
        Ok(Self {
            device: device.clone(),
            top,
            under,
            plain,
            mask,
            xray,
            dummy_color: one("iso.gpu.layers.none.color", COLOR_FORMAT)?,
            dummy_surface: one("iso.gpu.layers.none.surface", SURFACE_FORMAT)?,
            dummy_object: one("iso.gpu.layers.none.object", OBJECT_FORMAT)?,
        })
    }

    /// Lets each unseen anchored top texel of `frame` fall through, as
    /// [`reveal_anchors`](crate::reveal_anchors) does: a top texel whose anchor `mask` has not
    /// seen (on the world-fixed Bayer dither) takes its under texel, or the ground layer's where
    /// the under texel is empty or unseen too and the frame keeps that layer; the under texel
    /// then empties. A frame without an under layer is left as it is. Call after drawing and
    /// before the shading passes.
    pub fn reveal_anchors(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        mask: &ExploreMask,
    ) -> Result<(), RhiError> {
        let Some(layered) = frame.layered.as_deref() else {
            return Ok(());
        };
        if layered.under.is_none() || frame.range.is_none() || layered.anchors.is_empty() {
            return Ok(());
        }
        let seen: Vec<u32> = layered
            .anchors
            .iter()
            .map(|a| u32::from(mask.value_at(*a)))
            .collect();
        let mut params = Params::new(proj, frame.width, frame.height);
        self.choose(frame, &mut params, MODE_REVEAL, &seen)
    }

    /// Cuts away the surfaces `cut` describes, as [`IsoFrame::cut_away`](crate::IsoFrame::cut_away)
    /// does: inside the ellipse, on the dither at `cut.density`, a top texel nearer than
    /// `cut.depth` and higher than `cut.above` takes its under texel (which empties), or the
    /// ground layer's where the under texel is empty, or empties when the frame keeps neither.
    /// Call after drawing and before the shading passes.
    pub fn cut_away(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        cut: &CutAway,
    ) -> Result<(), RhiError> {
        if cut.radii.x <= 0.0 || cut.radii.y <= 0.0 || cut.density <= 0.0 || frame.range.is_none() {
            return Ok(());
        }
        let mut params = Params::new(proj, frame.width, frame.height);
        params.vec4f(5, [cut.center.x, cut.center.y, cut.radii.x, cut.radii.y]);
        params.vec4f(6, [cut.depth, cut.above, cut.density, 0.0]);
        if frame.layered.is_some() {
            return self.choose(frame, &mut params, MODE_CUT, &[]);
        }
        // A plain frame: the cut pixels empty, read from a copy of the surface.
        let (w, h) = (frame.width, frame.height);
        params.vec4u(3, [w, h, MODE_CUT, 0]);
        let copy = self.device.create_texture(&TextureDesc::d2(
            "iso.gpu.layers.plain.surface",
            w,
            h,
            SURFACE_FORMAT,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let region = TextureRegion::full(w, h);
        let surface = frame.surface;
        self.device.submit_with("iso.gpu.layers.plain.copy", |enc| {
            enc.copy_texture(surface, &region, copy, &region);
        });
        let result = self.storage(&[]).and_then(|buffer| {
            let run = self.run(
                "iso.gpu.layers.plain",
                &self.plain,
                Targets {
                    colors: vec![frame.color, frame.surface],
                    depth: Some(frame.depth),
                },
                &params,
                self.choose_resources(copy, None, None, None, buffer),
            );
            self.device.destroy_buffer(buffer);
            run
        });
        self.device.destroy_texture(copy);
        result
    }

    /// Fogs each drawn pixel of `frame` whose anchor (in a layered frame, for an anchored
    /// texel) or world point `mask` has not seen, dithered by the seen value with the
    /// world-fixed Bayer matrix, as [`draw_explore_mask`](crate::draw_explore_mask) does, so a
    /// seen object never fogs in slices. Call after the shading passes.
    pub fn draw_explore_mask(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        mask: &ExploreMask,
        fog: Rgba8,
    ) -> Result<(), RhiError> {
        let Some(range) = frame.range else {
            return Ok(());
        };
        let (w, h) = (frame.width, frame.height);
        let basis = proj.basis();
        // The cells under the canvas between the depths the frame was drawn over.
        let (lo, hi) = (range.lo, range.lo + 1.0 / range.scale);
        let (mut a, mut b) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
        for p in canvas_volume(&basis, w, h, lo, hi) {
            a = a.min(Vec2::new(p.x, p.y));
            b = b.max(Vec2::new(p.x, p.y));
        }
        let (c0, c1) = (mask.cell_at(a), mask.cell_at(b));
        let (cw, ch) = (
            i64::from(c1.0) - i64::from(c0.0) + 1,
            i64::from(c1.1) - i64::from(c0.1) + 1,
        );
        if cw <= 0 || ch <= 0 || cw > i64::from(MAX_CELLS_SIDE) || ch > i64::from(MAX_CELLS_SIDE) {
            return Err(invalid(
                "the exploration mask's cells under the view are too many",
            ));
        }
        let (cw, ch) = (cw as u32, ch as u32);
        let mut values = Vec::with_capacity(cw as usize * ch as usize * 4);
        for y in 0..ch as i32 {
            for x in 0..cw as i32 {
                let v = u32::from(mask.value((c0.0 + x, c0.1 + y)));
                values.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut params = Params::new(proj, w, h);
        params.vec4i(8, [c0.0, c0.1, cw as i32, ch as i32]);
        params.vec4u(
            9,
            [mask.cell_size().to_bits(), u32::from_le_bytes(fog), 0, 0],
        );
        let (object, seen) = match frame.layered.as_deref() {
            Some(l) => {
                params.vec4u(3, [w, h, 0, HAS_OBJECTS]);
                let seen: Vec<u32> = l
                    .anchors
                    .iter()
                    .map(|a| u32::from(mask.value_at(*a)))
                    .collect();
                (l.object, seen)
            }
            None => (self.dummy_object, Vec::new()),
        };
        let cells = self.device.create_texture(&TextureDesc::d2(
            "iso.gpu.layers.cells",
            cw,
            ch,
            Format::R32Uint,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let result = self
            .device
            .write_texture(cells, &TextureRegion::full(cw, ch), &values, None)
            .and_then(|()| self.storage(&seen))
            .and_then(|buffer| {
                let run = self.run(
                    "iso.gpu.layers.mask",
                    &self.mask,
                    Targets {
                        colors: vec![frame.color],
                        depth: None,
                    },
                    &params,
                    vec![
                        (1, BindingResource::Texture(frame.surface)),
                        (2, BindingResource::Texture(object)),
                        (7, BindingResource::buffer(buffer)),
                        (8, BindingResource::Texture(cells)),
                    ],
                );
                self.device.destroy_buffer(buffer);
                run
            });
        self.device.destroy_texture(cells);
        result
    }

    /// Draws `draws` as an x-ray over `frame`, as [`IsoFrame::xray`](crate::IsoFrame::xray)
    /// does: where one of them is hidden behind a nearer surface of the frame by more than
    /// `xray.slack`, the pixel takes `xray.color` on the dither. Their visible pixels, and the
    /// frame's depth, stay. Call after the shading passes, on a frame the same `draws` were drawn
    /// into. The frame keeps the scratch frame they are drawn into for the next call.
    pub fn xray(
        &self,
        gpu: &IsoGpu,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        draws: &[Draw<'_>],
        xray: &XRay,
    ) -> Result<(), RhiError> {
        if draws.is_empty() {
            return Ok(());
        }
        let (w, h) = (frame.width, frame.height);
        let mut scratch = match frame.scratch.take() {
            Some(s) => *s,
            None => gpu.frame(w, h)?,
        };
        let drawn = gpu.draw(&mut scratch, proj, draws);
        let result = drawn.and_then(|_| {
            let mut params = Params::new(proj, w, h);
            params.vec4f(7, [0.0, 0.0, xray.slack, xray.density]);
            params.vec4u(9, [0, 0, u32::from_le_bytes(xray.color), 0]);
            self.run(
                "iso.gpu.layers.xray",
                &self.xray,
                Targets {
                    colors: vec![frame.color],
                    depth: None,
                },
                &params,
                vec![
                    (1, BindingResource::Texture(frame.surface)),
                    (9, BindingResource::Texture(scratch.surface)),
                ],
            )
        });
        frame.scratch = Some(Box::new(scratch));
        result
    }

    /// Reveal or cut on a layered frame: the top's surface and object and the under's surface
    /// copied aside, then the top written from the choice and the under texels that fell
    /// emptied.
    fn choose(
        &self,
        frame: &mut IsoGpuFrame,
        params: &mut Params,
        mode: u32,
        seen: &[u32],
    ) -> Result<(), RhiError> {
        let (w, h, range) = (frame.width, frame.height, frame.range);
        let Some(layered) = frame.layered.as_deref_mut() else {
            return Err(invalid("choosing between layers needs a layered frame"));
        };
        let Some(range) = range else {
            return Ok(());
        };
        let copies = layered.copies(&self.device, w, h)?;
        let layered = &*layered;
        let mut has = 0;
        if layered.under.is_some() {
            has |= HAS_UNDER;
        }
        if layered.ground.is_some() {
            has |= HAS_GROUND;
        }
        params.vec4u(3, [w, h, mode, has | HAS_OBJECTS]);
        params.vec4f(7, [range.lo, range.scale, 0.0, 0.0]);
        let region = TextureRegion::full(w, h);
        let (surface, object) = (frame.surface, layered.object);
        let (copy_surface, copy_object) = (copies.surface, copies.object);
        let under = layered.under.as_ref().zip(copies.under);
        self.device.submit_with("iso.gpu.layers.copy", |enc| {
            enc.copy_texture(surface, &region, copy_surface, &region);
            enc.copy_texture(object, &region, copy_object, &region);
            if let Some((u, copy)) = under {
                enc.copy_texture(u.surface, &region, copy, &region);
            }
        });
        let buffer = self.storage(seen)?;
        let resources = |buffer| {
            self.choose_resources(
                copy_surface,
                Some(copy_object),
                under.map(|(u, copy)| (u.color, copy, u.object)),
                layered.ground,
                buffer,
            )
        };
        let mut result = self.run(
            "iso.gpu.layers.top",
            &self.top,
            Targets {
                colors: vec![frame.color, frame.surface, object],
                depth: Some(frame.depth),
            },
            params,
            resources(buffer),
        );
        if let (Ok(()), Some((u, _))) = (&result, under) {
            result = self.run(
                "iso.gpu.layers.under",
                &self.under,
                Targets {
                    colors: vec![u.surface],
                    depth: Some(u.depth),
                },
                params,
                resources(buffer),
            );
        }
        self.device.destroy_buffer(buffer);
        result
    }

    /// The choosing passes' textures and buffer, stand-ins for what the frame does not keep.
    fn choose_resources(
        &self,
        top_surface: Texture,
        top_object: Option<Texture>,
        under: Option<(Texture, Texture, Texture)>,
        ground: Option<Texture>,
        seen: Buffer,
    ) -> Vec<(u32, BindingResource)> {
        let (uc, us, uo) =
            under.unwrap_or((self.dummy_color, self.dummy_surface, self.dummy_object));
        vec![
            (1, BindingResource::Texture(top_surface)),
            (
                2,
                BindingResource::Texture(top_object.unwrap_or(self.dummy_object)),
            ),
            (3, BindingResource::Texture(uc)),
            (4, BindingResource::Texture(us)),
            (5, BindingResource::Texture(uo)),
            (
                6,
                BindingResource::Texture(ground.unwrap_or(self.dummy_surface)),
            ),
            (7, BindingResource::buffer(seen)),
        ]
    }

    /// A storage buffer of `words`, at least one word long.
    fn storage(&self, words: &[u32]) -> Result<Buffer, RhiError> {
        let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        if bytes.is_empty() {
            bytes.resize(4, 0);
        }
        self.device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.layers.seen",
                bytes.len() as u64,
                BufferUsage::STORAGE,
            ),
            &bytes,
        )
    }

    /// Records one full-screen pass of `pass` into `targets`, keeping what is there.
    fn run(
        &self,
        label: &str,
        pass: &Pass,
        targets: Targets,
        params: &Params,
        resources: Vec<(u32, BindingResource)>,
    ) -> Result<(), RhiError> {
        let bytes = params.bytes();
        let uniform = self.device.create_buffer_init(
            &BufferDesc::new(label, bytes.len() as u64, BufferUsage::UNIFORM),
            &bytes,
        )?;
        let mut entries = vec![BindGroupEntry {
            binding: 0,
            resource: BindingResource::buffer(uniform),
        }];
        entries.extend(
            resources
                .into_iter()
                .map(|(binding, resource)| BindGroupEntry { binding, resource }),
        );
        let group = BindGroupDesc {
            label: label.into(),
            layout: pass.layout,
            entries,
        };
        self.device.submit_with(label, |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: label.into(),
                color: targets
                    .colors
                    .iter()
                    .map(|t| ColorAttachment::load(*t))
                    .collect(),
                depth: targets.depth.map(DepthAttachment::load),
                timestamps: None,
            });
            enc.set_pipeline(pass.pipeline);
            enc.bind_transient(0, &group);
            enc.draw(3, 1, 0, 0);
            enc.end_render_pass();
        });
        self.device.destroy_buffer(uniform);
        Ok(())
    }
}
