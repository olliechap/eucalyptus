//! The GPU runtime: a [`RenderFeature`] that simulates particles in compute and draws them as
//! sorted soft sprites in the translucent slot.
//!
//! Each frame the `vfx.simulate` pass runs once, in the first view that is not a shadow view,
//! after the G-buffer is written. It runs every fixed 60 Hz step that [`FrameInput::time`] has
//! passed, so two clients at different frame rates simulate the same steps. Each step is four
//! dispatches over one shared kernel: reset counters, update (age, gravity, drag, depth
//! collision, free dead slots), reserve free slots, and spawn. Every particle takes its random
//! values from the effect seed and its spawn number, not from its slot.
//!
//! Each view then runs `vfx.draw` at [`InsertionPoint::Translucency`]: it gathers live
//! particles, sorts them back to front with a bitonic sort, and draws camera-facing quads into
//! `scene.hdr` with premultiplied blending. Sprites fade near opaque depth (soft particles) and
//! hide behind it. Particles are unlit for now.
//!
//! Between steps a sprite draws where its particle will be by the next step, `since` seconds
//! along ([`interpolated_position`]), so motion is smooth at any frame rate while the steps
//! themselves stay the same. An effect whose bounds are outside every view is left out of
//! `vfx.draw`, and after [`OFFSCREEN_GRACE_STEPS`] out of `vfx.simulate` too.
//!
//! [`OFFSCREEN_GRACE_STEPS`]: crate::OFFSCREEN_GRACE_STEPS
//!
//! [`FrameInput::time`]: euc_renderer::FrameInput

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::VIEW_WGSL;
use euc_renderer::{
    BuildContext, InsertionPoint, Mat4Ext, PassKind, PrepareContext, QualityTier, RenderError,
    RenderFeature, RenderGraph, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind,
    GBUFFER_DEPTH, GBUFFER_NORMAL, SCENE_HDR,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget, CommandEncoder,
    ComputePassDesc, ComputePipelineDesc, CullMode, Device, Format, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, PrimitiveTopology, RasterState, ShaderStages, StoreOp, Texture,
    TextureDesc, TextureUsage,
};

use crate::attach::{AttachReport, SpawnVfx};
use crate::debug::{
    bounds_lines, budget_panel, budget_rows, VfxDebugView, DEBUG_VIEW, DEBUG_WGSL, OVERDRAW_WGSL,
    VERTEX_FLOATS,
};
use crate::settings::VfxTier;
use crate::timing::PassTimings;
use crate::world::{
    EmitterBounds, StepJob, StopMode, VfxBudgets, VfxInstanceId, VfxInstanceInfo, VfxStats,
    VfxSystemId, VfxWorld, ViewFrustum, MAX_RECORDS, PAGE_PARTICLES, PARTICLE_BYTES,
};
use crate::{VfxError, VfxSettings};
use euc_vfx_graph::{VfxSystem, EMITTER_PARAMS_BYTES, STEP_HZ};

/// Most fixed steps one frame simulates. A frame further behind skips the rest of the time.
pub const MAX_STEPS_PER_FRAME: u64 = 8;

/// [`SETTING_KEYS`] and `vfx.debug_view`: every key the feature applies.
const FEATURE_SETTINGS: &[&str] = &[
    "vfx.tier",
    "vfx.heap_mb",
    "vfx.budget.weapons.particles",
    "vfx.budget.impacts.particles",
    "vfx.budget.explosions.particles",
    "vfx.budget.ambient.particles",
    "vfx.budget.weather.particles",
    "vfx.budget.cinematic.particles",
    DEBUG_VIEW,
];

const SIM_PASS: &str = "vfx.simulate";
const DRAW_PASS: &str = "vfx.draw";
const JOB_STRIDE: u64 = 80;
const JOB_REGION: u64 = MAX_RECORDS as u64 * JOB_STRIDE;
const UNIFORM_REGION: u64 = 256;
/// The bitonic sort orders up to 2^`MAX_SORT_LOG2` particles per view.
const MAX_SORT_LOG2: u64 = 24;
const MAX_SORT_STAGES: u64 = MAX_SORT_LOG2 * (MAX_SORT_LOG2 + 1) / 2;
const WORKGROUP: u32 = 64;
const MAX_GROUPS: u32 = 65_535;

const COMMON_WGSL: &str = r#"
const PAGE: u32 = 4096u;
struct Particle {
    p0: vec4<f32>,
    p1: vec4<f32>,
    p2: vec4<f32>,
};
struct Job {
    a: vec4<u32>,
    b: vec4<u32>,
    origin: vec4<f32>,
    rot: vec4<f32>,
    c: vec4<u32>,
};
struct Emitter {
    shape: vec4<f32>,
    velocity: vec4<f32>,
    dir: vec4<f32>,
    life: vec4<f32>,
    forces: vec4<f32>,
    collide: vec4<f32>,
    colors: array<vec4<f32>, 4>,
    color_t: vec4<f32>,
    sizes: vec4<f32>,
    size_t: vec4<f32>,
    render: vec4<f32>,
    pad0: vec4<f32>,
    pad1: vec4<f32>,
};
fn linear_id(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.x + id.y * groups.x * 64u;
}
"#;

const SIM_WGSL: &str = r#"
struct Step {
    counts: vec4<u32>,
    shift: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> jobs: array<Job>;
@group(1) @binding(1) var<storage, read> params: array<Emitter>;
@group(1) @binding(2) var<storage, read_write> particles: array<Particle>;
@group(1) @binding(3) var<storage, read_write> dead: array<u32>;
@group(1) @binding(4) var<storage, read_write> counters: array<atomic<i32>>;
@group(1) @binding(5) var<uniform> sim_step: Step;
@group(1) @binding(6) var depth_tex: texture_depth_2d;
@group(1) @binding(7) var normal_tex: texture_2d<f32>;

const TAU: f32 = 6.2831853;

// The last job whose start is at or before `i`.
fn find_job(i: u32, spawn: bool) -> u32 {
    var lo = 0u;
    var hi = sim_step.counts.x - 1u;
    loop {
        if (lo >= hi) { break; }
        let mid = (lo + hi + 1u) / 2u;
        let start = select(jobs[mid].b.x, jobs[mid].b.y, spawn);
        if (start <= i) { lo = mid; } else { hi = mid - 1u; }
    }
    return lo;
}

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// A uniform value in [0, 1) from the emitter key, the particle's spawn number and a channel.
fn rand(key: vec2<u32>, serial: u32, n: u32) -> f32 {
    let h = pcg(key.x ^ pcg(key.y + pcg(serial * 16u + n)));
    return f32(h >> 8u) / 16777216.0;
}

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn unit(key: vec2<u32>, serial: u32, n: u32) -> vec3<f32> {
    let z = rand(key, serial, n) * 2.0 - 1.0;
    let phi = rand(key, serial, n + 1u) * TAU;
    let r = sqrt(max(0.0, 1.0 - z * z));
    return vec3<f32>(r * cos(phi), r * sin(phi), z);
}

fn oct_decode_n(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return normalize(n);
}

@compute @workgroup_size(64)
fn reset(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= sim_step.counts.x) { return; }
    let job = jobs[id.x];
    let r = job.a.x * 4u;
    if ((job.b.w & 1u) != 0u) {
        atomicStore(&counters[r + 1u], i32(job.a.z));
        atomicStore(&counters[r + 2u], 0);
    }
    atomicStore(&counters[r], 0);
}

fn collide(x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, e: Emitter, dt: f32) {
    let clip = u_view.view_proj * vec4<f32>(*x, 1.0);
    if (clip.w <= 0.0) { return; }
    let ndc = clip.xyz / clip.w;
    if (abs(ndc.x) >= 1.0 || abs(ndc.y) >= 1.0) { return; }
    let size = vec2<f32>(textureDimensions(depth_tex));
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let px = vec2<i32>(clamp(uv * size, vec2<f32>(0.0), size - 1.0));
    let d = textureLoad(depth_tex, px, 0);
    // Reverse-Z: zero is the sky, and a larger depth is nearer.
    if (d <= 0.0 || ndc.z >= d) { return; }
    let s = u_view.inv_view_proj * vec4<f32>(ndc.xy, d, 1.0);
    let surface = s.xyz / s.w;
    let n = oct_decode_n(textureLoad(normal_tex, px, 0).xy);
    let below = dot(surface - *x, n);
    let reach = 0.25 + length(*v) * dt * 2.0;
    if (below < 0.0 || below > reach) { return; }
    *x = *x + n * (below + 0.001);
    let vn = dot(*v, n);
    if (vn < 0.0) {
        let vt = *v - n * vn;
        *v = vt * (1.0 - e.collide.z) - n * vn * e.collide.y;
    }
}

@compute @workgroup_size(64)
fn update(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = linear_id(id, groups);
    if (g >= sim_step.counts.y) { return; }
    let job = jobs[find_job(g, false)];
    let local = g - job.b.x;
    let i = job.a.y + local;
    if ((job.b.w & 1u) != 0u) {
        particles[i] = Particle(vec4<f32>(0.0), vec4<f32>(0.0, 0.0, 0.0, -1.0), vec4<f32>(0.0));
        dead[i] = local;
        return;
    }
    let p = particles[i];
    if (p.p1.w <= 0.0) { return; }
    let r = job.a.x * 4u;
    let dt = sim_step.shift.w;
    let age = p.p0.w + dt;
    if (age >= p.p1.w) {
        particles[i] = Particle(p.p0, vec4<f32>(p.p1.xyz, -1.0), p.p2);
        let top = atomicAdd(&counters[r + 1u], 1);
        dead[job.a.y + u32(top)] = local;
        return;
    }
    let e = params[job.a.w];
    var x = p.p0.xyz + sim_step.shift.xyz;
    var v = (p.p1.xyz + e.forces.xyz * dt) * max(0.0, 1.0 - e.forces.w * dt);
    x = x + v * dt;
    if (sim_step.counts.w != 0u && e.collide.x > 0.5) {
        collide(&x, &v, e, dt);
    }
    particles[i] = Particle(vec4<f32>(x, age), vec4<f32>(v, p.p1.w), p.p2);
    atomicAdd(&counters[r], 1);
}

// Takes this step's spawns from the free list before any spawn thread runs, so which spawn
// numbers get a slot does not depend on thread timing.
@compute @workgroup_size(64)
fn reserve(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= sim_step.counts.x) { return; }
    let job = jobs[id.x];
    let r = job.a.x * 4u;
    let free = atomicLoad(&counters[r + 1u]);
    let used = min(free, i32(job.b.z));
    atomicStore(&counters[r + 3u], free);
    atomicStore(&counters[r + 1u], free - used);
}

@compute @workgroup_size(64)
fn spawn(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = linear_id(id, groups);
    if (g >= sim_step.counts.z) { return; }
    let job = jobs[find_job(g, true)];
    let k = g - job.b.y;
    let r = job.a.x * 4u;
    let free = atomicLoad(&counters[r + 3u]);
    if (i32(k) >= free) { return; }
    let local = dead[job.a.y + u32(free - 1 - i32(k))];
    let e = params[job.a.w];
    let key = job.c.xy;
    let serial = job.c.z + k;
    var pos = vec3<f32>(0.0);
    if (e.shape.x < 0.5) {
        pos = unit(key, serial, 0u) * e.shape.y * pow(rand(key, serial, 2u), 1.0 / 3.0);
    } else {
        let u = vec3<f32>(rand(key, serial, 0u), rand(key, serial, 1u), rand(key, serial, 2u));
        pos = (u * 2.0 - 1.0) * e.shape.yzw;
    }
    let speed = mix(e.velocity.y, e.velocity.z, rand(key, serial, 3u));
    var vel = vec3<f32>(0.0);
    if (e.velocity.x < 0.5) {
        let d = e.dir.xyz;
        let cos_t = mix(e.velocity.w, 1.0, rand(key, serial, 4u));
        let sin_t = sqrt(max(0.0, 1.0 - cos_t * cos_t));
        let phi = rand(key, serial, 5u) * TAU;
        let a = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(d.y) > 0.9);
        let t = normalize(cross(a, d));
        let b = cross(d, t);
        vel = (t * cos(phi) * sin_t + b * sin(phi) * sin_t + d * cos_t) * speed;
    } else if (e.velocity.x < 1.5) {
        let l = length(pos);
        let d = select(unit(key, serial, 6u), pos / max(l, 1e-6), l > 1e-5);
        vel = d * speed;
    }
    let life = max(mix(e.life.x, e.life.y, rand(key, serial, 8u)), 0.001);
    let size = mix(e.life.z, e.life.w, rand(key, serial, 9u));
    particles[job.a.y + local] = Particle(
        vec4<f32>(job.origin.xyz + rotate(job.rot, pos), 0.0),
        vec4<f32>(rotate(job.rot, vel), life),
        vec4<f32>(size, rand(key, serial, 10u), 0.0, 0.0),
    );
    atomicAdd(&counters[r], 1);
    atomicAdd(&counters[r + 2u], 1);
}
"#;

const GATHER_WGSL: &str = r#"
struct Gather {
    counts: vec4<u32>,
    stage: vec4<u32>,
};
@group(1) @binding(0) var<storage, read> jobs: array<Job>;
@group(1) @binding(1) var<storage, read> particles: array<Particle>;
@group(1) @binding(2) var<storage, read_write> entries: array<vec2<u32>>;
@group(1) @binding(3) var<storage, read_write> args: array<atomic<u32>>;
@group(1) @binding(4) var<uniform> gather_u: Gather;

fn find_job(i: u32) -> u32 {
    var lo = 0u;
    var hi = gather_u.counts.x - 1u;
    loop {
        if (lo >= hi) { break; }
        let mid = (lo + hi + 1u) / 2u;
        if (jobs[mid].b.x <= i) { lo = mid; } else { hi = mid - 1u; }
    }
    return lo;
}

@compute @workgroup_size(64)
fn clear(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = linear_id(id, groups);
    if (g == 0u) {
        atomicStore(&args[0], 6u);
        atomicStore(&args[1], 0u);
        atomicStore(&args[2], 0u);
        atomicStore(&args[3], 0u);
    }
    if (g < gather_u.counts.z) {
        entries[g] = vec2<u32>(0u, 0xffffffffu);
    }
}

@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = linear_id(id, groups);
    if (g >= gather_u.counts.y) { return; }
    let job = jobs[find_job(g)];
    let i = job.a.y + (g - job.b.x);
    let p = particles[i];
    if (p.p1.w <= 0.0) { return; }
    let d = distance(p.p0.xyz, u_view.camera_pos.xyz);
    let slot = atomicAdd(&args[1], 1u);
    entries[slot] = vec2<u32>(bitcast<u32>(max(d, 1e-6)), i);
}

// One bitonic stage. Sorts by descending key, so the farthest particle draws first and the
// padding (key 0) ends up last.
@compute @workgroup_size(64)
fn sort(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = linear_id(id, groups);
    if (i >= gather_u.counts.z) { return; }
    let j = gather_u.stage.x;
    let k = gather_u.stage.y;
    let l = i ^ j;
    if (l <= i) { return; }
    let a = entries[i];
    let b = entries[l];
    let up = (i & k) == 0u;
    if ((up && a.x < b.x) || (!up && a.x > b.x)) {
        entries[i] = b;
        entries[l] = a;
    }
}
"#;

const DRAW_WGSL: &str = r#"
@group(1) @binding(0) var<storage, read> params: array<Emitter>;
@group(1) @binding(1) var<storage, read> particles: array<Particle>;
@group(1) @binding(2) var<storage, read> entries: array<vec2<u32>>;
@group(1) @binding(3) var<storage, read> page_params: array<u32>;
@group(1) @binding(4) var depth_tex: texture_depth_2d;
struct DrawU {
    counts: vec4<u32>,
    stage: vec4<u32>,
    // Seconds since the last step, and the step length.
    lerp: vec4<f32>,
};
@group(1) @binding(5) var<uniform> draw_u: DrawU;

struct SpriteOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) misc: vec4<f32>,
};

fn curve4(values: vec4<f32>, times: vec4<f32>, count: f32, t: f32) -> f32 {
    var out = values.x;
    let n = u32(count);
    for (var k = 1u; k < n; k = k + 1u) {
        if (t >= times[k - 1u]) {
            let span = max(times[k] - times[k - 1u], 1e-6);
            out = mix(values[k - 1u], values[k], clamp((t - times[k - 1u]) / span, 0.0, 1.0));
        }
    }
    return out;
}

fn color_at(index: u32, t: f32) -> vec4<f32> {
    var out = params[index].colors[0];
    let times = params[index].color_t;
    let n = u32(params[index].render.z);
    for (var k = 1u; k < n; k = k + 1u) {
        if (t >= times[k - 1u]) {
            let span = max(times[k] - times[k - 1u], 1e-6);
            let f = clamp((t - times[k - 1u]) / span, 0.0, 1.0);
            out = mix(params[index].colors[k - 1u], params[index].colors[k], f);
        }
    }
    return out;
}

@vertex
fn vs_sprite(@builtin(vertex_index) v: u32, @builtin(instance_index) inst: u32) -> SpriteOut {
    var out: SpriteOut;
    let entry = entries[inst];
    if (entry.y == 0xffffffffu) {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let p = particles[entry.y];
    let index = page_params[entry.y / PAGE];
    let e = params[index];
    // Where the next step puts the particle (`interpolated_position`), `since` seconds along.
    let since = draw_u.lerp.x;
    let dt = draw_u.lerp.y;
    let v_next = (p.p1.xyz + e.forces.xyz * dt) * max(0.0, 1.0 - e.forces.w * dt);
    let at = p.p0.xyz + v_next * since;
    let t = clamp((p.p0.w + since) / max(p.p1.w, 1e-6), 0.0, 1.0);
    let size = p.p2.x * curve4(e.sizes, e.size_t, e.render.w, t);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[v % 6u];
    let right = vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
    let up = vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
    let world = at + (right * c.x + up * c.y) * (size * 0.5);
    out.pos = u_view.view_proj * vec4<f32>(world, 1.0);
    out.color = color_at(index, t);
    out.uv = c;
    out.misc = vec4<f32>(distance(at, u_view.camera_pos.xyz), e.render.y, e.render.x, 0.0);
    return out;
}

@fragment
fn fs_sprite(sprite: SpriteOut) -> @location(0) vec4<f32> {
    let r = length(sprite.uv);
    if (r > 1.0) { discard; }
    var fade = 1.0 - smoothstep(0.5, 1.0, r);
    let size = vec2<f32>(textureDimensions(depth_tex));
    let px = vec2<i32>(clamp(sprite.pos.xy, vec2<f32>(0.0), size - 1.0));
    let d = textureLoad(depth_tex, px, 0);
    if (d > 0.0) {
        let ndc = vec2<f32>(sprite.pos.x / size.x * 2.0 - 1.0, 1.0 - sprite.pos.y / size.y * 2.0);
        let s = u_view.inv_view_proj * vec4<f32>(ndc, d, 1.0);
        let gap = distance(s.xyz / s.w, u_view.camera_pos.xyz) - sprite.misc.x;
        if (sprite.misc.y > 0.0) {
            fade = fade * clamp(gap / sprite.misc.y, 0.0, 1.0);
        } else if (gap < 0.0) {
            fade = 0.0;
        }
    }
    if (fade <= 0.0) { discard; }
    let a = sprite.color.a * fade;
    if (sprite.misc.z < 0.5) {
        return vec4<f32>(sprite.color.rgb * a, a);
    }
    if (sprite.misc.z < 1.5) {
        return vec4<f32>(sprite.color.rgb * a, 0.0);
    }
    return vec4<f32>(sprite.color.rgb * fade, a);
}
"#;

/// One live particle read back for tests and tools.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleSample {
    /// Relative to the GPU scene origin.
    pub position: Vec3,
    pub velocity: Vec3,
    pub age: f32,
    pub lifetime: f32,
    pub size: f32,
}

/// Where a sprite draws `since` seconds after the step that left its particle at `position`
/// with `velocity`: along the velocity the next step will use, after `gravity` and `drag` (per
/// second), so at `since` = one step it is where that step puts the particle. Collision and an
/// origin shift are left to the step. The GPU's sprite vertex shader does the same.
pub fn interpolated_position(
    position: Vec3,
    velocity: Vec3,
    gravity: Vec3,
    drag: f32,
    since: f32,
) -> Vec3 {
    let dt = 1.0 / STEP_HZ as f32;
    let next = (velocity + gravity * dt) * (1.0 - drag * dt).max(0.0);
    position + next * since
}

struct Heap {
    particles: Buffer,
    dead: Buffer,
    page_params: Buffer,
    counters: Buffer,
    generation: u64,
}

struct ViewBuffers {
    entries: Buffer,
    entry_capacity: u32,
    args: Buffer,
    uniforms: Buffer,
}

struct Shared {
    world: VfxWorld,
    origin: WorldPos,
    sim_origin: Option<WorldPos>,
    heap: Option<Heap>,
    draw_count: u32,
    draw_total: u32,
    /// Seconds from the last simulated step to this frame's time.
    since_step: f32,
    /// The views seen this frame, for culling.
    frusta: Vec<ViewFrustum>,
    views: HashMap<ViewId, ViewBuffers>,
    debug: VfxDebugView,
    /// Debug vertices and how many fit.
    debug_vertices: Option<(Buffer, u64)>,
}

/// The handle game code keeps: load effects, spawn and stop them, read stats. Cheap to clone.
#[derive(Clone)]
pub struct Vfx(Arc<Mutex<Shared>>);

impl Vfx {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Checks and loads an effect.
    pub fn load(&self, system: &VfxSystem) -> Result<VfxSystemId, VfxError> {
        Ok(self.lock().world.load(system)?)
    }

    /// Spawns an effect. It starts on the next fixed step the renderer simulates.
    pub fn spawn(&self, spawn: SpawnVfx) -> Result<VfxInstanceId, VfxError> {
        self.lock().world.spawn(spawn)
    }

    pub fn stop(&self, id: VfxInstanceId, mode: StopMode) {
        self.lock().world.stop(id, mode);
    }

    pub fn set_transform(&self, id: VfxInstanceId, position: WorldPos, rotation: euc_math::Quat) {
        self.lock().world.set_transform(id, position, rotation);
    }

    pub fn instance(&self, id: VfxInstanceId) -> Option<VfxInstanceInfo> {
        self.lock().world.instance(id)
    }

    pub fn stats(&self) -> VfxStats {
        self.lock().world.stats()
    }

    pub fn budgets(&self) -> VfxBudgets {
        self.lock().world.budgets()
    }

    pub fn settings(&self) -> VfxSettings {
        self.lock().world.settings().clone()
    }

    /// The debug overlay drawn from the next frame (`vfx.debug_view`).
    pub fn set_debug_view(&self, view: VfxDebugView) {
        self.lock().debug = view;
    }

    pub fn debug_view(&self) -> VfxDebugView {
        self.lock().debug
    }

    /// Every running emitter's bounds.
    pub fn emitter_bounds(&self) -> Vec<EmitterBounds> {
        self.lock().world.emitter_bounds()
    }

    /// Drains the previous schedule run's [`SpawnVfx`] events; [`VfxPlugin`] calls it.
    ///
    /// [`VfxPlugin`]: crate::VfxPlugin
    pub fn drain(&self, world: &euc_ecs::World) -> Result<u32, VfxError> {
        self.lock().world.drain(world)
    }

    /// Reconciles `Emitter` entities and moves attached effects. The feature's `extract` calls
    /// it each frame.
    pub fn sync_ecs(&self, world: &euc_ecs::World) -> AttachReport {
        self.lock().world.sync_ecs(world)
    }

    /// Pre-sizes the instance pool so up to `n` live effects spawn without growing it.
    pub fn reserve_instances(&self, n: u32) {
        self.lock().world.reserve_instances(n);
    }

    /// Runs `f` on the CPU world, for tools and tests.
    pub fn with_world<R>(&self, f: impl FnOnce(&mut VfxWorld) -> R) -> R {
        f(&mut self.lock().world)
    }

    /// The effect of an entity's `Emitter`.
    pub fn emitter_instance(&self, entity: euc_ecs::Entity) -> Option<VfxInstanceId> {
        self.lock().world.emitter_instance(entity)
    }

    /// An effect's records and one heap buffer, copied out so a readback never holds the lock
    /// while it waits on the GPU.
    #[allow(clippy::type_complexity)]
    fn readback_of(
        &self,
        id: VfxInstanceId,
        buffer: impl Fn(&Heap) -> Buffer,
    ) -> Result<(Vec<(u32, u32, u32)>, Buffer), VfxError> {
        let state = self.lock();
        let records = state
            .world
            .records(id)
            .ok_or(VfxError::UnknownInstance(id))?;
        let heap = state.heap.as_ref().ok_or(VfxError::NotReady)?;
        Ok((records, buffer(heap)))
    }

    /// Live particles per emitter, as of the last frame. Blocks until the GPU is done.
    pub fn read_alive(&self, device: &Device, id: VfxInstanceId) -> Result<Vec<u32>, VfxError> {
        let (records, counters) = self.readback_of(id, |heap| heap.counters)?;
        let mut out = Vec::new();
        for (record, _, _) in records {
            let bytes = device.read_buffer(counters, record as u64 * 16, 4)?;
            let alive = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            out.push(alive.max(0) as u32);
        }
        Ok(out)
    }

    /// Every live particle of an effect, as of the last frame. Blocks until the GPU is done.
    pub fn read_particles(
        &self,
        device: &Device,
        id: VfxInstanceId,
    ) -> Result<Vec<ParticleSample>, VfxError> {
        let (records, particles) = self.readback_of(id, |heap| heap.particles)?;
        let mut out = Vec::new();
        for (_, base, capacity) in records {
            let bytes = device.read_buffer(
                particles,
                base as u64 * PARTICLE_BYTES,
                capacity as u64 * PARTICLE_BYTES,
            )?;
            let (words, _) = bytes.as_chunks::<4>();
            for chunk in words.chunks(PARTICLE_BYTES as usize / 4) {
                let f: Vec<f32> = chunk.iter().map(|b| f32::from_le_bytes(*b)).collect();
                if f[7] > 0.0 {
                    out.push(ParticleSample {
                        position: Vec3::new(f[0], f[1], f[2]),
                        velocity: Vec3::new(f[4], f[5], f[6]),
                        age: f[3],
                        lifetime: f[7],
                        size: f[8],
                    });
                }
            }
        }
        Ok(out)
    }
}

struct Gpu {
    view_layout: BindGroupLayout,
    sim_layout: BindGroupLayout,
    gather_layout: BindGroupLayout,
    draw_layout: BindGroupLayout,
    reset: PipelineHandle,
    update: PipelineHandle,
    reserve: PipelineHandle,
    spawn: PipelineHandle,
    clear: PipelineHandle,
    gather: PipelineHandle,
    sort: PipelineHandle,
    draw: PipelineHandle,
    overdraw: PipelineHandle,
    debug_layout: BindGroupLayout,
    debug_lines: PipelineHandle,
    debug_quads: PipelineHandle,
    jobs: Buffer,
    steps: Buffer,
    draw_jobs: Buffer,
    params: Option<(Buffer, usize)>,
    dummy_depth: Texture,
    dummy_normal: Texture,
}

/// Simulates and draws GPU particles. Its uses put it after the deferred feature, which creates
/// the lit HDR it draws into, in any add order.
pub struct VfxFeature {
    shared: Arc<Mutex<Shared>>,
    timings: PassTimings,
    gpu: Option<Gpu>,
    simulated_frame: Option<u64>,
    timed_frame: Option<u64>,
    /// The frame whose views `Shared::frusta` holds.
    culled_frame: Option<u64>,
}

impl Default for VfxFeature {
    fn default() -> Self {
        Self::new()
    }
}

impl VfxFeature {
    pub const NAME: &'static str = "vfx.particles";

    pub fn new() -> Self {
        Self::with_settings(VfxSettings::default())
    }

    pub fn with_settings(settings: VfxSettings) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared {
                world: VfxWorld::new(settings),
                origin: WorldPos::ORIGIN,
                sim_origin: None,
                heap: None,
                draw_count: 0,
                draw_total: 0,
                since_step: 0.0,
                frusta: Vec::new(),
                views: HashMap::new(),
                debug: VfxDebugView::Off,
                debug_vertices: None,
            })),
            timings: PassTimings::default(),
            gpu: None,
            simulated_frame: None,
            timed_frame: None,
            culled_frame: None,
        }
    }

    /// The handle for spawning effects. Keep it; the feature moves into the renderer.
    pub fn vfx(&self) -> Vfx {
        Vfx(self.shared.clone())
    }

    /// GPU time of `vfx.simulate` and `vfx.draw` from the last frames that ran them.
    pub fn timings(&self) -> PassTimings {
        self.timings.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn bytes_of(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn float_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Packs jobs with running starts over capacity and spawn counts. Returns the bytes and the two
/// totals.
fn encode_jobs(jobs: &[StepJob], origin: WorldPos) -> (Vec<u8>, u32, u32) {
    let mut out = Vec::with_capacity(jobs.len() * JOB_STRIDE as usize);
    let (mut start, mut spawn_start) = (0u32, 0u32);
    for job in jobs {
        let p = job.position.relative_to(origin);
        let q = job.rotation;
        out.extend(bytes_of(&[job.record, job.base, job.capacity, job.params]));
        out.extend(bytes_of(&[start, spawn_start, job.spawn, job.fresh as u32]));
        out.extend(float_bytes(&[p.x, p.y, p.z, 0.0]));
        out.extend(float_bytes(&[q.x, q.y, q.z, q.w]));
        out.extend(bytes_of(&[job.key[0], job.key[1], job.serial, 0]));
        start += job.capacity;
        spawn_start += job.spawn;
    }
    (out, start, spawn_start)
}

/// Workgroups for `threads`, folded into two dimensions past the per-dimension limit.
fn groups(threads: u32) -> (u32, u32) {
    let groups = threads.div_ceil(WORKGROUP).max(1);
    if groups <= MAX_GROUPS {
        (groups, 1)
    } else {
        (MAX_GROUPS, groups.div_ceil(MAX_GROUPS))
    }
}

fn dispatch(encoder: &mut CommandEncoder, pipeline: PipelineHandle, threads: u32) {
    if threads == 0 {
        return;
    }
    let (x, y) = groups(threads);
    encoder.set_pipeline(pipeline);
    encoder.dispatch(x, y, 1);
}

fn range(buffer: Buffer, offset: u64, size: u64) -> BindingResource {
    BindingResource::Buffer {
        buffer,
        offset,
        size: Some(size),
    }
}

fn view_group(layout: BindGroupLayout, buffer: Buffer) -> BindGroupDesc {
    BindGroupDesc::sequential(
        "renderer.view",
        layout,
        vec![BindingResource::buffer(buffer)],
    )
}

/// The most heap pages a device can hold. The particle buffer is bound whole, so it must fit
/// in one storage binding (`DeviceCaps::max_storage_buffer_binding_size`) and one buffer, and
/// the sort takes at most 2^24 particles. `vfx.heap_mb` asks for less than this on most GPUs.
pub fn heap_page_limit(storage_binding_bytes: u64, buffer_bytes: u64) -> u32 {
    let page_bytes = PAGE_PARTICLES as u64 * PARTICLE_BYTES;
    let bound = storage_binding_bytes.min(buffer_bytes) / page_bytes;
    let sorted = (1u64 << MAX_SORT_LOG2) / PAGE_PARTICLES as u64;
    bound.min(sorted).clamp(1, u32::MAX as u64) as u32
}

fn sort_stages(n: u32) -> Vec<(u32, u32)> {
    let mut stages = Vec::new();
    let mut k = 2;
    while k <= n {
        let mut j = k / 2;
        while j > 0 {
            stages.push((j, k));
            j /= 2;
        }
        k *= 2;
    }
    stages
}

impl RenderFeature for VfxFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Blends particles over the lit HDR.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Translucency,
            SCENE_HDR,
            UseKind::Modify,
        )]
    }

    /// Moves attached effects and reconciles `Emitter` entities, on the game thread.
    fn extract(&mut self, world: &euc_ecs::World, _out: &mut euc_renderer::RenderWorld) {
        self.lock().world.sync_ecs(world);
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let compute = ShaderStages::COMPUTE;
        let entry = BindGroupLayoutEntry::new;
        let sim_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vfx.simulate",
            vec![
                entry(0, compute, BindingType::STORAGE_READ),
                entry(1, compute, BindingType::STORAGE_READ),
                entry(2, compute, BindingType::STORAGE_RW),
                entry(3, compute, BindingType::STORAGE_RW),
                entry(4, compute, BindingType::STORAGE_RW),
                entry(5, compute, BindingType::UniformBuffer),
                entry(6, compute, BindingType::DEPTH_2D),
                entry(7, compute, BindingType::TEXTURE_2D_UNFILTERED),
            ],
        ))?;
        let gather_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vfx.gather",
            vec![
                entry(0, compute, BindingType::STORAGE_READ),
                entry(1, compute, BindingType::STORAGE_READ),
                entry(2, compute, BindingType::STORAGE_RW),
                entry(3, compute, BindingType::STORAGE_RW),
                entry(4, compute, BindingType::UniformBuffer),
            ],
        ))?;
        let vertex = ShaderStages::VERTEX;
        let draw_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vfx.draw",
            vec![
                entry(0, vertex, BindingType::STORAGE_READ),
                entry(1, vertex, BindingType::STORAGE_READ),
                entry(2, vertex, BindingType::STORAGE_READ),
                entry(3, vertex, BindingType::STORAGE_READ),
                entry(4, ShaderStages::FRAGMENT, BindingType::DEPTH_2D),
                entry(5, vertex, BindingType::UniformBuffer),
            ],
        ))?;
        let view_layout = ctx.view_layout;
        let sim_source = format!("{VIEW_WGSL}{COMMON_WGSL}{SIM_WGSL}");
        let gather_source = format!("{VIEW_WGSL}{COMMON_WGSL}{GATHER_WGSL}");
        let draw_source = format!("{VIEW_WGSL}{COMMON_WGSL}{DRAW_WGSL}{OVERDRAW_WGSL}");
        let debug_source = format!("{VIEW_WGSL}{DEBUG_WGSL}");
        let compute_pipeline = |source: &str, entry: &str, layout: BindGroupLayout| {
            ready_pipeline(
                device,
                ctx.shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: format!("vfx.{entry}"),
                    shader: ctx.shaders.stage(source, entry),
                    layouts: vec![view_layout, layout],
                    push_constant_bytes: 0,
                }),
            )
        };
        let reset = compute_pipeline(&sim_source, "reset", sim_layout)?;
        let update = compute_pipeline(&sim_source, "update", sim_layout)?;
        let reserve = compute_pipeline(&sim_source, "reserve", sim_layout)?;
        let spawn = compute_pipeline(&sim_source, "spawn", sim_layout)?;
        let clear = compute_pipeline(&gather_source, "clear", gather_layout)?;
        let gather = compute_pipeline(&gather_source, "gather", gather_layout)?;
        let sort = compute_pipeline(&gather_source, "sort", gather_layout)?;
        let mut desc =
            GraphicsPipelineDesc::new("vfx.sprites", ctx.shaders.stage(&draw_source, "vs_sprite"));
        desc.fragment = Some(ctx.shaders.stage(&draw_source, "fs_sprite"));
        desc.layouts = vec![view_layout, draw_layout];
        let mut target = ColorTarget::new(Format::Rgba16Float);
        target.blend = Some(BlendMode::Premultiplied);
        desc.color_targets = vec![target];
        desc.raster = RasterState {
            cull: CullMode::None,
            ..RasterState::default()
        };
        let draw = ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc.clone()))?;
        desc.label = "vfx.overdraw".into();
        desc.fragment = Some(ctx.shaders.stage(&draw_source, "fs_overdraw"));
        let overdraw = ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        let debug_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vfx.debug",
            vec![entry(0, vertex, BindingType::STORAGE_READ)],
        ))?;
        let debug_pipeline = |label: &str, topology: PrimitiveTopology| {
            let mut desc =
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(&debug_source, "vs_debug"));
            desc.fragment = Some(ctx.shaders.stage(&debug_source, "fs_debug"));
            desc.layouts = vec![view_layout, debug_layout];
            desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
            desc.raster = RasterState {
                topology,
                cull: CullMode::None,
                ..RasterState::default()
            };
            ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let debug_lines = debug_pipeline("vfx.debug_lines", PrimitiveTopology::LineList)?;
        let debug_quads = debug_pipeline("vfx.debug_panel", PrimitiveTopology::TriangleList)?;
        let upload = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let jobs = device.create_buffer(&BufferDesc::new(
            "vfx.jobs",
            JOB_REGION * MAX_STEPS_PER_FRAME,
            upload,
        ))?;
        let draw_jobs =
            device.create_buffer(&BufferDesc::new("vfx.draw_jobs", JOB_REGION, upload))?;
        let steps = device.create_buffer(&BufferDesc::new(
            "vfx.steps",
            UNIFORM_REGION * MAX_STEPS_PER_FRAME,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let dummy_depth = device.create_texture(&TextureDesc::d2(
            "vfx.no_depth",
            1,
            1,
            Format::Depth32Float,
            TextureUsage::SAMPLED,
        ))?;
        let dummy_normal = device.create_texture(&TextureDesc::d2(
            "vfx.no_normal",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED,
        ))?;
        self.timings.create(device, &[SIM_PASS, DRAW_PASS]);
        let caps = device.caps();
        let limit = heap_page_limit(caps.max_storage_buffer_binding_size, caps.max_buffer_size);
        self.lock().world.set_page_limit(limit);
        self.gpu = Some(Gpu {
            view_layout,
            sim_layout,
            gather_layout,
            draw_layout,
            reset,
            update,
            reserve,
            spawn,
            clear,
            gather,
            sort,
            draw,
            overdraw,
            debug_layout,
            debug_lines,
            debug_quads,
            jobs,
            steps,
            draw_jobs,
            params: None,
            dummy_depth,
            dummy_normal,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = self.gpu.as_mut() else {
            return Ok(());
        };
        let device = ctx.device;
        let mut guard = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = &mut *guard;
        state.origin = ctx.scene.origin();
        // The heap is made the first time an effect runs, so scenes without effects pay nothing.
        let generation = state.world.heap_generation();
        let stale = state
            .heap
            .as_ref()
            .is_some_and(|h| h.generation != generation);
        if stale {
            if let Some(old) = state.heap.take() {
                for buffer in [old.particles, old.dead, old.page_params, old.counters] {
                    device.destroy_buffer(buffer);
                }
            }
            state.sim_origin = None;
            state.draw_count = 0;
        }
        if state.heap.is_none() && state.world.stats().running > 0 {
            let slots = state.world.heap_pages() as u64 * PAGE_PARTICLES as u64;
            let storage = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
            let particles = device.create_buffer(&BufferDesc::new(
                "vfx.particles",
                slots * PARTICLE_BYTES,
                storage,
            ))?;
            let dead = device.create_buffer(&BufferDesc::new("vfx.free", slots * 4, storage))?;
            let page_params = device.create_buffer(&BufferDesc::new(
                "vfx.page_params",
                state.world.heap_pages() as u64 * 4,
                storage,
            ))?;
            let counters = device.create_buffer(&BufferDesc::new(
                "vfx.counters",
                MAX_RECORDS as u64 * 16,
                storage,
            ))?;
            state.heap = Some(Heap {
                particles,
                dead,
                page_params,
                counters,
                generation,
            });
        }
        let params = state.world.emitter_params();
        if !params.is_empty() && gpu.params.is_none_or(|(_, n)| n != params.len()) {
            let bytes: Vec<u8> = params.iter().flat_map(|p| float_bytes(p)).collect();
            let size = (params.len() * EMITTER_PARAMS_BYTES) as u64;
            let buffer = device.create_buffer(&BufferDesc::new(
                "vfx.params",
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            device.write_buffer(buffer, 0, &bytes)?;
            if let Some((old, _)) = gpu.params.replace((buffer, params.len())) {
                device.destroy_buffer(old);
            }
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else { return };
        if view.kind == ViewKind::Shadow {
            return;
        }
        let Some((params, _)) = gpu.params else {
            return;
        };
        let new_frame = self.culled_frame != Some(ctx.frame);
        self.culled_frame = Some(ctx.frame);
        let heap = {
            let mut state = self.lock();
            if self.simulated_frame != Some(ctx.frame) {
                state.world.set_camera(view.position);
            }
            if new_frame {
                state.frusta.clear();
            }
            let origin = state.origin;
            state.frusta.push(ViewFrustum {
                origin,
                planes: view.view_proj(origin).frustum_planes(),
            });
            state
                .heap
                .as_ref()
                .map(|h| (h.particles, h.dead, h.page_params, h.counters))
        };
        let Some((particles, dead, page_params, counters)) = heap else {
            return;
        };
        let view_layout = gpu.view_layout;
        let timings = self.timings.clone();

        if self.simulated_frame != Some(ctx.frame) {
            self.simulated_frame = Some(ctx.frame);
            let shared = self.shared.clone();
            let (sim_layout, jobs_buffer, steps_buffer, draw_jobs) =
                (gpu.sim_layout, gpu.jobs, gpu.steps, gpu.draw_jobs);
            let (reset, update, reserve, spawn) = (gpu.reset, gpu.update, gpu.reserve, gpu.spawn);
            let (dummy_depth, dummy_normal) = (gpu.dummy_depth, gpu.dummy_normal);
            let timings = timings.clone();
            graph.add_pass(
                SIM_PASS,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    let depth = pass.texture(GBUFFER_DEPTH);
                    let normal = pass.texture(GBUFFER_NORMAL);
                    for t in [depth, normal].into_iter().flatten() {
                        pass.read_texture(t, TextureRead::Sampled);
                    }
                    pass.side_effect();
                    Box::new(move |ctx| {
                        let Some(view_buffer) = ctx.view_uniforms() else {
                            return;
                        };
                        let depth_tex = depth.and_then(|t| ctx.texture(t));
                        let normal_tex = normal.and_then(|t| ctx.texture(t));
                        let collide = depth_tex.is_some() && normal_tex.is_some();
                        let device = ctx.device;
                        let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
                        let state = &mut *guard;
                        let steps_now = ctx.frame.time.max(0.0) as f64 * STEP_HZ as f64;
                        let target = (steps_now + 1e-4).floor() as u64;
                        if target > state.world.step_count() + MAX_STEPS_PER_FRAME {
                            state.world.skip_to(target - MAX_STEPS_PER_FRAME);
                        }
                        let steps = target.saturating_sub(state.world.step_count());
                        let last = state.world.step_count() + steps;
                        state.since_step =
                            ((steps_now - last as f64).max(0.0) / STEP_HZ as f64) as f32;
                        if steps == 0 {
                            return;
                        }
                        let frusta = std::mem::take(&mut state.frusta);
                        state.world.set_views(frusta.clone());
                        state.frusta = frusta;
                        let origin = state.origin;
                        let shift = state
                            .sim_origin
                            .map_or(Vec3::ZERO, |old| old.relative_to(origin));
                        state.sim_origin = Some(origin);
                        let dt = 1.0 / STEP_HZ as f32;
                        let mut plans = Vec::new();
                        for s in 0..steps {
                            let jobs = state.world.plan_step();
                            let (bytes, update_total, spawn_total) = encode_jobs(&jobs, origin);
                            let count = jobs.len() as u32;
                            if count > 0 {
                                let _ = device.write_buffer(jobs_buffer, s * JOB_REGION, &bytes);
                            }
                            let shift = if s == 0 { shift } else { Vec3::ZERO };
                            let mut uniform =
                                bytes_of(&[count, update_total, spawn_total, collide as u32]);
                            uniform.extend(float_bytes(&[shift.x, shift.y, shift.z, dt]));
                            let _ = device.write_buffer(steps_buffer, s * UNIFORM_REGION, &uniform);
                            plans.push((count, update_total, spawn_total));
                        }
                        // What the views draw: the last step's emitters, and each heap page's
                        // parameter block.
                        let drawn: Vec<StepJob> = state
                            .world
                            .last_jobs()
                            .iter()
                            .filter(|job| job.drawn)
                            .copied()
                            .collect();
                        let (bytes, total, _) = encode_jobs(&drawn, origin);
                        if !drawn.is_empty() {
                            let _ = device.write_buffer(draw_jobs, 0, &bytes);
                            let mut pages = vec![0u32; state.world.heap_pages() as usize];
                            for job in &drawn {
                                let first = (job.base / PAGE_PARTICLES) as usize;
                                let count = job.capacity.div_ceil(PAGE_PARTICLES) as usize;
                                for page in pages.iter_mut().skip(first).take(count) {
                                    *page = job.params;
                                }
                            }
                            let _ = device.write_buffer(page_params, 0, &bytes_of(&pages));
                        }
                        state.draw_count = drawn.len() as u32;
                        state.draw_total = total;
                        drop(guard);

                        let mut desc = ComputePassDesc::new(SIM_PASS);
                        desc.timestamps = timings.pass(SIM_PASS);
                        let encoder = &mut *ctx.encoder;
                        encoder.begin_compute_pass(&desc);
                        encoder.bind_transient(0, &view_group(view_layout, view_buffer));
                        for (s, (count, update_total, spawn_total)) in plans.into_iter().enumerate()
                        {
                            if count == 0 {
                                continue;
                            }
                            let s = s as u64;
                            encoder.bind_transient(
                                1,
                                &BindGroupDesc::sequential(
                                    "vfx.simulate",
                                    sim_layout,
                                    vec![
                                        range(jobs_buffer, s * JOB_REGION, JOB_REGION),
                                        BindingResource::buffer(params),
                                        BindingResource::buffer(particles),
                                        BindingResource::buffer(dead),
                                        BindingResource::buffer(counters),
                                        range(steps_buffer, s * UNIFORM_REGION, UNIFORM_REGION),
                                        BindingResource::Texture(depth_tex.unwrap_or(dummy_depth)),
                                        BindingResource::Texture(
                                            normal_tex.unwrap_or(dummy_normal),
                                        ),
                                    ],
                                ),
                            );
                            dispatch(encoder, reset, count);
                            dispatch(encoder, update, update_total);
                            dispatch(encoder, reserve, count);
                            dispatch(encoder, spawn, spawn_total);
                        }
                        encoder.end_compute_pass();
                        timings.resolve(encoder, SIM_PASS);
                    })
                },
            );
        }

        if graph.texture(SCENE_HDR).is_none() {
            return;
        }
        let shared = self.shared.clone();
        let (gather_layout, draw_layout, draw_jobs) =
            (gpu.gather_layout, gpu.draw_layout, gpu.draw_jobs);
        let (clear, gather, sort, draw) = (gpu.clear, gpu.gather, gpu.sort, gpu.draw);
        let (overdraw, debug_layout) = (gpu.overdraw, gpu.debug_layout);
        let (debug_lines, debug_quads) = (gpu.debug_lines, gpu.debug_quads);
        let dummy_depth = gpu.dummy_depth;
        let timed = self.timed_frame != Some(ctx.frame);
        if timed {
            self.timed_frame = Some(ctx.frame);
        }
        let view_id = view.id;
        graph.add_pass(
            DRAW_PASS,
            InsertionPoint::Translucency,
            PassKind::Raster,
            move |pass| {
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                let depth = pass.texture(GBUFFER_DEPTH);
                if let Some(t) = depth {
                    pass.read_texture(t, TextureRead::Sampled);
                }
                Box::new(move |ctx| {
                    let Some(view_buffer) = ctx.view_uniforms() else {
                        return;
                    };
                    let device = ctx.device;
                    let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
                    let state = &mut *guard;
                    let (count, total) = (state.draw_count, state.draw_total);
                    let since = state.since_step;
                    let debug = state.debug;
                    let overlay = debug_overlay(device, state, debug);
                    if (count == 0 || total == 0) && overlay.is_none() {
                        return;
                    }
                    let sprites = if count == 0 || total == 0 {
                        None
                    } else {
                        let n = total.next_power_of_two().max(2);
                        let Some(bufs) = view_buffers(device, &mut state.views, view_id, n) else {
                            return;
                        };
                        let stages = sort_stages(n);
                        let mut uniform = Vec::with_capacity((stages.len() + 1) * 256);
                        for (j, k) in std::iter::once((0, 0)).chain(stages.iter().copied()) {
                            let mut region = bytes_of(&[count, total, n, 0, j, k, 0, 0]);
                            region.extend(float_bytes(&[since, 1.0 / STEP_HZ as f32, 0.0, 0.0]));
                            region.resize(UNIFORM_REGION as usize, 0);
                            uniform.extend(region);
                        }
                        let _ = device.write_buffer(bufs.uniforms, 0, &uniform);
                        Some((bufs.entries, bufs.args, bufs.uniforms, n, stages))
                    };
                    drop(guard);
                    let depth_tex = depth.and_then(|t| ctx.texture(t)).unwrap_or(dummy_depth);
                    if timed {
                        timings.begin(ctx.encoder, DRAW_PASS);
                    }
                    if let Some((entries, args, uniforms, n, stages)) = &sprites {
                        let (entries, args, uniforms, n) = (*entries, *args, *uniforms, *n);
                        let encoder = &mut *ctx.encoder;
                        encoder.begin_compute_pass(&ComputePassDesc::new("vfx.sort"));
                        encoder.bind_transient(0, &view_group(view_layout, view_buffer));
                        let group = |offset: u64| {
                            BindGroupDesc::sequential(
                                "vfx.gather",
                                gather_layout,
                                vec![
                                    BindingResource::buffer(draw_jobs),
                                    BindingResource::buffer(particles),
                                    BindingResource::buffer(entries),
                                    BindingResource::buffer(args),
                                    range(uniforms, offset, UNIFORM_REGION),
                                ],
                            )
                        };
                        encoder.bind_transient(1, &group(0));
                        dispatch(encoder, clear, n);
                        dispatch(encoder, gather, total);
                        for s in 0..stages.len() as u64 {
                            encoder.bind_transient(1, &group((s + 1) * UNIFORM_REGION));
                            dispatch(encoder, sort, n);
                        }
                        encoder.end_compute_pass();
                    }
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    if let Some((entries, args, uniforms, _, _)) = sprites {
                        let pipeline = if debug == VfxDebugView::Overdraw {
                            overdraw
                        } else {
                            draw
                        };
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder
                            .bind_transient(0, &view_group(view_layout, view_buffer));
                        ctx.encoder.bind_transient(
                            1,
                            &BindGroupDesc::sequential(
                                "vfx.draw",
                                draw_layout,
                                vec![
                                    BindingResource::buffer(params),
                                    BindingResource::buffer(particles),
                                    BindingResource::buffer(entries),
                                    BindingResource::buffer(page_params),
                                    BindingResource::Texture(depth_tex),
                                    range(uniforms, 0, UNIFORM_REGION),
                                ],
                            ),
                        );
                        ctx.encoder.draw_indirect(args, 0);
                    }
                    if let Some((buffer, vertices)) = overlay {
                        let pipeline = if debug == VfxDebugView::Budgets {
                            debug_quads
                        } else {
                            debug_lines
                        };
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder
                            .bind_transient(0, &view_group(view_layout, view_buffer));
                        ctx.encoder.bind_transient(
                            1,
                            &BindGroupDesc::sequential(
                                "vfx.debug",
                                debug_layout,
                                vec![BindingResource::buffer(buffer)],
                            ),
                        );
                        ctx.encoder.draw(vertices, 1, 0, 0);
                    }
                    ctx.end_render_pass();
                    if timed {
                        timings.end(ctx.encoder, DRAW_PASS);
                        timings.resolve(ctx.encoder, DRAW_PASS);
                    }
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        FEATURE_SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let mut state = self.lock();
        if key == DEBUG_VIEW {
            let view = match value {
                SettingValue::Text(name) => VfxDebugView::from_setting(name),
                _ => None,
            };
            return match view {
                Some(view) => {
                    state.debug = view;
                    true
                }
                None => false,
            };
        }
        let mut settings = state.world.settings().clone();
        if !settings.apply(key, value) {
            return false;
        }
        state.world.set_settings(settings);
        true
    }

    fn set_quality(&mut self, tier: QualityTier) {
        let tier = match tier {
            QualityTier::Low => VfxTier::Low,
            QualityTier::Medium => VfxTier::Medium,
            QualityTier::High => VfxTier::High,
            _ => VfxTier::Ultra,
        };
        let mut state = self.lock();
        let mut settings = state.world.settings().clone();
        settings.tier = tier;
        state.world.set_settings(settings);
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let state = self.lock();
        let stats = state.world.stats();
        vec![
            ("effects", stats.running as u64),
            ("pages_used", stats.pages_used as u64),
            ("steps", stats.steps),
            ("drawn_capacity", state.draw_total as u64),
        ]
    }
}

/// Writes the overlay's vertices for this frame; returns the buffer and vertex count, or
/// `None` when nothing is drawn.
fn debug_overlay(
    device: &Device,
    state: &mut Shared,
    debug: VfxDebugView,
) -> Option<(Buffer, u32)> {
    let floats = match debug {
        VfxDebugView::Off | VfxDebugView::Overdraw => return None,
        VfxDebugView::EmitterBounds => bounds_lines(&state.world.emitter_bounds(), state.origin),
        VfxDebugView::Budgets => {
            budget_panel(&budget_rows(&state.world.stats(), &state.world.budgets()))
        }
    };
    let vertices = (floats.len() / VERTEX_FLOATS) as u64;
    if vertices == 0 {
        return None;
    }
    if state.debug_vertices.is_none_or(|(_, cap)| cap < vertices) {
        let cap = vertices.next_power_of_two().max(64);
        let buffer = device
            .create_buffer(&BufferDesc::new(
                "vfx.debug_vertices",
                cap * VERTEX_FLOATS as u64 * 4,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
            .ok()?;
        if let Some((old, _)) = state.debug_vertices.replace((buffer, cap)) {
            device.destroy_buffer(old);
        }
    }
    let (buffer, _) = state.debug_vertices?;
    device.write_buffer(buffer, 0, &float_bytes(&floats)).ok()?;
    Some((buffer, vertices as u32))
}

/// The view's gather and sort buffers, grown to hold `n` entries.
fn view_buffers<'a>(
    device: &Device,
    views: &'a mut HashMap<ViewId, ViewBuffers>,
    view: ViewId,
    n: u32,
) -> Option<&'a mut ViewBuffers> {
    let storage = BufferUsage::STORAGE | BufferUsage::COPY_DST;
    let bufs = match views.entry(view) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(slot) => {
            let args = device
                .create_buffer(&BufferDesc::new(
                    "vfx.args",
                    16,
                    storage | BufferUsage::INDIRECT,
                ))
                .ok()?;
            let uniforms = device
                .create_buffer(&BufferDesc::new(
                    "vfx.sort_stages",
                    (MAX_SORT_STAGES + 1) * UNIFORM_REGION,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                ))
                .ok()?;
            let entries = device
                .create_buffer(&BufferDesc::new("vfx.sorted", n as u64 * 8, storage))
                .ok()?;
            slot.insert(ViewBuffers {
                entries,
                entry_capacity: n,
                args,
                uniforms,
            })
        }
    };
    if bufs.entry_capacity < n {
        let entries = device
            .create_buffer(&BufferDesc::new("vfx.sorted", n as u64 * 8, storage))
            .ok()?;
        device.destroy_buffer(std::mem::replace(&mut bufs.entries, entries));
        bufs.entry_capacity = n;
    }
    Some(bufs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SETTING_KEYS;

    #[test]
    fn the_feature_applies_every_settings_key_and_the_debug_view() {
        assert_eq!(&FEATURE_SETTINGS[..SETTING_KEYS.len()], SETTING_KEYS);
        assert_eq!(FEATURE_SETTINGS.last(), Some(&DEBUG_VIEW));
        let mut feature = VfxFeature::new();
        let vfx = feature.vfx();
        assert!(feature.apply_setting(DEBUG_VIEW, &SettingValue::Text("overdraw".into())));
        assert_eq!(vfx.debug_view(), VfxDebugView::Overdraw);
        assert!(!feature.apply_setting(DEBUG_VIEW, &SettingValue::Text("lens".into())));
        assert!(!feature.apply_setting(DEBUG_VIEW, &SettingValue::Int(1)));
        assert_eq!(vfx.debug_view(), VfxDebugView::Overdraw);
    }

    #[test]
    fn interpolation_reaches_the_next_step() {
        let dt = 1.0 / STEP_HZ as f32;
        let (x, v) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(6.0, 0.0, 0.0));
        let g = Vec3::new(0.0, -9.81, 0.0);
        assert_eq!(interpolated_position(x, v, g, 0.5, 0.0), x);
        // At one step it is where the update kernel puts the particle.
        let next = (v + g * dt) * (1.0 - 0.5 * dt);
        let full = interpolated_position(x, v, g, 0.5, dt);
        assert!((full - (x + next * dt)).length() < 1e-6);
        let half = interpolated_position(x, v, g, 0.5, dt * 0.5);
        assert!((half - (x + full) * 0.5).length() < 1e-6);
    }

    #[test]
    fn the_heap_grows_with_the_storage_binding_limit() {
        let page = PAGE_PARTICLES as u64 * PARTICLE_BYTES;
        // The WebGPU default binding of 128 MiB holds 682 pages.
        assert_eq!(heap_page_limit(128 << 20, 2 << 30), 682);
        // A 2 GiB binding holds the 384 MB the Ultra tier asks for; a smaller buffer limit wins.
        assert_eq!(heap_page_limit(2 << 30, 4 << 30), 4096);
        assert_eq!(
            heap_page_limit(2 << 30, 256 << 20),
            (256 << 20) / page as u32
        );
        // The sort's 2^24 particles cap it, and a tiny device still gets a page.
        assert_eq!(heap_page_limit(u64::MAX, u64::MAX), 4096);
        assert_eq!(heap_page_limit(0, u64::MAX), 1);
        let ultra = crate::VfxSettings {
            heap_mb: 384,
            ..Default::default()
        }
        .heap_pages();
        assert!(ultra > heap_page_limit(128 << 20, 2 << 30));
        assert!(ultra < heap_page_limit(1 << 30, 2 << 30));
    }
}
