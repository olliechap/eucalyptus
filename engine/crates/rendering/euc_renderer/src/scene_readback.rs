//! Reading the GPU scene back through the accessors every shader uses (REND-32).
//!
//! [`crate::shaders::SCENE_WGSL`] keeps the per-instance columns private: a shader reads an
//! instance through `instance_transform`, `prev_instance_transform`, `instance_sphere`,
//! `instance_info`, `instance_tint` and `instance_emission`. [`GpuScene::read_instances`] runs
//! those same functions in one compute dispatch and returns what they gave for every slot, so a
//! test or a tool sees exactly what a shader sees, however the scene stores an instance.

use euc_rhi::{
    BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc,
    ShaderLibrary, ShaderStages,
};

use crate::scene::GpuScene;
use crate::shaders::SCENE_WGSL;
use crate::RenderError;

/// Words a slot takes in the readback: two transforms, the sphere, the info, the tint and the
/// emission (padded to four).
const WORDS: u64 = 12 + 12 + 4 + 4 + 4 + 4;

const READBACK_WGSL: &str = r#"
struct ReadbackParams {
    count: u32,
    row: u32,
    pad0: u32,
    pad1: u32,
};
@group(0) @binding(0) var<uniform> rb_params: ReadbackParams;
@group(0) @binding(1) var<storage, read_write> rb_out: array<vec4<u32>>;

@compute @workgroup_size(64)
fn cs_read_instances(@builtin(global_invocation_id) gid: vec3<u32>) {
    let slot = gid.x + gid.y * rb_params.row;
    if (slot >= rb_params.count) {
        return;
    }
    let o = slot * 10u;
    let m = instance_transform(slot);
    let p = prev_instance_transform(slot);
    rb_out[o] = bitcast<vec4<u32>>(m.r0);
    rb_out[o + 1u] = bitcast<vec4<u32>>(m.r1);
    rb_out[o + 2u] = bitcast<vec4<u32>>(m.r2);
    rb_out[o + 3u] = bitcast<vec4<u32>>(p.r0);
    rb_out[o + 4u] = bitcast<vec4<u32>>(p.r1);
    rb_out[o + 5u] = bitcast<vec4<u32>>(p.r2);
    rb_out[o + 6u] = bitcast<vec4<u32>>(instance_sphere(slot));
    rb_out[o + 7u] = instance_info(slot);
    rb_out[o + 8u] = bitcast<vec4<u32>>(instance_tint(slot));
    rb_out[o + 9u] = bitcast<vec4<u32>>(vec4<f32>(instance_emission(slot), 0.0));
}
"#;

/// One slot as the GPU scene's accessors read it ([`GpuScene::read_instances`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuInstance {
    /// `instance_transform`: three affine rows, relative to the scene origin.
    pub transform: [f32; 12],
    /// `prev_instance_transform`.
    pub previous: [f32; 12],
    /// `instance_sphere`: centre relative to the scene origin, radius.
    pub sphere: [f32; 4],
    /// `instance_info`: geometry, material, flags (with `FLAG_MIRRORED`), palette or `NO_SKIN`.
    pub info: [u32; 4],
    /// `instance_tint`.
    pub tint: [f32; 4],
    /// `instance_emission`.
    pub emission: [f32; 3],
}

impl GpuScene {
    /// Every slot as a shader reads it this frame, after [`Self::upload`]: one compute dispatch
    /// over the scene's accessors and a blocking read. For tests and tools; it needs compute
    /// and one storage buffer a stage beyond the scene's.
    /// The GPU's copy of every instance, waiting for it. A page refuses the wait with
    /// `WouldBlock`; it uses [`Self::start_read_instances`].
    pub fn read_instances(&mut self, device: &Device) -> Result<Vec<GpuInstance>, RenderError> {
        self.start_read_instances(device)?.wait(device)
    }

    /// Starts reading the GPU's copy of every instance back without waiting (RHI-35): the
    /// readback lands on a later poll ([`PendingInstances::try_take`]).
    pub fn start_read_instances(
        &mut self,
        device: &Device,
    ) -> Result<PendingInstances, RenderError> {
        let count = self.len();
        if count == 0 {
            return Ok(PendingInstances { readback: None });
        }
        let scene_group = self.bind_group(device)?;
        let compute = ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "renderer.scene.readback",
            vec![
                BindGroupLayoutEntry::new(0, compute, BindingType::UniformBuffer),
                BindGroupLayoutEntry::new(1, compute, BindingType::STORAGE_RW),
            ],
        ))?;
        let shaders = ShaderLibrary::new();
        let pipeline = crate::deferred::ready_pipeline(
            device,
            &shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "renderer.scene.readback".into(),
                shader: shaders.stage(&format!("{SCENE_WGSL}{READBACK_WGSL}"), "cs_read_instances"),
                layouts: vec![layout, self.layout()],
                push_constant_bytes: 0,
            }),
        )?;
        let bytes = u64::from(count) * WORDS * 4;
        let out = device.create_buffer(&BufferDesc::new(
            "renderer.scene.readback",
            bytes,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))?;
        let params = device.create_buffer(&BufferDesc::new(
            "renderer.scene.readback_params",
            16,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let groups = count.div_ceil(64);
        let x = groups.min(32_768);
        let y = groups.div_ceil(x);
        let values: Vec<u8> = [count, x * 64, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        device.write_buffer(params, 0, &values)?;
        let group = device.create_bind_group(&BindGroupDesc::sequential(
            "renderer.scene.readback",
            layout,
            vec![
                BindingResource::buffer(params),
                BindingResource::buffer(out),
            ],
        ))?;
        device.submit_with("renderer.scene.readback", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("renderer.scene.readback"));
            encoder.set_pipeline(pipeline);
            encoder.set_bind_group(0, group);
            encoder.set_bind_group(1, scene_group);
            encoder.dispatch(x, y, 1);
            encoder.end_compute_pass();
        });
        let read = device.read_buffer_async(out, 0, bytes);
        device.destroy_bind_group(group);
        device.destroy_buffer(out);
        device.destroy_buffer(params);
        Ok(PendingInstances {
            readback: Some(read?),
        })
    }
}

/// The instances on their way back from the GPU ([`GpuScene::start_read_instances`]).
pub struct PendingInstances {
    readback: Option<euc_rhi::Readback>,
}

impl PendingInstances {
    /// The instances once the read has landed; `None` while it is in flight. Poll the device
    /// (`Device::poll` or a frame's end) between calls.
    pub fn try_take(&mut self) -> Option<Result<Vec<GpuInstance>, RenderError>> {
        match &mut self.readback {
            None => Some(Ok(Vec::new())),
            Some(readback) => readback.try_take().map(|bytes| Ok(unpack(&bytes?))),
        }
    }

    /// The instances, waiting for the GPU. A page refuses the wait with `WouldBlock`.
    pub fn wait(self, device: &Device) -> Result<Vec<GpuInstance>, RenderError> {
        match self.readback {
            None => Ok(Vec::new()),
            Some(readback) => Ok(unpack(&readback.wait(device)?)),
        }
    }
}

fn unpack(bytes: &[u8]) -> Vec<GpuInstance> {
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let f = |w: &[u32]| -> Vec<f32> { w.iter().map(|v| f32::from_bits(*v)).collect() };
    words
        .as_chunks::<{ WORDS as usize }>()
        .0
        .iter()
        .map(|w| GpuInstance {
            transform: f(&w[0..12]).try_into().unwrap_or([0.0; 12]),
            previous: f(&w[12..24]).try_into().unwrap_or([0.0; 12]),
            sphere: f(&w[24..28]).try_into().unwrap_or([0.0; 4]),
            info: [w[28], w[29], w[30], w[31]],
            tint: f(&w[32..36]).try_into().unwrap_or([0.0; 4]),
            emission: [
                f32::from_bits(w[36]),
                f32::from_bits(w[37]),
                f32::from_bits(w[38]),
            ],
        })
        .collect()
}
