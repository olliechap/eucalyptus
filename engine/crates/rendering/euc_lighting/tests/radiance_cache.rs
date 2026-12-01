//! SDF GI's radiance cache and global distance-field clipmap (LGT-39): the clipmap bounds the
//! mesh fields from below, is deterministic and incremental, and traces as the per-instance walk
//! did; the probes' twin against analytic answers; the GPU against the twin; origin shifts by
//! whole probes; memory within the spec's 64 MB; a thin wall that does not leak; the schedule;
//! the feature running the cache; and the update's cost.
//!
//! Scenes are boxes made here (an analytic distance field quantised as LGT-08's step stores one,
//! cards on the faces as LGT-29's step places them), as in `tests/surface_cache.rs`. No game
//! content.

use euc_lighting::radiance_cache::{
    octahedral_texel, unpack_rgb9e5, RADIANCE_CACHE_BUDGET_BYTES, RADIANCE_CACHE_LEVELS,
};
use euc_lighting::sdf_clipmap::ClipmapSettings;
use euc_lighting::surface_cache::{
    capture_cards, CacheLighting, CpuSurfaceCache, FramePlan, GiInstance, GiMeshDesc, GiMeshId,
    RayHit, SurfaceCache, SurfaceCacheSettings,
};
use euc_lighting::{
    CardAxis, CpuRadianceCache, GiMethod, LightDesc, LightingFeature, LightingSettings, MeshCard,
    MeshCards, MeshSdf, RadianceCache, RadianceCacheGpu, RadianceCacheSettings, RadiancePlan,
    SunState, SurfaceCacheGpu, RADIANCE_CACHE_UPDATE_PASS,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::QualityTier;
use euc_rhi::Device;

const PI: f32 = std::f32::consts::PI;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ----- boxes (as tests/surface_cache.rs) -----

fn box_mesh(h: [f32; 3]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let p = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -h[0] } else { h[0] },
                if i & 2 == 0 { -h[1] } else { h[1] },
                if i & 4 == 0 { -h[2] } else { h[2] },
            ]
        })
        .collect();
    #[rustfmt::skip]
    let idx = vec![
        1, 3, 7, 1, 7, 5,
        0, 4, 6, 0, 6, 2,
        2, 6, 7, 2, 7, 3,
        0, 1, 5, 0, 5, 4,
        4, 5, 7, 4, 7, 6,
        0, 2, 3, 0, 3, 1,
    ];
    (p, idx)
}

fn box_distance(h: [f32; 3], p: [f32; 3]) -> f32 {
    let q = [0, 1, 2].map(|k| p[k].abs() - h[k]);
    let outside = q.map(|v| v.max(0.0));
    (outside[0] * outside[0] + outside[1] * outside[1] + outside[2] * outside[2]).sqrt()
        + q[0].max(q[1]).max(q[2]).min(0.0)
}

fn box_sdf(h: [f32; 3], voxel: f32) -> MeshSdf {
    let band = 4.0f32;
    let lo = h.map(|v| -v - (band + 1.0) * voxel);
    let cells = h.map(|v| ((2.0 * v + 2.0 * (band + 1.0) * voxel) / voxel).ceil() as u32);
    let bricks = cells.map(|c| c.div_ceil(7));
    let mut index = Vec::new();
    let mut data = Vec::new();
    for bz in 0..bricks[2] {
        for by in 0..bricks[1] {
            for bx in 0..bricks[0] {
                let b = [bx, by, bz];
                let mut samples = Vec::with_capacity(512);
                let mut near = false;
                for z in 0..8 {
                    for y in 0..8 {
                        for x in 0..8 {
                            let s = [x, y, z];
                            let p = [0, 1, 2].map(|k| lo[k] + (b[k] * 7 + s[k]) as f32 * voxel);
                            let d = box_distance(h, p);
                            near |= d.abs() <= band * voxel;
                            samples.push(((d / (band * voxel)).clamp(-1.0, 1.0) * 127.0).round() as i8);
                        }
                    }
                }
                if near {
                    index.push((data.len() / 512) as u32);
                    data.extend(samples);
                } else {
                    let c = [0, 1, 2].map(|k| lo[k] + (b[k] * 7) as f32 * voxel + 3.5 * voxel);
                    let d = box_distance(h, c);
                    let half_diag = 3.5 * voxel * 3f32.sqrt();
                    let bound = ((d.abs() - half_diag).max(0.0) / voxel).floor() as u32;
                    let inside = if d < 0.0 { 1 << 30 } else { 0 };
                    index.push((1 << 31) | inside | bound.min(0xFFFF));
                }
            }
        }
    }
    MeshSdf {
        mesh_min: h.map(|v| -v),
        mesh_max: h,
        lattice_min: lo,
        voxel,
        band_voxels: band,
        two_sided: false,
        bricks,
        index,
        data,
    }
}

fn pow2_res(side: f32, texels_per_m: f32) -> u8 {
    let n = (side * texels_per_m).ceil().clamp(4.0, 64.0) as u32;
    n.next_power_of_two().trailing_zeros() as u8
}

fn box_cards(h: [f32; 3], texels_per_m: f32) -> MeshCards {
    let cards = CardAxis::ALL
        .iter()
        .map(|&axis| {
            let k = axis.component();
            let (ua, va) = axis.uv_axes();
            let mut lo = h.map(|v| -v);
            let mut hi = h;
            if axis.positive() {
                lo[k] = h[k];
            } else {
                hi[k] = -h[k];
            }
            MeshCard {
                axis,
                obb_min: lo,
                obb_max: hi,
                resolution_log2: [
                    pow2_res(2.0 * h[ua], texels_per_m),
                    pow2_res(2.0 * h[va], texels_per_m),
                ],
            }
        })
        .collect();
    MeshCards {
        mesh_min: h.map(|v| -v),
        mesh_max: h,
        coverage: 1.0,
        sdf_fallback: false,
        cards,
    }
}

fn box_desc(h: [f32; 3], albedo: [f32; 3], emissive: [f32; 3]) -> GiMeshDesc {
    let (p, idx) = box_mesh(h);
    let cards = box_cards(h, 4.0);
    let n = idx.len() / 3;
    let captures =
        capture_cards(&p, &idx, &vec![albedo; n], &vec![emissive; n], &cards).expect("capture");
    GiMeshDesc {
        cards,
        sdf: box_sdf(h, 0.125),
        captures,
        gpu: None,
    }
}

/// A placed box the test also keeps, to read its field exactly.
#[derive(Clone)]
struct Placed {
    key: u64,
    /// The box's half extents.
    h: [f32; 3],
    sdf: MeshSdf,
    position: WorldPos,
    rotation: Quat,
    scale: f32,
}

impl Placed {
    /// The field's distance at a world point, metres.
    fn distance(&self, p: WorldPos) -> f32 {
        let r = p.relative_to(self.position);
        let m = self.rotation.inverse().rotate(r) * (1.0 / self.scale);
        self.sdf.sample([m.x, m.y, m.z]) * self.scale
    }

    /// The box's true distance at a world point, metres.
    fn true_distance(&self, p: WorldPos) -> f32 {
        let r = p.relative_to(self.position);
        let m = self.rotation.inverse().rotate(r) * (1.0 / self.scale);
        box_distance(self.h, [m.x, m.y, m.z]) * self.scale
    }
}

#[allow(clippy::too_many_arguments)]
fn put(
    cache: &mut SurfaceCache,
    placed: &mut Vec<Placed>,
    key: u64,
    h: [f32; 3],
    albedo: [f32; 3],
    emissive: [f32; 3],
    position: WorldPos,
    rotation: Quat,
    scale: f32,
) -> GiMeshId {
    let desc = box_desc(h, albedo, emissive);
    let sdf = desc.sdf.clone();
    let mesh = cache.add_mesh(desc).expect("mesh");
    cache
        .set_instance(
            key,
            GiInstance {
                mesh,
                position,
                rotation,
                scale,
            },
        )
        .expect("instance");
    placed.retain(|p| p.key != key);
    placed.push(Placed {
        key,
        h,
        sdf,
        position,
        rotation,
        scale,
    });
    mesh
}

fn sun(to_sun: Vec3, lux: f32) -> SunState {
    SunState {
        to_sun: to_sun.normalize_or_zero(),
        angular_radius_rad: 0.0,
        color: [1.0, 1.0, 1.0],
        illuminance_lux: lux,
        casts_shadows: true,
    }
}

fn lamp(position: WorldPos, color: [f32; 3], candela: f32, range_m: f32) -> LightDesc {
    let mut l = LightDesc::point(position, 0.0, range_m);
    l.color = color;
    l.intensity = candela;
    l
}

/// Small settings: a 32-voxel clipmap of 0.25 m voxels (8 m to 64 m), every card each frame.
fn small() -> SurfaceCacheSettings {
    SurfaceCacheSettings {
        budget_mb: 16,
        update_texels: 1 << 20,
        lod_bias: 0,
        bounce_rays: 4,
        lod_distance_m: 16.0,
        clipmap: ClipmapSettings {
            resolution: 32,
            voxel_m: 0.25,
            update_cells: 1 << 14,
        },
    }
}

fn probes(probes: u32, spacing_m: f32, update_probes: u32) -> RadianceCacheSettings {
    RadianceCacheSettings {
        probes,
        spacing_m,
        update_probes,
    }
}

/// A few boxes, one rotated and scaled, around `o`; dyadic positions, so a shift by a whole
/// number of metres is exact.
fn props(cache: &mut SurfaceCache, o: [f64; 3]) -> (Vec<Placed>, CacheLighting) {
    let mut placed = Vec::new();
    let p = |x: f64, y: f64, z: f64| at(o[0] + x, o[1] + y, o[2] + z);
    put(
        cache,
        &mut placed,
        1,
        [3.0, 0.125, 3.0],
        [0.7; 3],
        [0.0; 3],
        p(0.0, -0.125, 0.0),
        Quat::IDENTITY,
        1.0,
    );
    put(
        cache,
        &mut placed,
        2,
        [3.0, 1.25, 0.125],
        [0.7, 0.25, 0.2],
        [0.0; 3],
        p(0.0, 1.25, -3.125),
        Quat::IDENTITY,
        1.0,
    );
    put(
        cache,
        &mut placed,
        3,
        [0.5, 0.5, 0.5],
        [0.6; 3],
        [0.0; 3],
        p(0.75, 0.75, 0.5),
        Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.625),
        1.5,
    );
    put(
        cache,
        &mut placed,
        4,
        [0.5, 0.0625, 0.5],
        [0.8; 3],
        [40.0, 30.0, 10.0],
        p(-1.25, 1.5, -1.0),
        Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), 0.25),
        1.0,
    );
    let lighting = CacheLighting {
        sun: Some(sun(Vec3::new(0.4, 0.8, 0.45), 20_000.0)),
        sky: ([400.0, 500.0, 700.0], [40.0, 40.0, 40.0]),
        lights: vec![lamp(p(1.5, 1.25, -1.5), [1.0, 0.7, 0.4], 3000.0, 6.0)],
    };
    (placed, lighting)
}

/// A deterministic stream of numbers in [0, 1).
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }

    fn dir(&mut self) -> [f32; 3] {
        loop {
            let v = [0, 1, 2].map(|_| self.range(-1.0, 1.0));
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 0.1 && l <= 1.0 {
                return v.map(|x| x / l);
            }
        }
    }
}

fn exact(placed: &[Placed], p: WorldPos) -> f32 {
    placed
        .iter()
        .map(|b| b.distance(p))
        .fold(f32::MAX, f32::min)
}

fn eye() -> WorldPos {
    at(1.0, 1.5, 1.5)
}

// ----- the clipmap -----

fn true_distance(placed: &[Placed], p: WorldPos) -> f32 {
    placed
        .iter()
        .map(|b| b.true_distance(p))
        .fold(f32::MAX, f32::min)
}

#[test]
fn the_clipmap_bounds_the_surfaces_from_below() {
    let mut cache = SurfaceCache::new(small());
    let (placed, _) = props(&mut cache, [0.0; 3]);
    cache.plan(eye());
    let mut rng = Rng(7);
    let (mut checked, mut worst, mut slack_sum, mut near) = (0, f32::MIN, 0.0f64, 0);
    for _ in 0..4000 {
        let r = [
            rng.range(-12.0, 12.0),
            rng.range(-3.0, 6.0),
            rng.range(-12.0, 12.0),
        ];
        let Some(bound) = cache.clipmap_bound(eye(), r) else {
            continue;
        };
        let d = true_distance(&placed, eye().offset(Vec3::new(r[0], r[1], r[2])));
        checked += 1;
        // A lower bound on the distance to the surfaces: never above it by more than the
        // fields themselves can be (trilinear interpolation over a corner or an edge, and the
        // samples' quantisation), which a hit's quarter voxel covers.
        worst = worst.max(bound - d.max(0.0));
        if d > 0.0 && d < 1.5 {
            slack_sum += f64::from(d - bound);
            near += 1;
        }
    }
    let quarter_voxel = 0.25 * 0.125;
    eprintln!(
        "{checked} points: bound above the surfaces by at most {worst:.5} m; mean slack within 1.5 m {:.3} m over {near}",
        slack_sum / f64::from(near.max(1))
    );
    assert!(checked > 3000, "{checked}");
    assert!(worst <= quarter_voxel, "{worst} above the surfaces");
    // And useful: within a voxel's diagonal (at the coarsest level, 2 m voxels, ~1.8 m) and
    // its quantisation of the truth on average near surfaces.
    assert!(slack_sum / f64::from(near.max(1)) < 1.0);
}

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

#[test]
fn the_clipmap_is_deterministic_and_incremental() {
    // Two registration orders, the same bytes.
    let mut a = SurfaceCache::new(small());
    let (_, _) = props(&mut a, [0.0; 3]);
    let mut b = SurfaceCache::new(small());
    let mut placed = Vec::new();
    for (key, h, pos) in [
        (4u64, [0.5, 0.0625, 0.5], at(-1.25, 1.5, -1.0)),
        (1, [3.0, 0.125, 3.0], at(0.0, -0.125, 0.0)),
        (3, [0.5, 0.5, 0.5], at(0.75, 0.75, 0.5)),
        (2, [3.0, 1.25, 0.125], at(0.0, 1.25, -3.125)),
    ] {
        let (rot, scale) = match key {
            3 => (Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.625), 1.5),
            4 => (Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), 0.25), 1.0),
            _ => (Quat::IDENTITY, 1.0),
        };
        put(
            &mut b,
            &mut placed,
            key,
            h,
            [0.5; 3],
            [0.0; 3],
            pos,
            rot,
            scale,
        );
    }
    a.plan(eye());
    b.plan(eye());
    assert_eq!(a.clipmap().voxels(), b.clipmap().voxels());
    assert_eq!(a.clipmap().lists(), b.clipmap().lists());
    let hash = fnv(a.clipmap().voxels().iter().copied());
    eprintln!("clipmap voxels hash {hash:#018x}");
    assert_eq!(hash, PINNED_CLIPMAP_HASH, "the composed bytes changed");
    // A frame with nothing new composes nothing.
    let plan = a.plan(eye());
    assert_eq!(a.clipmap().stats().composed_cells, 0);
    assert!(plan.clip_dirty.is_empty());
    // Walk the camera across cells while a box moves, one leaves and one comes: the bytes end
    // as a clipmap made at the end in one go.
    let mut camera = eye();
    for step in 0..6 {
        camera = camera.offset(Vec3::new(1.5, 0.0, -0.75));
        let mesh = GiMeshId(2);
        a.set_instance(
            3,
            GiInstance {
                mesh,
                position: at(0.75 + 0.5 * step as f64, 0.75, 0.5),
                rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.625),
                scale: 1.5,
            },
        )
        .unwrap();
        if step == 2 {
            a.remove_instance(4);
        }
        if step == 4 {
            a.set_instance(
                9,
                GiInstance {
                    mesh: GiMeshId(0),
                    position: at(6.0, 0.0, -2.0),
                    rotation: Quat::IDENTITY,
                    scale: 0.5,
                },
            )
            .unwrap();
        }
        a.plan(camera);
        assert!(a.clipmap().stats().composed_cells > 0);
    }
    let mut fresh = SurfaceCache::new(small());
    let meshes: Vec<GiMeshId> = [
        ([3.0, 0.125, 3.0], [0.7; 3], [0.0; 3]),
        ([3.0, 1.25, 0.125], [0.7, 0.25, 0.2], [0.0; 3]),
        ([0.5, 0.5, 0.5], [0.6; 3], [0.0; 3]),
        ([0.5, 0.0625, 0.5], [0.8; 3], [40.0, 30.0, 10.0]),
    ]
    .into_iter()
    .map(|(h, al, em)| fresh.add_mesh(box_desc(h, al, em)).unwrap())
    .collect();
    for (key, mesh, position, rotation, scale) in [
        (1u64, meshes[0], at(0.0, -0.125, 0.0), Quat::IDENTITY, 1.0),
        (2, meshes[1], at(0.0, 1.25, -3.125), Quat::IDENTITY, 1.0),
        (
            3,
            meshes[2],
            at(0.75 + 2.5, 0.75, 0.5),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.625),
            1.5,
        ),
        (9, meshes[0], at(6.0, 0.0, -2.0), Quat::IDENTITY, 0.5),
    ] {
        fresh
            .set_instance(
                key,
                GiInstance {
                    mesh,
                    position,
                    rotation,
                    scale,
                },
            )
            .unwrap();
    }
    fresh.plan(camera);
    assert_eq!(a.clipmap().lists(), fresh.clipmap().lists());
    assert!(
        a.clipmap().voxels() == fresh.clipmap().voxels(),
        "incremental updates left stale voxels"
    );
    // Under a budget of 50 cells a frame: dirty cells read 0 until composed, nearest first,
    // and the bytes end the same.
    let mut budgeted = SurfaceCache::new(SurfaceCacheSettings {
        clipmap: ClipmapSettings {
            update_cells: 50,
            ..small().clipmap
        },
        ..small()
    });
    let _ = props(&mut budgeted, [0.0; 3]);
    budgeted.plan(eye());
    let first = budgeted.clipmap().stats();
    assert_eq!(first.composed_cells, 50);
    let cells = 4 * 4 * 4 * 4;
    assert_eq!(first.pending_cells, cells - 50);
    let mut frames = 1;
    while budgeted.clipmap().stats().pending_cells > 0 {
        budgeted.plan(eye());
        frames += 1;
    }
    assert_eq!(frames, cells.div_ceil(50));
    assert_eq!(budgeted.clipmap().voxels(), b.clipmap().voxels());
}

/// The composed bytes of `props` seen from `eye`, pinned: a change to the composition, the
/// quantisation or the layout changes it (and the GPU's reads with it).
const PINNED_CLIPMAP_HASH: u64 = 0xcfc9_4aa8_e31b_15cf;

/// LGT-09's walk: each instance's field sphere-traced from its box entry, 64 steps a field, the
/// nearest hit over every instance.
fn walk(
    placed: &[Placed],
    origin: WorldPos,
    o: [f32; 3],
    d: [f32; 3],
    tmax: f32,
) -> Option<(f32, u64)> {
    let mut best = tmax;
    let mut hit = None;
    for b in placed {
        let f = &b.sdf;
        let inv = b.rotation.inverse();
        let rel = origin
            .offset(Vec3::new(o[0], o[1], o[2]))
            .relative_to(b.position);
        let om = inv.rotate(rel) * (1.0 / b.scale);
        let dm = inv.rotate(Vec3::new(d[0], d[1], d[2]));
        let (om, dm) = ([om.x, om.y, om.z], [dm.x, dm.y, dm.z]);
        let lo = f.lattice_min;
        let hi = f.lattice_max();
        let mut t0 = 0.0f32;
        let mut t1 = best / b.scale;
        for k in 0..3 {
            let inv = 1.0 / if dm[k].abs() < 1e-8 { 1e-8 } else { dm[k] };
            let (a, c) = ((lo[k] - om[k]) * inv, (hi[k] - om[k]) * inv);
            t0 = t0.max(a.min(c));
            t1 = t1.min(a.max(c));
        }
        if t0 > t1 {
            continue;
        }
        let eps = 0.25 * f.voxel;
        let mut t = t0;
        for _ in 0..64 {
            let dist = f.sample([0, 1, 2].map(|k| om[k] + dm[k] * t));
            if dist < eps {
                best = t * b.scale;
                hit = Some((best, b.key));
                break;
            }
            t += dist.max(eps);
            if t > t1 {
                break;
            }
        }
    }
    hit
}

#[test]
fn clipmap_traces_match_the_instance_walk() {
    let mut cache = SurfaceCache::new(small());
    let (placed, _) = props(&mut cache, [0.0; 3]);
    cache.plan(eye());
    let mut rng = Rng(99);
    let (mut rays, mut hits, mut agree) = (0, 0, 0);
    let mut worst_t = 0.0f32;
    while rays < 3000 {
        let o = [
            rng.range(-4.0, 4.0),
            rng.range(0.1, 3.0),
            rng.range(-4.0, 4.0),
        ];
        if exact(&placed, eye().offset(Vec3::new(o[0], o[1], o[2]))) < 0.3 {
            continue;
        }
        let o = [o[0] - 1.0, o[1] - 1.5, o[2] - 1.5]; // camera-relative
        let d = rng.dir();
        rays += 1;
        let want = walk(&placed, eye(), o, d, 20.0);
        let got = cache.trace_ray(eye(), o, d, 20.0);
        match (got, want) {
            (RayHit::Hit { t, instance }, Some((wt, wk))) => {
                hits += 1;
                if instance == wk && (t - wt).abs() <= 0.1 {
                    agree += 1;
                    worst_t = worst_t.max((t - wt).abs());
                }
            }
            (RayHit::Miss | RayHit::Escaped { .. }, None) => agree += 1,
            _ => {}
        }
    }
    eprintln!(
        "{rays} rays, {hits} hits, {agree} agree (hit t within {worst_t:.4} m), {} apart",
        rays - agree
    );
    assert!(hits > 500, "{hits}");
    // A grazing ray can end a field's 64 steps in the walk and not in the clipmap (which takes
    // 256 over the whole ray), or step past an edge on one and not the other.
    assert!(
        (rays - agree) * 100 <= rays,
        "{} of {rays} apart",
        rays - agree
    );
}

// ----- the probes, on the twin -----

/// Runs `frames` of both twins.
fn run(
    cache: &mut SurfaceCache,
    rc: &mut RadianceCache,
    sc_twin: &mut CpuSurfaceCache,
    rc_twin: &mut CpuRadianceCache,
    camera: WorldPos,
    lighting: &CacheLighting,
    frames: u32,
) -> Vec<(FramePlan, RadiancePlan)> {
    (0..frames)
        .map(|_| {
            let plan = cache.plan(camera);
            let rplan = rc.plan(&plan);
            rc_twin.begin_frame(&rplan);
            sc_twin.apply_with(cache, &plan, lighting, Some(rc_twin));
            rc_twin.apply(cache, &plan, &rplan, sc_twin, lighting);
            (plan, rplan)
        })
        .collect()
}

#[test]
fn probes_see_the_floor_and_the_sky() {
    let mut cache = SurfaceCache::new(small());
    let mut placed = Vec::new();
    put(
        &mut cache,
        &mut placed,
        1,
        [6.0, 0.125, 6.0],
        [0.5; 3],
        [0.0; 3],
        at(0.0, -0.125, 0.0),
        Quat::IDENTITY,
        1.0,
    );
    let sky = [300.0, 400.0, 500.0];
    let lighting = CacheLighting {
        sun: Some(sun(Vec3::new(0.0, 1.0, 0.0), 10_000.0)),
        sky: (sky, [0.0; 3]),
        lights: Vec::new(),
    };
    let mut rc = RadianceCache::new(probes(8, 1.0, 1 << 20));
    let mut sc_twin = CpuSurfaceCache::new(&cache);
    let mut rc_twin = CpuRadianceCache::new(&rc);
    let camera = at(0.0, 1.0, 0.0);
    run(
        &mut cache,
        &mut rc,
        &mut sc_twin,
        &mut rc_twin,
        camera,
        &lighting,
        6,
    );
    assert_eq!(rc.stats().stale, 0);
    // The probe whose cell is [0, 1)³: centre (0.5, 0.5, 0.5), above the floor's middle.
    let slot = rc.slot(0, [0, 0, 0]);
    assert_eq!(rc_twin.state(slot), 1);
    // Up: the sky, as RGB9E5 stores it.
    let up = rc_twin.texel(slot, octahedral_texel([0.0, 1.0, 0.0]));
    assert_eq!(
        up,
        unpack_rgb9e5(euc_lighting::radiance_cache::pack_rgb9e5(sky))
    );
    // Down: the floor, lit by the sun overhead and the sky it sees (its indirect light has
    // converged over the frames): albedo × (E / π + L_sky).
    let down = rc_twin.texel(slot, octahedral_texel([0.05, -1.0, 0.05]));
    for k in 0..3 {
        let want = 0.5 * (10_000.0 / PI + sky[k]);
        assert!(
            (down[k] - want).abs() < 0.03 * want,
            "{k}: {} against {want}",
            down[k]
        );
    }
    // A probe inside the floor slab is marked so and holds nothing: the floor is 25 cm thick,
    // so a 0.25 m probe grid puts one inside.
    let mut rc2 = RadianceCache::new(probes(8, 0.25, 1 << 20));
    let mut rc2_twin = CpuRadianceCache::new(&rc2);
    run(
        &mut cache,
        &mut rc2,
        &mut sc_twin,
        &mut rc2_twin,
        at(0.0, 0.0, 0.0),
        &lighting,
        1,
    );
    let inside = rc2.slot(0, [0, -1, 0]); // centre y = -0.125
    assert_eq!(rc2_twin.state(inside), 2);
    // The cache's sample above the floor (the camera's position, between eight probes all
    // above it), looking down, reads the floor.
    let s = rc_twin
        .sample([0.0, 0.0, 0.0], [0.05, -1.0, 0.05])
        .expect("probes there");
    assert!((s[0] - down[0]).abs() < 0.05 * down[0], "{s:?} {down:?}");
}

#[test]
fn origin_shifts_keep_probe_radiance() {
    // The same scene and camera, once at the world origin and once a whole number of probes
    // (and clipmap cells) away at every level: 64 km, 4 km and 128 km.
    let shift = [65_536.0, -4_096.0, 131_072.0];
    let mut results = Vec::new();
    for o in [[0.0; 3], shift] {
        let mut cache = SurfaceCache::new(small());
        let (_, lighting) = props(&mut cache, o);
        let mut rc = RadianceCache::new(probes(8, 0.5, 1 << 20));
        let mut sc_twin = CpuSurfaceCache::new(&cache);
        let mut rc_twin = CpuRadianceCache::new(&rc);
        let camera = at(o[0] + 1.0, o[1] + 1.5, o[2] + 1.5);
        run(
            &mut cache,
            &mut rc,
            &mut sc_twin,
            &mut rc_twin,
            camera,
            &lighting,
            4,
        );
        results.push((cache.clipmap().voxels().to_vec(), sc_twin, rc, rc_twin));
    }
    let (a, b) = (&results[0], &results[1]);
    // The surface cache's atlas, bit for bit.
    assert_eq!(a.1.radiance(), b.1.radiance());
    // Every probe of every window, bit for bit, wherever its toroidal slot is.
    let n = a.2.settings().probes as i64;
    let mut valid = 0;
    for l in 0..RADIANCE_CACHE_LEVELS {
        let (ma, mb) = (a.2.window_min(l).unwrap(), b.2.window_min(l).unwrap());
        let s = a.2.settings().spacing(l);
        for k in 0..3 {
            assert_eq!(
                mb[k] - ma[k],
                (shift[k] / s) as i64,
                "level {l} moved by whole probes"
            );
        }
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let sa = a.2.slot(l, [ma[0] + x, ma[1] + y, ma[2] + z]);
                    let sb = b.2.slot(l, [mb[0] + x, mb[1] + y, mb[2] + z]);
                    assert_eq!(a.3.state(sa), b.3.state(sb));
                    valid += usize::from(a.3.state(sa) == 1);
                    for t in 0..64 {
                        assert_eq!(a.3.texel(sa, t), b.3.texel(sb, t), "level {l} {x} {y} {z}");
                    }
                }
            }
        }
    }
    assert!(valid > 1000, "{valid}");
}

#[test]
fn memory_stays_within_64_mb() {
    let mib = |b: u64| b as f64 / (1 << 20) as f64;
    let mut rows = Vec::new();
    for tier in [QualityTier::Medium, QualityTier::High, QualityTier::Ultra] {
        let s = LightingSettings::for_tier(tier);
        rows.push((
            format!("{tier:?}"),
            RadianceCacheSettings::from_lighting(&s),
            SurfaceCacheSettings::from_lighting(&s).clipmap,
        ));
    }
    // The largest the settings allow.
    rows.push((
        "max".into(),
        probes(32, 0.25, 131_072),
        ClipmapSettings {
            resolution: 128,
            voxel_m: 0.0625,
            update_cells: 16_384,
        },
    ));
    for (name, rc, clip) in rows {
        let (rc, clip) = (rc.clamped(), clip.clamped());
        let total = rc.bytes() + clip.voxel_bytes() + clip.max_list_bytes();
        eprintln!(
            "{name}: probes {:.1} MiB, clipmap {:.1} MiB, lists at most {:.1} MiB: {:.1} MiB",
            mib(rc.bytes()),
            mib(clip.voxel_bytes()),
            mib(clip.max_list_bytes()),
            mib(total)
        );
        assert!(total <= RADIANCE_CACHE_BUDGET_BYTES, "{name}: {total}");
    }
    // A scene's actual clipmap: what the GPU holds.
    let mut cache = SurfaceCache::new(SurfaceCacheSettings::from_lighting(
        &LightingSettings::for_tier(QualityTier::High),
    ));
    let _ = props(&mut cache, [0.0; 3]);
    cache.plan(eye());
    let stats = cache.clipmap().stats();
    eprintln!("High, the props: {stats:?}");
    assert_eq!(stats.overflow, 0);
}

// ----- leaking -----

/// Two closed rooms, 4 × 2.5 × 4 m each, side by side along x, sharing a 10 cm wall (the spec's
/// minimum, under one 12.5 cm voxel of the fields); a lamp in the first.
fn two_rooms(cache: &mut SurfaceCache) -> CacheLighting {
    let mut placed = Vec::new();
    let grey = [0.6; 3];
    for (key, h, pos) in [
        (1u64, [4.25, 0.125, 2.25], at(0.0, -0.125, 0.0)), // floor
        (2, [4.25, 0.125, 2.25], at(0.0, 2.625, 0.0)),     // ceiling
        (3, [0.125, 1.25, 2.25], at(-4.125, 1.25, 0.0)),   // outer walls
        (4, [0.125, 1.25, 2.25], at(4.125, 1.25, 0.0)),
        (5, [4.25, 1.25, 0.125], at(0.0, 1.25, -2.125)),
        (6, [4.25, 1.25, 0.125], at(0.0, 1.25, 2.125)),
        (7, [0.05, 1.25, 2.0], at(0.0, 1.25, 0.0)), // the thin wall
    ] {
        put(
            cache,
            &mut placed,
            key,
            h,
            grey,
            [0.0; 3],
            pos,
            Quat::IDENTITY,
            1.0,
        );
    }
    CacheLighting {
        sun: None,
        sky: ([0.0; 3], [0.0; 3]),
        lights: vec![lamp(at(-2.0, 1.5, 0.0), [1.0; 3], 5000.0, 12.0)],
    }
}

#[test]
fn a_thin_wall_does_not_leak() {
    let mut cache = SurfaceCache::new(small());
    let lighting = two_rooms(&mut cache);
    let mut rc = RadianceCache::new(probes(8, 0.5, 1 << 20));
    let mut sc_twin = CpuSurfaceCache::new(&cache);
    let mut rc_twin = CpuRadianceCache::new(&rc);
    let camera = at(0.0, 1.25, 0.0);
    run(
        &mut cache,
        &mut rc,
        &mut sc_twin,
        &mut rc_twin,
        camera,
        &lighting,
        4,
    );
    // Probes well inside each room: mean radiance over their texels.
    let mean = |x0: i64, x1: i64| {
        let (mut sum, mut n) = (0.0f64, 0);
        let m = rc.window_min(0).unwrap();
        let p = rc.settings().probes as i64;
        for z in -3..3i64 {
            for y in 1..4i64 {
                for x in x0..x1 {
                    let g = [x, y, z];
                    if (0..3).any(|k| g[k] < m[k] || g[k] >= m[k] + p) {
                        continue;
                    }
                    let slot = rc.slot(0, g);
                    if rc_twin.state(slot) != 1 {
                        continue;
                    }
                    for t in 0..64 {
                        let c = rc_twin.texel(slot, t);
                        sum += f64::from(c[0] + c[1] + c[2]) / 3.0;
                    }
                    n += 64;
                }
            }
        }
        (sum / f64::from(n.max(1)), n / 64)
    };
    // Probes at x from -1.75 to -0.75 and from 0.75 to 1.75 (0.5 m spacing, the finest
    // window 4 m across the wall).
    let (lit, lit_n) = mean(-4, -1);
    let (dark, dark_n) = mean(1, 4);
    eprintln!(
        "lit room probes {lit_n} mean {lit:.3} nits; dark room probes {dark_n} mean {dark:.6}"
    );
    assert!(lit_n > 20 && dark_n > 20);
    assert!(lit > 1.0, "{lit}");
    assert!(dark <= 1e-3 * lit, "light leaked: {dark} against {lit}");
    // And the surface cache: the dark room's floor holds no light.
    let floor_top = cache
        .cards()
        .iter()
        .find(|c| c.instance == 1 && c.axis == CardAxis::PosY)
        .copied()
        .unwrap();
    // The +y card's columns run along z and its rows along x.
    let w = cache.atlas_size()[0];
    let column = floor_top.at[0] + floor_top.size[0] / 2;
    let texel = |fx: f32| {
        let row = floor_top.at[1] + (fx * floor_top.size[1] as f32) as u32;
        sc_twin.radiance()[(row * w + column) as usize]
    };
    let (lit_floor, dark_floor) = (texel(0.25), texel(0.75));
    eprintln!("floor: lit side {lit_floor:?}, dark side {dark_floor:?}");
    assert!(lit_floor[0] > 1.0);
    assert!(dark_floor[0] <= 1e-3 * lit_floor[0]);
}

// ----- the schedule -----

#[test]
fn the_schedule_covers_every_probe_and_changes_come_first() {
    let mut rc = RadianceCache::new(probes(8, 1.0, 300));
    let total = rc.settings().total();
    let camera = at(0.5, 0.5, 0.5);
    let frame = |rc: &mut RadianceCache, changed: Vec<([f64; 3], [f64; 3])>, camera: WorldPos| {
        rc.plan(&FramePlan {
            origin: camera,
            changed,
            ..FramePlan::default()
        })
    };
    // Every probe new: all traced, finest and nearest first, within ceil(total / budget).
    let mut last = vec![None; total as usize];
    let mut f = 0u64;
    let first = frame(&mut rc, Vec::new(), camera);
    assert_eq!(first.probes.len(), 300);
    assert!(first.probes.iter().all(|p| p[0] >> 24 == 0), "finest first");
    for p in &first.probes {
        last[p[1] as usize] = Some(0u64);
    }
    while rc.stats().stale > 0 {
        f += 1;
        for p in frame(&mut rc, Vec::new(), camera).probes {
            last[p[1] as usize].get_or_insert(f);
        }
    }
    assert_eq!(f + 1, u64::from(total.div_ceil(300)));
    // Round-robin after: half the budget over every probe, so none waits more than
    // ceil(total / (budget / 2)) + 1 frames, and half over the central half of the finest level
    // (4³ = 64 probes here), every one of them traced each frame (LGT-42).
    let mut seen = vec![f; total as usize];
    let mut worst = 0;
    let m0 = rc.window_min(0).unwrap();
    let central = |p: &[u32; 2]| {
        let local = [p[0] & 0xff, p[0] >> 8 & 0xff, p[0] >> 16 & 0xff];
        p[0] >> 24 == 0 && local.iter().all(|&v| (2..6).contains(&v))
    };
    for _ in 0..30 {
        f += 1;
        let plan = frame(&mut rc, Vec::new(), camera);
        assert_eq!(plan.probes.iter().filter(|p| central(p)).count(), 64);
        for p in plan.probes {
            worst = worst.max(f - seen[p[1] as usize]);
            seen[p[1] as usize] = f;
        }
    }
    assert_eq!(rc.window_min(0).unwrap(), m0);
    assert!(worst <= u64::from(total.div_ceil(150)) + 1, "{worst}");
    // A change: the probes near it come first.
    let near = ([2.0, 0.0, 2.0], [3.0, 1.0, 3.0]);
    let plan = frame(&mut rc, vec![near], camera);
    assert!(plan.priority > 0);
    for p in &plan.probes[..plan.priority as usize] {
        let level = (p[0] >> 24) as usize;
        let s = rc.settings().spacing(level);
        let m = rc.window_min(level).unwrap();
        let local = [p[0] & 0xff, p[0] >> 8 & 0xff, p[0] >> 16 & 0xff];
        let c = [0, 1, 2].map(|k| (m[k] + i64::from(local[k])) as f64 * s + 0.5 * s);
        for k in 0..3 {
            assert!(
                c[k] >= near.0[k] - 1.5 * s && c[k] <= near.1[k] + 1.5 * s,
                "{c:?} far from the change"
            );
        }
    }
    // An invalidated region, the same.
    rc.invalidate(near);
    let plan = frame(&mut rc, Vec::new(), camera);
    assert!(plan.priority > 0);
    // A camera move: the probes that left are invalidated and their new ones traced first.
    let plan = frame(&mut rc, Vec::new(), at(1.5, 0.5, 0.5));
    assert!(!plan.invalidated.is_empty());
    assert_eq!(plan.priority as usize, plan.invalidated.len().min(300));
}

// ----- the GPU -----

#[test]
fn the_gpu_matches_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let mut cache = SurfaceCache::new(small());
    let (_, lighting) = props(&mut cache, [0.0; 3]);
    let mut rc = RadianceCache::new(probes(8, 0.5, 1 << 20));
    let mut sc_twin = CpuSurfaceCache::new(&cache);
    let mut rc_twin = CpuRadianceCache::new(&rc);
    let mut sc_gpu = SurfaceCacheGpu::new(&device, r.shaders(), &cache).expect("gpu");
    let mut rc_gpu = RadianceCacheGpu::new(&device, r.shaders(), &rc).expect("gpu");
    // Four frames, the camera moving so windows scroll and the bounce reads the probes.
    for i in 0..4 {
        let camera = eye().offset(Vec3::new(0.75 * i as f32, 0.0, 0.0));
        let plan = cache.plan(camera);
        let rplan = rc.plan(&plan);
        rc_twin.begin_frame(&rplan);
        sc_twin.apply_with(&cache, &plan, &lighting, Some(&rc_twin));
        rc_twin.apply(&cache, &plan, &rplan, &sc_twin, &lighting);
        rc_gpu
            .update(&device, &mut sc_gpu, &cache, &plan, &lighting, &rplan, None)
            .expect("update");
    }
    assert!(device.take_validation_errors().is_empty());
    let got = rc_gpu.read(&device).unwrap();
    let want = rc_twin.words();
    let total = rc.settings().total() as usize;
    // States exactly; texels within 1% or 0.05 nits (the driver's rounding of the same f32
    // operations, then RGB9E5's 9 bits). A ray grazing an edge can step past it on one and not
    // the other: up to 1% of texels may differ more.
    let (mut texels, mut off, mut worst) = (0usize, 0usize, 0.0f32);
    for slot in 0..total {
        assert_eq!(got[slot], want[slot], "state of {slot}");
        if want[slot] != 1 {
            continue;
        }
        for t in 0..64 {
            let i = total + slot * 64 + t;
            let (g, w) = (unpack_rgb9e5(got[i]), unpack_rgb9e5(want[i]));
            texels += 1;
            let e = (0..3)
                .map(|k| (g[k] - w[k]).abs() / w[k].abs().max(5.0))
                .fold(0.0, f32::max);
            if e > 0.01 {
                off += 1;
            } else {
                worst = worst.max(e);
            }
        }
    }
    let surface = sc_gpu.read_radiance(&device).unwrap();
    let mut sc_off = 0;
    let mut sc_lit = 0;
    for (g, w) in surface.iter().zip(sc_twin.radiance()) {
        if w[3] == 0.0 {
            continue;
        }
        sc_lit += 1;
        if (0..3).any(|k| (g[k] - w[k]).abs() / w[k].abs().max(5.0) > 0.01) {
            sc_off += 1;
        }
    }
    eprintln!(
        "probes: {texels} texels, {off} apart, worst within {worst:.4}; surface cache: {sc_lit} lit texels, {sc_off} apart"
    );
    assert!(texels > 10_000, "{texels}");
    assert!(off * 100 <= texels, "{off} of {texels} apart");
    assert!(sc_off * 100 <= sc_lit, "{sc_off} of {sc_lit} apart");
    sc_gpu.destroy(&device);
    rc_gpu.destroy(&device);
}

struct Rig {
    device: Device,
    r: euc_renderer::Renderer,
    lighting: euc_lighting::LightingHandle,
}

fn rig() -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let feature = LightingFeature::new();
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).expect("lighting feature");
    Some(Rig {
        device,
        r,
        lighting,
    })
}

fn render(rig: &mut Rig) -> Vec<String> {
    let view = euc_renderer::View::perspective(euc_renderer::ViewId(0), eye(), 1.0, 64, 64);
    let report = rig
        .r
        .render(&euc_renderer::FrameInput {
            views: &[view],
            time: 0.0,
        })
        .expect("render");
    report
        .passes
        .into_iter()
        .map(|p| p.rsplit('/').next().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn the_feature_runs_the_radiance_cache_with_the_surface_cache() {
    let Some(mut rig) = rig() else {
        return;
    };
    let screen = LightingSettings {
        gi_method: GiMethod::Screen,
        surface_cache: false,
        sdf_clipmap_resolution: 32,
        radiance_cache_probes: 8,
        radiance_cache_update_probes: 512,
        ..LightingSettings::default()
    };
    let sdf = LightingSettings {
        surface_cache: true,
        ..screen
    };
    let mesh = rig
        .lighting
        .add_gi_mesh(box_desc([3.0, 0.1, 3.0], [0.5; 3], [0.0; 3]))
        .unwrap();
    rig.lighting
        .set_gi_instance(
            1,
            GiInstance {
                mesh,
                position: at(0.0, -0.1, 0.0),
                rotation: Quat::IDENTITY,
                scale: 1.0,
            },
        )
        .unwrap();
    rig.lighting.set_settings(screen);
    let passes = render(&mut rig);
    assert!(
        !passes.iter().any(|p| p == RADIANCE_CACHE_UPDATE_PASS),
        "{passes:?}"
    );
    rig.lighting.set_settings(sdf);
    rig.lighting.set_sky(euc_lighting::SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [500.0; 3],
        lower_hemisphere_color: [50.0; 3],
    });
    for _ in 0..5 {
        let passes = render(&mut rig);
        assert_eq!(
            passes
                .iter()
                .filter(|p| *p == RADIANCE_CACHE_UPDATE_PASS)
                .count(),
            1,
            "{passes:?}"
        );
    }
    assert!(rig.device.take_validation_errors().is_empty());
    let stats = rig.lighting.radiance_cache_stats();
    assert_eq!(stats.frames, 5);
    assert_eq!(stats.probes, 4 * 512);
    assert_eq!(stats.stale, 0, "{stats:?}");
    let words = rig.lighting.read_radiance_cache(&rig.device).unwrap();
    let valid = words[..2048].iter().filter(|&&w| w == 1).count();
    assert!(valid > 1000, "{valid}");
    let clip = rig.lighting.sdf_clipmap_stats();
    assert!(clip.composed_total > 0 && clip.bytes > 0, "{clip:?}");
    // On a page the two tool reads refuse to wait (RHI-35): the cache read says so, and the
    // pass timings come back empty.
    rig.device.simulate_page(true);
    let refused = rig.lighting.read_radiance_cache(&rig.device).unwrap_err();
    assert!(
        matches!(
            refused,
            euc_lighting::LightingError::Rhi(euc_rhi::RhiError::WouldBlock(_))
        ),
        "{refused}"
    );
    assert!(rig.lighting.pass_timings(&rig.device).is_empty());
}

// ----- cost -----

#[test]
fn measure_radiance_cache_update() {
    let _bench = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    for tier in [QualityTier::Medium, QualityTier::High] {
        let preset = LightingSettings::for_tier(tier);
        let mut cache = SurfaceCache::new(SurfaceCacheSettings::from_lighting(&preset));
        let (_, lighting) = props(&mut cache, [0.0; 3]);
        // The preset's probes, with a lavapipe-sized budget: the time scales with probes.
        let budget = 1024;
        let mut rc = RadianceCache::new(RadianceCacheSettings {
            update_probes: budget,
            ..RadianceCacheSettings::from_lighting(&preset)
        });
        let mut sc_gpu = SurfaceCacheGpu::new(&device, r.shaders(), &cache).expect("gpu");
        let mut rc_gpu = RadianceCacheGpu::new(&device, r.shaders(), &rc).expect("gpu");
        let timer = euc_lighting::timing::GpuTimer::new(&device);
        let mut times = Vec::new();
        for i in 0..4 {
            let plan = cache.plan(eye());
            let rplan = rc.plan(&plan);
            rc_gpu
                .update(
                    &device,
                    &mut sc_gpu,
                    &cache,
                    &plan,
                    &lighting,
                    &rplan,
                    (i > 0).then_some(&timer),
                )
                .unwrap();
            if i > 0 {
                times.push(timer.read(&device));
            }
        }
        eprintln!(
            "radiance cache {tier:?} on {} (timestamps {}): {budget} probes a frame of {}, {:?} (GPU ms a pass)",
            device.info().name,
            timer.enabled(),
            rc.settings().total(),
            times
        );
        sc_gpu.destroy(&device);
        rc_gpu.destroy(&device);
    }
}

#[test]
fn measure_sdf_clipmap_compose() {
    let _bench = euc_verify_harness::bench::exclusive();
    for tier in [QualityTier::Medium, QualityTier::High] {
        let preset = LightingSettings::for_tier(tier);
        let mut cache = SurfaceCache::new(SurfaceCacheSettings::from_lighting(&preset));
        // A street of boxes: 200 instances over 100 m.
        let mesh = cache
            .add_mesh(box_desc([1.0, 1.5, 1.0], [0.5; 3], [0.0; 3]))
            .unwrap();
        for i in 0..200u64 {
            let x = (i % 20) as f64 * 5.0 - 50.0;
            let z = (i / 20) as f64 * 5.0 - 25.0;
            cache
                .set_instance(
                    i,
                    GiInstance {
                        mesh,
                        position: at(x, 1.5, z),
                        rotation: Quat::IDENTITY,
                        scale: 1.0,
                    },
                )
                .unwrap();
        }
        let start = std::time::Instant::now();
        cache.plan(at(0.0, 1.5, 0.0));
        let full = start.elapsed();
        let cells = cache.clipmap().stats().composed_cells;
        // Then a camera at 300 km/h (1.4 m a frame at 60 Hz) and one box moving.
        let mut per_frame = Vec::new();
        for f in 1..=10 {
            cache
                .set_instance(
                    7,
                    GiInstance {
                        mesh,
                        position: at(-15.0 + 0.1 * f as f64, 1.5, -25.0),
                        rotation: Quat::IDENTITY,
                        scale: 1.0,
                    },
                )
                .unwrap();
            let start = std::time::Instant::now();
            cache.plan(at(1.4 * f as f64, 1.5, 0.0));
            per_frame.push((
                start.elapsed().as_secs_f64() * 1e3,
                cache.clipmap().stats().composed_cells,
            ));
        }
        eprintln!(
            "clipmap {tier:?}: 200 instances, full compose {cells} cells in {:.1} ms; per frame (ms, cells) {per_frame:.2?}; {:?}",
            full.as_secs_f64() * 1e3,
            cache.clipmap().stats()
        );
    }
}

/// The clipmap's point: a scene of many instances, where LGT-09's walk grew linearly.
#[test]
fn measure_trace_with_many_instances() {
    let _bench = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let preset = LightingSettings::for_tier(QualityTier::Medium);
    let mut cache = SurfaceCache::new(SurfaceCacheSettings {
        update_texels: 8192,
        ..SurfaceCacheSettings::from_lighting(&preset)
    });
    let ground = cache
        .add_mesh(box_desc([40.0, 0.1, 40.0], [0.5; 3], [0.0; 3]))
        .unwrap();
    cache
        .set_instance(
            1000,
            GiInstance {
                mesh: ground,
                position: at(0.0, -0.1, 0.0),
                rotation: Quat::IDENTITY,
                scale: 1.0,
            },
        )
        .unwrap();
    let mesh = cache
        .add_mesh(box_desc([0.8, 1.5, 0.8], [0.6; 3], [0.0; 3]))
        .unwrap();
    for i in 0..400u64 {
        let x = (i % 20) as f64 * 3.5 - 33.25;
        let z = (i / 20) as f64 * 3.5 - 33.25;
        cache
            .set_instance(
                i,
                GiInstance {
                    mesh,
                    position: at(x, 1.5, z),
                    rotation: Quat::IDENTITY,
                    scale: 1.0,
                },
            )
            .unwrap();
    }
    let lighting = CacheLighting {
        sun: Some(sun(Vec3::new(0.4, 0.8, 0.45), 20_000.0)),
        sky: ([400.0, 500.0, 700.0], [40.0, 40.0, 40.0]),
        lights: Vec::new(),
    };
    let mut gpu = SurfaceCacheGpu::new(&device, r.shaders(), &cache).expect("gpu");
    let eye = at(0.0, 1.7, 0.0);
    for _ in 0..40 {
        let plan = cache.plan(eye);
        gpu.update(&device, &cache, &plan, &lighting).unwrap();
    }
    let timer = euc_lighting::timing::GpuTimer::new(&device);
    let mut times = Vec::new();
    for _ in 0..3 {
        let plan = cache.plan(eye);
        gpu.update_timed(&device, &cache, &plan, &lighting, Some(&timer))
            .unwrap();
        times.push((timer.read(&device), plan.texels));
    }
    eprintln!(
        "surface cache trace, 401 instances (a 20 × 20 street on a ground slab), Medium on {}: {times:?} (GPU ms a pass, texels a frame)",
        device.info().name
    );
    gpu.destroy(&device);
}
