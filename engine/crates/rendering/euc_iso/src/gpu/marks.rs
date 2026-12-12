//! Marks written into baked rasters after the bake (ISO-25): baked shadow marks, decals, and the
//! light target seeded from the marks a composed frame carries.
//!
//! A shadow mark is bit 16 of a texel's fourth word ([`MARK`]), in a surface and in a ground
//! layer alike, so every pass that moves a texel moves its mark. Each pass here reads a copy of
//! the layer it writes and writes only the words it changes, through the target's write mask.

use euc_math::Vec2;
use euc_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, Device,
    Format, GraphicsPipelineDesc, PipelineHandle, RenderPassDesc, RhiError, ShaderLibrary,
    ShaderStages, Texture, TextureDesc, TextureRegion, TextureUsage,
};

use super::layered::built;
use super::passes::{sun_params, Params, RECEIVE_ALL, RECEIVE_GROUND, RECEIVE_PAINTS};
use super::{
    invalid, IsoGpu, IsoGpuFrame, IsoGpuSunView, COLOR_FORMAT, LIGHT_FORMAT, SURFACE_FORMAT,
};
use crate::bake::{Decal, DecalShape};
use crate::frame::{Draw, Texel};
use crate::passes::{caster_projection, ShadowReceivers};
use crate::projection::IsoProjection;
use crate::shade::Sun;

/// The marks' shader: `passes.wgsl` with `marks.wgsl` appended, whose entries share its
/// parameters and its sun test.
pub(crate) const MARKS_SHADER: &str =
    concat!(include_str!("passes.wgsl"), include_str!("marks.wgsl"));

/// The largest side of an image decal's texture.
const MAX_DECAL_SIDE: u32 = 8192;

/// How a layer's texels are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerKind {
    /// A surface target: depth bits, normal, paint code, drawn | flags << 8.
    Surface,
    /// A ground layer, as [`super::GroundPaints`] holds it: depth bits, RGBA8, code | flags <<
    /// 16, drawn.
    Ground,
}

impl LayerKind {
    fn word(self) -> u32 {
        match self {
            LayerKind::Surface => 0,
            LayerKind::Ground => 1,
        }
    }
}

/// One chunk's casters drawn from the sun, framed on their bounds as `shadows_with` frames them.
pub(crate) struct SunCasters {
    view: IsoGpuSunView,
    frame: IsoGpuFrame,
    /// [`Sun::slope_bias`] (ISO-40).
    slope_bias: f32,
}

impl SunCasters {
    /// `None` without casters, or for a sun at or below the horizon.
    pub(crate) fn draw(
        gpu: &IsoGpu,
        sun: &Sun,
        pixels_per_metre: f32,
        casters: &[Draw<'_>],
    ) -> Result<Option<Self>, RhiError> {
        let Some((projection, width, height)) = caster_projection(sun, pixels_per_metre, casters)
        else {
            return Ok(None);
        };
        let mut frame = gpu.frame(width, height)?;
        if let Err(e) = gpu.draw(&mut frame, &projection, casters) {
            gpu.destroy_frame(frame);
            return Err(e);
        }
        Ok(Some(Self {
            view: IsoGpuSunView {
                projection,
                width,
                height,
            },
            frame,
            slope_bias: sun.slope_bias,
        }))
    }

    pub(crate) fn destroy(self, gpu: &IsoGpu) {
        gpu.destroy_frame(self.frame);
    }
}

/// A decal ready to paint: its parameters and, for an image, the image on the device.
pub(crate) struct DecalUpload {
    /// The disc or image, the paint, and the image's placement, in the pass's parameter slots.
    misc: [f32; 4],
    edge: [u32; 3],
    ambient: [f32; 4],
    size: [u32; 2],
    /// The image, or a texel standing in for a disc's.
    image: Texture,
}

impl DecalUpload {
    /// `None` for a decal that paints nothing (an empty image, or no positive metres a texel).
    pub(crate) fn new(device: &Device, decal: &Decal) -> Result<Option<Self>, RhiError> {
        let mut misc = [decal.center.x, decal.center.y, 0.0, decal.max_height];
        let edge: [u32; 3];
        let mut ambient = [0.0; 4];
        let mut size = [1, 1];
        let texels: Vec<u8> = match &decal.shape {
            DecalShape::Disc { radius, paint } => {
                misc[2] = radius.abs();
                edge = [
                    u32::from_le_bytes(paint.color()),
                    u32::from(paint.code()),
                    0,
                ];
                vec![0; 4]
            }
            DecalShape::Image {
                image,
                metres_per_texel,
            } => {
                if metres_per_texel.is_nan() || *metres_per_texel <= 0.0 {
                    return Ok(None);
                }
                if image.width == 0 || image.height == 0 {
                    return Ok(None);
                }
                if image.width > MAX_DECAL_SIDE || image.height > MAX_DECAL_SIDE {
                    return Err(invalid(
                        "an image decal on the GPU is at most 8192 texels a side",
                    ));
                }
                let n = image.width as usize * image.height as usize * 4;
                if image.rgba.len() < n {
                    return Err(invalid("an image decal holds fewer texels than its size"));
                }
                let corner: Vec2 = decal.center - decal.half_extent();
                edge = [0, u32::from(Texel::FLAT_PAINT), 1];
                ambient = [corner.x, corner.y, 1.0 / metres_per_texel, 0.0];
                size = [image.width, image.height];
                image.rgba[..n].to_vec()
            }
        };
        let [w, h] = size;
        let image = device.create_texture(&TextureDesc::d2(
            "iso.gpu.marks.decal_image",
            w,
            h,
            Format::R32Uint,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        if let Err(e) = device.write_texture(image, &TextureRegion::full(w, h), &texels, None) {
            device.destroy_texture(image);
            return Err(e);
        }
        Ok(Some(Self {
            misc,
            edge,
            ambient,
            size,
            image,
        }))
    }

    pub(crate) fn destroy(self, device: &Device) {
        device.destroy_texture(self.image);
    }
}

/// The mark, decal and seed pipelines, built the first time a cache needs one.
pub(crate) struct MarkPipes {
    device: Device,
    mark: PipelineHandle,
    mark_layout: BindGroupLayout,
    decal: PipelineHandle,
    decal_ground: PipelineHandle,
    decal_layout: BindGroupLayout,
    seed: PipelineHandle,
    seed_layout: BindGroupLayout,
}

impl MarkPipes {
    pub(crate) fn new(device: &Device) -> Result<Self, RhiError> {
        let layout = |label: &str, entries: &[(u32, BindingType)]| {
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(
                label,
                entries
                    .iter()
                    .map(|(b, ty)| BindGroupLayoutEntry::new(*b, ShaderStages::FRAGMENT, *ty))
                    .collect(),
            ))
        };
        use BindingType as B;
        let mark_layout = layout(
            "iso.gpu.marks.shadow",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (2, B::TEXTURE_2D_UINT),
                (5, B::STORAGE_READ),
            ],
        )?;
        let decal_layout = layout(
            "iso.gpu.marks.decal",
            &[
                (0, B::UniformBuffer),
                (1, B::TEXTURE_2D_UINT),
                (8, B::TEXTURE_2D_UINT),
            ],
        )?;
        let seed_layout = layout("iso.gpu.marks.seed", &[(1, B::TEXTURE_2D_UINT)])?;
        let library = ShaderLibrary::new();
        let pipe = |label: &str, entry: &str, layout, targets: Vec<ColorTarget>| {
            let mut desc = GraphicsPipelineDesc::new(label, library.stage(MARKS_SHADER, "vs"));
            desc.fragment = Some(library.stage(MARKS_SHADER, entry));
            desc.color_targets = targets;
            desc.layouts = vec![layout];
            built(device, desc, &library)
        };
        let masked = |format, mask| {
            let mut t = ColorTarget::new(format);
            t.write_mask = mask;
            t
        };
        Ok(Self {
            device: device.clone(),
            mark: pipe(
                "iso.gpu.marks.shadow",
                "fs_mark",
                mark_layout,
                vec![masked(SURFACE_FORMAT, 0b1000)],
            )?,
            mark_layout,
            decal: pipe(
                "iso.gpu.marks.decal",
                "fs_decal",
                decal_layout,
                vec![
                    ColorTarget::new(COLOR_FORMAT),
                    masked(SURFACE_FORMAT, 0b1100),
                ],
            )?,
            decal_ground: pipe(
                "iso.gpu.marks.decal_ground",
                "fs_decal_ground",
                decal_layout,
                vec![masked(SURFACE_FORMAT, 0b0110)],
            )?,
            decal_layout,
            seed: pipe(
                "iso.gpu.marks.seed",
                "fs_seed",
                seed_layout,
                vec![masked(LIGHT_FORMAT, 0b0001)],
            )?,
            seed_layout,
        })
    }

    /// A copy of `target` (a `w` by `h` [`SURFACE_FORMAT`] layer) the pass can read.
    fn copy(&self, target: Texture, w: u32, h: u32) -> Result<Texture, RhiError> {
        let copy = self.device.create_texture(&TextureDesc::d2(
            "iso.gpu.marks.copy",
            w,
            h,
            SURFACE_FORMAT,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let region = TextureRegion::full(w, h);
        self.device.submit_with("iso.gpu.marks.copy", |enc| {
            enc.copy_texture(target, &region, copy, &region);
        });
        Ok(copy)
    }

    /// One full-screen pass of `pipeline` into `targets`, keeping what is there.
    fn run(
        &self,
        label: &str,
        pipeline: PipelineHandle,
        layout: BindGroupLayout,
        targets: &[Texture],
        entries: Vec<(u32, BindingResource)>,
    ) {
        let group = BindGroupDesc {
            label: label.into(),
            layout,
            entries: entries
                .into_iter()
                .map(|(binding, resource)| BindGroupEntry { binding, resource })
                .collect(),
        };
        self.device.submit_with(label, |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: label.into(),
                color: targets.iter().map(|t| ColorAttachment::load(*t)).collect(),
                depth: None,
                timestamps: None,
            });
            enc.set_pipeline(pipeline);
            enc.bind_transient(0, &group);
            enc.draw(3, 1, 0, 0);
            enc.end_render_pass();
        });
    }

    /// Marks the shadows `sun` casts on the receivers of a `w` by `h` layer `target` drawn with
    /// `proj`, clearing every other texel's mark: `mark_shadows` with a pass that does not keep.
    /// Without a sun view nothing is blocked, so every mark clears.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn mark(
        &self,
        target: Texture,
        kind: LayerKind,
        w: u32,
        h: u32,
        proj: &IsoProjection,
        sun: Option<&SunCasters>,
        receivers: &ShadowReceivers,
    ) -> Result<(), RhiError> {
        let mut params = Params::new(&proj.basis(), w, h);
        let (mode, codes): (u32, &[u16]) = match receivers {
            ShadowReceivers::All => (RECEIVE_ALL, &[]),
            ShadowReceivers::Ground => (RECEIVE_GROUND, &[]),
            ShadowReceivers::Paints(codes) => (RECEIVE_PAINTS, codes),
        };
        let count = u32::try_from(codes.len()).unwrap_or(u32::MAX);
        params.vec4u(11, [mode, 0, count, 0]);
        params.vec4u(10, [0, 0, 0, kind.word()]);
        if let Some(s) = sun {
            sun_params(&mut params, &s.view, s.slope_bias);
        }
        let mut words: Vec<u32> = codes.iter().map(|c| u32::from(*c)).collect();
        if words.is_empty() {
            words.push(0);
        }
        let codes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let bytes = params.bytes();
        let device = &self.device;
        let copy = self.copy(target, w, h)?;
        let made = device
            .create_buffer_init(
                &BufferDesc::new(
                    "iso.gpu.marks.shadow",
                    bytes.len() as u64,
                    BufferUsage::UNIFORM,
                ),
                &bytes,
            )
            .and_then(|uniform| {
                match device.create_buffer_init(
                    &BufferDesc::new(
                        "iso.gpu.marks.receivers",
                        codes.len() as u64,
                        BufferUsage::STORAGE,
                    ),
                    &codes,
                ) {
                    Ok(r) => Ok((uniform, r)),
                    Err(e) => {
                        device.destroy_buffer(uniform);
                        Err(e)
                    }
                }
            });
        let (uniform, receivers) = match made {
            Ok(v) => v,
            Err(e) => {
                device.destroy_texture(copy);
                return Err(e);
            }
        };
        let sun_surface = sun.map_or(copy, |s| s.frame.surface());
        self.run(
            "iso.gpu.marks.shadow",
            self.mark,
            self.mark_layout,
            &[target],
            vec![
                (0, BindingResource::buffer(uniform)),
                (1, BindingResource::Texture(copy)),
                (2, BindingResource::Texture(sun_surface)),
                (5, BindingResource::buffer(receivers)),
            ],
        );
        device.destroy_buffer(uniform);
        device.destroy_buffer(receivers);
        device.destroy_texture(copy);
        Ok(())
    }

    /// Paints `decal` into a `w` by `h` layer drawn with `proj`, inside `rect` (its pixels, as
    /// [`crate::bake::decal_rect`] gives them): a surface layer with its `color` target, or a
    /// ground layer alone.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decal(
        &self,
        color: Option<Texture>,
        target: Texture,
        kind: LayerKind,
        w: u32,
        h: u32,
        proj: &IsoProjection,
        rect: [i32; 4],
        decal: &DecalUpload,
    ) -> Result<(), RhiError> {
        let mut params = Params::new(&proj.basis(), w, h);
        params.vec4i(8, rect);
        params.vec4f(9, decal.misc);
        params.vec4u(
            10,
            [decal.edge[0], decal.edge[1], decal.edge[2], kind.word()],
        );
        params.vec4f(12, decal.ambient);
        params.vec4u(13, [decal.size[0], decal.size[1], 0, 0]);
        let bytes = params.bytes();
        let device = &self.device;
        let copy = self.copy(target, w, h)?;
        let uniform = match device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.marks.decal",
                bytes.len() as u64,
                BufferUsage::UNIFORM,
            ),
            &bytes,
        ) {
            Ok(u) => u,
            Err(e) => {
                device.destroy_texture(copy);
                return Err(e);
            }
        };
        let resources = vec![
            (0, BindingResource::buffer(uniform)),
            (1, BindingResource::Texture(copy)),
            (8, BindingResource::Texture(decal.image)),
        ];
        match (kind, color) {
            (LayerKind::Surface, Some(c)) => self.run(
                "iso.gpu.marks.decal",
                self.decal,
                self.decal_layout,
                &[c, target],
                resources,
            ),
            _ => self.run(
                "iso.gpu.marks.decal_ground",
                self.decal_ground,
                self.decal_layout,
                &[target],
                resources,
            ),
        }
        device.destroy_buffer(uniform);
        device.destroy_texture(copy);
        Ok(())
    }

    /// Writes the shadow flag of `light` (a `w` by `h` light target) from the marks of `surface`.
    pub(crate) fn seed(&self, surface: Texture, light: Texture) {
        self.run(
            "iso.gpu.marks.seed",
            self.seed,
            self.seed_layout,
            &[light],
            vec![(1, BindingResource::Texture(surface))],
        );
    }
}
