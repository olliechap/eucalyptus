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
//! Each view's sprites draw in the renderer's translucency queue (VFX-26), ordered with glass
//! and every other translucent source. Every sprite draws through the material system's
//! particle domain: VFX registers its sprite stage ([`crate::sprite`]) and each emitter draws
//! its `Sprite` material, or VFX's soft dot in its blend. At build the view submits one queue
//! item per visible emitter at its bounds' centre, batched by its draw ([`crate::draw`]); the
//! queue orders the items with every other source's and merges neighbours with the same draw
//! where nothing falls between, and each of VFX's spans is one run. `vfx.draw`, a compute pass
//! before the queue's, gathers live particles keyed by run and distance, sorts them with a
//! bitonic sort and writes each run's indirect draw; the queue's pass then draws each span with
//! one indirect draw into `scene.hdr` with premultiplied blending. Lit materials light each
//! sprite corner from the renderer's forward lighting (LitPerPixel ones each pixel, except on
//! `vfx.tier` Low); a view with no lit run reads none of it.
//! Sprites fade near opaque depth (soft particles) and hide behind it: they sample the scene
//! depth, which the queue's pass also holds as its read-only depth attachment.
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
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_materials::{
    particle_inputs_group, particle_inputs_layout_desc, particle_lit_inputs_group,
    particle_lit_inputs_layout_desc, particle_volume_inputs_group,
    particle_volume_inputs_layout_desc, MaterialDomain, MaterialInstance, MaterialRuntime,
    ParticleInputs, ParticleStageId, SharedRuntime, FORWARD_WGSL, MAX_INSTANCE_DEPTH,
    PARTICLE_DEPTH, PARTICLE_VARYING_WGSL,
};
use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, FORWARD_VOLUME_WGSL, MEDIA_WGSL, VIEW_WGSL};
use euc_renderer::{
    media_layout_entries, rain_layout_entries, BuildContext, ForwardFogReads, ForwardLightReads,
    ForwardVolumeReads, GraphTextureDesc, InsertionPoint, Mat4Ext, MediaWrites, PassKind,
    PrepareContext, QualityTier, RainMap, RainReads, RenderError, RenderFeature, RenderGraph,
    ResourceUse, SortView, TextureRead, TranslucentItem, TranslucentLayer, TranslucentOrdered,
    TranslucentSetup, UseKind, View, ViewId, ViewKind, GBUFFER_DEPTH, GBUFFER_NORMAL,
    RAIN_OCCLUSION, RAIN_OCCLUSION_WGSL, SCENE_HDR, TRANSLUCENT_QUEUE,
};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget,
    CommandEncoder, ComputePassDesc, ComputePipelineDesc, CullMode, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, PrimitiveTopology, RasterState,
    RhiError, ShaderStages, StoreOp, Texture, TextureDesc, TextureUsage,
};

use crate::attach::{AttachReport, SpawnVfx};
use crate::collision::{SceneField, VfxCollisionQuery, SCENE_FIELD_CELLS, SCENE_FIELD_CELL_M};
use crate::debug::{
    bounds_lines, budget_panel, budget_rows, VfxDebugView, DEBUG_VIEW, DEBUG_WGSL, OVERDRAW_WGSL,
    VERTEX_FLOATS,
};
use crate::draw::RIBBON_SLOT;
use crate::draw::{
    plan_groups, plan_runs, runs_from_spans, DrawKey, QueueGroups, RunInput, SpanRuns,
    MAX_DRAW_RUNS, NO_SLOT,
};
use crate::fog_media::{
    head_bytes, job_bytes, MediaRun, FOG_MEDIA_HEAD_BYTES, FOG_MEDIA_JOB_BYTES,
    FOG_MEDIA_MAX_FROXELS, FOG_MEDIA_PASS, FOG_MEDIA_WGSL,
};
use crate::renderers::{
    default_instance_name, default_materials, mesh_tables_wgsl, renderer_stage, unlit_entry,
    BEAM_STAGE_WGSL, MESH_STAGE_WGSL, RIBBON_STAGE_WGSL, VERTICES,
};
use crate::settings::VfxTier;
use crate::sprite::{
    default_sprite_materials, stage_layout, SPRITE_STAGE_WGSL, STAGE_PRELUDE_WGSL,
};
use crate::timing::PassTimings;
use crate::weather::VfxWind;
use crate::world::{
    EmitterBounds, StepJob, StopMode, VfxBudgets, VfxInstanceId, VfxInstanceInfo, VfxStats,
    VfxSystemId, VfxWorld, ViewFrustum, MAX_RECORDS, PAGE_PARTICLES, PARTICLE_BYTES,
};
use crate::{VfxError, VfxSettings};
use euc_vfx_graph::{SpriteBlend, VfxRenderer, VfxSystem, EMITTER_PARAMS_BYTES, STEP_HZ};

/// Most fixed steps one frame simulates. A frame further behind skips the rest of the time.
pub const MAX_STEPS_PER_FRAME: u64 = 8;

/// [`SETTING_KEYS`] and `vfx.debug_view`: every key the feature applies.
const FEATURE_SETTINGS: &[&str] = &[
    "vfx.tier",
    "vfx.heap_mb",
    "vfx.decal_pool",
    "vfx.budget.weapons.particles",
    "vfx.budget.impacts.particles",
    "vfx.budget.explosions.particles",
    "vfx.budget.ambient.particles",
    "vfx.budget.weather.particles",
    "vfx.budget.cinematic.particles",
    "vfx.competitive_smoke_floor",
    "vfx.occluding_particles",
    "vfx.cpu_collision_queries",
    DEBUG_VIEW,
];

const SIM_PASS: &str = "vfx.simulate";
const DRAW_PASS: &str = "vfx.draw";
/// Occluding effects' particles paint their own target (VFX-11 rule 3).
const SMOKE_PAINT_PASS: &str = "vfx.smoke_paint";
/// The smoke composite over the scene, an `After` item of the translucency queue, so after every
/// translucent object (VFX-11 rules 2 and 3, VFX-26).
const SMOKE_COMPOSITE_SOURCE: &str = "vfx.smoke_composite";
/// The debug overlay's queue source, after the smoke.
const DEBUG_SOURCE: &str = "vfx.debug";
/// Ties of VFX's `After` items: the smoke composite, then the debug overlay.
const AFTER_SMOKE: u64 = 0;
const AFTER_DEBUG: u64 = 1;
/// The transient target occluding effects' particles paint.
const SMOKE_PAINT: &str = "vfx.smoke_paint";
const JOB_STRIDE: u64 = 80;
const JOB_REGION: u64 = MAX_RECORDS as u64 * JOB_STRIDE;
const UNIFORM_REGION: u64 = 256;
/// Most dispatch groups one step runs: an effect with a fused kernel is a group of its own, and
/// every other job shares one group on the shared kernel.
pub const MAX_SIM_GROUPS: usize = 32;
/// A step's jobs, each group's starting on a storage-offset boundary.
const STEP_JOB_REGION: u64 =
    (JOB_REGION + MAX_SIM_GROUPS as u64 * UNIFORM_REGION).next_multiple_of(UNIFORM_REGION);
/// The bitonic sort orders up to 2^`MAX_SORT_LOG2` particles per view.
const MAX_SORT_LOG2: u64 = 24;
const MAX_SORT_STAGES: u64 = MAX_SORT_LOG2 * (MAX_SORT_LOG2 + 1) / 2;
/// Where in a view's uniform buffer the sprite stage's `VfxDraw` is: after the sort stages.
const DRAW_REGION: u64 = (MAX_SORT_STAGES + 1) * UNIFORM_REGION;
/// `vfx.run_args`: a header (the gathered total), then one indirect draw per run.
const RUN_ARGS_BYTES: u64 = (1 + MAX_DRAW_RUNS as u64) * 16;
const WORKGROUP: u32 = 64;
/// One instance's user block (VFX-18): `MAX_USER_PARAMS` `vec4<f32>`.
const USER_ENTRY_BYTES: u64 = crate::MAX_USER_PARAMS as u64 * 16;
const MAX_GROUPS: u32 = 65_535;

pub(crate) const COMMON_WGSL: &str = r#"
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
    flipbook: vec4<f32>,
    sprite: vec4<f32>,
    renderer: vec4<f32>,
    // x: follows the wind, y: its response per second, z: its gust share; w: how far from the
    // origin's height a surface rain meets may be to start on, 0 for anywhere (VFX-23).
    wind: vec4<f32>,
    // xyz: the wrap box's half-extents, w: wraps.
    wrap: vec4<f32>,
};
fn linear_id(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.x + id.y * groups.x * 64u;
}
"#;

/// The simulation's entry points and helpers. It calls `vfx_init` and `vfx_update`, which the
/// shared kernel ([`SHARED_KERNEL_WGSL`]) or an effect's fused kernel
/// ([`euc_vfx_graph::compile_kernel`]) defines.
const SIM_WGSL: &str = r#"
struct Step {
    counts: vec4<u32>,
    shift: vec4<f32>,
    // The wind in m/s (VFX-12); w is non-zero when the wind volume holds it instead.
    wind: vec4<f32>,
    // The wind volume's minimum corner in simulation space, and texels per metre.
    wind_min: vec4<f32>,
    wind_scale: vec4<f32>,
    // The scene field (VFX-20): its first cell's corner in simulation space (x, z), the cell
    // size, and the cells along a side (0 with no field).
    field: vec4<f32>,
    // The first cell's texel.
    field_base: vec4<u32>,
};
@group(1) @binding(0) var<storage, read> jobs: array<Job>;
@group(1) @binding(1) var<storage, read> params: array<Emitter>;
@group(1) @binding(2) var<storage, read_write> particles: array<Particle>;
@group(1) @binding(3) var<storage, read_write> dead: array<u32>;
@group(1) @binding(4) var<storage, read_write> counters: array<atomic<i32>>;
@group(1) @binding(5) var<uniform> sim_step: Step;
@group(1) @binding(6) var depth_tex: texture_depth_2d;
@group(1) @binding(7) var normal_tex: texture_2d<f32>;
// Instances' user blocks (VFX-18): `MAX_USER_PARAMS` vec4s per entry. A job's entry starts at
// the bits of its `origin.w`.
@group(1) @binding(8) var<storage, read> user_block: array<vec4<f32>>;
// The environment's wind volume: `[x, y, z, gust]` in m/s a texel, x fastest. Read with
// `textureLoad`, since 32-bit float textures do not filter everywhere.
@group(1) @binding(9) var wind_tex: texture_3d<f32>;
// The scene field (VFX-20): per cell the height of the highest surface below it, in simulation
// space, toroidally addressed; -1e30 for none.
@group(1) @binding(10) var scene_field: texture_2d<f32>;
// What rain cannot reach (ENV-34), as the view publishes it, or a map that covers nothing.
@group(1) @binding(11) var rain_map_tex: texture_2d<f32>;
@group(1) @binding(12) var<uniform> rain_params: RainParams;

// The field's uniforms, read once at the top of `update` before any thread returns, so no
// uniform load sits in a branch no thread may take (GEOM-27's lavapipe fault).
var<private> vfx_field: vec4<f32>;
var<private> vfx_field_base: vec2<u32>;
// Set by `collide_scene` to kill the particle this step.
var<private> vfx_killed: bool;

// The wind in m/s at `x` (VFX-12): the frame's one velocity, or the wind volume blended
// between its eight nearest texels and held at its edges; w is the gust, the share of the mean
// wind it adds, already in xyz.
fn vfx_wind_gust(x: vec3<f32>) -> vec4<f32> {
    if (sim_step.wind.w == 0.0) {
        return vec4<f32>(sim_step.wind.xyz, 0.0);
    }
    let top = vec3<f32>(textureDimensions(wind_tex)) - vec3<f32>(1.0);
    // Texel centres sit half a texel in from the corner.
    let g = clamp((x - sim_step.wind_min.xyz) * sim_step.wind_scale.xyz - vec3<f32>(0.5), vec3<f32>(0.0), top);
    let i0 = vec3<i32>(floor(g));
    let i1 = min(i0 + vec3<i32>(1), vec3<i32>(top));
    let f = g - floor(g);
    let c000 = textureLoad(wind_tex, vec3<i32>(i0.x, i0.y, i0.z), 0);
    let c100 = textureLoad(wind_tex, vec3<i32>(i1.x, i0.y, i0.z), 0);
    let c010 = textureLoad(wind_tex, vec3<i32>(i0.x, i1.y, i0.z), 0);
    let c110 = textureLoad(wind_tex, vec3<i32>(i1.x, i1.y, i0.z), 0);
    let c001 = textureLoad(wind_tex, vec3<i32>(i0.x, i0.y, i1.z), 0);
    let c101 = textureLoad(wind_tex, vec3<i32>(i1.x, i0.y, i1.z), 0);
    let c011 = textureLoad(wind_tex, vec3<i32>(i0.x, i1.y, i1.z), 0);
    let c111 = textureLoad(wind_tex, vec3<i32>(i1.x, i1.y, i1.z), 0);
    let near = mix(mix(c000, c100, f.x), mix(c010, c110, f.x), f.y);
    let far = mix(mix(c001, c101, f.x), mix(c011, c111, f.x), f.y);
    return mix(near, far, f.z);
}

fn vfx_wind(x: vec3<f32>) -> vec3<f32> {
    return vfx_wind_gust(x).xyz;
}

// The wind for a particle that takes `share` of the gust there on top of the air's own.
fn vfx_gust_wind(x: vec3<f32>, share: f32) -> vec3<f32> {
    let w = vfx_wind_gust(x);
    return w.xyz * max(1.0 + share * w.w, 0.0);
}

// Whether something keeps the rain off `x` (VFX-23): the topmost surface of its texel is over it.
fn vfx_covered(x: vec3<f32>) -> bool {
    return rain_surface(x.xz) > x.y + 0.1;
}

fn vfx_user_base(job: Job) -> u32 {
    return bitcast<u32>(job.origin.w);
}

fn vfx_user(base: u32, slot: u32) -> vec4<f32> {
    return user_block[base + slot];
}

const TAU: f32 = 6.2831853;
// The life of a particle that could not start where it should: never drawn, and its slot is
// free again at the next step. The spawn itself cannot free it, since other threads are still
// taking slots from the end of the list.
const STILLBORN: f32 = -2.0;

// What a kernel's `vfx_init` gives a new particle, in effect space.
struct VfxInit {
    pos: vec3<f32>,
    vel: vec3<f32>,
    life: f32,
    size: f32,
};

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

fn collide(x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, bounce: f32, friction: f32, dt: f32) {
    let clip = u_view.view_proj * vec4<f32>(*x, 1.0);
    // The render size: the depth may be allocated larger (POST-18). Read before any return.
    let size = u_view.viewport.xy;
    if (clip.w <= 0.0) { return; }
    let ndc = clip.xyz / clip.w;
    if (abs(ndc.x) >= 1.0 || abs(ndc.y) >= 1.0) { return; }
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
        *v = vt * (1.0 - friction) - n * vn * bounce;
    }
}

// Collides with the scene field (VFX-20): a particle that crossed its cell's surface this step
// lands on it, or dies with `kill`. One that was under the surface before the step (indoors) is
// left alone, so nothing is lifted through a roof.
fn collide_scene(x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, bounce: f32, friction: f32, kill: bool, dt: f32) {
    let n = vfx_field.w;
    if (n < 0.5) { return; }
    let c = floor(((*x).xz - vfx_field.xy) / vfx_field.z);
    if (c.x < 0.0 || c.y < 0.0 || c.x >= n || c.y >= n) { return; }
    let t = (vec2<u32>(c) + vfx_field_base) % vec2<u32>(u32(n));
    let h = textureLoad(scene_field, vec2<i32>(t), 0).x;
    let before = (*x).y - (*v).y * dt;
    if ((*x).y > h || before < h - 0.001) { return; }
    if (kill) {
        vfx_killed = true;
        return;
    }
    (*x).y = h;
    if ((*v).y < 0.0) {
        *v = vec3<f32>((*v).x * (1.0 - friction), -(*v).y * bounce, (*v).z * (1.0 - friction));
    }
}

@compute @workgroup_size(64)
fn update(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    vfx_field = sim_step.field;
    vfx_field_base = sim_step.field_base.xy;
    vfx_killed = false;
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
    let r = job.a.x * 4u;
    if (p.p1.w == STILLBORN) {
        particles[i] = Particle(p.p0, vec4<f32>(p.p1.xyz, -1.0), p.p2);
        let top = atomicAdd(&counters[r + 1u], 1);
        dead[job.a.y + u32(top)] = local;
        return;
    }
    if (p.p1.w <= 0.0) { return; }
    let dt = sim_step.shift.w;
    let age = p.p0.w + dt;
    if (age >= p.p1.w) {
        particles[i] = Particle(p.p0, vec4<f32>(p.p1.xyz, -1.0), p.p2);
        let top = atomicAdd(&counters[r + 1u], 1);
        dead[job.a.y + u32(top)] = local;
        return;
    }
    var x = p.p0.xyz + sim_step.shift.xyz;
    var v = p.p1.xyz;
    vfx_update(job, &x, &v, dt);
    // Under cover (VFX-23), whichever kernel moved it. A wrapped emitter's drop that met a
    // surface comes back in at the top of its box, as it would have through the bottom, so the
    // air over the surface stays as full as with no surface there. Under cover there too, it dies.
    if ((u32(params[job.a.w].collide.x) & 4u) != 0u) {
        let surface = rain_surface(x.xz);
        let covered = surface > x.y + 0.1;
        let wrap = params[job.a.w].wrap;
        if ((covered || vfx_killed) && wrap.w > 0.5 && surface > -1.0e8) {
            let past = max(surface - x.y, 0.0);
            x.y = job.origin.y + wrap.y - past;
            vfx_killed = vfx_covered(x);
        } else if (covered) {
            vfx_killed = true;
        }
    }
    if (vfx_killed) {
        particles[i] = Particle(vec4<f32>(x, age), vec4<f32>(v, -1.0), p.p2);
        let top = atomicAdd(&counters[r + 1u], 1);
        dead[job.a.y + u32(top)] = local;
        return;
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
    let key = job.c.xy;
    let serial = job.c.z + k;
    let init = vfx_init(job, key, serial);
    let pos = init.pos;
    let vel = init.vel;
    let life = init.life;
    let size = init.size;
    var x = job.origin.xyz + rotate(job.rot, pos);
    var born = true;
    let e = params[job.a.w];
    // On the surface rain meets (VFX-23), half a gap over it.
    if (e.wind.w > 0.0) {
        let surface = rain_surface(x.xz);
        x.y = surface + 0.05;
        born = abs(surface - job.origin.y) <= e.wind.w;
    }
    if ((u32(e.collide.x) & 4u) != 0u && vfx_covered(x)) {
        born = false;
    }
    particles[job.a.y + local] = Particle(
        vec4<f32>(x, 0.0),
        vec4<f32>(rotate(job.rot, vel), select(STILLBORN, life, born)),
        vec4<f32>(size, rand(key, serial, 10u), f32(serial & 0xffffffu), 0.0),
    );
    if (!born) { return; }
    atomicAdd(&counters[r], 1);
    atomicAdd(&counters[r + 2u], 1);
}
"#;

/// The shared kernel: one `vfx_init` and `vfx_update` for every effect, reading each emitter's
/// parameter block. An effect without a fused kernel runs it.
const SHARED_KERNEL_WGSL: &str = r#"
fn vfx_init(job: Job, key: vec2<u32>, serial: u32) -> VfxInit {
    let e = params[job.a.w];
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
    return VfxInit(pos, vel, life, size);
}

fn vfx_update(job: Job, x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, dt: f32) {
    let e = params[job.a.w];
    *v = *v + e.forces.xyz * dt;
    if (e.wind.x > 0.5) {
        *v = *v + (vfx_gust_wind(*x, e.wind.z) - *v) * (1.0 - exp(-e.wind.y * dt));
    }
    *v = *v * max(0.0, 1.0 - e.forces.w * dt);
    *x = *x + *v * dt;
    // Collide flags: 1 the depth buffer, 2 the scene field (VFX-20); `update` reads 4.
    let flags = u32(e.collide.x);
    if (sim_step.counts.w != 0u && (flags & 1u) != 0u) {
        collide(x, v, e.collide.y, e.collide.z, dt);
    }
    if ((flags & 2u) != 0u) {
        collide_scene(x, v, e.collide.y, e.collide.z, e.collide.w > 0.5, dt);
    }
    if (e.wrap.w > 0.5) {
        let h = e.wrap.xyz;
        let d = *x - job.origin.xyz;
        *x = job.origin.xyz + d - 2.0 * h * floor((d + h) / (2.0 * h));
    }
}
"#;

/// The per-view gather and sort: `clear`, `gather` (keyed by run and distance, counting each
/// run), the bitonic `sort`, and `runs`, which turns the counts into one indirect draw per run.
pub(crate) const GATHER_WGSL: &str = r#"
struct Gather {
    // x: drawn jobs, y: their capacity, z: entries (a power of two), w: runs.
    counts: vec4<u32>,
    stage: vec4<u32>,
};
@group(1) @binding(0) var<storage, read> jobs: array<Job>;
@group(1) @binding(1) var<storage, read> particles: array<Particle>;
@group(1) @binding(2) var<storage, read_write> entries: array<vec2<u32>>;
// [0] the gathered total; then per run (vertex count, instance count, first vertex, 0), the
// instance count holding the run's particle count until `runs`.
@group(1) @binding(3) var<storage, read_write> run_args: array<atomic<u32>>;
@group(1) @binding(4) var<uniform> gather_u: Gather;
// Each drawn job's run (RIBBON_SLOT set for a ribbon's), or NO_SLOT; then each run's vertices
// per particle.
@group(1) @binding(5) var<storage, read> job_slots: array<u32>;

const NO_SLOT: u32 = 0xffffffffu;
const RIBBON_SLOT: u32 = 0x80000000u;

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
    if (g < 4u) {
        atomicStore(&run_args[g], 0u);
    }
    if (g < gather_u.counts.w * 4u) {
        atomicStore(&run_args[4u + g], 0u);
    }
    if (g < gather_u.counts.z) {
        entries[g] = vec2<u32>(0u, 0xffffffffu);
    }
}

@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = linear_id(id, groups);
    if (g >= gather_u.counts.y) { return; }
    let j = find_job(g);
    let marked = job_slots[j];
    if (marked == NO_SLOT) { return; }
    let slot = marked & ~RIBBON_SLOT;
    let job = jobs[j];
    let i = job.a.y + (g - job.b.x);
    let p = particles[i];
    if (p.p1.w <= 0.0) { return; }
    let d = distance(p.p0.xyz, u_view.camera_pos.xyz);
    // draw::sort_key: the run, then the distance's top bits; draw::ribbon_key: the run, then
    // the age in spawns, oldest first. p2.z is the serial mod 2^24, and 2^22 divides 2^24, so
    // the age survives the counter wrapping.
    var low = (bitcast<u32>(max(d, 1e-6)) >> 9u) & 0x3fffffu;
    if ((marked & RIBBON_SLOT) != 0u) {
        low = (job.c.z + job.b.z - u32(p.p2.z)) & 0x3fffffu;
    }
    let key = ((1023u - slot) << 22u) | low;
    let at = atomicAdd(&run_args[0], 1u);
    entries[at] = vec2<u32>(key, i);
    atomicAdd(&run_args[4u + 4u * slot + 1u], 1u);
}

// One bitonic stage. Sorts by descending key, so the first run's farthest particle draws first
// and the padding (key 0) ends up last.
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

// The runs' indirect draws: the run's vertices per particle for each, from its first sorted
// entry.
@compute @workgroup_size(1)
fn runs() {
    var start = 0u;
    for (var i = 0u; i < gather_u.counts.w; i = i + 1u) {
        let base = 4u + 4u * i;
        let count = atomicLoad(&run_args[base + 1u]);
        let per = job_slots[gather_u.counts.x + i];
        atomicStore(&run_args[base], per * count);
        atomicStore(&run_args[base + 1u], 1u);
        atomicStore(&run_args[base + 2u], per * start);
        atomicStore(&run_args[base + 3u], 0u);
        start = start + count;
    }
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
    /// The particle's seeded random value in [0, 1), which picks a flipbook's start frame.
    pub random: f32,
    /// Its spawn number within its effect's emitter, below 2^24: ribbons join particles in
    /// this order.
    pub serial: u32,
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

/// One occluder in the composite's storage buffer: 4 `vec4`s.
const SMOKE_OCCLUDER_BYTES: u64 = 64;
/// The composite buffer's header: count and floor.
const SMOKE_HEADER_BYTES: u64 = 16;
/// How far a sight line that meets no opaque surface reaches, in metres.
pub const SMOKE_SKY_M: f32 = 100_000.0;

/// The smoke composite (VFX-11). τ is `euc_math::SightVolume::optical_depth` term for term,
/// over the view ray from the near plane to scene depth; the opacity is floor × (1 − exp(−τ))
/// and nothing else. The particles' paint gives the colour where it covers, the occluders'
/// colours (weighted by their τ) elsewhere.
pub(crate) const SMOKE_WGSL: &str = r#"
struct SmokeOccluder {
    // xyz: centre relative to the scene origin; w: 0 a sphere, 1 a box.
    centre: vec4<f32>,
    // A sphere's radius in x, or a box's half extents; w: extinction (core_depth / core length).
    shape: vec4<f32>,
    // A box's inverse rotation, (x, y, z, w).
    rotation: vec4<f32>,
    colour: vec4<f32>,
};
struct Smoke {
    // x: occluders, y: the floor.
    header: vec4<f32>,
    items: array<SmokeOccluder>,
};
@group(1) @binding(0) var<storage, read> smoke: Smoke;
@group(1) @binding(1) var smoke_paint: texture_2d<f32>;
@group(1) @binding(2) var smoke_depth: texture_depth_2d;

const SMOKE_SKY_M: f32 = 100000.0;
const MAX_OCCLUDERS: u32 = 64u;

fn smoke_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// The length of a → b (relative to the centre) inside the shape: as euc_math's inside_length.
fn smoke_inside_length(o: SmokeOccluder, a: vec3<f32>, b: vec3<f32>) -> f32 {
    let d = b - a;
    let len2 = dot(d, d);
    if len2 == 0.0 {
        return 0.0;
    }
    var t0: f32;
    var t1: f32;
    if o.centre.w < 0.5 {
        let r = o.shape.x;
        let half_b = dot(a, d);
        let c = dot(a, a) - r * r;
        let disc = half_b * half_b - len2 * c;
        if disc <= 0.0 {
            return 0.0;
        }
        let root = sqrt(disc);
        t0 = (-half_b - root) / len2;
        t1 = (-half_b + root) / len2;
    } else {
        let la = smoke_rotate(o.rotation, a);
        let ld = smoke_rotate(o.rotation, d);
        t0 = -3.4e38;
        t1 = 3.4e38;
        for (var i = 0; i < 3; i++) {
            let p = la[i];
            let v = ld[i];
            let h = o.shape[i];
            if v == 0.0 {
                if p < -h || p > h {
                    return 0.0;
                }
                continue;
            }
            let lo = (-h - p) / v;
            let hi = (h - p) / v;
            t0 = max(t0, min(lo, hi));
            t1 = min(t1, max(lo, hi));
        }
    }
    t0 = max(t0, 0.0);
    t1 = min(t1, 1.0);
    if t1 <= t0 {
        return 0.0;
    }
    return (t1 - t0) * sqrt(len2);
}

fn smoke_optical_depth(o: SmokeOccluder, p: vec3<f32>, q: vec3<f32>) -> f32 {
    return o.shape.w * smoke_inside_length(o, p - o.centre.xyz, q - o.centre.xyz);
}

fn smoke_unproject(ndc: vec2<f32>, z: f32) -> vec3<f32> {
    let h = u_view.inv_view_proj * vec4<f32>(ndc, z, 1.0);
    return h.xyz / h.w;
}

@vertex
fn vs_smoke(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_smoke(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(frag.xy);
    // The render size: the depth may be allocated larger (POST-18).
    let size = u_view.viewport.xy;
    let ndc = vec2<f32>(frag.x / size.x * 2.0 - 1.0, 1.0 - frag.y / size.y * 2.0);
    // Reverse-Z: the near plane is 1; 0 is the far plane or no surface.
    let near = smoke_unproject(ndc, 1.0);
    let depth = textureLoad(smoke_depth, px, 0);
    var far: vec3<f32>;
    if depth > 0.0 {
        far = smoke_unproject(ndc, depth);
    } else {
        far = near + normalize(smoke_unproject(ndc, 0.5) - near) * SMOKE_SKY_M;
    }
    var tau = 0.0;
    var tinted = vec3<f32>(0.0);
    // The buffer holds at most MAX_OCCLUDERS; the bound holds even if it lied.
    let count = min(u32(smoke.header.x), MAX_OCCLUDERS);
    for (var i = 0u; i < count; i++) {
        let o = smoke.items[i];
        let t = smoke_optical_depth(o, near, far);
        tau += t;
        tinted += t * o.colour.rgb;
    }
    if tau <= 0.0 {
        return vec4<f32>(0.0);
    }
    let alpha = smoke.header.y * (1.0 - exp(-tau));
    let paint = textureLoad(smoke_paint, px, 0);
    let cover = clamp(paint.a, 0.0, 1.0);
    let colour = paint.rgb / max(paint.a, 1.0) + (1.0 - cover) * (tinted / tau);
    return vec4<f32>(colour * alpha, alpha);
}
"#;

/// The bytes of the composite's buffer: the header, then each occluder relative to `origin`.
pub(crate) fn smoke_bytes(occluders: &[crate::Occluder], floor: f32, origin: WorldPos) -> Vec<u8> {
    use euc_math::SightShape;
    let mut floats = vec![occluders.len() as f32, floor, 0.0, 0.0];
    for o in occluders {
        let c = o.volume.centre.relative_to(origin);
        let extinction = o.volume.extinction();
        let (kind, shape, rotation) = match o.volume.shape {
            SightShape::Sphere { radius } => (0.0, [radius, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
            SightShape::Box {
                half_extents: h,
                rotation,
            } => {
                let q = rotation.inverse();
                (1.0, [h.x, h.y, h.z], [q.x, q.y, q.z, q.w])
            }
        };
        floats.extend([c.x, c.y, c.z, kind]);
        floats.extend([shape[0], shape[1], shape[2], extinction]);
        floats.extend(rotation);
        floats.extend([o.colour[0], o.colour[1], o.colour[2], 0.0]);
    }
    float_bytes(&floats)
}

/// A conservative box around a sight volume, for culling it against a view.
pub(crate) fn sight_bounds(volume: &euc_math::SightVolume) -> (WorldPos, WorldPos) {
    let r = match volume.shape {
        euc_math::SightShape::Sphere { radius } => radius,
        euc_math::SightShape::Box { half_extents, .. } => half_extents.length(),
    };
    let r = Vec3::new(r, r, r);
    (volume.centre.offset(r * -1.0), volume.centre.offset(r))
}

/// What a view's smoke paint pass draws this frame: the occluding runs the draw pass sorted.
struct SmokeDraw {
    frame: u64,
    entries: Buffer,
    args: Buffer,
    uniforms: Buffer,
    /// Each occluding run's index in the view's runs, pipeline and group 3.
    runs: Vec<(u32, PipelineHandle, BindGroup)>,
}

/// A view's queue items this frame (VFX-26), made at build; `runs` once the queue is ordered.
struct Queued {
    frame: u64,
    plan: QueueGroups,
    runs: Option<SpanRuns>,
}

/// What a view's queue recorder draws this frame, from its `vfx.draw` pass.
struct QueuedDraw {
    frame: u64,
    entries: Buffer,
    args: Buffer,
    uniforms: Buffer,
    /// The view's runs: the queue's spans, then the smoke paint's.
    runs: Vec<DrawKey>,
    /// Each queue group's run slot.
    group_slots: Vec<u32>,
    /// Whether a run binds the lit group 2.
    lit: bool,
    /// Whether a run binds the volume group 2 (VFX-27).
    volume: bool,
}

/// An item of the queue's `After` layer: `tie` orders VFX's composites.
fn after_item(tie: u64) -> TranslucentItem {
    TranslucentItem {
        layer: TranslucentLayer::After,
        depth: 0.0,
        tie,
        batch: None,
        payload: 0,
    }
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
    /// `vfx.run_args`: the gathered total, then one indirect draw per run.
    args: Buffer,
    uniforms: Buffer,
    /// Each drawn job's run slot.
    job_slots: Buffer,
    /// This frame's group 2s, freed when the view next draws.
    groups: Vec<BindGroup>,
}

/// Draw counters, summed over the frame's views.
#[derive(Clone, Copy, Debug, Default)]
struct DrawCounters {
    runs: u64,
    lit_runs: u64,
    volume_runs: u64,
    pixel_lit_runs: u64,
    dropped: u64,
    collapsed: u64,
}

struct Shared {
    world: VfxWorld,
    /// Scratch for the rows and user entries rewritten since the last prepare (VFX-18).
    dirty_rows: Vec<u32>,
    dirty_user: Vec<u32>,
    origin: WorldPos,
    sim_origin: Option<WorldPos>,
    /// The wind particles with a `Wind` module follow (VFX-12).
    wind: VfxWind,
    /// The device, while the feature is registered, to look at a wind volume with.
    device: Option<Device>,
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
    /// The jobs `vfx.draw_jobs` holds, in its order.
    drawn: Vec<StepJob>,
    /// Each parameter block's draw this frame; `None` is not drawn.
    emitter_draws: Vec<Option<DrawKey>>,
    /// Each lit parameter block's unlit default draw in its blend, which occluding effects use
    /// so their paint takes no tier-dependent lighting (VFX-11 rule 4).
    emitter_unlit_draws: Vec<Option<DrawKey>>,
    /// Each parameter block's bounds around its effect, `(min, max)`.
    emitter_local_bounds: Vec<([f32; 3], [f32; 3])>,
    /// Whether any drawn emitter is lit this frame, so the views read the forward lighting.
    lit_live: bool,
    /// Whether any drawn emitter reads the lighting volume (VFX-27), so the views read it and
    /// lighting's volume pass runs.
    volume_live: bool,
    material_missing: u32,
    counters: DrawCounters,
    /// Whether effects run their fused kernels (VFX-04); off runs every effect on the shared one.
    fused_kernels: bool,
    kernel_stats: VfxKernelStats,
    /// Each view's occluding runs this frame, from its draw pass for its smoke paint pass.
    smoke_draws: HashMap<ViewId, SmokeDraw>,
    /// Each view's translucency-queue items this frame and, once ordered, their runs (VFX-26).
    queued: HashMap<ViewId, Queued>,
    /// Each view's sorted particles this frame, from `vfx.draw` for its queue recorder.
    view_draws: HashMap<ViewId, QueuedDraw>,
    /// Each view's smoke composite buffer, its size in bytes and the frame it last drew;
    /// freed with its view in `forget_view` (VFX-22, REND-50).
    smoke_buffers: HashMap<ViewId, (Buffer, u64, u64)>,
    /// Each view's smoke-in-the-fog jobs and head (ENV-18): the job buffer, its size in bytes,
    /// the head uniform and the frame it last drew; freed as the smoke buffers are.
    media_buffers: HashMap<ViewId, (Buffer, u64, Buffer, u64)>,
    /// Each parameter row's `FogMedium` (ENV-18), as `emitter_local_bounds`.
    emitter_media: Vec<Option<euc_vfx_graph::EmitterMedium>>,
    /// Occluding effects already warned that their lit paint falls back to unlit.
    smoke_lit_logged: std::collections::BTreeSet<u32>,
    /// What fills the scene field, and the field `CollideScene` collides with (VFX-20).
    collision: Option<Arc<dyn VfxCollisionQuery>>,
    field: SceneField,
    /// The field's texture and the origin height its texels were last written against.
    field_tex: Option<(Texture, f64)>,
    /// Whether this frame's step reads the field.
    field_live: bool,
    /// Rays the field cast this frame.
    field_rays: u32,
}

/// Casts and uploads the scene field (VFX-20) while a query is set and a running effect
/// collides with it: re-centred on the last camera, at most `vfx.cpu_collision_queries` rays.
fn prepare_field(state: &mut Shared, device: &Device) {
    state.field_rays = 0;
    state.field_live = state.collision.is_some()
        && state
            .world
            .live_emitters()
            .iter()
            .any(|(_, e)| e.collides_with_scene());
    if !state.field_live {
        return;
    }
    let camera = state.world.camera();
    state.field.recentre(camera);
    let budget = state.world.settings().cpu_collision_queries;
    if let Some(query) = state.collision.clone() {
        state.field_rays = state.field.refresh(&*query, budget);
    }
    let n = state.field.cells();
    if state.field_tex.is_none() {
        let desc = TextureDesc::d2(
            "vfx.scene_field",
            n,
            n,
            Format::R32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        match device.create_texture(&desc) {
            Ok(texture) => state.field_tex = Some((texture, f64::NAN)),
            Err(_) => {
                state.field_live = false;
                return;
            }
        }
    }
    let origin_y = state.origin.0.y;
    let changed = state.field.take_changed();
    if let Some((texture, written)) = &mut state.field_tex
        && (changed || *written != origin_y)
    {
        let texels = float_bytes(&state.field.texels(origin_y));
        let region = euc_rhi::TextureRegion::full(n, n);
        if device
            .write_texture(*texture, &region, &texels, Some(n * 4))
            .is_ok()
        {
            *written = origin_y;
        }
    }
}

/// The scene field's texture and its two step-uniform `vec4`s (VFX-20): the first cell's corner
/// relative to `origin` on x and z, the cell size and the cells along a side; and the first
/// cell's texel. No texture and zeros when no field is live.
fn field_uniform(state: &Shared, origin: WorldPos) -> (Option<Texture>, [f32; 4], [u32; 4]) {
    let (Some((texture, _)), true, Some(min)) =
        (state.field_tex, state.field_live, state.field.min_cell())
    else {
        return (None, [0.0; 4], [0; 4]);
    };
    let cell = state.field.cell_m() as f64;
    let corner_x = (min[0] as f64 * cell - origin.0.x) as f32;
    let corner_z = (min[1] as f64 * cell - origin.0.z) as f32;
    let [tx, tz] = state.field.texel_offset();
    (
        Some(texture),
        [corner_x, corner_z, cell as f32, state.field.cells() as f32],
        [tx, tz, 0, 0],
    )
}

/// Whether the simulation can read `texture` as a wind volume.
fn is_wind_volume(device: &Device, texture: Texture) -> bool {
    device.texture_desc(texture).is_some_and(|desc| {
        desc.dimension == euc_rhi::TextureDimension::D3
            && desc.format == Format::Rgba32Float
            && desc.usage.contains(TextureUsage::SAMPLED)
    })
}

/// The step uniform's three wind `vec4`s: the velocity and whether the volume holds it, the
/// volume's minimum corner relative to `origin`, and its texels per metre.
fn wind_uniform(wind: &VfxWind, origin: WorldPos, device: &Device) -> [f32; 12] {
    let v = wind.velocity_m_s;
    let mut out = [v.x, v.y, v.z, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let Some(volume) = wind.volume else {
        return out;
    };
    let Some(desc) = device.texture_desc(volume.texture) else {
        return out;
    };
    let size = [desc.extent[0], desc.extent[1], desc.extent[2]].map(|s| s.max(1) as f32);
    let corner = volume.min_corner.relative_to(origin);
    let extent = volume.extent_m;
    out[3] = 1.0;
    out[4..7].copy_from_slice(&[corner.x, corner.y, corner.z]);
    out[8..11].copy_from_slice(&[
        size[0] / extent.x.max(1e-3),
        size[1] / extent.y.max(1e-3),
        size[2] / extent.z.max(1e-3),
    ]);
    out
}

/// How effects simulated: on their fused kernels or the shared one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VfxKernelStats {
    /// Effects with a fused kernel built.
    pub fused_systems: u32,
    /// Dispatch groups run on a fused kernel, since the feature started.
    pub fused_groups: u64,
    /// Dispatch groups run on the shared kernel.
    pub shared_groups: u64,
    /// Effects whose fused kernel did not compile or build, with why. They run the shared
    /// kernel.
    pub errors: Vec<(VfxSystemId, String)>,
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

    /// Runs each effect on its fused kernel (on, the default) or every effect on the shared
    /// kernel. The two give the same particles; the switch is for comparing them.
    pub fn set_fused_kernels(&self, on: bool) {
        self.lock().fused_kernels = on;
    }

    pub fn fused_kernels(&self) -> bool {
        self.lock().fused_kernels
    }

    /// Which kernels effects ran on.
    pub fn kernel_stats(&self) -> VfxKernelStats {
        self.lock().kernel_stats.clone()
    }

    /// Checks and loads an effect.
    pub fn load(&self, system: &VfxSystem) -> Result<VfxSystemId, VfxError> {
        Ok(self.lock().world.load(system)?)
    }

    /// Loads an effect graph and keeps its user parameters (VFX-18).
    pub fn load_graph(&self, graph: &euc_vfx_graph::VfxGraph) -> Result<VfxSystemId, VfxError> {
        self.lock().world.load_graph(graph)
    }

    /// Spawns an effect. It starts on the next fixed step the renderer simulates.
    pub fn spawn(&self, spawn: SpawnVfx) -> Result<VfxInstanceId, VfxError> {
        self.lock().world.spawn(spawn)
    }

    /// Sets a running effect's parameter, from the next fixed step.
    pub fn set_param(
        &self,
        id: VfxInstanceId,
        param: euc_vfx_graph::ParamId,
        value: euc_vfx_graph::VfxParamValue,
    ) -> Result<(), VfxError> {
        self.lock().world.set_param(id, param, value)
    }

    /// Replaces a running occluding effect's volume; drawn from the next frame (VFX-11).
    pub fn set_occluder(
        &self,
        id: VfxInstanceId,
        occluder: crate::Occluder,
    ) -> Result<(), VfxError> {
        self.lock().world.set_occluder(id, occluder)
    }

    /// The views holding a smoke composite buffer now (VFX-22), for tests.
    #[doc(hidden)]
    pub fn smoke_buffer_views(&self) -> Vec<ViewId> {
        let mut views: Vec<ViewId> = self.lock().smoke_buffers.keys().copied().collect();
        views.sort_by_key(|v| v.0);
        views
    }

    /// The occluding effects running now, for tools and tests.
    pub fn occluders(&self) -> Vec<(VfxInstanceId, crate::Occluder)> {
        self.lock().world.occluders()
    }

    /// A loaded effect's user parameters.
    pub fn params_of(&self, system: VfxSystemId) -> Vec<crate::ParamInfo> {
        self.lock().world.params_of(system)
    }

    pub fn stop(&self, id: VfxInstanceId, mode: StopMode) {
        self.lock().world.stop(id, mode);
    }

    /// What effects with `CollideScene` collide through (VFX-20): the scene field around the
    /// camera is cast through it, at most `vfx.cpu_collision_queries` rays a frame, while one of
    /// them runs. Usually a [`crate::PhysicsCollision`] over the frame's physics snapshot, set
    /// again when physics steps. `None` (the default) casts nothing and the field is empty.
    pub fn set_collision_query(&self, query: Option<Arc<dyn VfxCollisionQuery>>) {
        let mut state = self.lock();
        if query.is_none() {
            state.field = SceneField::new(SCENE_FIELD_CELLS, SCENE_FIELD_CELL_M);
        }
        state.collision = query;
    }

    /// The scene field's surface height under `at`, when its cell has been cast and found one.
    pub fn scene_field_height(&self, at: WorldPos) -> Option<f64> {
        self.lock().field.height(at)
    }

    /// The wind that effects with a `Wind` module follow, from the next fixed step (VFX-12).
    /// A game gives it the wind at the camera, and the environment's wind volume when it has
    /// one. Calm by default. A volume that is not a sampled 3D `Rgba32Float` texture is
    /// [`VfxError::BadWindVolume`] and leaves the wind as it was (VFX-23).
    /// Before the feature is registered, and once the texture is destroyed, there is nothing to
    /// ask: such a volume is taken and read as none.
    pub fn set_wind(&self, wind: VfxWind) -> Result<(), VfxError> {
        let mut state = self.lock();
        if let (Some(volume), Some(device)) = (wind.volume, &state.device)
            && !is_wind_volume(device, volume.texture)
        {
            return Err(VfxError::BadWindVolume);
        }
        state.wind = wind.cleaned();
        Ok(())
    }

    /// The one velocity of the wind, keeping whatever volume is set.
    pub(crate) fn set_wind_velocity(&self, velocity_m_s: Vec3) {
        let mut state = self.lock();
        state.wind = VfxWind {
            velocity_m_s,
            ..state.wind
        }
        .cleaned();
    }

    pub fn wind(&self) -> VfxWind {
        self.lock().wind
    }

    /// Multiplies a running effect's spawn counts, from the next fixed step (VFX-12): 0 spawns
    /// nothing, 1 is the effect as authored. Tier and LOD still scale it too, and its
    /// capacity still caps it. Kept between 0 and 16.
    pub fn set_spawn_scale(&self, id: VfxInstanceId, scale: f32) -> Result<(), VfxError> {
        self.lock().world.set_spawn_scale(id, scale)
    }

    pub fn set_transform(&self, id: VfxInstanceId, position: WorldPos, rotation: euc_math::Quat) {
        self.lock().world.set_transform(id, position, rotation);
    }

    pub fn instance(&self, id: VfxInstanceId) -> Option<VfxInstanceInfo> {
        self.lock().world.instance(id)
    }

    pub fn stats(&self) -> VfxStats {
        let state = self.lock();
        VfxStats {
            material_missing: state.material_missing,
            ..state.world.stats()
        }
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
    pub fn drain(&self, world: &euc_ecs::World) -> u32 {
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
                        random: f[9],
                        serial: f[10] as u32,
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
    /// The sprite stage's group 1.
    sprite_layout: BindGroupLayout,
    /// The three group 2 layouts: `materials.forward`, `materials.forward_lit` and
    /// `materials.forward_volume`.
    inputs_layout: BindGroupLayout,
    lit_inputs_layout: BindGroupLayout,
    volume_inputs_layout: BindGroupLayout,
    reset: PipelineHandle,
    update: PipelineHandle,
    reserve: PipelineHandle,
    spawn: PipelineHandle,
    clear: PipelineHandle,
    gather: PipelineHandle,
    sort: PipelineHandle,
    runs: PipelineHandle,
    /// The overdraw view's pipeline per renderer.
    overdraw: [PipelineHandle; 4],
    debug_layout: BindGroupLayout,
    debug_lines: PipelineHandle,
    debug_quads: PipelineHandle,
    /// The smoke-in-the-fog splat's groups 1 and 2 and pipeline (ENV-18).
    media_layout: BindGroupLayout,
    media_target_layout: BindGroupLayout,
    media_splat: PipelineHandle,
    /// The smoke composite's group 1 and pipeline (VFX-11).
    smoke_layout: BindGroupLayout,
    smoke_composite: PipelineHandle,
    jobs: Buffer,
    steps: Buffer,
    draw_jobs: Buffer,
    params: Option<(Buffer, usize)>,
    /// The user blocks (VFX-18) and how many entries the buffer holds.
    user: Option<(Buffer, usize)>,
    dummy_depth: Texture,
    dummy_normal: Texture,
    dummy_wind: Texture,
    dummy_field: Texture,
    /// The parameters of a rain map that covers nothing.
    dummy_rain: Buffer,
    /// Each effect's fused kernel pipelines, by effect id, once built.
    fused: BTreeMap<u32, FusedPipelines>,
    /// Effects whose fused kernel did not build: they run the shared kernel.
    fused_failed: std::collections::BTreeSet<u32>,
}

/// Simulates and draws GPU particles. Its uses put it after the deferred feature, which creates
/// the lit HDR it draws into, in any add order.
pub struct VfxFeature {
    shared: Arc<Mutex<Shared>>,
    runtime: SharedRuntime,
    /// Each renderer's stage, once registered: the sprite's when the feature is, the others
    /// in the first prepare after an effect that uses them is loaded.
    stages: [Option<ParticleStageId>; 4],
    /// Effects loaded when the stages were last looked at.
    systems_seen: u32,
    timings: PassTimings,
    gpu: Option<Gpu>,
    simulated_frame: Option<u64>,
    timed_frame: Option<u64>,
    /// The frame whose views `Shared::frusta` holds.
    culled_frame: Option<u64>,
}

impl VfxFeature {
    pub const NAME: &'static str = "vfx.particles";

    /// A feature drawing its sprites through `runtime`'s particle domain.
    pub fn new(runtime: SharedRuntime) -> Self {
        Self::with_settings(runtime, VfxSettings::default())
    }

    pub fn with_settings(runtime: SharedRuntime, settings: VfxSettings) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared {
                world: VfxWorld::new(settings),
                origin: WorldPos::ORIGIN,
                sim_origin: None,
                wind: VfxWind::default(),
                device: None,
                heap: None,
                draw_count: 0,
                draw_total: 0,
                since_step: 0.0,
                frusta: Vec::new(),
                views: HashMap::new(),
                debug: VfxDebugView::Off,
                debug_vertices: None,
                drawn: Vec::new(),
                emitter_draws: Vec::new(),
                emitter_unlit_draws: Vec::new(),
                emitter_local_bounds: Vec::new(),
                lit_live: false,
                volume_live: false,
                material_missing: 0,
                counters: DrawCounters::default(),
                fused_kernels: true,
                kernel_stats: VfxKernelStats::default(),
                collision: None,
                field: SceneField::new(SCENE_FIELD_CELLS, SCENE_FIELD_CELL_M),
                field_tex: None,
                field_live: false,
                field_rays: 0,
                dirty_rows: Vec::new(),
                dirty_user: Vec::new(),
                smoke_draws: HashMap::new(),
                queued: HashMap::new(),
                view_draws: HashMap::new(),
                smoke_buffers: HashMap::new(),
                media_buffers: HashMap::new(),
                emitter_media: Vec::new(),
                smoke_lit_logged: Default::default(),
            })),
            runtime,
            stages: [None; 4],
            systems_seen: 0,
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

    fn runtime(&self) -> MutexGuard<'_, MaterialRuntime> {
        self.runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Registers `renderer`'s stage and default materials, unless they are there: the sprite's
    /// when the feature is registered, the others when an effect that draws with them is
    /// loaded, so scenes that load no ribbons, beams or meshes compile none of their pipelines
    /// and the first spawn compiles nothing.
    fn register_renderer(
        &mut self,
        ctx: &mut PrepareContext<'_>,
        renderer: VfxRenderer,
    ) -> Result<(), RenderError> {
        let error = |e: euc_materials::MaterialError| {
            RenderError::Rhi(RhiError::Device(format!("vfx: {e}")))
        };
        let mut runtime = self.runtime();
        let desc = renderer_stage(renderer);
        let stage = match runtime.particle_stage(&desc.name) {
            Some(stage) => stage,
            None => runtime.add_particle_stage(desc).map_err(error)?,
        };
        let materials = match renderer {
            VfxRenderer::Sprite => default_sprite_materials().to_vec(),
            other => default_materials(other),
        };
        for material in materials {
            let name = material.name.clone();
            if runtime.material(&name).is_none() {
                runtime.add_material(material).map_err(error)?;
            }
            let instance = format!("{name}.default");
            if runtime.instance(&instance).is_none() {
                runtime
                    .add_instance(ctx.scene, MaterialInstance::new(instance, name))
                    .map_err(error)?;
            }
        }
        drop(runtime);
        self.stages[renderer.index()] = Some(stage);
        Ok(())
    }

    /// Registers the renderers loaded effects draw with that are not registered yet.
    fn register_loaded_renderers(
        &mut self,
        ctx: &mut PrepareContext<'_>,
    ) -> Result<(), RenderError> {
        if self.stages.iter().all(Option::is_some) {
            return Ok(());
        }
        let (count, wanted): (u32, BTreeSet<VfxRenderer>) = {
            let state = self.lock();
            let count = state.world.system_count();
            if count == self.systems_seen {
                return Ok(());
            }
            let wanted = state
                .world
                .loaded_renderers()
                .into_iter()
                .filter(|r| self.stages[r.index()].is_none())
                .collect();
            (count, wanted)
        };
        for renderer in wanted {
            // On a failure `systems_seen` stays behind, so the next prepare tries again.
            self.register_renderer(ctx, renderer)?;
        }
        self.systems_seen = count;
        Ok(())
    }

    /// Each live emitter's draw for this frame, from the material runtime. Takes the `Shared`
    /// lock and the runtime lock in turn, never both.
    /// The smoke paint pass and composite (VFX-11). Occluding runs paint a transient target at
    /// render resolution after `vfx.draw` sorts them; the composite writes the smoke's analytic
    /// opacity over the scene as an `After` item of the translucency queue, so it still draws
    /// after every translucent object (VFX-26). `smoke` is the composite buffer's bytes.
    fn build_smoke(
        &self,
        graph: &mut RenderGraph,
        build: &BuildContext<'_>,
        smoke: Vec<u8>,
        view_id: ViewId,
        frame: u64,
        [params, particles, page_params]: [Buffer; 3],
    ) {
        let Some(gpu) = &self.gpu else { return };
        let Some(hdr) = graph.texture(SCENE_HDR) else {
            return;
        };
        let Some(size) = graph.texture_desc(hdr) else {
            return;
        };
        let (view_layout, sprite_layout, inputs_layout) =
            (gpu.view_layout, gpu.sprite_layout, gpu.inputs_layout);
        let (smoke_layout, composite, dummy_depth) =
            (gpu.smoke_layout, gpu.smoke_composite, gpu.dummy_depth);
        let fog_bindings = build.scene.forward_bindings();
        let paint = graph.create_texture(
            SMOKE_PAINT,
            // The scene's allocation and the rectangle drawn in it (POST-18).
            GraphTextureDesc {
                format: Format::Rgba16Float,
                mips: 1,
                layers: 1,
                ..size
            },
        );
        let shared = self.shared.clone();
        graph.add_pass(
            SMOKE_PAINT_PASS,
            InsertionPoint::Translucency,
            PassKind::Raster,
            move |pass| {
                pass.color_target(0, paint, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                // Particle pipelines hold the scene depth read-only, as in the queue's pass.
                let depth = pass.texture(GBUFFER_DEPTH);
                if let Some(t) = depth {
                    pass.depth_test(t);
                    pass.read_texture(t, TextureRead::Sampled);
                }
                Box::new(move |ctx| {
                    let draw = {
                        let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                        state.smoke_draws.remove(&view_id)
                    };
                    let draw = draw.filter(|d| d.frame == frame);
                    let Some(view_buffer) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    if let Some(d) = draw {
                        let depth = depth.and_then(|t| ctx.texture(t)).unwrap_or(dummy_depth);
                        ctx.bind_desc(0, &view_group(view_layout, view_buffer));
                        ctx.bind_sequential(
                            1,
                            "vfx.sprite",
                            sprite_layout,
                            [
                                BindingResource::buffer(params),
                                BindingResource::buffer(particles),
                                BindingResource::buffer(d.entries),
                                BindingResource::buffer(page_params),
                                range(d.uniforms, DRAW_REGION, UNIFORM_REGION),
                            ],
                        );
                        // Occluding paint is unlit (VFX-11 rule 4): the depth-only group 2.
                        // The composite uses the paint as the smoke's tint, under its own
                        // alpha, so the paint takes no fog: the fallback's (ENV-19).
                        let fog = ForwardFogReads::default().entries(ctx, &fog_bindings);
                        ctx.bind_desc(2, &particle_inputs_group(inputs_layout, depth, fog));
                        for (i, pipeline, group3) in d.runs {
                            ctx.encoder.set_pipeline(pipeline);
                            ctx.encoder.set_bind_group(3, group3);
                            ctx.encoder.draw_indirect(d.args, 16 + 16 * i as u64);
                        }
                    }
                    ctx.end_render_pass();
                })
            },
        );
        let shared = self.shared.clone();
        let setup: TranslucentSetup = Box::new(move |pass| {
            let paint = pass.read_texture(paint, TextureRead::Sampled);
            let depth = pass.texture(GBUFFER_DEPTH);
            if let Some(t) = depth {
                pass.read_texture(t, TextureRead::Sampled);
            }
            Box::new(move |ctx, _span| {
                let Some(view_buffer) = ctx.view_uniforms() else {
                    return;
                };
                let Some(paint) = ctx.texture(paint) else {
                    return;
                };
                let depth = depth.and_then(|t| ctx.texture(t)).unwrap_or(dummy_depth);
                let device = ctx.device;
                let buffer = {
                    let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                    smoke_buffer(device, &mut state.smoke_buffers, view_id, frame, &smoke)
                };
                let Some(buffer) = buffer else { return };
                ctx.encoder.set_pipeline(composite);
                ctx.bind_desc(0, &view_group(view_layout, view_buffer));
                ctx.bind_sequential(
                    1,
                    "vfx.smoke",
                    smoke_layout,
                    [
                        BindingResource::buffer(buffer),
                        BindingResource::Texture(paint),
                        BindingResource::Texture(depth),
                    ],
                );
                ctx.encoder.draw(3, 1, 0, 0);
            })
        });
        build
            .translucent
            .submit(SMOKE_COMPOSITE_SOURCE, setup, vec![after_item(AFTER_SMOKE)]);
    }

    fn resolve_draws(&mut self) {
        type Live = (u32, Option<String>, SpriteBlend, VfxRenderer);
        // A LitPerPixel material is lit per vertex on Low (VFX-17); both pipelines are built.
        let (emitters, per_pixel): (Vec<Live>, bool) = {
            let mut state = self.lock();
            let per_pixel = state.world.settings().tier != VfxTier::Low;
            let live: Vec<_> = state
                .world
                .live_emitters()
                .into_iter()
                .map(|(i, e)| {
                    let draw = (i, e.material.clone(), e.blend, e.renderer);
                    (draw, (e.local_bounds(), e.medium))
                })
                .collect();
            let len = live.last().map_or(0, |((i, ..), _)| *i as usize + 1);
            state.emitter_local_bounds = vec![([0.0; 3], [0.0; 3]); len];
            state.emitter_media = vec![None; len];
            for ((i, ..), (bounds, medium)) in &live {
                state.emitter_local_bounds[*i as usize] = *bounds;
                state.emitter_media[*i as usize] = *medium;
            }
            let emitters = live.into_iter().map(|(draw, _)| draw).collect();
            (emitters, per_pixel)
        };
        let mut draws = vec![None; emitters.last().map_or(0, |(i, ..)| *i as usize + 1)];
        let mut unlit_draws = draws.clone();
        let mut missing = 0;
        {
            let mut runtime = self.runtime();
            for (index, material, blend, renderer) in &emitters {
                // A renderer registers in the prepare after its effect loads.
                let Some(stage) = self.stages[renderer.index()] else {
                    continue;
                };
                let named = material
                    .as_deref()
                    .filter(|name| is_particle_instance(&runtime, name))
                    .and_then(|name| runtime.material_id(name));
                if material.is_some() && named.is_none() {
                    missing += 1;
                }
                let id = named
                    .or_else(|| runtime.material_id(&default_instance_name(*renderer, *blend)));
                let key = |d: euc_materials::ParticleDraw| DrawKey {
                    pipeline: d.pipeline,
                    group: d.bind_group,
                    inputs: d.inputs,
                    per_pixel: d.per_pixel,
                    renderer: *renderer,
                    chain: 0,
                    occluding: false,
                };
                let draw = id
                    .and_then(|id| runtime.particle_draw(id, stage, per_pixel))
                    .map(key);
                if draw.is_some_and(|d| d.inputs.reads_forward_light()) {
                    unlit_draws[*index as usize] = runtime
                        .material_id(&default_instance_name(*renderer, *blend))
                        .and_then(|id| runtime.particle_draw(id, stage, false))
                        .map(key);
                }
                draws[*index as usize] = draw;
            }
        }
        let mut state = self.lock();
        state.lit_live = draws
            .iter()
            .flatten()
            .any(|k| k.inputs.reads_forward_light());
        state.volume_live = draws
            .iter()
            .flatten()
            .any(|k| k.inputs == ParticleInputs::ForwardVolume);
        state.emitter_draws = draws;
        state.emitter_unlit_draws = unlit_draws;
        state.material_missing = missing;
        state.counters = DrawCounters::default();
    }
}

/// Whether `name` is an instance whose chain ends in a Particle-domain material.
fn is_particle_instance(runtime: &MaterialRuntime, name: &str) -> bool {
    let Some(mut parent) = runtime.instance(name).map(|i| i.parent.as_str()) else {
        return false;
    };
    for _ in 0..=MAX_INSTANCE_DEPTH {
        if let Some(material) = runtime.material(parent) {
            return material.domain() == MaterialDomain::Particle;
        }
        match runtime.instance(parent) {
            Some(i) => parent = i.parent.as_str(),
            None => return false,
        }
    }
    false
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
        // `w` carries the job's user-block base as bits (VFX-18).
        out.extend(float_bytes(&[p.x, p.y, p.z, f32::from_bits(job.user)]));
        out.extend(float_bytes(&[q.x, q.y, q.z, q.w]));
        out.extend(bytes_of(&[job.key[0], job.key[1], job.serial, job.emitter]));
        start += job.capacity;
        spawn_start += job.spawn;
    }
    (out, start, spawn_start)
}

/// A step's dispatch groups: each effect with a fused kernel on its own (by effect id, up to
/// [`MAX_SIM_GROUPS`] less one), then every other job on the shared kernel.
fn sim_groups(
    jobs: &[StepJob],
    fused: &BTreeMap<u32, FusedPipelines>,
) -> Vec<(Option<FusedPipelines>, Vec<StepJob>)> {
    let mut by_system: BTreeMap<u32, Vec<StepJob>> = BTreeMap::new();
    let mut shared = Vec::new();
    for job in jobs {
        let room = by_system.contains_key(&job.system) || by_system.len() < MAX_SIM_GROUPS - 1;
        if fused.contains_key(&job.system) && room {
            by_system.entry(job.system).or_default().push(*job);
        } else {
            shared.push(*job);
        }
    }
    let mut out: Vec<_> = by_system
        .into_iter()
        .map(|(system, jobs)| (fused.get(&system).copied(), jobs))
        .collect();
    if !shared.is_empty() {
        out.push((None, shared));
    }
    out
}

/// One dispatch group of a step: where its jobs and uniform are, and what it runs.
#[derive(Clone, Copy, Debug)]
struct GroupPlan {
    jobs_offset: u64,
    jobs_bytes: u64,
    uniform: u64,
    count: u32,
    update_total: u32,
    spawn_total: u32,
    fused: Option<FusedPipelines>,
}

/// An effect's fused `update` and `spawn` pipelines.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FusedPipelines {
    update: PipelineHandle,
    spawn: PipelineHandle,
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

    /// Frees a gone view's gather and sort buffers and their groups, and drops its queued
    /// draws, smoke and media buffers (REND-46, VFX-22). The renderer's one grace
    /// ([`euc_renderer::VIEW_KEEP_FRAMES`]) governs all of them, so a view drawn round-robin
    /// keeps its buffers (REND-50).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if let Some(bufs) = state.views.remove(&view) {
            for buffer in [bufs.entries, bufs.args, bufs.uniforms, bufs.job_slots] {
                device.destroy_buffer(buffer);
            }
            for group in bufs.groups {
                device.destroy_bind_group(group);
            }
        }
        state.queued.remove(&view);
        state.view_draws.remove(&view);
        state.smoke_draws.remove(&view);
        if let Some((buffer, _, _)) = state.smoke_buffers.remove(&view) {
            device.destroy_buffer(buffer);
        }
        if let Some((jobs, _, head, _)) = state.media_buffers.remove(&view) {
            device.destroy_buffer(jobs);
            device.destroy_buffer(head);
        }
    }

    /// Frees the particle heap, every view's buffers, the debug vertices, the scene field's
    /// texture and the feature-wide job, step, parameter and dummy resources (REND-55).
    fn destroy(&mut self, device: &Device) {
        let views: Vec<ViewId> = {
            let state = self.lock();
            state
                .views
                .keys()
                .chain(state.smoke_buffers.keys())
                .chain(state.media_buffers.keys())
                .copied()
                .collect()
        };
        for view in views {
            self.forget_view(device, view);
        }
        {
            let mut state = self.lock();
            if let Some(heap) = state.heap.take() {
                for buffer in [heap.particles, heap.dead, heap.page_params, heap.counters] {
                    device.destroy_buffer(buffer);
                }
            }
            if let Some((buffer, _)) = state.debug_vertices.take() {
                device.destroy_buffer(buffer);
            }
            state.device = None;
            if let Some((texture, _)) = state.field_tex.take() {
                device.destroy_texture(texture);
            }
        }
        if let Some(gpu) = self.gpu.take() {
            for buffer in [gpu.jobs, gpu.steps, gpu.draw_jobs, gpu.dummy_rain] {
                device.destroy_buffer(buffer);
            }
            for (buffer, _) in [gpu.params, gpu.user].into_iter().flatten() {
                device.destroy_buffer(buffer);
            }
            for texture in [
                gpu.dummy_depth,
                gpu.dummy_normal,
                gpu.dummy_wind,
                gpu.dummy_field,
            ] {
                device.destroy_texture(texture);
            }
        }
    }

    /// Blends particles over the lit HDR, through the renderer's translucency queue (VFX-26),
    /// so it builds before the queue is drawn. The simulation collides with the G-buffer as
    /// lighting leaves it, so it builds after what draws there, such as the sea (VFX-29).
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Translucency, SCENE_HDR, UseKind::Modify),
            ResourceUse::new(
                InsertionPoint::Translucency,
                TRANSLUCENT_QUEUE,
                UseKind::Modify,
            ),
            ResourceUse::new(InsertionPoint::Lighting, GBUFFER_DEPTH, UseKind::Read),
            ResourceUse::new(InsertionPoint::Lighting, GBUFFER_NORMAL, UseKind::Read),
            ResourceUse::new(InsertionPoint::Lighting, RAIN_OCCLUSION, UseKind::Read),
        ]
    }

    /// Moves attached effects and reconciles `Emitter` entities, on the game thread.
    fn extract(&mut self, world: &euc_ecs::World, _out: &mut euc_renderer::RenderWorld) {
        self.lock().world.sync_ecs(world);
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let compute = ShaderStages::COMPUTE;
        let entry = BindGroupLayoutEntry::new;
        let [rain_map, rain_params] = rain_layout_entries(11, compute);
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
                entry(8, compute, BindingType::STORAGE_READ),
                entry(
                    9,
                    compute,
                    BindingType::SampledTexture {
                        sample: euc_rhi::SampleKind::Float { filterable: false },
                        dimension: euc_rhi::ViewDimension::D3,
                        multisampled: false,
                    },
                ),
                entry(10, compute, BindingType::TEXTURE_2D_UNFILTERED),
                rain_map,
                rain_params,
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
                entry(5, compute, BindingType::STORAGE_READ),
            ],
        ))?;
        let vertex = ShaderStages::VERTEX;
        // Equal descs give compatible layouts, so these bind with the runtime's pipelines.
        let sprite_layout = device.create_bind_group_layout(&stage_layout())?;
        let inputs_layout = device.create_bind_group_layout(&particle_inputs_layout_desc())?;
        let lit_inputs_layout =
            device.create_bind_group_layout(&particle_lit_inputs_layout_desc())?;
        let volume_inputs_layout =
            device.create_bind_group_layout(&particle_volume_inputs_layout_desc())?;
        let view_layout = ctx.view_layout;
        let sim_source =
            format!("{VIEW_WGSL}{COMMON_WGSL}{RAIN_OCCLUSION_WGSL}{SIM_WGSL}{SHARED_KERNEL_WGSL}");
        let gather_source = format!("{VIEW_WGSL}{COMMON_WGSL}{GATHER_WGSL}");
        let draw_source = format!(
            "{VIEW_WGSL}{FORWARD_LIGHT_WGSL}{FORWARD_VOLUME_WGSL}{FORWARD_WGSL}\
             {PARTICLE_VARYING_WGSL}\
             {STAGE_PRELUDE_WGSL}{SPRITE_STAGE_WGSL}{RIBBON_STAGE_WGSL}{BEAM_STAGE_WGSL}{}\
             {MESH_STAGE_WGSL}{OVERDRAW_WGSL}",
            mesh_tables_wgsl()
        );
        let debug_source = format!("{VIEW_WGSL}{DEBUG_WGSL}");
        let compute_pipeline = |source: &str, entry: &str, layout: BindGroupLayout| {
            create_pipeline(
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
        let runs = compute_pipeline(&gather_source, "runs", gather_layout)?;
        let overdraw_pipeline = |renderer: VfxRenderer| {
            let mut desc = GraphicsPipelineDesc::new(
                "vfx.overdraw",
                ctx.shaders.stage(&draw_source, unlit_entry(renderer)),
            );
            // The sprite keeps its disc; the others count every pixel they cover.
            let fragment = if renderer == VfxRenderer::Sprite {
                "fs_overdraw"
            } else {
                "fs_overdraw_solid"
            };
            desc.fragment = Some(ctx.shaders.stage(&draw_source, fragment));
            desc.layouts = vec![view_layout, sprite_layout, inputs_layout];
            let mut target = ColorTarget::new(Format::Rgba16Float);
            target.blend = Some(BlendMode::Premultiplied);
            desc.color_targets = vec![target];
            desc.depth = Some(PARTICLE_DEPTH);
            desc.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let overdraw = [
            overdraw_pipeline(VfxRenderer::Sprite)?,
            overdraw_pipeline(VfxRenderer::Ribbon)?,
            overdraw_pipeline(VfxRenderer::Beam)?,
            overdraw_pipeline(VfxRenderer::Mesh)?,
        ];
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
            desc.depth = Some(PARTICLE_DEPTH);
            desc.raster = RasterState {
                topology,
                cull: CullMode::None,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let debug_lines = debug_pipeline("vfx.debug_lines", PrimitiveTopology::LineList)?;
        let debug_quads = debug_pipeline("vfx.debug_panel", PrimitiveTopology::TriangleList)?;
        let fragment = ShaderStages::FRAGMENT;
        let smoke_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vfx.smoke",
            vec![
                entry(0, fragment, BindingType::STORAGE_READ),
                entry(1, fragment, BindingType::TEXTURE_2D_UNFILTERED),
                entry(2, fragment, BindingType::DEPTH_2D),
            ],
        ))?;
        // Smoke in the fog (ENV-18): group 1 the parameter blocks, the particles, the jobs and
        // the head; group 2 the renderer's media contract.
        let media_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            FOG_MEDIA_PASS,
            vec![
                entry(0, compute, BindingType::STORAGE_READ),
                entry(1, compute, BindingType::STORAGE_READ),
                entry(2, compute, BindingType::STORAGE_READ),
                entry(3, compute, BindingType::UniformBuffer),
            ],
        ))?;
        let media_target_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vfx.fog_media_target",
            media_layout_entries(compute),
        ))?;
        let media_source = format!(
            "{VIEW_WGSL}{COMMON_WGSL}{MEDIA_WGSL}\
             const FOG_MEDIA_MAX_FROXELS: u32 = {FOG_MEDIA_MAX_FROXELS}u;\n{FOG_MEDIA_WGSL}"
        );
        let media_splat = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: FOG_MEDIA_PASS.into(),
                shader: ctx.shaders.stage(&media_source, "cs_fog_media"),
                layouts: vec![view_layout, media_layout, media_target_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let smoke_source = format!("{VIEW_WGSL}{SMOKE_WGSL}");
        let smoke_composite = {
            let mut desc = GraphicsPipelineDesc::new(
                "vfx.smoke_composite",
                ctx.shaders.stage(&smoke_source, "vs_smoke"),
            );
            desc.fragment = Some(ctx.shaders.stage(&smoke_source, "fs_smoke"));
            desc.layouts = vec![view_layout, smoke_layout];
            let mut target = ColorTarget::new(Format::Rgba16Float);
            target.blend = Some(BlendMode::Premultiplied);
            desc.color_targets = vec![target];
            // An `After` item of the translucency queue: its pass holds the depth read-only.
            desc.depth = Some(PARTICLE_DEPTH);
            desc.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?
        };
        let upload = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let jobs = device.create_buffer(&BufferDesc::new(
            "vfx.jobs",
            STEP_JOB_REGION * MAX_STEPS_PER_FRAME,
            upload,
        ))?;
        let draw_jobs =
            device.create_buffer(&BufferDesc::new("vfx.draw_jobs", JOB_REGION, upload))?;
        let steps = device.create_buffer(&BufferDesc::new(
            "vfx.steps",
            UNIFORM_REGION * MAX_STEPS_PER_FRAME * MAX_SIM_GROUPS as u64,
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
        // Bound when no wind volume is set; the step's flag keeps the kernel from reading it.
        let mut desc = TextureDesc::d2(
            "vfx.no_wind",
            1,
            1,
            Format::Rgba32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        desc.dimension = euc_rhi::TextureDimension::D3;
        let dummy_wind = device.create_texture(&desc)?;
        // Bound when there is no scene field; the step's cell count of 0 keeps it unread.
        let dummy_rain = device.create_buffer(&BufferDesc::new(
            "vfx.no_rain_map",
            RainMap::BYTES,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let nowhere = RainMap {
            corner: [1.0e12; 2],
            ..RainMap::default()
        };
        device.write_buffer(dummy_rain, 0, &nowhere.to_bytes(WorldPos::ORIGIN))?;
        self.lock().device = Some(device.clone());
        let dummy_field = device.create_texture(&TextureDesc::d2(
            "vfx.no_scene_field",
            1,
            1,
            Format::R32Float,
            TextureUsage::SAMPLED,
        ))?;
        self.timings.create(device, &[SIM_PASS, DRAW_PASS]);
        let caps = device.caps();
        let limit = heap_page_limit(caps.max_storage_buffer_binding_size, caps.max_buffer_size);
        self.lock().world.set_page_limit(limit);
        self.register_renderer(ctx, VfxRenderer::Sprite)?;
        self.gpu = Some(Gpu {
            view_layout,
            sim_layout,
            gather_layout,
            sprite_layout,
            inputs_layout,
            lit_inputs_layout,
            volume_inputs_layout,
            reset,
            update,
            reserve,
            spawn,
            clear,
            gather,
            sort,
            runs,
            overdraw,
            debug_layout,
            debug_lines,
            debug_quads,
            media_layout,
            media_target_layout,
            media_splat,
            smoke_layout,
            smoke_composite,
            jobs,
            steps,
            draw_jobs,
            params: None,
            user: None,
            dummy_depth,
            dummy_normal,
            dummy_wind,
            dummy_field,
            dummy_rain,
            fused: BTreeMap::new(),
            fused_failed: Default::default(),
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if self.gpu.is_none() {
            return Ok(());
        }
        self.register_loaded_renderers(ctx)?;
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
        prepare_field(state, device);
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
        // Parameter blocks and user blocks: the whole buffer when the table grew, else only the
        // rows and entries rewritten since the last frame (VFX-18), in place. Instances with
        // values waiting get their rows here, at their effect's defaults, so every row a step
        // reads is in the buffer it binds; the step writes the values (the sim pass uploads
        // them), so a frame without a step draws as before.
        state.world.reserve_params();
        let rows = state.world.param_row_count();
        let entries = state.world.user_block().len();
        let grown_rows = rows > 0 && gpu.params.is_none_or(|(_, n)| n != rows);
        let grown_user = gpu.user.is_none_or(|(_, n)| n != entries);
        if grown_rows {
            let params = state.world.emitter_params();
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
        if grown_user {
            let bytes: Vec<u8> = state
                .world
                .user_block()
                .iter()
                .flat_map(|entry| entry.iter().flat_map(|v| float_bytes(v)))
                .collect();
            let buffer = device.create_buffer(&BufferDesc::new(
                "vfx.user",
                bytes.len() as u64,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            device.write_buffer(buffer, 0, &bytes)?;
            if let Some((old, _)) = gpu.user.replace((buffer, entries)) {
                device.destroy_buffer(old);
            }
        }
        let (params_buffer, user_buffer) = (gpu.params.map(|p| p.0), gpu.user.map(|u| u.0));
        let world = &mut state.world;
        let mut dirty_rows = std::mem::take(&mut state.dirty_rows);
        let mut dirty_user = std::mem::take(&mut state.dirty_user);
        world.take_param_updates(|row| dirty_rows.push(row), |e| dirty_user.push(e));
        if !grown_rows && let Some(buffer) = params_buffer {
            for &row in &dirty_rows {
                let bytes = float_bytes(&world.param_row(row));
                device.write_buffer(
                    buffer,
                    u64::from(row) * EMITTER_PARAMS_BYTES as u64,
                    &bytes,
                )?;
            }
        }
        if !grown_user && let Some(buffer) = user_buffer {
            for &e in &dirty_user {
                let entry = &world.user_block()[e as usize];
                let bytes: Vec<u8> = entry.iter().flat_map(|v| float_bytes(v)).collect();
                device.write_buffer(buffer, u64::from(e) * USER_ENTRY_BYTES, &bytes)?;
            }
        }
        dirty_rows.clear();
        dirty_user.clear();
        state.dirty_rows = dirty_rows;
        state.dirty_user = dirty_user;
        if state.fused_kernels {
            for system in 0..state.world.system_count() {
                if gpu.fused.contains_key(&system) || gpu.fused_failed.contains(&system) {
                    continue;
                }
                let id = VfxSystemId(system);
                let built = match state.world.kernel(id) {
                    Some(Ok(kernel)) => {
                        let source = format!(
                            "{VIEW_WGSL}{COMMON_WGSL}{RAIN_OCCLUSION_WGSL}{SIM_WGSL}{}",
                            kernel.wgsl
                        );
                        let pipeline = |entry: &str| {
                            create_pipeline(
                                device,
                                ctx.shaders,
                                PipelineDesc::Compute(ComputePipelineDesc {
                                    label: format!("vfx.fused{system}.{entry}"),
                                    shader: ctx.shaders.stage(&source, entry),
                                    layouts: vec![gpu.view_layout, gpu.sim_layout],
                                    push_constant_bytes: 0,
                                }),
                            )
                        };
                        pipeline("update")
                            .and_then(|update| Ok((update, pipeline("spawn")?)))
                            .map_err(|e| e.to_string())
                    }
                    Some(Err(e)) => Err(e.to_string()),
                    None => continue,
                };
                match built {
                    Ok((update, spawn)) => {
                        gpu.fused.insert(system, FusedPipelines { update, spawn });
                    }
                    Err(why) => {
                        gpu.fused_failed.insert(system);
                        state.kernel_stats.errors.push((id, why));
                    }
                }
            }
            state.kernel_stats.fused_systems = gpu.fused.len() as u32;
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let Some((params, param_rows)) = self.gpu.as_ref().and_then(|g| g.params) else {
            return;
        };
        let Some((user_block, user_entries)) = self.gpu.as_ref().and_then(|g| g.user) else {
            return;
        };
        let new_frame = self.culled_frame != Some(ctx.frame);
        self.culled_frame = Some(ctx.frame);
        if new_frame {
            self.resolve_draws();
        }
        let Some(gpu) = &self.gpu else { return };
        let (heap, origin, lit_live, volume_live) = {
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
            let heap = state
                .heap
                .as_ref()
                .map(|h| (h.particles, h.dead, h.page_params, h.counters));
            (heap, origin, state.lit_live, state.volume_live)
        };
        let Some((particles, dead, page_params, counters)) = heap else {
            return;
        };
        let view_layout = gpu.view_layout;
        let timings = self.timings.clone();

        // Smoke in the fog (ENV-18): the runs whose emitter has a `FogMedium`, added to the
        // view's media target when the view publishes one.
        let media = {
            let mut state = self.lock();
            let runs: Vec<MediaRun> = state
                .world
                .particle_runs()
                .into_iter()
                .filter_map(|(base, capacity, params)| {
                    let medium = state
                        .emitter_media
                        .get(params as usize)
                        .copied()
                        .flatten()?;
                    Some(MediaRun {
                        base,
                        capacity,
                        params,
                        medium,
                    })
                })
                .collect();
            let shift = state
                .sim_origin
                .map_or(Vec3::ZERO, |old| old.relative_to(origin));
            if runs.is_empty() {
                None
            } else {
                let (jobs, slots) = job_bytes(&runs);
                let (head, groups) = head_bytes(runs.len() as u32, slots, MAX_GROUPS, shift);
                media_buffers(
                    ctx.device,
                    &mut state.media_buffers,
                    view.id,
                    ctx.frame,
                    jobs.len() as u64,
                )
                .map(|(jobs_buffer, head_buffer)| (jobs, head, groups, jobs_buffer, head_buffer))
            }
        };
        if let Some((jobs, head, groups, jobs_buffer, head_buffer)) = media {
            let (media_layout, media_target_layout, media_splat) =
                (gpu.media_layout, gpu.media_target_layout, gpu.media_splat);
            graph.add_pass(
                FOG_MEDIA_PASS,
                InsertionPoint::MaterialResolve,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    let writes = MediaWrites::declare(pass);
                    Box::new(move |ctx| {
                        let (Some((grid, target)), Some(view_uniforms)) =
                            (writes.resolve(ctx), ctx.view_uniforms())
                        else {
                            return;
                        };
                        ctx.encoder.update_buffer(jobs_buffer, 0, &jobs);
                        ctx.encoder.update_buffer(head_buffer, 0, &head);
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new(FOG_MEDIA_PASS));
                        ctx.encoder.set_pipeline(media_splat);
                        ctx.bind_sequential(
                            0,
                            "vfx.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            FOG_MEDIA_PASS,
                            media_layout,
                            [
                                BindingResource::buffer(params),
                                BindingResource::buffer(particles),
                                BindingResource::buffer(jobs_buffer),
                                BindingResource::buffer(head_buffer),
                            ],
                        );
                        ctx.bind_sequential(
                            2,
                            "vfx.fog_media_target",
                            media_target_layout,
                            [
                                BindingResource::buffer(grid),
                                BindingResource::buffer(target),
                            ],
                        );
                        ctx.encoder.dispatch(groups[0], groups[1], 1);
                        ctx.encoder.end_compute_pass();
                    })
                },
            );
        }

        if self.simulated_frame != Some(ctx.frame) {
            self.simulated_frame = Some(ctx.frame);
            let shared = self.shared.clone();
            let (sim_layout, jobs_buffer, steps_buffer, draw_jobs) =
                (gpu.sim_layout, gpu.jobs, gpu.steps, gpu.draw_jobs);
            let (reset, update, reserve, spawn) = (gpu.reset, gpu.update, gpu.reserve, gpu.spawn);
            let fused = if self.lock().fused_kernels {
                gpu.fused.clone()
            } else {
                BTreeMap::new()
            };
            let (dummy_depth, dummy_normal) = (gpu.dummy_depth, gpu.dummy_normal);
            let (dummy_wind, dummy_field) = (gpu.dummy_wind, gpu.dummy_field);
            let dummy_rain = gpu.dummy_rain;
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
                    let rain = RainReads::declare(pass);
                    pass.side_effect();
                    Box::new(move |ctx| {
                        let Some(view_buffer) = ctx.view_uniforms() else {
                            return;
                        };
                        let (rain_map, rain_params) =
                            rain.resolve(ctx).unwrap_or((dummy_field, dummy_rain));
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
                        // The frame's wind (VFX-12), with the volume's corner in simulation
                        // space.
                        let wind = state.wind;
                        let volume = wind.volume.filter(|v| is_wind_volume(device, v.texture));
                        let wind = VfxWind { volume, ..wind };
                        let wind_tex = volume.map_or(dummy_wind, |v| v.texture);
                        let wind_words = wind_uniform(&wind, origin, device);
                        // The scene field (VFX-20), when the prepare filled one this frame.
                        let (field_tex, field_words, field_base) = field_uniform(state, origin);
                        let field_tex = field_tex.unwrap_or(dummy_field);
                        let mut plans = Vec::new();
                        for s in 0..steps {
                            let jobs = state.world.plan_step();
                            let shift = if s == 0 { shift } else { Vec3::ZERO };
                            let mut groups = Vec::new();
                            let mut offset = 0;
                            for (g, (pipelines, group)) in
                                sim_groups(&jobs, &fused).into_iter().enumerate()
                            {
                                let (bytes, update_total, spawn_total) =
                                    encode_jobs(&group, origin);
                                let count = group.len() as u32;
                                let at = s * STEP_JOB_REGION + offset;
                                let _ = device.write_buffer(jobs_buffer, at, &bytes);
                                let uniform_at =
                                    (s * MAX_SIM_GROUPS as u64 + g as u64) * UNIFORM_REGION;
                                let mut uniform =
                                    bytes_of(&[count, update_total, spawn_total, collide as u32]);
                                uniform.extend(float_bytes(&[shift.x, shift.y, shift.z, dt]));
                                uniform.extend(float_bytes(&wind_words));
                                uniform.extend(float_bytes(&field_words));
                                uniform.extend(bytes_of(&field_base));
                                let _ = device.write_buffer(steps_buffer, uniform_at, &uniform);
                                groups.push(GroupPlan {
                                    jobs_offset: at,
                                    jobs_bytes: bytes.len() as u64,
                                    uniform: uniform_at,
                                    count,
                                    update_total,
                                    spawn_total,
                                    fused: pipelines,
                                });
                                if pipelines.is_some() {
                                    state.kernel_stats.fused_groups += 1;
                                } else {
                                    state.kernel_stats.shared_groups += 1;
                                }
                                offset =
                                    (offset + bytes.len() as u64).next_multiple_of(UNIFORM_REGION);
                            }
                            plans.push(groups);
                        }
                        // Values applied at these steps (VFX-18): rows and entries the prepare
                        // reserved, rewritten in place before the dispatches read them.
                        let world = &mut state.world;
                        let (mut rows, mut entries) = (Vec::new(), Vec::new());
                        world.take_param_updates(|r| rows.push(r), |e| entries.push(e));
                        for row in rows {
                            if (row as usize) < param_rows {
                                let bytes = float_bytes(&world.param_row(row));
                                let at = u64::from(row) * EMITTER_PARAMS_BYTES as u64;
                                let _ = device.write_buffer(params, at, &bytes);
                            }
                        }
                        for e in entries {
                            if (e as usize) < user_entries {
                                let bytes: Vec<u8> = world.user_block()[e as usize]
                                    .iter()
                                    .flat_map(|v| float_bytes(v))
                                    .collect();
                                let at = u64::from(e) * USER_ENTRY_BYTES;
                                let _ = device.write_buffer(user_block, at, &bytes);
                            }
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
                        state.drawn = drawn;
                        drop(guard);

                        let mut desc = ComputePassDesc::new(SIM_PASS);
                        desc.timestamps = timings.pass(SIM_PASS);
                        ctx.encoder.begin_compute_pass(&desc);
                        ctx.bind_desc(0, &view_group(view_layout, view_buffer));
                        // Groups touch disjoint records and slots, so each runs its four
                        // dispatches in turn.
                        for g in plans.into_iter().flatten() {
                            if g.count == 0 {
                                continue;
                            }
                            ctx.bind_sequential(
                                1,
                                "vfx.simulate",
                                sim_layout,
                                [
                                    range(jobs_buffer, g.jobs_offset, g.jobs_bytes),
                                    BindingResource::buffer(params),
                                    BindingResource::buffer(particles),
                                    BindingResource::buffer(dead),
                                    BindingResource::buffer(counters),
                                    range(steps_buffer, g.uniform, UNIFORM_REGION),
                                    BindingResource::Texture(depth_tex.unwrap_or(dummy_depth)),
                                    BindingResource::Texture(normal_tex.unwrap_or(dummy_normal)),
                                    BindingResource::buffer(user_block),
                                    BindingResource::Texture(wind_tex),
                                    BindingResource::Texture(field_tex),
                                    BindingResource::Texture(rain_map),
                                    BindingResource::buffer(rain_params),
                                ],
                            );
                            let (update, spawn) =
                                g.fused.map_or((update, spawn), |f| (f.update, f.spawn));
                            dispatch(ctx.encoder, reset, g.count);
                            dispatch(ctx.encoder, update, g.update_total);
                            dispatch(ctx.encoder, reserve, g.count);
                            dispatch(ctx.encoder, spawn, g.spawn_total);
                        }
                        ctx.encoder.end_compute_pass();
                        timings.resolve(ctx.encoder, SIM_PASS);
                    })
                },
            );
        }

        if graph.texture(SCENE_HDR).is_none() {
            return;
        }
        let shared = self.shared.clone();
        let (gather_layout, sprite_layout, draw_jobs) =
            (gpu.gather_layout, gpu.sprite_layout, gpu.draw_jobs);
        let (inputs_layout, lit_inputs_layout) = (gpu.inputs_layout, gpu.lit_inputs_layout);
        let volume_inputs_layout = gpu.volume_inputs_layout;
        let (clear, gather, sort, runs) = (gpu.clear, gpu.gather, gpu.sort, gpu.runs);
        let (overdraw, debug_layout) = (gpu.overdraw, gpu.debug_layout);
        let (debug_lines, debug_quads) = (gpu.debug_lines, gpu.debug_quads);
        let dummy_depth = gpu.dummy_depth;
        let timed = self.timed_frame != Some(ctx.frame);
        if timed {
            self.timed_frame = Some(ctx.frame);
        }
        let view_id = view.id;
        let bindings = ctx.scene.forward_bindings();
        let camera = view.position.relative_to(origin);
        let frustum = ViewFrustum {
            origin,
            planes: view.view_proj(origin).frustum_planes(),
        };
        // The occluders whose volume meets the view (VFX-11): never culled by particle bounds.
        let smoke = {
            let state = self.lock();
            let floor = state.world.settings().smoke_floor;
            let seen: Vec<crate::Occluder> = state
                .world
                .occluders()
                .into_iter()
                .map(|(_, o)| o)
                .filter(|o| {
                    let (lo, hi) = sight_bounds(&o.volume);
                    frustum.sees_box(lo, hi)
                })
                .collect();
            // A floor of 0 draws nothing, so the frame is the one without the smoke.
            (floor > 0.0 && !seen.is_empty()).then(|| smoke_bytes(&seen, floor, origin))
        };
        let frame = ctx.frame;
        // The queue's depth, measured from VFX's own origin: the key only depends on positions
        // relative to the eye, so it is the glass's key (VFX-26).
        let sort_view = SortView {
            eye: camera,
            ..SortView::new(view, ctx.scene)
        };
        // One queue item per visible emitter (or per draw past the run limit), far to near.
        let (items, debug) = {
            let mut state = self.lock();
            let debug = state.debug;
            let inputs = queue_inputs(&state, frustum, debug == VfxDebugView::Overdraw);
            let plan = plan_groups(&inputs, camera, MAX_DRAW_RUNS);
            let mut keys: Vec<DrawKey> = Vec::new();
            let items: Vec<TranslucentItem> = plan
                .groups
                .iter()
                .enumerate()
                .map(|(g, group)| {
                    let batch = match keys.iter().position(|k| *k == group.key) {
                        Some(b) => b,
                        None => {
                            keys.push(group.key);
                            keys.len() - 1
                        }
                    };
                    TranslucentItem {
                        layer: TranslucentLayer::Sorted,
                        depth: sort_view.depth(group.centre),
                        tie: u64::from(group.records.first().copied().unwrap_or(0)),
                        batch: Some(batch as u64),
                        payload: g as u32,
                    }
                })
                .collect();
            state.queued.insert(
                view_id,
                Queued {
                    frame,
                    plan,
                    runs: None,
                },
            );
            (items, debug)
        };
        // Sorts the view's particles into the queue's runs, before the queue's pass draws them.
        graph.add_pass(
            DRAW_PASS,
            InsertionPoint::Translucency,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                Box::new(move |ctx| {
                    let Some(view_buffer) = ctx.view_uniforms() else {
                        return;
                    };
                    let device = ctx.device;
                    let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
                    let state = &mut *guard;
                    state.view_draws.remove(&view_id);
                    let total = state.draw_total;
                    let since = state.since_step;
                    let over = debug == VfxDebugView::Overdraw;
                    let plan = (total > 0).then(|| plan_view(state, view_id, frame, camera));
                    let Some(plan) = plan.filter(|p| !p.runs.is_empty()) else {
                        return;
                    };
                    let c = &mut state.counters;
                    c.runs += plan.runs.len() as u64;
                    c.lit_runs += plan
                        .runs
                        .iter()
                        .filter(|k| !k.occluding && k.inputs.reads_forward_light())
                        .count() as u64;
                    c.volume_runs += plan
                        .runs
                        .iter()
                        .filter(|k| !k.occluding && k.inputs == ParticleInputs::ForwardVolume)
                        .count() as u64;
                    c.pixel_lit_runs += plan
                        .runs
                        .iter()
                        .filter(|k| !k.occluding && k.per_pixel)
                        .count() as u64;
                    c.dropped += plan.dropped as u64;
                    c.collapsed += plan.collapsed as u64;
                    let n = total.next_power_of_two().max(2);
                    let Some(bufs) = view_buffers(device, &mut state.views, view_id, n) else {
                        return;
                    };
                    let r = plan.runs.len() as u32;
                    // Each job's run, ribbons marked; then each run's vertices per particle.
                    let mut slots: Vec<u32> = plan
                        .job_slots
                        .iter()
                        .map(|&slot| match plan.runs.get(slot as usize) {
                            Some(k) if k.renderer == VfxRenderer::Ribbon => slot | RIBBON_SLOT,
                            _ => slot,
                        })
                        .collect();
                    slots.extend(plan.runs.iter().map(|k| VERTICES[k.renderer.index()]));
                    let _ = device.write_buffer(bufs.job_slots, 0, &bytes_of(&slots));
                    let stages = sort_stages(n);
                    let count = plan.job_slots.len() as u32;
                    let mut uniform = Vec::with_capacity((stages.len() + 1) * 256);
                    for (j, k) in std::iter::once((0, 0)).chain(stages.iter().copied()) {
                        let mut region = bytes_of(&[count, total, n, r, j, k, 0, 0]);
                        region.resize(UNIFORM_REGION as usize, 0);
                        uniform.extend(region);
                    }
                    let _ = device.write_buffer(bufs.uniforms, 0, &uniform);
                    let lerp = float_bytes(&[since, 1.0 / STEP_HZ as f32, 0.0, 0.0]);
                    let _ = device.write_buffer(bufs.uniforms, DRAW_REGION, &lerp);
                    // Last frame's group 2s are done with; the recorder makes this frame's.
                    for group in bufs.groups.drain(..) {
                        device.destroy_bind_group(group);
                    }
                    let (entries, args, uniforms, job_slots) =
                        (bufs.entries, bufs.args, bufs.uniforms, bufs.job_slots);
                    // Occluding smoke paints its own target (VFX-11 rule 3).
                    let smoke_runs: Vec<(u32, PipelineHandle, BindGroup)> = plan
                        .runs
                        .iter()
                        .enumerate()
                        .filter(|(_, k)| k.occluding && !over)
                        .map(|(i, k)| (i as u32, k.pipeline, k.group))
                        .collect();
                    if !smoke_runs.is_empty() {
                        state.smoke_draws.insert(
                            view_id,
                            SmokeDraw {
                                frame,
                                entries,
                                args,
                                uniforms,
                                runs: smoke_runs,
                            },
                        );
                    }
                    state.view_draws.insert(
                        view_id,
                        QueuedDraw {
                            frame,
                            entries,
                            args,
                            uniforms,
                            lit: plan
                                .runs
                                .iter()
                                .any(|k| k.inputs == ParticleInputs::ForwardLit),
                            volume: plan
                                .runs
                                .iter()
                                .any(|k| k.inputs == ParticleInputs::ForwardVolume),
                            runs: plan.runs,
                            group_slots: plan.group_slots,
                        },
                    );
                    drop(guard);
                    let mut desc = ComputePassDesc::new("vfx.sort");
                    if timed {
                        desc.timestamps = timings.pass(DRAW_PASS);
                    }
                    ctx.encoder.begin_compute_pass(&desc);
                    ctx.bind_desc(0, &view_group(view_layout, view_buffer));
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
                                BindingResource::buffer(job_slots),
                            ],
                        )
                    };
                    ctx.bind_desc(1, &group(0));
                    dispatch(ctx.encoder, clear, n.max(4 * r).max(4));
                    dispatch(ctx.encoder, gather, total);
                    for s in 0..stages.len() as u64 {
                        ctx.bind_desc(1, &group((s + 1) * UNIFORM_REGION));
                        dispatch(ctx.encoder, sort, n);
                    }
                    ctx.encoder.set_pipeline(runs);
                    ctx.encoder.dispatch(1, 1, 1);
                    ctx.encoder.end_compute_pass();
                    if timed {
                        timings.resolve(ctx.encoder, DRAW_PASS);
                    }
                })
            },
        );
        // The sprites, one span of the queue's order at a time, in the queue's pass.
        if !items.is_empty() {
            let shared = self.shared.clone();
            let ordered: TranslucentOrdered = {
                let shared = self.shared.clone();
                Box::new(move |spans: &[Vec<u32>]| {
                    let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(q) = state.queued.get_mut(&view_id)
                        && q.frame == frame
                    {
                        q.runs = Some(runs_from_spans(&q.plan.groups, spans, MAX_DRAW_RUNS));
                    }
                })
            };
            let setup: TranslucentSetup = Box::new(move |pass| {
                let depth = pass.texture(GBUFFER_DEPTH);
                if let Some(t) = depth {
                    pass.read_texture(t, TextureRead::Sampled);
                }
                // A view without a lit run reads none of the forward lighting.
                let reads = if lit_live {
                    ForwardLightReads::declare(pass)
                } else {
                    ForwardLightReads::default()
                };
                // Only a view with a volume run reads lighting's volume (VFX-27), so its pass
                // is culled otherwise.
                let volume_reads = if volume_live {
                    ForwardVolumeReads::declare(pass)
                } else {
                    ForwardVolumeReads::default()
                };
                // Every sprite takes the fog in front of it (ENV-19).
                let fog = ForwardFogReads::declare(pass);
                // This frame's group 2s, made on the first span: depth-only, lit, volume.
                type Groups = (BindGroup, Option<BindGroup>, Option<BindGroup>);
                let mut groups: Option<Groups> = None;
                Box::new(move |ctx, span| {
                    let Some(&first) = span.first() else { return };
                    let Some(view_buffer) = ctx.view_uniforms() else {
                        return;
                    };
                    let device = ctx.device;
                    let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                    let Some(d) = state.view_draws.get(&view_id).filter(|d| d.frame == frame)
                    else {
                        return;
                    };
                    let slot = d
                        .group_slots
                        .get(first as usize)
                        .copied()
                        .unwrap_or(NO_SLOT);
                    let Some(&key) = d.runs.get(slot as usize) else {
                        return;
                    };
                    let (entries, args, uniforms) = (d.entries, d.args, d.uniforms);
                    let (lit, volume) = (d.lit, d.volume);
                    if groups.is_none() {
                        let depth_tex = depth.and_then(|t| ctx.texture(t)).unwrap_or(dummy_depth);
                        let fog = fog.entries(ctx, &bindings);
                        let Ok(depth_group) = device.create_bind_group(&particle_inputs_group(
                            inputs_layout,
                            depth_tex,
                            fog.clone(),
                        )) else {
                            return;
                        };
                        let forward = reads.entries(ctx, &bindings);
                        let mut made = vec![depth_group];
                        // A lit or volume run never draws with the depth-only group.
                        let mut make = |desc: BindGroupDesc| match device.create_bind_group(&desc) {
                            Ok(group) => {
                                made.push(group);
                                Some(group)
                            }
                            Err(_) => None,
                        };
                        let lit_group = lit.then(|| {
                            make(particle_lit_inputs_group(
                                lit_inputs_layout,
                                depth_tex,
                                forward.clone(),
                                fog.clone(),
                            ))
                        });
                        let volume_group = volume.then(|| {
                            make(particle_volume_inputs_group(
                                volume_inputs_layout,
                                depth_tex,
                                forward,
                                fog,
                                volume_reads.entries(ctx, &bindings),
                            ))
                        });
                        if lit_group == Some(None) || volume_group == Some(None) {
                            for group in made {
                                device.destroy_bind_group(group);
                            }
                            return;
                        }
                        if let Some(bufs) = state.views.get_mut(&view_id) {
                            bufs.groups.extend(made);
                        }
                        groups = Some((depth_group, lit_group.flatten(), volume_group.flatten()));
                    }
                    drop(state);
                    let Some((depth_group, lit_group, volume_group)) = groups else {
                        return;
                    };
                    let over = debug == VfxDebugView::Overdraw;
                    let (pipeline, group2) = if over {
                        (overdraw[key.renderer.index()], depth_group)
                    } else {
                        let g2 = match key.inputs {
                            ParticleInputs::ForwardLit => lit_group.unwrap_or(depth_group),
                            ParticleInputs::ForwardVolume => volume_group.unwrap_or(depth_group),
                            ParticleInputs::Depth => depth_group,
                        };
                        (key.pipeline, g2)
                    };
                    ctx.bind_desc(0, &view_group(view_layout, view_buffer));
                    ctx.bind_sequential(
                        1,
                        "vfx.sprite",
                        sprite_layout,
                        [
                            BindingResource::buffer(params),
                            BindingResource::buffer(particles),
                            BindingResource::buffer(entries),
                            BindingResource::buffer(page_params),
                            range(uniforms, DRAW_REGION, UNIFORM_REGION),
                        ],
                    );
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.set_bind_group(2, group2);
                    if !over {
                        ctx.encoder.set_bind_group(3, key.group);
                    }
                    ctx.encoder.draw_indirect(args, 16 + 16 * u64::from(slot));
                })
            });
            ctx.translucent
                .submit_ordered(DRAW_PASS, setup, items, ordered);
        }
        // The debug overlay draws after every translucent item and the smoke (VFX-26).
        if matches!(debug, VfxDebugView::EmitterBounds | VfxDebugView::Budgets) {
            let shared = self.shared.clone();
            let setup: TranslucentSetup = Box::new(move |_pass| {
                Box::new(move |ctx, _span| {
                    let Some(view_buffer) = ctx.view_uniforms() else {
                        return;
                    };
                    let overlay = {
                        let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                        debug_overlay(ctx.device, &mut state, debug)
                    };
                    let Some((buffer, vertices)) = overlay else {
                        return;
                    };
                    let pipeline = if debug == VfxDebugView::Budgets {
                        debug_quads
                    } else {
                        debug_lines
                    };
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_desc(0, &view_group(view_layout, view_buffer));
                    ctx.bind_sequential(
                        1,
                        "vfx.debug",
                        debug_layout,
                        [BindingResource::buffer(buffer)],
                    );
                    ctx.encoder.draw(vertices, 1, 0, 0);
                })
            });
            ctx.translucent
                .submit(DEBUG_SOURCE, setup, vec![after_item(AFTER_DEBUG)]);
        }
        if let Some(smoke) = smoke {
            self.build_smoke(
                graph,
                ctx,
                smoke,
                view_id,
                frame,
                [params, particles, page_params],
            );
        }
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
            ("draw_runs", state.counters.runs),
            ("lit_runs", state.counters.lit_runs),
            ("volume_runs", state.counters.volume_runs),
            ("pixel_lit_runs", state.counters.pixel_lit_runs),
            ("draw_runs_dropped", state.counters.dropped),
            ("draw_runs_collapsed", state.counters.collapsed),
            ("scene_field_rays", state.field_rays as u64),
            ("scene_field_cells", state.field.surfaces() as u64),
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

/// An emitter's bounds about `position` and their centre, relative to `origin`.
fn emitter_box(state: &Shared, params: u32, position: WorldPos) -> (WorldPos, WorldPos, Vec3) {
    let (min, max) = state
        .emitter_local_bounds
        .get(params as usize)
        .copied()
        .unwrap_or(([0.0; 3], [0.0; 3]));
    let offset = |v: [f32; 3]| position.offset(Vec3::new(v[0], v[1], v[2]));
    let mid = |i: usize| (min[i] + max[i]) * 0.5;
    let centre = position.offset(Vec3::new(mid(0), mid(1), mid(2)));
    (offset(min), offset(max), centre.relative_to(state.origin))
}

/// The view's smoke-in-the-fog job buffer (grown to hold `bytes`) and head uniform (ENV-18).
fn media_buffers(
    device: &Device,
    buffers: &mut HashMap<ViewId, (Buffer, u64, Buffer, u64)>,
    view: ViewId,
    frame: u64,
    bytes: u64,
) -> Option<(Buffer, Buffer)> {
    let want = bytes.max(FOG_MEDIA_JOB_BYTES).next_power_of_two();
    if let Some((jobs, size, head, last)) = buffers.get_mut(&view) {
        *last = frame;
        if *size >= want {
            return Some((*jobs, *head));
        }
        let grown = device
            .create_buffer(&BufferDesc::new(
                "vfx.fog_media_jobs",
                want,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
            .ok()?;
        device.destroy_buffer(*jobs);
        *jobs = grown;
        *size = want;
        return Some((grown, *head));
    }
    let jobs = device
        .create_buffer(&BufferDesc::new(
            "vfx.fog_media_jobs",
            want,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))
        .ok()?;
    let Ok(head) = device.create_buffer(&BufferDesc::new(
        "vfx.fog_media_head",
        FOG_MEDIA_HEAD_BYTES,
        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
    )) else {
        device.destroy_buffer(jobs);
        return None;
    };
    buffers.insert(view, (jobs, want, head, frame));
    Some((jobs, head))
}

/// The view's queue inputs at build (VFX-26): every emitter the next step may draw that has a
/// draw and whose bounds meet the view. Occluding effects paint the smoke target instead, so
/// they are left out, except in the overdraw view, which draws them in the scene.
fn queue_inputs(state: &Shared, frustum: ViewFrustum, with_occluding: bool) -> Vec<RunInput> {
    let mut out = Vec::new();
    for c in state.world.draw_candidates() {
        if c.occluding && !with_occluding {
            continue;
        }
        let Some(mut key) = state
            .emitter_draws
            .get(c.params as usize)
            .copied()
            .flatten()
        else {
            continue;
        };
        if key.renderer == VfxRenderer::Ribbon {
            // A ribbon joins its own particles only: a run of its own.
            key.chain = c.record + 1;
        }
        key.occluding = c.occluding;
        let (lo, hi, centre) = emitter_box(state, c.params, c.position);
        if !c.occluding && !frustum.sees_box(lo, hi) {
            continue;
        }
        out.push(RunInput {
            record: c.record,
            centre,
            key,
            visible: true,
        });
    }
    out
}

/// A view's run table this frame: the queue's spans, then the smoke paint's runs.
struct ViewPlan {
    /// Each drawn job's run slot, or [`NO_SLOT`].
    job_slots: Vec<u32>,
    runs: Vec<DrawKey>,
    /// Each queue group's run slot.
    group_slots: Vec<u32>,
    collapsed: bool,
    dropped: u32,
}

/// Lays this frame's drawn jobs out in the view's runs: a job in a queue group takes its span's
/// run; an occluding job not in the queue takes a smoke paint run, ordered by [`plan_runs`]
/// after the queue's.
fn plan_view(state: &mut Shared, view: ViewId, frame: u64, camera: Vec3) -> ViewPlan {
    let queued = state
        .queued
        .get(&view)
        .filter(|q| q.frame == frame)
        .and_then(|q| q.runs.as_ref().map(|r| (q, r)));
    let mut record_slots: HashMap<u32, u32> = HashMap::new();
    let (mut runs, group_slots, mut dropped, mut collapsed) = match queued {
        Some((q, r)) => {
            for (g, group) in q.plan.groups.iter().enumerate() {
                let slot = r.group_slots.get(g).copied().unwrap_or(NO_SLOT);
                if slot != NO_SLOT {
                    for &record in &group.records {
                        record_slots.insert(record, slot);
                    }
                }
            }
            (
                r.runs.clone(),
                r.group_slots.clone(),
                q.plan.dropped + r.dropped,
                q.plan.collapsed,
            )
        }
        None => (Vec::new(), Vec::new(), 0, false),
    };
    let mut job_slots = vec![NO_SLOT; state.drawn.len()];
    let mut smoke_jobs = Vec::new();
    let mut smoke_inputs = Vec::new();
    // Occluding effects whose lit paint fell back, and whether it found an unlit draw.
    let mut fallbacks: Vec<(u32, bool)> = Vec::new();
    for (j, job) in state.drawn.iter().enumerate() {
        if let Some(&slot) = record_slots.get(&job.record) {
            job_slots[j] = slot;
            continue;
        }
        if !job.occluding {
            continue;
        }
        let index = job.params as usize;
        let Some(mut key) = state.emitter_draws.get(index).copied().flatten() else {
            continue;
        };
        if key.renderer == VfxRenderer::Ribbon {
            key.chain = job.record + 1;
        }
        // Occluding paint lights the same way on every tier: unlit (VFX-11 rule 4).
        if key.inputs.reads_forward_light() {
            let unlit = state.emitter_unlit_draws.get(index).copied().flatten();
            if !state.smoke_lit_logged.contains(&job.system) {
                fallbacks.push((job.system, unlit.is_some()));
            }
            match unlit {
                Some(unlit) => {
                    key = DrawKey {
                        chain: key.chain,
                        ..unlit
                    }
                }
                None => continue,
            }
        }
        key.occluding = true;
        let (_, _, centre) = emitter_box(state, job.params, job.position);
        smoke_jobs.push(j);
        smoke_inputs.push(RunInput {
            record: job.record,
            centre,
            key,
            // Occluding smoke is never culled by its particles' bounds (VFX-11 rule 4).
            visible: true,
        });
    }
    for (system, unlit) in fallbacks {
        if state.smoke_lit_logged.insert(system) {
            if unlit {
                tracing::warn!(
                    "vfx: occluding effect {system} has a lit material; its smoke paint draws unlit"
                );
            } else {
                tracing::warn!(
                    "vfx: occluding effect {system} has a lit material and no default unlit one; \
                     its smoke paint is not drawn"
                );
            }
        }
    }
    if !smoke_inputs.is_empty() {
        let first = runs.len() as u32;
        let smoke = plan_runs(&smoke_inputs, camera, MAX_DRAW_RUNS - runs.len());
        for (k, j) in smoke_jobs.into_iter().enumerate() {
            let slot = smoke.job_slots[k];
            job_slots[j] = if slot == NO_SLOT {
                NO_SLOT
            } else {
                first + slot
            };
        }
        runs.extend(smoke.runs);
        dropped += smoke.dropped;
        collapsed |= smoke.collapsed;
    }
    ViewPlan {
        job_slots,
        runs,
        group_slots,
        collapsed,
        dropped,
    }
}

/// The view's smoke composite buffer holding `bytes`, grown to fit them.
fn smoke_buffer(
    device: &Device,
    buffers: &mut HashMap<ViewId, (Buffer, u64, u64)>,
    view: ViewId,
    frame: u64,
    bytes: &[u8],
) -> Option<Buffer> {
    let size = bytes.len() as u64;
    if buffers.get(&view).is_none_or(|(_, cap, _)| *cap < size) {
        let cap = size
            .next_power_of_two()
            .max(SMOKE_HEADER_BYTES + 4 * SMOKE_OCCLUDER_BYTES);
        let buffer = device
            .create_buffer(&BufferDesc::new(
                "vfx.smoke",
                cap,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
            .ok()?;
        if let Some((old, _, _)) = buffers.insert(view, (buffer, cap, frame)) {
            device.destroy_buffer(old);
        }
    }
    let entry = buffers.get_mut(&view)?;
    entry.2 = frame;
    let buffer = entry.0;
    device.write_buffer(buffer, 0, bytes).ok()?;
    Some(buffer)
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
                    "vfx.run_args",
                    RUN_ARGS_BYTES,
                    storage | BufferUsage::INDIRECT,
                ))
                .ok()?;
            let job_slots = device
                .create_buffer(&BufferDesc::new(
                    "vfx.job_slots",
                    (MAX_RECORDS as u64 + MAX_DRAW_RUNS as u64) * 4,
                    storage,
                ))
                .ok()?;
            let uniforms = device
                .create_buffer(&BufferDesc::new(
                    "vfx.sort_stages",
                    DRAW_REGION + UNIFORM_REGION,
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
                job_slots,
                groups: Vec::new(),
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
        let Some(device) = euc_rhi::Device::headless_for_test() else {
            return;
        };
        let runtime = MaterialRuntime::new(&device, euc_materials::MaterialSettings::default())
            .unwrap()
            .shared();
        let mut feature = VfxFeature::new(runtime);
        let vfx = feature.vfx();
        assert!(feature.apply_setting(DEBUG_VIEW, &SettingValue::Text("overdraw".into())));
        assert_eq!(vfx.debug_view(), VfxDebugView::Overdraw);
        assert!(!feature.apply_setting(DEBUG_VIEW, &SettingValue::Text("lens".into())));
        assert!(!feature.apply_setting(DEBUG_VIEW, &SettingValue::Int(1)));
        assert_eq!(vfx.debug_view(), VfxDebugView::Overdraw);
    }

    #[test]
    fn the_smoke_composite_matches_its_cpu_side() {
        // The sky distance and the buffer layout the WGSL reads.
        assert!(SMOKE_WGSL.contains(&format!("SMOKE_SKY_M: f32 = {SMOKE_SKY_M:.1};")));
        // The composite's loop bound is gameplay's sight-blocker cap (VFX-25).
        assert!(SMOKE_WGSL.contains(&format!(
            "const MAX_OCCLUDERS: u32 = {}u;",
            euc_math::MAX_LIVE_SIGHT_BLOCKERS
        )));
        let occluder = crate::Occluder {
            volume: euc_math::SightVolume {
                centre: WorldPos::ORIGIN.offset(Vec3::new(1.0, 2.0, 3.0)),
                shape: euc_math::SightShape::Sphere { radius: 2.0 },
                core_depth: 4.0,
            },
            colour: [0.1, 0.2, 0.3],
        };
        let bytes = smoke_bytes(&[occluder, occluder], 0.5, WorldPos::ORIGIN);
        assert_eq!(
            bytes.len() as u64,
            SMOKE_HEADER_BYTES + 2 * SMOKE_OCCLUDER_BYTES
        );
        let f = |i: usize| f32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        assert_eq!([f(0), f(1)], [2.0, 0.5]);
        assert_eq!([f(4), f(5), f(6), f(7)], [1.0, 2.0, 3.0, 0.0]);
        // Extinction: core depth over the diameter.
        assert_eq!([f(8), f(11)], [2.0, 1.0]);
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
