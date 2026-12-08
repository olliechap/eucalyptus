//! NETC-06: the lag compensator over a real physics world. The server's kernel ticks start at
//! 1000 while physics counts its own steps from 0, so every view goes through the mapping from
//! server ticks to physics ticks. A target strafes along x at 0.5 m a tick: after server tick `T`
//! it is at x = 0.5 (T − 1000).

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{LagCompensationConfig, LagCompensator, NetcodeError, ViewCheck, ViewMeasure};
use euc_physics::*;
use euc_transport::ConnectionId;
use euc_verify_harness::bench::{record, sample_count};

const START: u64 = 1000;
const SHOOTER: ConnectionId = ConnectionId(7);

/// A 300 ms round trip: a measured ceiling of 26 ticks, past the 21-tick window (350 ms).
const FAR: ViewMeasure = ViewMeasure {
    srtt_ms: 300.0,
    rttvar_ms: 0.0,
    arrival_lead_ticks: Some(1.0),
    buffer_target_ticks: 1.0,
};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn hitbox(world: &mut PhysicsWorld, kind: BodyKind, at: WorldPos, half: Vec3) -> BodyHandle {
    let body = world.create_body(&BodyDesc::new(kind, at)).unwrap();
    world
        .attach_collider(
            body,
            &ColliderDesc {
                hit_relevant: true,
                ..ColliderDesc::new(ShapeRef::cuboid(half))
            },
        )
        .unwrap();
    body
}

/// The target's x after server tick `tick`.
fn target_x(tick: f64) -> f64 {
    0.5 * (tick - START as f64)
}

/// A server: physics with a 32-tick window and the strafing target.
struct Server {
    jobs: JobSystem,
    physics: PhysicsWorld,
    target: BodyHandle,
    /// The tick whose systems run next.
    tick: u64,
}

impl Server {
    fn new() -> Self {
        let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            rewind_ticks: 32,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let target = hitbox(
            &mut physics,
            BodyKind::Kinematic,
            wp(0.0, 0.0, 0.0),
            Vec3::new(0.25, 1.0, 0.25),
        );
        Self {
            jobs: JobSystem::new(0),
            physics,
            target,
            tick: START + 1,
        }
    }

    /// The physics step closing the current tick.
    fn step(&mut self) {
        self.physics
            .set_kinematic_target(
                self.target,
                wp(target_x(self.tick as f64), 0.0, 0.0),
                Quat::IDENTITY,
            )
            .unwrap();
        self.physics.step(&self.jobs, 1.0 / 60.0);
        self.tick += 1;
    }
}

/// A shot along −z at `x`, from in front of everything.
fn shot_at(x: f64) -> Ray {
    Ray::new(wp(x, 0.0, 10.0), Vec3::new(0.0, 0.0, -1.0), 30.0)
}

fn hits(query: &SceneQuery, x: f64) -> Option<BodyHandle> {
    query
        .raycast(&shot_at(x), &QueryFilter::default())
        .map(|h| h.body)
}

/// Runs the server to `until` with the shooter's input claiming `lag` ticks every tick.
fn warm(server: &mut Server, lc: &mut LagCompensator, until: u64, lag: f64) {
    while server.tick < until {
        let tick = server.tick;
        lc.observe(
            SHOOTER,
            tick,
            Some(TickTime::from_ticks_f64(tick as f64 - lag)),
            &FAR,
            false,
        );
        server.step();
    }
}

#[test]
fn a_strafing_target_is_hit_where_the_shooter_saw_it() {
    let mut server = Server::new();
    let mut lc = LagCompensator::new(LagCompensationConfig::default());
    warm(&mut server, &mut lc, START + 40, 6.25);
    let tick = server.tick;
    let claimed = TickTime::from_ticks_f64(tick as f64 - 6.25);
    let shot = lc.observe(SHOOTER, tick, Some(claimed), &FAR, false);
    assert_eq!(shot.check, ViewCheck::Accepted);
    let view = lc.view_at(&server.physics, tick, shot.view).unwrap();
    // Where the shooter saw it, 6.25 ticks (3.1 m) behind where it is now.
    let seen = target_x(tick as f64 - 6.25);
    let now = target_x(tick as f64 - 1.0);
    assert!(now - seen > 2.5);
    assert_eq!(hits(&view, seen), Some(server.target));
    assert_eq!(hits(&view, now), None);
    let live = server.physics.query();
    assert_eq!(hits(&live, seen), None, "the live world has moved on");
    assert_eq!(hits(&live, now), Some(server.target));
    // The view is between two recorded ticks: an edge a quarter tick on either side.
    let edge = seen + 0.25;
    assert_eq!(hits(&view, edge - 0.06), Some(server.target));
    assert_eq!(hits(&view, edge + 0.06), None);
    assert_eq!(lc.stats().views, 1);
    assert_eq!(lc.stats().clamped, 0);
}

/// NETC-07: a view time between ticks (1/16-tick view lags) stays where it is inside the band
/// and under the ceiling, and is clamped like any other outside them.
#[test]
fn a_view_time_between_ticks_is_kept_inside_the_band_and_ceiling() {
    let mut server = Server::new();
    let mut lc = LagCompensator::new(LagCompensationConfig::default());
    warm(&mut server, &mut lc, START + 40, 6.0);
    let tick = server.tick;
    // 6 15/16 ticks: inside the band (6 ± 1), kept to the sixteenth.
    let lag = 6.0 + 15.0 / 16.0;
    let shot = lc.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - lag)),
        &FAR,
        false,
    );
    assert_eq!(shot.check, ViewCheck::Accepted);
    assert!((shot.view.as_ticks_f64() - (tick as f64 - lag)).abs() < 1e-3);
    assert!(shot.view.fraction > 0.0, "between ticks: {:?}", shot.view);
    let view = lc.view_at(&server.physics, tick, shot.view).unwrap();
    assert_eq!(
        hits(&view, target_x(tick as f64 - lag)),
        Some(server.target)
    );
    // 7 9/16 ticks: past the band (which the last sample widened a little), clamped into it.
    let shot = lc.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - 7.5625)),
        &FAR,
        false,
    );
    assert!(matches!(shot.check, ViewCheck::Clamped { .. }), "{shot:?}");
    let kept = tick as f64 - shot.view.as_ticks_f64();
    assert!(kept > 7.0 && kept < 7.5, "{shot:?}");
    // Past the measured ceiling (a 30 ms link: about 13 ticks) on a fresh connection, before
    // the band: clamped to the ceiling, never past it.
    let near = ViewMeasure {
        srtt_ms: 30.0,
        ..FAR
    };
    let mut fresh = LagCompensator::new(LagCompensationConfig::default());
    let ceiling = fresh.ceiling_ticks(&near);
    let shot = fresh.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - ceiling - 2.5)),
        &near,
        false,
    );
    assert!(matches!(shot.check, ViewCheck::Clamped { .. }), "{shot:?}");
    assert!(
        tick as f64 - shot.view.as_ticks_f64() <= ceiling + 1e-3,
        "{shot:?} {ceiling}"
    );
}

#[test]
fn a_backtracked_view_is_clamped_to_the_band() {
    let mut server = Server::new();
    let mut lc = LagCompensator::new(LagCompensationConfig::default());
    warm(&mut server, &mut lc, START + 40, 6.0);
    let tick = server.tick;
    // A cheat claims 14 ticks to reach where the target was: clamped to 6 + 1 (the slack).
    let shot = lc.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - 14.0)),
        &FAR,
        false,
    );
    assert!(matches!(shot.check, ViewCheck::Clamped { .. }));
    let view = lc.view_at(&server.physics, tick, shot.view).unwrap();
    assert_eq!(hits(&view, target_x(tick as f64 - 14.0)), None);
    assert_eq!(
        hits(&view, target_x(tick as f64 - 7.0)),
        Some(server.target)
    );
    assert_eq!(lc.stats().clamped, 1);
}

#[test]
fn a_view_past_the_window_rewinds_to_its_oldest_tick() {
    let mut server = Server::new();
    let mut lc = LagCompensator::new(LagCompensationConfig::default());
    // 350 ms is 21 ticks at 60 Hz; 22 is past it before the band has warmed up.
    let tick = server.tick + 26;
    warm(&mut server, &mut lc, tick, 6.0);
    let mut fresh = LagCompensator::new(LagCompensationConfig::default());
    let shot = fresh.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - 22.0)),
        &FAR,
        false,
    );
    // It rewinds to the window's oldest tick: the shooter must lead the target.
    assert_eq!(shot.check, ViewCheck::TooOld);
    assert_eq!(shot.view, TickTime::new(tick - 21, 0.0));
    let view = fresh.view_at(&server.physics, tick, shot.view).unwrap();
    assert_eq!(
        hits(&view, target_x((tick - 21) as f64)),
        Some(server.target)
    );
    assert_eq!(hits(&view, target_x((tick - 22) as f64)), None);
    // Physics' own window (32 ticks) bounds a direct request too, and so does the present.
    warm(&mut server, &mut lc, START + 60, 6.0);
    let tick = server.tick;
    let old = TickTime::from_ticks_f64(tick as f64 - 40.0);
    assert!(matches!(
        lc.view_at(&server.physics, tick, old),
        Err(NetcodeError::OutsideRewindWindow { .. })
    ));
    let future = TickTime::from_ticks_f64(tick as f64 - 0.5);
    assert!(matches!(
        lc.view_at(&server.physics, tick, future),
        Err(NetcodeError::OutsideRewindWindow { .. })
    ));
    assert_eq!(lc.stats().view_failures, 2);
    // A world with no rewind history is refused.
    let flat = PhysicsWorld::new(PhysicsWorldDesc {
        rewind_ticks: 0,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    assert_eq!(
        lc.view_at(&flat, tick, TickTime::new(tick - 3, 0.0))
            .unwrap_err(),
        NetcodeError::NoRewind
    );
}

#[test]
fn destroyed_cover_still_blocks_a_shot_from_before() {
    let mut server = Server::new();
    // A wall in front of the target's whole path, destroyed at the end of tick START + 30.
    let wall = hitbox(
        &mut server.physics,
        BodyKind::Static,
        wp(0.0, 0.0, 2.0),
        Vec3::new(40.0, 2.0, 0.1),
    );
    let mut lc = LagCompensator::new(LagCompensationConfig::default());
    warm(&mut server, &mut lc, START + 31, 6.0);
    server.physics.destroy_body(wall).unwrap();
    warm(&mut server, &mut lc, START + 34, 6.0);
    let tick = server.tick;
    let shot = lc.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - 6.0)),
        &FAR,
        false,
    );
    // The shooter saw tick START + 28, when the wall stood.
    assert_eq!(shot.view, TickTime::new(START + 28, 0.0));
    let view = lc.view_at(&server.physics, tick, shot.view).unwrap();
    let seen = target_x(shot.view.as_ticks_f64());
    assert_eq!(hits(&view, seen), Some(wall), "the cover the shooter saw");
    // In the live world the wall is gone and nothing stands where the target was seen.
    let live = server.physics.query();
    assert_eq!(hits(&live, seen), None);
    // A shooter who saw the wall fall shoots through where it was.
    let late = lc.view_at(&server.physics, tick, TickTime::new(START + 32, 0.0));
    assert_eq!(
        hits(&late.unwrap(), target_x((START + 32) as f64)),
        Some(server.target)
    );
}

/// NETC-07's cover rule: the eye at (0, 0, -10) looks along +z. A wall (static, not
/// hit-relevant) at z = -5 spans x 2 to 8, so at z = 0 it shadows x 4 to 16. The target stands
/// at x = 0 (in the open) until it steps to x = 10 (behind the wall) after physics tick `hide`;
/// physics records 30 ticks. With `screen`, another hit-relevant mover stands between the eye and
/// the target the whole time.
fn cover_scene(hide: u64, screen: bool) -> (PhysicsWorld, Vec<ColliderHandle>) {
    let jobs = JobSystem::new(0);
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 32,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let wall = physics
        .create_body(&BodyDesc::new(BodyKind::Static, wp(5.0, 0.0, -5.0)))
        .unwrap();
    physics
        .attach_collider(
            wall,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(3.0, 2.0, 0.1))),
        )
        .unwrap();
    let target = hitbox(
        &mut physics,
        BodyKind::Kinematic,
        wp(0.0, 0.0, 0.0),
        Vec3::new(0.25, 1.0, 0.25),
    );
    if screen {
        hitbox(
            &mut physics,
            BodyKind::Kinematic,
            wp(0.0, 0.0, -5.0),
            Vec3::new(1.0, 2.0, 0.25),
        );
    }
    for t in 1..=30u64 {
        let x = if t > hide { 10.0 } else { 0.0 };
        physics
            .set_kinematic_target(target, wp(x, 0.0, 0.0), Quat::IDENTITY)
            .unwrap();
        physics.step(&jobs, 1.0 / 60.0);
    }
    let colliders = physics.colliders_of(target);
    (physics, colliders)
}

fn covering(grace_ms: u32) -> LagCompensator {
    LagCompensator::new(LagCompensationConfig {
        cover_grace_ms: grace_ms,
        ..LagCompensationConfig::default()
    })
}

const EYE: WorldPos = WorldPos(DVec3::new(0.0, 0.0, -10.0));

#[test]
fn a_target_in_cover_longer_than_the_grace_is_refused() {
    // 100 ms at 60 Hz: 6 ticks, the newest and 6 back.
    let mut lag = covering(100);
    assert_eq!(lag.cover_ticks(), 6);
    let (physics, target) = cover_scene(10, false);
    let views = lag.cover_views(&physics).unwrap();
    assert_eq!(views.len(), 7);
    assert!(views.in_cover(&physics, EYE, &target), "hidden 20 ticks");
    // Only a shot older than the grace is looked at: a shooter who saw the target within the
    // grace cannot have shot it after it had been in cover that long.
    assert!(lag.cover_applies(20.0));
    assert!(!lag.cover_applies(6.0));
}

#[test]
fn a_target_that_reached_cover_within_the_grace_is_not_refused() {
    let mut lag = covering(100);
    // Behind the wall for the last 3 ticks only.
    let (physics, target) = cover_scene(27, false);
    let views = lag.cover_views(&physics).unwrap();
    assert!(!views.in_cover(&physics, EYE, &target));
    // The check stops at the first tick the target is seen: one ray a tick until then.
    assert!(views.rays() <= 7, "{} rays", views.rays());
}

/// Hit-relevant cover destroyed since still counts for the ticks it stood: a wall recorded in
/// the rewind buffer and destroyed after the newest step is cover at every view the rule checks,
/// though the live world no longer has it.
#[test]
fn destroyed_cover_counts_for_the_ticks_it_stood() {
    let mut lag = covering(100);
    let (mut physics, target) = cover_scene(1000, false);
    // The target stands at x = 0 in the open; a hit-relevant wall between it and the eye.
    let jobs = JobSystem::new(0);
    let wall = hitbox(
        &mut physics,
        BodyKind::Static,
        wp(0.0, 0.0, -5.0),
        Vec3::new(1.0, 2.0, 0.1),
    );
    for _ in 0..10 {
        physics.step(&jobs, 1.0 / 60.0);
    }
    physics.destroy_body(wall).unwrap();
    let ray = Ray::new(EYE, Vec3::new(0.0, 0.0, 1.0), 20.0);
    assert_eq!(
        physics
            .query()
            .raycast(&ray, &QueryFilter::default())
            .map(|h| h.body),
        target.first().and_then(|c| physics.collider_body(*c)),
        "live: the wall is gone"
    );
    let views = lag.cover_views(&physics).unwrap();
    assert!(
        views.in_cover(&physics, EYE, &target),
        "it stood through the grace"
    );
}

#[test]
fn the_cover_rule_is_off_at_zero_grace_and_movers_are_never_cover() {
    let mut lag = covering(0);
    let (physics, target) = cover_scene(10, false);
    assert!(lag.cover_views(&physics).is_none());
    assert!(!lag.cover_applies(20.0));
    // A pawn between the eye and the target is not cover.
    let mut lag = covering(100);
    let (physics, target_screened) = cover_scene(1000, true);
    let views = lag.cover_views(&physics).unwrap();
    assert!(!views.in_cover(&physics, EYE, &target_screened));
    let _ = target;
}

/// The cover rule's cost for one server tick (NETC-07): 16 clients on full auto, each landing a
/// hit at 60 Hz with a 100 ms grace. A quarter of the targets have been behind the wall for
/// longer than the grace (every view casts, one ray per collider), the rest are in the open (one
/// ray). Each target is a pawn: its body's collider and nine hit zones (head, chest, pelvis, two
/// arms, two thighs, two shins), ten hit-relevant colliders as the cover rule sees them (NETC-18,
/// from NETC-07's review). The views are built once and shared; each (shot, target) pair is
/// checked once. Records the time and the rays a tick.
#[test]
#[ignore = "a benchmark"]
fn bench_cover_rule_16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(0);
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 48,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let wall = physics
        .create_body(&BodyDesc::new(BodyKind::Static, wp(5.0, 0.0, -5.0)))
        .unwrap();
    physics
        .attach_collider(
            wall,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(3.0, 2.0, 0.1))),
        )
        .unwrap();
    // Targets 0 to 3 behind the wall (x 8 to 11), the rest in the open (x -1 to -12).
    let x_of = |i: usize, t: u64| -> f64 {
        let sway = 0.05 * ((t % 20) as f64);
        if i < 4 {
            8.0 + i as f64 + sway
        } else {
            -(i as f64) + sway
        }
    };
    // The hit zones, inside the body's box: (centre, half extents).
    const ZONES: [([f32; 3], [f32; 3]); 9] = [
        ([0.0, 0.8, 0.0], [0.1, 0.12, 0.1]),
        ([0.0, 0.4, 0.0], [0.2, 0.25, 0.12]),
        ([0.0, 0.0, 0.0], [0.18, 0.12, 0.12]),
        ([-0.22, 0.4, 0.0], [0.03, 0.25, 0.05]),
        ([0.22, 0.4, 0.0], [0.03, 0.25, 0.05]),
        ([-0.1, -0.35, 0.0], [0.08, 0.22, 0.08]),
        ([0.1, -0.35, 0.0], [0.08, 0.22, 0.08]),
        ([-0.1, -0.78, 0.0], [0.06, 0.2, 0.06]),
        ([0.1, -0.78, 0.0], [0.06, 0.2, 0.06]),
    ];
    let targets: Vec<BodyHandle> = (0..16)
        .map(|i| {
            let body = hitbox(
                &mut physics,
                BodyKind::Kinematic,
                wp(x_of(i, 0), 0.0, 0.0),
                Vec3::new(0.25, 1.0, 0.25),
            );
            for (at, half) in ZONES {
                physics
                    .attach_collider(
                        body,
                        &ColliderDesc {
                            hit_relevant: true,
                            local: euc_math::Transform {
                                translation: Vec3::new(at[0], at[1], at[2]),
                                ..euc_math::Transform::IDENTITY
                            },
                            ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(
                                half[0], half[1], half[2],
                            )))
                        },
                    )
                    .unwrap();
            }
            body
        })
        .collect();
    let colliders: Vec<Vec<ColliderHandle>> =
        targets.iter().map(|b| physics.colliders_of(*b)).collect();
    let mut lag = covering(100);
    let mut tick = 0u64;
    let mut drive = |physics: &mut PhysicsWorld| {
        tick += 1;
        for (i, b) in targets.iter().enumerate() {
            physics
                .set_kinematic_target(*b, wp(x_of(i, tick), 0.0, 0.0), Quat::IDENTITY)
                .unwrap();
        }
        physics.step(&jobs, 1.0 / 60.0);
    };
    for _ in 0..40 {
        drive(&mut physics);
    }
    let mut samples = Vec::new();
    let mut rays = Vec::new();
    for sample in 0..=sample_count() {
        drive(&mut physics);
        // Wall time measures the cover check; it never steers the simulation.
        #[allow(clippy::disallowed_methods)]
        let started = std::time::Instant::now();
        let views = lag.cover_views(&physics).unwrap();
        let mut covered = 0u32;
        for shooter in 0..16usize {
            let target = &colliders[(shooter * 5) % 16];
            covered += u32::from(views.in_cover(&physics, EYE, target));
        }
        std::hint::black_box(covered);
        if sample > 0 {
            // A wall-time measurement of the rewind work, outside the simulation.
            #[allow(clippy::disallowed_methods)]
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
            rays.push(views.rays() as f64);
        }
        assert_eq!(covered, 4, "the four hidden targets");
        // Four hidden pawns: 7 views by 10 colliders each; the open ones one ray each.
        assert!(views.rays() <= 300, "{} rays", views.rays());
    }
    record("euc_netcode::bench_cover_rule_16", "ms", &samples);
    record("euc_netcode::bench_cover_rule_16_rays", "rays", &rays);
}

/// ACHT-05: the time a clamped shot's view stood at, which anti-cheat's re-trace uses, is the
/// time `view_at` rewound to, in physics' ticks (which count from 0 here, not from 1000).
#[test]
fn the_rewound_time_of_a_clamped_shot_is_the_view_it_used() {
    let mut server = Server::new();
    let mut lc = LagCompensator::new(LagCompensationConfig::default());
    warm(&mut server, &mut lc, START + 40, 6.0);
    let tick = server.tick;
    let shot = lc.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - 14.0)),
        &FAR,
        false,
    );
    assert!(matches!(shot.check, ViewCheck::Clamped { .. }));
    let used = LagCompensator::rewound_time(&server.physics, tick, shot.view).unwrap();
    let view = lc.view_at(&server.physics, tick, shot.view).unwrap();
    assert_eq!(view.view_time(), used);
    assert_ne!(used, shot.view, "physics counts its own ticks");
    // A rewind past the window, rewound to its oldest tick.
    let mut fresh = LagCompensator::new(LagCompensationConfig::default());
    let shot = fresh.observe(
        SHOOTER,
        tick,
        Some(TickTime::from_ticks_f64(tick as f64 - 40.0)),
        &FAR,
        false,
    );
    assert_eq!(shot.check, ViewCheck::TooOld);
    let used = LagCompensator::rewound_time(&server.physics, tick, shot.view).unwrap();
    let view = fresh.view_at(&server.physics, tick, shot.view).unwrap();
    assert_eq!(view.view_time(), used);
}

/// NETC-52: a view, or a cover check, taken at a time a static dropped from physics' window
/// would have changed counts in `degraded`; with no static dropped it stays 0. ACHT-17: such a
/// shot's view is refused with `DegradedView`.
#[test]
fn views_taken_while_the_window_has_dropped_a_static_are_degraded() {
    let jobs = JobSystem::new(0);
    // Room for one removed static: the second is dropped.
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 32,
        rewind_max_colliders: 1,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    hitbox(
        &mut physics,
        BodyKind::Kinematic,
        wp(0.0, 0.0, 0.0),
        Vec3::new(0.25, 1.0, 0.25),
    );
    let walls: Vec<BodyHandle> = (0..2)
        .map(|k| {
            hitbox(
                &mut physics,
                BodyKind::Static,
                wp(f64::from(k) * 3.0, 0.0, -5.0),
                Vec3::new(1.0, 2.0, 0.1),
            )
        })
        .collect();
    for _ in 0..40 {
        physics.step(&jobs, 1.0 / 60.0);
    }
    let mut lag = covering(100);
    lag.view_back(&physics, 5.0).unwrap();
    assert_eq!(lag.cover_views(&physics).unwrap().len(), 7);
    assert_eq!(lag.stats().views, 8);
    assert_eq!(lag.stats().degraded, 0, "no static dropped");
    for wall in walls {
        physics.destroy_body(wall).unwrap();
    }
    physics.step(&jobs, 1.0 / 60.0);
    let rewind = physics.rewind().unwrap();
    assert_eq!(rewind.stats().dropped_statics, 1);
    let newest = rewind.newest_tick();
    // The views before the removal miss the dropped wall; the newest, after it, does not.
    lag.view_back(&physics, 0.0).unwrap();
    assert_eq!(
        lag.stats().degraded,
        0,
        "the newest view is after the removal"
    );
    // ACHT-17: a shot's view before the removal is refused, not judged through.
    let refused = lag.view_back(&physics, 5.0);
    assert!(
        matches!(refused, Err(NetcodeError::DegradedView { .. })),
        "{refused:?}"
    );
    assert_eq!(lag.stats().degraded, 1, "a view before the removal");
    let before = (0..=6u64)
        .filter(|k| rewind.misses_dropped_static(TickTime::new(newest - k, 0.0)))
        .count() as u64;
    assert_eq!(before, 6, "every cover view but the newest");
    lag.cover_views(&physics).unwrap();
    assert_eq!(lag.stats().degraded, 1 + before);
    // The cover views are still built: they only ever refuse a hit.
    assert_eq!(lag.stats().views, 8 + 1 + 7);
    assert_eq!(lag.stats().view_failures, 0);
}
