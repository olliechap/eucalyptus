//! Mounts and riders (ANIM-25): mounting by a warped montage, riding on the mount's seat with
//! the rider's input driving it, and getting off beside it. Generic rigs and greyboxes only.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;
use euc_ecs::Entity;
use euc_gameplay::harness::{wp, GreyboxBuilder, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_math::{Vec3, WorldPos};
use euc_physics::{Collider, PhysicsWorld, QueryFilter, ShapeRef, WorldTransform};
use euc_reflect::LocKey;

const RIDER_GRAPH: &str = r#"(
    version: 1,
    name: "rider",
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "body", node: Slot(name: "full", input: "idle")),
    ],
    root: "body",
    montages: [
        (name: "mount", clip: "mount", slot: "full", blend_in: 0.05, blend_out: 0.05,
         root_motion: true),
        (name: "dismount", clip: "dismount", slot: "full", blend_in: 0.05, blend_out: 0.05,
         root_motion: true),
    ],
)"#;

const MOUNT_GRAPH: &str = r#"(
    version: 1,
    name: "mount",
    nodes: [(name: "idle", node: Clip((clip: "idle")))],
    root: "idle",
)"#;

/// A clip on the biped whose root follows `keys` (time, [x, y, z]) in the rig's frame (+Z
/// forward), linearly.
fn rooted(name: &str, duration: f32, keys: &[(f32, [f32; 3])]) -> AnimClip {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let mut ir = biped_cycle(name, duration, 0.3, 1.0);
    let root = ir
        .channels
        .iter_mut()
        .find(|c| c.node == 0)
        .expect("the cycle moves its root");
    root.times = keys.iter().map(|k| k.0).collect();
    root.values = keys.iter().flat_map(|k| k.1).collect();
    AnimClip::from_ir(&ir, &skel).unwrap()
}

fn bind(ron: &str, clips: Vec<AnimClip>) -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let idle = AnimClip::from_ir(&biped_pose("idle", 2.0, 0.0, 0.05), &skel).unwrap();
    let clips: BTreeMap<String, Arc<AnimClip>> = std::iter::once(idle)
        .chain(clips)
        .map(|c| (c.name.clone(), Arc::new(c)))
        .collect();
    AnimGraph::from_ron(ron)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

fn rider_graph() -> Arc<BoundGraph> {
    // A step in, then up onto the seat: 1 m level, 0.9 m up, in 0.8 s.
    let mount = rooted(
        "mount",
        0.8,
        &[
            (0.0, [0.0, 0.0, 0.0]),
            (0.4, [0.0, 0.0, 0.6]),
            (0.8, [0.0, 0.9, 1.0]),
        ],
    );
    // Over the side and down: 1 m level, 0.9 m down, in 0.7 s.
    let dismount = rooted(
        "dismount",
        0.7,
        &[
            (0.0, [0.0, 0.0, 0.0]),
            (0.3, [0.0, 0.1, 0.5]),
            (0.7, [0.0, -0.9, 1.0]),
        ],
    );
    bind(RIDER_GRAPH, vec![mount, dismount])
}

fn mount_graph() -> Arc<BoundGraph> {
    bind(MOUNT_GRAPH, Vec::new())
}

fn floor() -> GreyboxBuilder {
    GreyboxBuilder::new().block(wp(-30.0, -1.0, -30.0), wp(30.0, 0.0, 30.0), 0)
}

const MOUNT_AT: [f64; 3] = [0.0, 0.0, 0.0];

/// The mount: the biped's pelvis is the seat; off to the left (-X) or the right (+X).
fn mountable(montages: bool) -> Mountable {
    let mut seat = MountSeat::new("pelvis");
    seat.lean = Some(SeatLean::new(&[("spine", 1.0)]));
    let mut m = Mountable::new(
        vec![seat],
        vec![Vec3::new(-1.1, 0.0, 0.0), Vec3::new(1.1, 0.0, 0.0)],
    );
    if montages {
        m.mount_montage = Some(WarpedMontage::new("mount", [0.0, 0.8]));
        m.dismount_montage = Some(WarpedMontage::new("dismount", [0.0, 0.7]));
    }
    m
}

struct Ride {
    h: TraversalHarness,
    rider: Entity,
    mount: Entity,
}

/// A grounded rider 1.2 m to the mount's right (+X), and the mount facing -Z (its right is
/// +X), both with graphs; combat for interaction.
fn ride(workers: usize, montages: bool, greybox: &GreyboxBuilder) -> Ride {
    let mut h = TraversalHarness::new(
        workers,
        MovementParams::default(),
        greybox,
        RespawnRules { kill_height: -10.0 },
        wp(1.2, 0.0, 0.0),
        FACE_PLUS_X,
    )
    .unwrap();
    let (_, mount) = h
        .add_player(
            2,
            MovementParams::default(),
            wp(MOUNT_AT[0], MOUNT_AT[1], MOUNT_AT[2]),
            0.0,
        )
        .unwrap();
    AnimationPlugin::default().install(&mut h.world);
    CombatPlugin.install(&mut h.world);
    let rider = h.pawn;
    for (e, graph) in [(rider, rider_graph()), (mount, mount_graph())] {
        h.world.insert(e, AnimGraphInstance::new(graph)).unwrap();
        h.world.insert(e, Pose::default()).unwrap();
        // The fixture rig faces +Z; pawns face -Z.
        h.world
            .insert(e, ModelFacing(std::f32::consts::PI))
            .unwrap();
    }
    h.world.insert(rider, Interactor::default()).unwrap();
    h.world.insert(mount, mountable(montages)).unwrap();
    h.world
        .insert(
            mount,
            Interactable {
                prompt: LocKey::from_id("mount.ride"),
                hold_secs: 0.0,
                range_m: 3.0,
                required_tags: Vec::new(),
                action: InteractAction::Use,
                enabled: true,
            },
        )
        .unwrap();
    for _ in 0..30 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    assert!(h.movement().is_some_and(|m| m.grounded));
    Ride { h, rider, mount }
}

fn pos(h: &TraversalHarness, e: Entity) -> WorldPos {
    h.world.get::<WorldTransform>(e).unwrap().position
}

fn phase(h: &TraversalHarness, rider: Entity) -> Option<RidePhase> {
    h.world.get::<Riding>(rider).map(|r| r.phase)
}

/// Whether the rider's capsule, when it is in the scene, overlaps the mount's body.
fn rider_in_mount(h: &TraversalHarness, rider: Entity, mount: Entity) -> bool {
    let Some(c) = h.world.get::<Collider>(rider) else {
        return false;
    };
    let ShapeRef::Capsule {
        half_height,
        radius,
    } = c.shape
    else {
        panic!("a pawn's collider is a capsule");
    };
    let physics = h.world.resource::<PhysicsWorld>().unwrap();
    let Some(body) = physics.body_of(mount) else {
        return false;
    };
    let mut hits = Vec::new();
    physics.query().overlap(
        &ShapeRef::Capsule {
            half_height,
            radius,
        },
        pos(h, rider).offset(c.local.translation),
        euc_math::Quat::IDENTITY,
        &QueryFilter::default().only_body(body),
        &mut hits,
    );
    !hits.is_empty()
}

/// Steps until `done` or `limit` ticks, checking the rider never overlaps the mount.
fn run_until(
    r: &mut Ride,
    limit: u32,
    intent: impl Fn(u32) -> MoveIntent,
    mut done: impl FnMut(&TraversalHarness) -> bool,
) -> u32 {
    for t in 0..limit {
        r.h.step(intent(t));
        assert!(
            !rider_in_mount(&r.h, r.rider, r.mount),
            "tick {t}: the rider's capsule is in the mount"
        );
        if done(&r.h) {
            return t + 1;
        }
    }
    panic!("not done in {limit} ticks");
}

fn idle() -> MoveIntent {
    MoveIntent::idle_at(FACE_PLUS_X)
}

/// Mounts by use and waits until seated and settled.
fn mount_by_use(r: &mut Ride) {
    request_use(&mut r.h.world, r.rider, r.mount);
    r.h.step(idle());
    let first: Vec<Interacted> = r.h.world.read_events::<Interacted>();
    assert_eq!(
        first.last().map(|i| i.outcome.clone()),
        Some(InteractOutcome::Approaching)
    );
    assert_eq!(phase(&r.h, r.rider), Some(RidePhase::Mounting));
    assert!(
        r.h.world.get::<Collider>(r.rider).is_none(),
        "out of the scene"
    );
    let rider = r.rider;
    let mut used = false;
    run_until(
        r,
        120,
        |_| idle(),
        |h| {
            used |= h
                .world
                .read_events::<Interacted>()
                .iter()
                .any(|i| i.outcome == InteractOutcome::Used);
            phase(h, rider) == Some(RidePhase::Seated)
        },
    );
    // The ease onto the seat.
    run_until(
        r,
        30,
        |_| idle(),
        |h| {
            h.world
                .get::<RiderSeat>(rider)
                .is_some_and(RiderSeat::seated)
        },
    );
    let _ = used;
}

/// Where the seat puts the rider's feet now.
fn seat_now(h: &TraversalHarness, rider: Entity, mount: Entity) -> WorldPos {
    let _ = rider;
    seat_placement(
        &h.world,
        mount,
        &SocketAttach::Joint(1),
        &euc_math::Transform::IDENTITY,
    )
    .unwrap()
    .position
}

/// Gets off at `exit` and returns where the dismount ended.
fn dismount_at(r: &mut Ride, exit: usize) -> WorldPos {
    request_dismount(&mut r.h.world, r.rider, Some(exit)).unwrap();
    let point = r.h.world.get::<Riding>(r.rider).unwrap().exit().unwrap();
    assert_eq!(phase(&r.h, r.rider), Some(RidePhase::Dismounting));
    let rider = r.rider;
    let mut ended = None;
    let mut off = None;
    run_until(
        r,
        120,
        |_| idle(),
        |h| {
            for e in h.world.read_events::<WarpedMoveEnded>() {
                ended.get_or_insert(e);
            }
            for e in h.world.read_events::<Dismounted>() {
                off.get_or_insert(e);
            }
            h.world.get::<Riding>(rider).is_none()
        },
    );
    let ended = ended.expect("the dismount move ended");
    let off = off.expect("Dismounted");
    assert_eq!(ended.end, WarpedMoveEnd::Finished);
    assert!(matches!(ended.kind, WarpedMoveKind::Dismount { .. }));
    assert!(!off.thrown);
    // The capsule is back where the montage ended, which is the exit point.
    assert!(r.h.world.get::<Collider>(rider).is_some());
    assert!(r.h.world.get::<RiderSeat>(rider).is_none());
    assert!(r.h.world.get::<RiderLean>(rider).is_none());
    assert!(
        ended.at.relative_to(point).length() < 0.01,
        "landed {} m off",
        ended.at.relative_to(point).length()
    );
    assert!(off.at.relative_to(ended.at).length() < 1e-6);
    let now = pos(&r.h, rider);
    assert!(now.relative_to(ended.at).length() < 0.05);
    // It lands and walks again.
    run_until(
        r,
        60,
        |_| idle(),
        |h| {
            h.world
                .get::<CharacterMovement>(rider)
                .is_some_and(|m| m.grounded)
        },
    );
    point
}

#[test]
fn mount_ride_a_circle_and_dismount_on_both_sides() {
    let mut r = ride(0, true, &floor());
    for exit in [0usize, 1] {
        mount_by_use(&mut r);
        let (rider, mount) = (r.rider, r.mount);
        assert!(r.h.world.get::<RiderLean>(rider).is_some());
        // Ride a circle: forward, the look turning a full turn in 8 s.
        let start = pos(&r.h, mount);
        let yaw0 =
            r.h.world
                .get::<CharacterMovement>(mount)
                .unwrap()
                .facing_yaw;
        let mut far = 0.0f64;
        let mut turned = 0.0f32;
        let mut last_yaw = yaw0;
        let mut leaned = 0.0f32;
        for t in 0..480u32 {
            let yaw = yaw0 + t as f32 * (std::f32::consts::TAU / 480.0);
            r.h.step(MoveIntent::forward_at(yaw));
            assert!(!rider_in_mount(&r.h, rider, mount));
            let m = r.h.world.get::<CharacterMovement>(mount).unwrap();
            let d = (m.facing_yaw - last_yaw + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            turned += d;
            last_yaw = m.facing_yaw;
            far = far.max(pos(&r.h, mount).relative_to(start).length() as f64);
            // The rider sits on the seat the whole way round.
            let off = pos(&r.h, rider)
                .relative_to(seat_now(&r.h, rider, mount))
                .length();
            assert!(off < 1e-3, "tick {t}: {off} m off the seat");
            let rm = r.h.world.get::<CharacterMovement>(rider).unwrap();
            assert_eq!(rm.mode, MovementMode::External);
            leaned = leaned.max(r.h.world.get::<RiderLean>(rider).unwrap().tilt().length());
        }
        assert!(far > 2.0, "the mount went {far} m");
        assert!(turned > 5.5, "the mount turned {turned} rad");
        assert!(leaned > 0.01, "the rider leaned {leaned} rad into the turn");
        // Stop, then off.
        for _ in 0..60 {
            r.h.step(idle());
        }
        let mount_frame = *r.h.world.get::<WorldTransform>(mount).unwrap();
        let side = mountable(true).exits[exit];
        let expected = mount_frame
            .position
            .offset(mount_frame.rotation.rotate(side));
        let point = dismount_at(&mut r, exit);
        let level = point.relative_to(expected);
        assert!(
            (level.x * level.x + level.z * level.z).sqrt() < 0.01,
            "exit {exit}: {level:?} from the exit"
        );
        // The mount stays put once its driver is off.
        let before = pos(&r.h, mount);
        for _ in 0..30 {
            r.h.step(idle());
        }
        assert!(pos(&r.h, mount).relative_to(before).length() < 0.01);
        // Walk back beside it for the next side.
        let back = *r.h.world.get::<WorldTransform>(mount).unwrap();
        let start = back
            .position
            .offset(back.rotation.rotate(Vec3::new(1.2, 0.0, 0.0)));
        r.h.world.insert(rider, WorldTransform::at(start)).unwrap();
        for _ in 0..20 {
            r.h.step(idle());
        }
    }
}

#[test]
fn seated_riders_are_external_with_foot_ik_off() {
    let mut r = ride(0, true, &floor());
    let rider = r.rider;
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let ik = FootIk::from_names(
        &skel,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap();
    r.h.world.insert(rider, ik).unwrap();
    mount_by_use(&mut r);
    r.h.step(idle());
    let m = r.h.world.get::<CharacterMovement>(rider).unwrap();
    assert_eq!(m.mode, MovementMode::External);
    assert_eq!(r.h.world.get::<FootIk>(rider).unwrap().weight, 0.0);
    assert!(r.h.world.get::<Collider>(rider).is_none());
    let physics = r.h.world.resource::<PhysicsWorld>().unwrap();
    assert!(
        physics.body_of(rider).is_none(),
        "the capsule is out of the scene"
    );
    // Use gets it off.
    let mut press = idle();
    press.actions.use_ = true;
    r.h.step(press);
    assert_eq!(phase(&r.h, rider), Some(RidePhase::Dismounting));
}

#[test]
fn a_taken_seat_refuses_a_second_rider() {
    let mut r = ride(0, false, &floor());
    assert_eq!(
        start_mount(&mut r.h.world, r.rider, r.mount),
        Ok(RidePhase::Seated)
    );
    let (_, other) =
        r.h.add_player(3, MovementParams::default(), wp(-1.2, 0.0, 0.0), 0.0)
            .unwrap();
    r.h.step(idle());
    assert_eq!(
        start_mount(&mut r.h.world, other, r.mount),
        Err(MountRefusal::SeatTaken)
    );
    assert_eq!(
        start_mount(&mut r.h.world, r.rider, r.mount),
        Err(MountRefusal::Busy)
    );
    assert!(r.h.world.get::<Collider>(other).is_some());
    r.h.world.insert(other, ExternalStep).unwrap();
    assert_eq!(
        start_mount(&mut r.h.world, other, r.rider),
        Err(MountRefusal::Predicted)
    );
}

#[test]
fn a_mount_without_montages_seats_at_once() {
    let mut r = ride(0, false, &floor());
    let (rider, mount) = (r.rider, r.mount);
    request_use(&mut r.h.world, rider, mount);
    r.h.step(idle());
    let outcomes: Vec<InteractOutcome> =
        r.h.world
            .read_events::<Interacted>()
            .into_iter()
            .map(|i| i.outcome)
            .collect();
    assert_eq!(outcomes, vec![InteractOutcome::Used]);
    assert_eq!(phase(&r.h, rider), Some(RidePhase::Seated));
    for _ in 0..20 {
        r.h.step(idle());
    }
    assert!(
        pos(&r.h, rider)
            .relative_to(seat_now(&r.h, rider, mount))
            .length()
            < 1e-3
    );
    // Off at once, on the right.
    request_dismount(&mut r.h.world, rider, Some(1)).unwrap();
    assert!(r.h.world.get::<Riding>(rider).is_none());
    assert!(r.h.world.get::<Collider>(rider).is_some());
    let at = pos(&r.h, rider);
    assert!((at.0.x - 1.1).abs() < 0.01, "{at:?}");
}

#[test]
fn a_dismount_with_no_space_is_refused() {
    // Walls 0.9 m either side of the mount: no exit has room.
    let walls = floor()
        .block(wp(-1.4, 0.0, -3.0), wp(-0.9, 3.0, 3.0), 0)
        .block(wp(0.9, 0.0, -3.0), wp(1.4, 3.0, 3.0), 0);
    let mut r = ride(0, false, &walls);
    // The rider stands behind the mount, between the walls.
    let rider = r.rider;
    r.h.world
        .insert(rider, WorldTransform::at(wp(0.0, 0.0, 1.2)))
        .unwrap();
    for _ in 0..10 {
        r.h.step(idle());
    }
    assert_eq!(
        start_mount(&mut r.h.world, rider, r.mount),
        Ok(RidePhase::Seated)
    );
    r.h.step(idle());
    assert_eq!(
        request_dismount(&mut r.h.world, rider, None),
        Err(DismountRefusal::NoSpace)
    );
    assert_eq!(phase(&r.h, rider), Some(RidePhase::Seated));
    assert!(r.h.world.get::<RiderSeat>(rider).is_some());
}

fn thrown_off(despawn: bool) {
    let mut r = ride(0, true, &floor());
    mount_by_use(&mut r);
    let (rider, mount) = (r.rider, r.mount);
    if despawn {
        r.h.world.despawn(mount).unwrap();
    } else {
        r.h.world
            .insert(
                mount,
                DamageTaker {
                    state: LifeState::Dead,
                    ..DamageTaker::default()
                },
            )
            .unwrap();
    }
    let mut off = None;
    for _ in 0..120 {
        r.h.step(idle());
        for e in r.h.world.read_events::<Dismounted>() {
            off.get_or_insert(e);
        }
        if r.h.world.get::<Riding>(rider).is_none() {
            break;
        }
    }
    let off = off.expect("thrown off");
    assert!(off.thrown);
    assert!(r.h.world.get::<Riding>(rider).is_none());
    assert!(r.h.world.get::<Collider>(rider).is_some());
    // Beside where the mount was, on the first exit that had room (the left).
    assert!(
        (off.at.0.x - (MOUNT_AT[0] - 1.1)).abs() < 0.05,
        "{:?}",
        off.at
    );
    for _ in 0..60 {
        r.h.step(idle());
    }
    assert!(r
        .h
        .world
        .get::<CharacterMovement>(rider)
        .is_some_and(|m| m.grounded));
}

#[test]
fn despawning_the_mount_throws_the_rider_off() {
    thrown_off(true);
}

#[test]
fn a_dead_mount_throws_the_rider_off() {
    thrown_off(false);
}

#[test]
fn a_saved_game_with_a_seated_rider_loads_seated() {
    let mut r = ride(0, true, &floor());
    let (rider, mount) = (r.rider, r.mount);
    let mount_guid = persist(&mut r.h.world, mount).unwrap();
    persist(&mut r.h.world, rider).unwrap();
    mount_by_use(&mut r);
    let header = SaveHeader {
        game_version: "test".into(),
        timestamp_unix_secs: 0,
        playtime_secs: 0.0,
        kind: SaveKind::Manual,
    };
    let game = capture_save(&r.h.world, &[], header.clone()).unwrap();
    let saved = game
        .global
        .pawns
        .iter()
        .find(|p| p.riding.is_some())
        .expect("the rider is saved riding");
    assert_eq!(saved.riding.unwrap().mount, mount_guid);
    assert_eq!(saved.riding.unwrap().seat, 0);
    // Through the file format and back.
    let bytes = SaveCodec::default().encode(&game).unwrap();
    let game = SaveCodec::default().decode(&bytes).unwrap();
    // Get off and walk away, then load.
    request_dismount(&mut r.h.world, rider, Some(1)).unwrap();
    for _ in 0..90 {
        r.h.step(idle());
    }
    assert!(r.h.world.get::<Riding>(rider).is_none());
    restore_save(&mut r.h.world, &game, &[]).unwrap();
    assert_eq!(phase(&r.h, rider), Some(RidePhase::Seated));
    assert!(r.h.world.get::<Collider>(rider).is_none());
    for _ in 0..5 {
        r.h.step(idle());
    }
    assert_eq!(phase(&r.h, rider), Some(RidePhase::Seated));
    assert!(r.h.world.get::<RiderSeat>(rider).is_some());
    assert!(
        pos(&r.h, rider)
            .relative_to(seat_now(&r.h, rider, mount))
            .length()
            < 1e-3
    );
    assert_eq!(
        r.h.world.get::<CharacterMovement>(rider).unwrap().mode,
        MovementMode::External
    );
    // And a save of the world standing loads the rider standing again.
    request_dismount(&mut r.h.world, rider, Some(0)).unwrap();
    for _ in 0..90 {
        r.h.step(idle());
    }
    let standing = capture_save(&r.h.world, &[], header).unwrap();
    assert!(standing.global.pawns.iter().all(|p| p.riding.is_none()));
    restore_save(&mut r.h.world, &game, &[]).unwrap();
    assert_eq!(phase(&r.h, rider), Some(RidePhase::Seated));
    restore_save(&mut r.h.world, &standing, &[]).unwrap();
    assert!(r.h.world.get::<Riding>(rider).is_none());
    assert!(r.h.world.get::<Collider>(rider).is_some());
}

/// A mount, a circle and a dismount; the trace of both entities.
fn traced(workers: usize) -> u64 {
    let mut r = ride(workers, true, &floor());
    mount_by_use(&mut r);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |p: WorldPos| {
        for v in [p.0.x, p.0.y, p.0.z] {
            for b in v.to_bits().to_le_bytes() {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    };
    for t in 0..240u32 {
        let yaw = t as f32 * (std::f32::consts::TAU / 480.0);
        r.h.step(MoveIntent::forward_at(yaw));
        eat(pos(&r.h, r.rider));
        eat(pos(&r.h, r.mount));
    }
    request_dismount(&mut r.h.world, r.rider, Some(1)).unwrap();
    for _ in 0..90 {
        r.h.step(idle());
        eat(pos(&r.h, r.rider));
    }
    hash
}

#[test]
fn riding_repeats_across_worker_counts() {
    assert_eq!(traced(0), traced(4));
}

/// The mount's seat where the pelvis is, on its own frame and not on its skeleton, with a door on
/// either side (GAME-15). Its montages climb in at a door from 1 m out.
fn on_its_frame(r: &mut Ride) {
    let seat = |x: f32, exit| MountSeat {
        exit: Some(exit),
        ..MountSeat::on_entity(euc_math::Transform {
            translation: Vec3::new(x, 0.9, 0.0),
            ..euc_math::Transform::IDENTITY
        })
    };
    let montages = mountable(true);
    let exits = vec![Vec3::new(-1.1, 0.0, 0.0), Vec3::new(1.1, 0.0, 0.0)];
    let mount = Mountable {
        max_speed_mps: Some(2.0),
        mount_montage: montages.mount_montage,
        dismount_montage: montages.dismount_montage,
        ..Mountable::new(vec![seat(-0.1, 0), seat(0.1, 1)], exits)
    };
    r.h.world.insert(r.mount, mount).unwrap();
}

/// GAME-15: a montage climbs in by the door it stands at, and out by it again. To a seat on the
/// other side the rider eases.
#[test]
fn a_seat_on_the_entity_is_climbed_onto_at_its_own_door() {
    let mut r = ride(0, true, &floor());
    on_its_frame(&mut r);
    mount_by_use(&mut r);
    let riding = r.h.world.get::<Riding>(r.rider).unwrap();
    assert_eq!(riding.seat, 1, "the door on its side");
    let seat = pos(&r.h, r.mount).offset(Vec3::new(0.1, 0.9, 0.0));
    let off = pos(&r.h, r.rider).relative_to(seat).length();
    assert!(off < 1e-3, "{off} m off");
    let out = dismount_at(&mut r, 1);
    assert!(
        out.relative_to(wp(1.1, 0.0, 0.0)).length() < 0.05,
        "{out:?}"
    );

    let sat = start_mount_on(&mut r.h.world, r.rider, r.mount, 0);
    assert_eq!(sat, Ok(RidePhase::Seated), "no montage through the mount");
}

/// GAME-15: with the seat's own door blocked one leaves by the other, without the montage that
/// climbs out at the first.
#[test]
fn past_a_blocked_door_there_is_no_montage() {
    let mut r = ride(0, true, &floor());
    on_its_frame(&mut r);
    mount_by_use(&mut r);
    let wall = r.h.world.spawn();
    let at = WorldTransform::at(pos(&r.h, r.mount).offset(Vec3::new(1.4, 1.0, 0.0)));
    r.h.world.insert(wall, at).unwrap();
    let shape = euc_physics::ShapeRef::cuboid(Vec3::new(0.3, 1.0, 2.0));
    r.h.world.insert(wall, Collider::new(shape)).unwrap();
    r.h.step(idle());
    request_dismount(&mut r.h.world, r.rider, None).unwrap();
    assert_eq!(phase(&r.h, r.rider), None, "out at once");
    let out = pos(&r.h, r.rider).relative_to(pos(&r.h, r.mount));
    assert!(out.x < -0.9, "{out:?}");
}

/// GAME-15: a mount that goes off while its rider climbs leaves it behind.
#[test]
fn a_mount_that_sets_off_ends_the_climb() {
    let mut r = ride(0, true, &floor());
    on_its_frame(&mut r);
    request_use(&mut r.h.world, r.rider, r.mount);
    for _ in 0..10 {
        r.h.step(idle());
    }
    assert_eq!(phase(&r.h, r.rider), Some(RidePhase::Mounting));
    let gone_off = r.h.world.get_mut::<CharacterMovement>(r.mount).unwrap();
    gone_off.velocity = Vec3::new(0.0, 0.0, -8.0);
    let mut outcomes = Vec::new();
    for _ in 0..10 {
        r.h.step(idle());
        let used = r.h.world.read_events::<Interacted>();
        outcomes.extend(used.into_iter().map(|i| i.outcome));
    }
    assert_eq!(phase(&r.h, r.rider), None);
    assert_eq!(outcomes, [InteractOutcome::Refused]);
    assert!(r.h.world.get::<Collider>(r.rider).is_some());
    assert!(!rider_in_mount(&r.h, r.rider, r.mount));
}

/// GAME-15: whoever is still climbing onto a bike that falls is off it too.
#[cfg(feature = "vehicles")]
#[test]
fn a_rider_who_climbs_on_is_thrown_off_too() {
    let mut r = ride(0, true, &floor());
    r.h.world
        .insert_resource(euc_vehicles::VehicleModels::default());
    on_its_frame(&mut r);
    request_use(&mut r.h.world, r.rider, r.mount);
    for _ in 0..10 {
        r.h.step(idle());
    }
    assert_eq!(phase(&r.h, r.rider), Some(RidePhase::Mounting));
    let velocity = Vec3::new(0.0, 0.0, -8.0);
    let vehicle = r.mount;
    let fell = euc_vehicles::VehicleEvent::RiderEjected { vehicle, velocity };
    r.h.world.send_event(fell);
    let mut off = Vec::new();
    for _ in 0..5 {
        r.h.step(idle());
        off.extend(r.h.world.read_events::<Dismounted>());
    }
    assert_eq!(phase(&r.h, r.rider), None);
    assert_eq!(off.len(), 1);
    assert!(off[0].thrown);
}
