//! NETC-06: the lag compensator over a real physics world. The server's kernel ticks start at
//! 1000 while physics counts its own steps from 0, so every view goes through the mapping from
//! server ticks to physics ticks. A target strafes along x at 0.5 m a tick: after server tick `T`
//! it is at x = 0.5 (T − 1000).

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{LagCompensationConfig, LagCompensator, NetcodeError, ViewCheck, ViewMeasure};
use euc_physics::*;
use euc_transport::ConnectionId;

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
