//! The radiance cache on the GPU (LGT-39): the probe buffer and the pass that traces a plan's
//! probes, a workgroup a probe and a thread a texel. [`CpuRadianceCache`] is the twin.
//!
//! [`CpuRadianceCache`]: crate::radiance_cache::CpuRadianceCache

use euc_renderer::deferred::create_pipeline;
use euc_renderer::RenderError;
use euc_rhi::BindGroupLayout;
use euc_rhi::{
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, CommandEncoder,
    ComputePipelineDesc, Device, PassTimestamps, PipelineDesc, PipelineHandle, SampleKind,
    ShaderLibrary, ShaderStages, ViewDimension,
};

use crate::gpu::layout;
use crate::radiance_cache::{RadianceCache, RadiancePlan};
use crate::surface_cache::{CacheLighting, FramePlan, SurfaceCache, SURFACE_CACHE_TRACE_M};
use crate::surface_cache_gpu::{
    u32_bytes, Grown, SurfaceCacheDispatch, SurfaceCacheGpu, SURFACE_CACHE_COMBINE_PASS,
    SURFACE_CACHE_LIGHT_PASS, SURFACE_CACHE_TRACE_WGSL,
};
use crate::timing::GpuTimer;
use crate::LightingError;

/// The pass that traces a plan's probes.
pub const RADIANCE_CACHE_UPDATE_PASS: &str = "lighting.radiance_cache_update";
/// The probes (`array<u32>`: a state word a probe, 1 traced and 2 inside geometry, then 64
/// RGB9E5 texels a probe, octahedral `x + 8 y`), imported into every view's scope while the
/// cache runs. Read it with `rc_sample` from [`SURFACE_CACHE_TRACE_WGSL`].
pub const RADIANCE_CACHE_PROBES: &str = "lighting.radiance_cache.probes";

const DISPATCH_X: u32 = 32_768;

const UPDATE_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> frame: ScFrame;
@group(0) @binding(1) var<storage, read> scene: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> sdf: array<u32>;
@group(0) @binding(3) var<storage, read> gsdf: array<u32>;
@group(0) @binding(4) var<storage, read> gsdf_cells: array<u32>;
@group(0) @binding(5) var<storage, read> probe_list: array<vec2<u32>>;
@group(0) @binding(6) var albedo_tex: texture_2d<f32>;
@group(0) @binding(7) var normal_depth_tex: texture_2d<f32>;
@group(0) @binding(8) var radiance_tex: texture_2d<f32>;
@group(0) @binding(9) var<storage, read_write> probes: array<u32>;

// The texels' hit distance codes, packed eight a word once every texel has traced.
var<workgroup> rc_depths: array<u32, 64>;

// `probe_depth_code` in euc_lighting::radiance_cache.
fn rc_depth_code(t: f32, spacing: f32) -> u32 {
    return u32(min(t / spacing * 8.0, 15.0));
}

// RGB9E5 with integer operations, as `pack_rgb9e5`.
fn rc_pack(c0: vec3<f32>) -> u32 {
    let c = vec3<f32>(select(0.0, min(c0.x, 65408.0), c0.x > 0.0),
        select(0.0, min(c0.y, 65408.0), c0.y > 0.0), select(0.0, min(c0.z, 65408.0), c0.z > 0.0));
    let m = max(max(c.x, c.y), c.z);
    if (m <= 0.0) {
        return 0u;
    }
    let fl = max(i32(bitcast<u32>(m) >> 23u) - 127, -16);
    var e = fl + 16;
    var scale = rc_exp2(24 - e);
    if (floor(m * scale + 0.5) >= 512.0) {
        e = e + 1;
        scale = scale * 0.5;
    }
    let q = vec3<u32>(min(u32(floor(c.x * scale + 0.5)), 511u),
        min(u32(floor(c.y * scale + 0.5)), 511u), min(u32(floor(c.z * scale + 0.5)), 511u));
    return q.x | (q.y << 9u) | (q.z << 18u) | (u32(e) << 27u);
}

// The direction of octahedral texel (i, j)'s centre, as `octahedral_dir`.
fn rc_dir(i: u32, j: u32) -> vec3<f32> {
    let fx = f32(2u * i + 1u) * 0.125 - 1.0;
    let fy = f32(2u * j + 1u) * 0.125 - 1.0;
    var n = vec3<f32>(fx, 1.0 - abs(fx) - abs(fy), fy);
    if (n.y < 0.0) {
        n.x = (1.0 - abs(fy)) * rc_sgn(fx);
        n.z = (1.0 - abs(fx)) * rc_sgn(fy);
    }
    let l = sqrt(n.x * n.x + n.y * n.y + n.z * n.z);
    return n * (1.0 / l);
}

@compute @workgroup_size(8, 8, 1)
fn radiance_cache_update(@builtin(workgroup_id) wg: vec3<u32>,
                         @builtin(local_invocation_id) lid: vec3<u32>) {
    let index = wg.x + wg.y * 32768u;
    if (index >= frame.gi.w) {
        return;
    }
    let e = probe_list[index];
    let level = e.x >> 24u;
    let local = vec3<u32>(e.x & 0xffu, (e.x >> 8u) & 0xffu, (e.x >> 16u) & 0xffu);
    let lv = frame.rc_min[level];
    let pos = vec3<f32>(lv.x + (f32(local.x) + 0.5) * lv.w, lv.y + (f32(local.y) + 0.5) * lv.w,
        lv.z + (f32(local.z) + 0.5) * lv.w);
    let inside = sc_inside(pos);
    let n = frame.gi.y;
    let total = 4u * n * n * n;
    var radiance = vec3<f32>(0.0);
    var code = 0u;
    if (!inside) {
        let d = rc_dir(lid.x, lid.y);
        let hit = sdf_trace(pos, d, TRACE_M);
        if (sc_is_hit(hit)) {
            radiance = card_radiance(pos, d, hit);
            code = rc_depth_code(hit.t, lv.w);
        } else {
            code = 15u;
            if (d.y >= 0.0) {
                radiance = frame.sky_up.xyz;
            } else {
                radiance = frame.sky_down.xyz;
            }
        }
    }
    let t = lid.x + 8u * lid.y;
    probes[total + e.y * 64u + t] = rc_pack(radiance);
    rc_depths[t] = code;
    workgroupBarrier();
    if (t < 8u) {
        var packed = 0u;
        for (var k = 0u; k < 8u; k = k + 1u) {
            packed = packed | (rc_depths[8u * t + k] << (4u * k));
        }
        probes[total * 65u + e.y * 8u + t] = packed;
    }
    if (lid.x == 0u && lid.y == 0u) {
        probes[e.y] = select(1u, 2u, inside);
    }
}
"#;

/// The radiance cache's GPU resources.
pub struct RadianceCacheGpu {
    probes: Buffer,
    bytes: u64,
    per_side: u32,
    list: Grown,
    pipeline: (PipelineHandle, BindGroupLayout),
}

/// One frame's probe dispatch, copyable into a graph pass.
#[derive(Clone)]
pub(crate) struct RadianceDispatch {
    pipeline: (PipelineHandle, BindGroupLayout),
    bindings: Vec<BindingResource>,
    groups: [u32; 2],
}

impl RadianceDispatch {
    pub(crate) fn record(&self, encoder: &mut CommandEncoder, stamps: Option<PassTimestamps>) {
        SurfaceCacheDispatch::record(
            encoder,
            RADIANCE_CACHE_UPDATE_PASS,
            self.pipeline,
            &self.bindings,
            self.groups,
            stamps,
        );
    }
}

impl RadianceCacheGpu {
    /// The probe buffer (zeroed: nothing traced) and the pipeline for `cache`'s layout.
    pub fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        cache: &RadianceCache,
    ) -> Result<Self, LightingError> {
        let bytes = cache.settings().bytes();
        let probes = device.create_buffer(&BufferDesc::new(
            RADIANCE_CACHE_PROBES,
            bytes,
            BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
        ))?;
        device.write_buffer(probes, 0, &vec![0u8; bytes as usize])?;
        Ok(Self {
            probes,
            bytes,
            per_side: cache.settings().probes,
            list: Grown::default(),
            pipeline: pipeline(device, shaders)?,
        })
    }

    /// Whether this GPU state holds `cache`'s layout.
    pub fn fits(&self, cache: &RadianceCache) -> bool {
        self.bytes == cache.settings().bytes() && self.per_side == cache.settings().probes
    }

    /// The probe buffer ([`RADIANCE_CACHE_PROBES`]).
    pub fn probes_buffer(&self) -> Buffer {
        self.probes
    }

    /// What [`SurfaceCacheGpu`]'s update binds to read the probes, after this frame's
    /// invalidations ([`Self::begin_frame`]).
    pub(crate) fn binding<'a>(&self, plan: &'a RadiancePlan) -> (&'a RadiancePlan, Buffer, u32) {
        (plan, self.probes, self.per_side)
    }

    /// Clears the state of the probes that left their windows: queue writes land before the
    /// frame's passes.
    pub fn begin_frame(
        &mut self,
        device: &Device,
        plan: &RadiancePlan,
    ) -> Result<(), LightingError> {
        let mut i = 0;
        let d = &plan.invalidated;
        while i < d.len() {
            let mut j = i + 1;
            while j < d.len() && d[j] == d[j - 1] + 1 {
                j += 1;
            }
            device.write_buffer(self.probes, u64::from(d[i]) * 4, &vec![0u8; (j - i) * 4])?;
            i = j;
        }
        Ok(())
    }

    /// Uploads the plan's probe list; the dispatch to record after the surface cache's combine,
    /// or `None` when no probe is traced. `surface` must have been prepared this frame with this
    /// plan.
    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        surface: &SurfaceCacheGpu,
        plan: &RadiancePlan,
    ) -> Result<Option<RadianceDispatch>, LightingError> {
        if plan.probes.is_empty() {
            return Ok(None);
        }
        let (Some(scene), Some(sdf), Some((gsdf, gsdf_cells))) = (
            surface.scene_buffer(),
            surface.sdf_buffer(),
            surface.clipmap_buffers(),
        ) else {
            return Ok(None);
        };
        let list = self.list.ensure(
            device,
            "lighting.radiance_cache.list",
            plan.probes.len() as u64 * 8,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        device.write_buffer(list, 0, &u32_bytes(plan.probes.as_flattened()))?;
        let n = plan.probes.len() as u32;
        Ok(Some(RadianceDispatch {
            pipeline: self.pipeline,
            bindings: vec![
                BindingResource::buffer(surface.frame_buffer()),
                BindingResource::buffer(scene),
                BindingResource::buffer(sdf),
                BindingResource::buffer(gsdf),
                BindingResource::buffer(gsdf_cells),
                BindingResource::buffer(list),
                BindingResource::Texture(surface.albedo_texture()),
                BindingResource::Texture(surface.normal_depth_texture()),
                BindingResource::Texture(surface.radiance_texture()),
                BindingResource::buffer(self.probes),
            ],
            groups: [n.min(DISPATCH_X), n.div_ceil(DISPATCH_X)],
        }))
    }

    /// Runs a frame of both caches on its own submission: the surface cache's update reading
    /// the probes for rays that leave the clipmap, then the plan's probes (tests and tools; the
    /// feature adds the same dispatches to its graph). Each pass is timed by `timer` when given.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        device: &Device,
        surface: &mut SurfaceCacheGpu,
        cache: &SurfaceCache,
        surface_plan: &FramePlan,
        lighting: &CacheLighting,
        plan: &RadiancePlan,
        timer: Option<&GpuTimer>,
    ) -> Result<(), LightingError> {
        self.begin_frame(device, plan)?;
        let (_, sc) = surface.prepare(
            device,
            cache,
            surface_plan,
            lighting,
            Some(self.binding(plan)),
            None,
        )?;
        let rc = self.prepare(device, surface, plan)?;
        if let Some(t) = timer {
            t.begin_frame();
        }
        device.submit_with("lighting.gi_caches", |encoder| {
            if let Some(sc) = &sc {
                sc.record_light(
                    encoder,
                    timer.and_then(|t| t.pass(SURFACE_CACHE_LIGHT_PASS)),
                );
                sc.record_combine(
                    encoder,
                    timer.and_then(|t| t.pass(SURFACE_CACHE_COMBINE_PASS)),
                );
            }
            if let Some(rc) = &rc {
                rc.record(
                    encoder,
                    timer.and_then(|t| t.pass(RADIANCE_CACHE_UPDATE_PASS)),
                );
            }
            if let Some(t) = timer {
                t.resolve(encoder);
            }
        });
        Ok(())
    }

    /// The probe buffer's words.
    pub fn read(&self, device: &Device) -> Result<Vec<u32>, LightingError> {
        let bytes = device.read_buffer(self.probes, 0, self.bytes)?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect())
    }

    /// GPU bytes held: the probes and the update list (LGT-41's memory report).
    pub fn gpu_bytes(&self, device: &Device) -> u64 {
        crate::sdf_gi::buffer_bytes(device, self.probes) + self.list.bytes()
    }

    pub fn destroy(mut self, device: &Device) {
        device.destroy_buffer(self.probes);
        self.list.destroy(device);
    }
}

fn pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
) -> Result<(PipelineHandle, BindGroupLayout), RenderError> {
    let c = ShaderStages::COMPUTE;
    let texture = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: false },
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    let group = layout(
        device,
        RADIANCE_CACHE_UPDATE_PASS,
        &[
            (c, BindingType::UniformBuffer),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, texture),
            (c, texture),
            (c, texture),
            (c, BindingType::STORAGE_RW),
        ],
    )?;
    let source = format!(
        "const TRACE_M: f32 = {SURFACE_CACHE_TRACE_M:?};\n{UPDATE_WGSL}{SURFACE_CACHE_TRACE_WGSL}"
    );
    let handle = create_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: RADIANCE_CACHE_UPDATE_PASS.into(),
            shader: shaders.stage(&source, "radiance_cache_update"),
            layouts: vec![group],
            push_constant_bytes: 0,
        }),
    )?;
    Ok((handle, group))
}
