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
//! `capture_encode` encodes every mip (mip 0 from the staging cube) to BC6H blocks, mode 11,
//! as the texture cook's `bc6h_encode_block_mode11` does, into a buffer copied into the slot.
//! The cook's `bc6h_encode_block` also writes two-region modes (LGT-33); the GPU stays on
//! mode 11, and every reader decodes both.

use euc_renderer::deferred::ready_pipeline;
use euc_renderer::{InsertionPoint, PassKind, RenderError, RenderGraph, TextureRead, View, ViewId};
use euc_rhi::{
    AddressMode, BindGroupDesc, BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc,
    BufferTextureLayout, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, FilterMode,
    Format, PipelineDesc, PipelineHandle, SampleKind, Sampler, SamplerDesc, SamplerKind,
    ShaderLibrary, ShaderStages, StorageAccess, Texture, TextureDesc, TextureRegion, TextureUsage,
    TextureView, TextureViewDesc, ViewDimension,
};

use crate::captures::{mips_for, ScheduledFace, CAPTURE_FACES, MAX_CAPTURE_FACE};
use crate::gpu::{f32_bytes, layout};
use crate::shaders::{
    CAPTURE_COMMON_WGSL, CAPTURE_DOWNSAMPLE_WGSL, CAPTURE_ENCODE_WGSL, CAPTURE_FACE_WGSL,
    CAPTURE_PREFILTER_WGSL,
};
use crate::LIT_HDR;

/// The view id of a run-time capture's first face; face `f` renders as this id plus `f`.
pub const RUNTIME_CAPTURE_VIEW: ViewId = ViewId(0x4C52_4330);

/// GGX samples per texel of a prefiltered mip.
pub const PREFILTER_SAMPLES: u32 = 256;

/// The parameter records' stride: the GPU's largest uniform offset alignment.
const PARAM_STRIDE: u64 = 256;

/// How a slot of the pool is written.
#[derive(Clone, Debug)]
pub(crate) enum SlotWrite {
    /// A pool of halves (LGT-24): one storage view a mip over all its layers.
    Halves(Vec<TextureView>),
    /// A BC6H pool (LGT-32): blocks encoded on the GPU and copied in.
    Bc6h,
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

/// The pipelines, the staging cube and the parameter buffer of run-time captures, made the
/// first time a run-time capture renders.
pub(crate) struct CaptureUpdate {
    face: (PipelineHandle, BindGroupLayout),
    down: (PipelineHandle, BindGroupLayout),
    prefilter: (PipelineHandle, BindGroupLayout),
    /// `capture_encode`, made when a capture first goes into a BC6H pool.
    encode: Option<(PipelineHandle, BindGroupLayout)>,
    sampler: Sampler,
    params: Buffer,
    staging: Option<Staging>,
    targets: Option<EncodeTargets>,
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
    pub(crate) fn new(device: &Device, shaders: &ShaderLibrary) -> Result<Self, RenderError> {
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
            let handle = ready_pipeline(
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
        // The faces' records, the prefilter's a mip, and the encode's a mip.
        let records = u64::from(CAPTURE_FACES + 2 * mips_for(MAX_CAPTURE_FACE));
        let params = device.create_buffer(&BufferDesc::new(
            "lighting.capture_update",
            records * PARAM_STRIDE,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        Ok(Self {
            face,
            down,
            prefilter,
            encode: None,
            sampler,
            params,
            staging: None,
            targets: None,
        })
    }

    /// The encode pipeline and the encode source and block buffer for captures `face` texels
    /// across, made or remade.
    fn encode_targets(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        face: u32,
    ) -> Result<((PipelineHandle, BindGroupLayout), EncodeTargets), RenderError> {
        if self.encode.is_none() {
            self.encode = Some(encode_pipeline(device, shaders)?);
        }
        let encode = self.encode.expect("made above");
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
            Some(SlotWrite::Bc6h) => {
                let (pipeline, targets) = self.encode_targets(device, shaders, size)?;
                for (mip, m) in targets.layout.iter().enumerate() {
                    let mut record = Vec::with_capacity(16);
                    for v in [m.across, m.stride, m.offset, m.across] {
                        record.extend_from_slice(&v.to_le_bytes());
                    }
                    let offset = encode_record(mip as u32);
                    device.write_buffer(self.params, offset, &record)?;
                }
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
        let (params, sampler) = (self.params, self.sampler);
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
                        timestamps: None,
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
                    let Some(target) = prefilter else {
                        ctx.encoder.end_compute_pass();
                        return;
                    };
                    // The staging cube's box pyramid.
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
                        (SlotWrite::Bc6h, Some((_, t))) => t.levels.clone(),
                        (SlotWrite::Bc6h, None) => return,
                    };
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "lighting.capture_prefilter".to_string(),
                        timestamps: None,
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
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "lighting.capture_encode".to_string(),
                        timestamps: None,
                    });
                    ctx.encoder.set_pipeline(enc_p.0);
                    for (mip, m) in t.layout.iter().enumerate() {
                        let src = if mip == 0 {
                            staging.levels[0]
                        } else {
                            t.levels[mip]
                        };
                        let g = m.across.div_ceil(8);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "lighting.capture_encode",
                                enc_p.1,
                                vec![
                                    uniform(encode_record(mip as u32), 16),
                                    BindingResource::View(src),
                                    BindingResource::Buffer {
                                        buffer: t.blocks,
                                        offset: 0,
                                        size: None,
                                    },
                                ],
                            ),
                        );
                        ctx.encoder.dispatch(g, g, CAPTURE_FACES);
                    }
                    ctx.encoder.end_compute_pass();
                    for (mip, m) in t.layout.iter().enumerate() {
                        let texels = (size >> mip).max(4);
                        ctx.encoder.copy_buffer_to_texture(
                            t.blocks,
                            &BufferTextureLayout {
                                offset: u64::from(m.offset) * 16,
                                bytes_per_row: m.stride * 16,
                                rows_per_image: m.across,
                            },
                            target.texture,
                            &TextureRegion {
                                mip: mip as u32,
                                origin: [0, 0, CAPTURE_FACES * target.slot],
                                extent: [texels, texels, CAPTURE_FACES],
                                ..TextureRegion::full(texels, texels)
                            },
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

/// `lighting.capture_encode` (LGT-32): a record, a half 2D-array texture read by `textureLoad`,
/// and the block buffer.
fn encode_pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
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
    let handle = ready_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "lighting.capture_encode".into(),
            shader: shaders.stage(CAPTURE_ENCODE_WGSL, "capture_encode"),
            layouts: vec![group],
            push_constant_bytes: 0,
        }),
    )?;
    Ok((handle, group))
}

/// Encodes `texels` (`width` × `height`, row-major, both multiples of 4) to BC6H blocks on the
/// GPU with the encoder run-time captures use (LGT-32), blocks row-major. The texels go up as
/// halves first, as a capture's prefiltered mips are; for the tests that hold it to the texture
/// cook's `bc6h_encode_block_mode11`.
#[doc(hidden)]
pub fn gpu_bc6h_encode(
    device: &Device,
    shaders: &ShaderLibrary,
    width: u32,
    height: u32,
    texels: &[[f32; 3]],
) -> Result<Vec<[u8; 16]>, RenderError> {
    let bad = RenderError::BadTexture;
    if !width.is_multiple_of(4) || !height.is_multiple_of(4) || width == 0 || height == 0 {
        return Err(bad(format!("{width}x{height} is not whole blocks")));
    }
    if texels.len() != (width * height) as usize {
        return Err(bad(format!("{} texels for {width}x{height}", texels.len())));
    }
    let (pipeline, group) = encode_pipeline(device, shaders)?;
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
