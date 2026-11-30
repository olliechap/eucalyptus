//! SDF GI's surface cache (LGT-09): capture, residency, the schedule, the CPU twin's lighting
//! against analytic answers, the GPU against the twin, goldens at the Medium and High presets,
//! the feature running the cache only when it is on, and the update's GPU time.
//!
//! Scenes are boxes made here: an analytic distance field quantised as LGT-08's step stores
//! one, cards on the faces as LGT-29's step places them. No game content.
//!
//! The goldens are the GPU's radiance atlas tonemapped, checked on a software driver by FLIP
//! (mean at most 0.01, POST-03's ceiling for an engine golden); after an intended change, bless
//! them with `EUC_LIGHTING_BLESS=1 cargo test -p euc_lighting --test surface_cache goldens`
//! and review the PNGs.

use euc_lighting::surface_cache::{
    capture_cards, CacheLighting, CardTexel, CpuSurfaceCache, FramePlan, GiInstance, GiMeshDesc,
    GiMeshId, ResidentCard, SurfaceCache, SurfaceCacheSettings,
};
use euc_lighting::{
    CardAxis, GiMethod, LightDesc, LightingFeature, LightingSettings, MeshCard, MeshCards, MeshSdf,
    SunState, SurfaceCacheGpu, SURFACE_CACHE_COMBINE_PASS, SURFACE_CACHE_LIGHT_PASS,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::QualityTier;
use euc_rhi::Device;
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const PI: f32 = std::f32::consts::PI;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ----- boxes -----

/// A box's eight corners and twelve outward-wound triangles.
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
        1, 3, 7, 1, 7, 5, // +x
        0, 4, 6, 0, 6, 2, // -x
        2, 6, 7, 2, 7, 3, // +y
        0, 1, 5, 0, 5, 4, // -y
        4, 5, 7, 4, 7, 6, // +z
        0, 2, 3, 0, 3, 1, // -z
    ];
    (p, idx)
}

fn box_distance(h: [f32; 3], p: [f32; 3]) -> f32 {
    let q = [0, 1, 2].map(|k| p[k].abs() - h[k]);
    let outside = q.map(|v| v.max(0.0));
    (outside[0] * outside[0] + outside[1] * outside[1] + outside[2] * outside[2]).sqrt()
        + q[0].max(q[1]).max(q[2]).min(0.0)
}

/// The box's field as LGT-08 stores one: bricks of 8³ samples over 7 cells, R8 snorm within a
/// band of 4 voxels, bricks beyond the band empty with their side and a lower bound.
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

/// Cards on the faces, as LGT-29 places them for a box: each the tight box of its face.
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

fn place(cache: &mut SurfaceCache, key: u64, mesh: GiMeshId, pos: WorldPos) {
    cache
        .set_instance(
            key,
            GiInstance {
                mesh,
                position: pos,
                rotation: Quat::IDENTITY,
                scale: 1.0,
            },
        )
        .expect("instance");
}

/// A point light of `candela` in `color`.
fn lamp(position: WorldPos, color: [f32; 3], candela: f32, range_m: f32) -> LightDesc {
    let mut l = LightDesc::point(position, 0.0, range_m);
    l.color = color;
    l.intensity = candela;
    l
}

fn settings(budget_mb: u32, update_texels: u32) -> SurfaceCacheSettings {
    SurfaceCacheSettings {
        budget_mb,
        update_texels,
        lod_bias: 0,
        bounce_rays: 8,
        lod_distance_m: 16.0,
        ..SurfaceCacheSettings::default()
    }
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

/// The atlas texel of `key`'s `axis` card at a fraction `(fu, fv)` across it.
fn texel(cache: &SurfaceCache, key: u64, axis: CardAxis, fu: f32, fv: f32) -> usize {
    let c = card(cache, key, axis);
    let i = ((fu * c.size[0] as f32) as u32).min(c.size[0] - 1);
    let j = ((fv * c.size[1] as f32) as u32).min(c.size[1] - 1);
    ((c.at[1] + j) * cache.atlas_size()[0] + c.at[0] + i) as usize
}

fn card(cache: &SurfaceCache, key: u64, axis: CardAxis) -> ResidentCard {
    *cache
        .cards()
        .iter()
        .find(|c| c.instance == key && c.axis == axis)
        .expect("resident")
}

/// Runs `frames` plans on the twin.
fn run_twin(
    cache: &mut SurfaceCache,
    twin: &mut CpuSurfaceCache,
    camera: WorldPos,
    lighting: &CacheLighting,
    frames: u32,
) -> Vec<FramePlan> {
    (0..frames)
        .map(|_| {
            let plan = cache.plan(camera);
            twin.apply(cache, &plan, lighting);
            plan
        })
        .collect()
}

// ----- capture, residency, schedule -----

#[test]
fn a_box_captures_full_cards() {
    let h = [1.0, 0.5, 0.25];
    let (p, idx) = box_mesh(h);
    let cards = box_cards(h, 8.0);
    let n = idx.len() / 3;
    let albedo: Vec<[f32; 3]> = (0..n).map(|t| [t as f32 / 12.0, 0.5, 0.25]).collect();
    let captures = capture_cards(&p, &idx, &albedo, &vec![[0.0; 3]; n], &cards).unwrap();
    assert_eq!(captures.len(), 6);
    for (card, capture) in cards.cards.iter().zip(&captures) {
        assert_eq!(capture.size, card.resolution());
        for t in &capture.texels {
            assert!(t.valid, "{:?}", card.axis);
            assert_eq!(t.normal, card.axis.dir(), "{:?}", card.axis);
            assert_eq!(t.depth, 0.0);
            // The texel's colour is one of the two triangles of its face.
            let face = card.axis.index();
            assert!(
                t.albedo[0] == (face * 2) as f32 / 12.0
                    || t.albedo[0] == (face * 2 + 1) as f32 / 12.0,
                "{:?}: {:?}",
                card.axis,
                t.albedo
            );
        }
    }
    // Inconsistent inputs are refused.
    assert!(capture_cards(&p, &idx, &albedo[1..], &vec![[0.0; 3]; n], &cards).is_err());
    assert!(capture_cards(&p, &idx[1..], &albedo, &vec![[0.0; 3]; n], &cards).is_err());
    // A card whose box holds nothing sees nothing.
    let mut empty = cards.clone();
    empty.cards[0].obb_min = [5.0, 5.0, 5.0];
    empty.cards[0].obb_max = [5.0, 6.0, 6.0];
    let captures = capture_cards(&p, &idx, &albedo, &vec![[0.0; 3]; n], &empty).unwrap();
    assert!(captures[0].texels.iter().all(|t| *t == CardTexel::EMPTY));
}

/// A row of boxes along x, `spacing` apart, from the camera at the origin.
fn row(cache: &mut SurfaceCache, count: u64, spacing: f64) -> GiMeshId {
    let mesh = cache
        .add_mesh(box_desc([4.0, 4.0, 4.0], [0.5; 3], [0.0; 3]))
        .unwrap();
    for i in 0..count {
        place(cache, i, mesh, at(spacing * (i as f64 + 1.0), 0.0, 0.0));
    }
    mesh
}

fn assert_disjoint_and_inside(cache: &SurfaceCache) {
    let [w, h] = cache.atlas_size();
    let cards = cache.cards();
    for (i, a) in cards.iter().enumerate() {
        assert!(
            a.at[0] + a.size[0] <= w && a.at[1] + a.size[1] <= h,
            "{a:?}"
        );
        for b in &cards[i + 1..] {
            let apart = a.at[0] + a.size[0] <= b.at[0]
                || b.at[0] + b.size[0] <= a.at[0]
                || a.at[1] + a.size[1] <= b.at[1]
                || b.at[1] + b.size[1] <= a.at[1];
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn residency_is_nearest_first_within_the_budget() {
    // A box of 8 m at 4 texels a metre: six 32² cards, 6,144 texels; a 256² atlas (the
    // smallest) holds ten at full resolution.
    let mut cache = SurfaceCache::new(settings(1, 1 << 20));
    assert_eq!(cache.atlas_size(), [256, 256]);
    row(&mut cache, 40, 2.0);
    cache.plan(WorldPos::ORIGIN);
    assert_disjoint_and_inside(&cache);
    let stats = cache.stats();
    assert_eq!(stats.instances, 40);
    // The nearest are resident at level 0 (within 16 m), the next ones coarser.
    assert_eq!(card(&cache, 0, CardAxis::PosX).level, 0);
    let levels: Vec<u32> = (0..40)
        .map(|k| {
            cache
                .cards()
                .iter()
                .find(|c| c.instance == k)
                .map_or(u32::MAX, |c| c.level)
        })
        .collect();
    assert!(
        levels.windows(2).all(|w| w[0] <= w[1]),
        "nearer instances are never coarser: {levels:?}"
    );
    // Something was dropped (40 boxes do not fit), and it was the farthest.
    assert!(stats.dropped_cards > 0, "{stats:?}");
    assert_eq!(*levels.last().unwrap(), u32::MAX);
    assert_eq!(
        stats.resident_cards as usize + stats.dropped_cards as usize,
        40 * 6
    );
    assert!(stats.used_texels <= stats.atlas_texels);
    // A frame later nothing moves: no uploads.
    let plan = cache.plan(WorldPos::ORIGIN);
    assert!(plan.uploads.is_empty(), "{:?}", plan.uploads);
    // Walking to the far end: the far boxes take the near ones' room.
    let far = at(80.0, 0.0, 0.0);
    cache.plan(far);
    assert_disjoint_and_inside(&cache);
    assert_eq!(card(&cache, 39, CardAxis::PosX).level, 0);
}

#[test]
fn levels_follow_distance_with_hysteresis() {
    let mut cache = SurfaceCache::new(settings(64, 1 << 20));
    let mesh = cache
        .add_mesh(box_desc([4.0, 4.0, 4.0], [0.5; 3], [0.0; 3]))
        .unwrap();
    place(&mut cache, 7, mesh, at(10.0, 0.0, 0.0));
    let level = |cache: &SurfaceCache| card(cache, 7, CardAxis::PosX).level;
    cache.plan(WorldPos::ORIGIN);
    assert_eq!(level(&cache), 0);
    assert_eq!(card(&cache, 7, CardAxis::PosX).size, [32, 32]);
    // 20 m: past 16 m but within the 25% hysteresis: it stays.
    cache.plan(at(-10.0, 0.0, 0.0));
    assert_eq!(level(&cache), 0);
    // 30 m: a level coarser, half the texels a side.
    cache.plan(at(-20.0, 0.0, 0.0));
    assert_eq!(level(&cache), 1);
    assert_eq!(card(&cache, 7, CardAxis::PosX).size, [16, 16]);
    // Back to 14 m: within the hysteresis of level 1's edge, it stays; at 5 m it returns.
    cache.plan(at(-4.0, 0.0, 0.0));
    assert_eq!(level(&cache), 1);
    cache.plan(at(5.0, 0.0, 0.0));
    assert_eq!(level(&cache), 0);
    // Far away, cards stop at 4 texels a side.
    cache.plan(at(-100_000.0, 0.0, 0.0));
    assert_eq!(card(&cache, 7, CardAxis::PosX).size, [4, 4]);
    // The bias halves every card.
    let mut biased = SurfaceCache::new(SurfaceCacheSettings {
        lod_bias: 1,
        ..settings(64, 1 << 20)
    });
    let mesh = biased
        .add_mesh(box_desc([4.0, 4.0, 4.0], [0.5; 3], [0.0; 3]))
        .unwrap();
    place(&mut biased, 7, mesh, at(10.0, 0.0, 0.0));
    biased.plan(WorldPos::ORIGIN);
    assert_eq!(card(&biased, 7, CardAxis::PosX).size, [16, 16]);
}

fn layout_hash(cache: &SurfaceCache) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for c in cache.cards() {
        for v in [
            c.instance,
            c.axis.index() as u64,
            u64::from(c.at[0]),
            u64::from(c.at[1]),
            u64::from(c.size[0]),
            u64::from(c.size[1]),
            u64::from(c.level),
        ] {
            for b in v.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    h
}

#[test]
fn the_layout_is_deterministic_for_a_scene() {
    let build = |reverse: bool| {
        let mut cache = SurfaceCache::new(settings(1, 1 << 20));
        let small = [0.5f32, 0.5, 0.5];
        let big = [2.0f32, 1.0, 3.0];
        let (a, b) = if reverse {
            let b = cache.add_mesh(box_desc(big, [0.5; 3], [0.0; 3])).unwrap();
            let a = cache.add_mesh(box_desc(small, [0.5; 3], [0.0; 3])).unwrap();
            (a, b)
        } else {
            let a = cache.add_mesh(box_desc(small, [0.5; 3], [0.0; 3])).unwrap();
            let b = cache.add_mesh(box_desc(big, [0.5; 3], [0.0; 3])).unwrap();
            (a, b)
        };
        let mut keys: Vec<u64> = (0..30).collect();
        if reverse {
            keys.reverse();
        }
        for k in keys {
            let mesh = if k % 3 == 0 { b } else { a };
            let x = (k as f64 * 7.3) % 50.0 - 25.0;
            let z = (k as f64 * 3.1) % 40.0 - 20.0;
            place(&mut cache, k, mesh, at(x, 0.0, z));
        }
        cache.plan(at(1.0, 2.0, 3.0));
        cache.plan(at(30.0, 2.0, 3.0));
        cache
    };
    let a = build(false);
    let b = build(true);
    assert_eq!(a.cards(), b.cards());
    assert_disjoint_and_inside(&a);
    let hash = layout_hash(&a);
    eprintln!("layout hash {hash:#018x}, {} cards", a.cards().len());
    assert_eq!(hash, 0x75a4_7095_c20d_b051, "the pinned layout");
}

#[test]
fn updates_stay_within_the_budget_and_every_card_is_lit() {
    let budget = 20_000u32;
    let mut cache = SurfaceCache::new(settings(16, budget));
    row(&mut cache, 6, 10.0);
    let first = cache.plan(WorldPos::ORIGIN);
    let total: u64 = cache
        .cards()
        .iter()
        .map(|c| u64::from(c.size[0]) * u64::from(c.size[1]))
        .sum();
    assert!(first.texels <= u64::from(budget));
    assert_eq!(first.uploads.len(), cache.cards().len());
    let mut lit_at = vec![None; cache.cards().len()];
    let frames = total.div_ceil(u64::from(budget)) + 1;
    for i in &first.updates {
        lit_at[*i] = Some(1);
    }
    for f in 2..=frames + 6 {
        let plan = cache.plan(WorldPos::ORIGIN);
        assert!(plan.texels <= u64::from(budget), "{}", plan.texels);
        assert!(!plan.updates.is_empty());
        // Tiles cover exactly the updated cards.
        let tiles: u64 = plan
            .updates
            .iter()
            .map(|&i| {
                let c = cache.cards()[i];
                u64::from(c.size[0].div_ceil(8) * c.size[1].div_ceil(8))
            })
            .sum();
        assert_eq!(plan.tiles.len() as u64, tiles);
        for i in &plan.updates {
            lit_at[*i].get_or_insert(f);
        }
    }
    for (i, l) in lit_at.iter().enumerate() {
        assert!(
            l.is_some_and(|l| l <= frames),
            "card {i} first lit at {l:?}"
        );
    }
}

// ----- the twin's light -----

/// The twin's radiance and irradiance at a texel.
fn rgb(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}

fn close(a: f32, b: f32, rel: f32) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-3)
}

/// A floor 6 m across, its top at y = 0.
fn floor(cache: &mut SurfaceCache, key: u64, albedo: f32) {
    let mesh = cache
        .add_mesh(box_desc([3.0, 0.1, 3.0], [albedo; 3], [0.0; 3]))
        .unwrap();
    place(cache, key, mesh, at(0.0, -0.1, 0.0));
}

#[test]
fn a_lone_floor_gets_lambert_sun() {
    let mut cache = SurfaceCache::new(settings(16, 1 << 20));
    floor(&mut cache, 1, 0.6);
    let mut twin = CpuSurfaceCache::new(&cache);
    let dir = Vec3::new(0.3, 0.8, -0.2);
    let lighting = CacheLighting {
        sun: Some(sun(dir, 10_000.0)),
        ..CacheLighting::default()
    };
    run_twin(&mut cache, &mut twin, WorldPos::ORIGIN, &lighting, 1);
    let cos = dir.normalize_or_zero().y;
    let albedo = (0.6f32 * 255.0).round() / 255.0;
    let want = albedo * 10_000.0 * cos / PI;
    for (fu, fv) in [(0.5, 0.5), (0.1, 0.9), (0.9, 0.2)] {
        let t = texel(&cache, 1, CardAxis::PosY, fu, fv);
        let r = twin.radiance()[t];
        assert!(close(r[1], want, 0.01), "{r:?} against {want}");
        assert_eq!(r[3], 1.0);
        let (direct, indirect) = twin.irradiance();
        assert!(close(direct[t][0], 10_000.0 * cos, 1e-4));
        assert_eq!(rgb(indirect[t]), [0.0; 3]);
    }
    // The bottom faces away from the sun and sees no sky: black.
    let t = texel(&cache, 1, CardAxis::NegY, 0.5, 0.5);
    assert_eq!(rgb(twin.radiance()[t]), [0.0; 3]);
}

#[test]
fn a_box_shadows_the_floor_under_it() {
    let mut cache = SurfaceCache::new(settings(16, 1 << 20));
    floor(&mut cache, 1, 0.5);
    let slab = cache
        .add_mesh(box_desc([0.75, 0.1, 0.75], [0.5; 3], [0.0; 3]))
        .unwrap();
    // Over the floor's middle, a metre up.
    place(&mut cache, 2, slab, at(0.0, 1.0, 0.0));
    let mut twin = CpuSurfaceCache::new(&cache);
    let lighting = CacheLighting {
        sun: Some(sun(Vec3::new(0.0, 1.0, 0.0), 10_000.0)),
        ..CacheLighting::default()
    };
    run_twin(&mut cache, &mut twin, WorldPos::ORIGIN, &lighting, 1);
    let (direct, _) = twin.irradiance();
    // Under the slab's middle: in shadow. A metre and a half out: in the sun.
    assert_eq!(direct[texel(&cache, 1, CardAxis::PosY, 0.5, 0.5)][1], 0.0);
    assert!(close(
        direct[texel(&cache, 1, CardAxis::PosY, 0.1, 0.1)][1],
        10_000.0,
        1e-4
    ));
    // The slab's top is lit, its bottom is not.
    assert!(direct[texel(&cache, 2, CardAxis::PosY, 0.5, 0.5)][1] > 9_999.0);
    assert_eq!(direct[texel(&cache, 2, CardAxis::NegY, 0.5, 0.5)][1], 0.0);
}

#[test]
fn the_sky_lights_an_open_floor() {
    let mut cache = SurfaceCache::new(settings(16, 1 << 20));
    floor(&mut cache, 1, 0.8);
    let mut twin = CpuSurfaceCache::new(&cache);
    let sky = [1000.0, 1200.0, 1500.0];
    let lighting = CacheLighting {
        sky: (sky, [0.0; 3]),
        ..CacheLighting::default()
    };
    run_twin(&mut cache, &mut twin, WorldPos::ORIGIN, &lighting, 3);
    let albedo = (0.8f32 * 255.0).round() / 255.0;
    let t = texel(&cache, 1, CardAxis::PosY, 0.5, 0.5);
    for (k, l) in sky.iter().enumerate() {
        let r = twin.radiance()[t][k];
        assert!(close(r, albedo * l, 0.03), "{k}: {r}");
    }
}

#[test]
fn a_lit_wall_bounces_onto_the_floor() {
    let lighting = CacheLighting {
        // Low from -x: it lights the wall's face toward -x, and the floor at a grazing angle.
        sun: Some(sun(Vec3::new(-1.0, 0.25, 0.0), 10_000.0)),
        ..CacheLighting::default()
    };
    let run = |wall: bool| {
        let mut cache = SurfaceCache::new(settings(16, 1 << 20));
        floor(&mut cache, 1, 0.5);
        if wall {
            let mesh = cache
                .add_mesh(box_desc([0.1, 1.5, 3.0], [0.9; 3], [0.0; 3]))
                .unwrap();
            place(&mut cache, 2, mesh, at(2.0, 1.5, 0.0));
        }
        let mut twin = CpuSurfaceCache::new(&cache);
        run_twin(&mut cache, &mut twin, WorldPos::ORIGIN, &lighting, 4);
        // Floor texels half a metre from the wall.
        let t = texel(&cache, 1, CardAxis::PosY, 0.75, 0.5);
        (twin.irradiance().1[t], cache)
    };
    let (with, _) = run(true);
    let (without, _) = run(false);
    assert_eq!(rgb(without), [0.0; 3]);
    // The wall's lit face sends a good share of its light to the floor beside it.
    assert!(with[0] > 500.0, "{with:?}");
}

#[test]
fn point_and_spot_lights_light_cards() {
    let mut cache = SurfaceCache::new(settings(16, 1 << 20));
    floor(&mut cache, 1, 0.5);
    let mut twin = CpuSurfaceCache::new(&cache);
    let lamp = lamp(at(0.0, 2.0, 0.0), [1.0, 0.5, 0.25], 1000.0, 10.0);
    let lighting = CacheLighting {
        lights: vec![lamp],
        ..CacheLighting::default()
    };
    run_twin(&mut cache, &mut twin, WorldPos::ORIGIN, &lighting, 1);
    let t = texel(&cache, 1, CardAxis::PosY, 0.5, 0.5);
    let c = card(&cache, 1, CardAxis::PosY);
    // The texel's centre, a little off the floor's middle.
    let i = (t as u32 % cache.atlas_size()[0]) - c.at[0];
    let j = (t as u32 / cache.atlas_size()[0]) - c.at[1];
    let x = -3.0 + (i as f32 + 0.5) / c.size[1] as f32 * 6.0;
    let z = -3.0 + (j as f32 + 0.5) / c.size[0] as f32 * 6.0;
    let (dx, dz) = (z, x);
    let d2 = dx * dx + dz * dz + 4.0;
    let ratio = d2 / 100.0;
    let window = (1.0 - ratio * ratio).clamp(0.0, 1.0);
    let cos = 2.0 / d2.sqrt();
    let want = 1000.0 * window * window / d2 * cos;
    let got = twin.irradiance().0[t];
    assert!(close(got[0], want, 1e-3), "{got:?} against {want}");
    assert!(close(got[1], want * 0.5, 1e-3));
    // A spot light pointing away from the floor lights none of it.
    let up = LightDesc::spot(
        at(0.0, 2.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        5000.0,
        10.0,
        0.3,
        0.5,
    );
    let lighting = CacheLighting {
        lights: vec![up],
        ..CacheLighting::default()
    };
    let mut twin = CpuSurfaceCache::new(&cache);
    let mut fresh = SurfaceCache::new(settings(16, 1 << 20));
    floor(&mut fresh, 1, 0.5);
    run_twin(&mut fresh, &mut twin, WorldPos::ORIGIN, &lighting, 1);
    assert_eq!(rgb(twin.irradiance().0[t]), [0.0; 3]);
}

// ----- the GPU -----

/// The generic test scene: a floor, two walls, a block, a glowing slab over the floor, under
/// the sun, the sky and a lamp.
fn room(cache: &mut SurfaceCache) -> CacheLighting {
    floor(cache, 1, 0.7);
    let back = cache
        .add_mesh(box_desc([3.0, 1.25, 0.1], [0.7, 0.25, 0.2], [0.0; 3]))
        .unwrap();
    place(cache, 2, back, at(0.0, 1.25, -3.1));
    let side = cache
        .add_mesh(box_desc([0.1, 1.25, 3.0], [0.2, 0.6, 0.25], [0.0; 3]))
        .unwrap();
    place(cache, 3, side, at(-3.1, 1.25, 0.0));
    let block = cache
        .add_mesh(box_desc([0.5, 0.5, 0.5], [0.6; 3], [0.0; 3]))
        .unwrap();
    place(cache, 4, block, at(0.8, 0.5, 0.4));
    let slab = cache
        .add_mesh(box_desc([0.6, 0.05, 0.6], [0.8; 3], [40.0, 30.0, 10.0]))
        .unwrap();
    cache
        .set_instance(
            5,
            GiInstance {
                mesh: slab,
                position: at(-1.2, 1.4, -1.0),
                rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.5),
                scale: 1.0,
            },
        )
        .unwrap();
    let lamp = lamp(at(1.5, 1.2, -1.5), [1.0, 0.7, 0.4], 3000.0, 6.0);
    CacheLighting {
        sun: Some(sun(Vec3::new(0.4, 0.8, 0.45), 20_000.0)),
        sky: ([400.0, 500.0, 700.0], [40.0, 40.0, 40.0]),
        lights: vec![lamp],
    }
}

/// The camera the room is planned from: inside it, so every card is at level 0.
fn eye() -> WorldPos {
    at(1.0, 1.5, 1.5)
}

#[test]
fn the_gpu_matches_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let mut cache = SurfaceCache::new(SurfaceCacheSettings {
        bounce_rays: 4,
        ..settings(16, 1 << 20)
    });
    let lighting = room(&mut cache);
    let mut twin = CpuSurfaceCache::new(&cache);
    let mut gpu = SurfaceCacheGpu::new(&device, r.shaders(), &cache).expect("gpu");
    for _ in 0..4 {
        let plan = cache.plan(eye());
        twin.apply(&cache, &plan, &lighting);
        gpu.update(&device, &cache, &plan, &lighting)
            .expect("update");
    }
    assert!(device.take_validation_errors().is_empty());
    let got = gpu.read_radiance(&device).unwrap();
    let want = twin.radiance();
    let (gd, gi) = gpu.read_irradiance(&device).unwrap();
    let (wd, wi) = twin.irradiance();
    // Every lit texel: the same validity, and radiance within 1% (f16 storage, and the
    // driver's own rounding of the same f32 operations) or 0.05 nits. A sphere-traced hit
    // sits on a step, so a ray grazing an edge can land a step apart on the two and hit
    // another card texel, or miss: up to 1% of texels may differ by more.
    let mut lit = 0usize;
    let mut off = 0usize;
    let mut worst = 0.0f32;
    for c in cache.cards() {
        for j in 0..c.size[1] {
            for i in 0..c.size[0] {
                let t = ((c.at[1] + j) * cache.atlas_size()[0] + c.at[0] + i) as usize;
                assert_eq!(got[t][3], want[t][3], "validity at {t}");
                if want[t][3] == 0.0 {
                    continue;
                }
                lit += 1;
                // Direct light has no stepped hits but shadow edges: hold it tighter.
                for k in 0..3 {
                    let e = (got[t][k] - want[t][k]).abs() / want[t][k].abs().max(5.0);
                    worst = worst.max(e);
                    let ed = (gd[t][k] - wd[t][k]).abs() / wd[t][k].abs().max(5.0);
                    let ei = (gi[t][k] - wi[t][k]).abs() / wi[t][k].abs().max(5.0);
                    if e > 0.01 || ed > 0.01 || ei > 0.02 {
                        off += 1;
                        break;
                    }
                }
            }
        }
    }
    eprintln!("{lit} lit texels, {off} apart, worst relative {worst:.4}");
    assert!(lit > 1000, "{lit}");
    assert!(off * 100 <= lit, "{off} of {lit} texels apart");
    gpu.destroy(&device);
}

const BLESS_ENV: &str = "EUC_LIGHTING_BLESS";

/// The used rectangle of the atlas, tonemapped: nits to display through a soft shoulder and the
/// sRGB curve.
fn atlas_image(cache: &SurfaceCache, radiance: &[[f32; 4]], exposure: f32) -> Image {
    let w = cache
        .cards()
        .iter()
        .map(|c| c.at[0] + c.size[0])
        .max()
        .unwrap();
    let h = cache
        .cards()
        .iter()
        .map(|c| c.at[1] + c.size[1])
        .max()
        .unwrap();
    let stride = cache.atlas_size()[0];
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let px = radiance[(y * stride + x) as usize];
            for c in &px[..3] {
                let v = 1.0 - (-c.max(0.0) * exposure).exp();
                let srgb = if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                rgba.push((srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            rgba.push(255);
        }
    }
    Image::new(w, h, rgba).expect("image")
}

fn against_golden(device: &Device, name: &str, image: &Image) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"));
    if std::env::var_os(BLESS_ENV).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()));
    let result = flip(&golden, image, DEFAULT_PPD, &[]).expect("flip");
    eprintln!(
        "{name}: FLIP mean {:.5}, p99 {:.4}",
        result.mean, result.p99
    );
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

#[test]
fn medium_and_high_goldens() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    for (name, tier) in [
        ("surface_cache_medium", QualityTier::Medium),
        ("surface_cache_high", QualityTier::High),
    ] {
        let preset = LightingSettings::for_tier(tier);
        assert!(preset.surface_cache);
        let mut cache = SurfaceCache::new(SurfaceCacheSettings::from_lighting(&preset));
        let lighting = room(&mut cache);
        let mut gpu = SurfaceCacheGpu::new(&device, r.shaders(), &cache).expect("gpu");
        for _ in 0..6 {
            let plan = cache.plan(eye());
            gpu.update(&device, &cache, &plan, &lighting)
                .expect("update");
        }
        assert!(device.take_validation_errors().is_empty());
        let radiance = gpu.read_radiance(&device).unwrap();
        against_golden(&device, name, &atlas_image(&cache, &radiance, 1.0 / 2000.0));
        gpu.destroy(&device);
    }
}

// ----- the feature -----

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
fn the_feature_runs_the_cache_only_when_on() {
    let Some(mut rig) = rig() else {
        return;
    };
    let screen = LightingSettings {
        gi_method: GiMethod::Screen,
        surface_cache: false,
        ..LightingSettings::default()
    };
    let sdf = LightingSettings {
        surface_cache: true,
        ..screen
    };
    // On, but no instances: nothing runs.
    rig.lighting.set_settings(sdf);
    let passes = render(&mut rig);
    assert!(
        !passes.iter().any(|p| p == SURFACE_CACHE_LIGHT_PASS),
        "{passes:?}"
    );
    // Instances, but off: nothing runs.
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
        !passes.iter().any(|p| p == SURFACE_CACHE_LIGHT_PASS),
        "{passes:?}"
    );
    assert_eq!(rig.lighting.surface_cache_stats().frames, 0);
    // On with an instance: both passes run, once a frame, and the cards are lit.
    rig.lighting.set_settings(sdf);
    rig.lighting.set_sky(euc_lighting::SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [500.0; 3],
        lower_hemisphere_color: [50.0; 3],
    });
    for _ in 0..3 {
        let passes = render(&mut rig);
        for name in [SURFACE_CACHE_LIGHT_PASS, SURFACE_CACHE_COMBINE_PASS] {
            assert_eq!(
                passes.iter().filter(|p| *p == name).count(),
                1,
                "{passes:?}"
            );
        }
    }
    let stats = rig.lighting.surface_cache_stats();
    assert_eq!(stats.frames, 3);
    assert_eq!(stats.resident_cards, 6);
    assert!(rig.device.take_validation_errors().is_empty());
    let radiance = rig.lighting.read_surface_cache(&rig.device).unwrap();
    let top = rig
        .lighting
        .surface_cache_cards()
        .into_iter()
        .find(|c| c.axis == CardAxis::PosY)
        .unwrap();
    let w = 1 << 11; // 256 MB: 2048²
    let t = ((top.at[1] + 1) * w + top.at[0] + 1) as usize;
    // The open floor under the sky: albedo × L.
    assert!(
        (radiance[t][0] - 0.5 * 500.0).abs() < 0.03 * 250.0,
        "{:?}",
        radiance[t]
    );
}

#[test]
fn measure_surface_cache_update() {
    let _bench = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    for tier in [QualityTier::Medium, QualityTier::High] {
        let preset = LightingSettings::for_tier(tier);
        let mut cache = SurfaceCache::new(SurfaceCacheSettings::from_lighting(&preset));
        let lighting = room(&mut cache);
        let mut gpu = SurfaceCacheGpu::new(&device, r.shaders(), &cache).expect("gpu");
        let plan = cache.plan(eye());
        gpu.update(&device, &cache, &plan, &lighting).unwrap();
        let timer = euc_lighting::timing::GpuTimer::new(&device);
        let mut times = Vec::new();
        for _ in 0..3 {
            let plan = cache.plan(eye());
            gpu.update_timed(&device, &cache, &plan, &lighting, Some(&timer))
                .unwrap();
            times.push((timer.read(&device), plan.texels));
        }
        eprintln!(
            "surface cache {tier:?} on {} (timestamps {}): {} instances, {:?} (GPU ms a pass, texels a frame)",
            device.info().name,
            timer.enabled(),
            cache.stats().instances,
            times
        );
        gpu.destroy(&device);
    }
}

/// LGT-43: the flat-material twin is the per-triangle capture with each part's card albedo and
/// emissive, and refuses triangles outside every part.
#[test]
fn capture_cards_flat_matches_capture_cards() {
    use euc_lighting::surface_cache::{capture_cards_flat, card_albedo, CardMaterial};
    let h = [1.0, 0.5, 0.75];
    let (p, idx) = box_mesh(h);
    let cards = box_cards(h, 4.0);
    let a = CardMaterial {
        base_color: [0.9, 0.7, 0.3],
        roughness: 0.3,
        metallic: 1.0,
        emissive: [0.0; 3],
    };
    let b = CardMaterial {
        base_color: [0.8, 0.3, 0.2],
        roughness: 0.6,
        metallic: 0.0,
        emissive: [0.0, 2.0, 4.0],
    };
    let flat = capture_cards_flat(&p, &idx, &[(0..12, a), (12..36, b)], &cards).unwrap();
    let albedo: Vec<[f32; 3]> = (0..12)
        .map(|t| {
            let m = if t < 4 { a } else { b };
            card_albedo(m.base_color, m.roughness, m.metallic)
        })
        .collect();
    let emissive: Vec<[f32; 3]> = (0..12)
        .map(|t| if t < 4 { a.emissive } else { b.emissive })
        .collect();
    assert_eq!(
        flat,
        capture_cards(&p, &idx, &albedo, &emissive, &cards).unwrap()
    );
    assert!(capture_cards_flat(&p, &idx, &[(0..12, a)], &cards).is_err());
}
