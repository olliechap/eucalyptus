//! Render interpolation of ticked transforms (REND-17): a tracked entity is drawn between its
//! last two tick poses at the frame's alpha, and nothing that runs inside a tick can tell.
//! Tests are numbered as in the plan (1 to 7) and its review (T11 to T18).

use std::sync::{Arc, Mutex};

use euc_ecs::{ChildOf, Entity, World, WorldDesc};
use euc_kernel::{App, AppDesc, FramePhase, TickClock};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn world() -> World {
    World::new(WorldDesc::default())
}

fn body(world: &mut World, at: WorldPos, body: RigidBody) -> Entity {
    let e = world.spawn();
    world.insert(e, WorldTransform::at(at)).unwrap();
    world.insert(e, body).unwrap();
    e
}

fn move_x(world: &mut World, e: Entity, dx: f64) {
    world.get_mut::<WorldTransform>(e).unwrap().position.0.x += dx;
}

fn drawn_x(world: &World, e: Entity) -> f64 {
    drawn_transform(world, e).unwrap().position.0.x
}

/// A hand-stepped game loop at a 60 Hz tick and `fps` frames a second for `frames` frames: a
/// body moves `step` metres a tick, and each frame's drawn x is returned. With `interpolate`
/// off, nothing records and no alpha is published, as on main.
fn run(fps: f64, frames: u32, step: f64, interpolate: bool) -> Vec<f64> {
    let mut world = world();
    let e = body(&mut world, wp(0.0, 0.0, 0.0), RigidBody::dynamic());
    let mut clock = TickClock::new(60).unwrap();
    let mut recorder = TickRecorder::new();
    let mut out = Vec::new();
    for _ in 0..frames {
        let due = clock.advance(1.0 / fps);
        for _ in 0..due {
            if interpolate {
                recorder.record(&mut world);
            }
            move_x(&mut world, e, step);
        }
        if interpolate {
            publish_tick_alpha(&mut world, clock.alpha(), due, due);
        }
        out.push(drawn_x(&world, e));
    }
    out
}

/// Test 1. At a 60 Hz tick and 240 Hz frames a dynamic body moving at constant speed is drawn
/// at evenly spaced positions. Without interpolation it is drawn as a staircase.
#[test]
fn a_body_at_constant_speed_is_drawn_evenly_spaced() {
    let step = 0.1;
    // The first frames before two ticks exist are left out.
    let drawn = run(240.0, 480, step, true);
    let steps: Vec<f64> = drawn[16..].windows(2).map(|w| w[1] - w[0]).collect();
    for (i, d) in steps.iter().enumerate() {
        assert!(
            (d - step / 4.0).abs() < 1e-6,
            "frame {i}: moved {d}, expected {}",
            step / 4.0
        );
    }
    // The control, as on main: three frames in four do not move, and the fourth jumps a tick.
    let stairs = run(240.0, 480, step, false);
    let jumps = stairs[16..]
        .windows(2)
        .filter(|w| (w[1] - w[0]).abs() > 1e-9)
        .count();
    let still = stairs[16..].windows(2).count() - jumps;
    assert!(
        still >= 3 * jumps - 3 && jumps > 100,
        "{still} still, {jumps} jumps"
    );
    // At 30 frames a second, two ticks a frame, it still moves two ticks a frame.
    let slow = run(30.0, 60, step, true);
    for w in slow[4..].windows(2) {
        assert!((w[1] - w[0] - 2.0 * step).abs() < 1e-6);
    }
}

fn tracked(world: &mut World, from: WorldTransform, to: WorldTransform) -> Entity {
    let e = world.spawn();
    world.insert(e, from).unwrap();
    assert!(PreviousTransform::track(world, e));
    record_previous(world);
    *world.get_mut::<WorldTransform>(e).unwrap() = to;
    e
}

fn alpha(world: &mut World, a: f32) {
    publish_tick_alpha(world, a, 1, 1);
}

/// Test 2. Alpha 0 is the previous pose and alpha 1 the current one, bit for bit, through a
/// 179 degree turn; halfway is halfway round the short arc.
#[test]
fn the_endpoints_are_exact_and_halfway_is_on_the_short_arc() {
    let mut world = world();
    let from = WorldTransform {
        position: wp(1.0e7 + 0.1, 2.0, -3.0),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.3),
    };
    let to = WorldTransform {
        position: wp(1.0e7 + 0.7, 2.5, -3.25),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.3 + 179.0f32.to_radians()),
    };
    let e = tracked(&mut world, from, to);
    alpha(&mut world, 0.0);
    assert_eq!(drawn_transform(&world, e), Some(from));
    alpha(&mut world, 1.0);
    assert_eq!(drawn_transform(&world, e), Some(to));
    alpha(&mut world, 0.5);
    let mid = drawn_transform(&world, e).unwrap();
    // The position is exact far from the origin: f64, not through an f32 offset.
    assert!(
        (mid.position.0.x - (1.0e7 + 0.4)).abs() < 1e-8,
        "{}",
        mid.position.0.x
    );
    let want = Quat::from_axis_angle(Vec3::Y, 0.3 + 89.5f32.to_radians());
    let dot = mid.rotation.x * want.x
        + mid.rotation.y * want.y
        + mid.rotation.z * want.z
        + mid.rotation.w * want.w;
    assert!(dot.abs() > 0.999_999, "halfway is {:?}", mid.rotation);
    assert!(mid.rotation.is_normalized());
    // Out-of-range and broken alphas draw the current pose.
    for bad in [1.0, 1.5, f32::NAN, f32::INFINITY] {
        alpha(&mut world, bad);
        assert_eq!(drawn_transform(&world, e), Some(to), "alpha {bad}");
    }
    alpha(&mut world, -1.0);
    assert_eq!(drawn_transform(&world, e), Some(from));
}

/// P2 of the #411 review. `WorldTransform::interpolated` itself, not through the published
/// alpha (which clamps): alpha 0 and any negative alpha are the previous pose bit for bit, over
/// seeded rotation pairs at small and large angles. A slerp at 0 followed by a renormalise
/// changes the last bit of about a third of unit quaternions, so the endpoint must not be
/// computed.
#[test]
fn alpha_zero_and_below_are_the_previous_pose_bit_for_bit() {
    fn bits(t: &WorldTransform) -> ([u64; 3], [u32; 4]) {
        let (p, q) = (t.position.0, t.rotation);
        (
            [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()],
            [q.x.to_bits(), q.y.to_bits(), q.z.to_bits(), q.w.to_bits()],
        )
    }
    let mut rng = euc_math::Rng::stream(0x0411, euc_math::StreamId(2));
    let unit = |rng: &mut euc_math::Rng| {
        let axis = Vec3::new(rng.f32() - 0.5, rng.f32() - 0.5, rng.f32() - 0.5);
        let axis = if axis.length() < 1e-3 {
            Vec3::Y
        } else {
            axis.normalize_or_zero()
        };
        (axis, (rng.f32() - 0.5) * 6.0)
    };
    let mut changed_by_slerp = 0;
    for i in 0..256 {
        let (axis, angle) = unit(&mut rng);
        let from = WorldTransform {
            position: wp(
                f64::from(rng.f32()) * 1.0e6,
                f64::from(rng.f32()) * 100.0,
                -f64::from(rng.f32()) * 1.0e6,
            ),
            rotation: Quat::from_axis_angle(axis, angle),
        };
        // Even pairs turn a little (the small-angle branch), odd ones a lot.
        let turn = if i % 2 == 0 {
            0.002
        } else {
            0.5 + rng.f32() * 2.5
        };
        let (axis, _) = unit(&mut rng);
        let to = WorldTransform {
            position: from.position.offset(Vec3::new(0.25, -0.5, 1.0)),
            rotation: mul(Quat::from_axis_angle(axis, turn), from.rotation),
        };
        let previous = PreviousTransform {
            pose: from,
            teleport: false,
            snaps: 0,
        };
        for alpha in [0.0, -0.0, -0.5, -1.0e9, f32::NEG_INFINITY] {
            let got = to.interpolated(Some(&previous), alpha);
            assert_eq!(bits(&got), bits(&from), "pair {i}, alpha {alpha}");
        }
        // The same pose just above 0 is computed, and close to the previous one.
        let near = to.interpolated(Some(&previous), 1.0e-6);
        changed_by_slerp += u32::from(bits(&near).1 != bits(&from).1);
        assert!((near.position.0.x - from.position.0.x).abs() < 1e-5);
    }
    assert!(changed_by_slerp > 0, "no pair's rotation was ever computed");
}

/// P1 of the #411 review. Netcode re-simulates in `NetReceive`, before the frame's first tick:
/// it must read today's pose, not the alpha the last frame drew with.
#[test]
fn net_receive_never_sees_the_last_frames_alpha() {
    let shared = Arc::new(Mutex::new(world()));
    let pawn = body(
        &mut shared.lock().unwrap(),
        wp(0.0, 0.0, 0.0),
        RigidBody::kinematic(),
    );
    let mut app = App::new(AppDesc::default()).unwrap();
    app.add_plugin(&TickInterpolationPlugin::new(shared.clone()))
        .unwrap();
    let world = shared.clone();
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, -10, "test.predict", move |_| {
            move_x(&mut world.lock().unwrap(), pawn, 1.0);
        });
    // What the frame before drew with, and what a re-simulation reads at the next frame's start.
    let drew = Arc::new(Mutex::new(1.0f32));
    let (world, last) = (shared.clone(), drew.clone());
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Present, 0, "test.drawn", move |_| {
            let world = world.lock().unwrap();
            *last.lock().unwrap() = world.resource::<TickAlpha>().map_or(1.0, |a| a.0);
        });
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (world, log, last) = (shared.clone(), seen.clone(), drew.clone());
    app.frame_loop_mut().add_phase_callback(
        FramePhase::NetReceive,
        i32::MIN,
        "test.resimulate",
        move |_| {
            let world = world.lock().unwrap();
            let today = *world.get::<WorldTransform>(pawn).unwrap();
            log.lock().unwrap().push((
                *last.lock().unwrap(),
                world.resource::<TickAlpha>().map(|a| a.0),
                drawn_transform(&world, pawn) == Some(today),
            ));
        },
    );
    let rate = f64::from(app.clock().tick_rate());
    app.step_frames(40, 0.7 / rate);
    let seen = seen.lock().unwrap();
    let after_a_blend: Vec<_> = seen
        .iter()
        .skip(4)
        .filter(|(drew, ..)| *drew > 0.05 && *drew < 0.95)
        .collect();
    assert!(after_a_blend.len() > 10, "no frame followed a blended one");
    for (drew, alpha, today) in after_a_blend {
        assert_eq!(*alpha, Some(1.0), "after a frame drawn at {drew}");
        assert!(*today, "NetReceive read a pose blended at {drew}");
    }
}

/// Test 3. A teleport draws no in-between frame, and the next tick interpolates again.
#[test]
fn a_teleport_draws_no_in_between_frame() {
    let mut world = world();
    let e = body(&mut world, wp(0.0, 0.0, 0.0), RigidBody::kinematic());
    record_previous(&mut world);
    move_x(&mut world, e, 0.1);
    // The tick teleports the entity across the map.
    record_previous(&mut world);
    move_x(&mut world, e, 500.0);
    PreviousTransform::snap(&mut world, e);
    for a in [0.0, 0.25, 0.5, 0.75] {
        alpha(&mut world, a);
        assert_eq!(drawn_x(&world, e), 500.1, "alpha {a}");
    }
    // The tick after it moves on from there.
    record_previous(&mut world);
    move_x(&mut world, e, 0.2);
    alpha(&mut world, 0.5);
    assert!((drawn_x(&world, e) - 500.2).abs() < 1e-9);
    // A snap on an entity that is not tracked does nothing.
    let loose = world.spawn();
    PreviousTransform::snap(&mut world, loose);
}

/// REND-28. Discontinuities are counted, and the count survives the records that clear the
/// teleport flag, so a frame that runs two ticks after a snap still sees it.
#[test]
fn snaps_count_discontinuities_and_survive_the_record() {
    let mut world = world();
    let e = body(&mut world, wp(0.0, 0.0, 0.0), RigidBody::kinematic());
    let loose = world.spawn();
    world
        .insert(loose, WorldTransform::at(wp(1.0, 0.0, 0.0)))
        .unwrap();
    assert_eq!(drawn_snaps(&world, e), 0, "not tracked yet");
    record_previous(&mut world);
    assert_eq!(drawn_snaps(&world, e), 0);
    // A child is drawn with its holder, so it reads its holder's count.
    let child = world.spawn();
    world
        .insert(child, WorldTransform::at(wp(0.0, 1.0, 0.0)))
        .unwrap();
    world.insert(child, ChildOf(e)).unwrap();
    move_x(&mut world, e, 500.0);
    PreviousTransform::snap(&mut world, e);
    assert_eq!((drawn_snaps(&world, e), drawn_snaps(&world, child)), (1, 1));
    // Two ticks in one frame: the flag is gone, the count is not.
    record_previous(&mut world);
    move_x(&mut world, e, 0.1);
    record_previous(&mut world);
    assert!(!world.get::<PreviousTransform>(e).unwrap().teleport);
    assert_eq!(drawn_snaps(&world, e), 1);
    // A correction moves through; a teleporting one counts.
    PreviousTransform::shift(
        &mut world,
        e,
        Vec3::new(0.1, 0.0, 0.0),
        Quat::IDENTITY,
        false,
    );
    assert_eq!(drawn_snaps(&world, e), 1);
    PreviousTransform::shift(
        &mut world,
        e,
        Vec3::new(9.0, 0.0, 0.0),
        Quat::IDENTITY,
        true,
    );
    assert_eq!(drawn_snaps(&world, e), 2);
    // The count reads the same at every alpha.
    alpha(&mut world, 0.5);
    assert_eq!(drawn_snaps(&world, e), 2);
    // `track` starts at 0 and a hand-over carries the count.
    assert!(PreviousTransform::track(&mut world, loose));
    assert_eq!(drawn_snaps(&world, loose), 0);
    PreviousTransform::hand_over(&mut world, e, loose);
    assert_eq!(drawn_snaps(&world, loose), 2);
    // Untracked: 0, and a snap does nothing.
    let free = world.spawn();
    PreviousTransform::snap(&mut world, free);
    assert_eq!(drawn_snaps(&world, free), 0);
}

/// Test 5. Without tracking, or without an alpha, the pose drawn is today's.
#[test]
fn nothing_changes_without_tracking_or_an_alpha() {
    let mut world = world();
    let from = WorldTransform::at(wp(0.0, 0.0, 0.0));
    let to = WorldTransform::at(wp(1.0, 0.0, 0.0));
    let e = tracked(&mut world, from, to);
    // The record set alpha 1; with the resource gone the same holds.
    assert_eq!(drawn_transform(&world, e), Some(to));
    world.remove_resource::<TickAlpha>();
    assert_eq!(drawn_transform(&world, e), Some(to));
    // An entity with no body that nobody tracked is drawn where it is at any alpha.
    let plain = world.spawn();
    world.insert(plain, from).unwrap();
    record_previous(&mut world);
    *world.get_mut::<WorldTransform>(plain).unwrap() = to;
    alpha(&mut world, 0.25);
    assert_eq!(drawn_transform(&world, plain), Some(to));
    assert!(world.get::<PreviousTransform>(plain).is_none());
}

/// Test 6 and T12. The previous pose is stored sparse and is no part of a snapshot.
#[test]
fn the_previous_pose_is_sparse_and_not_state() {
    let build = |track: bool| {
        let mut world = world();
        PhysicsPlugin::new(PhysicsWorldDesc::default())
            .install(&mut world)
            .unwrap();
        let e = body(&mut world, wp(1.0, 2.0, 3.0), RigidBody::dynamic());
        if track {
            record_previous(&mut world);
            move_x(&mut world, e, 0.0);
            alpha(&mut world, 0.4);
            assert!(world.get::<PreviousTransform>(e).is_some());
        }
        world
    };
    assert_eq!(
        build(true).snapshot_ron().unwrap(),
        build(false).snapshot_ron().unwrap()
    );
    let sparse = |world: &World| {
        let previous = world.component_id_of::<PreviousTransform>().unwrap();
        let opt_out = world.component_id_of::<NoTickInterpolation>().unwrap();
        world.component_is_sparse(previous) && world.component_is_sparse(opt_out)
    };
    // After the plugin's install, with nothing tracked yet.
    let shared = Arc::new(Mutex::new(world()));
    let mut app = App::new(AppDesc::default()).unwrap();
    app.add_plugin(&TickInterpolationPlugin::new(shared.clone()))
        .unwrap();
    assert!(sparse(&shared.lock().unwrap()));
    // After `track` on a fresh world, and after `exclude` on another.
    let mut fresh = world();
    let e = fresh.spawn();
    fresh.insert(e, WorldTransform::default()).unwrap();
    PreviousTransform::track(&mut fresh, e);
    assert!(sparse(&fresh));
    let mut fresh = world();
    let e = fresh.spawn();
    PreviousTransform::exclude(&mut fresh, e);
    assert!(sparse(&fresh));
}

/// Test 7 and T11. Under the kernel's frame loop the record runs before a mover at netcode's
/// tick order, so the previous pose is the one before the move; and a reader inside the tick
/// sees the uninterpolated drawn pose whatever alpha the last frame published.
#[test]
fn the_record_runs_first_and_a_tick_sees_todays_pose() {
    const NETCODE_TICK_ORDER: i32 = -10;
    const { assert!(RECORD_PREVIOUS_ORDER < NETCODE_TICK_ORDER) };
    let shared = Arc::new(Mutex::new(world()));
    let pawn = {
        let mut world = shared.lock().unwrap();
        let pawn = body(&mut world, wp(0.0, 0.0, 0.0), RigidBody::kinematic());
        let offset = VisualOffset {
            translation: Vec3::new(0.0, 0.25, 0.0),
            rotation: Quat::from_axis_angle(Vec3::Y, 0.1),
        };
        world.insert(pawn, offset).unwrap();
        pawn
    };
    let mut app = App::new(AppDesc::default()).unwrap();
    app.add_plugin(&TickInterpolationPlugin::new(shared.clone()))
        .unwrap();
    // The mover is registered first, and still runs after the record.
    let world = shared.clone();
    app.frame_loop_mut().add_phase_callback(
        FramePhase::Tick,
        NETCODE_TICK_ORDER,
        "test.predict",
        move |_| move_x(&mut world.lock().unwrap(), pawn, 1.0),
    );
    // What a system in the world schedule (order 0) reads inside the tick.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (world, log) = (shared.clone(), seen.clone());
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "test.schedule", move |_| {
            let world = world.lock().unwrap();
            let t = *world.get::<WorldTransform>(pawn).unwrap();
            let today = t.drawn(world.get::<VisualOffset>(pawn));
            let alpha = world.resource::<TickAlpha>().map(|a| a.0);
            log.lock()
                .unwrap()
                .push((drawn_transform(&world, pawn) == Some(today), alpha));
        });
    // What the frame draws: after the plugin's alpha, at `LateLatch`.
    let frames = Arc::new(Mutex::new(Vec::new()));
    let (world, log) = (shared.clone(), frames.clone());
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::LateLatch, 0, "test.present", move |ctx| {
            let world = world.lock().unwrap();
            let alpha = world.resource::<TickAlpha>().unwrap().0;
            assert_eq!(alpha, ctx.clock.alpha());
            let x = world.get::<WorldTransform>(pawn).unwrap().position.0.x;
            let previous = world
                .get::<PreviousTransform>(pawn)
                .map(|p| p.pose.position.0.x);
            log.lock()
                .unwrap()
                .push((alpha, x, previous, drawn_x(&world, pawn)));
        });
    let rate = f64::from(app.clock().tick_rate());
    // Frames at 0.7 of a tick: the alpha left by a frame is rarely 0 when a tick begins.
    app.step_frames(40, 0.7 / rate);
    let seen = seen.lock().unwrap();
    assert!(seen.len() > 20);
    assert!(
        seen.iter()
            .all(|(same, alpha)| *same && *alpha == Some(1.0)),
        "a tick saw a frame's alpha: {seen:?}"
    );
    let frames = frames.lock().unwrap();
    let mut blended = 0;
    for (alpha, x, previous, drawn) in frames.iter().skip(4) {
        // The pose recorded is the one before this tick's move, a metre back.
        assert_eq!(*previous, Some(x - 1.0));
        assert!((drawn - (x - 1.0 + f64::from(*alpha))).abs() < 1e-6);
        blended += u32::from(*alpha > 0.05 && *alpha < 0.95);
    }
    assert!(blended > 10, "the run never drew between two ticks");
}

/// T15. Moving root bodies are tracked by default at their pose then; children, static
/// bodies, bodiless entities and opted-out entities are not.
#[test]
fn moving_root_bodies_are_tracked_by_default() {
    let mut world = world();
    let dynamic = body(&mut world, wp(40.0, 0.0, 0.0), RigidBody::dynamic());
    let kinematic = body(&mut world, wp(41.0, 0.0, 0.0), RigidBody::kinematic());
    let fixed = body(&mut world, wp(42.0, 0.0, 0.0), RigidBody::fixed());
    let child = body(&mut world, wp(43.0, 0.0, 0.0), RigidBody::dynamic());
    world.insert(child, ChildOf(dynamic)).unwrap();
    let out = body(&mut world, wp(44.0, 0.0, 0.0), RigidBody::dynamic());
    PreviousTransform::exclude(&mut world, out);
    let bodiless = world.spawn();
    world
        .insert(bodiless, WorldTransform::at(wp(45.0, 0.0, 0.0)))
        .unwrap();
    let mut recorder = TickRecorder::new();
    recorder.record(&mut world);
    let has = |world: &World, e| world.get::<PreviousTransform>(e).is_some();
    assert!(has(&world, dynamic) && has(&world, kinematic));
    assert!(!has(&world, fixed) && !has(&world, child) && !has(&world, out));
    assert!(!has(&world, bodiless));
    // A body's first frames draw no sweep from the origin: it is tracked from where it is.
    move_x(&mut world, dynamic, 0.1);
    alpha(&mut world, 0.0);
    assert_eq!(drawn_x(&world, dynamic), 40.0);
    // A body spawned mid-run is drawn where it is until its first record.
    let late = body(&mut world, wp(90.0, 0.0, 0.0), RigidBody::dynamic());
    alpha(&mut world, 0.3);
    assert_eq!(drawn_x(&world, late), 90.0);
    recorder.record(&mut world);
    move_x(&mut world, late, 1.0);
    alpha(&mut world, 0.0);
    assert_eq!(drawn_x(&world, late), 90.0);
    // Opting out a tracked entity stops it, and opting back in tracks it at its pose then.
    PreviousTransform::exclude(&mut world, dynamic);
    assert!(!has(&world, dynamic));
    recorder.record(&mut world);
    assert!(!has(&world, dynamic));
    PreviousTransform::include(&mut world, dynamic);
    recorder.record(&mut world);
    assert_eq!(
        world
            .get::<PreviousTransform>(dynamic)
            .map(|p| p.pose.position.0.x),
        Some(40.1)
    );
    // The marker set behind the API's back is honoured at the next record.
    world.insert(kinematic, NoTickInterpolation).unwrap();
    recorder.record(&mut world);
    assert!(!has(&world, kinematic));
}

/// T17 (and test 4). A tracked pawn with a visual offset and a rotated socket child: the
/// child keeps one pose in the pawn's drawn frame on every frame of a tick, and the pawn is
/// drawn at its interpolated pose plus the offset.
#[test]
fn a_child_moves_rigidly_with_its_interpolated_and_offset_parent() {
    let mut world = world();
    let from = WorldTransform {
        position: wp(10.0, 0.0, 5.0),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.2),
    };
    let to = WorldTransform {
        position: wp(10.4, 0.0, 5.3),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.9),
    };
    // The socket sits 0.5 m out along the pawn's local x, turned on its own axis.
    let local = Vec3::new(0.5, 1.2, 0.1);
    let local_turn = Quat::from_axis_angle(Vec3::X, 0.4);
    let socket_at = |pawn: &WorldTransform| WorldTransform {
        position: pawn.position.offset(pawn.rotation.rotate(local)),
        rotation: mul(pawn.rotation, local_turn),
    };
    let pawn = world.spawn();
    world.insert(pawn, from).unwrap();
    world.insert(pawn, RigidBody::kinematic()).unwrap();
    let offset = VisualOffset {
        translation: Vec3::new(0.3, 0.0, -0.2),
        rotation: Quat::from_axis_angle(Vec3::Y, -0.25),
    };
    world.insert(pawn, offset).unwrap();
    let socket = world.spawn();
    world.insert(socket, socket_at(&from)).unwrap();
    world.insert(socket, ChildOf(pawn)).unwrap();
    record_previous(&mut world);
    *world.get_mut::<WorldTransform>(pawn).unwrap() = to;
    *world.get_mut::<WorldTransform>(socket).unwrap() = socket_at(&to);
    assert!(world.get::<PreviousTransform>(socket).is_none());

    // At alpha 1 the result is today's: the offset about the simulated pawn.
    alpha(&mut world, 1.0);
    let today = drawn_transform(&world, socket).unwrap();
    let in_pawn = |world: &World| {
        let p = drawn_transform(world, pawn).unwrap();
        let s = drawn_transform(world, socket).unwrap();
        let inv = p.rotation.inverse();
        (
            inv.rotate(s.position.relative_to(p.position)),
            mul(inv, s.rotation),
        )
    };
    let (want_at, want_turn) = in_pawn(&world);
    assert!((want_at - local).length() < 1e-5, "{want_at:?}");
    for a in [0.0, 0.2, 0.5, 0.8] {
        alpha(&mut world, a);
        let (at, turn) = in_pawn(&world);
        assert!(
            (at - want_at).length() < 1e-5,
            "alpha {a}: socket at {at:?}"
        );
        let dot = turn.x * want_turn.x
            + turn.y * want_turn.y
            + turn.z * want_turn.z
            + turn.w * want_turn.w;
        assert!(dot.abs() > 0.999_99, "alpha {a}: socket turned {turn:?}");
        // The pawn itself: the interpolated pose, then its offset.
        let blended = to.interpolated(world.get::<PreviousTransform>(pawn), a);
        assert_eq!(
            drawn_transform(&world, pawn),
            Some(blended.drawn(Some(&offset)))
        );
        // And the socket does move with it, not with the simulated pawn.
        if a < 0.8 {
            let s = drawn_transform(&world, socket).unwrap();
            assert!(s.position.relative_to(today.position).length() > 0.05);
        }
    }
    // A tracked child under a tracked parent uses its own two poses.
    PreviousTransform::track(&mut world, socket);
    world.get_mut::<PreviousTransform>(socket).unwrap().pose = socket_at(&from);
    alpha(&mut world, 0.0);
    let s = drawn_transform(&world, socket).unwrap();
    let p = drawn_transform(&world, pawn).unwrap();
    let at = p
        .rotation
        .inverse()
        .rotate(s.position.relative_to(p.position));
    assert!((at - want_at).length() < 1e-5);
}

fn mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// T18. Hand-stepped: a frame that ran fewer ticks than were due publishes alpha 1, and a
/// paused run's drawn pose holds still.
#[test]
fn a_paused_game_draws_its_newest_tick_and_holds_still() {
    let mut world = world();
    let e = body(&mut world, wp(0.0, 0.0, 0.0), RigidBody::dynamic());
    let mut clock = TickClock::new(60).unwrap();
    let mut recorder = TickRecorder::new();
    let mut frame = |world: &mut World, allowed: fn(u32) -> u32| {
        let due = clock.advance(1.0 / 144.0);
        let ran = allowed(due);
        for _ in 0..ran {
            recorder.record(world);
            move_x(world, e, 0.1);
        }
        publish_tick_alpha(world, clock.alpha(), ran, due);
        (
            due,
            world.resource::<TickAlpha>().unwrap().0,
            drawn_x(world, e),
        )
    };
    for _ in 0..30 {
        frame(&mut world, |due| due);
    }
    // Paused: the clock still makes ticks due, the game runs none.
    let paused: Vec<_> = (0..10).map(|_| frame(&mut world, |_| 0)).collect();
    let newest = world.get::<WorldTransform>(e).unwrap().position.0.x;
    assert!(paused.iter().any(|(due, _, _)| *due > 0));
    let after: Vec<f64> = paused
        .iter()
        .skip_while(|(due, _, _)| *due == 0)
        .map(|(_, _, x)| *x)
        .collect();
    assert!(after.len() >= 5);
    assert!(after.iter().all(|x| *x == newest), "{after:?}");
    // Resumed: the first tick records, and frames blend again.
    let resumed: Vec<_> = (0..10).map(|_| frame(&mut world, |due| due)).collect();
    assert!(resumed.iter().any(|(_, alpha, _)| *alpha < 1.0));
    assert!(resumed.last().unwrap().2 > newest);
}

/// The shift a correction outside a tick makes (R5): both ends of the segment move, so the
/// drawn pose moves by the correction at any alpha; with `teleport`, it snaps.
#[test]
fn a_shift_moves_the_whole_segment() {
    let mut world = world();
    let from = WorldTransform::at(wp(0.0, 0.0, 0.0));
    let to = WorldTransform::at(wp(1.0, 0.0, 0.0));
    let e = tracked(&mut world, from, to);
    alpha(&mut world, 0.25);
    assert_eq!(drawn_x(&world, e), 0.25);
    // The correction: the current pose moves half a metre along z and turns.
    let turn = Quat::from_axis_angle(Vec3::Y, 0.5);
    let d = Vec3::new(0.0, 0.0, 0.5);
    {
        let t = world.get_mut::<WorldTransform>(e).unwrap();
        t.position = t.position.offset(d);
        t.rotation = turn;
    }
    PreviousTransform::shift(&mut world, e, d, turn, false);
    let drawn = drawn_transform(&world, e).unwrap();
    assert_eq!((drawn.position.0.x, drawn.position.0.z), (0.25, 0.5));
    assert!((drawn.rotation.y - turn.y).abs() < 1e-6);
    PreviousTransform::shift(&mut world, e, Vec3::ZERO, Quat::IDENTITY, true);
    assert_eq!(drawn_x(&world, e), 1.0);
}

/// NETC-22: `PreviousTransform::hand_over` lets one entity take another's place on screen. The
/// taker is let back into tick interpolation and gets the giver's previous pose, its teleport
/// mark included, so with the giver's `WorldTransform` it is drawn where the giver was. From a
/// giver that is not tracked, the taker loses its own previous pose.
#[test]
fn a_previous_pose_is_handed_to_the_entity_that_takes_anothers_place() {
    let mut world = world();
    let (from, to) = (
        WorldTransform::at(wp(1.0, 2.0, 3.0)),
        WorldTransform::at(wp(2.0, 2.0, 3.0)),
    );
    let giver = tracked(&mut world, from, to);
    alpha(&mut world, 0.5);
    let drawn = drawn_transform(&world, giver).unwrap();
    assert!((drawn.position.0.x - 1.5).abs() < 1e-9);
    // The taker was drawn as a remote entity: kept out, at another pose.
    let taker = world.spawn();
    world.insert(taker, to).unwrap();
    PreviousTransform::exclude(&mut world, taker);
    assert_eq!(drawn_transform(&world, taker).unwrap(), to);
    PreviousTransform::hand_over(&mut world, giver, taker);
    assert!(world.get::<NoTickInterpolation>(taker).is_none());
    assert_eq!(
        world.get::<PreviousTransform>(taker),
        world.get::<PreviousTransform>(giver)
    );
    assert_eq!(drawn_transform(&world, taker).unwrap(), drawn);
    // And it is tracked on from the next record, like any other.
    world.despawn(giver).unwrap();
    record_previous(&mut world);
    assert_eq!(world.get::<PreviousTransform>(taker).unwrap().pose, to);

    // A teleport mark goes too.
    let snapped = tracked(&mut world, from, to);
    PreviousTransform::snap(&mut world, snapped);
    let other = world.spawn();
    world.insert(other, to).unwrap();
    PreviousTransform::hand_over(&mut world, snapped, other);
    assert!(world.get::<PreviousTransform>(other).unwrap().teleport);
    // From an entity that is not tracked, the taker's own previous pose goes.
    let untracked = world.spawn();
    world.insert(untracked, to).unwrap();
    PreviousTransform::hand_over(&mut world, untracked, other);
    assert!(world.get::<PreviousTransform>(other).is_none());
}
