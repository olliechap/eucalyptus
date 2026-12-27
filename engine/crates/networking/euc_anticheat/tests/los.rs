//! ACHT-05: the line-of-sight sampler re-traces confirmed hits in the view the verdict used.

use euc_anticheat::{
    los_codes, InspectCtx, LosSampler, LosStats, ServerValidator, Severity, SubjectId,
    ViolationEvent, ViolationKind,
};
use euc_ecs::{Entity, ScheduleLabel, World, WorldDesc};
use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_netcode::{HitResolved, HitTrace, HitVerdict, ShotClaim, MAX_THROUGH};
use euc_physics::*;
use euc_replication::NetEntity;
use euc_transport::ConnectionId;

const SHOOTER: ConnectionId = ConnectionId(3);

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A static box at `x` (1 m thick, 4 m tall and wide) with `desc`'s flags.
fn wall(
    physics: &mut PhysicsWorld,
    x: f64,
    desc: impl Fn(ColliderDesc) -> ColliderDesc,
) -> BodyHandle {
    let body = physics
        .create_body(&BodyDesc::new(BodyKind::Static, wp(x, 0.0, 0.0)))
        .unwrap();
    physics
        .attach_collider(
            body,
            &desc(ColliderDesc::new(ShapeRef::cuboid(Vec3::new(
                0.5, 2.0, 2.0,
            )))),
        )
        .unwrap();
    body
}

/// A server world whose physics records 32 ticks, a shooter and a target.
struct Fixture {
    world: World,
    jobs: JobSystem,
    shooter: Entity,
    target: Entity,
}

impl Fixture {
    fn new() -> Self {
        let mut world = World::new(WorldDesc::default());
        let physics = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            rewind_ticks: 32,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        world.insert_resource(physics);
        let shooter = world.spawn();
        let target = world.spawn();
        Self {
            world,
            jobs: JobSystem::new(0),
            shooter,
            target,
        }
    }

    fn physics(&mut self) -> &mut PhysicsWorld {
        self.world.resource_mut::<PhysicsWorld>().unwrap()
    }

    fn step(&mut self, n: u32) {
        for _ in 0..n {
            let jobs = &self.jobs;
            let physics = self.world.resource_mut::<PhysicsWorld>().unwrap();
            physics.step(jobs, 1.0 / 60.0);
        }
    }

    /// A confirmed hit from x = −5 to the target at x = 5, seen at physics tick `view`.
    fn hit(&self, view: u64, verdict: HitVerdict, layers: LayerMask) -> HitResolved {
        HitResolved {
            shooter: SHOOTER,
            weapon: self.shooter,
            shot_seq: 1,
            claim: ShotClaim::default(),
            verdict,
            rewind_ms: 100.0,
            late_by_ticks: 0,
            trace: Some(HitTrace {
                view: TickTime::new(view, 0.0),
                origin: wp(-5.0, 0.0, 0.0),
                end: wp(5.0, 0.0, 0.0),
                shooter: self.shooter,
                target: self.target,
                through: [None; MAX_THROUGH],
                layers,
            }),
        }
    }

    /// Sends `rows` and runs `sampler` over them at server tick `tick`.
    fn inspect(
        &mut self,
        sampler: &mut LosSampler,
        tick: u64,
        rows: &[HitResolved],
    ) -> Vec<ViolationEvent> {
        for row in rows {
            self.world.send_event(*row);
        }
        // Events are read a run after they are sent.
        self.world.run_label(ScheduleLabel::Frame);
        let connected = [SHOOTER];
        let ctx = InspectCtx::new(&self.world, tick, 60, &connected, &[], &[]);
        let mut out = Vec::new();
        sampler.inspect(&ctx, &mut out);
        self.world.run_label(ScheduleLabel::Frame);
        out
    }
}

fn confirmed() -> HitVerdict {
    HitVerdict::Confirmed {
        target: NetEntity::new(1, 0).unwrap(),
        zone: 1,
    }
}

fn adjusted() -> HitVerdict {
    HitVerdict::Adjusted {
        target: NetEntity::new(1, 0).unwrap(),
        zone: 1,
        claimed_zone: 0,
    }
}

#[test]
fn a_hit_through_cover_destroyed_after_the_view_is_reported() {
    let mut f = Fixture::new();
    let cover = wall(f.physics(), 0.0, |d| d);
    f.step(10);
    // Destroyed after the view: the live world has no wall, the view at tick 5 still does.
    f.physics().destroy_body(cover).unwrap();
    f.step(5);
    let mut sampler = LosSampler::new(1, 16);
    let out = f.inspect(&mut sampler, 100, &[f.hit(5, confirmed(), LayerMask::ALL)]);
    assert_eq!(out.len(), 1, "{out:?}");
    let e = &out[0];
    assert_eq!(
        (e.kind, e.severity, e.subject, e.detail.code),
        (
            ViolationKind::LineOfSight,
            Severity::Review,
            SubjectId::Connection(SHOOTER.0),
            los_codes::BLOCKED
        )
    );
    // The wall's near face, 4.5 m along a 10 m line.
    assert!((e.detail.observed - 4.5).abs() < 1e-3, "{e:?}");
    assert!((e.detail.limit - 10.0).abs() < 1e-3, "{e:?}");
    // Seen after the wall went, the same line is clear.
    let out = f.inspect(&mut sampler, 101, &[f.hit(13, confirmed(), LayerMask::ALL)]);
    assert!(out.is_empty(), "{out:?}");
    let s = sampler.stats();
    assert_eq!((s.checked, s.blocked), (2, 1), "{s:?}");
}

#[test]
fn a_clear_hit_and_the_shooter_and_target_do_not_count() {
    let mut f = Fixture::new();
    // The shooter's and the target's own bodies lie on the line.
    for (entity, x) in [(f.shooter, -5.0), (f.target, 5.0)] {
        let body = f
            .physics()
            .create_body(&BodyDesc {
                entity: Some(entity),
                ..BodyDesc::new(BodyKind::Kinematic, wp(x, 0.0, 0.0))
            })
            .unwrap();
        f.physics()
            .attach_collider(
                body,
                &ColliderDesc {
                    hit_relevant: true,
                    ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.4, 1.0, 0.4)))
                },
            )
            .unwrap();
    }
    f.step(10);
    let mut sampler = LosSampler::new(1, 16);
    let out = f.inspect(&mut sampler, 100, &[f.hit(5, confirmed(), LayerMask::ALL)]);
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(sampler.stats().checked, 1);
}

/// A headshot whose line passes the target's own chest zone first: zones under the target (and
/// the shooter) by `ChildOf` are its own body, so they never block. Another pawn's zone in the
/// way does.
#[test]
fn the_targets_own_hit_zones_do_not_block() {
    use euc_ecs::ChildOf;
    use euc_gameplay::{HitZone, HitZoneCollider};
    let mut f = Fixture::new();
    // The target pawn's chest zone at x = 4 and its head zone at x = 5, children of the pawn.
    let zone = |f: &mut Fixture, owner: Entity, x: f64, zone: HitZone| {
        let e = f.world.spawn();
        f.world.insert(e, HitZoneCollider { owner, zone }).unwrap();
        f.world.insert(e, ChildOf(owner)).unwrap();
        let body = f
            .physics()
            .create_body(&BodyDesc {
                entity: Some(e),
                ..BodyDesc::new(BodyKind::Kinematic, wp(x, 0.0, 0.0))
            })
            .unwrap();
        f.physics()
            .attach_collider(
                body,
                &ColliderDesc {
                    hit_relevant: true,
                    ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.3, 0.3, 0.3)))
                },
            )
            .unwrap();
        e
    };
    let target = f.target;
    zone(&mut f, target, 4.0, HitZone::Body);
    zone(&mut f, target, 5.0, HitZone::Head);
    f.step(10);
    let mut sampler = LosSampler::new(1, 16);
    let mut row = f.hit(5, confirmed(), LayerMask::ALL);
    // A headshot: the trace names the pawn and ends on the head's near face.
    if let Some(t) = row.trace.as_mut() {
        t.end = wp(4.7, 0.0, 0.0);
    }
    let out = f.inspect(&mut sampler, 100, &[row]);
    assert!(out.is_empty(), "{out:?}");
    // Another pawn's zone on the line blocks.
    let other = f.world.spawn();
    zone(&mut f, other, 0.0, HitZone::Body);
    f.step(1);
    let mut row = f.hit(11, confirmed(), LayerMask::ALL);
    if let Some(t) = row.trace.as_mut() {
        t.end = wp(4.7, 0.0, 0.0);
    }
    let out = f.inspect(&mut sampler, 101, &[row]);
    assert_eq!(out.len(), 1, "{out:?}");
}

/// A shot from a vehicle's seat goes through the vehicle and whoever sits in it, more than a filter
/// leaves out (GAME-78). What the trace does not name blocks.
#[test]
fn what_a_shot_from_a_seat_went_through_does_not_block() {
    use euc_gameplay::{HitZone, HitZoneCollider};
    let mut f = Fixture::new();
    let solid = |f: &mut Fixture, e: Entity, x: f64, half: Vec3| {
        let desc = BodyDesc {
            entity: Some(e),
            ..BodyDesc::new(BodyKind::Kinematic, wp(x, 0.0, 0.0))
        };
        let body = f.physics().create_body(&desc).unwrap();
        let collider = ColliderDesc {
            hit_relevant: true,
            ..ColliderDesc::new(ShapeRef::cuboid(half))
        };
        f.physics().attach_collider(body, &collider).unwrap();
    };
    let car = f.world.spawn();
    solid(&mut f, car, -2.0, Vec3::new(2.5, 1.0, 1.0));
    let mut through = [None; MAX_THROUGH];
    through[0] = Some(car);
    for i in 0..5 {
        let rider = f.world.spawn();
        through[i + 1] = Some(rider);
        for (up, zone) in [(0.0, HitZone::Body), (0.1, HitZone::Head)] {
            let e = f.world.spawn();
            let owner = HitZoneCollider { owner: rider, zone };
            f.world.insert(e, owner).unwrap();
            f.world.insert(e, euc_ecs::ChildOf(rider)).unwrap();
            let x = -4.0 + f64::from(i as u32) + up;
            solid(&mut f, e, x, Vec3::new(0.2, 0.2, 0.2));
        }
    }
    f.step(10);
    let mut sampler = LosSampler::new(1, 16);
    let mut row = f.hit(5, confirmed(), LayerMask::ALL);
    for (named, blocked) in [(6, 0), (5, 1), (0, 1)] {
        let mut some = [None; MAX_THROUGH];
        some[..named].copy_from_slice(&through[..named]);
        row.trace.as_mut().unwrap().through = some;
        let out = f.inspect(&mut sampler, 100, &[row]);
        assert_eq!(out.len(), blocked, "{named}: {out:?}");
    }
    assert_eq!(sampler.stats().unviewable, 0);
}

/// A pawn parented under a group (a vehicle seat, a platform, a scene node) beside a wall in
/// the same group: only colliders under the pawn are its own, so the wall still blocks and the
/// pawn's own zone still does not.
#[test]
fn a_wall_beside_a_parented_pawn_still_blocks() {
    use euc_ecs::ChildOf;
    let mut f = Fixture::new();
    let group = f.world.spawn();
    let target = f.target;
    f.world.insert(target, ChildOf(group)).unwrap();
    let collider = |f: &mut Fixture, e: Entity, x: f64, half: Vec3, kind: BodyKind| {
        let body = f
            .physics()
            .create_body(&BodyDesc {
                entity: Some(e),
                ..BodyDesc::new(kind, wp(x, 0.0, 0.0))
            })
            .unwrap();
        f.physics()
            .attach_collider(
                body,
                &ColliderDesc {
                    // A moving zone is recorded for rewind only when hit-relevant.
                    hit_relevant: kind == BodyKind::Kinematic,
                    ..ColliderDesc::new(ShapeRef::cuboid(half))
                },
            )
            .unwrap();
    };
    // The target's own zone on the line, and a wall in the target's group.
    let zone = f.world.spawn();
    f.world.insert(zone, ChildOf(target)).unwrap();
    collider(
        &mut f,
        zone,
        4.0,
        Vec3::new(0.3, 0.3, 0.3),
        BodyKind::Kinematic,
    );
    f.step(5);
    let mut sampler = LosSampler::new(1, 16);
    let mut row = f.hit(5, confirmed(), LayerMask::ALL);
    if let Some(t) = row.trace.as_mut() {
        t.end = wp(4.7, 0.0, 0.0);
    }
    let out = f.inspect(&mut sampler, 100, &[row]);
    assert!(out.is_empty(), "the target's own zone: {out:?}");
    let wall = f.world.spawn();
    f.world.insert(wall, ChildOf(group)).unwrap();
    collider(
        &mut f,
        wall,
        0.0,
        Vec3::new(0.5, 2.0, 2.0),
        BodyKind::Static,
    );
    f.step(1);
    let mut row = f.hit(6, confirmed(), LayerMask::ALL);
    if let Some(t) = row.trace.as_mut() {
        t.end = wp(4.7, 0.0, 0.0);
    }
    let out = f.inspect(&mut sampler, 101, &[row]);
    assert_eq!(out.len(), 1, "the wall in the same group: {out:?}");
    assert_eq!(out[0].detail.code, los_codes::BLOCKED);
}

#[test]
fn a_hit_through_what_bullets_pass_is_not_reported() {
    let mut f = Fixture::new();
    // A trigger volume, and a solid wall on a layer the weapon's trace does not see.
    wall(f.physics(), -1.0, |d| ColliderDesc { sensor: true, ..d });
    let glass = CollisionLayer::new(5).unwrap();
    wall(f.physics(), 1.0, |d| ColliderDesc { layer: glass, ..d });
    f.step(10);
    let mut sampler = LosSampler::new(1, 16);
    let bullets = LayerMask(LayerMask::ALL.0 & !glass.mask().0);
    let out = f.inspect(&mut sampler, 100, &[f.hit(5, confirmed(), bullets)]);
    assert!(out.is_empty(), "{out:?}");
    // The same wall on a layer the trace sees blocks.
    let out = f.inspect(&mut sampler, 101, &[f.hit(5, confirmed(), LayerMask::ALL)]);
    assert_eq!(out.len(), 1, "{out:?}");
}

#[test]
fn sampling_follows_los_sample_n_above_40_shots() {
    let mut f = Fixture::new();
    f.step(10);
    // 30 shots a second: every hit.
    let mut sampler = LosSampler::new(4, 1024);
    let rows = vec![f.hit(5, confirmed(), LayerMask::ALL); 30];
    f.inspect(&mut sampler, 100, &rows);
    assert_eq!(
        (sampler.stats().checked, sampler.stats().sampled_out),
        (30, 0)
    );
    // 60 more inside the same second: one in four.
    let rows = vec![f.hit(5, confirmed(), LayerMask::ALL); 60];
    f.inspect(&mut sampler, 101, &rows);
    let s = sampler.stats();
    assert_eq!((s.checked, s.sampled_out), (30 + 15, 45), "{s:?}");
    // A second later the window has emptied: every hit again.
    let rows = vec![f.hit(5, confirmed(), LayerMask::ALL); 10];
    f.inspect(&mut sampler, 161, &rows);
    assert_eq!(sampler.stats().checked, 45 + 10);
}

#[test]
fn disagreeing_hits_are_always_sampled() {
    let mut f = Fixture::new();
    f.step(10);
    let mut sampler = LosSampler::new(16, 1024);
    let mut rows = vec![f.hit(5, confirmed(), LayerMask::ALL); 48];
    rows.extend(vec![f.hit(5, adjusted(), LayerMask::ALL); 16]);
    f.inspect(&mut sampler, 100, &rows);
    let s = sampler.stats();
    // 48 confirmed at one in 16, and all 16 adjusted.
    assert_eq!((s.checked, s.sampled_out), (3 + 16, 45), "{s:?}");
    // Rows with no trace (projectiles, other verdicts) are not counted as traced.
    let untraced = HitResolved {
        trace: None,
        ..f.hit(5, HitVerdict::Miss, LayerMask::ALL)
    };
    f.inspect(&mut sampler, 101, &[untraced]);
    assert_eq!(sampler.stats().traced, 64);
}

#[test]
fn the_tick_cap_sheds_and_counts() {
    let mut f = Fixture::new();
    f.step(10);
    let mut sampler = LosSampler::new(1, 10);
    let rows = vec![f.hit(5, confirmed(), LayerMask::ALL); 30];
    f.inspect(&mut sampler, 100, &rows);
    let s = sampler.stats();
    assert_eq!((s.checked, s.shed), (10, 20), "{s:?}");
    // A view that left the rewind window is counted, not judged.
    f.step(40);
    f.inspect(&mut sampler, 101, &[f.hit(5, confirmed(), LayerMask::ALL)]);
    let s = sampler.stats();
    assert_eq!((s.checked, s.unviewable), (10, 1), "{s:?}");
    assert_eq!(
        s,
        LosStats {
            traced: 31,
            checked: 10,
            sampled_out: 0,
            shed: 20,
            unviewable: 1,
            late_unviewable: 0,
            blocked: 0,
        }
    );
}

#[test]
fn a_late_row_whose_view_left_the_window_is_counted_per_connection() {
    let mut f = Fixture::new();
    f.step(10);
    let mut sampler = LosSampler::new(1, 10);
    f.step(40);
    let mut late = f.hit(5, confirmed(), LayerMask::ALL);
    late.late_by_ticks = 16;
    let shooter = late.shooter;
    let on_time = f.hit(5, confirmed(), LayerMask::ALL);
    f.inspect(&mut sampler, 101, &[late, on_time]);
    let s = sampler.stats();
    assert_eq!((s.unviewable, s.late_unviewable), (2, 1), "{s:?}");
    assert_eq!(sampler.late_unviewable(shooter), 1);
    assert_eq!(sampler.late_unviewable(ConnectionId(999)), 0);
}

#[test]
fn the_cap_setting_is_declared_and_read() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/anti-cheat.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let defaults = euc_anticheat::AntiCheatSettings::default();
    assert_eq!(defaults.los_max_per_tick, 16);
    let mut values = Values::new();
    values.set("anticheat.los_max_per_tick", SettingValue::Int(40));
    let resolved = catalogue.resolve(&values, None);
    let mut saved = Values::new();
    for key in ["anticheat.los_max_per_tick", "anticheat.los_sample_n"] {
        if let Some(v) = resolved.get(key) {
            saved.set(key, v.clone());
        }
    }
    let s = euc_anticheat::AntiCheatSettings::from_values(&saved);
    assert_eq!((s.los_max_per_tick, s.los_sample_n), (40, 4));
}

/// The cost against the anti-cheat spec's P3 validator row (≤ 0.15 ms a 60 Hz tick, 16 players,
/// ≤ 40 shots): a cap's worth of checks (16, `anticheat.los_max_per_tick`) every tick, each in a
/// view 6 ticks back, through 120 static boxes and 16 moving pawns with 32 ticks of history. Run
/// in release for the Built note:
///
/// ```text
/// cargo test --release -p euc_anticheat --test los -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a timing run"]
fn line_of_sight_cost_on_the_p3_row() {
    let mut f = Fixture::new();
    for i in 0..120 {
        let (x, z) = (
            f64::from(i % 12) * 6.0 - 33.0,
            f64::from(i / 12) * 6.0 + 4.0,
        );
        let body = f
            .physics()
            .create_body(&BodyDesc::new(BodyKind::Static, wp(x, 0.0, z)))
            .unwrap();
        f.physics()
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 2.0, 1.0))),
            )
            .unwrap();
    }
    let mut pawns = Vec::new();
    for i in 0..16 {
        let e = f.world.spawn();
        let body = f
            .physics()
            .create_body(&BodyDesc {
                entity: Some(e),
                linear_velocity: Vec3::new(0.0, 0.0, 1.0),
                ..BodyDesc::new(
                    BodyKind::Kinematic,
                    wp(f64::from(i) * 2.0 - 15.0, 0.0, -8.0),
                )
            })
            .unwrap();
        f.physics()
            .attach_collider(
                body,
                &ColliderDesc {
                    hit_relevant: true,
                    ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.4, 0.9, 0.4)))
                },
            )
            .unwrap();
        pawns.push(e);
    }
    f.step(40);
    // Every hit sampled, so the cap is what bounds the tick.
    let mut sampler = LosSampler::new(1, 16);
    let mut times = Vec::new();
    for tick in 0..2000u64 {
        f.step(1);
        let now = f.world.resource::<PhysicsWorld>().unwrap().tick();
        let rows: Vec<HitResolved> = (0..16)
            .map(|k| {
                let (a, b) = (pawns[k], pawns[(k + 5) % 16]);
                let mut row = f.hit(now - 6, confirmed(), LayerMask::ALL);
                if let Some(t) = row.trace.as_mut() {
                    let x = |i: usize| f64::from(i as u32) * 2.0 - 15.0;
                    t.origin = wp(x(k), 0.5, 30.0);
                    t.end = wp(x((k + 5) % 16), 0.5, -8.0);
                    (t.shooter, t.target) = (a, b);
                }
                row
            })
            .collect();
        for row in &rows {
            f.world.send_event(*row);
        }
        f.world.run_label(ScheduleLabel::Frame);
        let connected = [SHOOTER];
        let ctx = InspectCtx::new(&f.world, 1000 + tick, 60, &connected, &[], &[]);
        let mut out = Vec::new();
        // Wall time measures the sampler; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        sampler.inspect(&ctx, &mut out);
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        f.world.run_label(ScheduleLabel::Frame);
    }
    times.sort_by(f64::total_cmp);
    let (median, p99) = (times[times.len() / 2], times[times.len() * 99 / 100]);
    let s = sampler.stats();
    println!(
        "line of sight: 16 checks a tick through 120 boxes and 16 pawns: median {median:.4} ms, \
         p99 {p99:.4} ms ({:.4} ms a check at the median), against the P3 row's 0.15 ms; {s:?}",
        median / 16.0
    );
    assert_eq!(s.unviewable, 0, "{s:?}");
}
