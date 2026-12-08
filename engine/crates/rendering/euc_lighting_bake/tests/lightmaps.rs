//! LGT-20: lightmaps. A lightmapped floor and wall against the path-traced reference (LGT-03),
//! seams between instances and charts, the directional term, the shadow mask, buried texels,
//! the cook steps' determinism and pinned bytes, and the formats' robustness.

use std::collections::BTreeMap;
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_format::f16_to_f32;
use euc_ddc::{CacheKey, DerivedDataCache, StepError, StepInputs, StepRunner};
use euc_lighting::probes::{cube_face_rotation, cube_texel_direction, cube_texel_solid_angle};
use euc_lighting::reference::{trace_cpu, Bvh, RefCamera, RefMaterial, RefPoint, RefScene, RefSun};
use euc_lighting_bake::{
    bake_lightmap, generate_lightmap_uvs, BakeError, BakeMaterial, BakePoint, BakeScene, BakeSun,
    BakedLightmap, Lightmap, LightmapBakeStep, LightmapBaker, LightmapInstance, LightmapMesh,
    LightmapReceivers, LightmapSettings, LightmapUvs, TexelState, UvSettings,
};
use euc_math::{DVec3, Vec3, WorldPos};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-lightmap-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

/// A wall: the grid stood up on `z = at_z`, facing -z, `size` wide in x and tall in y.
fn wall_at(mesh: u32, at_z: f32) -> LightmapInstance {
    // local x -> x, local z -> y, local y (the face's normal) -> -z.
    LightmapInstance {
        mesh,
        transform: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0, at_z],
        ],
    }
}

/// Lays out every mesh's UVs as the step would and adds the receivers to `scene`.
fn receivers(
    scene: &mut BakeScene,
    meshes: Vec<LightmapMesh>,
    instances: Vec<LightmapInstance>,
    materials: &[u32],
    settings: &LightmapSettings,
) -> LightmapReceivers {
    let meshes = meshes
        .into_iter()
        .map(|m| match m.uvs {
            Some(_) => m,
            None => generate_lightmap_uvs(&m, &settings.uv_settings())
                .unwrap()
                .apply(&m),
        })
        .collect();
    let r = LightmapReceivers { meshes, instances };
    r.add_to_scene(scene, materials).unwrap();
    r
}

/// The atlas position of world point `p` on instance `i` (found by its mesh triangles,
/// projected along the face normal), in texels.
fn atlas_at(baked: &BakedLightmap, r: &LightmapReceivers, i: usize, p: [f32; 3]) -> [f32; 2] {
    let instance = r.instances[i];
    let mesh = &r.meshes[instance.mesh as usize];
    let uvs = mesh.uvs.as_ref().unwrap();
    let m = instance.transform;
    let apply = |q: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|k| m[k][0] * q[0] + m[k][1] * q[1] + m[k][2] * q[2] + m[k][3])
    };
    for t in 0..mesh.indices.len() / 3 {
        let idx = &mesh.indices[t * 3..t * 3 + 3];
        let w = [0, 1, 2].map(|k| apply(mesh.positions[idx[k] as usize]));
        let e1 = sub(w[1], w[0]);
        let e2 = sub(w[2], w[0]);
        let n = cross(e1, e2);
        let d = dot(n, n);
        let rel = sub(p, w[0]);
        let b1 = dot(cross(rel, e2), n) / d;
        let b2 = dot(cross(e1, rel), n) / d;
        let b0 = 1.0 - b1 - b2;
        if b0 >= -1e-4 && b1 >= -1e-4 && b2 >= -1e-4 {
            let uv = [0, 1].map(|k| {
                b0 * uvs[idx[0] as usize][k]
                    + b1 * uvs[idx[1] as usize][k]
                    + b2 * uvs[idx[2] as usize][k]
            });
            let [x, y, side] = baked.rects[i];
            return [
                x as f32 + uv[0] * side as f32,
                y as f32 + uv[1] * side as f32,
            ];
        }
    }
    panic!("{p:?} is not on instance {i}");
}

/// Bilinear irradiance at atlas texel position `at`, as a GPU sampler reads it.
fn bilinear(baked: &BakedLightmap, at: [f32; 2]) -> [f32; 3] {
    let (x, y) = (at[0] - 0.5, at[1] - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let w = baked.width as i64;
    let texel = |dx: i64, dy: i64| {
        let xi = (x0 as i64 + dx).clamp(0, w - 1);
        let yi = (y0 as i64 + dy).clamp(0, baked.height as i64 - 1);
        baked.irradiance[(yi * w + xi) as usize]
    };
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
    };
    lerp(
        lerp(texel(0, 0), texel(1, 0), fx),
        lerp(texel(0, 1), texel(1, 1), fx),
        fy,
    )
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn to_reference(scene: &BakeScene) -> RefScene {
    assert_eq!(scene.sky_upper, scene.sky_lower);
    RefScene {
        triangles: scene.triangles.clone(),
        triangle_material: scene.triangle_material.clone(),
        materials: scene
            .materials
            .iter()
            .map(|m| RefMaterial {
                albedo: m.albedo,
                emission: m.emission,
                specular: None,
            })
            .collect(),
        sky: scene.sky_upper,
        sun: scene.sun.map(|s| RefSun {
            direction: s.direction,
            illuminance: s.illuminance,
        }),
        points: scene
            .points
            .iter()
            .map(|p| RefPoint {
                position: p.position,
                intensity: p.intensity,
            })
            .collect(),
        areas: Vec::new(),
    }
}

/// The reference's irradiance about `n` at `at`: a cube map of `size`² faces at `spp` paths a
/// texel through `trace_cpu`, integrated against the cosine (camera rays see everything but the
/// delta lights, as a texel holds).
fn reference_irradiance(
    scene: &BakeScene,
    at: [f32; 3],
    n: [f32; 3],
    size: u32,
    spp: u32,
) -> [f32; 3] {
    let reference = to_reference(scene);
    let bvh = Bvh::build(&reference);
    let normal = Vec3::new(n[0], n[1], n[2]);
    let (mut e, mut total) = ([0.0f32; 3], 0.0f32);
    for face in 0..6 {
        let rotation = cube_face_rotation(face);
        let f = rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
        let u = rotation.rotate(Vec3::Y);
        let camera = RefCamera {
            position: at,
            forward: [f.x, f.y, f.z],
            up: [u.x, u.y, u.z],
            fov_y: PI / 2.0,
            width: size,
            height: size,
        };
        let pixels = trace_cpu(&reference, &bvh, &camera, spp, 301 + face as u32).pixels;
        for j in 0..size {
            for i in 0..size {
                let w = cube_texel_solid_angle(i, j, size);
                total += w;
                let d = cube_texel_direction(rotation, i, j, size);
                let cos = d.dot(normal).max(0.0);
                for c in 0..3 {
                    e[c] += pixels[(j * size + i) as usize][c] * cos * w;
                }
            }
        }
    }
    e.map(|v| v * 4.0 * PI / total)
}

/// A sunlit, sky-lit floor (4 × 4 m) and the wall at its back (4 × 2 m).
fn floor_and_wall(settings: &LightmapSettings) -> (BakeScene, LightmapReceivers) {
    let mut scene = BakeScene::new(WorldPos(DVec3::new(-2_000.0, 40.0, 9_000.5)))
        .with_sky([800.0, 900.0, 1100.0]);
    scene.sun = Some(BakeSun {
        direction: normalize3([0.3, 0.75, -0.6]),
        illuminance: [9_000.0, 8_500.0, 8_000.0],
    });
    let floor = scene.material(BakeMaterial::diffuse([0.45, 0.45, 0.4]));
    let wall = scene.material(BakeMaterial::diffuse([0.8, 0.5, 0.4]));
    let r = receivers(
        &mut scene,
        vec![
            LightmapMesh::grid([4.0, 4.0], 4),
            LightmapMesh::grid([4.0, 2.0], 4),
        ],
        vec![LightmapInstance::at(0, [0.0; 3]), wall_at(1, 4.0)],
        &[floor, wall],
        settings,
    );
    (scene, r)
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    v.map(|c| c / l)
}

/// Decoded BC6H irradiance of every texel.
fn decoded_irradiance(lightmap: &Lightmap) -> Vec<[f32; 3]> {
    let halves = lightmap.irradiance.level_rgba16f(0).unwrap();
    halves
        .as_chunks::<8>()
        .0
        .iter()
        .map(|t| std::array::from_fn(|c| f16_to_f32(u16::from_le_bytes([t[c * 2], t[c * 2 + 1]]))))
        .collect()
}

#[test]
fn lightmapped_floor_and_wall_match_the_reference() {
    let settings = LightmapSettings::new().with_samples(1024);
    let (scene, r) = floor_and_wall(&settings);
    let baked = bake_lightmap(&scene, &r, &settings).unwrap();
    let floor_up = [0.0, 1.0, 0.0];
    let wall_out = [0.0, 0.0, -1.0];
    let points = [
        (0, [1.0, 0.0, 1.0], floor_up),
        (0, [2.0, 0.0, 2.0], floor_up),
        (0, [3.0, 0.0, 1.5], floor_up),
        (0, [1.5, 0.0, 3.5], floor_up),
        (1, [1.0, 1.0, 4.0], wall_out),
        (1, [3.0, 0.6, 4.0], wall_out),
        (1, [2.0, 1.5, 4.0], wall_out),
    ];
    let mut results = Vec::new();
    for (instance, p, n) in points {
        let lifted = [p[0] + n[0] * 0.01, p[1] + n[1] * 0.01, p[2] + n[2] * 0.01];
        let reference = reference_irradiance(&scene, lifted, n, 8, 192);
        let lit = bilinear(&baked, atlas_at(&baked, &r, instance, p));
        results.push((p, lit, reference));
    }
    let brightest = results
        .iter()
        .flat_map(|(_, _, e)| *e)
        .fold(0.0f32, f32::max);
    for (p, lit, reference) in &results {
        eprintln!("{p:?}: baked {lit:?}, reference {reference:?}");
        for c in 0..3 {
            let error = (lit[c] - reference[c]).abs() / brightest;
            assert!(
                error < 0.03,
                "at {p:?}: baked {lit:?} against the reference {reference:?} ({error})"
            );
        }
    }

    // The cooked BC6H texels stay close to the bake's.
    let decoded = decoded_irradiance(&baked.to_lightmap());
    let (mut worst, mut sum, mut count) = (0.0f32, 0.0f32, 0u32);
    for (i, state) in baked.state.iter().enumerate() {
        if *state != TexelState::Baked {
            continue;
        }
        for (raw, cooked) in baked.irradiance[i].iter().zip(decoded[i]) {
            let error = (cooked - raw).abs() / raw.max(1.0);
            worst = worst.max(error);
            sum += error;
            count += 1;
        }
    }
    let mean = sum / count as f32;
    eprintln!("BC6H against the bake: mean {mean}, worst {worst}");
    assert!(
        mean < 0.01 && worst < 0.05,
        "BC6H error: mean {mean}, worst {worst}"
    );
}

/// The largest difference between two neighbouring traced texels of one instance.
fn largest_step(baked: &BakedLightmap, instance: usize) -> f32 {
    let [x0, y0, side] = baked.rects[instance];
    let w = baked.width;
    let mut worst = 0.0f32;
    for y in y0..y0 + side {
        for x in x0..x0 + side {
            let i = (y * w + x) as usize;
            if baked.state[i] != TexelState::Baked {
                continue;
            }
            for (nx, ny) in [(x + 1, y), (x, y + 1)] {
                if nx >= x0 + side || ny >= y0 + side {
                    continue;
                }
                let j = (ny * w + nx) as usize;
                if baked.state[j] == TexelState::Baked {
                    for c in 0..3 {
                        worst = worst.max((baked.irradiance[i][c] - baked.irradiance[j][c]).abs());
                    }
                }
            }
        }
    }
    worst
}

#[test]
fn seams_between_instances_and_charts_are_within_one_texel() {
    let settings = LightmapSettings::new().with_samples(512);
    let mut scene = BakeScene::default().with_sky([50.0; 3]);
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let lamp = scene.material(BakeMaterial::emissive([4_000.0; 3]));
    // A panel above one end makes the light fall off across the seams.
    scene.quad(
        [
            [0.5, 1.5, 0.5],
            [1.5, 1.5, 0.5],
            [1.5, 1.5, 1.5],
            [0.5, 1.5, 1.5],
        ],
        lamp,
    );
    // A floor of two instances meeting at x = 2, and beside it a floor of one mesh whose two
    // halves are separate charts (authored UVs) meeting at x = 2 too.
    let mut split = LightmapMesh::grid([2.0, 4.0], 2);
    let right = LightmapMesh::grid([2.0, 4.0], 2);
    let base = split.positions.len() as u32;
    split
        .positions
        .extend(right.positions.iter().map(|p| [p[0] + 2.0, p[1], p[2]]));
    split.indices.extend(right.indices.iter().map(|i| i + base));
    let half_uvs = |p: &[f32; 3], left: bool| {
        let u = (p[0] - if left { 0.0 } else { 2.0 }) / 2.0;
        [
            if left { 0.05 } else { 0.55 } + u * 0.4,
            0.05 + p[2] / 4.0 * 0.9,
        ]
    };
    let uvs: Vec<[f32; 2]> = split
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| half_uvs(p, (i as u32) < base))
        .collect();
    let split = split.with_uvs(uvs);
    let r = receivers(
        &mut scene,
        vec![LightmapMesh::grid([2.0, 4.0], 2), split],
        vec![
            LightmapInstance::at(0, [0.0, 0.0, 0.0]),
            LightmapInstance::at(0, [2.0, 0.0, 0.0]),
            LightmapInstance::at(1, [0.0, 0.0, 5.0]),
        ],
        &[floor, floor, floor],
        &settings,
    );
    let baked = bake_lightmap(&scene, &r, &settings).unwrap();
    let step = largest_step(&baked, 0)
        .max(largest_step(&baked, 1))
        .max(largest_step(&baked, 2));
    for z in [0.3f32, 0.9, 1.4, 2.2, 3.1, 3.7] {
        let a = bilinear(&baked, atlas_at(&baked, &r, 0, [2.0, 0.0, z]));
        let b = bilinear(&baked, atlas_at(&baked, &r, 1, [2.0, 0.0, z]));
        let c = bilinear(&baked, atlas_at(&baked, &r, 2, [1.9999, 0.0, z + 5.0]));
        let d = bilinear(&baked, atlas_at(&baked, &r, 2, [2.0001, 0.0, z + 5.0]));
        for k in 0..3 {
            assert!(
                (a[k] - b[k]).abs() <= step,
                "instance seam at z {z}: {a:?} against {b:?}, a texel step is {step}"
            );
            assert!(
                (c[k] - d[k]).abs() <= step,
                "chart seam at z {z}: {c:?} against {d:?}, a texel step is {step}"
            );
        }
    }
}

#[test]
fn the_directional_term_leans_toward_the_light() {
    let settings = LightmapSettings::new().with_samples(512);
    let mut scene = BakeScene::default();
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let lamp = scene.material(BakeMaterial::emissive([2_000.0; 3]));
    // A glowing wall at x = 3 facing -x, from the floor up to 2 m.
    scene.quad(
        [
            [3.0, 0.0, 0.0],
            [3.0, 2.0, 0.0],
            [3.0, 2.0, 4.0],
            [3.0, 0.0, 4.0],
        ],
        lamp,
    );
    let r = receivers(
        &mut scene,
        vec![LightmapMesh::grid([2.5, 4.0], 4)],
        vec![LightmapInstance::at(0, [0.0; 3])],
        &[floor],
        &settings,
    );
    let baked = bake_lightmap(&scene, &r, &settings).unwrap();
    let at = atlas_at(&baked, &r, 0, [1.0, 0.0, 2.0]);
    let i = (at[1] as u32 * baked.width + at[0] as u32) as usize;
    let d = baked.direction[i];
    let q = [d[0] * 2.0 - 1.0, d[1] * 2.0 - 1.0, d[2] * 2.0 - 1.0];
    assert!(q[0] > 0.3 && q[1] > 0.0 && q[2].abs() < 0.1, "q {q:?}");
    assert!(dot(q, q) <= 1.0 + 1e-4);
    assert!(
        (d[3] - (0.5 + 0.5 * q[1])).abs() < 1e-5,
        "alpha is 0.5 + 0.5 n·q"
    );
    let e = baked.irradiance[i][1];
    let seen = |n: [f32; 3]| e * (0.5 + 0.5 * dot(normalize3(n), q)) / d[3];
    assert!(
        (seen([0.0, 1.0, 0.0]) - e).abs() <= e * 1e-5,
        "the face normal sees E"
    );
    assert!(
        seen([0.5, 1.0, 0.0]) > e * 1.05,
        "leaning toward the lamp sees more"
    );
    assert!(seen([-0.5, 1.0, 0.0]) < e * 0.95, "leaning away sees less");
}

/// A floor, a solid box standing on it, the sun and a lamp.
fn shadowed_floor(settings: &LightmapSettings) -> (BakeScene, LightmapReceivers) {
    let mut scene = BakeScene::default().with_sky([100.0; 3]);
    scene.sun = Some(BakeSun {
        direction: normalize3([0.5, 1.0, 0.0]),
        illuminance: [10_000.0; 3],
    });
    scene.points.push(BakePoint {
        position: [3.5, 0.5, 3.5],
        intensity: [500.0; 3],
    });
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let solid = scene.material(BakeMaterial::diffuse([0.5; 3]).solid());
    scene.cuboid([1.5, 0.0, 1.5], [2.5, 1.0, 2.5], solid);
    let r = receivers(
        &mut scene,
        vec![LightmapMesh::grid([4.0, 4.0], 4)],
        vec![LightmapInstance::at(0, [0.0; 3])],
        &[floor],
        settings,
    );
    (scene, r)
}

/// Whether the segment from `p` along `d` for `len` crosses the box.
fn crosses_box(p: [f32; 3], d: [f32; 3], len: f32) -> bool {
    let (lo, hi) = ([1.5, 0.0, 1.5], [2.5, 1.0, 2.5]);
    let (mut near, mut far) = (0.0f32, len);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if p[k] < lo[k] || p[k] > hi[k] {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo[k] - p[k]) / d[k], (hi[k] - p[k]) / d[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near < far
}

#[test]
fn the_shadow_mask_holds_each_lights_visibility() {
    let settings = LightmapSettings::new().with_samples(64);
    let (scene, r) = shadowed_floor(&settings);
    let baked = bake_lightmap(&scene, &r, &settings).unwrap();
    assert!(baked.shadow_sun);
    assert_eq!(baked.shadow_points, 1);
    let sun = scene.sun.unwrap().direction;
    let lamp = scene.points[0].position;
    let mut checked = [0u32; 2];
    for zi in 1..16 {
        for xi in 1..16 {
            let p = [xi as f32 * 0.25, 0.0, zi as f32 * 0.25];
            if (1.3..=2.7).contains(&p[0]) && (1.3..=2.7).contains(&p[2]) {
                continue;
            }
            // Only where the answer is the same a texel either way.
            let sees = |q: [f32; 3]| {
                let to = sub(lamp, q);
                let len = dot(to, to).sqrt();
                (
                    !crosses_box(q, sun, 100.0),
                    !crosses_box(q, to.map(|c| c / len), len),
                )
            };
            let here = sees(p);
            let around = [
                [0.3, 0.0, 0.0],
                [-0.3, 0.0, 0.0],
                [0.0, 0.0, 0.3],
                [0.0, 0.0, -0.3],
            ]
            .map(|o| sees([p[0] + o[0], 0.0, p[2] + o[2]]));
            let at = atlas_at(&baked, &r, 0, p);
            let mask = baked.shadow[(at[1] as u32 * baked.width + at[0] as u32) as usize];
            if around.iter().all(|a| a.0 == here.0) {
                assert!(
                    (mask[0] - f32::from(u8::from(here.0))).abs() < 0.05,
                    "sun at {p:?}: {mask:?}, expected {}",
                    here.0
                );
                checked[0] += 1;
            }
            if around.iter().all(|a| a.1 == here.1) {
                assert!(
                    (mask[1] - f32::from(u8::from(here.1))).abs() < 0.05,
                    "lamp at {p:?}: {mask:?}, expected {}",
                    here.1
                );
                checked[1] += 1;
            }
            assert_eq!(mask[2], 0.0);
            assert_eq!(mask[3], 0.0);
        }
    }
    assert!(checked[0] > 100 && checked[1] > 100, "{checked:?}");
}

#[test]
fn texels_buried_under_a_wall_are_filled_from_their_neighbours() {
    let settings = LightmapSettings::new().with_samples(64);
    let (scene, r) = shadowed_floor(&settings);
    let baked = bake_lightmap(&scene, &r, &settings).unwrap();
    let mut inside = 0;
    for p in [
        [1.8f32, 0.0, 1.8],
        [2.0, 0.0, 2.0],
        [2.2, 0.0, 1.9],
        [1.9, 0.0, 2.2],
    ] {
        let at = atlas_at(&baked, &r, 0, p);
        let i = (at[1] as u32 * baked.width + at[0] as u32) as usize;
        assert_eq!(baked.state[i], TexelState::Filled, "under the box at {p:?}");
        inside += 1;
    }
    assert_eq!(inside, 4);
    // Out in the open, texels are traced.
    let at = atlas_at(&baked, &r, 0, [0.5, 0.0, 0.5]);
    assert_eq!(
        baked.state[(at[1] as u32 * baked.width + at[0] as u32) as usize],
        TexelState::Baked
    );
    // Nothing is left buried, and padding round the chart is filled.
    assert!(!baked.state.contains(&TexelState::Buried));
    let [x, y, side] = baked.rects[0];
    let filled = (y..y + side)
        .flat_map(|yy| (x..x + side).map(move |xx| (yy * baked.width + xx) as usize))
        .filter(|i| baked.state[*i] == TexelState::Filled)
        .count();
    assert!(filled > 16, "{filled}");
}

/// A small yard for the cook tests, far from the world origin.
fn yard() -> (BakeScene, LightmapReceivers, LightmapSettings) {
    let settings = LightmapSettings::new().with_samples(16).with_density(2.0);
    let mut scene =
        BakeScene::new(WorldPos(DVec3::new(120_000.5, 3.0, -48_000.25))).with_sky([0.2, 0.3, 0.5]);
    scene.sky_lower = [0.05, 0.04, 0.03];
    scene.sun = Some(BakeSun {
        direction: normalize3([0.2, 0.8, 0.6]),
        illuminance: [5.0; 3],
    });
    scene.points.push(BakePoint {
        position: [2.0, 2.5, 1.0],
        intensity: [8.0; 3],
    });
    let ground = scene.material(BakeMaterial::diffuse([0.4; 3]));
    let wall = scene.material(BakeMaterial::diffuse([0.7, 0.6, 0.5]));
    let panel = scene.material(BakeMaterial::emissive([4.0, 3.0, 1.0]));
    scene.quad(
        [
            [1.0, 1.0, 3.9],
            [3.0, 1.0, 3.9],
            [3.0, 1.8, 3.9],
            [1.0, 1.8, 3.9],
        ],
        panel,
    );
    let r = receivers(
        &mut scene,
        vec![
            LightmapMesh::grid([4.0, 4.0], 2),
            LightmapMesh::grid([4.0, 2.0], 2),
        ],
        vec![LightmapInstance::at(0, [0.0; 3]), wall_at(1, 4.0)],
        &[ground, wall],
        &settings,
    );
    (scene, r, settings)
}

#[test]
fn the_cooked_lightmap_is_the_bake_on_any_worker_count() {
    let (a, b) = (scratch("a"), scratch("b"));
    let (scene, r, settings) = yard();
    let four = runner_at(&a, 4, 100);
    let first = LightmapBaker { runner: &four }
        .bake(&scene, &r, &settings)
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, Some(true));
    let three = runner_at(&b, 3, 0);
    let second = LightmapBaker { runner: &three }
        .bake(&scene, &r, &settings)
        .unwrap();
    assert!(!second.cache_hit);
    assert_eq!(second.bytes, first.bytes);
    assert_eq!(second.key, first.key);
    let one = runner_at(&a, 1, 0);
    let third = LightmapBaker { runner: &one }
        .bake(&scene, &r, &settings)
        .unwrap();
    assert!(third.cache_hit);
    assert_eq!(third.bytes, first.bytes);
    let direct = bake_lightmap(&scene, &r, &settings).unwrap();
    assert_eq!(first.bytes, direct.encode());
    assert_eq!(Lightmap::decode(&first.bytes).unwrap(), first.lightmap);
    assert_eq!(first.lightmap.rects.len(), 2);
    let so = first.lightmap.scale_offset(1);
    let [x, y, side] = first.lightmap.rects[1];
    assert_eq!(
        so,
        [
            side as f32 / first.lightmap.width as f32,
            side as f32 / first.lightmap.height as f32,
            x as f32 / first.lightmap.width as f32,
            y as f32 / first.lightmap.height as f32
        ]
    );

    // Every input changes the key.
    let baker = LightmapBaker { runner: &one };
    let mut brighter = scene.clone();
    brighter.points[0].intensity = [9.0; 3];
    assert_ne!(baker.key(&brighter, &r, &settings), first.key);
    let mut moved = r.clone();
    moved.instances[1].transform[0][3] = 0.5;
    assert_ne!(baker.key(&scene, &moved, &settings), first.key);
    let mut reseeded = settings;
    reseeded.seed = 3;
    assert_ne!(baker.key(&scene, &r, &reseeded), first.key);

    // The UV step through the cache is the in-thread layout, and fills meshes without UVs.
    let bare = LightmapMesh::grid([3.0, 1.0], 3);
    let uv = baker.uvs(&bare, &UvSettings::new(4.0)).unwrap();
    assert_eq!(
        uv.uvs,
        generate_lightmap_uvs(&bare, &UvSettings::new(4.0)).unwrap()
    );
    assert!(baker.uvs(&bare, &UvSettings::new(4.0)).unwrap().cache_hit);
    let filled = baker
        .fill_uvs(
            &LightmapReceivers {
                meshes: vec![bare.clone()],
                instances: vec![LightmapInstance::at(0, [0.0; 3])],
            },
            &UvSettings::new(4.0),
        )
        .unwrap();
    assert_eq!(filled.meshes[0], uv.uvs.apply(&bare));
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// The bake's bytes for a fixed scene, pinned. If this fails after a change to the tracer, the
/// UV layout or the atlas, every lightmap changes: bump the step's version and repin.
#[test]
fn the_lightmap_bytes_are_pinned() {
    let (scene, r, settings) = yard();
    let bytes = bake_lightmap(&scene, &r, &settings).unwrap().encode();
    let hash = CacheKey::builder("pin", 1)
        .input("lightmap", &bytes)
        .finish();
    assert_eq!(
        hash.to_hex(),
        "ba8ef24301f62b38f173fecbed83445acd640e583b1e13c3ad3929056b42e338",
        "the lightmap bake's bytes changed: bump LIGHTMAP_BAKE_STEP_VERSION and repin"
    );
    let uvs = generate_lightmap_uvs(&LightmapMesh::grid([4.0, 2.0], 3), &UvSettings::new(4.0))
        .unwrap()
        .encode();
    let hash = CacheKey::builder("pin", 1).input("uvs", &uvs).finish();
    assert_eq!(
        hash.to_hex(),
        "9b1a0cb4a2794d6134c557ee3e563ac84f7694bb313dc768861aa8f92b19dfda",
        "the lightmap UV layout changed: bump LIGHTMAP_UV_STEP_VERSION and repin"
    );
}

/// APIPE-40: the lightmap and capture bake steps write their blocks with the texture cook's
/// encoders, so their versions in cache keys carry `TEXTURE_PROCESSOR_VERSION`: an encoder
/// change re-keys them and a warm cache never serves the old encoder's bytes.
#[test]
fn the_bake_steps_key_on_the_texture_cooks_version() {
    use euc_asset_pipeline::TEXTURE_PROCESSOR_VERSION;
    use euc_ddc::CookStep;
    use euc_lighting_bake::{
        CaptureBakeStep, CAPTURE_BAKE_STEP_VERSION, LIGHTMAP_BAKE_STEP_VERSION,
    };
    assert_eq!(
        LightmapBakeStep.version(),
        (TEXTURE_PROCESSOR_VERSION << 16) | LIGHTMAP_BAKE_STEP_VERSION
    );
    assert_eq!(
        CaptureBakeStep.version(),
        (TEXTURE_PROCESSOR_VERSION << 16) | CAPTURE_BAKE_STEP_VERSION
    );
}

fn assert_robust<T: PartialEq + std::fmt::Debug>(
    name: &str,
    value: &T,
    encode: impl Fn(&T) -> Vec<u8>,
    decode: impl Fn(&[u8]) -> Result<T, BakeError>,
) {
    let bytes = encode(value);
    assert_eq!(&decode(&bytes).unwrap(), value, "{name} round trip");
    for cut in 0..bytes.len() {
        assert!(decode(&bytes[..cut]).is_err(), "{name} cut at {cut}");
    }
    for at in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0xA5;
        let _ = decode(&damaged);
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(decode(&trailing).is_err(), "{name} with a trailing byte");
}

#[test]
fn formats_round_trip_and_damage_never_panics() {
    let (scene, r, settings) = yard();
    let mesh = r.meshes[1].clone();
    assert_robust("mesh", &mesh, LightmapMesh::encode, LightmapMesh::decode);
    let bare = LightmapMesh::new(mesh.positions.clone(), mesh.indices.clone());
    assert_robust(
        "bare mesh",
        &bare,
        LightmapMesh::encode,
        LightmapMesh::decode,
    );
    let uv_settings = UvSettings::new(3.0);
    assert_robust(
        "uv settings",
        &uv_settings,
        UvSettings::encode,
        UvSettings::decode,
    );
    let uvs = generate_lightmap_uvs(&bare, &uv_settings).unwrap();
    assert_robust("uvs", &uvs, LightmapUvs::encode, LightmapUvs::decode);
    assert_robust(
        "receivers",
        &r,
        LightmapReceivers::encode,
        LightmapReceivers::decode,
    );
    assert_robust(
        "settings",
        &settings,
        LightmapSettings::encode,
        LightmapSettings::decode,
    );
    let small = LightmapSettings::new().with_samples(1).with_density(1.0);
    let lightmap = bake_lightmap(&scene, &r, &small).unwrap().to_lightmap();
    assert_robust("lightmap", &lightmap, Lightmap::encode, |b| {
        Lightmap::decode(b).map_err(BakeError::from)
    });
}

#[test]
fn bad_receivers_and_settings_are_refused_with_a_reason() {
    let (scene, r, settings) = yard();
    let mut bad = r.clone();
    bad.meshes[0].uvs = None;
    assert!(
        matches!(bad.check(), Err(BakeError::BadReceivers(why)) if why.contains("no lightmap UVs"))
    );
    let mut bad = r.clone();
    bad.instances[0].mesh = 7;
    assert!(matches!(bad.check(), Err(BakeError::BadReceivers(why)) if why.contains("not there")));
    let mut bad = r.clone();
    bad.instances[0].transform[1] = [0.0; 4];
    assert!(matches!(bad.check(), Err(BakeError::BadReceivers(why)) if why.contains("flattens")));
    let mut bad = r.clone();
    bad.meshes[0].uvs.as_mut().unwrap()[0] = [1.5, 0.0];
    assert!(bad.check().is_err());
    let mut bad = r.clone();
    bad.meshes[0].indices.push(0);
    assert!(bad.check().is_err());
    assert!(r.add_to_scene(&mut scene.clone(), &[0]).is_err());
    for broken in [
        LightmapSettings {
            texels_per_m: 0.0,
            ..settings
        },
        LightmapSettings {
            max_size: 90,
            ..settings
        },
        LightmapSettings {
            min_size: 6,
            ..settings
        },
        LightmapSettings {
            samples_per_texel: 0,
            ..settings
        },
        LightmapSettings {
            padding: 40,
            ..settings
        },
        LightmapSettings {
            buried_fraction: -0.5,
            ..settings
        },
    ] {
        assert!(
            matches!(broken.check(), Err(BakeError::BadSettings(_))),
            "{broken:?}"
        );
        assert!(bake_lightmap(&scene, &r, &broken).is_err());
    }
    // More surface than the largest atlas holds at the density.
    let dense = LightmapSettings {
        texels_per_m: 200.0,
        max_size: 256,
        ..settings
    };
    assert!(matches!(
        bake_lightmap(&scene, &r, &dense),
        Err(BakeError::BadReceivers(why)) if why.contains("atlas")
    ));
    // Through the step: a content error with the reason, not a panic.
    let dir = scratch("bad");
    let runner = runner_at(&dir, 2, 0);
    let (scene_bytes, settings_bytes, garbage) =
        (scene.encode(), settings.encode(), b"nope".to_vec());
    let inputs = StepInputs::new()
        .with("scene", &scene_bytes)
        .with("receivers", &garbage)
        .with("lightmap", &settings_bytes);
    match runner.run(&LightmapBakeStep, &inputs) {
        Err(StepError::Failed { reason, .. }) => assert!(reason.contains("receivers"), "{reason}"),
        other => panic!("expected a content error, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn authored_uvs_are_used_as_they_are() {
    let settings = LightmapSettings::new().with_samples(4);
    let mut scene = BakeScene::default().with_sky([10.0; 3]);
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    // A 2 × 2 m floor whose authored UVs use only the left half of the square.
    let mut mesh = LightmapMesh::grid([2.0, 2.0], 1);
    let uvs = mesh
        .positions
        .iter()
        .map(|p| [0.1 + p[0] / 2.0 * 0.3, 0.1 + p[2] / 2.0 * 0.8])
        .collect();
    mesh = mesh.with_uvs(uvs);
    let r = receivers(
        &mut scene,
        vec![mesh.clone()],
        vec![LightmapInstance::at(0, [0.0; 3])],
        &[floor],
        &settings,
    );
    assert_eq!(r.meshes[0], mesh, "authored UVs are kept");
    let baker_dir = scratch("authored");
    let runner = runner_at(&baker_dir, 1, 0);
    let kept = LightmapBaker { runner: &runner }
        .fill_uvs(&r, &UvSettings::new(4.0))
        .unwrap();
    assert_eq!(kept, r);
    let baked = bake_lightmap(&scene, &r, &settings).unwrap();
    let [x, y, side] = baked.rects[0];
    let mut by_half = BTreeMap::new();
    for yy in y..y + side {
        for xx in x..x + side {
            let state = baked.state[(yy * baked.width + xx) as usize];
            let left = (xx - x) as f32 + 0.5 < side as f32 * 0.5;
            *by_half
                .entry((left, state == TexelState::Baked))
                .or_insert(0) += 1;
        }
    }
    assert!(by_half.get(&(true, true)).copied().unwrap_or(0) > 0);
    assert_eq!(
        by_half.get(&(false, true)),
        None,
        "no texel right of the UVs is traced"
    );
    let _ = std::fs::remove_dir_all(&baker_dir);
}

/// A folded card: two unit quads meeting at a right angle along x, with one submesh, so the
/// lightmap layout splits the shared edge's vertices into two charts.
fn folded_card() -> euc_asset_pipeline::MeshIr {
    use euc_asset_pipeline::ir::Submesh;
    let mut mesh = euc_asset_pipeline::MeshIr {
        name: "folded_card".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: vec![
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        ],
        indices: vec![0, 2, 1, 0, 3, 2, 0, 1, 4, 0, 4, 5],
        ..Default::default()
    };
    mesh.submeshes = vec![Submesh {
        first_index: 0,
        index_count: 12,
        material: Some(0),
    }];
    mesh
}

/// LGT-38: the lightmapped mesh step through the cook runner. The second run is a cache hit
/// with the same bytes, a change to the mesh or to its UVs is a miss, and with verification on
/// a hit is cooked again and agrees.
#[test]
fn the_lightmap_mesh_step_is_cached_and_strict() {
    use euc_asset_pipeline::{decode_cooked_mesh, encode_cooked_mesh};
    use euc_lighting_bake::lightmap_cooked_mesh;

    let dir = scratch("mesh-step");
    let source = folded_card();
    let cooked = encode_cooked_mesh(&source).unwrap();
    let layout = |mesh: &euc_asset_pipeline::MeshIr, texels: f32| {
        generate_lightmap_uvs(&LightmapMesh::from_mesh(mesh, 0), &UvSettings::new(texels)).unwrap()
    };
    let uvs = layout(&source, 8.0);

    let runner = runner_at(&dir, 2, 0);
    let baker = LightmapBaker { runner: &runner };
    let first = baker.mesh(&cooked, &uvs).unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, None);
    assert_eq!(first.bytes, lightmap_cooked_mesh(&cooked, &uvs).unwrap());
    let lit = decode_cooked_mesh(&first.bytes).unwrap();
    assert_eq!(lit.uv1, uvs.uvs);
    assert_eq!(lit.indices.len(), source.indices.len());

    let second = baker.mesh(&cooked, &uvs).unwrap();
    assert!(second.cache_hit);
    assert_eq!(second.key, first.key);
    assert_eq!(second.bytes, first.bytes);

    // Another mesh with the same triangles (one corner moved) misses.
    let mut moved = source.clone();
    moved.positions[2][1] = 0.25;
    let moved_cooked = encode_cooked_mesh(&moved).unwrap();
    let other_mesh = baker.mesh(&moved_cooked, &uvs).unwrap();
    assert!(!other_mesh.cache_hit);
    assert_ne!(other_mesh.key, first.key);
    assert_ne!(other_mesh.bytes, first.bytes);

    // Other UVs for the same mesh miss.
    let finer = layout(&source, 32.0);
    assert_ne!(finer.encode(), uvs.encode());
    let other_uvs = baker.mesh(&cooked, &finer).unwrap();
    assert!(!other_uvs.cache_hit);
    assert_ne!(other_uvs.key, first.key);
    assert_eq!(decode_cooked_mesh(&other_uvs.bytes).unwrap().uv1, finer.uvs);

    // UVs laid out for another mesh are refused, not cooked into a stale entry.
    let mut fewer = source.clone();
    fewer.indices.truncate(6);
    fewer.submeshes[0].index_count = 6;
    let wrong = layout(&fewer, 8.0);
    assert!(baker.mesh(&cooked, &wrong).is_err());

    // With verification on, a hit is cooked again and agrees.
    let checking = runner_at(&dir, 1, 100);
    let verified = LightmapBaker { runner: &checking }
        .mesh(&cooked, &uvs)
        .unwrap();
    assert!(verified.cache_hit);
    assert_eq!(verified.verified, Some(true));
    assert_eq!(verified.bytes, first.bytes);
    let _ = std::fs::remove_dir_all(&dir);
}
