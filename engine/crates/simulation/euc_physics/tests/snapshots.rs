//! Body-state snapshots (PHYS-07): the binary format, filters, filtered restore and
//! resimulation, refusals, and hostile bytes.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::measure;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    world: PhysicsWorld,
    /// A kinematic capsule driven every tick, far from everything else.
    mover: BodyHandle,
    /// A spinning box in free fall, far from everything else.
    faller: BodyHandle,
    /// A ball resting alone on a ledge, asleep after two seconds.
    sleeper: BodyHandle,
    /// A pile body: in contact, never in a filter.
    pile: Vec<BodyHandle>,
}

fn scene() -> Scene {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let ground = world
        .create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0)))
        .unwrap();
    world
        .attach_collider(
            ground,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0))),
        )
        .unwrap();
    let mut pile = Vec::new();
    for i in 0..12u32 {
        let body = world
            .create_body(&BodyDesc::dynamic(wp(
                f64::from(i % 3) * 1.05,
                0.6 + f64::from(i / 3) * 1.1,
                0.0,
            )))
            .unwrap();
        world
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))),
            )
            .unwrap();
        pile.push(body);
    }
    let mover = world
        .create_body(&BodyDesc::kinematic(wp(100.0, 5.0, 0.0)))
        .unwrap();
    world
        .attach_collider(mover, &ColliderDesc::new(ShapeRef::capsule(0.5, 0.5)))
        .unwrap();
    let faller = world
        .create_body(&BodyDesc::dynamic(wp(-100.0, 400.0, 0.0)))
        .unwrap();
    world
        .attach_collider(
            faller,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.3, 0.6, 0.2))),
        )
        .unwrap();
    world
        .set_velocity(faller, Vec3::new(1.0, 2.0, -0.5), Vec3::new(0.7, -1.3, 2.1))
        .unwrap();
    let ledge = world
        .create_body(&BodyDesc::fixed(wp(0.0, 49.5, 100.0)))
        .unwrap();
    world
        .attach_collider(
            ledge,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0))),
        )
        .unwrap();
    let sleeper = world
        .create_body(&BodyDesc::dynamic(wp(0.0, 50.5, 100.0)))
        .unwrap();
    world
        .attach_collider(sleeper, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    Scene {
        world,
        mover,
        faller,
        sleeper,
        pile,
    }
}

fn step(s: &mut Scene, jobs: &JobSystem, tick: u32) {
    let a = f64::from(tick) * 0.05;
    s.world
        .set_kinematic_target(
            s.mover,
            wp(100.0 + a.cos() * 3.0, 5.0, a.sin() * 3.0),
            Quat::from_axis_angle(Vec3::Y, tick as f32 * 0.03),
        )
        .unwrap();
    s.world.step(jobs, 1.0 / 60.0);
}

/// Runs `ticks` ticks and returns the filtered bodies' states after each one.
fn run(
    s: &mut Scene,
    jobs: &JobSystem,
    from: u32,
    ticks: u32,
    filter: &PhysicsSnapshotFilter,
) -> Vec<Vec<BodyState>> {
    (from..from + ticks)
        .map(|t| {
            step(s, jobs, t);
            s.world.snapshot_filtered(filter).unwrap().bodies()
        })
        .collect()
}

#[test]
fn binary_snapshots_round_trip() {
    let jobs = JobSystem::new(0);
    let mut s = scene();
    run(&mut s, &jobs, 0, 180, &PhysicsSnapshotFilter::all());
    let filtered = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::all())
        .unwrap();
    assert!(!filtered.is_full());
    let bytes = filtered.to_bytes();
    assert_eq!(&bytes[..4], &SNAPSHOT_MAGIC);
    let back = PhysicsSnapshot::from_bytes(&bytes).unwrap();
    assert_eq!(back.tick(), 180);
    assert_eq!(back.bodies(), filtered.bodies());
    assert_eq!(back.to_bytes(), bytes);
    // A full snapshot writes the same body states.
    let full = s.world.snapshot();
    assert!(full.is_full());
    assert_eq!(full.to_bytes(), bytes);
    // The kinematic mover carries its target and last move; the faller is awake and moving.
    let bodies = back.bodies();
    let mover = bodies.iter().find(|b| b.handle == s.mover).unwrap();
    assert_eq!(mover.kind, BodyKind::Kinematic);
    assert!(mover.moved.is_some());
    let faller = bodies.iter().find(|b| b.handle == s.faller).unwrap();
    assert!(!faller.sleeping && faller.linvel.y < 0.0);
    let sleeper = bodies.iter().find(|b| b.handle == s.sleeper).unwrap();
    assert!(sleeper.sleeping);
}

#[test]
fn filters_keep_only_what_they_name() {
    let s = scene();
    let all = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::all())
        .unwrap();
    assert_eq!(all.bodies().len(), 17);
    let moving = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::moving())
        .unwrap();
    assert_eq!(
        moving.bodies().len(),
        15,
        "the ground and the ledge are static"
    );
    let only = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::only([s.faller, s.mover, s.faller]))
        .unwrap();
    let handles: Vec<_> = only.bodies().iter().map(|b| b.handle).collect();
    let mut want = vec![s.mover, s.faller];
    want.sort();
    assert_eq!(handles, want, "handle order, no duplicates");
    assert!(only.to_bytes().len() < all.to_bytes().len());
    let gone = BodyHandle::from_bits(0xdead_0000_0001);
    assert!(matches!(
        s.world
            .snapshot_filtered(&PhysicsSnapshotFilter::only([gone])),
        Err(PhysicsError::StaleHandle(_))
    ));
}

#[test]
fn filtered_restore_resimulates_the_filtered_bodies_bit_identically() {
    let jobs = JobSystem::new(2);
    let mut s = scene();
    run(&mut s, &jobs, 0, 180, &PhysicsSnapshotFilter::all());
    let filter = PhysicsSnapshotFilter::only([s.mover, s.faller, s.sleeper]);
    let snapshot = s.world.snapshot_filtered(&filter).unwrap();
    let bytes = snapshot.to_bytes();
    let first = run(&mut s, &jobs, 180, 16, &filter);
    // The faller and mover moved; the pile keeps going untouched by the restores.
    assert_ne!(first[0], first[15]);

    s.world.restore(&snapshot).unwrap();
    assert_eq!(s.world.tick(), 180);
    let second = run(&mut s, &jobs, 180, 16, &filter);
    assert_eq!(first, second, "in-memory filtered snapshot");

    s.world
        .restore(&PhysicsSnapshot::from_bytes(&bytes).unwrap())
        .unwrap();
    let third = run(&mut s, &jobs, 180, 16, &filter);
    assert_eq!(first, third, "the same snapshot read from bytes");
}

/// The limit of a body-state restore: an awake pile in contact keeps the world's current
/// contacts, so its resimulation is close to the first run but not bit-identical. The full
/// snapshot is, as `rollback_resimulates_bit_identically` (tests/world.rs) shows for an awake pile.
#[test]
fn an_awake_pile_in_contact_resimulates_within_a_bound() {
    let jobs = JobSystem::new(0);
    let mut s = scene();
    run(&mut s, &jobs, 0, 20, &PhysicsSnapshotFilter::all());
    let filter = PhysicsSnapshotFilter::only(s.pile.clone());
    let snapshot = s.world.snapshot_filtered(&filter).unwrap();
    assert!(
        snapshot.bodies().iter().any(|b| !b.sleeping),
        "the pile is awake"
    );
    let first = run(&mut s, &jobs, 20, 16, &filter);
    s.world.restore(&snapshot).unwrap();
    let second = run(&mut s, &jobs, 20, 16, &filter);
    let mut worst = 0.0f32;
    for (a, b) in first.iter().flatten().zip(second.iter().flatten()) {
        worst = worst.max((a.translation - b.translation).length());
    }
    // Measured: about 0.37 mm on x86-64. The bound is 5 mm.
    assert!(worst < 0.005, "{worst} m");
}

#[test]
fn a_restore_onto_a_different_world_changes_nothing() {
    let jobs = JobSystem::new(0);
    let mut s = scene();
    run(&mut s, &jobs, 0, 10, &PhysicsSnapshotFilter::all());
    let snapshot = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::moving())
        .unwrap();
    run(&mut s, &jobs, 10, 10, &PhysicsSnapshotFilter::all());
    s.world.destroy_body(s.pile[3]).unwrap();
    let before = s.world.state_hash();
    assert_eq!(
        s.world.restore(&snapshot),
        Err(PhysicsError::SnapshotMismatch)
    );
    assert_eq!(s.world.state_hash(), before, "nothing was half restored");
    assert_eq!(s.world.tick(), 20);

    let other = PhysicsWorld::new(PhysicsWorldDesc {
        substeps: 2,
        ..PhysicsWorldDesc::default()
    });
    assert_eq!(
        other.unwrap().restore(&snapshot),
        Err(PhysicsError::SnapshotMismatch),
        "another tick layout"
    );
}

#[test]
fn hostile_bytes_never_panic() {
    let jobs = JobSystem::new(0);
    let mut s = scene();
    run(&mut s, &jobs, 0, 30, &PhysicsSnapshotFilter::all());
    let bytes = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::only([s.mover, s.faller, s.pile[0]]))
        .unwrap()
        .to_bytes();
    for cut in 0..bytes.len() {
        assert!(
            PhysicsSnapshot::from_bytes(&bytes[..cut]).is_err(),
            "cut at {cut}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(matches!(
        PhysicsSnapshot::from_bytes(&longer),
        Err(PhysicsError::SnapshotCorrupt(_))
    ));
    let mut newer = bytes.clone();
    newer[4] = 2;
    assert_eq!(
        PhysicsSnapshot::from_bytes(&newer).err(),
        Some(PhysicsError::SnapshotMismatch)
    );
    let mut huge = bytes.clone();
    huge[22..26].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(PhysicsSnapshot::from_bytes(&huge).is_err());
    // A NaN translation is refused.
    let translations_at = 30 + 3 * 8 + 3;
    let mut nan = bytes.clone();
    nan[translations_at..translations_at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(matches!(
        PhysicsSnapshot::from_bytes(&nan),
        Err(PhysicsError::SnapshotCorrupt(_))
    ));
    // A position beyond the world's range reads, but changes nothing on restore.
    let far = translations_at + 12;
    let mut out = bytes.clone();
    out[far..far + 4].copy_from_slice(&3.0e38f32.to_le_bytes());
    let snapshot = PhysicsSnapshot::from_bytes(&out).unwrap();
    let before = s.world.state_hash();
    assert!(matches!(
        s.world.restore(&snapshot),
        Err(PhysicsError::OutOfRegion { .. })
    ));
    assert_eq!(s.world.state_hash(), before);
    // Every byte flip either reads or is refused; what reads restores or is refused, and a
    // world it restored onto steps.
    for i in 0..bytes.len() {
        for v in [0u8, 1, 0x7f, 0x80, 0xff] {
            let mut b = bytes.clone();
            b[i] = v;
            if let Ok(snapshot) = PhysicsSnapshot::from_bytes(&b)
                && s.world.restore(&snapshot).is_ok()
            {
                s.world.step(&jobs, 1.0 / 60.0);
            }
        }
    }
}

/// 2,000 resting spheres, apart.
fn bench_world() -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
    for i in 0..2_000u32 {
        let body = world
            .create_body(&BodyDesc::dynamic(wp(
                f64::from(i % 50) * 2.0,
                1.0 + f64::from(i / 50) * 2.0,
                0.0,
            )))
            .unwrap();
        world
            .attach_collider(body, &ColliderDesc::new(ShapeRef::sphere(0.4)))
            .unwrap();
    }
    world.step(&JobSystem::new(0), 1.0 / 60.0);
    world
}

/// The spec's rollback row: take and restore 2,000 bodies' states in memory, as a rollback does.
#[test]
#[ignore = "a benchmark"]
fn bench_snapshot_restore() {
    let mut world = bench_world();
    let filter = PhysicsSnapshotFilter::moving();
    measure("euc_physics::bench_snapshot_restore", || {
        let snapshot = world.snapshot_filtered(&filter).unwrap();
        world.restore(&snapshot).unwrap();
        snapshot.tick()
    });
}

/// The same through the binary format, as a replay or repro bundle would.
#[test]
#[ignore = "a benchmark"]
fn bench_snapshot_restore_bytes() {
    let mut world = bench_world();
    let filter = PhysicsSnapshotFilter::moving();
    measure("euc_physics::bench_snapshot_restore_bytes", || {
        let bytes = world.snapshot_filtered(&filter).unwrap().to_bytes();
        let snapshot = PhysicsSnapshot::from_bytes(&bytes).unwrap();
        world.restore(&snapshot).unwrap();
        bytes.len()
    });
}

/// The bit-exact path: the full in-memory snapshot, taken and restored.
#[test]
#[ignore = "a benchmark"]
fn bench_full_snapshot_restore() {
    let mut world = bench_world();
    measure("euc_physics::bench_full_snapshot_restore", || {
        let snapshot = world.snapshot();
        world.restore(&snapshot).unwrap();
        snapshot.tick()
    });
}
