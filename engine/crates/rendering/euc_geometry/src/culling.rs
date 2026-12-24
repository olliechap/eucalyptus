//! GPU culling and LOD selection: a [`RenderFeature`] that, per view, tests every instance of the
//! GPU scene against the frustum and last frame's hierarchical depth buffer (HZB), picks a
//! discrete LOD by projected error, and writes the renderer's indirect draw buffers
//! ([`euc_renderer::DRAW_ARGS`], [`euc_renderer::DRAW_COUNTS`], [`euc_renderer::DRAW_VISIBLE`]).
//! It then builds this frame's HZB from the G-buffer depth, without any water, for the next
//! frame.
//!
//! The first pass tests against the previous frame's HZB with the previous view-projection.
//! With `geo.two_pass_occlusion` (on by default) the instances it occlusion culls go on a
//! candidate list instead of being dropped: after the G-buffer pass, at
//! [`InsertionPoint::MaterialClassify`], the HZB is built from this frame's depth and the
//! candidates are tested against it with this frame's view-projection. Those it does not hide go
//! into the late draw lists ([`euc_renderer::LATE_DRAW_ARGS`]), which the renderer draws over
//! the G-buffer at [`InsertionPoint::MaterialResolve`], so an instance that comes out from behind
//! an occluder draws the frame it is visible. Every instance is in at most one of the two lists:
//! the late pass sees only what the first culled. The HZB is built again at
//! [`InsertionPoint::PostGeometry`] with the late draws in it, for the next frame. Without the
//! setting, and in shadow views and frozen views, there is one pass and a disoccluded instance
//! can appear a frame late. The meshlet cull ([`crate::meshlet`]) has one pass.
//!
//! `PostGeometry` is after everything opaque and before water, which writes its surface into the
//! G-buffer's depth at [`InsertionPoint::Lighting`]. So what lies under water is tested against
//! the opaque scene alone: a pyramid cannot say that something in it can be seen through
//! (GEOM-33).
//!
//! Under the renderer's `visbuffer` pipeline ([`visbuffer_active`]) the feature also makes the
//! visibility buffer for every view but shadows ([`crate::visbuffer`]): both passes write the
//! records of each instance they keep that an id raster draws, at the LOD they chose, and the
//! id raster draws each pass's records at `MaterialClassify`, the first pass's before the HZB of
//! this frame's depth is built and the late pass's after the late cull. The draw lists are
//! written as before, for shadows, translucency, features that still raster-draw their
//! materials, and the debug views.
//!
//! `geo.freeze_culling` keeps each main view's draw lists from the frame it was turned on and
//! replays them, so the camera can move and show what was culled from where it stood. Shadow
//! views always cull. A frozen view culls again when the scene's instance count or capacity
//! changes, since its lists name instance slots. With [`crate::debug::GeometryDebugFeature`]
//! showing occlusion, the cull also lists occlusion-culled instances in draw bins 8 to 15.

use std::collections::HashMap;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};

use crate::impostor::{Impostors, IMPOSTOR_HANDOVER};
use crate::instancing::{
    batch_keys, BatchRun, Batcher, CullDataBuffer, DrawListLayout, InstanceCulling,
    BATCH_PARAMS_BYTES, CULL_TABLE_WGSL,
};
use crate::meshlet::{MeshletCull, MeshletPath, MeshletReader, Meshlets};
use crate::visbuffer::{
    initial_draws, vis_record_capacity, VisRaster, VisReader, VisTargets, ID_RASTER_WGSL,
    VIS_DRAWS, VIS_DRAW_WORDS, VIS_GROUPS,
};
use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::vis::{VIS_CLUSTER_STRIDE, VIS_CLUSTER_TRIANGLES};
use euc_renderer::{
    visbuffer_active, BufferWrite, BuildContext, GpuScene, GraphBufferDesc, GraphTexture,
    GraphTextureDesc, InsertionPoint, PassContext, PassKind, PrepareContext, Projection,
    RenderError, RenderFeature, RenderGraph, ResourceUse, TextureRead, TextureWrite, UseKind, View,
    ViewId, ViewKind, DRAW_ARGS, DRAW_BINS, DRAW_COUNTS, DRAW_VISIBLE, GBUFFER_DEPTH,
    LATE_DRAW_ARGS, LATE_DRAW_COUNTS, LATE_DRAW_VISIBLE, SHADOW_FADE_BINS, VIS_CLUSTERS, VIS_IDS,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, Format, PipelineDesc, PipelineHandle, ShaderStages, StorageAccess,
    Texture, TextureDesc, TextureUsage, ViewDimension,
};

/// The setting that sets the LOD error threshold in pixels.
pub const ERROR_THRESHOLD_PX: &str = "geo.error_threshold_px";
/// The setting that keeps the current cull results while the camera moves.
pub const FREEZE_CULLING: &str = "geo.freeze_culling";
/// Draw bins with the occlusion-culled lists: the renderer's eight, then the instances that
/// occlusion culled in the same eight bins, at `bin + DRAW_BINS`.
pub const DEBUG_DRAW_BINS: u32 = 2 * DRAW_BINS;
/// The per-view history texture holding the HZB (`R32Float`, full mip chain, min-reduced): the
/// opaque scene's depth, which no water is in.
pub const HZB: &str = "geometry.hzb";
/// The setting that re-tests occlusion-culled instances against this frame's depth.
pub const TWO_PASS_OCCLUSION: &str = "geo.two_pass_occlusion";
/// `geo.imposter_fade_m`'s default.
pub const DEFAULT_IMPOSTER_FADE_M: f32 = 8.0;
/// The setting that sets the width of the band past an instance's impostor distance over
/// which its mesh and its impostor cross-fade, in metres (GEOM-25); 0 switches at once.
pub const IMPOSTER_FADE_M: &str = "geo.imposter_fade_m";
/// Storage buffers per stage the cull's `visbuffer` variant binds: the scene's
/// ([`euc_renderer::SCENE_STORAGE_BUFFERS`]), and its own eight. Adapters with fewer (WebGPU's
/// default is 8) cull without it, and the renderer's own id raster draws the visibility buffer
/// there. The cull without it binds the scene's and five of its own, within 8 (GEOM-28).
pub const VIS_CULL_STORAGE_BUFFERS: u32 = euc_renderer::SCENE_STORAGE_BUFFERS + 8;
/// `u32` counters in a view's stats buffer ([`CullStats`] in words 0 to 13; words 14 and 15
/// count the first and the late pass's entries in the batcher's scratch, GEOM-30).
const STATS_WORDS: u64 = 16;
/// Words of a view's stats buffer before the first pass's occlusion-culled instances: the
/// stats, then the candidates' count and three words of padding; one `slot | lod << 28` word
/// each follows, one per scene slot.
const CANDIDATE_WORDS: u64 = STATS_WORDS + 4;
/// The most geometry slots whose per-view draw lists fit a 128 MiB storage binding (WebGPU's and
/// lavapipe's) in every view kind, at any scene capacity (GEOM-30): the debug view's 16 bins of
/// four LODs a geometry, 20 bytes a draw. The lists scale with the scene's capacity only below
/// 12 bytes a slot, so the batch keys are what bounds them; past this many geometries
/// [`check_draw_lists`] may refuse the frame by name.
pub const MAX_BOUNDED_GEOMETRIES: u32 = 104_857;
/// The batcher's table, per view ([`crate::instancing`]).
pub(crate) const BATCH_TABLE: &str = "geometry.batch.table";

const CULL_WGSL: &str = r#"
struct CullParams {
    instance_count: u32,
    capacity: u32,
    flags: u32,
    hzb_mips: u32,
    threshold_px: f32,
    // Unread since POST-18: the occlusion test maps NDC with `u_view`'s render sizes.
    hzb_width: f32,
    hzb_height: f32,
    // Records each group of `vis_clusters` holds.
    vis_capacity: u32,
    // With `FLAG_IMPOSTORS`: the point impostor distances are measured from (this view's
    // camera, or a shadow view's frame's first main perspective view), from the scene origin,
    // and in `w` the cross-fade band in metres (GEOM-25, GEOM-26).
    eye: vec4<f32>,
};
struct DrawArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};
@group(2) @binding(0) var<uniform> params: CullParams;
@group(2) @binding(1) var<storage, read_write> args: array<DrawArgs>;
@group(2) @binding(2) var<storage, read_write> counts: array<atomic<u32>>;
@group(2) @binding(3) var<storage, read_write> visible_out: array<u32>;
// The view's stats in words 0 to 15, then the occlusion-culled instances for the second pass:
// a count at `CANDIDATES`, entries from `CANDIDATES + 4` (one buffer, so the cull stays within
// WebGPU's 8 storage buffers a stage, GEOM-28).
@group(2) @binding(4) var<storage, read_write> stats: array<atomic<u32>>;
@group(2) @binding(5) var hzb: texture_2d<f32>;
// Per slot, with `FLAG_CULL_DATA`, the cull table (`crate::instancing::CULL_TABLE_WGSL`).
@group(2) @binding(6) var cull_table: texture_2d<u32>;
const CANDIDATES: u32 = 16u;

const FLAG_HZB: u32 = 1u;
const FLAG_SHADOW: u32 = 2u;
// List occlusion-culled instances in bins 8 to 15, with 4 added to their LOD.
const FLAG_LIST_CULLED: u32 = 4u;
// Put occlusion-culled instances on the candidate list for the second pass.
const FLAG_TWO_PASS: u32 = 8u;
// Write the records of what is kept, for the `visbuffer` pipeline.
const FLAG_VIS: u32 = 16u;
// `meshlet_slots` names instances whose records the meshlet cull writes at LOD 0.
const FLAG_MESHLET_SLOTS: u32 = 32u;
// `cull_data` holds per-instance cull data.
const FLAG_CULL_DATA: u32 = 64u;
// Hand instances past their impostor distance to the impostor path (GEOM-24).
const FLAG_IMPOSTORS: u32 = 128u;
// The batcher regroups the lists (GEOM-30): each kept instance appends its entry, its word and
// its bin, to the scratch after the visible list's `capacity` words, counted at `ENTRIES` (the
// first pass) or `ENTRIES + 1` (the late pass), and the batcher writes the draws. Without it
// each kept instance writes its own draw at `bin * capacity`.
const FLAG_BATCH: u32 = 256u;
const ENTRIES: u32 = 14u;
// The renderer's draw bins (`euc_renderer::bin_of`): skinned adds 1, mirrored
// (`INSTANCE_MIRRORED`) adds 2, a two-sided material (`MATERIAL_TWO_SIDED`) adds 4.
const DRAW_BINS: u32 = 8u;

fn draw_bin(info: vec4<u32>) -> u32 {
    return min(geometries[info.x].header.y, 1u)
        + select(0u, 2u, (info.z & INSTANCE_MIRRORED) != 0u)
        + select(0u, 4u, (material_flags(info.y) & MATERIAL_TWO_SIDED) != 0u);
}
const INSTANCE_CAST_SHADOW: u32 = 1u;
const INSTANCE_HIDDEN: u32 = 2u;

// One more than the index of the impostor `geometry`'s instances are handed to, 0 for none:
// one `u32` per geometry after the per-slot cull data (`crate::instancing`).
fn impostor_kind(geometry: u32) -> u32 {
    return cull_entry(params.capacity + geometry / 4u)[geometry % 4u];
}

// Appends `slot` to impostor `kind`'s run of the view's hand-over buffer: six more vertices in
// its draw, whose first vertex is six times the run's first word.
fn hand_over(slot: u32, kind: u32) {
    atomicAdd(&stats[13], 1u);
    let n = atomicAdd(&handover[kind * 4u], 6u) / 6u;
    let first = atomicLoad(&handover[kind * 4u + 2u]) / 6u;
    atomicStore(&handover[first + n], slot);
}

// Keeps `slot`'s entry `word` at `lod` in draw bin `bin`.
fn keep(bin: u32, word: u32, geometry: u32, lod: u32, late: bool) {
    if ((params.flags & FLAG_BATCH) != 0u) {
        let i = atomicAdd(&stats[ENTRIES + u32(late)], 1u);
        visible_out[params.capacity + 2u * i] = word;
        visible_out[params.capacity + 2u * i + 1u] = bin;
        return;
    }
    let index = atomicAdd(&counts[bin], 1u);
    let at = bin * params.capacity + index;
    let range = geometries[geometry].lods[lod];
    args[at] = DrawArgs(range.x, 1u, range.y, bitcast<i32>(range.z), at);
    visible_out[at] = word;
}

"#;

/// The cross-fade share both culls give an instance in its band (GEOM-25, GEOM-26), so the
/// meshlet cull's records and the instance cull's hand-over agree.
pub(crate) const BAND_WGSL: &str = r#"
// The impostor's share, in sixteenths, of an instance `past` metres beyond its impostor
// distance, while that is inside a cross-fade `band` (`crate::InstanceCullData::fade`); 0 past
// the band, without one, or for a slot a fading draw entry cannot hold.
fn band_share(past: f32, band: f32, slot: u32) -> u32 {
    if (band <= 0.0 || past >= band || slot > 0x00ffffffu) {
        return 0u;
    }
    return min(1u + u32(past / band * 15.0), 15u);
}

"#;

/// The LOD pick both culls share, so they agree on which of them draws a meshlet instance
/// (GEOM-19). It follows the view and scene preludes.
pub(crate) const PICK_LOD_WGSL: &str = r#"
// The coarsest LOD of `geometry` whose geometric error, seen from the camera at the sphere's
// nearest point, projects to at most `threshold` pixels (`crate::select_lod`).
fn pick_lod(c: vec3<f32>, r: f32, geometry: u32, threshold: f32) -> u32 {
    let lod_count = clamp(geometries[geometry].header.x, 1u, 4u);
    var px_per_m = u_view.jitter.z;
    if (u_view.camera_pos.w > 0.0) {
        px_per_m = u_view.jitter.z / max(length(c - u_view.camera_pos.xyz) - r, 1e-3);
    }
    var lod = 0u;
    for (var i = 1u; i < lod_count; i = i + 1u) {
        if (geometries[geometry].errors[i] * px_per_m <= threshold) {
            lod = i;
        }
    }
    return lod;
}

"#;

/// The HZB test both culls share: it reads `params.hzb_*` and `hzb` from the cull's bindings.
pub(crate) const OCCLUSION_WGSL: &str = r#"
fn corner(c: vec3<f32>, r: f32, i: u32) -> vec3<f32> {
    let s = vec3<f32>(
        select(-1.0, 1.0, (i & 1u) != 0u),
        select(-1.0, 1.0, (i & 2u) != 0u),
        select(-1.0, 1.0, (i & 4u) != 0u),
    );
    return c + s * r;
}

// True when the sphere is behind last frame's depth everywhere it covered.
fn occluded(c: vec3<f32>, r: f32) -> bool {
    return occluded_in(c, r, u_view.prev_view_proj, u_view.prev_viewport.xy);
}

// True when the sphere, projected with `view_proj`, is behind the bound HZB everywhere it
// covers. `size` is the render size the HZB was built at: its texels are that frame's pixels,
// from the top left of a pyramid that may be allocated larger (POST-18).
fn occluded_in(c: vec3<f32>, r: f32, view_proj: mat4x4<f32>, size: vec2<f32>) -> bool {
    let to_cam = u_view.camera_pos.xyz - c;
    let dist = length(to_cam);
    var unsure = dist <= r;
    var lo = vec2<f32>(1e9);
    var hi = vec2<f32>(-1e9);
    for (var i = 0u; i < 8u; i = i + 1u) {
        let clip = view_proj * vec4<f32>(corner(c, r, i), 1.0);
        unsure = unsure || clip.w <= 1e-4;
        let ndc = clip.xy / max(clip.w, 1e-4);
        lo = min(lo, ndc);
        hi = max(hi, ndc);
    }
    let near_clip = view_proj * vec4<f32>(c + to_cam / max(dist, 1e-6) * r, 1.0);
    unsure = unsure || near_clip.w <= 1e-4;
    // Partly outside the HZB's screen there is no depth to test against.
    unsure = unsure || lo.x < -1.0 || lo.y < -1.0 || hi.x > 1.0 || hi.y > 1.0;
    let px_lo = clamp(vec2<f32>(lo.x * 0.5 + 0.5, 0.5 - hi.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0)) * size;
    let px_hi = clamp(vec2<f32>(hi.x * 0.5 + 0.5, 0.5 - lo.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0)) * size;
    let extent = max(px_hi.x - px_lo.x, px_hi.y - px_lo.y);
    // At this mip the rectangle spans at most three texels a side.
    let mip = min(u32(ceil(log2(max(extent, 1.0)))), params.hzb_mips - 1u);
    var farthest = 1.0;
    // Loads run with one mip level per branch, so the level is the same in every active lane:
    // llvmpipe reads the wrong level when lanes ask for different ones.
    for (var m = 0u; m < params.hzb_mips; m = m + 1u) {
        if (m == mip) {
            let dims = textureDimensions(hzb, m);
            let t_lo = min(vec2<u32>(px_lo) >> vec2<u32>(m), dims - 1u);
            let t_hi = min(vec2<u32>(px_hi) >> vec2<u32>(m), dims - 1u);
            for (var dy = 0u; dy < 3u; dy = dy + 1u) {
                for (var dx = 0u; dx < 3u; dx = dx + 1u) {
                    let t = min(t_lo + vec2<u32>(dx, dy), t_hi);
                    farthest = min(farthest, textureLoad(hzb, vec2<i32>(t), i32(m)).r);
                }
            }
        }
    }
    // Reverse-Z: the sphere's nearest point is farther than everything drawn there.
    return !unsure && near_clip.z / near_clip.w < farthest;
}

"#;

/// The visibility buffer's bindings and record writes, in the cull's `visbuffer` variant
/// ([`VIS_CULL_STORAGE_BUFFERS`]); it follows the id raster filter.
const CULL_VIS_WGSL: &str = r#"
// The instances handed to the impostor path (`FLAG_IMPOSTORS`): one indirect draw per impostor,
// then each impostor's run of slots.
@group(2) @binding(10) var<storage, read_write> handover: array<atomic<u32>>;
// The visibility buffer's records and draws (`crate::visbuffer`), written with `FLAG_VIS`.
@group(2) @binding(7) var<storage, read_write> vis_clusters: array<vec4<u32>>;
@group(2) @binding(8) var<storage, read_write> vis_draws: array<atomic<u32>>;
// One bit per slot: the instance's records come from the meshlet cull (`FLAG_MESHLET_SLOTS`).
@group(2) @binding(9) var<storage, read> meshlet_slots: array<u32>;

// With `FLAG_VIS`: the records of a kept instance at `lod`, runs of 128 triangles of its range
// as `euc_renderer::vis::clusters_of` cuts them, appended to its group, with the impostor's
// share `fade` of a fading instance (`VisCluster::fade`, GEOM-26). Late records also count in
// the late draws, which start where the first pass's records end (`vis_late_begin`).
fn write_clusters(slot: u32, info: vec4<u32>, lod: u32, late: bool, fade: u32) {
    if ((params.flags & FLAG_VIS) == 0u || !id_raster_draws(info.y)) {
        return;
    }
    // The meshlet cull draws a meshlet instance at LOD 0; past it, this cull does (GEOM-19).
    if ((params.flags & FLAG_MESHLET_SLOTS) != 0u && lod == 0u
        && (meshlet_slots[slot >> 5u] & (1u << (slot & 31u))) != 0u) {
        return;
    }
    let range = geometries[info.x].lods[lod];
    let triangles = range.x / 3u;
    let n = (triangles + 127u) / 128u;
    if (n == 0u) {
        return;
    }
    let group = vis_group(slot, info.y);
    let k = atomicAdd(&vis_draws[group * 4u + 1u], n);
    if (late) {
        atomicAdd(&vis_draws[12u + group * 4u + 1u], n);
        atomicAdd(&stats[10], n);
    } else {
        atomicAdd(&stats[9], n);
    }
    let skinned = min(geometries[info.x].header.y, 1u);
    let head = slot | (min(lod, 15u) << 28u);
    for (var i = 0u; i < n && k + i < params.vis_capacity; i = i + 1u) {
        let count = min(triangles - i * 128u, 128u);
        vis_clusters[group * params.vis_capacity + k + i] =
            vec4<u32>(head, range.y + i * 384u, range.z, count | (skinned << 8u) | (fade << 12u));
    }
}

// Before the late cull: each group's late records start after its first-pass records.
@compute @workgroup_size(1)
fn vis_late_begin() {
    for (var g = 0u; g < 3u; g = g + 1u) {
        atomicStore(&vis_draws[12u + g * 4u + 3u], g * params.vis_capacity + atomicLoad(&vis_draws[g * 4u + 1u]));
    }
}

"#;

/// The cull without the visibility buffer: no bindings past 7, no records.
const CULL_NO_VIS_WGSL: &str = r#"
// The instances handed to the impostor path, as in the `visbuffer` variant.
@group(2) @binding(7) var<storage, read_write> handover: array<atomic<u32>>;
fn write_clusters(slot: u32, info: vec4<u32>, lod: u32, late: bool, fade: u32) {}

"#;

const CULL_MAIN_WGSL: &str = r#"
@compute @workgroup_size(64)
fn cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    // Read here, before any lane returns, and tested below with `&`, not `&&` (GEOM-27):
    // llvmpipe runs a branch's body even when no lane takes it, and a uniform load in that
    // body takes its descriptor from the first active lane, or from lane 0 when there is none,
    // whose descriptor pointer can be null. A shadow view (every lane fails the first test)
    // over enough culled instances crashed lavapipe there.
    let camera = u_view.camera_pos;
    let band = params.eye.w;
    let shadow = (params.flags & FLAG_SHADOW) != 0u;
    let slot = gid.x;
    if (slot >= params.instance_count) {
        return;
    }
    let info = instance_info(slot);
    if ((info.z & INSTANCE_HIDDEN) != 0u) {
        return;
    }
    if ((params.flags & FLAG_SHADOW) != 0u && (info.z & INSTANCE_CAST_SHADOW) == 0u) {
        return;
    }
    atomicAdd(&stats[0], 1u);
    let sphere = instance_sphere(slot);
    let c = sphere.xyz;
    let r = sphere.w;
    for (var i = 0u; i < 6u; i = i + 1u) {
        let p = u_view.planes[i];
        if (dot(p.xyz, c) + p.w < -r) {
            atomicAdd(&stats[1], 1u);
            return;
        }
    }
    var threshold = params.threshold_px;
    // A fading instance's share and draw entry bits, and whether it has passed the HZB test
    // already.
    var fade = 0u;
    var fade_word = 0u;
    var tested = false;
    if ((params.flags & FLAG_CULL_DATA) != 0u) {
        let data = cull_data(slot);
        // Main perspective views only: a shadow or orthographic view's camera is not the
        // player's.
        if (((params.flags & FLAG_SHADOW) == 0u) & (camera.w > 0.0)) {
            let distance = length(c - camera.xyz);
            if (distance < data.y || (data.z > 0.0 && distance >= data.z)) {
                atomicAdd(&stats[11], 1u);
                return;
            }
        }
        // Past its impostor distance an instance whose geometry has an impostor is drawn as it
        // (GEOM-24): tested against last frame's HZB, then handed over. Inside the cross-fade
        // band (GEOM-25) its mesh is drawn too, both with the impostor's share in their words,
        // so each keeps the pixels the other drops; past it, never as a mesh.
        let eye_distance = length(c - params.eye.xyz);
        if ((params.flags & FLAG_IMPOSTORS) != 0u && data.w > 0.0 && eye_distance >= data.w) {
            let kind = impostor_kind(info.x);
            if (kind != 0u) {
                if ((params.flags & FLAG_HZB) != 0u && occluded(c, r)) {
                    atomicAdd(&stats[2], 1u);
                    return;
                }
                fade = band_share(eye_distance - data.w, band, slot);
                if (fade == 0u) {
                    hand_over(slot, kind - 1u);
                    return;
                }
                fade_word = DRAW_FADE | (fade << 24u);
                hand_over(slot | fade_word, kind - 1u);
                tested = true;
            }
        }
        threshold = threshold * exp2(data.x);
    }
    let lod = pick_lod(c, r, info.x, threshold);
    var bin = draw_bin(info);
    // A shadow view's fading draws go to its two fading bins (GEOM-26,
    // `euc_renderer::SHADOW_FADE_BINS`), whose pipelines leave the impostor's texels; the rest
    // keep the depth-only pipelines and their early depth.
    if ((fade != 0u) & shadow) {
        bin = DRAW_BINS + min(geometries[info.x].header.y, 1u);
    }
    if (!tested && (params.flags & FLAG_HZB) != 0u && occluded(c, r)) {
        atomicAdd(&stats[2], 1u);
        if ((params.flags & FLAG_TWO_PASS) != 0u) {
            let n = atomicAdd(&stats[CANDIDATES], 1u);
            atomicStore(&stats[CANDIDATES + 4u + n], slot | (lod << 28u));
        }
        if ((params.flags & FLAG_LIST_CULLED) == 0u) {
            return;
        }
        keep(bin + DRAW_BINS, slot | ((lod + 4u) << 28u), info.x, lod, false);
        return;
    }
    atomicAdd(&stats[3], 1u);
    atomicAdd(&stats[4u + lod], 1u);
    keep(bin, slot | (lod << 28u) | fade_word, info.x, lod, false);
    write_clusters(slot, info, lod, false, fade);
}

// The second pass: each candidate the first pass occlusion culled, tested against the HZB of
// this frame's depth with this frame's view-projection. The visible ones move from occlusion
// culled to visible in the stats and go into the late lists, in the first pass's bins.
@compute @workgroup_size(64)
fn cull_late(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= atomicLoad(&stats[CANDIDATES])) {
        return;
    }
    let word = atomicLoad(&stats[CANDIDATES + 4u + gid.x]);
    let slot = word & 0x0fffffffu;
    let lod = word >> 28u;
    let sphere = instance_sphere(slot);
    if (occluded_in(sphere.xyz, sphere.w, u_view.view_proj, u_view.viewport.xy)) {
        return;
    }
    let info = instance_info(slot);
    atomicSub(&stats[2], 1u);
    atomicAdd(&stats[3], 1u);
    atomicAdd(&stats[4u + lod], 1u);
    atomicAdd(&stats[8], 1u);
    keep(draw_bin(info), slot | (lod << 28u), info.x, lod, true);
    write_clusters(slot, info, lod, true, 0u);
}
"#;

const HZB_COPY_WGSL: &str = r#"
@group(0) @binding(0) var depth_in: texture_depth_2d;
@group(0) @binding(1) var hzb_out: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn hzb_copy(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(hzb_out);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let d = textureLoad(depth_in, vec2<i32>(gid.xy), 0);
    textureStore(hzb_out, vec2<i32>(gid.xy), vec4<f32>(d, 0.0, 0.0, 0.0));
}
"#;

const HZB_REDUCE_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<r32float, write>;

// Each texel keeps the farthest (smallest reverse-Z) depth of the texels it covers. The last
// row and column also take the odd texel left over below them.
@compute @workgroup_size(8, 8)
fn hzb_reduce(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let src_dims = textureDimensions(src, 0);
    let base = gid.xy * 2u;
    var end = base + 2u;
    if (gid.x == dims.x - 1u) {
        end.x = src_dims.x;
    }
    if (gid.y == dims.y - 1u) {
        end.y = src_dims.y;
    }
    var m = 1.0;
    for (var y = base.y; y < end.y; y = y + 1u) {
        for (var x = base.x; x < end.x; x = x + 1u) {
            m = min(m, textureLoad(src, vec2<i32>(i32(x), i32(y)), 0).r);
        }
    }
    textureStore(dst, vec2<i32>(gid.xy), vec4<f32>(m, 0.0, 0.0, 0.0));
}
"#;

/// One view's culling results from the last frame that culled it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullStats {
    /// Instances considered (not hidden, and casting shadows for shadow views).
    pub tested: u32,
    pub frustum_culled: u32,
    /// Hidden by occlusion after both passes.
    pub occlusion_culled: u32,
    /// Drawn, by either pass; each visible instance is drawn once.
    pub visible: u32,
    /// Visible instances per LOD.
    pub lods: [u32; 4],
    /// Of [`Self::visible`], those the first pass culled and the second pass found visible
    /// (`geo.two_pass_occlusion`) and drew from the late lists.
    pub late: u32,
    /// Visibility buffer records the instance cull wrote, by both passes (`visbuffer`
    /// pipeline only; meshlet records are counted in [`crate::MeshletStats`]).
    pub clusters: u32,
    /// Of [`Self::clusters`], those the late pass wrote.
    pub late_clusters: u32,
    /// Instances outside their draw distance range ([`crate::InstanceCullData`]): counted in
    /// [`Self::tested`] and in no other count.
    pub distance_culled: u32,
    /// Indirect draws in the renderer's eight bins after batching, both passes: one per bin,
    /// geometry and LOD with any instance kept (0 with batching off).
    pub draws: u32,
    /// Instances past their impostor distance handed to the impostor path (GEOM-24): counted
    /// in [`Self::tested`], not in [`Self::visible`].
    pub impostors: u32,
}

/// A shared handle to read culling results after a frame.
#[derive(Clone, Default)]
pub struct CullStatsReader(Arc<Mutex<HashMap<ViewId, Buffer>>>);

impl CullStatsReader {
    /// Reads `view`'s counters back, waiting for the GPU. For tests and tools.
    pub fn read(&self, device: &Device, view: ViewId) -> Option<CullStats> {
        let buffer = *self.0.lock().ok()?.get(&view)?;
        let bytes = device.read_buffer(buffer, 0, STATS_WORDS * 4).ok()?;
        let (words, _) = bytes.as_chunks::<4>();
        let w: Vec<u32> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
        Some(CullStats {
            tested: w[0],
            frustum_culled: w[1],
            occlusion_culled: w[2],
            visible: w[3],
            lods: [w[4], w[5], w[6], w[7]],
            late: w[8],
            clusters: w[9] + w[10],
            late_clusters: w[10],
            distance_culled: w[11],
            draws: w[12],
            impostors: w[13],
        })
    }

    /// Bytes of `view`'s stats buffer: the stats, then room for the second pass's candidates
    /// in a two-pass view. For tests.
    #[doc(hidden)]
    pub fn stats_bytes(&self, device: &Device, view: ViewId) -> Option<u64> {
        let buffer = *self.0.lock().ok()?.get(&view)?;
        device.buffer_desc(buffer).map(|d| d.size)
    }
}

/// A shared handle to the draw lists frozen views captured (`geo.freeze_culling`), for
/// comparing the GPU's batched lists with the CPU twin ([`crate::draw_lists`]). For tests.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct FrozenLists(Arc<Mutex<HashMap<ViewId, FrozenEntry>>>);

/// A frozen view's arguments, counts and visible list, and its snapshot key.
type FrozenEntry = ([Buffer; 3], [u32; 5]);

impl FrozenLists {
    /// `view`'s frozen lists as the frame freezing began wrote them, waiting for the GPU: the
    /// arguments of every bin, the counts and the visible list's used entries.
    pub fn read(&self, device: &Device, view: ViewId) -> Option<crate::DrawLists> {
        let ([args, counts, visible], key) = *self.0.lock().ok()?.get(&view)?;
        let words = |buffer: Buffer| -> Option<Vec<u32>> {
            let size = device.buffer_desc(buffer)?.size;
            let bytes = device.read_buffer(buffer, 0, size).ok()?;
            Some(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect(),
            )
        };
        let (bins, stride) = (key[2] as usize, key[3] as usize);
        let args: Vec<[u32; 5]> = words(args)?
            .as_chunks::<5>()
            .0
            .iter()
            .take(bins * stride)
            .copied()
            .collect();
        let counts: Vec<u32> = words(counts)?.into_iter().take(bins).collect();
        let used = args.iter().map(|a| a[1] as usize).sum::<usize>();
        let mut visible = words(visible)?;
        visible.truncate(used);
        Some(crate::DrawLists {
            args,
            counts,
            visible,
        })
    }
}

/// One frozen view's draw lists, and its visibility buffer records under the `visbuffer`
/// pipeline, copied from the frame freezing began.
struct Snapshot {
    args: Buffer,
    counts: Buffer,
    visible: Buffer,
    /// The instance cull's records and draws, and the records' size in bytes.
    vis: Option<FrozenVis>,
    /// Scene capacity, instance count, bins, draws a bin and record capacity (0 without
    /// records) when captured; any change culls again.
    key: [u32; 5],
}

#[derive(Clone, Copy)]
struct FrozenVis {
    clusters: Buffer,
    draws: Buffer,
    size: u64,
}

impl Snapshot {
    fn new(device: &Device, sizes: [u64; 3], key: [u32; 5], vis_size: Option<u64>) -> Option<Self> {
        let make = |label: &str, size: u64| {
            device
                .create_buffer(&BufferDesc::new(
                    label,
                    size.max(16),
                    BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
                ))
                .ok()
        };
        let vis = match vis_size {
            Some(size) => Some(FrozenVis {
                clusters: make("geometry.frozen.vis_clusters", size)?,
                draws: make("geometry.frozen.vis_draws", VIS_DRAW_WORDS * 4)?,
                size,
            }),
            None => None,
        };
        Some(Self {
            args: make("geometry.frozen.args", sizes[0])?,
            counts: make("geometry.frozen.counts", sizes[1])?,
            visible: make("geometry.frozen.visible", sizes[2])?,
            vis,
            key,
        })
    }

    fn buffers(&self) -> ([Buffer; 3], Option<FrozenVis>) {
        ([self.args, self.counts, self.visible], self.vis)
    }

    fn destroy(self, device: &Device) {
        for buffer in [self.args, self.counts, self.visible] {
            device.destroy_buffer(buffer);
        }
        if let Some(vis) = self.vis {
            device.destroy_buffer(vis.clusters);
            device.destroy_buffer(vis.draws);
        }
    }
}

/// The cull's `visbuffer` variant: the same passes with the record writes, and their layout.
#[derive(Clone, Copy)]
struct VisCull {
    cull: PipelineHandle,
    cull_late: PipelineHandle,
    late_begin: PipelineHandle,
    layout: BindGroupLayout,
}

struct CullGpu {
    cull: PipelineHandle,
    cull_late: PipelineHandle,
    /// With [`VIS_CULL_STORAGE_BUFFERS`] and indirect draws with a first instance.
    vis: Option<VisCull>,
    hzb_copy: PipelineHandle,
    hzb_reduce: PipelineHandle,
    cull_layout: BindGroupLayout,
    hzb_layout_copy: BindGroupLayout,
    hzb_layout_reduce: BindGroupLayout,
    /// Bound in place of the HZB where there is none.
    dummy_hzb: Texture,
    /// Bound in place of the candidate list with one pass.
    /// Bound in place of the meshlet slot bits without meshlets.
    dummy_slots: Buffer,
    /// Bound in place of the per-slot cull data without an [`InstanceCulling`] table.
    dummy_cull_data: Texture,
    /// Bound in place of the impostor hand-over buffer where no instance is handed over.
    dummy_handover: Buffer,
    /// Regroups the draw lists into instanced draws ([`crate::instancing`]).
    batcher: Batcher,
}

/// One build of a view's HZB from the G-buffer depth: a copy into mip 0, then min-reductions.
#[derive(Clone, Copy)]
struct HzbBuild {
    copy: PipelineHandle,
    reduce: PipelineHandle,
    copy_layout: BindGroupLayout,
    reduce_layout: BindGroupLayout,
    target: GraphTexture,
    width: u32,
    height: u32,
    mips: u32,
}

impl HzbBuild {
    fn add(self, graph: &mut RenderGraph, name: &str, point: InsertionPoint) {
        graph.add_pass(
            name,
            point,
            PassKind::Compute { async_ok: true },
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|d| pass.read_texture(d, TextureRead::Sampled));
                let current = pass.write_texture(pass.latest(self.target), TextureWrite::Storage);
                Box::new(move |ctx| {
                    let (Some(depth), Some(target)) =
                        (depth.and_then(|d| ctx.texture(d)), ctx.texture(current))
                    else {
                        return;
                    };
                    self.record(ctx, depth, target);
                })
            },
        );
    }

    fn record(&self, ctx: &mut PassContext<'_>, depth: Texture, target: Texture) {
        let (width, height) = (self.width, self.height);
        ctx.encoder
            .begin_compute_pass(&ComputePassDesc::new("geometry.hzb"));
        ctx.encoder.set_pipeline(self.copy);
        ctx.bind_sequential(
            0,
            "geometry.hzb.copy",
            self.copy_layout,
            [
                BindingResource::Texture(depth),
                BindingResource::TextureMip {
                    texture: target,
                    mip: 0,
                },
            ],
        );
        ctx.encoder
            .dispatch(width.div_ceil(8), height.div_ceil(8), 1);
        ctx.encoder.set_pipeline(self.reduce);
        for mip in 1..self.mips {
            let (w, h) = ((width >> mip).max(1), (height >> mip).max(1));
            ctx.bind_sequential(
                0,
                "geometry.hzb.reduce",
                self.reduce_layout,
                [
                    BindingResource::TextureMip {
                        texture: target,
                        mip: mip - 1,
                    },
                    BindingResource::TextureMip {
                        texture: target,
                        mip,
                    },
                ],
            );
            ctx.encoder.dispatch(w.div_ceil(8), h.div_ceil(8), 1);
        }
        ctx.encoder.end_compute_pass();
    }
}

/// GPU frustum and HZB occlusion culling with discrete LOD selection. Replaces the renderer's
/// CPU direct draws.
pub struct CullingFeature {
    gpu: Option<CullGpu>,
    /// LOD error threshold in pixels (`geo.error_threshold_px`).
    pub threshold_px: f32,
    /// Whether to test against the HZB at all.
    pub occlusion: bool,
    /// Re-test what the HZB culled against this frame's depth (`geo.two_pass_occlusion`).
    pub two_pass: bool,
    /// Keep main views' draw lists from the frame this turned on (`geo.freeze_culling`).
    pub freeze: bool,
    /// Each view's cull parameters, and the scene capacity its stats buffer has room for.
    views: HashMap<ViewId, (Buffer, u32)>,
    frozen: HashMap<ViewId, Snapshot>,
    frozen_lists: FrozenLists,
    stats: CullStatsReader,
    /// `geo.debug_view`, shared with the [`crate::debug::GeometryDebugFeature`].
    pub(crate) debug: Arc<AtomicU32>,
    /// The meshlet cull ([`Self::with_meshlets`]).
    meshlets: Option<MeshletPath>,
    /// The id raster, with indirect draws that have a first instance.
    vis: Option<VisRaster>,
    vis_reader: VisReader,
    /// The most records the scene's instances can write per group, and what it was worked out
    /// from: the scene's draw revision and the mesh pool's geometry revision.
    vis_capacity: Option<((u64, u64), u32)>,
    /// Times [`Self::instance_records`] walked the scene's instances.
    vis_scans: u64,
    /// Build no record-writing cull ([`Self::without_vis_cull`]).
    no_vis_cull: bool,
    /// At most this many instance records per group ([`Self::with_record_cap`]).
    record_cap: Option<u32>,
    /// A lower bound on the record space's bytes ([`Self::with_record_bytes`]).
    record_bytes: Option<u64>,
    /// Per-instance cull data ([`Self::with_instance_culling`]).
    instance_cull: Option<CullDataBuffer>,
    /// [`Self::with_cull_table_width`].
    cull_table_width: Option<u32>,
    /// A bound on the per-view draw lists below the device's limits, for tests (TERR-34).
    draw_list_bytes: Option<u64>,
    /// Regroup the draw lists into instanced draws (on unless [`Self::without_batching`]).
    batching: bool,
    /// Per view: the batcher's parameters.
    batch_params: HashMap<ViewId, Buffer>,
    /// The impostor table instances are handed to past their impostor distance
    /// ([`Self::with_impostors`]).
    impostors: Option<Impostors>,
    /// This frame's first main perspective view's position: where shadow views measure
    /// impostor distances from.
    lod_eye: Option<WorldPos>,
    /// The cross-fade band past an impostor distance, in metres (`geo.imposter_fade_m`).
    pub imposter_fade_m: f32,
}

impl Default for CullingFeature {
    fn default() -> Self {
        Self {
            gpu: None,
            threshold_px: 1.0,
            occlusion: true,
            two_pass: true,
            freeze: false,
            views: HashMap::new(),
            frozen: HashMap::new(),
            frozen_lists: FrozenLists::default(),
            stats: CullStatsReader::default(),
            debug: Arc::new(AtomicU32::new(0)),
            meshlets: None,
            vis: None,
            vis_reader: VisReader::default(),
            vis_capacity: None,
            vis_scans: 0,
            no_vis_cull: false,
            record_cap: None,
            record_bytes: None,
            instance_cull: None,
            cull_table_width: None,
            draw_list_bytes: None,
            batching: true,
            batch_params: HashMap::new(),
            impostors: None,
            lod_eye: None,
            imposter_fade_m: DEFAULT_IMPOSTER_FADE_M,
        }
    }
}

impl CullingFeature {
    pub const NAME: &'static str = "geometry.culling";

    pub fn new() -> Self {
        Self::default()
    }

    /// Also culls the meshlets of `meshlets`' geometries per main view and rasterises the
    /// survivors into `vis.ids` ([`crate::meshlet`]).
    pub fn with_meshlets(mut self, meshlets: Meshlets) -> Self {
        self.meshlets = Some(MeshletPath::new(meshlets, self.vis_reader.clone()));
        self
    }

    /// Lowers the meshlet cull's workgroups per dispatch dimension (65,535 by default) and the
    /// bytes its work items may take (the device's binding limit by default), so a test reaches
    /// both bounds with a small scene (GEOM-17). Instances past the items bound stay on the
    /// instance path (counter `meshlet.left_out`). After [`Self::with_meshlets`].
    #[doc(hidden)]
    pub fn with_meshlet_limits(
        mut self,
        workgroups_per_dimension: u32,
        item_bytes: Option<u64>,
    ) -> Self {
        if let Some(m) = &mut self.meshlets {
            m.set_limits(workgroups_per_dimension, item_bytes);
        }
        self
    }

    /// Builds no record-writing cull, as on an adapter with fewer than
    /// [`VIS_CULL_STORAGE_BUFFERS`] storage buffers per stage: under `visbuffer` the renderer's
    /// own id raster then draws the visibility buffer. For tests and tools.
    pub fn without_vis_cull(mut self) -> Self {
        self.no_vis_cull = true;
        self
    }

    /// Sizes each group's record region for at most `records` instance records (plus the
    /// meshlets'), so a frame that needs more drops the rest. For tests and tools.
    pub fn with_record_cap(mut self, records: u32) -> Self {
        self.record_cap = Some(records);
        self
    }

    /// Bounds the record space at `bytes` below the device's storage binding limit, so a test
    /// reaches the bound with a small scene (GEOM-18).
    #[doc(hidden)]
    pub fn with_record_bytes(mut self, bytes: u64) -> Self {
        self.record_bytes = Some(bytes);
        self
    }

    /// Gives instances their own LOD bias and draw distance range from `table`
    /// ([`crate::instancing`]).
    pub fn with_instance_culling(mut self, table: InstanceCulling) -> Self {
        self.instance_cull = Some(CullDataBuffer::new(table));
        self
    }

    /// Bounds the cull table's rows at `width` entries below the device's 2D texture limit, so
    /// a test reads entries past its first row with a small scene (GEOM-28).
    #[doc(hidden)]
    pub fn with_cull_table_width(mut self, width: u32) -> Self {
        self.cull_table_width = Some(width);
        self
    }

    /// Bounds the per-view draw lists at `bytes` below the device's storage binding and buffer
    /// limits, so a test reaches [`check_draw_lists`]'s refusal with a small scene (TERR-34).
    /// No scene the device admits reaches it otherwise (GEOM-30).
    #[doc(hidden)]
    pub fn with_draw_list_bytes(mut self, bytes: u64) -> Self {
        self.draw_list_bytes = Some(bytes);
        self
    }

    /// The draw bins `view`'s lists hold this frame: the debug view's culled lists, a shadow
    /// view's fading bins when it may hand over (GEOM-26), or [`DRAW_BINS`]. `build` sizes the
    /// lists with the bins it finds, which are never more.
    fn largest_draw_bins(&self, views: &[View]) -> u32 {
        let may_hand_over = self.imposter_fade_m > 0.0
            && self.instance_cull.is_some()
            && self.impostors.as_ref().is_some_and(Impostors::drawing);
        views
            .iter()
            .map(|v| {
                if v.kind == ViewKind::Shadow {
                    if may_hand_over {
                        DRAW_BINS + SHADOW_FADE_BINS
                    } else {
                        DRAW_BINS
                    }
                } else if crate::debug::lists_culled(&self.debug) {
                    DEBUG_DRAW_BINS
                } else {
                    DRAW_BINS
                }
            })
            .max()
            .unwrap_or(DRAW_BINS)
    }

    /// Hands instances past their impostor distance ([`crate::InstanceCullData::imposter_distance`],
    /// from the [`InstanceCulling`] table) whose geometry has an impostor in `impostors`
    /// ([`Impostors::set_geometry_impostor`]) to the [`crate::ImpostorFeature`] drawing that
    /// table, instead of drawing their mesh (GEOM-24). In main perspective views from the
    /// camera; in shadow views from the frame's first main perspective view, so a far instance
    /// casts its impostor's shadow. Orthographic main views and frozen views draw meshes.
    pub fn with_impostors(mut self, impostors: Impostors) -> Self {
        self.impostors = Some(impostors);
        self
    }

    /// Leaves each kept instance its own draw instead of one instanced draw per bin, geometry
    /// and LOD. For tests and tools that compare the two.
    pub fn without_batching(mut self) -> Self {
        self.batching = false;
        self
    }

    /// The handle to read each view's visibility buffer records through ([`crate::visbuffer`]).
    pub fn vis_reader(&self) -> VisReader {
        self.vis_reader.clone()
    }

    /// The most records `scene`'s instances can write per group: for each, the most any of its
    /// LODs makes. Worked out again only when the scene's slots or geometries change.
    fn instance_records(&mut self, scene: &GpuScene) -> u32 {
        let key = (scene.draw_revision(), scene.meshes().geometry_revision());
        if let Some((built, records)) = self.vis_capacity
            && built == key
        {
            return records;
        }
        self.vis_scans += 1;
        let meshes = scene.meshes();
        let mut most: HashMap<_, u32> = HashMap::new();
        let mut records = 0u32;
        for (_, geometry, _) in scene.draw_items() {
            records += *most.entry(geometry).or_insert_with(|| {
                let lods = meshes.geometry(geometry).map_or(0, |g| g.lods.len().min(4));
                (0..lods)
                    .filter_map(|lod| meshes.lod_range(geometry, lod))
                    .map(|r| (r.index_count / 3).div_ceil(VIS_CLUSTER_TRIANGLES))
                    .max()
                    .unwrap_or(0)
            });
        }
        self.vis_capacity = Some((key, records));
        records
    }

    /// The handle to read per-view [`crate::MeshletFrame`]s through, with [`Self::with_meshlets`].
    pub fn meshlet_reader(&self) -> Option<MeshletReader> {
        self.meshlets.as_ref().map(MeshletPath::reader)
    }

    /// Drops `view`'s entry from [`FrozenLists`], or every entry, with the snapshots.
    fn forget_frozen_lists(&self, view: Option<ViewId>) {
        if let Ok(mut lists) = self.frozen_lists.0.lock() {
            match view {
                Some(view) => {
                    lists.remove(&view);
                }
                None => lists.clear(),
            }
        }
    }

    /// The handle to read frozen views' draw lists through ([`FrozenLists`]). For tests.
    #[doc(hidden)]
    pub fn frozen_lists(&self) -> FrozenLists {
        self.frozen_lists.clone()
    }

    /// The handle to read per-view [`CullStats`] through after the feature is added.
    pub fn stats(&self) -> CullStatsReader {
        self.stats.clone()
    }

    /// The feature that draws `geo.debug_view` over the output, sharing this feature's lists.
    pub fn debug_feature(&self) -> crate::debug::GeometryDebugFeature {
        crate::debug::GeometryDebugFeature::new(self.debug.clone())
    }

    fn batch_params_buffer(&mut self, device: &Device, view: ViewId) -> Option<Buffer> {
        if let Some(buffer) = self.batch_params.get(&view) {
            return Some(*buffer);
        }
        let buffer = device
            .create_buffer(&BufferDesc::new(
                "geometry.batch.params",
                BATCH_PARAMS_BYTES,
                BufferUsage::UNIFORM,
            ))
            .ok()?;
        self.batch_params.insert(view, buffer);
        Some(buffer)
    }

    /// The view's parameters and its stats buffer, with room after the stats for `capacity`
    /// candidates: the scene's slots in a two-pass view, none in any other (shadow views
    /// among them).
    fn view_buffers(
        &mut self,
        device: &Device,
        view: ViewId,
        capacity: u32,
    ) -> Option<(Buffer, Buffer)> {
        let mut stats_map = self.stats.0.lock().ok()?;
        if let Some((params, room)) = self.views.get(&view) {
            let stats = *stats_map.get(&view)?;
            if *room >= capacity {
                return Some((*params, stats));
            }
        }
        // Create first (GEOM-29; REND-48 C1's order): a failed create leaves the view's old
        // buffers live and in place, and only a buffer swapped out is destroyed, once.
        let (params, new_params) = match self.views.get(&view) {
            Some((params, _)) => (*params, false),
            None => (
                device
                    .create_buffer(&BufferDesc::new(
                        "geometry.cull.params",
                        48,
                        BufferUsage::UNIFORM,
                    ))
                    .ok()?,
                true,
            ),
        };
        let stats = match device.create_buffer(&BufferDesc::new(
            "geometry.cull.stats",
            (CANDIDATE_WORDS + u64::from(capacity)) * 4,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        )) {
            Ok(stats) => stats,
            Err(_) => {
                // GEOM-31: a params buffer made for a new view in this call is not kept, so a
                // device that keeps refusing the stats create does not leak one a frame.
                if new_params {
                    device.destroy_buffer(params);
                }
                return None;
            }
        };
        self.views.insert(view, (params, capacity));
        if let Some(old) = stats_map.insert(view, stats) {
            device.destroy_buffer(old);
        }
        Some((params, stats))
    }
}

/// Refuses per-view draw lists laid out as `lists` that a binding of `binding` bytes or a buffer
/// of `buffer` bytes cannot hold (`test_bytes` lowers both): each buffer
/// [`DrawListLayout::bindings`] names. The error names the list, its bytes, the limit and the
/// limit's bytes (TERR-34). Since GEOM-30 the lists scale with draws, not slots times bins: no
/// capacity the scene admits reaches it with batching, so it is a backstop (a geometry table past
/// the bound in [`DrawListLayout`]'s docs, or a tool's unbatched lists).
pub fn check_draw_lists(
    lists: &DrawListLayout,
    binding: u64,
    buffer: u64,
    test_bytes: Option<u64>,
) -> Result<(), RenderError> {
    let (limit_name, limit) = if buffer < binding {
        ("max_buffer_size", buffer)
    } else {
        ("max_storage_buffer_binding_size", binding)
    };
    let (limit_name, limit) = match test_bytes {
        Some(bytes) if bytes < limit => ("the test's draw-list bound", bytes),
        _ => (limit_name, limit),
    };
    for (list, need) in lists.bindings() {
        if need > limit {
            let DrawListLayout {
                bins,
                capacity,
                keys,
                ..
            } = *lists;
            let stride = lists.stride();
            return Err(RenderError::Rhi(euc_rhi::RhiError::Device(format!(
                "{list} needs {need} B ({bins} bins, {stride} draws a bin, {keys} batch keys, \
                 {capacity} slots), over {limit_name} {limit} B"
            ))));
        }
    }
    Ok(())
}

pub(crate) fn layout(
    device: &Device,
    label: &str,
    entries: Vec<BindingType>,
) -> Result<BindGroupLayout, RenderError> {
    let entries = entries
        .into_iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, ty))
        .collect();
    Ok(device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))?)
}

/// The cull's WGSL, with the visibility buffer's bindings and record writes or without them.
fn cull_source(vis: bool) -> String {
    let records = if vis {
        format!("{ID_RASTER_WGSL}{CULL_VIS_WGSL}")
    } else {
        CULL_NO_VIS_WGSL.to_string()
    };
    format!(
        "{VIEW_WGSL}{SCENE_WGSL}{CULL_WGSL}{CULL_TABLE_WGSL}{BAND_WGSL}{OCCLUSION_WGSL}{PICK_LOD_WGSL}{records}{CULL_MAIN_WGSL}"
    )
}

fn compute(
    ctx: &PrepareContext<'_>,
    label: &str,
    source: &str,
    entry: &str,
    layouts: Vec<BindGroupLayout>,
) -> Result<PipelineHandle, RenderError> {
    create_pipeline(
        ctx.device,
        ctx.shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: label.to_string(),
            shader: ctx.shaders.stage(source, entry),
            layouts,
            push_constant_bytes: 0,
        }),
    )
}

impl RenderFeature for CullingFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees a gone view's cull parameters and stats, batcher parameters, frozen lists, record
    /// space and meshlet buffers (REND-46).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some((params, _)) = self.views.remove(&view) {
            device.destroy_buffer(params);
        }
        if let Some(stats) = self
            .stats
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&view)
        {
            device.destroy_buffer(stats);
        }
        if let Some(params) = self.batch_params.remove(&view) {
            device.destroy_buffer(params);
        }
        if let Some(snapshot) = self.frozen.remove(&view) {
            snapshot.destroy(device);
        }
        self.forget_frozen_lists(Some(view));
        self.vis_reader.forget(device, view);
        if let Some(meshlets) = &mut self.meshlets {
            meshlets.forget_view(device, view);
        }
    }

    /// Frees every view's state, the meshlet path's buffers, the cull data table and the
    /// stand-ins (REND-55).
    fn destroy(&mut self, device: &Device) {
        let mut views: Vec<ViewId> = self
            .views
            .keys()
            .chain(self.frozen.keys())
            .chain(self.batch_params.keys())
            .copied()
            .collect();
        views.extend(self.vis_reader.views());
        views.extend(
            self.stats
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .keys()
                .copied(),
        );
        views.sort_unstable_by_key(|v| v.0);
        views.dedup();
        for view in views {
            self.forget_view(device, view);
        }
        if let Some(meshlets) = &mut self.meshlets {
            meshlets.destroy(device);
        }
        if let Some(texture) = self.instance_cull.as_mut().and_then(|c| c.texture.take()) {
            device.destroy_texture(texture);
        }
        if let Some(gpu) = self.gpu.take() {
            device.destroy_texture(gpu.dummy_hzb);
            device.destroy_texture(gpu.dummy_cull_data);
            device.destroy_buffer(gpu.dummy_slots);
            device.destroy_buffer(gpu.dummy_handover);
        }
    }

    fn replaces(&self) -> &'static [&'static str] {
        &["renderer.direct_draws"]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let storage_out = BindingType::StorageTexture {
            format: Format::R32Float,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D2,
        };
        let mut cull_entries = vec![
            BindingType::UniformBuffer,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::TEXTURE_2D_UNFILTERED,
            BindingType::TEXTURE_2D_UINT,
        ];
        let mut plain_entries = cull_entries.clone();
        plain_entries.push(BindingType::STORAGE_RW);
        let cull_layout = layout(device, "geometry.cull", plain_entries)?;
        let hzb_layout_copy = layout(
            device,
            "geometry.hzb.copy",
            vec![BindingType::DEPTH_2D, storage_out],
        )?;
        let hzb_layout_reduce = layout(
            device,
            "geometry.hzb.reduce",
            vec![BindingType::TEXTURE_2D_UNFILTERED, storage_out],
        )?;
        let base_source = cull_source(false);
        let caps = device.caps();
        let vis = if !self.no_vis_cull
            && caps.indirect_first_instance
            && caps.max_storage_buffers_per_stage >= VIS_CULL_STORAGE_BUFFERS
        {
            cull_entries.extend([
                BindingType::STORAGE_RW,
                BindingType::STORAGE_RW,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_RW,
            ]);
            let layout = layout(device, "geometry.cull.vis", cull_entries)?;
            let source = cull_source(true);
            let layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
            Some(VisCull {
                cull: compute(ctx, "geometry.cull.vis", &source, "cull", layouts.clone())?,
                cull_late: compute(
                    ctx,
                    "geometry.cull_late.vis",
                    &source,
                    "cull_late",
                    layouts.clone(),
                )?,
                late_begin: compute(
                    ctx,
                    "geometry.vis_late_begin",
                    &source,
                    "vis_late_begin",
                    layouts,
                )?,
                layout,
            })
        } else {
            None
        };
        let storage = |label: &str, size: u64| {
            device.create_buffer(&BufferDesc::new(label, size, BufferUsage::STORAGE))
        };
        let gpu = CullGpu {
            cull: compute(
                ctx,
                "geometry.cull",
                &base_source,
                "cull",
                vec![ctx.view_layout, ctx.scene.layout(), cull_layout],
            )?,
            cull_late: compute(
                ctx,
                "geometry.cull_late",
                &base_source,
                "cull_late",
                vec![ctx.view_layout, ctx.scene.layout(), cull_layout],
            )?,
            vis,
            hzb_copy: compute(
                ctx,
                "geometry.hzb.copy",
                HZB_COPY_WGSL,
                "hzb_copy",
                vec![hzb_layout_copy],
            )?,
            hzb_reduce: compute(
                ctx,
                "geometry.hzb.reduce",
                HZB_REDUCE_WGSL,
                "hzb_reduce",
                vec![hzb_layout_reduce],
            )?,
            cull_layout,
            hzb_layout_copy,
            hzb_layout_reduce,
            dummy_hzb: device.create_texture(&TextureDesc::d2(
                "geometry.hzb.none",
                1,
                1,
                Format::R32Float,
                TextureUsage::SAMPLED,
            ))?,
            dummy_slots: storage("geometry.meshlet.slots.none", 16)?,
            dummy_cull_data: device.create_texture(&TextureDesc::d2(
                "geometry.instance_cull.none",
                1,
                1,
                Format::Rgba32Uint,
                TextureUsage::SAMPLED,
            ))?,
            dummy_handover: storage("geometry.impostors.handover.none", 16)?,
            batcher: Batcher::register(ctx, |label, source, entry, layouts| {
                compute(ctx, label, source, entry, layouts)
            })?,
        };
        self.gpu = Some(gpu);
        if caps.indirect_first_instance {
            self.vis = Some(VisRaster::register(ctx)?);
        }
        if let Some(meshlets) = &mut self.meshlets {
            meshlets.register(ctx)?;
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let shadow = view.kind == ViewKind::Shadow;
        let two_pass = !shadow && self.occlusion && self.two_pass && !self.freeze;
        // Only a two-pass view keeps candidates, so only its stats buffer has room for them.
        let capacity = ctx.scene.capacity();
        let candidates = if two_pass { capacity } else { 0 };
        let Some((params_buffer, stats_buffer)) =
            self.view_buffers(ctx.device, view.id, candidates)
        else {
            return;
        };
        if self.gpu.is_none() {
            return;
        }
        let batch_params = if self.batching {
            self.batch_params_buffer(ctx.device, view.id)
        } else {
            None
        };
        let cull_data = self.instance_cull.as_mut().and_then(|c| {
            // A table that does not fit was refused in `prepare`, failing the frame.
            c.sync(
                ctx.device,
                ctx.scene,
                self.impostors.as_ref(),
                self.cull_table_width,
            )
            .ok()
            .flatten()
        });
        let instance_count = ctx.scene.len();
        let list_culled = !shadow && crate::debug::lists_culled(&self.debug);
        // Instances handed to the impostor path (GEOM-24): with the impostor table and cull
        // data, impostors drawn, from a camera that measures distance, never in a frozen view.
        let origin = ctx.scene.origin();
        let eye = if shadow {
            self.lod_eye.map(|e| e.relative_to(origin))
        } else if matches!(view.projection, Projection::Perspective { .. }) && !self.freeze {
            Some(view.position.relative_to(origin))
        } else {
            None
        };
        let handover = self
            .instance_cull
            .as_ref()
            .map(|c| c.handover.clone())
            .filter(|h| !h.kinds.is_empty() && cull_data.is_some())
            .filter(|_| self.impostors.as_ref().is_some_and(Impostors::drawing))
            .zip(eye);
        if let Some((h, _)) = &handover {
            graph.create_buffer(
                IMPOSTOR_HANDOVER,
                GraphBufferDesc {
                    size: u64::from(h.words) * 4,
                },
            );
        }
        let handover_args: Option<(Vec<u8>, Vec3)> = handover.map(|(h, eye)| {
            let mut bytes = Vec::with_capacity(h.kinds.len() * 16);
            for (_, first, _) in &h.kinds {
                for word in [0, 1, 6 * first, 0] {
                    bytes.extend(word.to_le_bytes());
                }
            }
            (bytes, eye)
        });
        let handing_over = handover_args.is_some();
        let fade_m = self.imposter_fade_m;
        // A shadow view that hands over with a band puts its fading draws in two more bins
        // (GEOM-26).
        let shadow_fade = shadow && handing_over && fade_m > 0.0;
        let bin_count = if list_culled {
            DEBUG_DRAW_BINS
        } else if shadow_fade {
            DRAW_BINS + SHADOW_FADE_BINS
        } else {
            DRAW_BINS
        };
        // The draws counted in the view's stats: never the debug view's culled bins.
        let counted_bins = if shadow_fade { bin_count } else { DRAW_BINS };
        // Sized by draws, not slots times bins (GEOM-30): readers find each bin's draws at
        // `bin * stride`, the stride being the arguments' entries over their bins.
        let batch_keys = batch_keys(ctx.scene);
        let lists = DrawListLayout {
            bins: bin_count,
            capacity,
            keys: batch_keys,
            batched: batch_params.is_some(),
        };
        let (stride, batched) = (lists.stride(), lists.batched);
        let sizes = [
            lists.args_bytes(),
            lists.counts_bytes(),
            lists.visible_bytes(),
        ];
        graph.create_buffer(DRAW_ARGS, GraphBufferDesc { size: sizes[0] });
        graph.create_buffer(DRAW_COUNTS, GraphBufferDesc { size: sizes[1] });
        graph.create_buffer(DRAW_VISIBLE, GraphBufferDesc { size: sizes[2] });
        if lists.batched {
            graph.create_buffer(
                BATCH_TABLE,
                GraphBufferDesc {
                    size: lists.table_bytes(),
                },
            );
        }
        let late_lists = DrawListLayout {
            bins: DRAW_BINS,
            ..lists
        };
        if two_pass {
            for (name, size) in [LATE_DRAW_ARGS, LATE_DRAW_COUNTS, LATE_DRAW_VISIBLE]
                .into_iter()
                .zip([
                    late_lists.args_bytes(),
                    late_lists.counts_bytes(),
                    late_lists.visible_bytes(),
                ])
            {
                graph.create_buffer(name, GraphBufferDesc { size });
            }
        }

        // The visibility buffer's records: every kept instance's under `visbuffer`, otherwise
        // only the meshlets'.
        let vis_mode = !shadow
            && self.vis.is_some()
            && self.gpu.as_ref().is_some_and(|g| g.vis.is_some())
            && visbuffer_active(ctx);
        let meshlet_items = match &self.meshlets {
            Some(m) if !shadow => m.item_count(),
            _ => 0,
        };
        let mut vis_targets: Option<VisTargets> = None;
        let depth_size = graph
            .texture(GBUFFER_DEPTH)
            .and_then(|t| graph.texture_desc(t));
        // Under `visbuffer` without the record-writing cull, the meshlet ids alone would hide
        // every other instance: leave the visibility buffer to the renderer's raster then.
        if let Some(depth_desc) = depth_size
            && (vis_mode || (meshlet_items > 0 && !visbuffer_active(ctx)))
        {
            let records = if vis_mode {
                let records = self.instance_records(ctx.scene);
                self.record_cap.map_or(records, |cap| records.min(cap))
            } else {
                0
            };
            // Bounded by the binding (GEOM-18): past it the culls keep culling and drop records.
            let caps = ctx.device.caps();
            let binding = self
                .record_bytes
                .unwrap_or(u64::MAX)
                .min(caps.max_storage_buffer_binding_size)
                .min(caps.max_buffer_size);
            let capacity = vis_record_capacity(records.saturating_add(meshlet_items), binding);
            vis_targets = self.vis_reader.ensure(ctx.device, view.id, capacity);
            if let Some(targets) = vis_targets {
                graph.import_buffer(VIS_CLUSTERS, targets.clusters, AccessScope::SHADER_READ);
                graph.import_buffer(VIS_DRAWS, targets.draws, AccessScope::SHADER_READ);
                // The depth's allocation and rectangle (POST-18).
                graph.create_texture(
                    VIS_IDS,
                    GraphTextureDesc {
                        format: Format::R32Uint,
                        mips: 1,
                        layers: 1,
                        ..depth_desc
                    },
                );
            }
        }
        let vis_capacity = vis_targets.map_or(0, |t| t.capacity);
        let instance_vis = vis_mode && vis_targets.is_some();
        let meshlet_slots = if instance_vis {
            self.meshlets.as_ref().and_then(MeshletPath::slot_bits)
        } else {
            None
        };

        // Frozen: replay this view's lists, or capture them this frame when there are none
        // that fit the scene.
        let key = [
            capacity,
            instance_count,
            bin_count,
            stride,
            if instance_vis { vis_capacity } else { 0 },
        ];
        let vis_size =
            instance_vis.then(|| VIS_GROUPS as u64 * vis_capacity as u64 * VIS_CLUSTER_STRIDE);
        let mut capture = None;
        let mut replay = None;
        if self.freeze && !shadow {
            match self.frozen.get(&view.id) {
                Some(snapshot) if snapshot.key == key => replay = Some(snapshot.buffers()),
                _ => {
                    if let Some(old) = self.frozen.remove(&view.id) {
                        old.destroy(ctx.device);
                        self.forget_frozen_lists(Some(view.id));
                    }
                    if let Some(snapshot) = Snapshot::new(ctx.device, sizes, key, vis_size) {
                        capture = Some(snapshot.buffers());
                        if let Ok(mut lists) = self.frozen_lists.0.lock() {
                            lists.insert(view.id, (snapshot.buffers().0, key));
                        }
                        self.frozen.insert(view.id, snapshot);
                    }
                }
            }
        }
        let Some(gpu) = &self.gpu else { return };
        // The pyramid covers the view's allocation (POST-18): a dynamic-resolution step keeps
        // it, and the depth past the render rectangle is cleared to the far plane, so the texels
        // there never hide anything. The tests map NDC with the render size of the frame that
        // built the pyramid (`u_view.prev_viewport` for last frame's).
        let [alloc_w, alloc_h] = view.alloc_size().map(|n| n.max(1));
        let (alloc_w, alloc_h) = (alloc_w.max(view.width), alloc_h.max(view.height));
        let mips = TextureDesc::full_mip_count(alloc_w, alloc_h);
        let hzb = (!shadow && self.occlusion).then(|| {
            graph.history_texture(
                view.id,
                HZB,
                GraphTextureDesc::new(alloc_w, alloc_h, Format::R32Float).with_mips(mips),
            )
        });
        let (cull, cull_layout, dummy) = (gpu.cull, gpu.cull_layout, gpu.dummy_hzb);
        let (vis_cull, dummy_slots) = (gpu.vis, gpu.dummy_slots);
        let (batcher, dummy_cull_data) = (gpu.batcher, gpu.dummy_cull_data);
        let dummy_handover = gpu.dummy_handover;
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        let threshold = self.threshold_px;
        let (width, height) = (view.width, view.height);
        graph.add_pass(
            "geometry.cull",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: true },
            move |pass| {
                let usage = if replay.is_some() {
                    BufferWrite::Copy
                } else {
                    BufferWrite::Storage
                };
                let mut write = |name: &str| pass.buffer(name).map(|b| pass.write_buffer(b, usage));
                let outputs = (write(DRAW_ARGS), write(DRAW_COUNTS), write(DRAW_VISIBLE));
                let handover_out = write(IMPOSTOR_HANDOVER);
                let table = if replay.is_none() {
                    write(BATCH_TABLE)
                } else {
                    None
                };
                let vis = if instance_vis {
                    (write(VIS_CLUSTERS), write(VIS_DRAWS))
                } else {
                    (None, None)
                };
                let previous = hzb
                    .filter(|_| replay.is_none())
                    .map(|h| pass.read_texture(h.previous, TextureRead::Sampled));
                pass.side_effect();
                Box::new(move |ctx| {
                    let (Some(args), Some(counts), Some(visible), Some(view_buffer)) = (
                        outputs.0.and_then(|b| ctx.buffer(b)),
                        outputs.1.and_then(|b| ctx.buffer(b)),
                        outputs.2.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let lists = [args, counts, visible];
                    let vis = match (
                        vis.0.and_then(|b| ctx.buffer(b)),
                        vis.1.and_then(|b| ctx.buffer(b)),
                    ) {
                        (Some(clusters), Some(draws)) => Some((clusters, draws)),
                        _ => None,
                    };
                    if let Some((frozen, frozen_vis)) = replay {
                        // The stats keep the frozen frame's counts.
                        for ((from, to), size) in frozen.iter().zip(lists).zip(sizes) {
                            ctx.encoder.copy_buffer(*from, 0, to, 0, size);
                        }
                        if let (Some(from), Some((clusters, draws))) = (frozen_vis, vis) {
                            ctx.encoder
                                .copy_buffer(from.clusters, 0, clusters, 0, from.size);
                            ctx.encoder
                                .copy_buffer(from.draws, 0, draws, 0, VIS_DRAW_WORDS * 4);
                        }
                        return;
                    }
                    let hzb_texture = previous.and_then(|t| ctx.texture(t));
                    let hzb_valid = previous.is_some_and(|t| ctx.resources.history_valid(t))
                        && hzb_texture.is_some();
                    let handover = handover_out
                        .and_then(|b| ctx.buffer(b))
                        .zip(handover_args.as_ref());
                    let flags = u32::from(hzb_valid)
                        | if shadow { 2 } else { 0 }
                        | if list_culled { 4 } else { 0 }
                        | if two_pass { 8 } else { 0 }
                        | if vis.is_some() { 16 } else { 0 }
                        | if vis.is_some() && meshlet_slots.is_some() {
                            32
                        } else {
                            0
                        }
                        | if cull_data.is_some() { 64 } else { 0 }
                        | if handover.is_some() { 128 } else { 0 }
                        | if batched { 256 } else { 0 };
                    let mut bytes = Vec::with_capacity(48);
                    for word in [instance_count, capacity, flags, mips as u32] {
                        bytes.extend(word.to_le_bytes());
                    }
                    for value in [threshold, width as f32, height as f32] {
                        bytes.extend(value.to_le_bytes());
                    }
                    bytes.extend(vis_capacity.to_le_bytes());
                    let eye = handover.map_or(Vec3::ZERO, |(_, (_, eye))| *eye);
                    // The cross-fade band (GEOM-25) in main views, their records (GEOM-26) and
                    // shadow views with their fading bins (GEOM-26).
                    let band = if shadow && !shadow_fade { 0.0 } else { fade_m };
                    for value in [eye.x, eye.y, eye.z, band] {
                        bytes.extend(value.to_le_bytes());
                    }
                    ctx.encoder.update_buffer(params_buffer, 0, &bytes);
                    if let Some((buffer, (args, _))) = handover {
                        ctx.encoder.update_buffer(buffer, 0, args);
                    }
                    ctx.encoder.clear_buffer(args, 0, None);
                    ctx.encoder.clear_buffer(counts, 0, None);
                    ctx.encoder
                        .clear_buffer(stats_buffer, 0, Some(CANDIDATE_WORDS * 4));
                    if let Some((_, draws)) = vis {
                        ctx.encoder
                            .update_buffer(draws, 0, &initial_draws(vis_capacity));
                    }
                    let mut entries = vec![
                        BindingResource::buffer(params_buffer),
                        BindingResource::buffer(args),
                        BindingResource::buffer(counts),
                        BindingResource::buffer(visible),
                        BindingResource::buffer(stats_buffer),
                        BindingResource::Texture(hzb_texture.unwrap_or(dummy)),
                        BindingResource::Texture(cull_data.unwrap_or(dummy_cull_data)),
                    ];
                    let (pipeline, layout) = match (vis, vis_cull) {
                        (Some((clusters, draws)), Some(v)) => {
                            entries.extend([
                                BindingResource::buffer(clusters),
                                BindingResource::buffer(draws),
                                BindingResource::buffer(meshlet_slots.unwrap_or(dummy_slots)),
                            ]);
                            (v.cull, v.layout)
                        }
                        _ => (cull, cull_layout),
                    };
                    entries.push(BindingResource::buffer(
                        handover.map_or(dummy_handover, |(b, _)| b),
                    ));
                    let view_group = BindGroupDesc::sequential(
                        "geometry.view",
                        view_layout,
                        vec![BindingResource::buffer(view_buffer)],
                    );
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("geometry.cull"));
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_desc(0, &view_group);
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(2, "geometry.cull", layout, entries);
                    ctx.encoder
                        .dispatch(instance_count.div_ceil(64).max(1), 1, 1);
                    ctx.encoder.end_compute_pass();
                    if let (Some(params), Some(table)) =
                        (batch_params, table.and_then(|b| ctx.buffer(b)))
                    {
                        let run = BatchRun {
                            params,
                            args,
                            counts,
                            visible,
                            table,
                            stats: stats_buffer,
                            capacity,
                            bins: bin_count,
                            keys: batch_keys,
                            stride,
                            entries: instance_count,
                            late: false,
                            count_draws: counted_bins,
                        };
                        batcher.record(ctx, &view_group, scene_group, run);
                    }
                    if let Some((frozen, frozen_vis)) = capture {
                        for ((from, to), size) in lists.iter().zip(frozen).zip(sizes) {
                            ctx.encoder.copy_buffer(*from, 0, to, 0, size);
                        }
                        if let (Some(to), Some((clusters, draws))) = (frozen_vis, vis) {
                            ctx.encoder
                                .copy_buffer(clusters, 0, to.clusters, 0, to.size);
                            ctx.encoder
                                .copy_buffer(draws, 0, to.draws, 0, VIS_DRAW_WORDS * 4);
                        }
                    }
                })
            },
        );

        if let Some(meshlets) = &mut self.meshlets
            && vis_targets.is_some()
        {
            let cull = MeshletCull {
                threshold_px: self.threshold_px,
                impostors: handing_over,
                fade_band: fade_m,
                data: cull_data,
                dummy_data: dummy_cull_data,
                lod_handoff: instance_vis && meshlet_slots.is_some(),
                capacity: vis_capacity,
                first: !instance_vis,
            };
            meshlets.build(view, graph, ctx, (hzb, dummy), cull);
        }
        let meshes = ctx.scene.meshes();
        let mesh_buffers = [
            meshes.static_vertices(),
            meshes.skinned_vertices(),
            meshes.indices(),
        ];
        let vis_raster = self.vis.filter(|_| vis_targets.is_some());
        if let Some(raster) = vis_raster {
            // After the G-buffer passes under `visbuffer`, so characters' depth hides what is
            // behind them, and before this frame's depth makes the HZB; under `deferred` the
            // meshlet ids follow the G-buffer's depth (GEOM-02).
            let point = if instance_vis {
                InsertionPoint::MaterialClassify
            } else {
                InsertionPoint::VisibilityBuffer
            };
            raster.add(graph, point, false, view_layout, scene_group, mesh_buffers);
        }
        let Some(gpu) = &self.gpu else { return };
        let Some(hzb) = hzb else { return };
        let hzb_build = HzbBuild {
            copy: gpu.hzb_copy,
            reduce: gpu.hzb_reduce,
            copy_layout: gpu.hzb_layout_copy,
            reduce_layout: gpu.hzb_layout_reduce,
            target: hzb.current,
            width: alloc_w,
            height: alloc_h,
            mips: mips as u32,
        };
        if two_pass {
            hzb_build.add(
                graph,
                "geometry.hzb_early",
                InsertionPoint::MaterialClassify,
            );
            let cull_late = gpu.cull_late;
            graph.add_pass(
                "geometry.cull_late",
                InsertionPoint::MaterialClassify,
                PassKind::Compute { async_ok: true },
                move |pass| {
                    let mut write = |name: &str| {
                        pass.buffer(name)
                            .map(|b| pass.write_buffer(b, BufferWrite::Storage))
                    };
                    let table = write(BATCH_TABLE);
                    let outputs = (
                        write(LATE_DRAW_ARGS),
                        write(LATE_DRAW_COUNTS),
                        write(LATE_DRAW_VISIBLE),
                    );
                    let vis = if instance_vis {
                        (write(VIS_CLUSTERS), write(VIS_DRAWS))
                    } else {
                        (None, None)
                    };
                    let current = pass.read_texture(pass.latest(hzb.current), TextureRead::Sampled);
                    pass.side_effect();
                    Box::new(move |ctx| {
                        let (
                            Some(args),
                            Some(counts),
                            Some(visible),
                            Some(hzb),
                            Some(view_buffer),
                        ) = (
                            outputs.0.and_then(|b| ctx.buffer(b)),
                            outputs.1.and_then(|b| ctx.buffer(b)),
                            outputs.2.and_then(|b| ctx.buffer(b)),
                            ctx.texture(current),
                            ctx.view_uniforms(),
                        )
                        else {
                            return;
                        };
                        let vis = match (
                            vis.0.and_then(|b| ctx.buffer(b)),
                            vis.1.and_then(|b| ctx.buffer(b)),
                        ) {
                            (Some(clusters), Some(draws)) => Some((clusters, draws)),
                            _ => None,
                        };
                        let mut entries = vec![
                            BindingResource::buffer(params_buffer),
                            BindingResource::buffer(args),
                            BindingResource::buffer(counts),
                            BindingResource::buffer(visible),
                            BindingResource::buffer(stats_buffer),
                            BindingResource::Texture(hzb),
                            BindingResource::Texture(cull_data.unwrap_or(dummy_cull_data)),
                        ];
                        let (pipeline, layout, late_begin) = match (vis, vis_cull) {
                            (Some((clusters, draws)), Some(v)) => {
                                entries.extend([
                                    BindingResource::buffer(clusters),
                                    BindingResource::buffer(draws),
                                    BindingResource::buffer(meshlet_slots.unwrap_or(dummy_slots)),
                                ]);
                                (v.cull_late, v.layout, Some(v.late_begin))
                            }
                            _ => (cull_late, cull_layout, None),
                        };
                        entries.push(BindingResource::buffer(dummy_handover));
                        let group =
                            BindGroupDesc::sequential("geometry.cull_late", layout, entries);
                        let view_group = BindGroupDesc::sequential(
                            "geometry.view",
                            view_layout,
                            vec![BindingResource::buffer(view_buffer)],
                        );
                        ctx.encoder.clear_buffer(args, 0, None);
                        ctx.encoder.clear_buffer(counts, 0, None);
                        if let Some(late_begin) = late_begin {
                            // Its own compute pass, so the late cull sees where each group's
                            // late records start.
                            ctx.encoder.begin_compute_pass(&ComputePassDesc::new(
                                "geometry.vis_late_begin",
                            ));
                            ctx.encoder.set_pipeline(late_begin);
                            ctx.bind_desc(0, &view_group);
                            ctx.encoder.set_bind_group(1, scene_group);
                            ctx.bind_desc(2, &group);
                            ctx.encoder.dispatch(1, 1, 1);
                            ctx.encoder.end_compute_pass();
                        }
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new("geometry.cull_late"));
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_desc(0, &view_group);
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.bind_desc(2, &group);
                        // One thread per instance: the candidates are at most that many.
                        ctx.encoder
                            .dispatch(instance_count.div_ceil(64).max(1), 1, 1);
                        ctx.encoder.end_compute_pass();
                        if let (Some(params), Some(table)) =
                            (batch_params, table.and_then(|b| ctx.buffer(b)))
                        {
                            let run = BatchRun {
                                params,
                                args,
                                counts,
                                visible,
                                table,
                                stats: stats_buffer,
                                capacity,
                                bins: DRAW_BINS,
                                keys: batch_keys,
                                stride,
                                entries: instance_count,
                                late: true,
                                count_draws: DRAW_BINS,
                            };
                            batcher.record(ctx, &view_group, scene_group, run);
                        }
                    })
                },
            );
            if instance_vis && let Some(raster) = vis_raster {
                raster.add(
                    graph,
                    InsertionPoint::MaterialClassify,
                    true,
                    view_layout,
                    scene_group,
                    mesh_buffers,
                );
            }
        }
        hzb_build.add(graph, "geometry.hzb", InsertionPoint::PostGeometry);
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.lod_eye = ctx
            .views
            .iter()
            .find(|v| {
                v.kind != ViewKind::Shadow && matches!(v.projection, Projection::Perspective { .. })
            })
            .map(|v| v.position);
        if !self.freeze {
            for (_, snapshot) in self.frozen.drain() {
                snapshot.destroy(ctx.device);
            }
            self.forget_frozen_lists(None);
        }
        if let Some(meshlets) = &mut self.meshlets {
            meshlets.prepare(ctx)?;
        }
        // The per-view draw lists are bound whole: past the device's binding the backend
        // refuses their bind groups and nothing is drawn, so fail the frame here, saying so
        // (TERR-34). Since GEOM-30 they scale with draws, so no capacity the scene admits
        // reaches this with batching.
        if !ctx.views.is_empty() {
            let caps = ctx.device.caps();
            let lists = DrawListLayout {
                bins: self.largest_draw_bins(ctx.views),
                capacity: ctx.scene.capacity(),
                keys: batch_keys(ctx.scene),
                batched: self.batching,
            };
            check_draw_lists(
                &lists,
                caps.max_storage_buffer_binding_size,
                caps.max_buffer_size,
                self.draw_list_bytes,
            )?;
        }
        // Writes the cull table, so one that outgrows the device's 2D textures fails the frame
        // here, saying so, rather than the cull quietly dropping its cull data.
        if let Some(cull) = &mut self.instance_cull {
            cull.sync(
                ctx.device,
                ctx.scene,
                self.impostors.as_ref(),
                self.cull_table_width,
            )?;
        }
        // What lighting's CPU-culled shadow maps switch by (LGT-19): this feature's instance
        // culling and band, so they hand over exactly the instances this cull does.
        if let Some(impostors) = &self.impostors {
            impostors.set_caster_source(
                self.instance_cull
                    .as_ref()
                    .map(|c| (c.table.clone(), self.imposter_fade_m, ctx.frame)),
            );
        }
        Ok(())
    }

    /// Makes the visibility buffer: the meshlet ids after the G-buffer's depth under `deferred`,
    /// and every instance's at `MaterialClassify` under `visbuffer`, where the renderer's
    /// visibility buffer feature classifies them ([`euc_renderer::visbuffer`]'s producers).
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            // Each main view's HZB history, which the impostor feature's GPU cull reads.
            ResourceUse::creates(HZB),
            // The instances handed to the impostor path, which the impostor feature draws.
            ResourceUse::creates(IMPOSTOR_HANDOVER),
            ResourceUse::creates(VIS_IDS),
            ResourceUse::creates(VIS_CLUSTERS),
            ResourceUse::new(
                InsertionPoint::VisibilityBuffer,
                GBUFFER_DEPTH,
                UseKind::Modify,
            ),
            ResourceUse::new(
                InsertionPoint::MaterialClassify,
                GBUFFER_DEPTH,
                UseKind::Modify,
            ),
        ]
    }

    fn settings(&self) -> &'static [&'static str] {
        &[
            ERROR_THRESHOLD_PX,
            FREEZE_CULLING,
            TWO_PASS_OCCLUSION,
            IMPOSTER_FADE_M,
        ]
    }

    /// How often the per-instance CPU work ran: the visibility buffer's record capacity and the
    /// meshlet work items are worked out again only when the scene's slots or geometries (or
    /// the meshlet table) change, so a frame's CPU cost does not grow with the instance count.
    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("vis.instance_scans", self.vis_scans),
            (
                "meshlet.item_scans",
                self.meshlets.as_ref().map_or(0, MeshletPath::item_scans),
            ),
            (
                "meshlet.left_out",
                self.meshlets
                    .as_ref()
                    .map_or(0, |m| u64::from(m.left_out())),
            ),
            (
                "instance_cull.writes",
                self.instance_cull.as_ref().map_or(0, |c| c.writes),
            ),
        ]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            ERROR_THRESHOLD_PX => {
                if let Some(px) = value.as_f64() {
                    self.threshold_px = (px as f32).max(0.0);
                    return true;
                }
            }
            FREEZE_CULLING => {
                if let Some(on) = value.as_bool() {
                    self.freeze = on;
                    return true;
                }
            }
            TWO_PASS_OCCLUSION => {
                if let Some(on) = value.as_bool() {
                    self.two_pass = on;
                    return true;
                }
            }
            IMPOSTER_FADE_M => {
                if let Some(m) = value.as_f64() {
                    let m = m as f32;
                    self.imposter_fade_m = if m.is_finite() { m.max(0.0) } else { 0.0 };
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TERR-34: the draw lists' refusal names the list, its bytes and the limit that stops it.
    #[test]
    fn draw_lists_past_the_binding_are_refused_by_name() {
        let mib128 = 128 << 20;
        // forest_dense's 2,138,724 slots, unbatched at the main view's 8 bins: 342,195,840 B of
        // arguments, as every view's lists were before GEOM-30.
        let unbatched = |bins, capacity| DrawListLayout {
            bins,
            capacity,
            keys: 4,
            batched: false,
        };
        let err = check_draw_lists(&unbatched(DRAW_BINS, 2_138_724), mib128, 256 << 20, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("geometry.draw_args needs 342195840 B"),
            "{err}"
        );
        assert!(
            err.contains("max_storage_buffer_binding_size 134217728 B"),
            "{err}"
        );
        // Batched, the same scene's lists are a few hundred bytes of arguments and 12 B a slot.
        let batched = DrawListLayout {
            batched: true,
            ..unbatched(DRAW_BINS, 2_138_724)
        };
        assert_eq!(batched.args_bytes(), 8 * 4 * 20);
        assert_eq!(batched.visible_bytes(), 2_138_724 * 12);
        assert!(check_draw_lists(&batched, mib128, mib128, None).is_ok());
        // The largest unbatched capacity that fits, and one past it.
        let fits = (mib128 / (u64::from(DRAW_BINS) * euc_renderer::DRAW_ARGS_STRIDE)) as u32;
        assert!(check_draw_lists(&unbatched(DRAW_BINS, fits), mib128, mib128, None).is_ok());
        assert!(check_draw_lists(&unbatched(DRAW_BINS, fits + 1), mib128, mib128, None).is_err());
        // The debug view's 16 bins stop at half that; a smaller buffer limit is named instead.
        assert!(check_draw_lists(&unbatched(DEBUG_DRAW_BINS, fits), mib128, mib128, None).is_err());
        let err = check_draw_lists(&unbatched(DRAW_BINS, fits), mib128, 1 << 20, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("max_buffer_size 1048576 B"), "{err}");
        // A test's bound lowers both: 1,000 slots' visible list and scratch, 12,000 B.
        let err = check_draw_lists(
            &DrawListLayout {
                capacity: 1000,
                ..batched
            },
            mib128,
            mib128,
            Some(1000),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("geometry.visible needs 12000 B") && err.contains("bound 1000 B"),
            "{err}"
        );
    }

    /// The splitmix64 step: a seeded stream for the property tests.
    fn next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// GEOM-30's property test: at the largest capacity a `GpuScene` admits under a 128 MiB
    /// storage binding (every slot takes a 32-byte record in the scene's one binding, REND-48),
    /// and at random capacities below it, every per-view binding of every view kind fits: the
    /// cull's, the late cull's and the batcher's lists, a shadow view's fading bins, the debug
    /// view's culled bins and the stats with the second pass's candidates. Geometry tables up to
    /// [`MAX_BOUNDED_GEOMETRIES`] included, the bound the lists are sized to.
    #[test]
    fn every_per_view_binding_fits_whatever_capacity_the_scene_admits() {
        let mib128: u64 = 128 << 20;
        let largest = ((mib128 - 16) / euc_renderer::STATIC_INSTANCE_BYTES) as u32;
        assert_eq!(largest, 4_194_303);
        let mut state = 30;
        let mut cases = vec![(largest, MAX_BOUNDED_GEOMETRIES), (largest, 1), (1, 1)];
        for _ in 0..500 {
            let capacity = 1 + (next(&mut state) % u64::from(largest)) as u32;
            let geometries = 1 + (next(&mut state) % u64::from(MAX_BOUNDED_GEOMETRIES)) as u32;
            cases.push((capacity, geometries));
        }
        for (capacity, geometries) in cases {
            for bins in [DRAW_BINS, DRAW_BINS + SHADOW_FADE_BINS, DEBUG_DRAW_BINS] {
                let lists = DrawListLayout {
                    bins,
                    capacity,
                    keys: geometries * 4,
                    batched: true,
                };
                let case = format!("{capacity} slots, {geometries} geometries, {bins} bins");
                assert!(
                    check_draw_lists(&lists, mib128, mib128, None).is_ok(),
                    "{case}: {:?}",
                    lists.bindings()
                );
                for (name, bytes) in lists.bindings() {
                    assert!(bytes <= mib128, "{case}: {name} {bytes} B");
                }
                // The stats and the candidates: a word a slot after the stats.
                assert!(
                    (CANDIDATE_WORDS + u64::from(capacity)) * 4 <= mib128,
                    "{case}"
                );
                // Per slot, never more than the scene's own record.
                assert!(
                    lists.visible_bytes() <= 16.max(u64::from(capacity) * 12),
                    "{case}"
                );
            }
        }
        // Past the bound the lists may not fit, and the backstop names them.
        let over = DrawListLayout {
            bins: DEBUG_DRAW_BINS,
            capacity: largest,
            keys: (MAX_BOUNDED_GEOMETRIES + 1) * 4,
            batched: true,
        };
        let err = check_draw_lists(&over, mib128, mib128, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("geometry.draw_args needs"), "{err}");
    }

    #[test]
    fn only_the_visbuffer_variant_binds_past_webgpus_eight_storage_buffers() {
        let storage = |source: &str| source.matches("var<storage").count() as u32;
        // The cull without records fits WebGPU's default 8 a stage (GEOM-28), the impostor
        // hand-over included: the scene's three (REND-48) and its own five, the cull table
        // being a texture and the candidates sharing the stats buffer.
        assert_eq!(
            storage(&cull_source(false)),
            euc_renderer::SCENE_STORAGE_BUFFERS + 5
        );
        assert!(storage(&cull_source(false)) <= 8);
        assert_eq!(storage(&cull_source(true)), VIS_CULL_STORAGE_BUFFERS);
        const { assert!(VIS_CULL_STORAGE_BUFFERS > 8) };
    }

    /// GEOM-29: a view's stats buffer is replaced create first. A create that fails (a room
    /// past the device's largest buffer) leaves the old buffer live, in the map and readable;
    /// a replacement destroys the old buffer once.
    #[test]
    fn a_failed_stats_create_keeps_the_views_old_buffer() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut feature = CullingFeature::new();
        let view = ViewId(3);
        let (params, stats) = feature.view_buffers(&device, view, 16).unwrap();
        let reader = feature.stats();
        let bytes = reader.stats_bytes(&device, view).unwrap();
        assert!(
            feature.view_buffers(&device, view, u32::MAX).is_none(),
            "the create failed"
        );
        assert_eq!(
            reader.stats_bytes(&device, view),
            Some(bytes),
            "the old buffer is kept"
        );
        assert!(device.buffer_desc(stats).is_some(), "and is still live");
        assert!(reader.read(&device, view).is_some(), "and readable");
        assert_eq!(
            feature.view_buffers(&device, view, 8),
            Some((params, stats))
        );
        // A real replacement: the old buffer is destroyed once, the new one is in the map.
        let (_, grown) = feature.view_buffers(&device, view, 64).unwrap();
        assert_ne!(grown, stats);
        assert!(
            device.buffer_desc(stats).is_none(),
            "the old buffer was destroyed"
        );
        assert!(reader.stats_bytes(&device, view).unwrap() > bytes);
        assert!(reader.read(&device, view).is_some());
    }

    /// GEOM-31: a new view whose stats create keeps failing does not leak the params buffer
    /// made for it: over several frames the device's live buffer count stays where it was.
    #[test]
    fn a_failed_stats_create_for_a_new_view_leaks_no_params_buffer() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut feature = CullingFeature::new();
        let view = ViewId(5);
        let live = || {
            device.wait_idle().unwrap();
            device.collect_garbage();
            device.memory_report().buffers
        };
        let before = live();
        for _ in 0..4 {
            assert!(feature.view_buffers(&device, view, u32::MAX).is_none());
        }
        assert_eq!(live(), before, "no params buffer is left live");
        assert!(!feature.views.contains_key(&view));
        // The view still gets its buffers once the device can make them.
        assert!(feature.view_buffers(&device, view, 16).is_some());
        assert_eq!(live(), before + 2);
    }
}
