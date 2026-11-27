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

use euc_renderer::deferred::ready_pipeline;
use euc_renderer::{InsertionPoint, PassKind, RenderError, RenderGraph, TextureRead, View, ViewId};
use euc_rhi::{
    AddressMode, BindGroupDesc, BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc,
    BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, FilterMode, Format, PipelineDesc,
    PipelineHandle, SampleKind, Sampler, SamplerDesc, SamplerKind, ShaderLibrary, ShaderStages,
    StorageAccess, Texture, TextureDesc, TextureRegion, TextureUsage, TextureView, TextureViewDesc,
    ViewDimension,
};

use crate::captures::{mips_for, ScheduledFace, CAPTURE_FACES, MAX_CAPTURE_FACE};
use crate::gpu::{f32_bytes, layout};
use crate::shaders::{
    CAPTURE_COMMON_WGSL, CAPTURE_DOWNSAMPLE_WGSL, CAPTURE_FACE_WGSL, CAPTURE_PREFILTER_WGSL,
};
use crate::LIT_HDR;

/// The view id of a run-time capture's first face; face `f` renders as this id plus `f`.
pub const RUNTIME_CAPTURE_VIEW: ViewId = ViewId(0x4C52_4330);

/// GGX samples per texel of a prefiltered mip.
pub const PREFILTER_SAMPLES: u32 = 256;

/// The parameter records' stride: the GPU's largest uniform offset alignment.
const PARAM_STRIDE: u64 = 256;

/// Where a capture's prefiltered mips go: the pool, one storage view a mip over all its layers,
/// and the slot.
#[derive(Clone, Debug)]
pub(crate) struct SlotTarget {
    pub texture: Texture,
    pub mips: Vec<TextureView>,
    pub slot: u32,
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
    sampler: Sampler,
    params: Buffer,
    staging: Option<Staging>,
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
        let records = u64::from(CAPTURE_FACES + mips_for(MAX_CAPTURE_FACE));
        let params = device.create_buffer(&BufferDesc::new(
            "lighting.capture_update",
            records * PARAM_STRIDE,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        Ok(Self {
            face,
            down,
            prefilter,
            sampler,
            params,
            staging: None,
        })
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
        let prefilter = match &target {
            Some(t) if f.last => {
                for mip in 1..staging.mips {
                    let mut record = Vec::with_capacity(32);
                    for v in [
                        mip,
                        staging.mips,
                        CAPTURE_FACES * t.slot,
                        (size >> mip).max(1),
                    ] {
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
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "lighting.capture_prefilter".to_string(),
                        timestamps: None,
                    });
                    ctx.encoder.set_pipeline(pre_p.0);
                    for mip in 1..staging.mips.min(target.mips.len() as u32) {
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
                                    BindingResource::View(target.mips[mip as usize]),
                                ],
                            ),
                        );
                        ctx.encoder.dispatch(g, g, CAPTURE_FACES);
                    }
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        Ok(())
    }
}
