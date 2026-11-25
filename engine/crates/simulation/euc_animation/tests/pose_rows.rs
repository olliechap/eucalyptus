//! Poses drawn between ticks (ANIM-16): a walking character's limbs move every frame at a
//! 240 Hz display on a 60 Hz tick, through physics' real tick record and alpha.

use euc_animation::fixture::walker;
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    publish_tick_alpha, NoTickInterpolation, PhysicsPlugin, PhysicsWorldDesc, PreviousTransform,
    SimJobs, TickRecorder, WorldTransform,
};

/// Frames a tick: 240 Hz on a 60 Hz tick.
const FRAMES: u32 = 4;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    world: World,
    pawn: Entity,
    recorder: TickRecorder,
    skeleton: std::sync::Arc<Skeleton>,
    foot: usize,
    ticks: u32,
}

fn scene() -> Scene {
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
    world.insert_resource(PaletteCamera(wp(1.0, 1.6, -3.0)));
    let (graph, _) = walker();
    let skeleton = std::sync::Arc::clone(&graph.skeleton);
    let foot = skeleton.find("foot_l").unwrap() as usize;
    let pawn = world.spawn();
    world
        .insert(pawn, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let mut instance = AnimGraphInstance::new(graph);
    instance.set_float("speed", 1.4).unwrap();
    world.insert(pawn, instance).unwrap();
    world.insert(pawn, Pose::default()).unwrap();
    // A mover without a body: tracked by hand, as gameplay tracks a pawn.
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
    /// One tick: the record as it begins, the pawn walks 1.4 m/s along +X, the schedule runs.
    fn tick(&mut self) {
        self.recorder.record(&mut self.world);
        self.ticks += 1;
        let t = self.world.get_mut::<WorldTransform>(self.pawn).unwrap();
        t.position = t.position.offset(Vec3::new(1.4 / 60.0, 0.0, 0.0));
        t.rotation = Quat::from_axis_angle(Vec3::UP, self.ticks as f32 * 0.01);
        let instance = self.world.get_mut::<AnimGraphInstance>(self.pawn).unwrap();
        instance.set_float("speed", 1.4).unwrap();
        self.world.run_schedule();
    }

    /// One frame at `alpha`: the alpha published as the frame loop does, then extract.
    fn frame(&mut self, alpha: f32) -> SkinningPalette {
        publish_tick_alpha(&mut self.world, alpha, 0, 0);
        self.world.run_label(ScheduleLabel::Extract);
        self.palette()
    }

    fn palette(&self) -> SkinningPalette {
        self.world
            .get::<SkinningPalette>(self.pawn)
            .cloned()
            .unwrap()
    }

    /// The left foot in model space, in the pose drawn now.
    fn drawn_foot(&self) -> Vec3 {
        let mut pose = Pose::default();
        assert!(drawn_pose(&self.world, self.pawn, &mut pose));
        let mut model = vec![Transform::IDENTITY; self.skeleton.len()];
        pose.model_transforms(&self.skeleton, &mut model);
        model[self.foot].translation
    }

    fn pose(&self) -> Pose {
        self.world.get::<Pose>(self.pawn).cloned().unwrap()
    }

    fn camera(&self) -> WorldPos {
        self.world.resource::<PaletteCamera>().unwrap().0
    }
}

fn write(pose: &Pose, skeleton: &Skeleton, placement: Placement, camera: WorldPos) -> Vec<Mat3x4> {
    let mut palette = SkinningPalette::default();
    pose.write_palette(skeleton, placement, camera, &mut palette);
    palette.current
}

fn alpha(frame: u32) -> f32 {
    frame as f32 / FRAMES as f32
}

#[test]
fn a_walking_limb_moves_every_frame() {
    let mut s = scene();
    // Warm up: a first extract makes the palette, so the pawn is drawn and keeps a pose.
    s.tick();
    s.frame(1.0);
    for _ in 0..10 {
        s.tick();
    }
    let mut moved = 0;
    let mut held_moved = 0;
    let mut moving_ticks = 0;
    // The last frame before a tick, as a 240 Hz loop draws it.
    let mut last_hash = s.frame(alpha(FRAMES - 1)).hash();
    for _ in 0..30 {
        let start = s.pose();
        s.tick();
        let mut feet = Vec::new();
        for f in 0..FRAMES {
            let palette = s.frame(alpha(f));
            if palette.hash() != last_hash {
                moved += 1;
            }
            last_hash = palette.hash();
            feet.push(s.drawn_foot());
        }
        // The tick's whole step, from the previous pose to the current one.
        let mut model = vec![Transform::IDENTITY; s.skeleton.len()];
        start.model_transforms(&s.skeleton, &mut model);
        let from = model[s.foot].translation;
        s.pose().model_transforms(&s.skeleton, &mut model);
        let to = model[s.foot].translation;
        assert_eq!(feet[0], from, "alpha 0 draws the previous pose");
        feet.push(to);
        let quarter = (to - from).length() / FRAMES as f32;
        // The fixture's cycle is keyed at 30 Hz, linearly: at the top of the swing two keys
        // are equal and the foot holds still for a tick.
        if quarter < 1e-4 {
            continue;
        }
        moving_ticks += 1;
        for w in feet.windows(2) {
            let step = (w[1] - w[0]).length();
            assert!(
                (step - quarter).abs() <= 0.25 * quarter,
                "step {step} against a quarter tick {quarter}"
            );
        }
    }
    assert!(
        moving_ticks >= 25,
        "the foot moved in {moving_ticks} ticks of 30"
    );
    assert_eq!(moved, 30 * FRAMES, "the palette changes every frame");
    // The control: the alpha held at 1 draws the tick's pose for all four frames.
    for _ in 0..30 {
        s.tick();
        for _ in 0..FRAMES {
            let palette = s.frame(1.0);
            if palette.hash() != last_hash {
                held_moved += 1;
            }
            last_hash = palette.hash();
        }
    }
    assert_eq!(held_moved, 30, "one frame in four moves without the blend");
}

#[test]
fn alpha_one_draws_todays_pose_bit_for_bit() {
    let mut s = scene();
    s.tick();
    s.frame(1.0);
    for _ in 0..20 {
        s.tick();
        let camera = s.camera();
        // Alpha 1: the current pose at the tick's placement, as before ANIM-16.
        let palette = s.frame(1.0);
        let today = write(
            &s.pose(),
            &s.skeleton,
            placement_of(&s.world, s.pawn),
            camera,
        );
        assert_eq!(palette.current, today);
        // Alpha 0: the previous pose at the previous root.
        let palette = s.frame(0.0);
        let previous = s.world.get::<PreviousPose>(s.pawn).unwrap().pose.clone();
        let root = s.world.get::<PreviousTransform>(s.pawn).unwrap().pose;
        let then = write(
            &previous,
            &s.skeleton,
            Placement::new(root.position, root.rotation),
            camera,
        );
        assert_eq!(palette.current, then);
        assert_ne!(palette.current, today, "the walker moved in the tick");
    }
    // With no alpha at all, as in a world without tick interpolation.
    s.world.remove_resource::<euc_physics::TickAlpha>();
    s.world.run_label(ScheduleLabel::Extract);
    let today = write(
        &s.pose(),
        &s.skeleton,
        placement_of(&s.world, s.pawn),
        s.camera(),
    );
    assert_eq!(s.palette().current, today);
}

#[test]
fn a_snap_draws_the_current_pose() {
    let mut s = scene();
    s.tick();
    s.frame(1.0);
    for _ in 0..10 {
        s.tick();
    }
    s.frame(0.5);
    // A respawn: the root snaps, and so does the pose.
    PreviousTransform::snap(&mut s.world, s.pawn);
    let first = s.frame(0.25);
    assert_eq!(
        first.previous, first.current,
        "no joint motion on the frame that draws the snap"
    );
    let now = s.pose();
    for f in 1..FRAMES {
        s.frame(alpha(f));
        let mut drawn = Pose::default();
        drawn_pose(&s.world, s.pawn, &mut drawn);
        assert_eq!(drawn, now);
    }
    // The next tick's pair spans the snap: still the current pose.
    s.tick();
    let palette = s.frame(0.5);
    assert_ne!(palette.previous, palette.current, "motion again");
    let mut drawn = Pose::default();
    drawn_pose(&s.world, s.pawn, &mut drawn);
    assert_eq!(drawn, s.pose());
    // A pair made after the snap blends again.
    s.tick();
    s.frame(0.5);
    drawn_pose(&s.world, s.pawn, &mut drawn);
    assert_ne!(drawn, s.pose());
    assert_ne!(drawn, s.world.get::<PreviousPose>(s.pawn).unwrap().pose);
}

#[test]
fn only_drawn_characters_keep_a_previous_pose() {
    let mut s = scene();
    for _ in 0..5 {
        s.tick();
    }
    assert!(
        s.world.get::<PreviousPose>(s.pawn).is_none(),
        "never extracted: not drawn"
    );
    s.frame(1.0);
    s.tick();
    assert!(s.world.get::<PreviousPose>(s.pawn).is_some());
    // Opted out of tick interpolation, as netcode's remote entities are.
    s.world.insert(s.pawn, NoTickInterpolation).unwrap();
    s.tick();
    assert!(s.world.get::<PreviousPose>(s.pawn).is_none());
    s.frame(0.5);
    let mut drawn = Pose::default();
    drawn_pose(&s.world, s.pawn, &mut drawn);
    assert_eq!(drawn, s.pose(), "no blend without a previous pose");
    s.world.remove::<NoTickInterpolation>(s.pawn).unwrap();
    s.tick();
    assert!(s.world.get::<PreviousPose>(s.pawn).is_some());
    // No longer drawn.
    s.world.remove::<SkinningPalette>(s.pawn).unwrap();
    s.tick();
    assert!(s.world.get::<PreviousPose>(s.pawn).is_none());
}

#[test]
fn the_record_changes_no_simulation() {
    let run = |draw: bool| {
        let mut s = scene();
        let mut hashes = Vec::new();
        for _ in 0..120 {
            s.tick();
            if draw {
                for f in 0..FRAMES {
                    s.frame(alpha(f));
                }
            }
            hashes.push(s.pose().hash());
        }
        hashes
    };
    assert_eq!(run(true), run(false));
}
