//! Smoke in the fog (ENV-18): the writer side of the renderer's media contract
//! (`euc_renderer::media`). Each live particle of an emitter with a `FogMedium` module adds a
//! soft ball of medium to its view's media target, which the environment's fog lights,
//! shadows and integrates. The pass, `vfx.fog_media`, runs at `MaterialResolve` (between the
//! publisher's clear and its light pass), so it reads the particles last frame's steps left:
//! the smoke in the fog trails the sprites by up to one frame.
//!
//! One workgroup a particle slot: the workgroup finds the froxels the particle's ball can
//! reach (its bounding box projected into tiles and slices, as the fog's own volumes are) and
//! its 64 invocations share them out, each adding `density × (1 − (d/r)²)²` where the fog
//! samples the froxel. [`twin::splat`] is the CPU copy.

use euc_math::Vec3;
use euc_renderer::{media_fixed, MediaGrid, View};
use euc_vfx_graph::{CompiledEmitter, EmitterMedium};

use crate::ParticleSample;

/// The pass that adds smoke particles to the view's media target.
pub const FOG_MEDIA_PASS: &str = "vfx.fog_media";
/// Most froxels one particle adds to: past this, a particle very near the camera adds only to
/// its nearest slices' froxels in the box.
pub const FOG_MEDIA_MAX_FROXELS: u32 = 65_536;
/// Bytes of one job record: (first slot of the dispatch, first heap slot, capacity, parameter
/// row), then (density per metre, albedo).
pub(crate) const FOG_MEDIA_JOB_BYTES: u64 = 32;
/// The head uniform: (jobs, total slots, workgroups along x, 0), then the origin shift.
pub(crate) const FOG_MEDIA_HEAD_BYTES: u64 = 32;

/// One emitter run that writes smoke: its heap slots and its medium.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MediaRun {
    pub base: u32,
    pub capacity: u32,
    pub params: u32,
    pub medium: EmitterMedium,
}

/// The job records for `runs` (each starting where the last ended in the dispatch) and the
/// total slots.
pub(crate) fn job_bytes(runs: &[MediaRun]) -> (Vec<u8>, u32) {
    let mut out = Vec::with_capacity(runs.len() * FOG_MEDIA_JOB_BYTES as usize);
    let mut start = 0u32;
    for r in runs {
        for w in [start, r.base, r.capacity, r.params] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        let m = r.medium;
        for f in [m.density_per_m, m.albedo[0], m.albedo[1], m.albedo[2]] {
            out.extend_from_slice(&f.to_le_bytes());
        }
        start = start.saturating_add(r.capacity);
    }
    (out, start)
}

/// The head uniform: the job count, the slots, the workgroups along x of a dispatch of
/// `slots` workgroups split to fit `max_groups` a dimension, and the shift that moves last
/// frame's particles into this frame's scene origin.
pub(crate) fn head_bytes(
    jobs: u32,
    slots: u32,
    max_groups: u32,
    shift: Vec3,
) -> ([u8; 32], [u32; 2]) {
    let x = slots.min(max_groups).max(1);
    let y = slots.div_ceil(x).max(1);
    let mut out = [0u8; 32];
    let words = [
        jobs,
        slots,
        x,
        0,
        shift.x.to_bits(),
        shift.y.to_bits(),
        shift.z.to_bits(),
        0,
    ];
    for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        chunk.copy_from_slice(&w.to_le_bytes());
    }
    (out, [x, y])
}

/// The splat kernel, after `VIEW_WGSL`, the simulation's `COMMON_WGSL` (its `Particle` and
/// `Emitter`) and the renderer's `MEDIA_WGSL`.
pub(crate) const FOG_MEDIA_WGSL: &str = r#"
struct MediaJob {
    // First slot of the dispatch, first heap slot, capacity, parameter row.
    slots: vec4<u32>,
    // Density per metre at full alpha, albedo.
    medium: vec4<f32>,
};
struct MediaHead {
    // Jobs, slots, workgroups along x, 0.
    counts: vec4<u32>,
    // Added to last frame's positions: this frame's scene origin.
    shift: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> fm_params: array<Emitter>;
@group(1) @binding(1) var<storage, read> fm_particles: array<Particle>;
@group(1) @binding(2) var<storage, read> fm_jobs: array<MediaJob>;
@group(1) @binding(3) var<uniform> fm_head: MediaHead;
@group(2) @binding(0) var<uniform> media_grid: MediaGrid;
@group(2) @binding(1) var<storage, read_write> media_target: array<atomic<u32>>;

// vfx_curve4 and vfx_color_at of the sprite stage.
fn fm_curve4(values: vec4<f32>, times: vec4<f32>, count: f32, t: f32) -> f32 {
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

fn fm_alpha(e: Emitter, t: f32) -> f32 {
    var out = e.colors[0].a;
    let n = u32(e.render.z);
    for (var k = 1u; k < n; k = k + 1u) {
        if (t >= e.color_t[k - 1u]) {
            let span = max(e.color_t[k] - e.color_t[k - 1u], 1e-6);
            let f = clamp((t - e.color_t[k - 1u]) / span, 0.0, 1.0);
            out = mix(e.colors[k - 1u].a, e.colors[k].a, f);
        }
    }
    return out;
}

fn fm_find_job(slot: u32, jobs: u32) -> u32 {
    var lo = 0u;
    var hi = jobs - 1u;
    loop {
        if (lo >= hi) { break; }
        let mid = (lo + hi + 1u) / 2u;
        if (fm_jobs[mid].slots.x <= slot) { lo = mid; } else { hi = mid - 1u; }
    }
    return lo;
}

@compute @workgroup_size(64)
fn cs_fog_media(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    // Every uniform first, before any invocation returns.
    let f = media_frame();
    let head = fm_head;
    let slot = wg.x + wg.y * head.counts.z;
    // Every branch below up to the loop is the same for the whole workgroup.
    if (slot >= head.counts.y || head.counts.x == 0u || f.grid.grid.z == 0u) {
        return;
    }
    let job = fm_jobs[fm_find_job(slot, head.counts.x)];
    let p = fm_particles[job.slots.y + (slot - job.slots.x)];
    if (p.p1.w <= 0.0) {
        return;
    }
    let e = fm_params[job.slots.w];
    let t = clamp(p.p0.w / max(p.p1.w, 1e-6), 0.0, 1.0);
    let r = 0.5 * p.p2.x * fm_curve4(e.sizes, e.size_t, e.render.w, t);
    let density = job.medium.x * fm_alpha(e, t);
    if (!(r > 0.0) || !(density > 0.0)) {
        return;
    }
    let c = p.p0.xyz + head.shift.xyz;
    // The froxels the ball's box can reach: FroxelGrid::volume_range.
    var d_min = 3.4e38;
    var d_max = -3.4e38;
    var px_min = vec2<f32>(3.4e38);
    var px_max = vec2<f32>(-3.4e38);
    var behind = false;
    for (var k = 0u; k < 8u; k = k + 1u) {
        let s = vec3<f32>(
            select(-r, r, (k & 1u) != 0u),
            select(-r, r, (k & 2u) != 0u),
            select(-r, r, (k & 4u) != 0u),
        );
        let q = c + s;
        let depth = -(f.view_m * vec4<f32>(q, 1.0)).z;
        d_min = min(d_min, depth);
        d_max = max(d_max, depth);
        if (depth <= max(f.grid.depth.y, 1e-4)) {
            behind = true;
            continue;
        }
        let clip = f.view_proj * vec4<f32>(q, 1.0);
        let px = vec2<f32>(
            (clip.x / clip.w * 0.5 + 0.5) * f.viewport.x,
            (0.5 - clip.y / clip.w * 0.5) * f.viewport.y,
        );
        px_min = min(px_min, px);
        px_max = max(px_max, px);
    }
    if (d_max <= 0.0) {
        return;
    }
    let dims = f.grid.grid.xyz;
    let tile = f32(f.grid.grid.w);
    var lo = vec3<u32>(0u);
    var hi = dims;
    if (!behind) {
        let a = clamp(floor(px_min / tile), vec2<f32>(0.0), vec2<f32>(dims.xy));
        let b = clamp(floor(px_max / tile) + 1.0, vec2<f32>(0.0), vec2<f32>(dims.xy));
        lo = vec3<u32>(vec2<u32>(a), u32(clamp(floor(media_slice_of(f, d_min) - 1.0), 0.0, f32(dims.z))));
        hi = vec3<u32>(vec2<u32>(b), dims.z);
    }
    hi.z = u32(clamp(ceil(media_slice_of(f, d_max) + 1.0), 0.0, f32(dims.z)));
    if (any(lo >= hi)) {
        return;
    }
    let n = hi - lo;
    let count = min(n.x * n.y * n.z, FOG_MEDIA_MAX_FROXELS);
    let inv_r2 = 1.0 / (r * r);
    let albedo = job.medium.yzw;
    for (var k = lid; k < count; k = k + 64u) {
        let id = lo + vec3<u32>(k % n.x, (k / n.x) % n.y, k / (n.x * n.y));
        let q = media_froxel_point(f, id);
        let d = q - c;
        let x = dot(d, d) * inv_r2;
        if (x < 1.0) {
            let w = (1.0 - x) * (1.0 - x) * density;
            media_add(media_index(f, id), w, albedo * w);
        }
    }
}
"#;

/// The CPU copy of the splat.
pub mod twin {
    use super::*;

    /// One particle's ball of medium, relative to the scene origin.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SmokeBall {
        pub centre: Vec3,
        pub radius_m: f32,
        /// Extinction per metre at the centre.
        pub density_per_m: f32,
        pub albedo: [f32; 3],
    }

    fn curve4(values: &[f32], times: &[f32], count: f32, t: f32) -> f32 {
        let mut out = values[0];
        for k in 1..(count as usize).min(4) {
            if t >= times[k - 1] {
                let span = (times[k] - times[k - 1]).max(1e-6);
                let f = ((t - times[k - 1]) / span).clamp(0.0, 1.0);
                out = values[k - 1] + (values[k] - values[k - 1]) * f;
            }
        }
        out
    }

    /// The ball a live particle of `emitter` adds (`cs_fog_media`), or None: dead, no
    /// `FogMedium`, no size or no alpha.
    pub fn ball(emitter: &CompiledEmitter, p: &ParticleSample) -> Option<SmokeBall> {
        let medium = emitter.medium?;
        if p.lifetime <= 0.0 {
            return None;
        }
        let e = &emitter.params;
        let t = (p.age / p.lifetime.max(1e-6)).clamp(0.0, 1.0);
        let radius_m = 0.5 * p.size * curve4(&e[44..48], &e[48..52], e[55], t);
        let alphas = [e[27], e[31], e[35], e[39]];
        let density_per_m = medium.density_per_m * curve4(&alphas, &e[40..44], e[54], t);
        (radius_m > 0.0 && density_per_m > 0.0).then_some(SmokeBall {
            centre: p.position,
            radius_m,
            density_per_m,
            albedo: medium.albedo,
        })
    }

    /// The target `balls` leave on `grid` for `view`, whose eye is at `eye` from the scene
    /// origin: each froxel's words, each ball's contribution rounded on its own as the GPU's
    /// atomics add them.
    pub fn splat(grid: &MediaGrid, view: &View, eye: Vec3, balls: &[SmokeBall]) -> Vec<[u32; 4]> {
        let mut out = vec![[0u32; 4]; grid.froxels() as usize];
        for z in 0..grid.dims[2] {
            for y in 0..grid.dims[1] {
                for x in 0..grid.dims[0] {
                    let q = eye + grid.froxel_point(view, [x, y, z]);
                    let cell = &mut out[grid.index([x, y, z])];
                    for b in balls {
                        let d = q - b.centre;
                        let s = d.dot(d) / (b.radius_m * b.radius_m);
                        if s < 1.0 {
                            let w = (1.0 - s) * (1.0 - s) * b.density_per_m;
                            let add = [w, b.albedo[0] * w, b.albedo[1] * w, b.albedo[2] * w];
                            for (c, v) in cell.iter_mut().zip(add) {
                                *c = c.wrapping_add(media_fixed(v));
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_follow_one_another_in_the_dispatch() {
        let medium = EmitterMedium {
            density_per_m: 0.5,
            albedo: [0.1, 0.2, 0.3],
        };
        let runs = [
            MediaRun {
                base: 4096,
                capacity: 100,
                params: 3,
                medium,
            },
            MediaRun {
                base: 0,
                capacity: 50,
                params: 1,
                medium,
            },
        ];
        let (bytes, slots) = job_bytes(&runs);
        assert_eq!(slots, 150);
        assert_eq!(bytes.len() as u64, 2 * FOG_MEDIA_JOB_BYTES);
        let w = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([w(0), w(1), w(2), w(3)], [0, 4096, 100, 3]);
        assert_eq!(f32::from_bits(w(4)), 0.5);
        assert_eq!([w(8), w(9), w(10), w(11)], [100, 0, 50, 1]);
        let (head, groups) = head_bytes(2, 150, 64, Vec3::new(1.0, 0.0, -2.0));
        assert_eq!(groups, [64, 3]);
        assert_eq!(u32::from_le_bytes(head[8..12].try_into().unwrap()), 64);
        assert_eq!(f32::from_le_bytes(head[24..28].try_into().unwrap()), -2.0);
        assert_eq!(head_bytes(0, 0, 64, Vec3::ZERO).1, [1, 1]);
    }
}
