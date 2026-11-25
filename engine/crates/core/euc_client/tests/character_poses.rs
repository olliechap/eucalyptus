//! Animated poses in the character draw (CHAR-18): a walking character's `CharacterPose` is the
//! pose animation draws this frame, between its two tick poses, in model space. The GPU halves
//! return early when there is no adapter.

use std::sync::Arc;

use euc_animation::fixture::walker;
use euc_animation::{
    model_placement_of, AnimConfig, AnimGraphInstance, AnimationPlugin, Mat3x4, ModelFacing,
    PaletteCamera, Pose, PreviousPose, Skeleton, SkinningPalette,
};
use euc_char_render::{
    CharacterFeature, CharacterId, CharacterMeshId, CharacterPose, Characters, SkinnedCharacter,
};
use euc_client::{install_character_poses, CHARACTER_POSES};
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    drawn_transform, publish_tick_alpha, PhysicsPlugin, PhysicsWorldDesc, PreviousTransform,
    SimJobs, TickRecorder, WorldTransform,
};
use euc_renderer::{MaterialId, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer with the character feature and a cube skinned wholly to joint `joint`.
struct Gpu {
    device: Device,
    renderer: Renderer,
    characters: Characters,
    mesh: CharacterMeshId,
    material: MaterialId,
    cube: MeshData,
}

impl Gpu {
    fn new(joint: u16) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        renderer.add_feature(Box::new(feature)).expect("feature");
        let mut cube = MeshData::cube(0.3);
        cube.joints = vec![[joint, 0, 0, 0]; cube.positions.len()];
        cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
        let mesh = characters
            .add_mesh(&device, renderer.scene_mut(), &cube)
            .unwrap();
        let material = renderer.scene_mut().add_material(
            euc_char_render::SkinProfile::with_albedo([0.6, 0.5, 0.4]).standard_material(),
        );
        Some(Self {
            device,
            renderer,
            characters,
            mesh,
            material,
            cube,
        })
    }

    /// Extracts `world` and draws a frame, looking at `target`.
    fn draw(&mut self, world: &World, target: WorldPos) -> Vec<u8> {
        self.renderer.extract(world);
        let eye = target.offset(Vec3::new(0.0, 0.6, 2.5));
        let view = View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(target);
        self.renderer
            .render_and_capture(&[view], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap()
    }

    /// The first character's skinned vertices: model-space positions now and last frame.
    fn skinned(&self) -> Vec<([f32; 3], [f32; 3])> {
        self.characters
            .read_skinned(&self.device, CharacterId(0))
            .unwrap()
            .iter()
            .map(|v| (v.position, v.previous))
            .collect()
    }

    /// The first instance's transform rows, now and last frame.
    fn instance(&mut self) -> ([f32; 12], [f32; 12]) {
        let gpu = self
            .renderer
            .scene_mut()
            .read_instances(&self.device)
            .unwrap()[0];
        (gpu.transform, gpu.previous)
    }
}

struct Scene {
    world: World,
    pawn: Entity,
    recorder: TickRecorder,
    skeleton: Arc<Skeleton>,
    foot: usize,
    ticks: u32,
}

/// The walker on a tracked pawn, turned by a `ModelFacing`, with the bridge installed. The pawn
/// is a `SkinnedCharacter` of `gpu`'s mesh, or of placeholder ids with no GPU.
fn scene(gpu: Option<&Gpu>) -> Scene {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(1));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin {
        config: AnimConfig {
            deterministic: true,
            ..AnimConfig::default()
        },
    }
    .install(&mut world);
    install_character_poses(&mut world);
    world.insert_resource(PaletteCamera(wp(1.0, 1.6, -3.0)));
    let (graph, _) = walker();
    let skeleton = Arc::clone(&graph.skeleton);
    let foot = skeleton.find("foot_l").unwrap() as usize;
    let pawn = world.spawn();
    world
        .insert(pawn, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let mut instance = AnimGraphInstance::new(graph);
    instance.set_float("speed", 1.4).unwrap();
    world.insert(pawn, instance).unwrap();
    world.insert(pawn, Pose::default()).unwrap();
    world.insert(pawn, ModelFacing(0.7)).unwrap();
    let (mesh, material) = gpu.map_or((CharacterMeshId(0), MaterialId(0)), |g| {
        (g.mesh, g.material)
    });
    world
        .insert(pawn, SkinnedCharacter::new(mesh, material))
        .unwrap();
    PreviousTransform::track(&mut world, pawn);
    Scene {
        world,
        pawn,
        recorder: TickRecorder::new(),
        skeleton,
        foot,
        ticks: 0,
    }
}

impl Scene {
    /// One tick: the record as it begins, the pawn walks along +X and turns, the schedule runs.
    fn tick(&mut self) {
        self.recorder.record(&mut self.world);
        self.ticks += 1;
        let t = self.world.get_mut::<WorldTransform>(self.pawn).unwrap();
        t.position = t.position.offset(Vec3::new(1.4 / 60.0, 0.0, 0.0));
        t.rotation = Quat::from_axis_angle(Vec3::UP, self.ticks as f32 * 0.01);
        self.world.run_schedule();
    }

    /// One frame's extract at `alpha`, as the frame loop runs it; the pawn's rows after it.
    fn frame(&mut self, alpha: f32) -> Vec<[f32; 12]> {
        publish_tick_alpha(&mut self.world, alpha, 0, 0);
        self.world.run_label(ScheduleLabel::Extract);
        self.rows()
    }

    fn rows(&self) -> Vec<[f32; 12]> {
        self.world
            .get::<CharacterPose>(self.pawn)
            .unwrap()
            .rows
            .clone()
    }

    fn pose(&self) -> Pose {
        self.world.get::<Pose>(self.pawn).cloned().unwrap()
    }

    fn previous_pose(&self) -> Pose {
        self.world
            .get::<PreviousPose>(self.pawn)
            .unwrap()
            .pose
            .clone()
    }

    /// `pose`'s rows in model space, as a game writing them by hand would.
    fn model_rows(&self, pose: &Pose) -> Vec<[f32; 12]> {
        let mut palette = SkinningPalette::default();
        pose.write_palette(
            &self.skeleton,
            model_placement_of(&self.world, self.pawn),
            WorldPos::ORIGIN,
            &mut palette,
        );
        palette.current.iter().map(flat).collect()
    }

    /// The left foot in model space (facing included) in `pose`.
    fn foot(&self, pose: &Pose) -> Vec3 {
        let mut model = vec![Transform::IDENTITY; self.skeleton.len()];
        pose.model_transforms(&self.skeleton, &mut model);
        let facing = model_placement_of(&self.world, self.pawn).rotation;
        facing.rotate(model[self.foot].translation)
    }

    /// Ticks until a tick moves the left foot (the fixture's cycle holds it still at the top
    /// of its swing).
    fn tick_until_the_foot_moves(&mut self) {
        for _ in 0..30 {
            self.tick();
            let step = self.foot(&self.pose()) - self.foot(&self.previous_pose());
            if step.length() > 1e-3 {
                return;
            }
        }
        panic!("the foot never moved");
    }
}

fn flat(m: &Mat3x4) -> [f32; 12] {
    let [a, b, c] = m.rows;
    [
        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3],
    ]
}

fn blended(previous: &Pose, current: &Pose, alpha: f32) -> Pose {
    let mut pose = previous.clone();
    pose.blend_toward(current, alpha);
    pose
}

/// `rows` applied to `p`: a vertex skinned wholly to one joint.
fn apply(rows: &[f32; 12], p: [f32; 3]) -> Vec3 {
    let r = |i: usize| {
        rows[i * 4] * p[0] + rows[i * 4 + 1] * p[1] + rows[i * 4 + 2] * p[2] + rows[i * 4 + 3]
    };
    Vec3::new(r(0), r(1), r(2))
}

fn v3(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

#[test]
fn alpha_one_rows_are_the_ticks_pose_bit_for_bit() {
    let mut s = scene(None);
    s.tick();
    s.frame(1.0);
    for _ in 0..12 {
        s.tick();
        let rows = s.frame(1.0);
        assert_eq!(rows, s.model_rows(&s.pose()));
    }
    // With no alpha at all, as in a world without tick interpolation.
    s.world.remove_resource::<euc_physics::TickAlpha>();
    s.world.run_label(ScheduleLabel::Extract);
    assert_eq!(s.rows(), s.model_rows(&s.pose()));

    // On the GPU: the same pixels as a game that copies those rows by hand.
    let foot = s.foot as u16;
    let (Some(mut bridged), Some(mut by_hand)) = (Gpu::new(foot), Gpu::new(foot)) else {
        return;
    };
    let mut s = scene(Some(&bridged));
    s.tick();
    for _ in 0..12 {
        s.tick();
    }
    s.frame(1.0);
    let mut plain = World::new(WorldDesc::default());
    let copy = plain.spawn();
    plain
        .insert(copy, SkinnedCharacter::new(by_hand.mesh, by_hand.material))
        .unwrap();
    let at = *s.world.get::<WorldTransform>(s.pawn).unwrap();
    plain.insert(copy, at).unwrap();
    plain
        .insert(
            copy,
            CharacterPose {
                rows: s.model_rows(&s.pose()),
            },
        )
        .unwrap();
    let ours = bridged.draw(&s.world, at.position);
    assert!(ours.chunks(4).any(|p| p[0] > 0), "the character shows");
    assert_eq!(ours, by_hand.draw(&plain, at.position));
    assert_eq!(bridged.device.take_validation_errors(), Vec::new());
}

#[test]
fn a_half_frame_sits_between_its_tick_poses() {
    let mut s = scene(None);
    s.tick();
    s.frame(1.0);
    for _ in 0..3 {
        s.tick_until_the_foot_moves();
        let (previous, current) = (s.previous_pose(), s.pose());
        let rows = s.frame(0.5);
        let half = blended(&previous, &current, 0.5);
        assert_eq!(rows, s.model_rows(&half), "the pose blended halfway");
        let (a, b, m) = (s.foot(&previous), s.foot(&current), s.foot(&half));
        let step = (b - a).length();
        assert!(
            (m - a).length() > 0.25 * step && (b - m).length() > 0.25 * step,
            "the foot {m:?} between {a:?} and {b:?}"
        );
    }

    // On the GPU: the skinned cube between its two tick skins, the instance between the roots.
    let Some(mut gpu) = Gpu::new(s.foot as u16) else {
        return;
    };
    let mut s = scene(Some(&gpu));
    s.tick();
    s.frame(1.0);
    gpu.draw(&s.world, WorldPos::ORIGIN);
    s.tick_until_the_foot_moves();
    let before = s
        .world
        .get::<PreviousTransform>(s.pawn)
        .unwrap()
        .pose
        .position;
    let after = s.world.get::<WorldTransform>(s.pawn).unwrap().position;
    let rows = s.frame(0.5);
    gpu.draw(&s.world, after);
    let (previous, current) = (s.previous_pose(), s.pose());
    let (then, now) = (s.model_rows(&previous), s.model_rows(&current));
    let foot = s.foot;
    for (i, (position, _)) in gpu.skinned().into_iter().enumerate() {
        let p = gpu.cube.positions[i];
        let (a, b) = (apply(&then[foot], p), apply(&now[foot], p));
        let got = v3(position);
        assert!((got - apply(&rows[foot], p)).length() < 1e-4, "vertex {i}");
        let step = (b - a).length();
        assert!(
            (got - a).length() > 0.25 * step && (b - got).length() > 0.25 * step,
            "vertex {i}: {got:?} between {a:?} and {b:?}"
        );
    }
    let (transform, _) = gpu.instance();
    let half = before.0.x + (after.0.x - before.0.x) * 0.5;
    assert!(
        (f64::from(transform[3]) - half).abs() < 1e-5,
        "instance x {} vs {half}",
        transform[3]
    );
    assert_eq!(gpu.device.take_validation_errors(), Vec::new());
}

#[test]
fn the_rows_draw_where_the_palette_says() {
    let mut s = scene(None);
    s.tick();
    s.frame(1.0);
    for _ in 0..6 {
        s.tick();
        for alpha in [0.25, 0.75] {
            let rows = s.frame(alpha);
            let palette = s.world.get::<SkinningPalette>(s.pawn).unwrap().clone();
            let camera = s.world.resource::<PaletteCamera>().unwrap().0;
            let drawn = drawn_transform(&s.world, s.pawn).unwrap();
            assert_eq!(rows.len(), palette.current.len());
            for (row, m) in rows.iter().zip(&palette.current) {
                let p = flat(m);
                for c in 0..4 {
                    // Column c of the instance times the row, against the palette's.
                    let col = Vec3::new(row[c], row[4 + c], row[8 + c]);
                    let turned = drawn.rotation.rotate(col);
                    let want = Vec3::new(p[c], p[4 + c], p[8 + c]);
                    if c < 3 {
                        assert!((turned - want).length() < 1e-5, "axis {c}");
                    } else {
                        let world = drawn.position.offset(turned);
                        let palette = camera.offset(want);
                        let gap = world.relative_to(palette).length();
                        assert!(gap < 1e-4, "translation off by {gap} m");
                    }
                }
            }
        }
    }
}

#[test]
fn a_snap_has_no_motion() {
    let foot = walker().0.skeleton.find("foot_l").unwrap();
    let gpu = Gpu::new(foot as u16);
    let mut s = scene(gpu.as_ref());
    let mut gpu = gpu;
    s.tick();
    s.frame(1.0);
    for _ in 0..10 {
        s.tick();
    }
    s.frame(0.5);
    if let Some(gpu) = &mut gpu {
        gpu.draw(&s.world, WorldPos::ORIGIN);
    }
    // A respawn across the map: the root snaps, and so does the pose.
    s.recorder.record(&mut s.world);
    s.ticks += 1;
    s.world.get_mut::<WorldTransform>(s.pawn).unwrap().position = wp(300.0, 0.0, 0.0);
    PreviousTransform::snap(&mut s.world, s.pawn);
    s.world.run_schedule();
    for alpha in [0.25, 0.75] {
        let rows = s.frame(alpha);
        assert_eq!(rows, s.model_rows(&s.pose()), "the current pose at {alpha}");
        if let Some(gpu) = &mut gpu {
            gpu.draw(&s.world, wp(300.0, 0.0, 0.0));
            for (i, (position, previous)) in gpu.skinned().into_iter().enumerate() {
                assert_eq!(previous, position, "vertex {i} has no motion");
            }
            let (transform, previous) = gpu.instance();
            assert_eq!(transform, previous, "the instance has no motion");
            assert!((transform[3] - 300.0).abs() < 1e-4);
        }
    }
    // Once a pair is made after the snap, the frames between ticks blend again.
    s.tick();
    s.tick_until_the_foot_moves();
    let rows = s.frame(0.5);
    let half = blended(&s.previous_pose(), &s.pose(), 0.5);
    assert_eq!(rows, s.model_rows(&half));
    assert_ne!(
        rows,
        s.model_rows(&s.pose()),
        "blended, not the current pose"
    );
    if let Some(gpu) = &mut gpu {
        let target = s.world.get::<WorldTransform>(s.pawn).unwrap().position;
        gpu.draw(&s.world, target);
        assert!(
            gpu.skinned().iter().any(|(p, q)| p != q),
            "the joints move again"
        );
        assert_eq!(gpu.device.take_validation_errors(), Vec::new());
    }
}

#[test]
fn characters_animation_does_not_drive_are_untouched() {
    let gpu = Gpu::new(0);
    let (mesh, material) = gpu
        .as_ref()
        .map_or((CharacterMeshId(0), MaterialId(0)), |g| {
            (g.mesh, g.material)
        });
    let game_rows = vec![[1.0, 0.0, 0.0, 0.1, 0.0, 1.0, 0.0, 0.2, 0.0, 0.0, 1.0, -0.05]];
    // The same two characters in a world with the bridge and one without.
    let make = |bridge: bool| {
        let mut world = World::new(WorldDesc::default());
        AnimationPlugin::default().install(&mut world);
        if bridge {
            install_character_poses(&mut world);
        }
        // Posed by the game.
        let posed = world.spawn();
        world
            .insert(posed, SkinnedCharacter::new(mesh, material))
            .unwrap();
        world
            .insert(posed, WorldTransform::at(wp(-0.3, 0.0, 0.0)))
            .unwrap();
        world
            .insert(
                posed,
                CharacterPose {
                    rows: game_rows.clone(),
                },
            )
            .unwrap();
        // A pose but no graph and no palette: animation does not draw it.
        let bare = world.spawn();
        world
            .insert(bare, SkinnedCharacter::new(mesh, material))
            .unwrap();
        world
            .insert(bare, WorldTransform::at(wp(0.4, 0.0, 0.0)))
            .unwrap();
        world.insert(bare, Pose::default()).unwrap();
        world.run_label(ScheduleLabel::Extract);
        (world, posed, bare)
    };
    let (world, posed, bare) = make(true);
    assert_eq!(world.get::<CharacterPose>(posed).unwrap().rows, game_rows);
    assert!(world.get::<CharacterPose>(bare).is_none());
    assert!(world.get::<SkinningPalette>(bare).is_none());

    let Some(mut with_bridge) = gpu else {
        return;
    };
    let mut without = Gpu::new(0).unwrap();
    let (plain, _, _) = make(false);
    let ours = with_bridge.draw(&world, WorldPos::ORIGIN);
    assert!(ours.chunks(4).any(|p| p[0] > 0), "the characters show");
    assert_eq!(ours, without.draw(&plain, WorldPos::ORIGIN));
}

#[test]
fn installs_once() {
    let mut world = World::new(WorldDesc::default());
    AnimationPlugin::default().install(&mut world);
    install_character_poses(&mut world);
    install_character_poses(&mut world);
    assert_eq!(
        world
            .system_names()
            .filter(|n| *n == CHARACTER_POSES)
            .count(),
        1
    );
}
