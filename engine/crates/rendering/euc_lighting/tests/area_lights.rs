//! LGT-05's area and emissive-mesh lights: LTC shading against the path-traced reference by
//! FLIP, emissive-mesh lights lighting their neighbours without being counted twice, parts that
//! follow their instance, shadows, and the settings that toggle them. The scenes use the shared
//! rig (`common`). Every test returns early when there is no adapter.
//!
//! The goldens follow POST-03's rule: a bound is the measured FLIP times 1.3, rounded up to three
//! decimals, with the measured value beside it. The module spec's High ceiling is a golden FLIP
//! mean of 0.05 or less.

mod common;

use common::*;
use euc_lighting::cluster::slice_of;
use euc_lighting::lights::{GpuLight, KIND_QUAD};
use euc_lighting::settings::{
    AREA_SHADING, CONTACT_SHADOWS, EMISSIVE_MESHES, LOCAL_RESOLUTION, MAX_LOCAL_LIGHTS,
};
use euc_lighting::units::luminance;
use euc_lighting::{
    EmissiveMeshLight, EmitterMesh, GiMethod, LightDesc, LightingSettings, LIT_HDR,
};
use euc_math::{Quat, Vec3};
use euc_reflect::settings::SettingValue;
use euc_renderer::{InstanceOverrides, MeshData, FLAG_HIDDEN};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

/// FLIP of `test` against `reference`: the full-image mean and the mean over `mask`.
fn masked(reference: &Image, test: &Image, mask: &[bool]) -> (f32, f32) {
    let result = flip(reference, test, DEFAULT_PPD, &[]).expect("flip");
    let (mut sum, mut n) = (0.0, 0usize);
    for (e, m) in result.error.iter().zip(mask) {
        if *m {
            sum += e;
            n += 1;
        }
    }
    (result.mean, sum / n.max(1) as f32)
}

/// The fraction of pixels with a channel at 1 or more after `exposure`.
fn saturated(linear: &[[f32; 3]], exposure: f32) -> f32 {
    let n = linear
        .iter()
        .filter(|c| c.iter().any(|v| v * exposure >= 1.0))
        .count();
    n as f32 / linear.len() as f32
}

fn floor(surface: Surface) -> Block {
    Block {
        centre: Vec3::new(0.0, -0.5, 0.0),
        size: Vec3::new(20.0, 1.0, 20.0),
        surface,
    }
}

/// Test 1's open floor under one area light, nothing else: direct light only.
fn open_floor(surface: Surface, light: LightDesc) -> Setup {
    Setup {
        blocks: vec![floor(surface)],
        sun: None,
        lamp: None,
        sky: 0.0,
        eye: Vec3::new(0.0, 2.0, 4.0),
        target: Vec3::new(0.0, 0.0, -1.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: vec![light],
        emitters: Vec::new(),
    }
}

fn hanging_rect() -> LightDesc {
    LightDesc::rect(
        at(Vec3::new(0.0, 3.0, -1.5)),
        Vec3::new(0.0, -1.0, 0.35),
        Vec3::X,
        2.0,
        1.0,
        1000.0,
        200.0,
    )
}

fn rect_glossy() -> Setup {
    open_floor(Surface::new(0.5, 0.3, 0.0), hanging_rect())
}

fn point_settings() -> LightingSettings {
    with(base_settings(), &[(AREA_SHADING, text("point"))])
}

struct Case {
    name: &'static str,
    setup: Setup,
    exposure: f32,
    /// Measured full-image and ROI FLIP times 1.3.
    bounds: (f32, f32),
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "rect_rough",
            setup: open_floor(plain(), hanging_rect()),
            // The floor under it is about 33 nits (ρ/π · L·A·cos/d²).
            exposure: 1.0 / 40.0,
            // Measured on lavapipe: full 0.0161, ROI 0.0226.
            bounds: (0.021, 0.030),
        },
        Case {
            name: "rect_glossy",
            setup: rect_glossy(),
            // Diffuse about 33 nits plus a highlight near 100.
            exposure: 1.0 / 150.0,
            // Measured on lavapipe: full 0.0158, ROI 0.0243.
            bounds: (0.021, 0.032),
        },
        Case {
            name: "rect_metal",
            setup: open_floor(Surface::new(0.9, 0.25, 1.0), hanging_rect()),
            // The lobe lies inside the rect, so the highlight is about F0·L = 900 nits.
            exposure: 1.0 / 1000.0,
            // Measured on lavapipe: full 0.0245, ROI 0.0402.
            bounds: (0.032, 0.053),
        },
        Case {
            name: "disc_glossy",
            setup: open_floor(
                Surface::new(0.5, 0.3, 0.0),
                LightDesc::disc(
                    at(Vec3::new(0.8, 2.0, -2.0)),
                    Vec3::new(0.0, -1.0, 0.0),
                    0.6,
                    2000.0,
                    200.0,
                ),
            ),
            // Diffuse about 90 nits plus a highlight near 200.
            exposure: 1.0 / 300.0,
            // Measured on lavapipe: full 0.0157 (0.0154 before LGT-18's root solver), ROI 0.0382.
            bounds: (0.021, 0.050),
        },
        Case {
            name: "two_sided_vertical",
            setup: open_floor(
                plain(),
                LightDesc::rect(
                    at(Vec3::new(0.0, 0.8, -2.0)),
                    Vec3::X,
                    Vec3::Z,
                    1.5,
                    1.0,
                    800.0,
                    200.0,
                )
                .with_two_sided(true),
            ),
            // The floor beside its lower edge is about 100 nits: a near-field horizon case.
            exposure: 1.0 / 120.0,
            // Measured on lavapipe: full 0.0136, ROI 0.0220.
            bounds: (0.018, 0.029),
        },
    ]
}

/// The WP's "LTC against LGT-03": each light over an open floor that cannot see itself, so the
/// reference holds direct light only and the error is LTC's.
#[test]
fn area_lights_match_the_reference() {
    for case in cases() {
        let Some(first) = reference(&case.setup, 1) else {
            return;
        };
        let mut exposure = case.exposure;
        let share = saturated(&first, exposure);
        if share > 0.01 {
            exposure *= 0.5;
            eprintln!(
                "{}: {:.1}% saturated, exposure halved",
                case.name,
                share * 100.0
            );
        }
        let truth = to_image(&first, GOLDEN, exposure);
        let roi: Vec<bool> = first
            .iter()
            .map(|c| luminance(*c) * exposure >= 0.05)
            .collect();
        let shoot = |settings| {
            let shot = run(&case.setup, settings, RENDER, FRAMES, AVERAGED, None).expect("run");
            to_image(&shot.half(), GOLDEN, exposure)
        };
        let (full, roi_ltc) = masked(&truth, &shoot(base_settings()), &roi);
        let (point_full, roi_point) = masked(&truth, &shoot(point_settings()), &roi);
        let floor = noise_floor(&case.setup, exposure, &first).expect("second reference");
        eprintln!(
            "{}: full {full:.4} (point {point_full:.4}), ROI {roi_ltc:.4} (point {roi_point:.4}) \
             over {} pixels, noise floor {floor:.4}",
            case.name,
            roi.iter().filter(|m| **m).count()
        );
        let (full_bound, roi_bound) = case.bounds;
        // All under the High ceiling of 0.05.
        assert!(full <= full_bound, "{}: full {full}", case.name);
        assert!(roi_ltc <= roi_bound, "{}: ROI {roi_ltc}", case.name);
        assert!(
            floor < full_bound / 2.0,
            "{}: noise floor {floor}",
            case.name
        );
        // Far from a rough floor a point is nearly right, so rect_rough only reports it.
        if case.name != "rect_rough" {
            assert!(
                roi_ltc <= 0.8 * roi_point,
                "{}: LTC {roi_ltc} against point {roi_point}",
                case.name
            );
        }
    }
}

const SIGN: usize = 2;
const SIGN_GLOW: [f32; 3] = [30.0, 9.0, 3.0];

/// Test 2's floor, wall and glowing sign 0.47 m in front of the wall. `registered` makes the sign
/// an emissive-mesh light.
fn sign_scene(registered: bool) -> Setup {
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(12.0, 1.0, 12.0),
                surface: plain(),
            },
            Block {
                centre: Vec3::new(0.0, 2.0, -3.1),
                size: Vec3::new(12.0, 4.0, 0.2),
                surface: plain(),
            },
            Block {
                centre: Vec3::new(0.0, 1.4, -2.5),
                size: Vec3::new(1.2, 0.6, 0.06),
                surface: Surface::glow(SIGN_GLOW),
            },
        ],
        sun: None,
        lamp: None,
        sky: 0.0,
        eye: Vec3::new(0.6, 1.5, 2.0),
        target: Vec3::new(0.0, 1.0, -3.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: if registered { vec![SIGN] } else { Vec::new() },
    }
}

/// Distance from `p` to the box.
fn box_distance(block: &Block, p: Vec3) -> f32 {
    let (lo, hi) = (block.min(), block.max());
    let d = Vec3::new(
        (lo.x - p.x).max(p.x - hi.x).max(0.0),
        (lo.y - p.y).max(p.y - hi.y).max(0.0),
        (lo.z - p.z).max(p.z - hi.z).max(0.0),
    );
    d.length()
}

/// The world position of each pixel of a shot from its linear depth.
fn positions(setup: &Setup, shot: &Shot) -> Vec<Vec3> {
    let view = setup.view(shot.size);
    (0..shot.size * shot.size)
        .map(|i| {
            let (x, y) = (i % shot.size, i / shot.size);
            world_at(&view, x, y, shot.depth[i as usize])
        })
        .collect()
}

fn close(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance * b.abs().max(1e-6)
}

fn rgb_close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    (0..3).all(|k| close(a[k], b[k], tolerance))
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).length() <= 1e-4
}

fn rgb(light: &GpuLight) -> [f32; 3] {
    [light.color[0], light.color[1], light.color[2]]
}

/// The packed emissive-mesh parts of the last frame.
fn parts(rig: &Rig) -> Vec<GpuLight> {
    rig.lighting
        .packed_lights()
        .into_iter()
        .filter(|l| !l.is_empty() && l.emitter_drawn())
        .collect()
}

/// The WP's named test: a glowing sign registered as an emissive-mesh light lights the wall
/// behind it and the floor below, and GI does not count it a second time.
#[test]
fn emissive_mesh_lights_neighbour() {
    // The wall behind the sign is about 3 nits (ρ/π · E with E ≈ π · 30 · 0.6 form factor).
    const EXPOSURE: f32 = 1.0 / 4.0;
    let on_setup = sign_scene(true);
    let Some(mut on_rig) = Rig::new(&on_setup, base_settings(), RENDER, None) else {
        return;
    };
    let on = on_rig.shoot(FRAMES, AVERAGED);
    let sign = on_setup.blocks[SIGN];

    // 1. Counted as lights.
    let packed: Vec<GpuLight> = on_rig.lighting.packed_lights();
    let lights: Vec<(usize, GpuLight)> = packed
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, l)| !l.is_empty())
        .collect();
    assert_eq!(lights.len(), 6, "{lights:?}");
    for (_, l) in &lights {
        assert_eq!(l.kind_code(), KIND_QUAD);
        assert!(!l.two_sided() && l.emitter_drawn(), "{l:?}");
        assert!(rgb_close(rgb(l), SIGN_GLOW, 1e-4), "{l:?}");
    }
    let back = lights
        .iter()
        .find(|(_, l)| near(l.face_normal().unwrap(), Vec3::new(0.0, 0.0, -1.0)))
        .expect("a back face");
    assert!(
        near(back.1.position(), Vec3::new(0.0, 1.4, -2.53)),
        "{:?}",
        back.1
    );
    assert_eq!(on_rig.lighting.stats().emitter_parts, 6);

    // 2. In the clustered list: the froxel of the wall point behind the sign, at its depth.
    let wall = Vec3::new(0.0, 1.4, -3.0);
    let view = &on_rig.view;
    let (px, py) = pixel_of(view, wall);
    let forward = (on_setup.target - on_setup.eye).normalize_or_zero();
    let depth = (wall - on_setup.eye).dot(forward);
    let config = on_rig.lighting.cluster_config();
    let (grid, froxels) = on_rig
        .lighting
        .read_froxels(on_rig.r.device(), view.id)
        .expect("froxels");
    let tile = config.tile_px.max(1);
    let froxel = grid.index(
        px as u32 / tile,
        py as u32 / tile,
        slice_of(&config, false, depth),
    );
    assert!(
        froxels[froxel as usize].contains(&(back.0 as u32)),
        "froxel {froxel} holds {:?}, not the back face's slot {}",
        froxels[froxel as usize],
        back.0
    );

    // 5. The mechanism: GI_SOURCE leaves the drawn emission out on the sign and only there.
    let last = on_rig.read(LIT_HDR).expect("lit HDR");
    let world = positions(&on_setup, &on);
    let (mut gi_sign, mut hdr_sign) = (0.0f32, 0.0f32);
    for ((g, h), p) in on.gi.iter().zip(&last).zip(&world) {
        let h = [h[0], h[1], h[2]];
        if box_distance(&sign, *p) <= 0.01 {
            gi_sign += luminance(*g);
            hdr_sign += luminance(h);
        } else {
            assert!(
                (0..3).all(|k| (g[k] - h[k]).abs() <= 1e-5 * h[k].abs().max(1e-3)),
                "GI source {g:?} against lit {h:?} at {p:?}"
            );
        }
    }
    assert!(hdr_sign > 0.0, "no sign pixels");
    assert!(
        gi_sign <= 0.01 * hdr_sign,
        "GI source keeps {gi_sign} of the sign's {hdr_sign}"
    );

    // The ROI: the wall behind and the floor in front, without the sign itself.
    let golden_view = on_setup.view(GOLDEN);
    let boxes = [
        screen_box(
            &golden_view,
            &[
                Vec3::new(-1.5, 0.3, -3.0),
                Vec3::new(1.5, 0.3, -3.0),
                Vec3::new(-1.5, 2.6, -3.0),
                Vec3::new(1.5, 2.6, -3.0),
            ],
        ),
        screen_box(
            &golden_view,
            &[
                Vec3::new(-1.5, 0.0, -3.0),
                Vec3::new(1.5, 0.0, -3.0),
                Vec3::new(-1.5, 0.0, -1.5),
                Vec3::new(1.5, 0.0, -1.5),
            ],
        ),
    ];
    let roi: Vec<bool> = (0..GOLDEN * GOLDEN)
        .map(|i| {
            let (x, y) = (i % GOLDEN, i / GOLDEN);
            let inside = boxes
                .iter()
                .any(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h);
            let on_sign = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().any(|(dx, dy)| {
                let p = world[((2 * y + dy) * RENDER + 2 * x + dx) as usize];
                box_distance(&sign, p) <= 0.02
            });
            inside && !on_sign
        })
        .collect();
    let roi_lum = |hdr: &[[f32; 3]]| {
        let (mut sum, mut n) = (0.0, 0usize);
        for (c, m) in hdr.iter().zip(&roi) {
            if *m {
                sum += luminance(*c);
                n += 1;
            }
        }
        sum / n.max(1) as f32
    };

    // 3. Golden.
    let first = reference(&on_setup, 1).expect("reference");
    let truth = to_image(&first, GOLDEN, EXPOSURE);
    let on_half = on.half();
    let on_image = to_image(&on_half, GOLDEN, EXPOSURE);
    let (full, roi_on) = masked(&truth, &on_image, &roi);
    let shot = |registered: bool, gi: GiMethod| {
        let settings = LightingSettings {
            gi_method: gi,
            ..base_settings()
        };
        run(
            &sign_scene(registered),
            settings,
            RENDER,
            FRAMES,
            AVERAGED,
            None,
        )
        .expect("run")
        .half()
    };
    let off_half = shot(false, GiMethod::Baked);
    let (off_full, roi_off) = masked(&truth, &to_image(&off_half, GOLDEN, EXPOSURE), &roi);
    let floor = noise_floor(&on_setup, EXPOSURE, &first).expect("second reference");
    let error = flip(&truth, &on_image, DEFAULT_PPD, &[])
        .expect("flip")
        .error;
    let (shadowed, lit) = split_by_shadow(&truth, &error);
    eprintln!(
        "sign: full {full:.4} (off {off_full:.4}), ROI {roi_on:.4} (off {roi_off:.4}) over {} \
         pixels, noise floor {floor:.4}, shadowed {shadowed:.4} lit {lit:.4}",
        roi.iter().filter(|m| **m).count()
    );
    // Measured on lavapipe: full 0.1444 (off 0.5167), ROI 0.1637 (off 0.7686). Above the High
    // ceiling of 0.05: the reference holds the wall-and-floor bounce that baked GI without
    // probes leaves out (shadowed 0.1251, lit 0.1565; see the PR).
    let bound = 0.188;
    assert!(full <= bound, "full {full}");
    assert!(roi_on <= 0.8 * roi_off, "ROI {roi_on} against {roi_off}");
    assert!(floor < bound / 2.0, "noise floor {floor}");

    // 4. Not counted twice.
    let on_lum = roi_lum(&on_half);
    let ssgi_on = roi_lum(&shot(true, GiMethod::Screen));
    let ssgi_off = roi_lum(&shot(false, GiMethod::Screen));
    eprintln!("sign ROI luminance: on {on_lum}, SSGI on {ssgi_on}, SSGI off {ssgi_off}");
    let share = ssgi_off / on_lum;
    assert!(share >= 0.3, "SSGI sees too little of the sign: {share}");
    assert!(
        ssgi_on / on_lum < 1.0 + 0.5 * share,
        "SSGI counts the sign twice: {ssgi_on} against {on_lum} and {ssgi_off}"
    );
}

/// A part's centre and outward normal after the instance moves.
fn posed(rig: &Rig, position: Vec3, rotation: Quat, scale: Vec3) -> Vec<(Vec3, Vec3)> {
    let parts = rig
        .lighting
        .emitter_parts(rig.emitter.expect("emitter"))
        .expect("parts");
    let mirrored = scale.x * scale.y * scale.z < 0.0;
    let map = |v: Vec3| rotation.rotate(Vec3::new(v.x * scale.x, v.y * scale.y, v.z * scale.z));
    parts
        .iter()
        .map(|part| match *part {
            euc_lighting::EmitterPart::Quad {
                center,
                half_u,
                half_v,
            } => {
                let n = map(half_u).cross(map(half_v)).normalize_or_zero();
                (position + map(center), if mirrored { n * -1.0 } else { n })
            }
            euc_lighting::EmitterPart::Triangle { .. } => panic!("a cube has quads"),
        })
        .collect()
}

fn assert_parts_at(found: &[GpuLight], want: &[(Vec3, Vec3)]) {
    assert_eq!(found.len(), want.len());
    for (c, n) in want {
        assert!(
            found
                .iter()
                .any(|l| near(l.position(), *c) && near(l.face_normal().unwrap(), *n)),
            "no part at {c:?} facing {n:?}: {found:?}"
        );
    }
}

fn assert_glow(found: &[GpuLight], want: [f32; 3]) {
    assert_eq!(found.len(), 6);
    for l in found {
        assert!(
            rgb_close(rgb(l), want, 1e-4),
            "{:?} against {want:?}",
            rgb(l)
        );
    }
}

#[test]
fn emissive_mesh_lights_follow_their_instance() {
    const SIZE: u32 = 64;
    let setup = sign_scene(true);
    let Some(mut rig) = Rig::new(&setup, base_settings(), SIZE, None) else {
        return;
    };
    let sign = setup.blocks[SIGN];
    let id = rig.instances[SIGN];
    let step = |rig: &mut Rig| {
        rig.render();
        rig.render();
        parts(rig)
    };
    assert_glow(&step(&mut rig), SIGN_GLOW);

    // Moved and turned.
    let position = sign.centre + Vec3::new(0.5, 0.0, 0.0);
    let turn = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
    rig.r
        .scene_mut()
        .set_transform(id, at(position), turn, sign.size)
        .unwrap();
    let found = step(&mut rig);
    assert_parts_at(&found, &posed(&rig, position, turn, sign.size));

    // The instance's emission override and its material's emission.
    rig.r
        .scene_mut()
        .set_overrides(
            id,
            InstanceOverrides {
                emissive: [0.0, 0.0, 10.0],
                ..InstanceOverrides::default()
            },
        )
        .unwrap();
    assert_glow(&step(&mut rig), [30.0, 9.0, 13.0]);
    let material = rig.r.scene_mut().material_of(id).unwrap();
    let mut params = rig.r.scene_mut().material(material).unwrap();
    params.emissive = [5.0; 3];
    rig.r
        .scene_mut()
        .set_material_params(material, params)
        .unwrap();
    assert_glow(&step(&mut rig), [5.0, 5.0, 15.0]);

    // Mirrored, every normal still points out of the box.
    let mirror = Vec3::new(-sign.size.x, sign.size.y, sign.size.z);
    rig.r
        .scene_mut()
        .set_transform(id, at(sign.centre), Quat::IDENTITY, mirror)
        .unwrap();
    let found = step(&mut rig);
    assert_eq!(found.len(), 6);
    for l in &found {
        let out = l.position() - sign.centre;
        assert!(
            out.dot(l.face_normal().unwrap()) > 0.0,
            "{l:?} faces into the box"
        );
    }
    assert_parts_at(&found, &posed(&rig, sign.centre, Quat::IDENTITY, mirror));

    // The light's scale.
    let emitter = rig.emitter.unwrap();
    let mut light = EmissiveMeshLight::new(emitter, id, 200.0);
    light.scale = [0.5; 3];
    rig.lighting.set_emissive_mesh(sign_key(SIGN), light);
    assert_glow(&step(&mut rig), [2.5, 2.5, 7.5]);

    // Hidden, removed, unregistered and despawned: no parts.
    rig.r.scene_mut().set_flags(id, FLAG_HIDDEN).unwrap();
    assert!(step(&mut rig).is_empty());
    rig.r.scene_mut().set_flags(id, 0).unwrap();
    assert_eq!(step(&mut rig).len(), 6);
    rig.lighting.remove_emissive_mesh(sign_key(SIGN));
    assert!(step(&mut rig).is_empty());
    rig.lighting.set_emissive_mesh(sign_key(SIGN), light);
    assert_eq!(step(&mut rig).len(), 6);
    rig.lighting.remove_emitter(emitter);
    assert!(step(&mut rig).is_empty());
    let again = rig
        .lighting
        .add_emitter(&EmitterMesh::from_mesh(&MeshData::cube(0.5)))
        .unwrap();
    rig.lighting
        .set_emissive_mesh(sign_key(SIGN), EmissiveMeshLight::new(again, id, 200.0));
    assert_eq!(step(&mut rig).len(), 6);
    rig.r.scene_mut().despawn(id);
    assert!(step(&mut rig).is_empty());

    // Turned off by the setting: no parts, and the image of the unregistered sign.
    let disabled = with(
        base_settings(),
        &[(EMISSIVE_MESHES, SettingValue::Bool(false))],
    );
    let mut a = Rig::new(&setup, disabled, SIZE, None).unwrap();
    let a_shot = a.shoot(2, 1);
    assert!(parts(&a).is_empty());
    let b_shot = run(&sign_scene(false), base_settings(), SIZE, 2, 1, None).unwrap();
    for (x, y) in a_shot.hdr.iter().zip(&b_shot.hdr) {
        assert!(
            (0..3).all(|k| (x[k] - y[k]).abs() <= 1e-5 * y[k].abs().max(1e-3)),
            "{x:?} against {y:?}"
        );
    }

    // An ECS entity's emissive-mesh light gives the same parts as the handle's.
    let mut c = Rig::new(&setup, base_settings(), SIZE, None).unwrap();
    let handle_parts = step(&mut c);
    c.lighting.remove_emissive_mesh(sign_key(SIGN));
    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(
            entity,
            EmissiveMeshLight::new(c.emitter.unwrap(), c.instances[SIGN], 200.0),
        )
        .unwrap();
    c.r.extract(&world);
    let ecs_parts = step(&mut c);
    assert_eq!(ecs_parts.len(), 6);
    for l in &handle_parts {
        assert!(ecs_parts.contains(l), "{l:?} is not among {ecs_parts:?}");
    }
}

/// Mean luminance of the floor pixels within `half` metres of `(x, z)`, at [`GOLDEN`].
fn patch(setup: &Setup, shot: &Shot, x: f32, z: f32, half: f32) -> f32 {
    let view = setup.view(shot.size);
    let rect = screen_box(
        &view,
        &[
            Vec3::new(x - half, 0.0, z - half),
            Vec3::new(x + half, 0.0, z - half),
            Vec3::new(x - half, 0.0, z + half),
            Vec3::new(x + half, 0.0, z + half),
        ],
    );
    let (mut sum, mut n) = (0.0, 0usize);
    for py in rect.y..rect.y + rect.h {
        for px in rect.x..rect.x + rect.w {
            let i = (py * shot.size + px) as usize;
            let p = world_at(&view, px, py, shot.depth[i]);
            if p.y.abs() < 0.02 && (p.x - x).abs() <= half && (p.z - z).abs() <= half {
                sum += luminance(shot.hdr[i]);
                n += 1;
            }
        }
    }
    assert!(n > 0, "no floor pixels at ({x}, {z})");
    sum / n as f32
}

#[test]
fn area_light_shadows() {
    let light = LightDesc::rect(
        at(Vec3::new(0.0, 3.0, 0.0)),
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::X,
        1.0,
        1.0,
        2000.0,
        200.0,
    );
    let setup = Setup {
        blocks: vec![
            floor(plain()),
            Block {
                centre: Vec3::new(0.0, 1.0, 0.0),
                size: Vec3::new(1.0, 0.1, 1.0),
                surface: plain(),
            },
        ],
        eye: Vec3::new(0.0, 4.0, 4.0),
        target: Vec3::ZERO,
        ..open_floor(plain(), light)
    };
    let shadowed = Setup {
        areas: vec![light.with_shadows(true)],
        ..setup.clone()
    };
    let settings = with(
        base_settings(),
        &[(LOCAL_RESOLUTION, SettingValue::Int(512))],
    );
    let shoot = |setup: &Setup, settings| run(setup, settings, GOLDEN, 2, 1, None);
    let Some(off) = shoot(&setup, settings) else {
        return;
    };
    let on = shoot(&shadowed, settings).unwrap();
    let none = shoot(
        &shadowed,
        with(settings, &[(MAX_LOCAL_LIGHTS, SettingValue::Int(0))]),
    )
    .unwrap();
    let contact = |on: bool| {
        let s = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(on))]);
        patch(&shadowed, &shoot(&shadowed, s).unwrap(), 2.0, 0.0, 0.15)
    };
    let under = |shot: &Shot| patch(&setup, shot, 0.0, 0.0, 0.15);
    let lit = |shot: &Shot| patch(&setup, shot, 2.0, 0.0, 0.15);
    eprintln!(
        "under the slab: {} shadowed, {} not; lit patch {} and {}",
        under(&on),
        under(&off),
        lit(&on),
        lit(&off)
    );
    assert!(under(&on) <= 0.1 * under(&off));
    assert!(close(lit(&on), lit(&off), 0.02), "acne or leakage");
    for (a, b) in none.hdr.iter().zip(&off.hdr) {
        assert!(
            (0..3).all(|k| (a[k] - b[k]).abs() <= 1e-5 * b[k].abs().max(1e-3)),
            "{a:?} against {b:?}"
        );
    }
    let (with_contact, without) = (contact(true), contact(false));
    assert!(
        close(with_contact, without, 0.005),
        "contact shadows change the lit patch: {with_contact} against {without}"
    );
}

#[test]
fn area_lights_toggle_by_settings() {
    let setup = rect_glossy();
    let shoot = |settings| run(&setup, settings, GOLDEN, 2, 1, None);
    let Some(ltc) = shoot(base_settings()) else {
        return;
    };
    let point = shoot(point_settings()).unwrap();
    let restored = shoot(with(point_settings(), &[(AREA_SHADING, text("ltc"))])).unwrap();
    assert!(
        ltc.hdr != point.hdr,
        "r.light.area_shading = point changes nothing"
    );
    assert!(ltc.hdr == restored.hdr, "ltc does not restore the image");
}
