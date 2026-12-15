//! NETC-20: on the server, a predicted pawn's body, its hit zones and the rewind slot a tick
//! records hold the pose that tick's pawn step gave the pawn. The scenes are NETC-06's hit
//! registration pair (a shooter stands still and its target strafes from side to side and turns,
//! each with a head, a hit-zone child of the pawn) and two seated bots walking into each other.
//!
//! - The rewound capsule and head in slot N, and the pawn's transform after `physics.sync_out`,
//!   are at the pawn's step pose for N on every tick.
//! - A live query in the step sees the world as the last physics step left it: tick N-1.
//! - Two pawns walking into each other move the same whichever was spawned first.
//! - The server's schedule: movement, the rigs, netcode's step, the collider-posing marker, the
//!   posing systems, sync in, the step, netcode's after list, sync out.

mod common;

use common::*;
use euc_ecs::{Entity, Resource, SystemDesc, World};
use euc_gameplay::{
    spawn_player, BotsPlugin, ControllerInput, ControllerKind, HitZoneCollider, MoveIntent,
    MovementParams, PlayerController, PlayerId, BOT_CONTROLLERS,
};
use euc_gameplay_net::hitreg::{hitreg, HEAD_Y};
use euc_gameplay_net::{
    make_networked, seat_bot, BotSeatsPlugin, NetPawn, BOT_FRAMES, PUBLISH_RIGS,
};
use euc_kernel::TickTime;
use euc_math::{DVec3, Quat, Vec2, Vec3, WorldPos};
use euc_netcode::{SERVER_AFTER, SERVER_BEFORE};
use euc_physics::{
    Collider, PhysicsWorld, QueryFilter, Ray, WorldTransform, POSE_COLLIDERS, STEP, SYNC_IN,
    SYNC_OUT, TRANSFORM_ACCESS,
};
use euc_replication::ReplicationRegistry;

/// How far a recorded pose may be from the step's, in metres. Physics keeps poses in f32 about
/// its local origin and the mirror keeps feet in f32, so a pose a few metres from the origin
/// round-trips to within a few micrometres. 0.1 mm leaves room for a pawn 500 m out.
const POSE_TOLERANCE_M: f64 = 1e-4;
/// How far a recorded rotation may be from the step's, in radians: a quaternion re-normalised
/// in f32.
const ROTATION_TOLERANCE_RAD: f32 = 1e-4;

/// Ticks to watch after the script starts: a strafe leg is 30 ticks, so this covers several
/// turns.
const WATCHED: u64 = 240;

fn angle_between(a: Quat, b: Quat) -> f32 {
    let d = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w)
        .abs()
        .min(1.0);
    2.0 * d.acos()
}

/// A pawn's pose as the step left it, from its mirror: feet and yaw.
fn step_pose(m: &NetPawn) -> (WorldPos, Quat) {
    (m.feet(), m.rotation())
}

/// Where a collider with `local` offset sits on a pawn at `pose`.
fn on_pawn(pose: (WorldPos, Quat), local: Vec3) -> (WorldPos, Quat) {
    (pose.0.offset(pose.1.rotate(local)), pose.1)
}

fn miss(a: (WorldPos, Quat), b: (WorldPos, Quat)) -> (f64, f32) {
    (
        a.0.relative_to(b.0).length() as f64,
        angle_between(a.1, b.1),
    )
}

fn within(m: (f64, f32)) -> bool {
    m.0 <= POSE_TOLERANCE_M && m.1 <= ROTATION_TOLERANCE_RAD
}

/// Which of the step poses (newest first) a recorded pose matches: 0 for this tick's, 1 for the
/// one before, and so on; `None` for none of them.
fn lag(rec: (WorldPos, Quat), steps: &[(WorldPos, Quat)], local: Vec3) -> Option<usize> {
    steps
        .iter()
        .position(|&s| within(miss(rec, on_pawn(s, local))))
}

#[derive(Default, Debug)]
struct Tally {
    ticks: u64,
    /// Ticks whose recorded pose matched the step pose `k` ticks back, by `k` (0 is right).
    by_lag: [u64; 4],
    unmatched: u64,
    worst: (f64, f32),
}

impl Tally {
    fn add(&mut self, rec: (WorldPos, Quat), steps: &[(WorldPos, Quat)], local: Vec3) {
        self.ticks += 1;
        match lag(rec, steps, local) {
            Some(k) => self.by_lag[k] += 1,
            None => self.unmatched += 1,
        }
        let m = miss(rec, on_pawn(steps[0], local));
        self.worst.0 = self.worst.0.max(m.0);
        self.worst.1 = self.worst.1.max(m.1);
    }

    fn right(&self) -> bool {
        self.by_lag[0] == self.ticks
    }
}

#[derive(Default, Debug)]
struct Tallies {
    /// The capsule in rewind slot N.
    slot_capsule: Tally,
    /// The head in rewind slot N.
    slot_head: Tally,
    /// The pawn's transform after `physics.sync_out`.
    transform: Tally,
    /// Ticks on which the target turned.
    turning: u64,
}

fn head_of(world: &mut World, pawn: Entity) -> Option<Entity> {
    world
        .query::<(Entity, &HitZoneCollider)>()
        .iter(world)
        .find(|(_, z)| z.owner == pawn)
        .map(|(e, _)| e)
}

/// Watches the target (pawn 1) on the server for `WATCHED` ticks of its script.
fn watch() -> Tallies {
    let mut scene = hitreg(2, CLEAN);
    scene.connect_and_own();
    let target = scene.pawns[1];
    let mut steps: Vec<(WorldPos, Quat)> = Vec::new();
    let mut last_slot = None;
    let mut out = Tallies::default();
    for _ in 0..WATCHED {
        scene.frame();
        let mut w = scene
            .server_world
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(m) = w.get::<NetPawn>(target).copied() else {
            continue;
        };
        steps.insert(0, step_pose(&m));
        steps.truncate(4);
        let Some(head) = head_of(&mut w, target) else {
            continue;
        };
        let capsule_local = w
            .get::<Collider>(target)
            .map(|c| c.local.translation)
            .expect("a pawn has a capsule");
        let Some(at) = w.get::<WorldTransform>(target).copied() else {
            continue;
        };
        let physics = w.resource::<PhysicsWorld>().expect("physics");
        let rewind = physics.rewind().expect("a rewind buffer on the server");
        let slot = rewind.newest_tick();
        // One server tick a frame: a frame that stepped no tick has nothing new to check.
        if last_slot == Some(slot) || steps.len() < 4 {
            last_slot = Some(slot);
            continue;
        }
        last_slot = Some(slot);
        let collider = |e| {
            physics
                .body_of(e)
                .and_then(|b| physics.colliders_of(b).first().copied())
        };
        let (Some(cap), Some(hz)) = (collider(target), collider(head)) else {
            continue;
        };
        let at_slot = |c| rewind.pose_at(c, TickTime::new(slot, 0.0));
        let (Some(cap_pose), Some(head_pose)) = (at_slot(cap), at_slot(hz)) else {
            continue;
        };
        if angle_between(steps[0].1, steps[1].1) > ROTATION_TOLERANCE_RAD {
            out.turning += 1;
        }
        out.slot_capsule.add(cap_pose, &steps, capsule_local);
        out.slot_head
            .add(head_pose, &steps, Vec3::new(0.0, HEAD_Y, 0.0));
        out.transform
            .add((at.position, at.rotation), &steps, Vec3::ZERO);
    }
    out
}

/// The rewound capsule and head in slot N, and the pawn's transform after `sync_out`, are at
/// the pawn's step pose for tick N on every tick, turning or not.
#[test]
fn a_server_pawn_and_its_head_are_recorded_at_the_steps_pose() {
    let t = watch();
    eprintln!("{t:#?}");
    assert!(t.slot_capsule.ticks >= WATCHED / 2, "{t:#?}");
    assert!(t.turning >= 20, "the target must turn: {t:#?}");
    assert!(
        t.slot_capsule.right(),
        "capsule in slot N: {:?}",
        t.slot_capsule
    );
    assert!(t.slot_head.right(), "head in slot N: {:?}", t.slot_head);
    assert!(
        t.transform.right(),
        "transform after sync_out: {:?}",
        t.transform
    );
}

/// What the probe in the step saw: rays at the leading edge of where the target was at N-1 and
/// where it is at N.
#[derive(Default)]
struct Probe {
    target: Option<Entity>,
    /// The step pose before this tick's step, from the mirror after the last one.
    last: Option<WorldPos>,
    ticks: u32,
    hit_last: u32,
    hit_now: u32,
}

impl Resource for Probe {}

/// `test.probe`, after netcode's step and before colliders are posed: the live query as the
/// step saw it. A ray across the target's path, through its leading edge at N-1 (half a tick's
/// motion inside it), hits it; one through its leading edge at N misses.
fn probe(world: &mut World) {
    let Some(target) = world.resource::<Probe>().and_then(|p| p.target) else {
        return;
    };
    let Some(now) = world.get::<NetPawn>(target).map(NetPawn::feet) else {
        return;
    };
    let last = world
        .resource_mut::<Probe>()
        .and_then(|p| p.last.replace(now));
    let Some(last) = last else { return };
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return;
    };
    let query = physics.query();
    let Some(info) = physics
        .body_of(target)
        .and_then(|b| physics.colliders_of(b).first().copied())
        .and_then(|c| query.collider_info(c))
    else {
        return;
    };
    let radius = f64::from(info.max.relative_to(info.min).x) * 0.5;
    let mut d = now.relative_to(last);
    d.y = 0.0;
    let moved = f64::from(d.length());
    if moved < 0.02 {
        return;
    }
    let dir = d * (1.0 / d.length());
    let across = Vec3::UP.cross(dir);
    let edge = |feet: WorldPos| {
        feet.offset(Vec3::new(0.0, 1.0, 0.0))
            .offset(dir * (radius - moved * 0.5) as f32)
    };
    let hits = |at: WorldPos| {
        query
            .raycast(
                &Ray::new(at.offset(across * -1.0), across, 2.0),
                &QueryFilter::default(),
            )
            .is_some_and(|h| h.entity == Some(target))
    };
    let (a, b) = (hits(edge(last)), hits(edge(now)));
    if let Some(p) = world.resource_mut::<Probe>() {
        p.ticks += 1;
        p.hit_last += u32::from(a);
        p.hit_now += u32::from(b);
    }
}

/// In the step, a live trace sees the other pawns where the last physics step left them, which
/// is where rewind slot N-1 holds them: a ray through the strafing target's leading edge at
/// N-1 hits it, and one through its leading edge at N misses.
#[test]
fn a_live_trace_in_the_step_sees_the_last_steps_world() {
    let mut scene = hitreg(2, CLEAN);
    scene.connect_and_own();
    {
        let mut w = scene.server_world.lock().unwrap();
        w.insert_resource(Probe {
            target: Some(scene.pawns[1]),
            ..Probe::default()
        });
        w.add_system_between(
            SERVER_BEFORE,
            POSE_COLLIDERS,
            SystemDesc {
                name: "test.probe",
                reads: &[TRANSFORM_ACCESS],
                writes: &[],
            },
            probe,
        );
    }
    scene.frames(WATCHED);
    let w = scene.server_world.lock().unwrap();
    let p = w.resource::<Probe>().unwrap();
    eprintln!(
        "ticks {}, hit at N-1 {}, hit at N {}",
        p.ticks, p.hit_last, p.hit_now
    );
    assert!(p.ticks >= WATCHED as u32 / 2, "{}", p.ticks);
    assert_eq!(p.hit_last, p.ticks, "the step saw an older world");
    assert_eq!(p.hit_now, 0, "the step saw this tick's pose");
}

/// The bots of [`walkers`]: walking east from x = -14 and west from x = -10 on z = 10.
const WALKERS: [(f64, f32); 2] = [
    (-14.0, euc_gameplay::harness::FACE_PLUS_X),
    (
        -10.0,
        euc_gameplay::harness::FACE_PLUS_X + std::f32::consts::PI,
    ),
];

/// The bots' pawns, by walker.
#[derive(Default)]
struct Walkers(Vec<(usize, Entity)>);

impl Resource for Walkers {}

fn walkers(world: &mut World, reg: &ReplicationRegistry, order: [usize; 2]) {
    BotsPlugin.install(world);
    let class = reg.class("pawn").unwrap();
    let mut out = Walkers::default();
    for k in order {
        let (x, yaw) = WALKERS[k];
        let (_, pawn) = spawn_player(
            world,
            PlayerId(300 + k as u64),
            ControllerKind::Bot,
            MovementParams::default(),
            WorldPos(DVec3::new(x, 0.0, 10.0)),
            yaw,
        )
        .unwrap();
        make_networked(world, pawn, class).unwrap();
        seat_bot(world, pawn).expect("a free seat");
        out.0.push((k, pawn));
    }
    world.insert_resource(out);
}

/// `test.walk`: each bot walks forward, facing the way it was placed.
fn walk(world: &mut World) {
    let bots: Vec<(Entity, Entity)> = world
        .query::<(Entity, &PlayerController)>()
        .iter(world)
        .filter_map(|(c, pc)| Some((c, pc.pawn?)))
        .collect();
    let walkers = world
        .resource::<Walkers>()
        .map(|w| w.0.clone())
        .unwrap_or_default();
    for (c, pawn) in bots {
        let Some(&(k, _)) = walkers.iter().find(|(_, p)| *p == pawn) else {
            continue;
        };
        let intent = MoveIntent {
            move_axis: Vec2::new(0.0, 1.0),
            look_yaw: WALKERS[k].1,
            ..MoveIntent::default()
        };
        let _ = world.insert(c, ControllerInput(intent));
    }
}

/// Each walker's feet after each server tick, spawned in `order`.
fn walk_into_each_other(order: [usize; 2]) -> Vec<[WorldPos; 2]> {
    let server: fn(&mut World, &ReplicationRegistry, &[Entity]) = if order == [0, 1] {
        |w, r, _| walkers(w, r, [0, 1])
    } else {
        |w, r, _| walkers(w, r, [1, 0])
    };
    let mut scene = Scene::with(
        0,
        CLEAN,
        false,
        Setup {
            server,
            ..Setup::pawn()
        },
    );
    {
        let mut w = scene.server_world.lock().unwrap();
        BotSeatsPlugin::default().install(&mut w).unwrap();
        w.add_system_between(
            BOT_CONTROLLERS,
            BOT_FRAMES,
            SystemDesc {
                name: "test.walk",
                reads: &[],
                writes: &[euc_gameplay::GAMEPLAY_ACCESS],
            },
            walk,
        );
        // The walk follows the pawns' moves, before the bots' frames (ECS-12e).
        w.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[euc_gameplay_net::PUBLISH_RIGS, "test.walk"],
        );
    }
    let mut out = Vec::new();
    for _ in 0..120 {
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        let walkers = w.resource::<Walkers>().unwrap().0.clone();
        let mut feet = [WorldPos::default(); 2];
        for (k, pawn) in walkers {
            feet[k] = w.get::<NetPawn>(pawn).unwrap().feet();
        }
        out.push(feet);
    }
    out
}

/// Two pawns walking into each other end in the same poses on every tick whichever was spawned
/// (and so stepped) first: each sweeps against the other's body as the last physics step left
/// it.
#[test]
fn pawns_walking_into_each_other_move_the_same_in_either_order() {
    let a = walk_into_each_other([0, 1]);
    let b = walk_into_each_other([1, 0]);
    // They met: the gap closed to two radii and stayed there.
    let gap = |f: &[WorldPos; 2]| f[1].relative_to(f[0]).length();
    let closest = a.iter().map(gap).fold(f32::MAX, f32::min);
    assert!(closest < 0.8, "they never met: {closest}");
    for (t, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(x, y, "tick {t}");
    }
}

/// The server's order, pinned (NETC-20): movement, the rigs, netcode's pawn and weapon step,
/// the collider-posing marker, the posing systems, sync in, the step, netcode's after list,
/// sync out. On a client, movement and the pawns it follows come before the marker.
#[test]
fn the_server_steps_pawns_before_colliders_are_posed() {
    let mut scene = hitreg(2, CLEAN);
    scene.frames(3);
    let order =
        |w: &World| -> Vec<&'static str> { w.last_plan().iter().flatten().copied().collect() };
    let w = scene.server_world.lock().unwrap();
    let s = order(&w);
    let at = |o: &[&str], name: &str| {
        o.iter()
            .position(|n| *n == name)
            .unwrap_or_else(|| panic!("{name} not in {o:?}"))
    };
    let chain = [
        euc_gameplay::MOVEMENT,
        PUBLISH_RIGS,
        SERVER_BEFORE,
        POSE_COLLIDERS,
        euc_gameplay::HIT_ZONES,
        SYNC_IN,
        STEP,
        SERVER_AFTER,
        SYNC_OUT,
    ];
    for pair in chain.windows(2) {
        assert!(at(&s, pair[0]) < at(&s, pair[1]), "{pair:?}: {s:?}");
    }
    assert!(at(&s, POSE_COLLIDERS) < at(&s, "test.heads"), "{s:?}");
    assert!(at(&s, "test.heads") < at(&s, SYNC_IN), "{s:?}");
    drop(w);
    let w = scene.clients[0].world.lock().unwrap();
    let c = order(&w);
    for first in [
        euc_gameplay::MOVEMENT,
        euc_gameplay_net::FOLLOW_PAWNS,
        euc_gameplay_net::FOLLOW_SIGHT_BLOCKERS,
    ] {
        assert!(at(&c, first) < at(&c, POSE_COLLIDERS), "{first}: {c:?}");
    }
    for posing in [euc_gameplay::HIT_ZONES, "test.heads"] {
        assert!(at(&c, POSE_COLLIDERS) < at(&c, posing), "{posing}: {c:?}");
        assert!(at(&c, posing) < at(&c, SYNC_IN), "{posing}: {c:?}");
    }
}
