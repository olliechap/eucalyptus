//! GPU tests of character skinning and drawing on whatever adapter is present (lavapipe here).
//! Each test returns early when there is no adapter.

use euc_char_render::{
    middle_ring_ratio, morph_point, skin_normal, skin_point, skin_point_dq, twist_arm_mesh,
    twist_pose, CharacterDesc, CharacterFeature, CharacterLod, CharacterTier, Characters,
    MorphTarget, MorphTargets, SkinProfile, SkinWeights, SkinningMethod,
};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_renderer::{DebugView, FrameInput, Mat4, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn setup() -> Option<(Renderer, Characters, euc_char_render::PassTimings)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let timings = feature.timings();
    r.add_feature(Box::new(feature)).expect("feature");
    Some((r, characters, timings))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

fn pixel(image: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2]]
}

/// A bar 2 m tall: rings of four vertices at five heights. The lower rings follow joint 0, the
/// middle ring is shared, the upper rings follow joint 1. Two extra rings test weights that do
/// not sum to one and a joint the pose does not have.
fn two_bone_bar() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 7] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.25, [0, 1, 0, 0], [0.1, 0.3, 0.0, 0.0]),
        (1.5, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.75, [1, 5, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    for (y, joints, weights) in rings {
        for (x, z) in [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            mesh.positions.push([x, y, z]);
            mesh.uvs.push([x + 0.5, y * 0.5]);
            mesh.joints.push(joints);
            mesh.weights.push(weights);
        }
    }
    for ring in 0..rings.len() as u32 - 1 {
        for side in 0..4 {
            let a = ring * 4 + side;
            let b = ring * 4 + (side + 1) % 4;
            mesh.indices.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

fn pose(angle: f32) -> [Transform; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::Z, angle);
    [
        Transform {
            translation: Vec3::new(0.1, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        },
        Transform {
            translation: pivot - rotation.rotate(pivot) + Vec3::new(0.0, 0.0, 0.05),
            rotation,
            scale: Vec3::ONE,
        },
    ]
}

fn matrices(joints: &[Transform]) -> Vec<Mat4> {
    joints
        .iter()
        .map(|t| euc_renderer::math::instance_matrix(t, Vec3::ZERO))
        .collect()
}

fn near(a: [f32; 3], b: Vec3, tolerance: f32) -> bool {
    (a[0] - b.x).abs() <= tolerance
        && (a[1] - b.y).abs() <= tolerance
        && (a[2] - b.z).abs() <= tolerance
}

#[test]
fn gpu_skinning_matches_the_cpu_skinning_for_a_two_bone_mesh() {
    let Some((mut r, characters, timings)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mesh = two_bone_bar();
    let mesh_id = characters
        .add_mesh(&device, r.scene_mut(), &mesh)
        .expect("mesh");
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.45, 0.4]).standard_material());
    let id = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh_id, material, WorldPos::ORIGIN),
        )
        .expect("spawn");
    let first = pose(0.9);
    characters
        .set_pose(r.scene_mut(), id, &matrices(&first))
        .unwrap();
    r.render(&FrameInput {
        views: &[camera()],
        time: 0.0,
    })
    .expect("frame");
    let skinned = characters.read_skinned(&device, id).expect("readback");
    assert_eq!(skinned.len(), mesh.positions.len());
    let weights = |i: usize| SkinWeights {
        joints: mesh.joints[i],
        weights: mesh.weights[i],
    };
    let point = |i: usize| {
        let p = mesh.positions[i];
        Vec3::new(p[0], p[1], p[2])
    };
    for (i, v) in skinned.iter().enumerate() {
        let expected = skin_point(point(i), &first, weights(i));
        assert!(
            near(v.position, expected, 1e-4),
            "vertex {i}: {v:?} vs {expected:?}"
        );
        let n = mesh.normals[i];
        let expected_n = skin_normal(Vec3::new(n[0], n[1], n[2]), &first, weights(i));
        assert!(
            near(v.normal, expected_n, 1e-3),
            "normal {i}: {v:?} vs {expected_n:?}"
        );
        assert_eq!(v.uv, mesh.uvs[i]);
        // First frame: no motion.
        assert_eq!(v.previous, v.position);
    }
    // The top ring really moves with joint 1.
    let top = skin_point(point(24), &first, weights(24));
    assert!((top - point(24)).length() > 0.5);

    // A second pose: current follows it, previous holds the first.
    let second = pose(-0.4);
    characters
        .set_pose(r.scene_mut(), id, &matrices(&second))
        .unwrap();
    r.render(&FrameInput {
        views: &[camera()],
        time: 0.1,
    })
    .expect("frame");
    let skinned = characters.read_skinned(&device, id).expect("readback");
    for (i, v) in skinned.iter().enumerate() {
        let now = skin_point(point(i), &second, weights(i));
        let before = skin_point(point(i), &first, weights(i));
        assert!(near(v.position, now, 1e-4), "vertex {i}");
        assert!(near(v.previous, before, 1e-4), "previous {i}");
    }
    let report = r.last_report();
    // Geometry skins the characters; character rendering only draws them (GEOM-04).
    for pass in ["view0/geo.skin", "view0/char.gbuffer"] {
        assert!(
            report.passes.iter().any(|p| p == pass),
            "{:?}",
            report.passes
        );
    }
    assert_eq!(
        characters.stats().skinned_vertices,
        mesh.positions.len() as u32
    );
    for (pass, ms) in timings.read(&device) {
        println!("lavapipe GPU time {pass}: {ms:.3} ms");
        assert!(ms >= 0.0);
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_skinned_character_renders_where_its_joint_puts_it() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let albedo = [0.2, 0.4, 0.6];
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo(albedo).standard_material());
    let id = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh, material, WorldPos::ORIGIN),
        )
        .unwrap();
    characters
        .set_pose_rows(
            r.scene_mut(),
            id,
            &[[1.0, 0.0, 0.0, 1.2, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]],
        )
        .unwrap();
    r.set_debug_view(DebugView::Albedo);
    // A shadow view looking down -Z at the moved box, drawn in the same frame.
    let shadow = View::shadow(ViewId(1), at(1.2, 0.0, 5.0), 2.0, 10.0, 32);
    let views = [camera(), shadow.clone()];
    let image = r
        .render_and_capture(&views, ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    // The joint moved the box 1.2 m right: the centre is empty, the right side has the albedo.
    assert_eq!(pixel(&image, SIZE / 2 - 8, SIZE / 2), [0, 0, 0]);
    let srgb = |linear: f32| {
        let c = if linear <= 0.003_130_8 {
            linear * 12.92
        } else {
            1.055 * linear.powf(1.0 / 2.4) - 0.055
        };
        (c * 255.0 + 0.5) as u8
    };
    let right = pixel(&image, 52, SIZE / 2);
    for c in 0..3 {
        assert!(right[c].abs_diff(srgb(albedo[c])) <= 2, "albedo {right:?}");
    }
    // The renderer's own skinned bin did not draw it a second time.
    assert_eq!(
        r.feature_counters("renderer.direct_draws"),
        vec![
            ("draws.static", 0),
            ("draws.skinned", 0),
            ("draws.mirrored", 0),
            ("draws.two_sided", 0)
        ]
    );
    assert_eq!(
        r.feature_counters(CharacterFeature::NAME),
        vec![
            ("characters", 1),
            ("skinned_vertices", 24),
            ("drawn", 2),
            ("unseen", 0)
        ]
    );
    let depth = r.capture(ViewId(1)).unwrap().to_f32().unwrap();
    assert!(
        depth[16 * 32 + 16][0] > 0.0,
        "the character casts into the shadow view"
    );
    assert!(r
        .last_report()
        .passes
        .iter()
        .any(|p| p == "view1/char.shadow_depth"));

    // Lit, the box is brighter than the sky, and moving the joint shows as motion.
    r.set_debug_view(DebugView::MotionVectors);
    characters
        .set_pose(
            r.scene_mut(),
            id,
            &[Mat4::from_translation(Vec3::new(1.3, 0.0, 0.0))],
        )
        .unwrap();
    let image = r
        .render_and_capture(&views, ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    let motion = pixel(&image, 52, SIZE / 2);
    assert!(motion[0] > srgb(0.5) + 5, "motion {motion:?}");
    r.set_debug_view(DebugView::None);
    let image = r
        .render_and_capture(&views, ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    let lit = pixel(&image, 52, SIZE / 2);
    let sky = pixel(&image, 2, 2);
    let sum = |p: [u8; 3]| p.iter().map(|c| *c as u32).sum::<u32>();
    assert!(sum(lit) > sum(sky) + 30, "lit {lit:?} sky {sky:?}");

    // Despawning removes it.
    characters.despawn(r.scene_mut(), id);
    assert!(characters.is_empty());
    assert!(r.scene().is_empty());
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn each_view_draws_only_the_characters_in_its_frustum() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mesh = characters
        .add_mesh(&device, r.scene_mut(), &two_bone_bar())
        .unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.2, 0.4, 0.6]).standard_material());
    // One bar in front of the camera, and one 4 m to its right, outside the view.
    let seen = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh, material, at(0.0, -1.0, 0.0)),
        )
        .unwrap();
    let aside = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh, material, at(4.0, -1.0, 0.0)),
        )
        .unwrap();
    let (near_bounds, aside_bounds) = (
        characters.bounds(r.scene(), seen).unwrap(),
        characters.bounds(r.scene(), aside).unwrap(),
    );
    assert!((near_bounds.1 - aside_bounds.1).abs() < 1e-6);
    // A second view from the same place looks the other way and sees neither.
    let behind = View::perspective(ViewId(1), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE)
        .looking_at(at(0.0, 0.0, 8.0));
    let views = [camera(), behind];
    r.set_debug_view(DebugView::Albedo);
    let image = r
        .render_and_capture(&views, ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    assert_eq!(characters.drawn(ViewId(0)), 1);
    assert_eq!(characters.drawn(ViewId(1)), 0);
    assert_ne!(pixel(&image, SIZE / 2, SIZE / 2), [0, 0, 0]);
    // Right of the first bar, where the second bar's upper half will reach, is empty.
    let right_side = |image: &[u8]| {
        (0..SIZE)
            .flat_map(|y| (40..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel(image, x, y) != [0, 0, 0])
            .count()
    };
    assert_eq!(right_side(&image), 0);
    let passes = &r.last_report().passes;
    assert!(passes.iter().any(|p| p == "view0/char.gbuffer"));
    assert!(!passes.iter().any(|p| p == "view1/char.gbuffer"));
    assert_eq!(
        r.feature_counters(CharacterFeature::NAME),
        vec![
            ("characters", 1),
            ("skinned_vertices", 28),
            ("drawn", 1),
            ("unseen", 1)
        ]
    );

    // Its upper joint reaches 3 m left, into the view: the bounds follow the pose.
    let reach = [
        Mat4::IDENTITY,
        Mat4::from_translation(Vec3::new(-3.0, 0.0, 0.0)),
    ];
    characters.set_pose(r.scene_mut(), aside, &reach).unwrap();
    assert!(characters.bounds(r.scene(), aside).unwrap().1 > aside_bounds.1 + 1.0);
    let image = r
        .render_and_capture(&views, ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    assert_eq!(characters.drawn(ViewId(0)), 2);
    assert_eq!(characters.drawn(ViewId(1)), 0);
    assert!(right_side(&image) > 40, "the reaching half is drawn");
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_faded_character_loses_that_share_of_its_pixels() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.8, 0.8, 0.8]).standard_material());
    let id = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh, material, WorldPos::ORIGIN),
        )
        .unwrap();
    r.set_debug_view(DebugView::Albedo);
    let mut drawn = |fade: f32| {
        characters.set_fade(id, fade).unwrap();
        let image = r
            .render_and_capture(&[camera()], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap();
        image.chunks(4).filter(|p| p[0] > 0).count()
    };
    let solid = drawn(0.0);
    assert!(solid > 100, "{solid} pixels");
    let half = drawn(0.5);
    let share = half as f32 / solid as f32;
    assert!((0.35..0.65).contains(&share), "{half} of {solid} pixels");
    assert_eq!(drawn(1.0), 0);
    // Out of range fades are clamped; unknown characters are refused.
    characters.set_fade(id, 3.0).unwrap();
    assert_eq!(characters.fade(id), Some(1.0));
    characters.despawn(r.scene_mut(), id);
    assert!(characters.set_fade(id, 0.5).is_err());
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn static_meshes_are_refused() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let error = characters
        .add_mesh(&device, r.scene_mut(), &MeshData::cube(0.5))
        .unwrap_err();
    assert!(matches!(error, euc_char_render::CharacterError::NotSkinned));
}

fn arm_points(mesh: &MeshData) -> impl Iterator<Item = (Vec3, SkinWeights)> + '_ {
    mesh.positions.iter().enumerate().map(|(i, p)| {
        (
            Vec3::new(p[0], p[1], p[2]),
            SkinWeights {
                joints: mesh.joints[i],
                weights: mesh.weights[i],
            },
        )
    })
}

#[test]
fn dq_skinning_preserves_volume_on_twist() {
    let mesh = twist_arm_mesh();
    // On the CPU oracles: linear blending collapses the middle of the arm as the twist grows,
    // dual quaternions keep its cross-section.
    for degrees in [90.0f32, 135.0, 170.0] {
        let joints = twist_pose(degrees.to_radians());
        let linear: Vec<Vec3> = arm_points(&mesh)
            .map(|(p, w)| skin_point(p, &joints, w))
            .collect();
        let dq: Vec<Vec3> = arm_points(&mesh)
            .map(|(p, w)| skin_point_dq(p, &joints, w))
            .collect();
        let (linear, dq) = (middle_ring_ratio(&linear), middle_ring_ratio(&dq));
        assert!((dq - 1.0).abs() < 0.01, "{degrees}°: dual quaternions {dq}");
        assert!(linear < 0.75, "{degrees}°: linear {linear}");
        assert!(dq > linear);
    }

    // On the GPU: a mesh set to dual quaternions skins that way while geometry's method stays
    // linear, and another mesh's characters stay linear.
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let twisted = characters
        .add_mesh(&device, r.scene_mut(), &mesh)
        .expect("mesh");
    let plain = characters
        .add_mesh(&device, r.scene_mut(), &mesh)
        .expect("mesh");
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.45, 0.4]).standard_material());
    let spawn = |r: &mut Renderer, mesh, x| {
        characters
            .spawn(
                r.scene_mut(),
                CharacterDesc::new(mesh, material, at(x, -1.0, 0.0)),
            )
            .expect("spawn")
    };
    // One spawned before the mesh is set, one after: both follow the mesh.
    let before = spawn(&mut r, twisted, -0.5);
    characters
        .set_mesh_skinning(twisted, Some(SkinningMethod::DualQuat))
        .unwrap();
    let after = spawn(&mut r, twisted, 0.0);
    let linear = spawn(&mut r, plain, 0.5);
    assert_eq!(characters.skinning().method(), SkinningMethod::Linear);
    assert_eq!(characters.mesh_skinning(plain), None);
    let joints = twist_pose(170f32.to_radians());
    for id in [before, after, linear] {
        characters
            .set_pose(r.scene_mut(), id, &matrices(&joints))
            .unwrap();
    }
    r.render(&FrameInput {
        views: &[camera()],
        time: 0.0,
    })
    .expect("frame");
    let ratio = |id| {
        let positions = positions_of(&characters.read_skinned(&device, id).expect("readback"));
        let r = middle_ring_ratio(&positions);
        (positions, r)
    };
    for id in [before, after] {
        assert_eq!(
            characters.skinning_method(id),
            Some(SkinningMethod::DualQuat)
        );
        let (positions, r) = ratio(id);
        assert!((r - 1.0).abs() < 0.01, "{r}");
        for (v, (p, w)) in positions.iter().zip(arm_points(&mesh)) {
            assert!(near([v.x, v.y, v.z], skin_point_dq(p, &joints, w), 1e-4));
        }
    }
    assert_eq!(
        characters.skinning_method(linear),
        Some(SkinningMethod::Linear)
    );
    assert!(ratio(linear).1 < 0.75);
    // Back to the default.
    characters.set_mesh_skinning(twisted, None).unwrap();
    assert_eq!(
        characters.skinning_method(after),
        Some(SkinningMethod::Linear)
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

fn positions_of(skinned: &[euc_char_render::SkinnedVertex]) -> Vec<Vec3> {
    skinned
        .iter()
        .map(|v| Vec3::new(v.position[0], v.position[1], v.position[2]))
        .collect()
}

#[test]
fn unseen_character_not_skinned() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mesh = two_bone_bar();
    let mesh_id = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.5, 0.5, 0.5]).standard_material());
    let spawn = |r: &mut Renderer, position: WorldPos, cast_shadow: bool| {
        let desc = CharacterDesc {
            cast_shadow,
            ..CharacterDesc::new(mesh_id, material, position)
        };
        characters.spawn(r.scene_mut(), desc).unwrap()
    };
    // The camera at z = 4 looks at the origin. In front of it: `seen`. Behind it, under a
    // shadow view that covers x and z within 3 m of (0, 8): `shadowed`, which casts shadows,
    // and `no_shadow`, which does not. Far behind it, under no view: `behind`.
    let seen = spawn(&mut r, at(0.0, -1.0, 0.0), true);
    let shadowed = spawn(&mut r, at(0.0, -1.0, 8.0), true);
    let no_shadow = spawn(&mut r, at(1.5, -1.0, 8.0), false);
    let behind = spawn(&mut r, at(0.0, -1.0, 30.0), true);
    let shadow =
        View::shadow(ViewId(1), at(0.0, 10.0, 8.0), 6.0, 20.0, 32).looking_at(at(0.0, 0.0, 8.0));
    let views = [camera(), shadow];
    let frame = |r: &mut Renderer, views: &[View], time: f32| {
        r.render(&FrameInput { views, time }).expect("frame");
    };
    // `behind` takes a pose while unseen.
    let joints = [
        Transform::IDENTITY,
        Transform {
            translation: Vec3::new(0.5, 0.0, 0.0),
            ..Transform::IDENTITY
        },
    ];
    characters
        .set_pose(r.scene_mut(), behind, &matrices(&joints))
        .unwrap();
    frame(&mut r, &views, 0.0);
    let stats = characters.stats();
    assert_eq!((stats.characters, stats.unseen), (2, 2));
    assert_eq!(stats.skinned_vertices, 2 * mesh.positions.len() as u32);
    let skinning = characters.skinning().stats();
    assert_eq!((skinning.instances, skinning.skipped), (2, 2));
    assert_eq!(characters.drawn(ViewId(0)), 1);
    // Seen only by the shadow view, a shadow caster is still skinned and drawn there.
    assert_eq!(characters.drawn(ViewId(1)), 1);
    let counters = r.feature_counters(CharacterFeature::NAME);
    assert!(counters.contains(&("unseen", 2)), "{counters:?}");
    assert!(counters.contains(&("characters", 2)), "{counters:?}");
    let shadowed_vertices = characters.read_skinned(&device, shadowed).unwrap();
    assert!(near(
        shadowed_vertices[0].position,
        Vec3::new(-0.2, 0.0, -0.2),
        1e-4
    ));

    // The camera turns round to see `behind` alone: it is skinned that frame with the pose it
    // took while unseen, and the rest are left out.
    let back = View::perspective(ViewId(0), at(0.0, 0.0, 26.0), 1.0, SIZE, SIZE)
        .looking_at(at(0.0, 0.0, 30.0));
    frame(&mut r, std::slice::from_ref(&back), 0.1);
    let stats = characters.stats();
    assert_eq!((stats.characters, stats.unseen), (1, 3));
    let posed = characters.read_skinned(&device, behind).unwrap();
    for (i, v) in posed.iter().enumerate() {
        let p = mesh.positions[i];
        let weights = SkinWeights {
            joints: mesh.joints[i],
            weights: mesh.weights[i],
        };
        let expected = skin_point(Vec3::new(p[0], p[1], p[2]), &joints, weights);
        assert!(near(v.position, expected, 1e-4), "vertex {i}");
    }
    assert_eq!(characters.drawn(ViewId(0)), 1);

    // LODs come from the main view: `behind` is 4 m away at about 57 degrees, the hero LOD; a
    // Minimal tier never draws above the impostor.
    assert_eq!(characters.lod(behind), Some(CharacterLod::Hero));
    characters.set_tier(behind, CharacterTier::Minimal).unwrap();
    frame(&mut r, &[back], 0.2);
    assert_eq!(characters.lod(behind), Some(CharacterLod::Impostor));
    assert_eq!(characters.stats().lods, [0, 0, 0, 1]);
    let _ = (seen, no_shadow);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

// ---------------------------------------------------------------- blendshapes (CHAR-04)

/// Two morph targets on the bar: `lift` raises the top ring 0.4 m and swells it 0.1 m out with
/// a normal delta; `push` moves the lowest ring 0.3 m along +Z.
fn bar_morphs(mesh: &MeshData) -> MorphTargets {
    let n = mesh.positions.len();
    let mut lift = MorphTarget {
        name: "lift".into(),
        positions: vec![[0.0; 3]; n],
        normals: vec![[0.0; 3]; n],
    };
    let mut push = MorphTarget {
        name: "push".into(),
        positions: vec![[0.0; 3]; n],
        normals: Vec::new(),
    };
    for i in 24..28 {
        let p = mesh.positions[i];
        lift.positions[i] = [p[0] * 0.5, 0.4, p[2] * 0.5];
        lift.normals[i] = [0.0, 0.25, 0.0];
    }
    for i in 0..4 {
        push.positions[i] = [0.0, 0.0, 0.3];
    }
    MorphTargets {
        targets: vec![lift, push],
    }
}

fn frame(r: &mut Renderer, time: f32) {
    r.render(&FrameInput {
        views: &[camera()],
        time,
    })
    .expect("frame");
}

#[test]
fn zero_weights_match_bind_pose() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mesh = two_bone_bar();
    let plain = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    let morphed = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    characters
        .set_mesh_morphs(morphed, bar_morphs(&mesh))
        .unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.45, 0.4]).standard_material());
    let a = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(plain, material, WorldPos::ORIGIN),
        )
        .unwrap();
    let b = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(morphed, material, WorldPos::ORIGIN),
        )
        .unwrap();
    assert_eq!(characters.morph_weights(a), None, "no morph targets");
    assert_eq!(characters.morph_weights(b), Some(vec![0.0, 0.0]));
    let joints = matrices(&pose(0.6));
    for id in [a, b] {
        characters.set_pose(r.scene_mut(), id, &joints).unwrap();
    }
    frame(&mut r, 0.0);
    let skinning = characters.skinning();
    assert_eq!(
        skinning.stats().morph_targets,
        0,
        "zero weights read no target"
    );
    assert_eq!(
        characters.read_skinned(&device, a).unwrap(),
        characters.read_skinned(&device, b).unwrap(),
        "weight 0 is the mesh as it is"
    );
    // Weights up for a frame and back down: once the previous frame's weights are zero too,
    // the morphed character is exactly the plain one again.
    characters.set_morph_weights(b, &[1.0, 0.5]).unwrap();
    frame(&mut r, 0.1);
    assert_eq!(skinning.stats().morph_targets, 2);
    assert_ne!(
        characters.read_skinned(&device, a).unwrap(),
        characters.read_skinned(&device, b).unwrap()
    );
    characters.set_morph_weights(b, &[]).unwrap();
    frame(&mut r, 0.2);
    assert_eq!(
        skinning.stats().morph_targets,
        2,
        "last frame's weights still move `previous`"
    );
    frame(&mut r, 0.3);
    assert_eq!(skinning.stats().morph_targets, 0);
    assert_eq!(
        characters.read_skinned(&device, a).unwrap(),
        characters.read_skinned(&device, b).unwrap()
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn blendshape_weight_round_trip() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mesh = two_bone_bar();
    let morphs = bar_morphs(&mesh);
    let mesh_id = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    characters.set_mesh_morphs(mesh_id, morphs.clone()).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.45, 0.4]).standard_material());
    let id = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh_id, material, WorldPos::ORIGIN),
        )
        .unwrap();
    let first = pose(0.5);
    characters
        .set_pose(r.scene_mut(), id, &matrices(&first))
        .unwrap();
    let w1 = [0.75, -0.5];
    characters.set_morph_weights(id, &w1).unwrap();
    assert_eq!(characters.morph_weights(id), Some(w1.to_vec()));
    frame(&mut r, 0.0);
    let weights = |i: usize| SkinWeights {
        joints: mesh.joints[i],
        weights: mesh.weights[i],
    };
    let point = |i: usize| {
        let p = mesh.positions[i];
        Vec3::new(p[0], p[1], p[2])
    };
    let skinned = characters.read_skinned(&device, id).unwrap();
    for (i, v) in skinned.iter().enumerate() {
        let want = skin_point(morph_point(point(i), i, &morphs, &w1), &first, weights(i));
        assert!(
            near(v.position, want, 1e-4),
            "vertex {i}: {v:?} vs {want:?}"
        );
    }
    // The morphed top ring and the pushed bottom ring stay inside the posed bounds.
    let (center, radius) = characters.bounds(r.scene(), id).unwrap();
    for v in &skinned {
        let p = Vec3::new(v.position[0], v.position[1], v.position[2]);
        assert!(
            (p - center).length() <= radius + 1e-4,
            "{p:?} outside the sphere"
        );
    }

    // A second frame with new weights and a new pose: `previous` holds the first frame's
    // weights through the first pose, for motion vectors.
    let second = pose(-0.3);
    let w2 = [0.2];
    characters
        .set_pose(r.scene_mut(), id, &matrices(&second))
        .unwrap();
    characters.set_morph_weights(id, &w2).unwrap();
    assert_eq!(characters.morph_weights(id), Some(vec![0.2, 0.0]));
    frame(&mut r, 0.1);
    for (i, v) in characters
        .read_skinned(&device, id)
        .unwrap()
        .iter()
        .enumerate()
    {
        let now = skin_point(
            morph_point(point(i), i, &morphs, &[0.2, 0.0]),
            &second,
            weights(i),
        );
        let before = skin_point(morph_point(point(i), i, &morphs, &w1), &first, weights(i));
        assert!(near(v.position, now, 1e-4), "vertex {i}");
        assert!(near(v.previous, before, 1e-4), "previous {i}");
    }

    assert!(
        characters.set_morph_weights(id, &[0.0; 3]).is_err(),
        "more weights than targets"
    );
    assert!(characters.set_morph_weights(id, &[f32::NAN]).is_err());
    let mut short = morphs.clone();
    short.targets[0].positions.pop();
    assert!(
        characters.set_mesh_morphs(mesh_id, short).is_err(),
        "a delta per vertex"
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// At full weight a morphed character draws as a mesh with the deltas baked in.
#[test]
fn full_weight_draws_like_the_baked_mesh() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mesh = two_bone_bar();
    let morphs = bar_morphs(&mesh);
    let mut baked = mesh.clone();
    for t in &morphs.targets {
        for (i, d) in t.positions.iter().enumerate() {
            for (b, d) in baked.positions[i].iter_mut().zip(d) {
                *b += d;
            }
        }
        for (i, d) in t.normals.iter().enumerate() {
            for (b, d) in baked.normals[i].iter_mut().zip(d) {
                *b += d;
            }
        }
    }
    let morphed = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    characters.set_mesh_morphs(morphed, morphs).unwrap();
    let reference = characters.add_mesh(&device, r.scene_mut(), &baked).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.45, 0.4]).standard_material());
    let joints = matrices(&pose(0.4));
    let mut images = Vec::new();
    for (mesh_id, weights) in [(morphed, Some([1.0, 1.0])), (reference, None)] {
        let id = characters
            .spawn(
                r.scene_mut(),
                CharacterDesc::new(mesh_id, material, WorldPos::ORIGIN),
            )
            .unwrap();
        characters.set_pose(r.scene_mut(), id, &joints).unwrap();
        if let Some(w) = weights {
            characters.set_morph_weights(id, &w).unwrap();
        }
        // Two frames, so last frame's weights match this frame's and nothing moves.
        frame(&mut r, 0.0);
        let image = r
            .render_and_capture(&[camera()], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap();
        characters.despawn(r.scene_mut(), id);
        images.push(image);
    }
    assert!(images[0].chunks(4).any(|p| p[0] > 0), "the character shows");
    let worst = images[0]
        .iter()
        .zip(&images[1])
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(worst <= 2, "largest channel difference {worst}");
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// A two-part skinned box (its +Z face one part, the rest the other) draws each part with its
/// own material from one skinned copy: one character, its vertices skinned once.
#[test]
fn a_two_material_character_is_skinned_once_and_draws_both() {
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let (mut front, mut rest) = (Vec::new(), Vec::new());
    for tri in cube.indices.chunks(3) {
        let on_front = tri.iter().all(|&i| cube.positions[i as usize][2] > 0.49);
        if on_front { &mut front } else { &mut rest }.extend_from_slice(tri);
    }
    let split = rest.len() as u32;
    cube.indices = [rest, front].concat();
    cube.submeshes = vec![0..split, split..cube.indices.len() as u32];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let red = r.scene_mut().add_material(euc_renderer::MaterialParams {
        base_color: [0.8, 0.05, 0.05, 1.0],
        ..euc_renderer::MaterialParams::default()
    });
    let blue = r.scene_mut().add_material(euc_renderer::MaterialParams {
        base_color: [0.05, 0.05, 0.8, 1.0],
        ..euc_renderer::MaterialParams::default()
    });
    let id = characters
        .spawn_parts(
            r.scene_mut(),
            CharacterDesc::new(mesh, red, WorldPos::ORIGIN),
            &[red, blue],
        )
        .unwrap();
    assert_eq!(characters.part_instances(id).len(), 1);
    assert!(characters
        .set_part_materials(r.scene_mut(), id, &[red, blue, red])
        .is_err());
    r.set_debug_view(DebugView::Albedo);
    let view = View::perspective(ViewId(0), at(2.5, 2.0, 3.5), 1.0, SIZE, SIZE)
        .looking_at(WorldPos::ORIGIN);
    let image = r
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    let (mut reds, mut blues) = (0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = pixel(&image, x, y);
            reds += u32::from(p[0] > 150 && p[2] < 90);
            blues += u32::from(p[2] > 150 && p[0] < 90);
        }
    }
    assert!(reds > 100 && blues > 100, "red {reds}, blue {blues}");
    let counters = r.feature_counters(CharacterFeature::NAME);
    assert!(counters.contains(&("characters", 1)), "{counters:?}");
    assert!(counters.contains(&("skinned_vertices", 24)), "{counters:?}");
    // Moving the character moves its part; despawning removes both instances.
    characters
        .set_transform(
            r.scene_mut(),
            id,
            at(5.0, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    let part = characters.part_instances(id)[0];
    assert_eq!(r.scene().pose(part).unwrap().0, at(5.0, 0.0, 0.0));
    // A tint set on the character's own instance reaches its part at the next frame.
    let own = characters.instance(id).unwrap();
    let tinted = euc_renderer::InstanceOverrides {
        tint: [0.2, 1.0, 0.2, 1.0],
        ..r.scene().overrides(own).unwrap()
    };
    r.scene_mut().set_overrides(own, tinted).unwrap();
    r.render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap();
    assert_eq!(r.scene().overrides(part), Some(tinted));
    characters.despawn(r.scene_mut(), id);
    assert!(r.scene().is_empty());
    // A character whose own instance is despawned directly takes its parts with it.
    let id = characters
        .spawn_parts(
            r.scene_mut(),
            CharacterDesc::new(mesh, red, WorldPos::ORIGIN),
            &[red, blue],
        )
        .unwrap();
    let own = characters.instance(id).unwrap();
    r.scene_mut().despawn(own);
    r.render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap();
    assert!(
        r.scene().is_empty(),
        "the hidden part instance was despawned"
    );
    assert!(characters.part_instances(id).is_empty());
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// REND-59: a character with the flags fades by the view's distances, beside its own fade; one
/// without them, or in a view that fades nothing, is whole.
#[test]
fn a_character_fades_by_the_view_only_with_its_flags() {
    use euc_renderer::{ViewFade, FLAG_CAST_SHADOW, FLAG_HIDDEN, FLAG_NEAR_FADE, FLAG_SIGHT_FADE};
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    cube.submeshes = vec![0..18, 18..36];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.8, 0.8, 0.8]).standard_material());
    let desc = CharacterDesc::new(mesh, material, WorldPos::ORIGIN);
    let id = characters.spawn(r.scene_mut(), desc).unwrap();
    characters
        .set_fade_flags(r.scene_mut(), id, FLAG_NEAR_FADE | 1 << 20)
        .unwrap();
    // A part made after the flags were set has them too, and nothing else is changed.
    characters
        .set_part_materials(r.scene_mut(), id, &[material, material])
        .unwrap();
    let own = characters.instance(id).unwrap();
    let part = characters.part_instances(id)[0];
    let flags = |r: &Renderer, i| r.scene().flags(i).unwrap();
    assert_eq!(
        flags(&r, own),
        FLAG_HIDDEN | FLAG_CAST_SHADOW | FLAG_NEAR_FADE
    );
    assert_eq!(flags(&r, part), FLAG_HIDDEN | FLAG_NEAR_FADE);
    r.set_debug_view(DebugView::Albedo);
    let drawn = |r: &mut Renderer, fade: ViewFade| {
        let image = r
            .render_and_capture(&[camera().with_fade(fade)], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap();
        image.chunks(4).filter(|p| p[0] > 0).count()
    };
    let solid = drawn(&mut r, ViewFade::default());
    assert!(solid > 100, "{solid} pixels");
    // Its front face is 3.5 m away: half way through this ramp, then past its end.
    let half = drawn(&mut r, ViewFade::near(2.5, 4.5));
    let share = half as f32 / solid as f32;
    assert!((0.35..0.65).contains(&share), "{half} of {solid} pixels");
    assert_eq!(drawn(&mut r, ViewFade::near(8.0, 9.0)), 0);
    characters
        .set_fade_flags(r.scene_mut(), id, FLAG_SIGHT_FADE)
        .unwrap();
    assert_eq!(flags(&r, part), FLAG_HIDDEN | FLAG_SIGHT_FADE);
    assert_eq!(drawn(&mut r, ViewFade::near(8.0, 9.0)), solid);
    characters.despawn(r.scene_mut(), id);
    assert!(characters.set_fade_flags(r.scene_mut(), id, 0).is_err());
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// REND-69: a character carries the game's own flags from when it is made, on every part, and
/// keeps its others.
#[test]
fn a_character_carries_the_games_flags_on_every_part() {
    use euc_renderer::{FLAG_CAST_SHADOW, FLAG_HIDDEN, FLAG_USER_0, FLAG_USER_2};
    let Some((mut r, characters, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    cube.submeshes = vec![0..18, 18..36];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let material = euc_renderer::MaterialId::DEFAULT;
    let desc = CharacterDesc {
        user_flags: FLAG_USER_2 | 1 << 20,
        ..CharacterDesc::new(mesh, material, WorldPos::ORIGIN)
    };
    let id = characters
        .spawn_parts(r.scene_mut(), desc, &[material, material])
        .unwrap();
    let flags = |r: &Renderer| {
        let part = characters.part_instances(id)[0];
        [characters.instance(id).unwrap(), part].map(|i| r.scene().flags(i).unwrap())
    };
    let own = [FLAG_HIDDEN | FLAG_CAST_SHADOW, FLAG_HIDDEN];
    assert_eq!(flags(&r), own.map(|f| f | FLAG_USER_2));
    characters
        .set_user_flags(r.scene_mut(), id, FLAG_USER_0)
        .unwrap();
    assert_eq!(flags(&r), own.map(|f| f | FLAG_USER_0));
}
