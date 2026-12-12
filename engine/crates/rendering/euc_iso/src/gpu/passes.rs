//! The shading passes on the GPU (ISO-07d): shadows from a sun-view depth frame, ambient
//! occlusion, ramps with the world-fixed Bayer dither, and depth-edge outlines and rims, as
//! full-screen fragment passes over an [`IsoGpuFrame`]'s surface target.
//!
//! The CPU passes ([`IsoFrame::shadows`](crate::IsoFrame::shadows),
//! [`ambient_occlusion`](crate::IsoFrame::ambient_occlusion),
//! [`shade`](crate::IsoFrame::shade) and [`edges`](crate::IsoFrame::edges)) are the reference:
//! each pass here follows the same rules from the same parameters, and the tests compare the two
//! pixel by pixel. Run them in the CPU's order: [`IsoGpuPasses::shadows`] and
//! [`IsoGpuPasses::ambient_occlusion`] into an [`IsoGpuLight`], then [`IsoGpuPasses::shade`],
//! then [`IsoGpuPasses::edges`].

use euc_math::Vec3;
use euc_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, Device,
    Format, GraphicsPipelineDesc, PipelineDesc, PipelineHandle, PipelineStatus, RenderPassDesc,
    RhiError, ShaderLibrary, ShaderStages, Texture, TextureDesc, TextureRegion, TextureUsage,
};

use super::{invalid, IsoGpu, IsoGpuFrame, COLOR_FORMAT};
use crate::frame::{Draw, Rgba8};
use crate::gpu::gpu_instances;
use crate::light::{IsoLights, SceneGrade};
use crate::passes::{
    caster_projection, sun_projection, ContactMark, EdgeMode, EdgeStyle, ShadowPass,
    ShadowReceivers,
};
use crate::projection::{IsoBasis, IsoProjection, MIN_PITCH};
use crate::shade::{IsoShading, Palette, Sun, MAX_RAMP_STEPS};

/// The passes' shader: one vertex entry (`vs`, a full-screen triangle) and the fragment entries
/// `fs_shadow`, `fs_ao`, `fs_shade` and `fs_edges`.
pub const PASSES_SHADER: &str = include_str!("passes.wgsl");

/// The light target's format: red 1 where the sun is blocked, green the occlusion byte.
pub const LIGHT_FORMAT: Format = Format::Rg8Unorm;

const PARAM_WORDS: usize = 92;
/// Per ramp: the step count, the steps, then its grain (ISO-13): 1 when it has one, the cell's
/// two sides and the strength as `f32` bits, and the noise key's low and high words; then its
/// finish (ISO-26): its own dither amount as `f32` bits or [`NO_DITHER`], and its lowest step;
/// then (ISO-32) flags ([`GLOSS`], [`BOUNCE`]), the gloss level as `f32` bits and its colour, and
/// the bounce's floor and growth as `f32` bits.
const RAMP_WORDS: usize = 1 + MAX_RAMP_STEPS + 6 + 2 + 5;
const GLOSS: u32 = 1;
const BOUNCE: u32 = 2;
/// A ramp without a dither amount of its own (ISO-26).
const NO_DITHER: u32 = u32::MAX;
/// Per point light (ISO-13): the position, the radius, the inner share and the colour.
const LIGHT_WORDS: usize = 8;
/// Per contact mark (ISO-31): the base, the half extents and the tint.
const CONTACT_WORDS: usize = 8;
pub(super) const RECEIVE_ALL: u32 = 0;
pub(super) const RECEIVE_GROUND: u32 = 1;
pub(super) const RECEIVE_PAINTS: u32 = 2;
const FLAG_DITHER: u32 = 1;
/// `EdgeStyle::skip_ground` in the edge pass's flags (ISO-33).
const EDGE_SKIP_GROUND: u32 = 1;

/// A dither amount as `fs_shade` reads it: what [`crate::dither_threshold`] would do with it,
/// in 0 to 1 (0 rounds, 1 is the full step).
fn gpu_dither_amount(amount: f32) -> f32 {
    if amount.is_finite() {
        amount.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// What the shadow and occlusion passes leave for [`IsoGpuPasses::shade`]: per pixel the
/// [`Texel::shadowed`](crate::Texel::shadowed) flag and the
/// [`Texel::occlusion`](crate::Texel::occlusion) byte. A new one is all lit and open.
pub struct IsoGpuLight {
    width: u32,
    height: u32,
    texture: Texture,
    /// The contact marks shading reads (ISO-31).
    contacts: Vec<ContactMark>,
}

impl IsoGpuLight {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The target ([`LIGHT_FORMAT`]), sampleable.
    pub fn texture(&self) -> Texture {
        self.texture
    }

    /// Lays contact marks for [`IsoGpuPasses::shade`] to darken, as
    /// [`IsoFrame::contact_marks`](crate::IsoFrame::contact_marks) does (ISO-31): each call
    /// replaces the marks. A new light target has none.
    pub fn set_contact_marks(&mut self, marks: &[ContactMark]) {
        self.contacts = marks.to_vec();
    }

    /// The contact marks shading reads.
    pub fn contact_marks(&self) -> &[ContactMark] {
        &self.contacts
    }
}

/// The view the shadow pass drew the casters from: what [`sun_projection`] framed, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoGpuSunView {
    pub projection: IsoProjection,
    pub width: u32,
    pub height: u32,
}

struct Pass {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
}

/// The four shading passes' pipelines, on one device.
pub struct IsoGpuPasses {
    device: Device,
    shadow: Pass,
    /// Shadows on chosen receivers, replacing or keeping marks (ISO-13, from ISO-15).
    shadow_with: Pass,
    ao: Pass,
    shade: Pass,
    edges: Pass,
    /// Edges that tint the colour they find (ISO-33).
    edges_tint: Pass,
    /// Darkness and pools of light (ISO-13, from ISO-14).
    lights: Pass,
}

impl IsoGpuPasses {
    /// Builds the pipelines on `device`.
    pub fn new(device: &Device) -> Result<Self, RhiError> {
        use BindingType as B;
        let library = ShaderLibrary::new();
        let mut light = ColorTarget::new(LIGHT_FORMAT);
        light.write_mask = 0b01;
        let shadow = pass(
            device,
            &library,
            "shadow",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (2, B::TEXTURE_2D_UINT),
            ],
            light,
        )?;
        let shadow_with = pass(
            device,
            &library,
            "shadow_with",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (2, B::TEXTURE_2D_UINT),
                (5, B::STORAGE_READ),
            ],
            light,
        )?;
        light.write_mask = 0b10;
        let ao = pass(
            device,
            &library,
            "ao",
            &[(0, B::UniformBuffer), (1, B::TEXTURE_2D_UINT)],
            light,
        )?;
        let shade = pass(
            device,
            &library,
            "shade",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (3, B::TEXTURE_2D_UNFILTERED),
                (4, B::STORAGE_READ),
                (7, B::TEXTURE_2D_UNFILTERED),
                (9, B::STORAGE_READ),
            ],
            ColorTarget::new(COLOR_FORMAT),
        )?;
        let edges = pass(
            device,
            &library,
            "edges",
            &[(0, B::UniformBuffer), (1, B::TEXTURE_2D_UINT)],
            ColorTarget::new(COLOR_FORMAT),
        )?;
        let edges_tint = pass(
            device,
            &library,
            "edges_tint",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (7, B::TEXTURE_2D_UNFILTERED),
            ],
            ColorTarget::new(COLOR_FORMAT),
        )?;
        let lights = pass(
            device,
            &library,
            "lights",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (6, B::STORAGE_READ),
                (7, B::TEXTURE_2D_UNFILTERED),
                (10, B::STORAGE_READ),
            ],
            ColorTarget::new(COLOR_FORMAT),
        )?;
        Ok(Self {
            device: device.clone(),
            shadow,
            shadow_with,
            ao,
            shade,
            edges,
            edges_tint,
            lights,
        })
    }

    /// A light target for `frame`, all lit and open.
    pub fn light(&self, frame: &IsoGpuFrame) -> Result<IsoGpuLight, RhiError> {
        let texture = self.device.create_texture(&TextureDesc::d2(
            "iso.gpu.light",
            frame.width(),
            frame.height(),
            LIGHT_FORMAT,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        ))?;
        self.device.submit_with("iso.gpu.light.clear", |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.light.clear".into(),
                color: vec![ColorAttachment::clear(texture, [0.0; 4])],
                depth: None,
                timestamps: None,
            });
            enc.end_render_pass();
        });
        Ok(IsoGpuLight {
            width: frame.width(),
            height: frame.height(),
            texture,
            contacts: Vec::new(),
        })
    }

    /// Frees a light target.
    pub fn destroy_light(&self, light: IsoGpuLight) {
        self.device.destroy_texture(light.texture);
    }

    /// Marks every drawn pixel of `frame` the sun cannot see as shadowed in `light`, as
    /// [`IsoFrame::shadows`](crate::IsoFrame::shadows) does: `casters` are drawn with `gpu`
    /// from the sun's view ([`sun_projection`] at `proj`'s pixels a metre) into a second
    /// frame, and a pixel is in shadow when that frame holds something nearer the sun than the
    /// pixel's world point by more than two sun texels.
    ///
    /// The CPU frames the frame's drawn points; this frames, without reading the frame back,
    /// the canvas between the lowest and highest depth the casters on it reach, which holds
    /// every drawn point when the receivers are among the casters. The sun view's origin is
    /// whole pixels either way, so its texels fall on the same world grid. Returns that view,
    /// or `None` (nothing shadowed) for a sun at or below the horizon or no caster on the
    /// canvas.
    pub fn shadows(
        &self,
        gpu: &IsoGpu,
        frame: &IsoGpuFrame,
        light: &mut IsoGpuLight,
        proj: &IsoProjection,
        sun: &Sun,
        casters: &[Draw<'_>],
    ) -> Result<Option<IsoGpuSunView>, RhiError> {
        check_light(frame, light)?;
        let basis = proj.basis();
        let (w, h) = (frame.width(), frame.height());
        let built = gpu_instances(&basis, casters, w, h);
        let lo = built
            .instances
            .iter()
            .map(|i| i.floor_depth())
            .fold(f32::INFINITY, f32::min);
        let hi = built
            .instances
            .iter()
            .map(|i| i.extra[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let view = (lo <= hi)
            .then(|| {
                sun_projection(
                    sun,
                    proj.pixels_per_metre,
                    canvas_volume(&basis, w, h, lo, hi),
                )
            })
            .flatten()
            .map(|(projection, width, height)| IsoGpuSunView {
                projection,
                width,
                height,
            });
        let mut params = Params::new(&basis, w, h);
        let mut sun_frame = None;
        if let Some(v) = view {
            let mut f = gpu.frame(v.width, v.height)?;
            if let Err(e) = gpu.draw(&mut f, &v.projection, casters) {
                gpu.destroy_frame(f);
                return Err(e);
            }
            sun_params(&mut params, &v, sun.slope_bias);
            sun_frame = Some(f);
        }
        let sun_surface = sun_frame.as_ref().map_or(frame.surface(), |f| f.surface());
        let result = self.run(
            "iso.gpu.shadow",
            &self.shadow,
            light.texture,
            &params,
            vec![
                (1, BindingResource::Texture(frame.surface())),
                (2, BindingResource::Texture(sun_surface)),
            ],
        );
        if let Some(f) = sun_frame {
            gpu.destroy_frame(f);
        }
        result.map(|()| view)
    }

    /// Sets every drawn pixel's occlusion in `light`, as
    /// [`IsoFrame::ambient_occlusion`](crate::IsoFrame::ambient_occlusion) does: the world
    /// points `radius` pixels away in eight directions that rise above the pixel's surface
    /// within `range` metres occlude it.
    pub fn ambient_occlusion(
        &self,
        frame: &IsoGpuFrame,
        light: &mut IsoGpuLight,
        proj: &IsoProjection,
        radius: u32,
        range: f32,
    ) -> Result<(), RhiError> {
        check_light(frame, light)?;
        let mut params = Params::new(&proj.basis(), frame.width(), frame.height());
        let r = i32::try_from(radius.max(1)).unwrap_or(i32::MAX);
        params.vec4i(8, [r, 0, 0, 0]);
        params.vec4f(9, [if range > 0.0 { range } else { 1.0 }, 0.0, 0.0, 0.0]);
        self.run(
            "iso.gpu.ao",
            &self.ao,
            light.texture,
            &params,
            vec![(1, BindingResource::Texture(frame.surface()))],
        )
    }

    /// Colours every ramp-painted pixel of `frame` from its normal, `sun` and `light`, as
    /// [`IsoFrame::shade`](crate::IsoFrame::shade) does: the light level picks a step of its
    /// ramp in `palette`, dithered by the 4×4 Bayer matrix indexed from `proj`'s floored
    /// origin when `shading.dither` is on. Flat pixels keep their colour, but in shadow under
    /// the sun's [`ShadowTint`](crate::ShadowTint) (ISO-30), which multiplies the colour drawn:
    /// run it once a frame. A ramp missing from `palette` shows magenta.
    pub fn shade(
        &self,
        frame: &mut IsoGpuFrame,
        light: &IsoGpuLight,
        proj: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
    ) -> Result<(), RhiError> {
        check_light(frame, light)?;
        let mut params = Params::new(&proj.basis(), frame.width(), frame.height());
        let count = u32::try_from(palette.ramps.len()).unwrap_or(u32::MAX);
        let flags = if shading.dither { FLAG_DITHER } else { 0 };
        params.vec4u(3, [frame.width(), frame.height(), count, flags]);
        let d = sun.direction.normalize_or_zero();
        params.vec4f(7, [d.x, d.y, d.z, sun.ambient.clamp(0.0, 1.0)]);
        let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
        params.vec4i(8, [1, origin[0], origin[1], 0]);
        params.vec4f(9, [0.0, 0.0, gpu_dither_amount(shading.dither_amount), 0.0]);
        if let Some(tint) = &sun.tint {
            params.vec4f(14, tint_slot(Some(tint.flat)));
            params.vec4f(15, tint_slot(tint.ramps));
            params.vec4f(22, tint_slot(tint.ground));
        }
        let marks = u32::try_from(light.contacts.len()).unwrap_or(u32::MAX);
        params.vec4u(16, [marks, 0, 0, 0]);
        let mut contact_words = Vec::with_capacity(light.contacts.len().max(1) * CONTACT_WORDS);
        for m in &light.contacts {
            let [r, g, b, _] = tint_slot(Some(m.tint));
            let (c, h) = (m.base, m.half);
            contact_words.extend([c.x, c.y, c.z, h.x, h.y, r, g, b].map(f32::to_bits));
        }
        if contact_words.is_empty() {
            contact_words.resize(CONTACT_WORDS, 0);
        }
        let contact_bytes: Vec<u8> = contact_words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut words = Vec::with_capacity(palette.ramps.len().max(1) * RAMP_WORDS);
        for ramp in &palette.ramps {
            let steps = ramp.steps();
            words.push(steps.len() as u32);
            words.extend(steps.iter().map(|c| u32::from_le_bytes(*c)));
            words.resize(words.len() + MAX_RAMP_STEPS - steps.len(), 0);
            match ramp.grain() {
                // As Grain::offset: a grain without a cell or strength moves nothing.
                Some(g) if g.cell.x > 0.0 && g.cell.y > 0.0 && g.strength != 0.0 => {
                    let key = g.noise_key();
                    words.extend([
                        1,
                        g.cell.x.to_bits(),
                        g.cell.y.to_bits(),
                        g.strength.to_bits(),
                        key as u32,
                        (key >> 32) as u32,
                    ]);
                }
                _ => words.extend([0; 6]),
            }
            words.push(
                ramp.dither()
                    .map_or(NO_DITHER, |a| gpu_dither_amount(a).to_bits()),
            );
            words.push(ramp.lowest_step() as u32);
            let gloss = ramp.gloss();
            let bounce = ramp.bounce();
            let flags = gloss.map_or(0, |_| GLOSS) | bounce.map_or(0, |_| BOUNCE);
            words.extend([
                flags,
                gloss.map_or(0, |g| g.above.to_bits()),
                gloss.map_or(0, |g| rgba(g.color)),
                bounce.map_or(0, |b| b.floor.to_bits()),
                bounce.map_or(0, |b| b.grow.to_bits()),
            ]);
        }
        if words.is_empty() {
            words.resize(RAMP_WORDS, 0);
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let ramps = self.device.create_buffer_init(
            &BufferDesc::new("iso.gpu.ramps", bytes.len() as u64, BufferUsage::STORAGE),
            &bytes,
        )?;
        let contacts = match self.device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.contacts",
                contact_bytes.len() as u64,
                BufferUsage::STORAGE,
            ),
            &contact_bytes,
        ) {
            Ok(b) => b,
            Err(e) => {
                self.device.destroy_buffer(ramps);
                return Err(e);
            }
        };
        // A tint or a contact mark reads the colour drawn from a copy (ISO-30, ISO-31);
        // without either the light target stands in, never read.
        let source = if sun.tint.is_some() || !light.contacts.is_empty() {
            match self.copy_color(frame, "iso.gpu.shade") {
                Ok(t) => Some(t),
                Err(e) => {
                    self.device.destroy_buffer(ramps);
                    self.device.destroy_buffer(contacts);
                    return Err(e);
                }
            }
        } else {
            None
        };
        let result = self.run(
            "iso.gpu.shade",
            &self.shade,
            frame.color(),
            &params,
            vec![
                (1, BindingResource::Texture(frame.surface())),
                (3, BindingResource::Texture(light.texture)),
                (4, BindingResource::buffer(ramps)),
                (7, BindingResource::Texture(source.unwrap_or(light.texture))),
                (9, BindingResource::buffer(contacts)),
            ],
        );
        self.device.destroy_buffer(ramps);
        self.device.destroy_buffer(contacts);
        if let Some(t) = source {
            self.device.destroy_texture(t);
        }
        result
    }

    /// A sampleable copy of `frame`'s colour, for the pass `label` that reads the colour it
    /// writes.
    fn copy_color(&self, frame: &IsoGpuFrame, label: &str) -> Result<Texture, RhiError> {
        let (w, h) = (frame.width(), frame.height());
        let source = self.device.create_texture(&TextureDesc::d2(
            format!("{label}.source"),
            w,
            h,
            COLOR_FORMAT,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let region = TextureRegion::full(w, h);
        let color = frame.color();
        self.device.submit_with(&format!("{label}.copy"), |enc| {
            enc.copy_texture(color, &region, source, &region);
        });
        Ok(source)
    }

    /// Outlines silhouettes and lights rims of `frame` where depth jumps by more than
    /// `style.threshold`, as [`IsoFrame::edges`](crate::IsoFrame::edges) does, when
    /// `shading.edge_outlines` is on; nothing otherwise. Run it after [`Self::shade`]. In
    /// [`EdgeMode::Tint`] (ISO-33) the pass reads the colour it tints from a copy.
    pub fn edges(
        &self,
        frame: &mut IsoGpuFrame,
        shading: &IsoShading,
        style: &EdgeStyle,
    ) -> Result<(), RhiError> {
        if !shading.edge_outlines {
            return Ok(());
        }
        let mut params = Params::sized(frame.width(), frame.height());
        let slope = if style.ground_slope.is_finite() {
            style.ground_slope
        } else {
            0.0
        };
        params.vec4f(9, [1.0, style.threshold, 0.0, slope]);
        let flags = if style.skip_ground {
            EDGE_SKIP_GROUND
        } else {
            0
        };
        params.vec4u(
            10,
            [
                rgba(style.outline),
                rgba(style.rim),
                flags,
                rgba(style.rim_toward),
            ],
        );
        if style.mode == EdgeMode::Replace {
            return self.run(
                "iso.gpu.edges",
                &self.edges,
                frame.color(),
                &params,
                vec![(1, BindingResource::Texture(frame.surface()))],
            );
        }
        params.vec4f(17, tint_slot(Some(style.outline_tint)));
        params.vec4f(18, tint_slot(Some(style.behind_tint)));
        params.vec4f(19, tint_slot(Some(style.rim_mix)));
        let source = self.copy_color(frame, "iso.gpu.edges_tint")?;
        let result = self.run(
            "iso.gpu.edges_tint",
            &self.edges_tint,
            frame.color(),
            &params,
            vec![
                (1, BindingResource::Texture(frame.surface())),
                (7, BindingResource::Texture(source)),
            ],
        );
        self.device.destroy_texture(source);
        result
    }

    /// Reads `light` back, row by row: each pixel's shadowed flag and occlusion byte, as
    /// [`Texel::shadowed`](crate::Texel::shadowed) and
    /// [`Texel::occlusion`](crate::Texel::occlusion) hold them. Blocks until the GPU is done.
    /// Marks shadows from `casters` on the texels `pass` names, as
    /// [`IsoFrame::shadows_with`](crate::IsoFrame::shadows_with) does on a frame of one layer
    /// (ISO-13, from ISO-15): the sun's view is framed on the casters' bounds, a receiver takes
    /// the sun test, and a texel that does not receive is cleared, or with
    /// [`ShadowPass::keep`] keeps its mark, as a receiver the sun reaches does. Returns the sun's
    /// view, `None` without casters or for a sun at or below the horizon.
    #[allow(clippy::too_many_arguments)]
    pub fn shadows_with(
        &self,
        gpu: &IsoGpu,
        frame: &IsoGpuFrame,
        light: &mut IsoGpuLight,
        proj: &IsoProjection,
        sun: &Sun,
        casters: &[Draw<'_>],
        pass: &ShadowPass,
    ) -> Result<Option<IsoGpuSunView>, RhiError> {
        check_light(frame, light)?;
        let basis = proj.basis();
        let view = caster_projection(sun, proj.pixels_per_metre, casters).map(
            |(projection, width, height)| IsoGpuSunView {
                projection,
                width,
                height,
            },
        );
        let mut params = Params::new(&basis, frame.width(), frame.height());
        let (mode, codes): (u32, &[u16]) = match &pass.receivers {
            ShadowReceivers::All => (RECEIVE_ALL, &[]),
            ShadowReceivers::Ground => (RECEIVE_GROUND, &[]),
            ShadowReceivers::Paints(codes) => (RECEIVE_PAINTS, codes),
        };
        let count = u32::try_from(codes.len()).unwrap_or(u32::MAX);
        params.vec4u(11, [mode, u32::from(pass.keep), count, 0]);
        let mut sun_frame = None;
        if let Some(v) = view {
            let mut f = gpu.frame(v.width, v.height)?;
            if let Err(e) = gpu.draw(&mut f, &v.projection, casters) {
                gpu.destroy_frame(f);
                return Err(e);
            }
            sun_params(&mut params, &v, sun.slope_bias);
            sun_frame = Some(f);
        }
        let mut words: Vec<u32> = codes.iter().map(|c| u32::from(*c)).collect();
        if words.is_empty() {
            words.push(0);
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let result = self
            .device
            .create_buffer_init(
                &BufferDesc::new(
                    "iso.gpu.receivers",
                    bytes.len() as u64,
                    BufferUsage::STORAGE,
                ),
                &bytes,
            )
            .and_then(|receivers| {
                let sun_surface = sun_frame.as_ref().map_or(frame.surface(), |f| f.surface());
                let run = self.run(
                    "iso.gpu.shadow_with",
                    &self.shadow_with,
                    light.texture,
                    &params,
                    vec![
                        (1, BindingResource::Texture(frame.surface())),
                        (2, BindingResource::Texture(sun_surface)),
                        (5, BindingResource::buffer(receivers)),
                    ],
                );
                self.device.destroy_buffer(receivers);
                run
            });
        if let Some(f) = sun_frame {
            gpu.destroy_frame(f);
        }
        result.map(|()| view)
    }

    /// Darkness and pools of light, as [`IsoFrame::light`](crate::IsoFrame::light) does
    /// (ISO-13, from ISO-14): each drawn pixel's colour times, per channel, the brightest of
    /// the ambient and every light at its strength, the bands dithered on the world-fixed Bayer
    /// matrix. Run it last, after shading and edges. Daylight changes nothing and runs nothing.
    pub fn light_pass(
        &self,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        lights: &IsoLights,
    ) -> Result<(), RhiError> {
        if lights.is_daylight() {
            return Ok(());
        }
        let (w, h) = (frame.width(), frame.height());
        let mut params = Params::new(&proj.basis(), w, h);
        let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
        params.vec4i(8, [1, origin[0], origin[1], 0]);
        let [r, g, b] = lights.ambient;
        params.vec4f(12, [r, g, b, 0.0]);
        let count = u32::try_from(lights.lights.len()).unwrap_or(u32::MAX);
        // The grade (ISO-35): as SceneGrade::channel, a factor that is not finite counts as 1
        // for mul and 0 for add.
        let mut kept: Vec<u32> = Vec::new();
        if let Some(g) = &lights.grade {
            let f = |v: f32, or: f32| if v.is_finite() { v } else { or };
            let [mr, mg, mb] = g.mul.map(|v| f(v, 1.0));
            let [ar, ag, ab] = g.add.map(|v| f(v, 0.0));
            params.vec4f(20, [mr, mg, mb, 1.0]);
            params.vec4f(21, [ar, ag, ab, 0.0]);
            kept.extend(g.keep.iter().map(|c| u32::from(*c)));
        }
        let kept_count = u32::try_from(kept.len()).unwrap_or(u32::MAX);
        if kept.is_empty() {
            kept.push(0);
        }
        params.vec4u(13, [count, u32::from(lights.bands), kept_count, 0]);
        let kept_bytes: Vec<u8> = kept.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut words = Vec::with_capacity(lights.lights.len().max(1) * LIGHT_WORDS);
        for l in &lights.lights {
            let [cr, cg, cb] = l.color;
            let p = l.position;
            words.extend([p.x, p.y, p.z, l.radius, l.inner, cr, cg, cb].map(f32::to_bits));
        }
        if words.is_empty() {
            words.resize(LIGHT_WORDS, 0);
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        // The pass reads the colour it multiplies from a copy.
        let source = self.copy_color(frame, "iso.gpu.lights")?;
        let color = frame.color();
        let result = self
            .device
            .create_buffer_init(
                &BufferDesc::new("iso.gpu.lights", bytes.len() as u64, BufferUsage::STORAGE),
                &bytes,
            )
            .and_then(|buffer| {
                let kept = match self.device.create_buffer_init(
                    &BufferDesc::new(
                        "iso.gpu.lights.kept",
                        kept_bytes.len() as u64,
                        BufferUsage::STORAGE,
                    ),
                    &kept_bytes,
                ) {
                    Ok(k) => k,
                    Err(e) => {
                        self.device.destroy_buffer(buffer);
                        return Err(e);
                    }
                };
                let run = self.run(
                    "iso.gpu.lights",
                    &self.lights,
                    color,
                    &params,
                    vec![
                        (1, BindingResource::Texture(frame.surface())),
                        (6, BindingResource::buffer(buffer)),
                        (7, BindingResource::Texture(source)),
                        (10, BindingResource::buffer(kept)),
                    ],
                );
                self.device.destroy_buffer(buffer);
                self.device.destroy_buffer(kept);
                run
            });
        self.device.destroy_texture(source);
        result
    }

    /// Grades `frame` by `grade` with no [`IsoLights`] (ISO-45), as
    /// [`IsoFrame::grade`](crate::IsoFrame::grade) does: the light pass under a white ambient
    /// with no pools, so each channel of every drawn pixel whose paint the grade does not keep
    /// becomes `c × mul + add`. Run it last, after shading and edges. An identity grade runs
    /// nothing.
    pub fn grade(&self, frame: &mut IsoGpuFrame, grade: &SceneGrade) -> Result<(), RhiError> {
        if grade.is_identity() {
            return Ok(());
        }
        // With no pools the pass reads no world point and no Bayer cell, so any view will do.
        let proj = IsoProjection::top_down(1.0);
        self.light_pass(
            frame,
            &proj,
            &IsoLights::default().with_grade(grade.clone()),
        )
    }

    pub fn read_light(&self, light: &IsoGpuLight) -> Result<Vec<(bool, u8)>, RhiError> {
        let bytes = self.device.read_texture(light.texture, 0, 0)?.bytes;
        let n = light.width as usize * light.height as usize;
        if bytes.len() != n * 2 {
            return Err(RhiError::Readback(format!(
                "iso light readback of {} bytes for {n} pixels",
                bytes.len()
            )));
        }
        Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[s, o]| (*s > 127, *o))
            .collect())
    }

    /// Records one full-screen pass of `pass` into `target`, keeping what is there.
    fn run(
        &self,
        label: &str,
        pass: &Pass,
        target: Texture,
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
                color: vec![ColorAttachment::load(target)],
                depth: None,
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

fn pass(
    device: &Device,
    library: &ShaderLibrary,
    name: &str,
    bindings: &[(u32, BindingType)],
    target: ColorTarget,
) -> Result<Pass, RhiError> {
    let label = format!("iso.gpu.{name}");
    let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
        label.clone(),
        bindings
            .iter()
            .map(|(b, ty)| BindGroupLayoutEntry::new(*b, ShaderStages::FRAGMENT, *ty))
            .collect(),
    ))?;
    let mut desc = GraphicsPipelineDesc::new(label.clone(), library.stage(PASSES_SHADER, "vs"));
    desc.fragment = Some(library.stage(PASSES_SHADER, &format!("fs_{name}")));
    desc.color_targets = vec![target];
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

/// The sun view's slots of the pass parameters, with the sun's slope-scaled bias (ISO-40).
pub(super) fn sun_params(params: &mut Params, v: &IsoGpuSunView, slope_bias: f32) {
    let sb = v.projection.basis();
    params.vec4f(4, [sb.cos_yaw, sb.sin_yaw, sb.cos_pitch, sb.sin_pitch]);
    // Two sun texels of slack, so a surface does not shadow itself.
    let bias = 2.0 / v.projection.pixels_per_metre;
    params.vec4f(5, [sb.pixels_per_metre, sb.origin.x, sb.origin.y, bias]);
    // As shadow_bias: a slope bias that is not above 0 adds nothing.
    let slope = if slope_bias > 0.0 { slope_bias } else { 0.0 };
    params.vec4u(6, [v.width, v.height, slope.to_bits(), 0]);
}

/// A tint's parameter slot (ISO-30): the factors, non-finite ones as 0 as `tinted` reads them,
/// then 1 when there is a tint.
fn tint_slot(tint: Option<[f32; 3]>) -> [f32; 4] {
    match tint {
        Some(m) => {
            let k = |v: f32| if v.is_finite() { v } else { 0.0 };
            [k(m[0]), k(m[1]), k(m[2]), 1.0]
        }
        None => [0.0; 4],
    }
}

fn check_light(frame: &IsoGpuFrame, light: &IsoGpuLight) -> Result<(), RhiError> {
    if (frame.width(), frame.height()) != (light.width, light.height) {
        return Err(invalid("an iso light target must match its frame's size"));
    }
    Ok(())
}

fn rgba(c: Rgba8) -> u32 {
    u32::from_le_bytes(c)
}

/// The eight corners of the canvas between depths `lo` and `hi`: every point drawn there lies
/// inside, since a pixel's world point is linear in its position and depth.
pub(super) fn canvas_volume(
    basis: &IsoBasis,
    w: u32,
    h: u32,
    lo: f32,
    hi: f32,
) -> impl Iterator<Item = Vec3> {
    let toward = basis.toward_camera();
    let (w, h) = (w as f32, h as f32);
    let corners = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]];
    let basis = *basis;
    corners.into_iter().flat_map(move |[x, y]| {
        let g = basis.screen_to_plane(euc_math::Vec2::new(x, y), 0.0);
        let g = Vec3::new(g.x, g.y, 0.0);
        let at = basis.depth(g);
        [lo, hi].map(move |d| g + toward * (d - at))
    })
}

/// The shader's uniforms (`Params` in `passes.wgsl`): twenty-two vec4s.
pub(super) struct Params {
    words: [u32; PARAM_WORDS],
}

impl Params {
    /// The view and canvas every pass reads.
    pub(super) fn new(basis: &IsoBasis, w: u32, h: u32) -> Self {
        // As IsoBasis::screen_to_plane clamps it.
        let sin_pitch = if basis.sin_pitch.abs() < MIN_PITCH {
            MIN_PITCH.copysign(basis.sin_pitch)
        } else {
            basis.sin_pitch
        };
        let toward = basis.toward_camera();
        let mut p = Self::sized(w, h);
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
        p
    }

    /// Only the canvas size, for a pass that reads no view.
    pub(super) fn sized(w: u32, h: u32) -> Self {
        let mut p = Self {
            words: [0; PARAM_WORDS],
        };
        p.vec4u(3, [w, h, 0, 0]);
        p
    }

    pub(super) fn vec4u(&mut self, slot: usize, v: [u32; 4]) {
        self.words[slot * 4..slot * 4 + 4].copy_from_slice(&v);
    }

    pub(super) fn vec4f(&mut self, slot: usize, v: [f32; 4]) {
        self.vec4u(slot, v.map(f32::to_bits));
    }

    pub(super) fn vec4i(&mut self, slot: usize, v: [i32; 4]) {
        self.vec4u(slot, v.map(|i| i as u32));
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        self.words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}

#[cfg(test)]
#[path = "passes_tests.rs"]
mod tests;
