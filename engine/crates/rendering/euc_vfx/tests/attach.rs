//! Effects tied to entities (VFX-05): following, owner despawn and spawn latency. CPU only, no
//! `Device`, except `spawn_event_starts_same_frame` (its feature's material runtime needs one)
//! and the last test, which return early when there is no adapter.

mod common;

use euc_ecs::{ChildOf, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_vfx::{
    Emitter, SpawnVfx, StepJob, StopMode, VfxAttach, VfxPlugin, VfxSeed, VfxSettings, VfxState,
    VfxSystem, VfxSystemId, VfxWorld,
};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Ten particles a step that live half a second.
const STREAM: &str = "SpawnRate(per_second: 600.0), Lifetime(min_s: 0.5, max_s: 0.5)";

fn system(modules: &str) -> VfxSystem {
    let text = format!(
        "(version: 1, name: \"test\", category: Ambient, bounds_m: 2.0, emitters: [(name: \"e\", \
         max_particles: 1024, modules: [{modules}])])"
    );
    VfxSystem::from_ron(&text).expect("asset")
}

fn setup() -> (VfxWorld, VfxSystemId) {
    let mut vfx = VfxWorld::new(VfxSettings::default());
    let id = vfx.load(&system(STREAM)).expect("load");
    (vfx, id)
}

fn job_of(jobs: &[StepJob], vfx: &VfxWorld, id: euc_vfx::VfxInstanceId) -> StepJob {
    let record = vfx.records(id).expect("running")[0].0;
    *jobs.iter().find(|j| j.record == record).expect("job")
}

fn near(a: WorldPos, b: WorldPos, metres: f64) -> bool {
    a.distance(b) <= metres
}

fn quat_near(a: Quat, b: Quat) -> bool {
    let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    dot.abs() > 1.0 - 1e-5
}

#[test]
fn effect_follows_entity() {
    let (mut vfx, system) = setup();
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform::at(at(1.0, 0.0, 0.0)))
        .unwrap();
    let offset = Transform {
        translation: Vec3::new(0.0, 0.5, 0.0),
        ..Transform::IDENTITY
    };
    let mut emitter = Emitter::new(system, VfxSeed(1));
    emitter.offset = offset;
    world.insert(entity, emitter).unwrap();

    let report = vfx.sync_ecs(&world);
    assert_eq!(report.spawned, 1);
    let id = vfx.emitter_instance(entity).expect("instance");
    assert_eq!(vfx.stats().attached, 1);

    for frame in 0..30u32 {
        let angle = frame as f32 * 0.1;
        let pose = WorldTransform {
            position: at(1.0 + frame as f64 * 0.25, 2.0, -(frame as f64)),
            rotation: Quat::from_axis_angle(Vec3::Z, angle),
        };
        world.insert(entity, pose).unwrap();
        let report = vfx.sync_ecs(&world);
        assert_eq!(report.moved, 1);
        assert_eq!(report.spawned, 0, "an unchanged Emitter is not restarted");
        let job = job_of(&vfx.plan_step(), &vfx, id);
        let expected = pose
            .position
            .offset(pose.rotation.rotate(offset.translation));
        assert!(
            near(job.position, expected, 1e-6),
            "frame {frame}: {:?} {expected:?}",
            job.position
        );
        assert!(quat_near(job.rotation, pose.rotation), "frame {frame}");
        // The job moves the spawn origin only; spawned particles stay in world space
        // (`spawned_particles_stay_in_world_space`).
        assert!(job.spawn > 0);
    }
}

#[test]
fn effect_follows_bone() {
    // A bone is a socket-follower entity, a ChildOf the character, whose WorldTransform the
    // animation's socket system writes each tick (ANIM-19). This test writes it the same way.
    let (mut vfx, system) = setup();
    let mut world = World::new(WorldDesc::default());
    let character = world.spawn();
    world
        .insert(character, WorldTransform::at(at(10.0, 0.0, 5.0)))
        .unwrap();
    let socket = world.spawn();
    world.insert(socket, ChildOf(character)).unwrap();
    // The hand socket's pose in the character's space, swinging with a playing clip.
    let socket_local = |t: f32| Transform {
        translation: Vec3::new(0.4 * t.cos(), 1.2 + 0.1 * t.sin(), 0.3),
        rotation: Quat::from_axis_angle(Vec3::X, t),
        ..Transform::IDENTITY
    };
    let socket_world = |character: &WorldTransform, t: f32| {
        let local = socket_local(t);
        WorldTransform {
            position: character
                .position
                .offset(character.rotation.rotate(local.translation)),
            // The character is unrotated here, so the socket's world rotation is its own.
            rotation: local.rotation,
        }
    };
    let pose = |w: &World| *w.get::<WorldTransform>(character).unwrap();
    let first = socket_world(&pose(&world), 0.0);
    world.insert(socket, first).unwrap();
    world
        .insert(socket, Emitter::new(system, VfxSeed(2)))
        .unwrap();
    vfx.sync_ecs(&world);
    let id = vfx.emitter_instance(socket).expect("instance");

    for frame in 0..60u32 {
        let t = frame as f32 / 60.0 * std::f32::consts::TAU;
        // The character walks; the socket system then places the socket.
        world
            .insert(
                character,
                WorldTransform::at(at(10.0 + frame as f64 * 0.05, 0.0, 5.0)),
            )
            .unwrap();
        let socket_pose = socket_world(&pose(&world), t);
        world.insert(socket, socket_pose).unwrap();
        vfx.sync_ecs(&world);
        let job = job_of(&vfx.plan_step(), &vfx, id);
        assert!(
            near(job.position, socket_pose.position, 1e-4),
            "frame {frame}: {:?} vs {:?}",
            job.position,
            socket_pose.position
        );
        assert!(quat_near(job.rotation, socket_pose.rotation));
    }

    // The character dies: ChildOf cascades the despawn to the socket, and the effect stops.
    world.despawn(character).unwrap();
    assert!(!world.is_alive(socket));
    let report = vfx.sync_ecs(&world);
    assert_eq!(report.stopped, 1);
    assert_eq!(vfx.stats().orphaned_stopped, 1);
    assert!(vfx.plan_step().iter().all(|j| j.spawn == 0));
}

/// ANIM-19: an effect on a socket follower of an animated character stays on the socket as
/// animation moves it, within 0.1 mm of `Skeleton::socket_world` (animation is only a
/// dev-dependency; `euc_vfx` follows the follower's `WorldTransform`).
#[test]
fn effect_follows_animated_socket() {
    use euc_animation::fixture::{biped, biped_cycle};
    use euc_animation::{
        placement_of, AnimClip, AnimGraph, AnimGraphInstance, AnimationPlugin, Pose, Skeleton,
        SkeletonRig, SocketFollower,
    };
    use std::sync::Arc;

    let (mut vfx, system) = setup();
    let mut world = World::new(WorldDesc::default());
    euc_physics::PhysicsPlugin::new(euc_physics::PhysicsWorldDesc {
        deterministic: true,
        ..euc_physics::PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    let mut skel = Skeleton::from_ir(&biped()).unwrap();
    skel.apply_rig(
        &SkeletonRig::from_ron(
            r#"(sockets: [(name: "hand", joint: "foot_r", translation: (0.0, 0.1, 0.2))])"#,
        )
        .unwrap(),
    )
    .unwrap();
    let skel = Arc::new(skel);
    let walk = Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &skel).unwrap());
    let graph = AnimGraph::from_ron(
        r#"(version: 1, name: "walker", nodes: [(name: "walk", node: Clip((clip: "walk")))], root: "walk")"#,
    )
    .unwrap()
    .bind(Arc::clone(&skel), |_| Some(Arc::clone(&walk)))
    .unwrap();
    let character = world.spawn();
    world
        .insert(
            character,
            WorldTransform {
                position: at(10.0, 0.0, 5.0),
                rotation: Quat::from_axis_angle(Vec3::UP, 0.6),
            },
        )
        .unwrap();
    world
        .insert(character, AnimGraphInstance::new(graph))
        .unwrap();
    world.insert(character, Pose::default()).unwrap();
    let socket = world.spawn();
    world.insert(socket, ChildOf(character)).unwrap();
    world
        .insert(socket, SocketFollower::socket("hand"))
        .unwrap();
    world.run_schedule();
    world
        .insert(socket, Emitter::new(system, VfxSeed(3)))
        .unwrap();
    vfx.sync_ecs(&world);
    let id = vfx.emitter_instance(socket).expect("instance");
    let mut travelled = 0.0;
    let mut last: Option<WorldPos> = None;
    for frame in 0..60u32 {
        let feet = at(10.0 + f64::from(frame) * 0.03, 0.0, 5.0);
        let rotation = world.get::<WorldTransform>(character).unwrap().rotation;
        world
            .insert(
                character,
                WorldTransform {
                    position: feet,
                    rotation,
                },
            )
            .unwrap();
        world.run_schedule();
        vfx.sync_ecs(&world);
        let pose = world.get::<Pose>(character).unwrap();
        let (want, want_rot) = skel
            .socket_world("hand", pose, placement_of(&world, character))
            .unwrap();
        let job = job_of(&vfx.plan_step(), &vfx, id);
        assert!(
            near(job.position, want, 1e-4),
            "frame {frame}: {:?} vs {:?}",
            job.position,
            want
        );
        assert!(quat_near(job.rotation, want_rot));
        if let Some(l) = last {
            travelled += job.position.distance(l);
        }
        last = Some(job.position);
    }
    assert!(travelled > 0.5, "the effect moved only {travelled} m");
}

/// Steps until the effect ends, at most `limit` steps. How many it took.
fn steps_until_finished(vfx: &mut VfxWorld, id: euc_vfx::VfxInstanceId, limit: u32) -> u32 {
    for step in 0..limit {
        if vfx.instance(id).unwrap().state == VfxState::Finished {
            return step;
        }
        assert!(
            vfx.plan_step().iter().all(|j| j.spawn == 0),
            "a stopped effect spawns nothing"
        );
    }
    panic!("not finished after {limit} steps");
}

#[test]
fn owner_despawn_stops_emitter() {
    let (mut vfx, system) = setup();
    let mut world = World::new(WorldDesc::default());

    // A child Emitter on an owner: the owner's despawn cascades.
    let owner = world.spawn();
    world.insert(owner, WorldTransform::default()).unwrap();
    let child = world.spawn();
    let mut emitter = Emitter::new(system, VfxSeed(3));
    emitter.target = Some(owner);
    world.insert(child, emitter).unwrap();
    world.insert(child, ChildOf(owner)).unwrap();
    vfx.sync_ecs(&world);
    let child_effect = vfx.emitter_instance(child).expect("instance");
    vfx.plan_step();
    world.despawn(owner).unwrap();
    assert_eq!(vfx.sync_ecs(&world).stopped, 1);
    // Half a second of particle life, then the effect is finished.
    let steps = steps_until_finished(&mut vfx, child_effect, 120);
    assert!((29..=33).contains(&steps), "{steps}");

    // A world-space event effect with an owner.
    let shooter = world.spawn();
    world.insert(shooter, WorldTransform::default()).unwrap();
    let mut spawn = SpawnVfx::new(system, at(0.0, 0.0, 3.0), VfxSeed(4));
    spawn.owner = Some(shooter);
    let event = vfx.spawn(spawn).unwrap();
    vfx.sync_ecs(&world);
    vfx.plan_step();
    world.despawn(shooter).unwrap();
    // The index is reused by a new entity at once: the generation keeps the effect stopped.
    let reused = world.spawn();
    assert_eq!(reused.to_bits() as u32, shooter.to_bits() as u32);
    world.insert(reused, WorldTransform::default()).unwrap();
    assert_eq!(vfx.sync_ecs(&world).stopped, 1);
    steps_until_finished(&mut vfx, event, 120);
    assert_eq!(vfx.sync_ecs(&world).stopped, 0, "counted once");

    // Removing the Emitter stops it; Immediate frees its pages at once.
    let barrel = world.spawn();
    world.insert(barrel, WorldTransform::default()).unwrap();
    let mut burning = Emitter::new(system, VfxSeed(5));
    burning.on_end = StopMode::Immediate;
    world.insert(barrel, burning).unwrap();
    vfx.sync_ecs(&world);
    let fire = vfx.emitter_instance(barrel).expect("instance");
    assert!(vfx.stats().pages_used > 0);
    world.remove::<Emitter>(barrel).unwrap();
    assert_eq!(vfx.sync_ecs(&world).stopped, 1);
    assert_eq!(vfx.instance(fire).unwrap().state, VfxState::Finished);
    assert_eq!(vfx.stats().pages_used, 0);
    assert_eq!(vfx.emitter_instance(barrel), None);
    assert_eq!(vfx.stats().attached, 0);

    // A target that loses its WorldTransform stops the effect where it was.
    let crate_entity = world.spawn();
    world
        .insert(crate_entity, WorldTransform::at(at(2.0, 0.0, 0.0)))
        .unwrap();
    world
        .insert(crate_entity, Emitter::new(system, VfxSeed(6)))
        .unwrap();
    vfx.sync_ecs(&world);
    let smoke = vfx.emitter_instance(crate_entity).unwrap();
    vfx.plan_step();
    world.remove::<WorldTransform>(crate_entity).unwrap();
    assert_eq!(vfx.sync_ecs(&world).missing_transform, 1);
    assert_eq!(vfx.stats().missing_transform, 1);
    let job = job_of(&vfx.plan_step(), &vfx, smoke);
    assert!(near(job.position, at(2.0, 0.0, 0.0), 1e-9));
    assert_eq!(job.spawn, 0);
}

#[test]
fn spawn_event_starts_same_frame() {
    // The feature's handle is all CPU until the renderer registers it; the material runtime
    // it draws through needs a device.
    let Some((_, _, feature)) = common::renderer() else {
        return;
    };
    let vfx = feature.vfx();
    let system = vfx.load(&system(STREAM)).unwrap();
    let mut world = World::new(WorldDesc::default());
    VfxPlugin { vfx: vfx.clone() }.install(&mut world);
    let target = world.spawn();
    world
        .insert(target, WorldTransform::at(at(0.0, 1.0, 0.0)))
        .unwrap();
    // Gameplay fires once, in Tick.
    world.add_scheduled_system(
        ScheduleLabel::Tick,
        euc_ecs::SystemDesc {
            name: "test.fire",
            reads: &[],
            writes: &[],
        },
        move |world| {
            if world.get::<Fired>(target).is_none() {
                world.send_event(SpawnVfx::attached(system, target, VfxSeed(7)));
                world.insert(target, Fired).unwrap();
            }
        },
    );
    for label in FRAME {
        world.run_label(label);
    }
    // The feature's extract.
    vfx.sync_ecs(&world);
    let stats = vfx.stats();
    assert_eq!(
        stats.running, 1,
        "spawned exactly once across the five runs"
    );
    assert_eq!(stats.attached, 1);
    // The frame's first step spawns it, at the entity's pose.
    let jobs = vfx.with_world(|w| w.plan_step());
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].fresh && jobs[0].spawn > 0, "{:?}", jobs[0]);
    assert!(near(jobs[0].position, at(0.0, 1.0, 0.0), 1e-9));
    // The next frame drains nothing new.
    for label in FRAME {
        world.run_label(label);
    }
    assert_eq!(vfx.stats().running, 1);
}

/// One frame's schedule runs, in order.
const FRAME: [ScheduleLabel; 5] = [
    ScheduleLabel::PreTick,
    ScheduleLabel::Tick,
    ScheduleLabel::PostTick,
    ScheduleLabel::Extract,
    ScheduleLabel::Frame,
];

#[derive(Clone, Copy)]
struct Fired;
impl euc_ecs::Component for Fired {}

#[test]
fn draining_a_warmed_pool_adds_no_slots() {
    let (mut vfx, system) = setup();
    vfx.reserve_instances(8000);
    let slots = vfx.slot_count();
    assert_eq!(slots, 8000);
    let mut world = World::new(WorldDesc::default());
    for k in 0..4000u64 {
        world.send_event(SpawnVfx::new(system, at(k as f64, 0.0, 0.0), VfxSeed(k)));
    }
    // Events become readable after the run they were sent in.
    world.run_label(ScheduleLabel::Frame);
    let spawned = vfx.drain(&world);
    assert_eq!(spawned, 4000);
    assert_eq!(vfx.slot_count(), slots);
    let attach = VfxAttach::World {
        position: WorldPos::ORIGIN,
        rotation: Quat::IDENTITY,
    };
    assert_eq!(
        SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(0)).at,
        attach
    );
}

/// One event naming an effect that is not loaded is dropped and counted. The events around
/// it, from any sender, still spawn.
#[test]
fn an_unknown_system_drops_only_its_event() {
    let (mut vfx, system) = setup();
    let mut world = World::new(WorldDesc::default());
    world.send_event(SpawnVfx::new(system, at(1.0, 0.0, 0.0), VfxSeed(1)));
    world.send_event(SpawnVfx::new(
        VfxSystemId(system.0 + 100),
        at(2.0, 0.0, 0.0),
        VfxSeed(2),
    ));
    world.send_event(SpawnVfx::new(system, at(3.0, 0.0, 0.0), VfxSeed(3)));
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.drain(&world), 2);
    let stats = vfx.stats();
    assert_eq!((stats.running, stats.spawn_errors), (2, 1));
    // Nothing is left to drain, and the count stands.
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.drain(&world), 0);
    assert_eq!(vfx.stats().spawn_errors, 1);
}

#[test]
fn spawned_particles_stay_in_world_space() {
    use euc_renderer::{FrameInput, Renderer, View, ViewId};
    let Some((mut r, runtime, feature)) = common::renderer() else {
        return;
    };
    let vfx = common::add_vfx(&mut r, &runtime, feature);
    let device = r.device().clone();
    // One still burst that lives two seconds.
    let system = vfx
        .load(&system(
            "SpawnBurst(at_s: 0.0, count: 64), Lifetime(min_s: 2.0, max_s: 2.0)",
        ))
        .unwrap();
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world.insert(entity, WorldTransform::default()).unwrap();
    world
        .insert(entity, Emitter::new(system, VfxSeed(8)))
        .unwrap();
    let view =
        View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, 64, 64).looking_at(WorldPos::ORIGIN);
    let frame = |r: &mut Renderer, world: &World, time: f32| {
        r.extract(world);
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time,
        })
        .expect("frame");
    };
    // No time has passed at the first frame; the burst spawns in the next.
    frame(&mut r, &world, 0.0);
    frame(&mut r, &world, 1.0 / 60.0);
    let id = vfx.emitter_instance(entity).expect("instance");
    let before = vfx.read_particles(&device, id).unwrap();
    assert_eq!(before.len(), 64);
    // The owner moves 5 m; the effect follows, its particles do not.
    world
        .insert(entity, WorldTransform::at(at(5.0, 0.0, 0.0)))
        .unwrap();
    for k in 2..=6 {
        frame(&mut r, &world, k as f32 / 60.0);
    }
    let after = vfx.read_particles(&device, id).unwrap();
    assert_eq!(after.len(), 64);
    for p in &after {
        assert!(p.position.x.abs() < 0.01, "{:?}", p.position);
    }
    let job = vfx.with_world(|w| w.last_jobs().to_vec());
    assert!(near(job[0].position, at(5.0, 0.0, 0.0), 1e-9));
}
