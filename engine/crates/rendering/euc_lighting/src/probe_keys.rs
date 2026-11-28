//! Keyed probe volumes at run time (LGT-36): the pair of baked time keys the sun picks kept on
//! the GPU, and `lighting.probe_blend`, which writes their blend into the probe buffer every
//! reader samples.

use euc_math::Vec3;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::{InsertionPoint, PassKind, RenderError, RenderGraph};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc, BufferUsage,
    ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc, PipelineHandle, ShaderLibrary,
    ShaderStages,
};

use crate::gpu::layout;
use crate::probes::ProbeVolume;
use crate::settings::LightingSettings;
use crate::shaders::PROBE_BLEND_WGSL;
use crate::time_keys::{held_key_blend, KeyBlend};
use crate::timing::GpuTimer;

/// The pass that writes the blended probes.
pub(crate) const PROBE_BLEND_PASS: &str = "lighting.probe_blend";
/// Threads a workgroup of `lighting.probe_blend`: the largest volume's entries
/// (`MAX_PROBES × 9`) fit in one dispatch row.
const WORKGROUP: u32 = 256;

/// A probe volume baked at several time keys, as the handle holds it.
pub(crate) struct KeyedProbeSet {
    /// Unit directions toward the sun at each key's time.
    pub(crate) keys: Vec<Vec3>,
    pub(crate) volumes: Vec<ProbeVolume>,
    /// Changes each time a set is placed.
    pub(crate) generation: u64,
}

/// The keyed probes' GPU side.
#[derive(Default)]
pub(crate) struct ProbeKeys {
    generation: u64,
    /// The pair's keys' entries, at most two.
    resident: Vec<(usize, Buffer)>,
    /// The pair the sun picked last.
    held: Option<KeyBlend>,
    /// What the probe buffer holds, when it holds a blend of this set.
    blended: Option<KeyBlend>,
    /// The blend to write this frame and the entries a key holds.
    pending: Option<(KeyBlend, u32)>,
    gpu: Option<(PipelineHandle, BindGroupLayout, Buffer)>,
    pub(crate) uploads: u64,
    pub(crate) blends: u64,
}

impl ProbeKeys {
    fn free(&mut self, device: &Device) {
        for (_, b) in self.resident.drain(..) {
            device.destroy_buffer(b);
        }
        self.held = None;
        self.blended = None;
        self.pending = None;
    }

    /// The pair the probe buffer holds or will hold this frame.
    pub(crate) fn pair(&self) -> Option<KeyBlend> {
        self.pending.map(|(p, _)| p).or(self.blended)
    }

    /// The keys on the GPU.
    pub(crate) fn resident(&self) -> u32 {
        self.resident.len() as u32
    }

    /// In prepare, after the probe buffer's upload: picks `set`'s pair for a sun toward
    /// `to_sun` (`None` holds the last pair), keeps only its keys on the GPU, and schedules a
    /// blend when the pair changes or its weight moves by `r.gi.probe_blend_step`.
    /// `reuploaded`: the probe buffer was just written with key 0's entries.
    pub(crate) fn update(
        &mut self,
        device: &Device,
        set: Option<&KeyedProbeSet>,
        to_sun: Option<Vec3>,
        settings: &LightingSettings,
        reuploaded: bool,
    ) -> Result<(), RenderError> {
        let Some(set) = set else {
            self.free(device);
            return Ok(());
        };
        if set.generation != self.generation {
            self.free(device);
            self.generation = set.generation;
        }
        if reuploaded {
            self.blended = Some(KeyBlend::single(0));
        }
        let present = vec![true; set.keys.len()];
        let mut pair = held_key_blend(
            self.held.filter(|_| settings.time_key_blend),
            &set.keys,
            &present,
            to_sun.unwrap_or(Vec3::ZERO),
            settings.time_key_hysteresis_deg,
        )
        .unwrap_or(KeyBlend::single(0));
        if !settings.time_key_blend {
            pair = pair.nearest();
        }
        self.held = Some(pair);
        let wanted = pair.keys();
        let (keep, drop): (Vec<_>, Vec<_>) = self
            .resident
            .drain(..)
            .partition(|(k, _)| wanted.contains(k));
        for (_, b) in drop {
            device.destroy_buffer(b);
        }
        self.resident = keep;
        for k in wanted {
            if self.resident.iter().any(|(r, _)| *r == k) {
                continue;
            }
            let bytes: Vec<u8> = set.volumes[k]
                .gpu_coefficients()
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let buffer = device.create_buffer(&BufferDesc::new(
                &format!("lighting.probe_key{k}"),
                (bytes.len() as u64).max(16),
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            device.write_buffer(buffer, 0, &bytes)?;
            self.resident.push((k, buffer));
            self.uploads += 1;
        }
        let needed = match self.blended {
            None => true,
            Some(held) if held.reads() == pair.reads() && pair.reads().len() == 1 => false,
            Some(held) => {
                held.keys() != pair.keys()
                    || (held.weight - pair.weight).abs() >= settings.probe_blend_step
                    || ((pair.weight <= 0.0 || pair.weight >= 1.0) && held.weight != pair.weight)
            }
        };
        let entries = set.volumes[0].len() as u32 * crate::probes::SH_COEFFS as u32;
        self.pending = needed.then_some((pair, entries));
        Ok(())
    }

    /// Adds `lighting.probe_blend` when a blend is due: the pair's entries,
    /// `a·(1−w) + b·w`, into `probes` ([`crate::time_keys::blend_probe_entries`] is the twin).
    pub(crate) fn add_pass(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        probes: Buffer,
        timer: GpuTimer,
    ) -> Result<(), RenderError> {
        let Some((pair, entries)) = self.pending.take() else {
            return Ok(());
        };
        let key = |k: usize| self.resident.iter().find(|(r, _)| *r == k).map(|(_, b)| *b);
        let (Some(a), Some(b)) = (key(pair.first), key(pair.second)) else {
            return Ok(());
        };
        if self.gpu.is_none() {
            self.gpu = Some(blend_pipeline(device, shaders)?);
        }
        let (pipeline, group, params) = self.gpu.expect("made above");
        let mut record = Vec::with_capacity(16);
        record.extend(entries.to_le_bytes());
        record.extend(pair.weight.to_le_bytes());
        record.extend([0u8; 8]);
        device.write_buffer(params, 0, &record)?;
        graph.add_pass(
            PROBE_BLEND_PASS,
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                Box::new(move |ctx| {
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: ctx.pass_name().to_string(),
                        timestamps: timer.pass(PROBE_BLEND_PASS),
                    });
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            PROBE_BLEND_PASS,
                            group,
                            vec![
                                BindingResource::buffer(params),
                                BindingResource::buffer(a),
                                BindingResource::buffer(b),
                                BindingResource::buffer(probes),
                            ],
                        ),
                    );
                    ctx.encoder.dispatch(entries.div_ceil(WORKGROUP), 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        self.blended = Some(pair);
        self.blends += 1;
        Ok(())
    }
}

/// `lighting.probe_blend`: a record (entries, weight), the two keys' entries and the probe
/// buffer.
fn blend_pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
) -> Result<(PipelineHandle, BindGroupLayout, Buffer), RenderError> {
    let c = ShaderStages::COMPUTE;
    let group = layout(
        device,
        PROBE_BLEND_PASS,
        &[
            (c, BindingType::UniformBuffer),
            (c, BindingType::StorageBuffer { read_only: true }),
            (c, BindingType::StorageBuffer { read_only: true }),
            (c, BindingType::StorageBuffer { read_only: false }),
        ],
    )?;
    let pipeline = ready_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: PROBE_BLEND_PASS.into(),
            shader: shaders.stage(PROBE_BLEND_WGSL, "probe_blend"),
            layouts: vec![group],
            push_constant_bytes: 0,
        }),
    )?;
    let params = device.create_buffer(&BufferDesc::new(
        "lighting.probe_blend_params",
        16,
        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
    ))?;
    Ok((pipeline, group, params))
}
