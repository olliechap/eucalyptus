//! Run-time reflection captures on the GPU (LGT-24).
//!
//! The lighting feature adds each scheduled face of a run-time capture to the frame as a
//! capture view ([`RUNTIME_CAPTURE_VIEW`] plus the face, through
//! `RenderFeature::extra_views`), seen from the capture's position as `bake_probes` sees its
//! cubes. After the view's lit HDR is done, [`CaptureUpdate::add_pass`] writes it into one face
//! of a staging cube (`capture_face`, turned into the GPU's cube convention); after the sixth,
//! it box-filters the staging cube's pyramid (`capture_downsample`), copies mip 0 into the
//! capture's slot of the pool and prefilters every other mip into it (`capture_prefilter`,
//! GGX by filtered importance sampling). The staging cube holds a capture until all six faces
//! are in, so a slot never holds a half-updated capture.
//!
//! When the pool is BC6H (LGT-32), the prefilter writes into an encode source instead, and
//! `capture_encode` encodes every mip (mip 0 from the staging cube) to BC6H blocks into a
//! buffer copied into the slot: as the texture cook's `bc6h_encode_block` does (mode 11 or a
//! two-region mode, LGT-34) while `r.gi.capture_bc6h_two_region` is on, else as its
//! `bc6h_encode_block_mode11` does (LGT-32). Each is its own pipeline, made when first needed.
//!
//! A baked capture with light terms (LGT-31) is relit into its slot by
//! [`CaptureUpdate::add_relight_pass`]: its terms go up into a terms texture, and
//! `capture_relight` sums them, times the light's weights, into the slot's halves or into the
//! encode source, which `capture_encode` then encodes into a BC6H slot as above.
//!
//! Every compute pass here is timed under its own name through the lighting timer
//! (`lighting.capture_face`, `_downsample`, `_prefilter`, `_encode`, `_relight`), for the
//! bench rows (LGT-31).

use euc_renderer::deferred::create_pipeline;
use euc_renderer::{InsertionPoint, PassKind, RenderError, RenderGraph, TextureRead, View, ViewId};
use euc_rhi::{
    AddressMode, BindGroupDesc, BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc,
    BufferTextureLayout, BufferUsage, CommandEncoder, ComputePassDesc, ComputePipelineDesc, Device,
    FilterMode, Format, PipelineDesc, PipelineHandle, SampleKind, Sampler, SamplerDesc,
    SamplerKind, ShaderLibrary, ShaderStages, StorageAccess, Texture, TextureDesc, TextureRegion,
    TextureUsage, TextureView, TextureViewDesc, ViewDimension,
};

use crate::captures::{
    mips_for, ReflectionCapture, ScheduledFace, CAPTURE_FACES, FIXED_TERMS, MAX_CAPTURE_FACE,
    MAX_SUN_KEYS,
};
use crate::gpu::{f32_bytes, layout};
use crate::shaders::{
    capture_encode_wgsl, CAPTURE_COMMON_WGSL, CAPTURE_DOWNSAMPLE_WGSL, CAPTURE_FACE_WGSL,
    CAPTURE_NUDGE_WITHIN, CAPTURE_PREFILTER_WGSL, CAPTURE_RELIGHT_WGSL,
};
use crate::timing::GpuTimer;
use crate::LIT_HDR;

/// The view id of a run-time capture's first face; face `f` renders as this id plus `f`.
pub const RUNTIME_CAPTURE_VIEW: ViewId = ViewId(0x4C52_4330);

/// GGX samples per texel of a prefiltered mip.
pub const PREFILTER_SAMPLES: u32 = 256;

/// The parameter records' stride: the GPU's largest uniform offset alignment.
const PARAM_STRIDE: u64 = 256;

/// Most light terms a relit capture has (LGT-31): the weights record holds 16.
const MAX_TERMS: usize = FIXED_TERMS + MAX_SUN_KEYS;

/// How a slot of the pool is written.
#[derive(Clone, Debug)]
pub(crate) enum SlotWrite {
    /// A pool of halves (LGT-24): one storage view a mip over all its layers.
    Halves(Vec<TextureView>),
    /// A BC6H pool (LGT-32): blocks encoded on the GPU and copied in, with the two-region
    /// modes or mode 11 only (`r.gi.capture_bc6h_two_region`, LGT-34).
    Bc6h { two_region: bool },
}

/// Where a capture's prefiltered mips go: the pool, how it is written, and the slot.
#[derive(Clone, Debug)]
pub(crate) struct SlotTarget {
    pub texture: Texture,
    pub write: SlotWrite,
    pub slot: u32,
}

/// Where mip `mip`'s blocks of a capture `face` texels across sit in the block buffer: its
/// offset in blocks, its row stride in blocks (256-byte rows, as buffer-to-texture copies
/// need), and its blocks across a face. Every mip is six faces of rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlockMip {
    pub offset: u32,
    pub stride: u32,
    pub across: u32,
}

/// The block buffer's layout for `mips` mips of a capture `face` texels across (faces of
/// `layers` layers), and its size in blocks.
pub(crate) fn block_layout(face: u32, mips: u32, layers: u32) -> (Vec<BlockMip>, u32) {
    let mut offset = 0;
    let out = (0..mips)
        .map(|mip| {
            let across = ((face >> mip).max(4)).div_ceil(4);
            let stride = across.div_ceil(16) * 16;
            let m = BlockMip {
                offset,
                stride,
                across,
            };
            offset += stride * across * layers;
            m
        })
        .collect();
    (out, offset)
}

/// The encode source and block buffer of a BC6H pool's captures `face` texels across.
#[derive(Clone, Debug)]
struct EncodeTargets {
    face: u32,
    source: Texture,
    levels: Vec<TextureView>,
    blocks: Buffer,
    layout: Vec<BlockMip>,
}

/// The staging cube: `face` texels across, `mips` mips, six layers; a cube view of every mip
/// and a 2D-array view of each.
#[derive(Clone, Debug)]
struct Staging {
    texture: Texture,
    face: u32,
    mips: u32,
    cube: TextureView,
    levels: Vec<TextureView>,
}

/// The light terms of the capture being relit (LGT-31): `terms` × six layers of `face` texels
/// across, every mip, in `format`; one view over all of it.
#[derive(Clone, Debug)]
struct TermsTexture {
    texture: Texture,
    view: TextureView,
    face: u32,
    terms: u32,
    format: Format,
}

/// The pipelines, the staging cube and the parameter buffer of run-time captures, made the
/// first time a run-time capture renders or a capture is relit.
pub(crate) struct CaptureUpdate {
    face: (PipelineHandle, BindGroupLayout),
    down: (PipelineHandle, BindGroupLayout),
    prefilter: (PipelineHandle, BindGroupLayout),
    /// `capture_encode`, mode 11 only and with the two-region modes (LGT-34), each made when a
    /// capture first goes into a BC6H pool with it.
    encode: [Option<(PipelineHandle, BindGroupLayout)>; 2],
    /// `capture_relight` (LGT-31), made when a capture is first relit.
    relight: Option<(PipelineHandle, BindGroupLayout)>,
    terms: Option<TermsTexture>,
    sampler: Sampler,
    params: Buffer,
    staging: Option<Staging>,
    targets: Option<EncodeTargets>,
    timer: GpuTimer,
}

/// A storage view of one mip of a 2D-array texture, every layer.
pub(crate) fn mip_views(
    device: &Device,
    texture: Texture,
    mips: u32,
) -> Result<Vec<TextureView>, RenderError> {
    (0..mips)
        .map(|mip| {
            Ok(device.create_texture_view(
                texture,
                &TextureViewDesc {
                    dimension: Some(ViewDimension::D2Array),
                    base_mip: mip,
                    mip_count: Some(1),
                    ..TextureViewDesc::default()
                },
            )?)
        })
        .collect()
}

impl CaptureUpdate {
    pub(crate) fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        timer: GpuTimer,
    ) -> Result<Self, RenderError> {
        let c = ShaderStages::COMPUTE;
        let storage = BindingType::StorageTexture {
            format: Format::Rgba16Float,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D2Array,
        };
        let pipeline = |label: &str,
                        part: &str,
                        entry: &str,
                        entries: &[(ShaderStages, BindingType)]|
         -> Result<(PipelineHandle, BindGroupLayout), RenderError> {
            let group = layout(device, label, entries)?;
            let source = format!("{CAPTURE_COMMON_WGSL}{part}");
            let handle = create_pipeline(
                device,
                shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: label.into(),
                    shader: shaders.stage(&source, entry),
                    layouts: vec![group],
                    push_constant_bytes: 0,
                }),
            )?;
            Ok((handle, group))
        };
        let face = pipeline(
            "lighting.capture_face",
            CAPTURE_FACE_WGSL,
            "capture_face",
            &[
                (c, BindingType::UniformBuffer),
                (c, BindingType::TEXTURE_2D_UNFILTERED),
                (c, storage),
            ],
        )?;
        let down = pipeline(
            "lighting.capture_downsample",
            CAPTURE_DOWNSAMPLE_WGSL,
            "capture_downsample",
            &[
                (
                    c,
                    BindingType::SampledTexture {
                        sample: SampleKind::Float { filterable: false },
                        dimension: ViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                (c, storage),
            ],
        )?;
        let prefilter = pipeline(
            "lighting.capture_prefilter",
            CAPTURE_PREFILTER_WGSL,
            "capture_prefilter",
            &[
                (c, BindingType::UniformBuffer),
                (
                    c,
                    BindingType::SampledTexture {
                        sample: SampleKind::Float { filterable: true },
                        dimension: ViewDimension::Cube,
                        multisampled: false,
                    },
                ),
                (c, BindingType::Sampler(SamplerKind::Filtering)),
                (c, storage),
            ],
        )?;
        let sampler = device.create_sampler(&SamplerDesc {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            address: AddressMode::ClampToEdge,
            ..SamplerDesc::linear("lighting.capture_prefilter")
        })?;
        // The faces' records, the prefilter's a mip, the encode's a mip, then the relight's
        // weights and its record a mip (LGT-31).
        let records = u64::from(CAPTURE_FACES + 3 * mips_for(MAX_CAPTURE_FACE) + 1);
        let params = device.create_buffer(&BufferDesc::new(
            "lighting.capture_update",
            records * PARAM_STRIDE,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        Ok(Self {
            face,
            down,
            prefilter,
            encode: [None, None],
            relight: None,
            terms: None,
            sampler,
            params,
            staging: None,
            targets: None,
            timer,
        })
    }

    /// The encode pipeline and the encode source and block buffer for captures `face` texels
    /// across, made or remade.
    fn encode_targets(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        face: u32,
        two_region: bool,
    ) -> Result<((PipelineHandle, BindGroupLayout), EncodeTargets), RenderError> {
        let variant = &mut self.encode[usize::from(two_region)];
        if variant.is_none() {
            *variant = Some(encode_pipeline(
                device,
                shaders,
                two_region,
                CAPTURE_NUDGE_WITHIN,
            )?);
        }
        let encode = variant.expect("made above");
        if let Some(t) = &self.targets
            && t.face == face
        {
            return Ok((encode, t.clone()));
        }
        if let Some(old) = self.targets.take() {
            for v in old.levels {
                device.destroy_texture_view(v);
            }
            device.destroy_texture(old.source);
            device.destroy_buffer(old.blocks);
        }
        let mips = mips_for(face);
        let source = device.create_texture(
            &TextureDesc::d2(
                "lighting.capture_encode_source",
                face,
                face,
                Format::Rgba16Float,
                TextureUsage::SAMPLED | TextureUsage::STORAGE,
            )
            .with_mips(mips as u16)
            .with_layers(CAPTURE_FACES as u16),
        )?;
        let levels = mip_views(device, source, mips)?;
        let (layout, total) = block_layout(face, mips, CAPTURE_FACES);
        let blocks = device.create_buffer(&BufferDesc::new(
            "lighting.capture_blocks",
            u64::from(total) * 16,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))?;
        let targets = EncodeTargets {
            face,
            source,
            levels,
            blocks,
            layout,
        };
        self.targets = Some(targets.clone());
        Ok((encode, targets))
    }

    /// The staging cube for captures `face` texels across, made or remade.
    fn staging(&mut self, device: &Device, face: u32) -> Result<Staging, RenderError> {
        let mips = mips_for(face);
        if let Some(s) = &self.staging
            && s.face == face
        {
            return Ok(s.clone());
        }
        if let Some(old) = self.staging.take() {
            for v in old.levels.into_iter().chain([old.cube]) {
                device.destroy_texture_view(v);
            }
            device.destroy_texture(old.texture);
        }
        let texture = device.create_texture(
            &TextureDesc::d2(
                "lighting.capture_staging",
                face,
                face,
                Format::Rgba16Float,
                TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
            )
            .with_mips(mips as u16)
            .with_layers(CAPTURE_FACES as u16),
        )?;
        let cube = device.create_texture_view(
            texture,
            &TextureViewDesc {
                dimension: Some(ViewDimension::Cube),
                layer_count: Some(CAPTURE_FACES),
                ..TextureViewDesc::default()
            },
        )?;
        let levels = mip_views(device, texture, mips)?;
        let staging = Staging {
            texture,
            face,
            mips,
            cube,
            levels,
        };
        self.staging = Some(staging.clone());
        Ok(staging)
    }

    /// Adds `view`'s pass, which writes face `f.face` of its lit HDR into the staging cube and,
    /// after the last face, prefilters the cube into `target`. `view` is the face's capture
    /// view, `face_size` texels square.
    pub(crate) fn add_pass(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        view: &View,
        f: &ScheduledFace,
        target: Option<SlotTarget>,
    ) -> Result<(), RenderError> {
        let size = f.desc.face_size;
        let staging = self.staging(device, size)?;
        // The face's record: the world-to-camera rows, then the face and its size.
        let rows = [
            view.rotation.rotate(euc_math::Vec3::X),
            view.rotation.rotate(euc_math::Vec3::Y),
            view.rotation.rotate(euc_math::Vec3::Z),
        ];
        let mut record = f32_bytes(
            &rows
                .iter()
                .flat_map(|r| [r.x, r.y, r.z, 0.0])
                .collect::<Vec<_>>(),
        );
        for v in [f.face, size, 0, 0] {
            record.extend_from_slice(&v.to_le_bytes());
        }
        let face_offset = u64::from(f.face) * PARAM_STRIDE;
        device.write_buffer(self.params, face_offset, &record)?;
        let target = target.filter(|_| f.last);
        // A BC6H pool: the prefilter writes the encode source, and the encode reads it.
        let encode = match target.as_ref().map(|t| &t.write) {
            Some(&SlotWrite::Bc6h { two_region }) => {
                let (pipeline, targets) = self.encode_targets(device, shaders, size, two_region)?;
                write_encode_records(device, self.params, &targets)?;
                Some((pipeline, targets))
            }
            _ => None,
        };
        let prefilter = match &target {
            Some(t) => {
                let first_layer = if encode.is_some() {
                    0
                } else {
                    CAPTURE_FACES * t.slot
                };
                for mip in 1..staging.mips {
                    let mut record = Vec::with_capacity(32);
                    for v in [mip, staging.mips, first_layer, (size >> mip).max(1)] {
                        record.extend_from_slice(&v.to_le_bytes());
                    }
                    record.extend(f32_bytes(&[
                        size as f32,
                        PREFILTER_SAMPLES as f32,
                        0.0,
                        0.0,
                    ]));
                    let offset = u64::from(CAPTURE_FACES + mip) * PARAM_STRIDE;
                    device.write_buffer(self.params, offset, &record)?;
                }
                Some(t.clone())
            }
            _ => None,
        };
        let (face_p, down_p, pre_p) = (self.face, self.down, self.prefilter);
        let (params, sampler, timer) = (self.params, self.sampler, self.timer.clone());
        graph.add_pass(
            "lighting.capture_face",
            InsertionPoint::PostOpaque,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                let src = pass
                    .texture(LIT_HDR)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                Box::new(move |ctx| {
                    let Some(src) = src.and_then(|t| ctx.texture(t)) else {
                        return;
                    };
                    let groups = size.div_ceil(8);
                    let uniform = |offset: u64, size: u64| BindingResource::Buffer {
                        buffer: params,
                        offset,
                        size: Some(size),
                    };
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: ctx.pass_name().to_string(),
                        timestamps: timer.pass("lighting.capture_face"),
                    });
                    ctx.encoder.set_pipeline(face_p.0);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "lighting.capture_face",
                            face_p.1,
                            vec![
                                uniform(face_offset, 64),
                                BindingResource::Texture(src),
                                BindingResource::View(staging.levels[0]),
                            ],
                        ),
                    );
                    ctx.encoder.dispatch(groups, groups, 1);
                    ctx.encoder.end_compute_pass();
                    let Some(target) = prefilter else {
                        return;
                    };
                    // The staging cube's box pyramid.
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "lighting.capture_downsample".to_string(),
                        timestamps: timer.pass("lighting.capture_downsample"),
                    });
                    ctx.encoder.set_pipeline(down_p.0);
                    for mip in 1..staging.mips {
                        let g = (size >> mip).max(1).div_ceil(8);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "lighting.capture_downsample",
                                down_p.1,
                                vec![
                                    BindingResource::View(staging.levels[mip as usize - 1]),
                                    BindingResource::View(staging.levels[mip as usize]),
                                ],
                            ),
                        );
                        ctx.encoder.dispatch(g, g, CAPTURE_FACES);
                    }
                    ctx.encoder.end_compute_pass();
                    let dst_mips = match (&target.write, &encode) {
                        (SlotWrite::Halves(mips), _) => {
                            // Mip 0 is the radiance itself.
                            let src_region = TextureRegion {
                                extent: [size, size, CAPTURE_FACES],
                                ..TextureRegion::full(size, size)
                            };
                            let dst_region = TextureRegion {
                                origin: [0, 0, CAPTURE_FACES * target.slot],
                                ..src_region
                            };
                            ctx.encoder.copy_texture(
                                staging.texture,
                                &src_region,
                                target.texture,
                                &dst_region,
                            );
                            mips.clone()
                        }
                        (SlotWrite::Bc6h { .. }, Some((_, t))) => t.levels.clone(),
                        (SlotWrite::Bc6h { .. }, None) => return,
                    };
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "lighting.capture_prefilter".to_string(),
                        timestamps: timer.pass("lighting.capture_prefilter"),
                    });
                    ctx.encoder.set_pipeline(pre_p.0);
                    for mip in 1..staging.mips.min(dst_mips.len() as u32) {
                        let g = (size >> mip).max(1).div_ceil(8);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "lighting.capture_prefilter",
                                pre_p.1,
                                vec![
                                    uniform(u64::from(CAPTURE_FACES + mip) * PARAM_STRIDE, 32),
                                    BindingResource::View(staging.cube),
                                    BindingResource::Sampler(sampler),
                                    BindingResource::View(dst_mips[mip as usize]),
                                ],
                            ),
                        );
                        ctx.encoder.dispatch(g, g, CAPTURE_FACES);
                    }
                    ctx.encoder.end_compute_pass();
                    let Some((enc_p, t)) = &encode else {
                        return;
                    };
                    // Every mip to BC6H blocks: mip 0 from the staging cube, the others from
                    // the encode source; then into the slot's six layers.
                    record_encode(
                        ctx.encoder,
                        *enc_p,
                        t,
                        params,
                        staging.levels[0],
                        (target.texture, target.slot),
                        size,
                        &timer,
                    );
                })
            },
        );
        Ok(())
    }

    /// The terms texture for `terms` terms of captures `face` texels across in `format`, made
    /// or remade.
    fn terms_texture(
        &mut self,
        device: &Device,
        face: u32,
        terms: u32,
        format: Format,
    ) -> Result<TermsTexture, RenderError> {
        if let Some(t) = &self.terms
            && t.face == face
            && t.terms == terms
            && t.format == format
        {
            return Ok(t.clone());
        }
        if let Some(old) = self.terms.take() {
            device.destroy_texture_view(old.view);
            device.destroy_texture(old.texture);
        }
        let texture = device.create_texture(
            &TextureDesc::d2(
                "lighting.capture_terms",
                face,
                face,
                format,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )
            .with_mips(mips_for(face) as u16)
            .with_layers((CAPTURE_FACES * terms) as u16),
        )?;
        let view = device.create_texture_view(
            texture,
            &TextureViewDesc {
                dimension: Some(ViewDimension::D2Array),
                ..TextureViewDesc::default()
            },
        )?;
        let t = TermsTexture {
            texture,
            view,
            face,
            terms,
            format,
        };
        self.terms = Some(t.clone());
        Ok(t)
    }

    /// Adds `lighting.capture_relight` (LGT-31): `capture`'s light terms go up into the terms
    /// texture (BC6H blocks as they are when `blocks`, else halves), and every mip of
    /// `target`'s slot becomes their sum times `weights`
    /// ([`crate::captures::relight_texel`]): halves written straight into a pool of halves, or
    /// written into the encode source and encoded into a BC6H slot (LGT-32's encoder). At most
    /// one a frame: the terms texture holds one capture's terms.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_relight_pass(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        capture: &ReflectionCapture,
        weights: &[[f32; 3]],
        target: SlotTarget,
        blocks: bool,
    ) -> Result<(), RenderError> {
        let terms = capture
            .terms()
            .ok_or_else(|| RenderError::BadTexture("the capture has no light terms".into()))?;
        let count = terms.terms.len().min(MAX_TERMS) as u32;
        let face = capture.desc.face_size;
        let mips = mips_for(face);
        if self.relight.is_none() {
            self.relight = Some(relight_pipeline(device, shaders)?);
        }
        let relight = self.relight.expect("made above");
        let format = if blocks {
            Format::Bc6hRgbUfloat
        } else {
            Format::Rgba16Float
        };
        let tex = self.terms_texture(device, face, count, format)?;
        for (k, t) in terms.terms.iter().take(MAX_TERMS).enumerate() {
            for mip in 0..mips {
                let size = (face >> mip).max(1);
                let region = TextureRegion {
                    mip,
                    origin: [0, 0, CAPTURE_FACES * k as u32],
                    extent: [size, size, CAPTURE_FACES],
                    ..TextureRegion::full(size, size)
                };
                match t.bc6h(mip).filter(|_| blocks) {
                    Some(bytes) => device.write_texture(tex.texture, &region, bytes, None)?,
                    None => device.write_texture(tex.texture, &region, &t.rgba16f(mip), None)?,
                }
            }
        }
        let mut w = vec![0.0f32; MAX_TERMS * 4];
        for (k, c) in weights.iter().take(MAX_TERMS).enumerate() {
            w[4 * k..4 * k + 3].copy_from_slice(c);
        }
        device.write_buffer(self.params, relight_weights_record(), &f32_bytes(&w))?;
        let encode = match &target.write {
            &SlotWrite::Bc6h { two_region } => {
                let (pipeline, targets) = self.encode_targets(device, shaders, face, two_region)?;
                write_encode_records(device, self.params, &targets)?;
                Some((pipeline, targets))
            }
            SlotWrite::Halves(_) => None,
        };
        let first_layer = if encode.is_some() {
            0
        } else {
            CAPTURE_FACES * target.slot
        };
        for mip in 0..mips {
            let record: Vec<u8> = [(face >> mip).max(1), count, first_layer, mip]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            device.write_buffer(self.params, relight_mip_record(mip), &record)?;
        }
        let dst: Vec<TextureView> = match (&target.write, &encode) {
            (SlotWrite::Halves(views), _) => views.clone(),
            (SlotWrite::Bc6h { .. }, Some((_, t))) => t.levels.clone(),
            (SlotWrite::Bc6h { .. }, None) => return Ok(()),
        };
        let (params, timer) = (self.params, self.timer.clone());
        graph.add_pass(
            "lighting.capture_relight",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                Box::new(move |ctx| {
                    let uniform = |offset: u64, size: u64| BindingResource::Buffer {
                        buffer: params,
                        offset,
                        size: Some(size),
                    };
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: ctx.pass_name().to_string(),
                        timestamps: timer.pass("lighting.capture_relight"),
                    });
                    ctx.encoder.set_pipeline(relight.0);
                    for mip in 0..mips.min(dst.len() as u32) {
                        let g = (face >> mip).max(1).div_ceil(8);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "lighting.capture_relight",
                                relight.1,
                                vec![
                                    uniform(relight_weights_record(), (MAX_TERMS * 16) as u64),
                                    uniform(relight_mip_record(mip), 16),
                                    BindingResource::View(tex.view),
                                    BindingResource::View(dst[mip as usize]),
                                ],
                            ),
                        );
                        ctx.encoder.dispatch(g, g, CAPTURE_FACES);
                    }
                    ctx.encoder.end_compute_pass();
                    if let Some((enc_p, t)) = &encode {
                        record_encode(
                            ctx.encoder,
                            *enc_p,
                            t,
                            params,
                            t.levels[0],
                            (target.texture, target.slot),
                            face,
                            &timer,
                        );
                    }
                })
            },
        );
        Ok(())
    }
}

/// The offset of mip `mip`'s encode record in the parameter buffer.
fn encode_record(mip: u32) -> u64 {
    u64::from(CAPTURE_FACES + mips_for(MAX_CAPTURE_FACE) + mip) * PARAM_STRIDE
}

/// The offset of the relight's weights in the parameter buffer (LGT-31).
fn relight_weights_record() -> u64 {
    u64::from(CAPTURE_FACES + 2 * mips_for(MAX_CAPTURE_FACE)) * PARAM_STRIDE
}

/// The offset of mip `mip`'s relight record in the parameter buffer (LGT-31).
fn relight_mip_record(mip: u32) -> u64 {
    u64::from(CAPTURE_FACES + 2 * mips_for(MAX_CAPTURE_FACE) + 1 + mip) * PARAM_STRIDE
}

/// Writes each mip's encode record for `targets`' layout.
fn write_encode_records(
    device: &Device,
    params: Buffer,
    targets: &EncodeTargets,
) -> Result<(), RenderError> {
    for (mip, m) in targets.layout.iter().enumerate() {
        let mut record = Vec::with_capacity(16);
        for v in [m.across, m.stride, m.offset, m.across] {
            record.extend_from_slice(&v.to_le_bytes());
        }
        device.write_buffer(params, encode_record(mip as u32), &record)?;
    }
    Ok(())
}

/// Records `capture_encode` over every mip of a capture `size` texels across (mip 0 from
/// `mip0`, the others from the encode source) into the block buffer, then one copy a mip into
/// the six layers of `slot` of `texture` (LGT-32).
#[allow(clippy::too_many_arguments)]
fn record_encode(
    encoder: &mut CommandEncoder,
    enc_p: (PipelineHandle, BindGroupLayout),
    t: &EncodeTargets,
    params: Buffer,
    mip0: TextureView,
    (texture, slot): (Texture, u32),
    size: u32,
    timer: &GpuTimer,
) {
    encoder.begin_compute_pass(&ComputePassDesc {
        label: "lighting.capture_encode".to_string(),
        timestamps: timer.pass("lighting.capture_encode"),
    });
    encoder.set_pipeline(enc_p.0);
    for (mip, m) in t.layout.iter().enumerate() {
        let src = if mip == 0 { mip0 } else { t.levels[mip] };
        let g = m.across.div_ceil(8);
        encoder.bind_transient(
            0,
            &BindGroupDesc::sequential(
                "lighting.capture_encode",
                enc_p.1,
                vec![
                    BindingResource::Buffer {
                        buffer: params,
                        offset: encode_record(mip as u32),
                        size: Some(16),
                    },
                    BindingResource::View(src),
                    BindingResource::Buffer {
                        buffer: t.blocks,
                        offset: 0,
                        size: None,
                    },
                ],
            ),
        );
        encoder.dispatch(g, g, CAPTURE_FACES);
    }
    encoder.end_compute_pass();
    for (mip, m) in t.layout.iter().enumerate() {
        let texels = (size >> mip).max(4);
        encoder.copy_buffer_to_texture(
            t.blocks,
            &BufferTextureLayout {
                offset: u64::from(m.offset) * 16,
                bytes_per_row: m.stride * 16,
                rows_per_image: m.across,
            },
            texture,
            &TextureRegion {
                mip: mip as u32,
                origin: [0, 0, CAPTURE_FACES * slot],
                extent: [texels, texels, CAPTURE_FACES],
                ..TextureRegion::full(texels, texels)
            },
        );
    }
}

/// `lighting.capture_relight` (LGT-31): the weights and a mip's record, the terms texture (a
/// 2D array read by `textureLoad`) and the halves it writes.
fn relight_pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
) -> Result<(PipelineHandle, BindGroupLayout), RenderError> {
    let c = ShaderStages::COMPUTE;
    let group = layout(
        device,
        "lighting.capture_relight",
        &[
            (c, BindingType::UniformBuffer),
            (c, BindingType::UniformBuffer),
            (
                c,
                BindingType::SampledTexture {
                    sample: SampleKind::Float { filterable: false },
                    dimension: ViewDimension::D2Array,
                    multisampled: false,
                },
            ),
            (
                c,
                BindingType::StorageTexture {
                    format: Format::Rgba16Float,
                    access: StorageAccess::WriteOnly,
                    dimension: ViewDimension::D2Array,
                },
            ),
        ],
    )?;
    let source = format!("{CAPTURE_COMMON_WGSL}{CAPTURE_RELIGHT_WGSL}");
    let handle = create_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "lighting.capture_relight".into(),
            shader: shaders.stage(&source, "capture_relight"),
            layouts: vec![group],
            push_constant_bytes: 0,
        }),
    )?;
    Ok((handle, group))
}

/// `lighting.capture_encode` (LGT-32): a record, a half 2D-array texture read by `textureLoad`,
/// and the block buffer; with the two-region modes, `lighting.capture_encode_two_region`
/// (LGT-34), the same layout, nudging within `nudge_within` (run-time captures:
/// [`CAPTURE_NUDGE_WITHIN`]; any other ratio is a test's variant and says so in its label).
fn encode_pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
    two_region: bool,
    nudge_within: (u32, u32),
) -> Result<(PipelineHandle, BindGroupLayout), RenderError> {
    let c = ShaderStages::COMPUTE;
    let group = layout(
        device,
        "lighting.capture_encode",
        &[
            (c, BindingType::UniformBuffer),
            (
                c,
                BindingType::SampledTexture {
                    sample: SampleKind::Float { filterable: false },
                    dimension: ViewDimension::D2Array,
                    multisampled: false,
                },
            ),
            (c, BindingType::StorageBuffer { read_only: false }),
        ],
    )?;
    let handle = create_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: match (two_region, nudge_within == CAPTURE_NUDGE_WITHIN) {
                (false, _) => "lighting.capture_encode".into(),
                (true, true) => "lighting.capture_encode_two_region".into(),
                (true, false) => format!(
                    "lighting.capture_encode_two_region_{}_{}",
                    nudge_within.0, nudge_within.1
                ),
            },
            shader: shaders.stage(
                &capture_encode_wgsl(two_region, nudge_within),
                "capture_encode",
            ),
            layouts: vec![group],
            push_constant_bytes: 0,
        }),
    )?;
    Ok((handle, group))
}

/// Encodes `texels` (`width` × `height`, row-major, both multiples of 4) to BC6H blocks on the
/// GPU with the encoder run-time captures use (LGT-32), blocks row-major. The texels go up as
/// halves first, as a capture's prefiltered mips are; for the tests that hold it to the texture
/// cook's `bc6h_encode_block_runtime` (`two_region`, LGT-34, APIPE-40 review C6) or
/// `bc6h_encode_block_mode11`.
#[doc(hidden)]
pub fn gpu_bc6h_encode(
    device: &Device,
    shaders: &ShaderLibrary,
    width: u32,
    height: u32,
    texels: &[[f32; 3]],
    two_region: bool,
) -> Result<Vec<[u8; 16]>, RenderError> {
    gpu_bc6h_encode_nudging(
        device,
        shaders,
        width,
        height,
        texels,
        two_region,
        CAPTURE_NUDGE_WITHIN,
    )
}

/// [`gpu_bc6h_encode`] with the two-region search nudging every mode within `nudge_within` of
/// the best (1/1 or 5/4): 5/4 builds the cook's policy, held to `bc6h_encode_block`, which no
/// run-time capture uses yet (APIPE-40 review C6).
#[doc(hidden)]
pub fn gpu_bc6h_encode_nudging(
    device: &Device,
    shaders: &ShaderLibrary,
    width: u32,
    height: u32,
    texels: &[[f32; 3]],
    two_region: bool,
    nudge_within: (u32, u32),
) -> Result<Vec<[u8; 16]>, RenderError> {
    let bad = RenderError::BadTexture;
    if !width.is_multiple_of(4) || !height.is_multiple_of(4) || width == 0 || height == 0 {
        return Err(bad(format!("{width}x{height} is not whole blocks")));
    }
    if texels.len() != (width * height) as usize {
        return Err(bad(format!("{} texels for {width}x{height}", texels.len())));
    }
    let (pipeline, group) = encode_pipeline(device, shaders, two_region, nudge_within)?;
    let texture = device.create_texture(&TextureDesc::d2(
        "lighting.bc6h_encode_test",
        width,
        height,
        Format::Rgba16Float,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    ))?;
    let bytes: Vec<u8> = texels
        .iter()
        .flat_map(|t| [t[0], t[1], t[2], 1.0])
        .flat_map(|v| euc_rhi::f32_to_f16(v).to_le_bytes())
        .collect();
    device.write_texture(texture, &TextureRegion::full(width, height), &bytes, None)?;
    let view = device.create_texture_view(
        texture,
        &TextureViewDesc {
            dimension: Some(ViewDimension::D2Array),
            ..TextureViewDesc::default()
        },
    )?;
    let (across, down) = (width / 4, height / 4);
    let blocks = device.create_buffer(&BufferDesc::new(
        "lighting.bc6h_encode_test",
        u64::from(across * down) * 16,
        BufferUsage::STORAGE | BufferUsage::COPY_SRC,
    ))?;
    let params = device.create_buffer(&BufferDesc::new(
        "lighting.bc6h_encode_test",
        16,
        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
    ))?;
    let record: Vec<u8> = [across, across, 0, down]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    device.write_buffer(params, 0, &record)?;
    device.submit_with("lighting.bc6h_encode_test", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("lighting.bc6h_encode_test"));
        encoder.set_pipeline(pipeline);
        encoder.bind_transient(
            0,
            &BindGroupDesc::sequential(
                "lighting.bc6h_encode_test",
                group,
                vec![
                    BindingResource::Buffer {
                        buffer: params,
                        offset: 0,
                        size: Some(16),
                    },
                    BindingResource::View(view),
                    BindingResource::Buffer {
                        buffer: blocks,
                        offset: 0,
                        size: None,
                    },
                ],
            ),
        );
        encoder.dispatch(across.div_ceil(8), down.div_ceil(8), 1);
        encoder.end_compute_pass();
    });
    let out = device.read_buffer(blocks, 0, u64::from(across * down) * 16)?;
    device.destroy_buffer(blocks);
    device.destroy_buffer(params);
    device.destroy_texture_view(view);
    device.destroy_texture(texture);
    Ok(out.as_chunks::<16>().0.to_vec())
}

/// Reads slot `slot` of a BC6H pool back as blocks, every mip, faces in order (LGT-32).
pub(crate) fn read_bc6h_slot(
    device: &Device,
    texture: Texture,
    face: u32,
    mips: u32,
    slot: u32,
) -> Result<Vec<Vec<u8>>, RenderError> {
    let (layout, total) = block_layout(face, mips, CAPTURE_FACES);
    let buffer = device.create_buffer(&BufferDesc::new(
        "lighting.capture_read",
        u64::from(total) * 16,
        BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    ))?;
    device.submit_with("lighting.capture_read", |encoder| {
        for (mip, m) in layout.iter().enumerate() {
            let texels = (face >> mip).max(4);
            encoder.copy_texture_to_buffer(
                texture,
                &TextureRegion {
                    mip: mip as u32,
                    origin: [0, 0, CAPTURE_FACES * slot],
                    extent: [texels, texels, CAPTURE_FACES],
                    ..TextureRegion::full(texels, texels)
                },
                buffer,
                &BufferTextureLayout {
                    offset: u64::from(m.offset) * 16,
                    bytes_per_row: m.stride * 16,
                    rows_per_image: m.across,
                },
            );
        }
    });
    let bytes = device.read_buffer(buffer, 0, u64::from(total) * 16);
    device.destroy_buffer(buffer);
    let bytes = bytes?;
    Ok(layout
        .iter()
        .map(|m| {
            let mut level = Vec::with_capacity((m.across * m.across * CAPTURE_FACES * 16) as usize);
            for row in 0..m.across * CAPTURE_FACES {
                let start = ((m.offset + row * m.stride) * 16) as usize;
                level.extend_from_slice(&bytes[start..start + (m.across * 16) as usize]);
            }
            level
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::CAPTURE_ENCODE_WGSL;

    /// The two-region modes' tables as `CAPTURE_ENCODE_WGSL` must hold them (LGT-34), from
    /// `euc_asset_format`'s: each mode's code, precisions and first run and count of runs, the
    /// runs (field, first bit, count), the partitions and region 1's anchors.
    fn two_region_tables() -> String {
        use euc_asset_format::bc::{BC6H_ANCHORS, BC6H_MODES, BC6H_PARTITIONS};
        use std::fmt::Write as _;
        let modes = &BC6H_MODES[..10];
        let runs: Vec<u32> = modes
            .iter()
            .flat_map(|m| m.layout.iter())
            .map(|&(field, lo, len)| u32::from(field) | u32::from(lo) << 8 | u32::from(len) << 16)
            .collect();
        let mut out = format!("const ENC_MODES = array<vec4<u32>, {}>(\n", modes.len());
        let mut first = 0u32;
        for m in modes {
            let d = m.delta_bits;
            let _ = writeln!(
                out,
                "    vec4<u32>({:#x}u, {}u, {:#x}u, {:#x}u),",
                m.code | m.code_bits << 8,
                m.base_bits,
                d[0] | d[1] << 8 | d[2] << 16,
                u32::from(m.transformed) | first << 8 | (m.layout.len() as u32) << 16
            );
            first += m.layout.len() as u32;
        }
        let list = |out: &mut String, name: &str, values: &[u32], hex: bool| {
            let _ = writeln!(out, ");\nconst {name} = array<u32, {}>(", values.len());
            for row in values.chunks(8) {
                let cells: Vec<String> = row
                    .iter()
                    .map(|v| {
                        if hex {
                            format!("{v:#x}u")
                        } else {
                            format!("{v}u")
                        }
                    })
                    .collect();
                let _ = writeln!(out, "    {},", cells.join(", "));
            }
        };
        list(&mut out, "ENC_RUNS", &runs, true);
        let partitions: Vec<u32> = BC6H_PARTITIONS.iter().map(|&p| u32::from(p)).collect();
        list(&mut out, "ENC_PARTITIONS", &partitions, true);
        let anchors: Vec<u32> = BC6H_ANCHORS.iter().map(|&a| u32::from(a)).collect();
        list(&mut out, "ENC_ANCHORS", &anchors, false);
        out.push_str(");\n");
        out
    }

    #[test]
    fn capture_encode_tables_match_the_format() {
        let tables = two_region_tables();
        assert!(
            CAPTURE_ENCODE_WGSL.contains(&tables),
            "CAPTURE_ENCODE_WGSL's two-region tables differ from euc_asset_format's; they \
             should read:\n{tables}"
        );
    }

    #[test]
    fn block_rows_are_256_bytes_and_mips_follow_each_other() {
        let (layout, total) = block_layout(128, mips_for(128), CAPTURE_FACES);
        assert_eq!(layout.len(), 6);
        assert_eq!(
            layout[0],
            BlockMip {
                offset: 0,
                stride: 32,
                across: 32
            }
        );
        // 8 blocks across still take a 256-byte row.
        assert_eq!(layout[2].across, 8);
        assert_eq!(layout[2].stride, 16);
        assert_eq!(layout[5].across, 1);
        for w in layout.windows(2) {
            assert_eq!(w[1].offset, w[0].offset + w[0].stride * w[0].across * 6);
            assert_eq!(u64::from(w[1].offset) * 16 % 256, 0);
        }
        let last = layout[5];
        assert_eq!(total, last.offset + last.stride * last.across * 6);
    }
}
