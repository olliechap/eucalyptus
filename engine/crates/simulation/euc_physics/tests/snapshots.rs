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

/// The limit of a body-state restore on the backend's step: an awake pile in contact keeps the world's current
/// contacts, so its resimulation is close to the first run but not bit-identical. The full
/// snapshot is, as `rollback_resimulates_bit_identically` (tests/world.rs) shows for an awake pile.
/// The in-house step is exact from a body-state snapshot too (tests/replay.rs).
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
    // Versions 1 to 3 are read; 4 is from a newer build.
    let mut newer = bytes.clone();
    newer[4] = 4;
    assert_eq!(
        PhysicsSnapshot::from_bytes(&newer).err(),
        Some(PhysicsError::SnapshotMismatch)
    );
    let mut huge = bytes.clone();
    huge[22..26].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(PhysicsSnapshot::from_bytes(&huge).is_err());
    // A NaN translation is refused.
    let translations_at = 30 + usize::from(bytes[4] == 3) + 3 * 8 + 3;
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

/// `MPSN` written out by hand, field by field, for two bodies (a dynamic one and a kinematic one
/// with a move) and one joint. PHYS-17 changed how it is read and written, not a byte of it.
#[test]
fn the_binary_format_is_unchanged() {
    let mut b = Vec::new();
    let f =
        |b: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
    b.extend_from_slice(b"MPSN");
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&0xfeed_u64.to_le_bytes()); // layout
    b.extend_from_slice(&42u64.to_le_bytes()); // tick
    b.extend_from_slice(&2u32.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    for h in [(1u64 << 32) | 3, (2u64 << 32) | 7] {
        b.extend_from_slice(&h.to_le_bytes());
    }
    b.extend_from_slice(&[0, 1]); // kinds
    f(&mut b, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]); // translations
    f(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0]); // rotations
    f(&mut b, &[0.5, -0.5, 0.25, 0.0, 0.0, 0.0]); // linear velocities
    f(&mut b, &[0.1, 0.2, 0.3, 0.0, 0.0, 0.0]); // angular velocities
    b.extend_from_slice(&[0, 1]); // sleeping
    f(&mut b, &[0.0, 1.5]); // sleep timers
    f(&mut b, &[1.0, 2.0, 3.0, 4.5, 5.0, 6.0]); // kinematic targets
    f(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]); // target rotations
    b.extend_from_slice(&[0, 1]); // move flags
    for c in [4.0f64, 5.0, 6.0, 4.5, 5.0, 6.0] {
        b.extend_from_slice(&c.to_le_bytes());
    }
    f(&mut b, &[0.0, 0.0, 0.0, 1.0]); // the move's turn
    b.extend_from_slice(&((5u64 << 32) | 9).to_le_bytes()); // the joint
    let snapshot = PhysicsSnapshot::from_bytes(&b).unwrap();
    assert_eq!(snapshot.tick(), 42);
    let bodies = snapshot.bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0].handle.to_bits(), (1 << 32) | 3);
    assert_eq!(bodies[0].linvel, Vec3::new(0.5, -0.5, 0.25));
    assert_eq!(bodies[1].kind, BodyKind::Kinematic);
    assert!(bodies[1].sleeping && bodies[1].time_since_can_sleep == 1.5);
    let moved = bodies[1].moved.unwrap();
    assert_eq!(
        (moved.from, moved.to),
        (wp(4.0, 5.0, 6.0), wp(4.5, 5.0, 6.0))
    );
    assert_eq!(snapshot.to_bytes(), b);
    let mut out = vec![0xaa; 3];
    snapshot.to_bytes_into(&mut out);
    assert_eq!(out, b);
}

/// The `_into` calls give what the allocating calls give, and leave an empty snapshot when they
/// refuse.
#[test]
fn into_variants_match_and_refuse_cleanly() {
    let jobs = JobSystem::new(0);
    let mut s = scene();
    let mut snap = PhysicsSnapshot::default();
    let mut bytes = Vec::new();
    let mut back = PhysicsSnapshot::default();
    for (tick, filter) in [
        (0, PhysicsSnapshotFilter::moving()),
        (30, PhysicsSnapshotFilter::all()),
        (60, PhysicsSnapshotFilter::only([s.sleeper, s.mover])),
        (90, PhysicsSnapshotFilter::moving()),
    ] {
        run(&mut s, &jobs, tick, 30, &filter);
        s.world.snapshot_filtered_into(&filter, &mut snap).unwrap();
        let fresh = s.world.snapshot_filtered(&filter).unwrap();
        assert_eq!(snap.tick(), fresh.tick());
        assert_eq!(snap.bodies(), fresh.bodies());
        snap.to_bytes_into(&mut bytes);
        assert_eq!(bytes, fresh.to_bytes());
        back.read_bytes(&bytes).unwrap();
        assert_eq!(back.tick(), fresh.tick());
        assert_eq!(back.bodies(), fresh.bodies());
        s.world.restore(&back).unwrap();
    }
    // A full snapshot's bodies, into a reused buffer.
    let mut list = vec![snap.bodies()[0]];
    s.world.snapshot().bodies_into(&mut list);
    assert_eq!(
        list,
        s.world
            .snapshot_filtered(&PhysicsSnapshotFilter::all())
            .unwrap()
            .bodies()
    );
    // The joint anchor a world joint makes is not a body of the snapshot.
    let before = list.len();
    s.world
        .create_joint(&JointDesc::new(s.faller, None, JointKind::Fixed))
        .unwrap();
    s.world.snapshot().bodies_into(&mut list);
    assert_eq!(list.len(), before);
    // Refusals leave an empty snapshot that no world restores.
    let gone = s.pile[0];
    s.world.destroy_body(gone).unwrap();
    assert!(s
        .world
        .snapshot_filtered_into(&PhysicsSnapshotFilter::only([gone]), &mut snap)
        .is_err());
    assert!(snap.bodies().is_empty());
    assert!(matches!(
        s.world.restore(&snap),
        Err(PhysicsError::SnapshotMismatch)
    ));
    assert!(back.read_bytes(&bytes[..bytes.len() - 1]).is_err());
    assert!(back.bodies().is_empty() && back.tick() == 0);
    assert!(matches!(
        s.world.restore(&PhysicsSnapshot::default()),
        Err(PhysicsError::SnapshotMismatch)
    ));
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

/// The spec's rollback row: take this tick's states of 2,000 bodies in memory and restore another
/// tick's, as a rollback does, so every backend setter writes.
#[test]
#[ignore = "a benchmark"]
fn bench_snapshot_restore() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = bench_world();
    let jobs = JobSystem::new(0);
    let filter = PhysicsSnapshotFilter::moving();
    let earlier = world.snapshot_filtered(&filter).unwrap();
    for _ in 0..10 {
        world.step(&jobs, 1.0 / 60.0);
    }
    let later = world.snapshot_filtered(&filter).unwrap();
    let mut snapshot = PhysicsSnapshot::default();
    let mut flip = false;
    measure("euc_physics::bench_snapshot_restore", || {
        world
            .snapshot_filtered_into(&filter, &mut snapshot)
            .unwrap();
        flip = !flip;
        world.restore(if flip { &earlier } else { &later }).unwrap();
        snapshot.tick()
    });
}

/// The same with 2,000 boxes in stacks of four, all awake, without regions and over the corner of four: what touches is in the
/// snapshots of the in-house step.
#[test]
#[ignore = "a benchmark"]
fn bench_snapshot_restore_in_contact() {
    let _alone = euc_verify_harness::bench::exclusive();
    let grid = RegionGrid::new(wp(-128.0, 0.0, -128.0), 128.0).unwrap();
    // The last has the bodies that one client may predict, a stack on each side of the edges.
    for (regions, count, name) in [
        (None, 2_000, "in_contact"),
        (Some(grid), 2_000, "in_contact_in_regions"),
        (Some(grid), 64, "64_in_contact_in_regions"),
    ] {
        let mut world = PhysicsWorld::new(PhysicsWorldDesc {
            regions,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let floor = world
            .create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0)))
            .unwrap();
        let slab = ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0));
        world
            .attach_collider(floor, &ColliderDesc::new(slab))
            .unwrap();
        // Stacks of four over a square, round the middle.
        let wide = if count == 64 { 4 } else { 25 };
        let long = count / (4 * wide);
        for i in 0..count {
            let (x, z) = (f64::from(i / 4 % wide), f64::from(i / (4 * wide)));
            let body = BodyDesc {
                can_sleep: false,
                ..BodyDesc::dynamic(wp(
                    (x - f64::from(wide / 2)) * 2.0,
                    0.4 + 0.8 * f64::from(i % 4),
                    (z - f64::from(long / 2)) * 2.0,
                ))
            };
            let body = world.create_body(&body).unwrap();
            let cube = ShapeRef::cuboid(Vec3::new(0.4, 0.4, 0.4));
            world
                .attach_collider(body, &ColliderDesc::new(cube))
                .unwrap();
        }
        let jobs = JobSystem::new(0);
        let filter = PhysicsSnapshotFilter::moving();
        (0..30).for_each(|_| world.step(&jobs, 1.0 / 60.0));
        let earlier = world.snapshot_filtered(&filter).unwrap();
        (0..10).for_each(|_| world.step(&jobs, 1.0 / 60.0));
        let later = world.snapshot_filtered(&filter).unwrap();
        let mut snapshot = PhysicsSnapshot::default();
        let mut flip = false;
        measure(
            &format!("euc_physics::bench_snapshot_restore_{name}"),
            || {
                world
                    .snapshot_filtered_into(&filter, &mut snapshot)
                    .unwrap();
                flip = !flip;
                world.restore(if flip { &earlier } else { &later }).unwrap();
                snapshot.tick()
            },
        );
    }
}

/// The same through the binary format, as a replay or repro bundle would: this tick's states
/// written, and another tick's read back and restored.
#[test]
#[ignore = "a benchmark"]
fn bench_snapshot_restore_bytes() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = bench_world();
    let jobs = JobSystem::new(0);
    let filter = PhysicsSnapshotFilter::moving();
    let earlier = world.snapshot_filtered(&filter).unwrap().to_bytes();
    for _ in 0..10 {
        world.step(&jobs, 1.0 / 60.0);
    }
    let later = world.snapshot_filtered(&filter).unwrap().to_bytes();
    let (mut taken, mut bytes, mut read) = (
        PhysicsSnapshot::default(),
        Vec::new(),
        PhysicsSnapshot::default(),
    );
    let mut flip = false;
    measure("euc_physics::bench_snapshot_restore_bytes", || {
        world.snapshot_filtered_into(&filter, &mut taken).unwrap();
        taken.to_bytes_into(&mut bytes);
        flip = !flip;
        read.read_bytes(if flip { &earlier } else { &later })
            .unwrap();
        world.restore(&read).unwrap();
        bytes.len()
    });
}

/// The bit-exact path: the full in-memory snapshot, taken and restored.
#[test]
#[ignore = "a benchmark"]
fn bench_full_snapshot_restore() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = bench_world();
    measure("euc_physics::bench_full_snapshot_restore", || {
        let snapshot = world.snapshot();
        world.restore(&snapshot).unwrap();
        snapshot.tick()
    });
}

/// NETC-24: a body-state snapshot naming a body that is gone since is refused whole by
/// `restore`, and `restore_present` restores every body still here and counts the one left out.
#[test]
fn restore_present_leaves_out_a_body_that_is_gone() {
    let jobs = JobSystem::new(0);
    let mut s = scene();
    run(&mut s, &jobs, 0, 30, &PhysicsSnapshotFilter::all());
    let filter = PhysicsSnapshotFilter::only([s.faller, s.sleeper]);
    let at_30 = s.world.snapshot_filtered(&filter).unwrap();
    let want: Vec<BodyState> = at_30
        .bodies()
        .into_iter()
        .filter(|b| b.handle == s.faller)
        .collect();
    run(&mut s, &jobs, 30, 20, &PhysicsSnapshotFilter::all());
    s.world.destroy_body(s.sleeper).unwrap();
    assert!(
        s.world.restore(&at_30).is_err(),
        "a whole restore is refused"
    );
    let mut present = PhysicsSnapshot::default();
    assert_eq!(s.world.restore_present(&at_30, &mut present), Ok(1));
    let now = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::only([s.faller]))
        .unwrap()
        .bodies();
    assert_eq!(now, want, "the body still here is back at its state then");
    assert_eq!(s.world.tick(), 30);
    // Nothing is gone: the same as `restore`.
    let at_30 = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::only([s.faller]))
        .unwrap();
    assert_eq!(s.world.restore_present(&at_30, &mut present), Ok(0));
}
