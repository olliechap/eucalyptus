//! LGT-07 goldens: probe volumes baked by `euc_lighting_bake` against the path-traced reference
//! (LGT-03). The reference renders the six 90° faces of a cube map at the probe with
//! `trace_cpu` (camera rays see everything but the delta lights, as a probe does), and
//! `project_cube` turns them into L2 SH; the bake's irradiance must match the reference's in
//! every direction tested. The two are separate implementations: the reference samples with
//! `sin` and `cos` and finds emitters only by hitting them, the bake draws by rejection and
//! samples emissive triangles by shadow rays.

use std::f32::consts::PI;

use euc_lighting::probes::{cube_face_rotation, project_cube};
use euc_lighting::reference::{trace_cpu, Bvh, RefCamera, RefMaterial, RefPoint, RefScene, RefSun};
use euc_lighting::units::hemisphere_irradiance;
use euc_lighting::ShL2;
use euc_lighting_bake::{
    bake_probe_volume, BakeMaterial, BakePoint, BakeScene, BakeSun, ProbeBakeSettings,
};
use euc_math::Vec3;

/// The same scene for the reference: Lambertian materials, a uniform sky.
fn to_reference(scene: &BakeScene) -> RefScene {
    assert_eq!(
        scene.sky_upper, scene.sky_lower,
        "the reference has one sky radiance"
    );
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

/// The reference's L2 SH at `at`: six cube faces of `size`² texels, `spp` paths a texel.
fn reference_sh(scene: &BakeScene, at: [f32; 3], size: u32, spp: u32) -> ShL2 {
    let reference = to_reference(scene);
    let bvh = Bvh::build(&reference);
    let faces: [Vec<[f32; 3]>; 6] = std::array::from_fn(|face| {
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
        trace_cpu(&reference, &bvh, &camera, spp, 101 + face as u32).pixels
    });
    project_cube(&faces, size)
}

/// The bake's single probe at `at`.
fn baked_sh(scene: &BakeScene, at: [f32; 3], rays: u32) -> (ShL2, bool) {
    let origin = scene.origin.offset(Vec3::new(at[0], at[1], at[2]));
    let settings = ProbeBakeSettings::new(origin, 1.0, [1, 1, 1]).with_rays(rays);
    let volume = bake_probe_volume(scene, &settings).expect("bake");
    (volume.probes[0], volume.valid[0])
}

const NORMALS: [[f32; 3]; 10] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
    [0.577, 0.577, 0.577],
    [-0.577, 0.577, -0.577],
    [0.577, -0.577, -0.577],
    [-0.577, -0.577, 0.577],
];

/// The worst relative difference in irradiance over [`NORMALS`] and the channels, relative to
/// the largest reference irradiance (so a nearly dark direction is judged on the scene's scale).
fn worst_irradiance_error(baked: &ShL2, reference: &ShL2) -> f32 {
    let normals = NORMALS.map(|n| Vec3::new(n[0], n[1], n[2]).normalize_or_zero());
    let scale = normals
        .iter()
        .flat_map(|n| reference.irradiance(*n))
        .fold(0.0f32, f32::max);
    normals
        .iter()
        .flat_map(|n| {
            let (b, r) = (baked.irradiance(*n), reference.irradiance(*n));
            (0..3).map(move |c| (b[c] - r[c]).abs() / scale.max(1e-6))
        })
        .fold(0.0, f32::max)
}

/// The bake's lighting must agree with the reference's within `tol` of the scene's brightest
/// irradiance in every tested direction.
fn assert_matches_reference(name: &str, scene: &BakeScene, at: [f32; 3], tol: f32) {
    let (baked, valid) = baked_sh(scene, at, 16_384);
    assert!(valid, "{name}: the probe is valid");
    let reference = reference_sh(scene, at, 8, 192);
    let error = worst_irradiance_error(&baked, &reference);
    println!("{name}: worst irradiance error {error:.4}");
    assert!(
        error < tol,
        "{name}: worst irradiance error {error} (tolerance {tol})\nbaked {:?}\nreference {:?}",
        baked.coeffs,
        reference.coeffs
    );
}

/// The reference's Cornell box (2 m, a ceiling light, two blocks), open toward +z under a black
/// sky.
fn cornell() -> BakeScene {
    let mut scene = BakeScene::default();
    let white = scene.material(BakeMaterial::diffuse([0.73; 3]));
    let red = scene.material(BakeMaterial::diffuse([0.65, 0.05, 0.05]));
    let green = scene.material(BakeMaterial::diffuse([0.12, 0.45, 0.15]));
    let light = scene.material(BakeMaterial::emissive([15.0; 3]));
    let (l, h) = (-1.0, 1.0);
    scene.quad([[l, l, l], [h, l, l], [h, l, h], [l, l, h]], white);
    scene.quad([[l, h, l], [l, h, h], [h, h, h], [h, h, l]], white);
    scene.quad([[l, l, l], [l, h, l], [h, h, l], [h, l, l]], white);
    scene.quad([[l, l, l], [l, l, h], [l, h, h], [l, h, l]], red);
    scene.quad([[h, l, l], [h, h, l], [h, h, h], [h, l, h]], green);
    let s = 0.25;
    let y = h - 1e-3;
    scene.quad([[-s, y, -s], [s, y, -s], [s, y, s], [-s, y, s]], light);
    scene.cuboid([-0.6, l, -0.5], [-0.05, 0.2, 0.1], white);
    scene.cuboid([0.15, l, 0.0], [0.65, -0.4, 0.5], white);
    scene
}

#[test]
fn cornell_box_probe_matches_the_reference() {
    // Emissive triangles: the bake samples them by shadow rays and the reference only hits
    // them, so the two estimators differ everywhere but in what they converge to.
    assert_matches_reference("cornell", &cornell(), [0.1, 0.4, 0.5], 0.05);
}

#[test]
fn sunlit_yard_probe_matches_the_reference() {
    // The sun, a uniform sky, ground and two walls: bounced sunlight off the walls and ground.
    let mut scene = BakeScene::default().with_sky([0.3, 0.4, 0.6]);
    let ground = scene.material(BakeMaterial::diffuse([0.4, 0.35, 0.3]));
    let wall = scene.material(BakeMaterial::diffuse([0.8, 0.7, 0.6]).solid());
    let g = 30.0;
    scene.quad(
        [[-g, 0.0, -g], [-g, 0.0, g], [g, 0.0, g], [g, 0.0, -g]],
        ground,
    );
    scene.cuboid([-3.0, 0.0, -1.0], [3.0, 4.0, -0.5], wall);
    scene.cuboid([2.0, 0.0, -0.5], [2.5, 3.0, 4.0], wall);
    let d = [0.3f32, 0.7, 0.65];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    scene.sun = Some(BakeSun {
        direction: d.map(|c| c / len),
        illuminance: [6.0, 5.5, 5.0],
    });
    assert_matches_reference("sunlit yard", &scene, [0.8, 1.2, 1.0], 0.03);
}

#[test]
fn lamp_lit_room_probe_matches_the_reference() {
    // A closed room (two-sided walls seen from inside) lit by two point lights only.
    let mut scene = BakeScene::default();
    let walls = scene.material(BakeMaterial::diffuse([0.6, 0.6, 0.55]));
    let floor = scene.material(BakeMaterial::diffuse([0.3, 0.2, 0.15]));
    let block = scene.material(BakeMaterial::diffuse([0.2, 0.5, 0.7]).solid());
    scene.cuboid([-3.0, 0.0, -2.0], [3.0, 2.8, 2.0], walls);
    scene.quad(
        [
            [-3.0, 0.01, -2.0],
            [-3.0, 0.01, 2.0],
            [3.0, 0.01, 2.0],
            [3.0, 0.01, -2.0],
        ],
        floor,
    );
    scene.cuboid([0.5, 0.0, -1.0], [1.5, 1.0, 0.0], block);
    scene.points = vec![
        BakePoint {
            position: [-1.5, 2.5, 0.5],
            intensity: [30.0, 25.0, 20.0],
        },
        BakePoint {
            position: [2.0, 2.0, 1.2],
            intensity: [10.0, 12.0, 15.0],
        },
    ];
    assert_matches_reference("lamp-lit room", &scene, [-0.5, 1.3, 0.2], 0.04);
}

#[test]
fn closed_furnace_converges_to_emission_over_one_minus_albedo() {
    // Every wall emits 1 and reflects half: radiance 2 everywhere, irradiance 2π on any normal.
    // This tests emitter sampling and its weighting against bounces: a weight that does not sum
    // to one gains or loses energy here.
    let mut scene = BakeScene::default();
    let m = scene.material(BakeMaterial {
        albedo: [0.5; 3],
        emission: [1.0; 3],
        one_sided: false,
    });
    scene.cuboid([-1.0; 3], [1.0; 3], m);
    let (sh, valid) = baked_sh(&scene, [0.2, -0.1, 0.3], 32_768);
    assert!(valid);
    // The mean radiance (the DC term) converges fastest: within half a percent.
    let mean = sh.coeffs[0].map(|c| c / (0.282_095 * 4.0 * PI));
    assert!(mean.iter().all(|m| (m - 2.0).abs() < 0.01), "{mean:?}");
    for n in NORMALS {
        let e = sh.irradiance(Vec3::new(n[0], n[1], n[2]).normalize_or_zero());
        for c in e {
            assert!((c - 2.0 * PI).abs() < 0.02 * 2.0 * PI, "{n:?}: {e:?}");
        }
    }
}

#[test]
fn an_empty_scene_holds_its_two_tone_sky() {
    let scene = BakeScene {
        sky_upper: [1.0, 0.8, 0.6],
        sky_lower: [0.2, 0.25, 0.3],
        ..BakeScene::default()
    };
    let (sh, valid) = baked_sh(&scene, [0.0; 3], 16_384);
    assert!(valid);
    for n in NORMALS {
        let n = Vec3::new(n[0], n[1], n[2]).normalize_or_zero();
        let exact = hemisphere_irradiance(scene.sky_upper, scene.sky_lower, n);
        let got = sh.irradiance(n);
        for c in 0..3 {
            // L2 holds a hard horizon to a few percent.
            assert!(
                (got[c] - exact[c]).abs() < 0.05 * exact[c],
                "{n:?}: {got:?} {exact:?}"
            );
        }
    }
}

#[test]
fn probes_inside_solids_or_against_walls_are_invalid() {
    let mut scene = BakeScene::default().with_sky([1.0; 3]);
    let solid = scene.material(BakeMaterial::diffuse([0.5; 3]).solid());
    let thin = scene.material(BakeMaterial::diffuse([0.5; 3]));
    scene.cuboid([-1.0, 0.0, -1.0], [1.0, 2.0, 1.0], solid);
    scene.quad(
        [
            [4.0, 0.0, -2.0],
            [4.0, 0.0, 2.0],
            [8.0, 0.0, 2.0],
            [8.0, 0.0, -2.0],
        ],
        thin,
    );
    // Inside the one-sided box: every ray hits a back face.
    assert!(!baked_sh(&scene, [0.0, 1.0, 0.0], 512).1);
    // Outside it, in the open: valid.
    assert!(baked_sh(&scene, [0.0, 1.0, 3.0], 512).1);
    // Two centimetres over a two-sided floor, with 1 m spacing: four in ten rays hit within a
    // tenth of the spacing.
    assert!(!baked_sh(&scene, [6.0, 0.02, 0.0], 512).1);
    // A metre over it: valid.
    assert!(baked_sh(&scene, [6.0, 1.0, 0.0], 512).1);
}

/// LGT-23: every probe's shadow channels against shadow rays through the reference's BVH (a
/// separate implementation): a roof on a ground plane with a wall, a sun and four point lights,
/// of which the channels hold the sun and the first three, as a lightmap's mask does.
#[test]
fn probe_shadow_channels_match_the_reference() {
    let mut scene = BakeScene::default().with_sky([0.3; 3]);
    let ground = scene.material(BakeMaterial::diffuse([0.4; 3]));
    let solid = scene.material(BakeMaterial::diffuse([0.6; 3]).solid());
    scene.quad(
        [
            [-6.0, 0.0, -6.0],
            [-6.0, 0.0, 6.0],
            [6.0, 0.0, 6.0],
            [6.0, 0.0, -6.0],
        ],
        ground,
    );
    // A roof 3 m up and a wall to one side.
    scene.cuboid([-2.0, 2.9, -2.0], [2.0, 3.1, 2.0], solid);
    scene.cuboid([3.0, 0.0, -4.0], [3.3, 2.5, 4.0], solid);
    let s = [0.3f32, 1.0, 0.2];
    let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    scene.sun = Some(BakeSun {
        direction: s.map(|c| c / l),
        illuminance: [10_000.0; 3],
    });
    for p in [
        [0.1, 2.0, 0.2],
        [4.5, 1.0, 0.3],
        [-4.0, 4.0, -3.5],
        [0.0, 5.0, 0.0],
    ] {
        scene.points.push(BakePoint {
            position: p,
            intensity: [100.0; 3],
        });
    }
    let origin = euc_math::WorldPos::ORIGIN.offset(Vec3::new(-4.83, 0.47, -4.91));
    let settings = ProbeBakeSettings::new(origin, 1.07, [10, 4, 10]).with_rays(16);
    let volume = bake_probe_volume(&scene, &settings).unwrap();
    assert!(volume.shadow_sun);
    assert_eq!(
        volume.shadow_points, 3,
        "the fourth point light is not held"
    );
    assert_eq!(volume.shadow.len(), volume.len());

    let reference = to_reference(&scene);
    let bvh = Bvh::build(&reference);
    let sun = scene.sun.unwrap().direction;
    let (mut lit, mut shadowed) = ([0u32; 4], [0u32; 4]);
    for z in 0..10 {
        for y in 0..4 {
            for x in 0..10 {
                let i = volume.index(x, y, z);
                let p = volume.position(x, y, z).relative_to(scene.origin);
                let p = [p.x, p.y, p.z];
                let mut want = [0.0f32; 4];
                want[0] = f32::from(u8::from(
                    bvh.intersect(&reference, p, sun, f32::MAX).is_none(),
                ));
                for (k, light) in scene.points[..3].iter().enumerate() {
                    let to = [0, 1, 2].map(|c| light.position[c] - p[c]);
                    let d = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
                    let dir = to.map(|c| c / d);
                    want[k + 1] =
                        f32::from(u8::from(bvh.intersect(&reference, p, dir, d).is_none()));
                }
                assert_eq!(volume.shadow[i], want, "probe ({x}, {y}, {z}) at {p:?}");
                for k in 0..4 {
                    if want[k] > 0.5 {
                        lit[k] += 1;
                    } else {
                        shadowed[k] += 1;
                    }
                }
            }
        }
    }
    // Every channel has probes on both sides of a shadow.
    assert!(
        lit.iter().chain(&shadowed).all(|n| *n >= 10),
        "lit {lit:?}, shadowed {shadowed:?}"
    );
    // The blend between probes is the run time's (`ProbeVolume::sample_shadow`): under the
    // roof's middle the sun is held back, out in the open it is not.
    let under = volume
        .sample_shadow(euc_math::WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.0, 0.0)))
        .unwrap();
    let open = volume
        .sample_shadow(euc_math::WorldPos::ORIGIN.offset(Vec3::new(-4.0, 1.0, 4.0)))
        .unwrap();
    assert!(under[0] < 0.01 && open[0] > 0.99, "{under:?} {open:?}");
}
