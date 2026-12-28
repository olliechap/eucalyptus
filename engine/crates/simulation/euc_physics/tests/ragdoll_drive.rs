//! Ragdoll drives (PHYS-12b): joints that follow a pose within a tolerance, go limp, hold their
//! limits, sleep, replay bit for bit, and work across the regions of a grid world.

#[path = "support/humanoid.rs"]
mod humanoid;

use euc_kernel::JobSystem;
use euc_math::{Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use humanoid::{humanoid, placed, wp};

const DT: f64 = 1.0 / 60.0;
const FAR: f64 = 150_000.0;

/// The angle of the turn from `a` to `b`.
fn angle(a: Quat, b: Quat) -> f32 {
    let dot = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w).abs();
    let d = Quat {
        x: a.w * b.x - a.x * b.w - a.y * b.z + a.z * b.y,
        y: a.w * b.y + a.x * b.z - a.y * b.w - a.z * b.x,
        z: a.w * b.z - a.x * b.y + a.y * b.x - a.z * b.w,
        w: 0.0,
    };
    2.0 * (d.x * d.x + d.y * d.y + d.z * d.z).sqrt().atan2(dot)
}

fn turn(x: f32, y: f32, z: f32, by: f32) -> Quat {
    Quat::from_axis_angle(Vec3::new(x, y, z).normalize_or_zero(), by)
}

/// A pose with every joint away from rest and inside its limits, turned about mixed axes.
/// `s` from -1 to 1 swings it through rest to its mirror.
fn posed(s: f32) -> Vec<Quat> {
    vec![
        Quat::IDENTITY,
        turn(1.0, 0.3, 0.0, 0.3 * s),
        turn(0.2, 1.0, 0.1, 0.4 * s),
        turn(1.0, 0.0, 0.6, 0.9 * s),
        turn(-1.0, 0.2, 0.5, 0.9 * s),
        turn(1.0, 0.0, 0.2, 0.6 * s),
        turn(1.0, 0.0, 0.0, 0.04 * s),
        turn(-1.0, 0.0, 0.2, 0.6 * s),
        turn(1.0, 0.0, 0.0, 0.04 * s),
    ]
}

fn desc_of(regions: Option<f64>, origin: WorldPos) -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        origin,
        regions: regions.map(|s| RegionGrid::new(wp(FAR, 0.0, FAR), s).unwrap()),
        ..PhysicsWorldDesc::default()
    }
}

fn plain() -> PhysicsWorld {
    PhysicsWorld::new(desc_of(None, WorldPos::ORIGIN)).unwrap()
}

/// 256 m regions with a corner 150 km out, so `x = FAR` is a seam.
fn grid() -> PhysicsWorld {
    PhysicsWorld::new(desc_of(Some(256.0), WorldPos::ORIGIN)).unwrap()
}

fn floor(w: &mut PhysicsWorld, at: WorldPos) {
    let b = w
        .create_body(&BodyDesc::fixed(at.offset(Vec3::new(0.0, -0.5, 0.0))))
        .unwrap();
    w.attach_collider(
        b,
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(40.0, 0.5, 40.0))),
    )
    .unwrap();
}

/// A humanoid at `p` whose pelvis is fixed to the world.
fn hung(w: &mut PhysicsWorld, desc: &RagdollDesc, p: WorldPos) -> Ragdoll {
    let doll = w
        .spawn_ragdoll(desc, &placed(desc, p.0.x, p.0.y, p.0.z, 0.0), &[])
        .unwrap();
    let pelvis = w.body_pose(doll.bodies[0]).unwrap().0;
    w.create_joint(&JointDesc {
        frame_b: Transform {
            translation: pelvis.relative_to(w.origin()),
            ..Transform::IDENTITY
        },
        ..JointDesc::new(doll.bodies[0], None, JointKind::Fixed)
    })
    .unwrap();
    doll
}

fn local(w: &PhysicsWorld, doll: &Ragdoll) -> RagdollPose {
    let mut out = RagdollPose::default();
    w.ragdoll_local_pose(doll, &mut out).unwrap();
    out
}

/// The farthest any driven joint is from its target.
fn error(w: &PhysicsWorld, doll: &Ragdoll, targets: &[Quat]) -> f32 {
    local(w, doll)
        .rotations
        .iter()
        .zip(targets)
        .skip(1)
        .map(|(a, b)| angle(*a, *b))
        .fold(0.0, f32::max)
}

/// The farthest any child is from where its parent holds it.
fn gap(w: &PhysicsWorld, desc: &RagdollDesc, doll: &Ragdoll) -> f32 {
    let mut worst: f32 = 0.0;
    for (i, bone) in desc.bones.iter().enumerate() {
        let Some(p) = bone.parent else { continue };
        let (pp, pr) = w.body_pose(doll.bodies[p]).unwrap();
        let hung = bone.rest.translation - desc.bones[p].rest.translation;
        let at = w.body_pose(doll.bodies[i]).unwrap().0;
        worst = worst.max(at.relative_to(pp.offset(pr.rotate(hung))).length());
    }
    worst
}

#[test]
fn a_driven_ragdoll_holds_a_pose_against_gravity() {
    let mut w = plain();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
    let targets = posed(1.0);
    let mut settled = 0.0f32;
    for tick in 0..120 {
        w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        w.step(&jobs, DT);
        if tick >= 30 {
            settled = settled.max(error(&w, &doll, &targets));
        }
    }
    eprintln!("held pose: {settled} rad, gap {}", gap(&w, &desc, &doll));
    assert!(settled < 0.05, "a joint is {settled} rad off after 0.5 s");
    // The targets hold with no further calls.
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    assert!(error(&w, &doll, &targets) < 0.05);
}

#[test]
fn a_driven_ragdoll_follows_a_moving_pose() {
    let mut w = plain();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
    let mut worst = 0.0f32;
    for tick in 0..240 {
        // One full swing a second: up to 5.7 rad/s at the shoulders.
        let targets = posed((tick as f32 / 60.0 * std::f32::consts::TAU).sin());
        w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        w.step(&jobs, DT);
        if tick >= 60 {
            worst = worst.max(error(&w, &doll, &targets));
        }
    }
    eprintln!("moving pose: {worst} rad, gap {}", gap(&w, &desc, &doll));
    assert!(worst < 0.25, "a joint fell {worst} rad behind");
}

#[test]
fn strength_sets_how_far_a_ragdoll_sags_and_zero_is_limp() {
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let targets = posed(1.0);
    let run = |strength: Option<f32>| {
        let mut w = plain();
        let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
        if strength == Some(0.0) {
            // Limp again after a drive, not just never driven.
            w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        }
        if let Some(s) = strength {
            w.set_ragdoll_drive_targets(&doll, &targets, s).unwrap();
        }
        for _ in 0..180 {
            w.step(&jobs, DT);
        }
        (error(&w, &doll, &targets), w.state_hash())
    };
    let (full, weak, limp) = (run(Some(1.0)).0, run(Some(0.1)).0, run(Some(0.0)));
    eprintln!("sag: full {full}, a tenth {weak}, limp {}", limp.0);
    assert!(full < weak && weak < limp.0, "{full}, {weak}, {}", limp.0);
    assert!(limp.0 > 0.3);
    assert_eq!(limp.1, run(None).1, "limp is an undriven ragdoll");
}

#[test]
fn drives_add_no_momentum() {
    // In free flight without gravity the springs only turn the ragdoll's parts against each
    // other.
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        gravity: Vec3::ZERO,
        ..desc_of(None, WorldPos::ORIGIN)
    })
    .unwrap();
    let jobs = JobSystem::new(0);
    let mut desc = humanoid();
    (desc.linear_damping, desc.angular_damping) = (0.0, 0.0);
    let doll = w
        .spawn_ragdoll(&desc, &placed(&desc, 0.0, 0.0, 0.0, 0.0), &[])
        .unwrap();
    let mass: f32 = desc.bones.iter().map(|b| b.mass).sum();
    let targets = posed(1.0);
    let mut worst = 0.0f32;
    for _ in 0..120 {
        w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        w.step(&jobs, DT);
        let mut p = Vec3::ZERO;
        for (b, bone) in doll.bodies.iter().zip(&desc.bones) {
            p += w.body_velocity(*b).unwrap().0 * bone.mass;
        }
        worst = worst.max(p.length() / mass);
    }
    eprintln!("drift {worst} m/s, error {}", error(&w, &doll, &targets));
    assert!(worst < 1e-3, "the drive pushed the ragdoll to {worst} m/s");
    assert!(error(&w, &doll, &targets) < 0.02);
}

#[test]
fn a_target_outside_the_limits_rests_at_them() {
    let mut w = plain();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
    let mut targets = vec![Quat::IDENTITY; doll.bodies.len()];
    // The left knee allows 0.05 rad; the right thigh 0.9.
    targets[6] = turn(1.0, 0.0, 0.0, 1.5);
    targets[7] = turn(1.0, 0.0, 0.0, 2.5);
    w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
    let (mut snap, mut rest) = (0.0f32, [0.0f32; 2]);
    for tick in 0..180 {
        w.step(&jobs, DT);
        let pose = local(&w, &doll);
        let past = [(6, 0.05), (7, 0.9)].map(|(i, l)| angle(pose.rotations[i], targets[0]) - l);
        snap = snap.max(past[0]).max(past[1]);
        if tick >= 60 {
            rest = [rest[0].max(past[0].abs()), rest[1].max(past[1].abs())];
        }
    }
    eprintln!("past the limits by {snap} rad on the way, {rest:?} rad from them at rest");
    assert!(
        rest.iter().all(|o| *o < 0.03),
        "{rest:?} rad from the limits"
    );
    // On the way the leg swings through the limit: the backend's limits give at speed, driven
    // or not. Springs toward 2.5 rad itself took it 0.54 rad past.
    let most = match PhysicsWorldDesc::default().in_house_step {
        true => 0.05,
        false => 0.25,
    };
    assert!(snap < most, "past the limits by {snap}");
}

#[test]
fn a_held_pose_sleeps_and_a_new_one_wakes_it() {
    for (mut w, p) in [
        (plain(), wp(0.0, 0.0, 0.0)),
        (grid(), wp(FAR - 0.1, 0.0, FAR + 90.0)),
    ] {
        let jobs = JobSystem::new(0);
        let desc = humanoid();
        floor(&mut w, p);
        let doll = hung(&mut w, &desc, p.offset(Vec3::new(0.0, 1.0, 0.0)));
        let targets = posed(1.0);
        let mut slept = None;
        for tick in 0..600 {
            w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
            w.step(&jobs, DT);
            if w.ragdoll_asleep(&doll) {
                slept = Some(tick);
                break;
            }
        }
        assert!(slept.is_some(), "a held pose never slept");
        // The same targets again change nothing; others wake it and are reached.
        w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        assert!(w.ragdoll_asleep(&doll));
        let other = posed(-0.5);
        w.set_ragdoll_drive_targets(&doll, &other, 1.0).unwrap();
        assert!(!w.ragdoll_asleep(&doll));
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        assert!(error(&w, &doll, &other) < 0.05);
    }
}

#[test]
fn a_ragdolls_own_pose_as_targets_holds_it() {
    let mut w = plain();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
    w.set_velocity(doll.bodies[3], Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO)
        .unwrap();
    for _ in 0..15 {
        w.step(&jobs, DT);
    }
    let pose = local(&w, &doll);
    let (root, turned) = w.body_pose(doll.bodies[0]).unwrap();
    assert_eq!((pose.position, pose.rotations[0]), (root, turned));
    // The rotations rebuild every body's own.
    let mut world: Vec<Quat> = Vec::new();
    for (i, p) in doll.parents.iter().enumerate() {
        let q = match p {
            Some(p) => world[*p] * pose.rotations[i],
            None => pose.rotations[i],
        };
        assert!(angle(q, w.body_pose(doll.bodies[i]).unwrap().1) < 1e-3);
        world.push(q);
    }
    w.set_ragdoll_drive_targets(&doll, &pose.rotations, 1.0)
        .unwrap();
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    let off = error(&w, &doll, &pose.rotations);
    assert!(off < 0.05, "{off}");
}

#[test]
fn a_limp_ragdoll_is_driven_back_to_an_animated_pose_without_a_jump() {
    // Blending out: the drive's strength rises over half a second while the animation plays on.
    // When it ends the ragdoll is on the animation, and no joint snapped there.
    let mut w = plain();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
    for _ in 0..120 {
        w.step(&jobs, DT);
    }
    let animated = |t: usize| posed(0.8 + 0.2 * (t as f32 / 60.0 * 3.0).sin());
    let before = error(&w, &doll, &animated(0));
    let mut last = local(&w, &doll);
    let mut jump = 0.0f32;
    for t in 0..45 {
        let strength = ((t + 1) as f32 / 30.0).min(1.0);
        w.set_ragdoll_drive_targets(&doll, &animated(t), strength * strength)
            .unwrap();
        w.step(&jobs, DT);
        let now = local(&w, &doll);
        for (a, b) in last.rotations.iter().zip(&now.rotations) {
            jump = jump.max(angle(*a, *b));
        }
        last = now;
    }
    let after = error(&w, &doll, &animated(44));
    eprintln!("blend-out: {before} rad to {after} rad, at most {jump} rad a tick");
    assert!(before > 0.5, "{before}");
    assert!(after < 0.06, "{after}");
    assert!(jump < 0.2, "a joint turned {jump} rad in one tick");
}

#[test]
fn bad_drives_are_refused_and_change_nothing() {
    let mut w = plain();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let poses = placed(&desc, 0.0, 5.0, 0.0, 0.0);
    for (hz, ratio) in [
        (0.0, 1.0),
        (f32::NAN, 1.0),
        (MAX_RAGDOLL_DRIVE_HZ * 1.01, 1.0),
        (12.0, -0.1),
        (12.0, f32::NAN),
    ] {
        let mut bad = desc.clone();
        bad.drive = RagdollDrive {
            frequency_hz: hz,
            damping_ratio: ratio,
        };
        assert!(w.spawn_ragdoll(&bad, &poses, &[]).is_err(), "{hz} {ratio}");
    }
    let doll = hung(&mut w, &desc, wp(0.0, 5.0, 0.0));
    let good = posed(1.0);
    w.set_ragdoll_drive_targets(&doll, &good, 0.5).unwrap();
    let snap = w.snapshot();
    let mut nan = posed(-1.0);
    nan[8].x = f32::NAN;
    let mut zero = posed(-1.0);
    zero[8] = Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };
    let other = posed(-1.0);
    for (targets, strength) in [
        (&other[..8], 1.0),
        (&nan[..], 1.0),
        (&zero[..], 1.0),
        (&other[..], -0.1),
        (&other[..], 1.1),
        (&other[..], f32::NAN),
    ] {
        assert!(matches!(
            w.set_ragdoll_drive_targets(&doll, targets, strength),
            Err(PhysicsError::InvalidValue(_))
        ));
    }
    let run = |w: &mut PhysicsWorld| {
        for _ in 0..30 {
            w.step(&jobs, DT);
        }
        w.state_hash()
    };
    let refused = run(&mut w);
    w.restore(&snap).unwrap();
    assert_eq!(run(&mut w), refused);
    // A ragdoll with a joint gone, and one gone altogether.
    w.destroy_joint(doll.joints[7]).unwrap();
    assert!(matches!(
        w.set_ragdoll_drive_targets(&doll, &other, 1.0),
        Err(PhysicsError::StaleHandle(_))
    ));
    w.destroy_ragdoll(&doll);
    assert!(w.set_ragdoll_drive_targets(&doll, &good, 1.0).is_err());
    assert!(w
        .ragdoll_local_pose(&doll, &mut RagdollPose::default())
        .is_err());
}

// ------------------------------------------------------------------ determinism

/// Six driven ragdolls dropped in a heap over `p`, each tick's targets and strengths differing.
struct Heap {
    w: PhysicsWorld,
    dolls: Vec<Ragdoll>,
}

impl Heap {
    fn new(mut w: PhysicsWorld, p: WorldPos) -> Self {
        floor(&mut w, p);
        let desc = humanoid();
        let dolls = (0..6)
            .map(|i| {
                let (x, y) = (f64::from(i % 3) * 0.5 - 0.5, 0.2 + f64::from(i / 3) * 1.9);
                let poses = placed(&desc, p.0.x + x, p.0.y + y, p.0.z, i as f32 * 1.1);
                w.spawn_ragdoll(&desc, &poses, &[]).unwrap()
            })
            .collect();
        Self { w, dolls }
    }

    fn drive(&mut self, tick: u64) {
        for (i, d) in self.dolls.iter().enumerate() {
            let phase = tick as f32 * 0.07 + i as f32;
            let strength = if (tick + i as u64 * 13) % 90 < 20 {
                0.0
            } else {
                0.25 * (1 + i % 4) as f32
            };
            self.w
                .set_ragdoll_drive_targets(d, &posed(phase.sin()), strength)
                .unwrap();
        }
    }

    fn run(&mut self, jobs: &JobSystem, ticks: std::ops::Range<u64>) -> Vec<u64> {
        ticks
            .map(|t| {
                self.drive(t);
                self.w.step(jobs, DT);
                self.w.state_hash()
            })
            .collect()
    }
}

#[test]
fn driven_ragdolls_replay_bit_for_bit() {
    let scenes: [fn() -> Heap; 2] = [
        || Heap::new(plain(), wp(0.0, 0.0, 0.0)),
        || Heap::new(grid(), wp(FAR, 0.0, FAR + 90.0)),
    ];
    for scene in scenes {
        let mut first: Option<Vec<u64>> = None;
        for workers in [0, 1, 3] {
            let jobs = JobSystem::new(workers);
            let mut h = scene();
            let mut hashes = h.run(&jobs, 0..120);
            let snap = h.w.snapshot();
            let rest = h.run(&jobs, 120..300);
            // A full snapshot keeps the drives too: the same targets give the same bits.
            h.w.restore(&snap).unwrap();
            assert_eq!(h.run(&jobs, 120..300), rest, "after a restore");
            hashes.extend(rest);
            match &first {
                Some(f) => assert_eq!(f, &hashes, "with {workers} workers"),
                None => {
                    eprintln!("last hash {:016x}", hashes[299]);
                    first = Some(hashes);
                }
            }
        }
    }
}

#[test]
fn a_full_snapshot_restores_the_drive() {
    let jobs = JobSystem::new(0);
    let mut w = plain();
    let doll = hung(&mut w, &humanoid(), wp(0.0, 5.0, 0.0));
    w.set_ragdoll_drive_targets(&doll, &posed(1.0), 1.0)
        .unwrap();
    let snap = w.snapshot();
    let run = |w: &mut PhysicsWorld| {
        for _ in 0..30 {
            w.step(&jobs, DT);
        }
        w.state_hash()
    };
    let first = run(&mut w);
    w.set_ragdoll_drive_targets(&doll, &posed(-1.0), 0.3)
        .unwrap();
    w.restore(&snap).unwrap();
    assert_eq!(run(&mut w), first);
}

#[test]
fn resimulation_from_a_body_state_replays_when_given_its_targets_again() {
    // Bodies in contact do not replay from a body state (their contact impulses are not in it),
    // so the ragdoll's own bones pass through each other here.
    let layer = CollisionLayer::new(1).unwrap();
    for (grid, x) in [(None, 0.0), (Some(256.0), FAR - 2.0)] {
        let mut d = desc_of(grid, WorldPos::ORIGIN);
        d.matrix.set(layer, layer, false);
        let mut w = PhysicsWorld::new(d).unwrap();
        let jobs = JobSystem::new(0);
        let mut desc = humanoid();
        desc.layer = layer;
        let poses = placed(&desc, x, 50.0, x + 90.0, 0.4);
        let doll = w
            .spawn_ragdoll(
                &desc,
                &poses,
                &vec![(Vec3::new(15.0, 3.0, 0.0), Vec3::Y); 9],
            )
            .unwrap();
        let run = |w: &mut PhysicsWorld, from: u32| -> Vec<u64> {
            (from..from + 30)
                .map(|t| {
                    w.set_ragdoll_drive_targets(&doll, &posed((t as f32 * 0.1).sin()), 0.8)
                        .unwrap();
                    w.step(&jobs, DT);
                    w.state_hash()
                })
                .collect()
        };
        run(&mut w, 0);
        let snap = w
            .snapshot_filtered(&PhysicsSnapshotFilter::default())
            .unwrap();
        let first = run(&mut w, 30);
        w.restore(&snap).unwrap();
        assert_eq!(run(&mut w, 30), first);
    }
}

// ----------------------------------------------------------------- grid worlds

/// A driven ragdoll thrown over a seam with a moving pose: how far behind its joints fell, how
/// far they opened, and where its pelvis went.
fn thrown(mut w: PhysicsWorld, x: f64) -> (PhysicsWorld, Ragdoll, f32, f32, Vec<WorldPos>) {
    let jobs = JobSystem::new(1);
    let desc = humanoid();
    let start = wp(FAR + x, 60.0, FAR + 90.0);
    let toward = if x < 0.0 { 20.0 } else { -20.0 };
    let doll = w
        .spawn_ragdoll(
            &desc,
            &placed(&desc, start.0.x, start.0.y, start.0.z, 0.3),
            &vec![(Vec3::new(toward, 8.0, 0.0), Vec3::ZERO); 9],
        )
        .unwrap();
    let (mut behind, mut open, mut path) = (0.0f32, 0.0f32, Vec::new());
    for t in 0..180 {
        let targets = posed((t as f32 / 60.0 * std::f32::consts::TAU).sin());
        w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        w.step(&jobs, DT);
        if t >= 30 {
            behind = behind.max(error(&w, &doll, &targets));
        }
        open = open.max(gap(&w, &desc, &doll));
        path.push(w.body_pose(doll.bodies[0]).unwrap().0);
    }
    (w, doll, behind, open, path)
}

#[test]
fn a_driven_ragdoll_follows_its_pose_over_a_seam() {
    for x in [-20.0, 20.0] {
        // The same throw in a world of one region is the reference.
        let one = PhysicsWorld::new(desc_of(None, wp(FAR, 0.0, FAR + 90.0))).unwrap();
        let (_, _, ref_behind, _, ref_path) = thrown(one, x);
        let (mut w, doll, behind, open, path) = thrown(grid(), x);
        assert!(w.stats().transfers >= 9, "{:?}", w.stats());
        let home = w.body_region(doll.bodies[0]);
        assert!(doll.bodies.iter().all(|b| w.body_region(*b) == home));
        let off = path
            .iter()
            .zip(&ref_path)
            .map(|(a, b)| a.distance(*b))
            .fold(0.0, f64::max);
        eprintln!(
            "from {x}: {behind} rad behind (one region {ref_behind}), open {open} m, \
             {off} m from one region"
        );
        assert!(behind < 0.25, "{behind}");
        assert!((behind - ref_behind).abs() < 0.01);
        assert!(open < 0.01, "{open}");
        assert!(off < 0.02, "{off}");
        // Its handles still take new targets where it is now.
        let jobs = JobSystem::new(0);
        let still = posed(-1.0);
        w.set_ragdoll_drive_targets(&doll, &still, 1.0).unwrap();
        for _ in 0..30 {
            w.step(&jobs, DT);
        }
        assert!(error(&w, &doll, &still) < 0.05);
    }
}

#[test]
fn a_ragdoll_hung_on_a_seam_holds_its_pose() {
    // Its left and right sides are in different regions' cores.
    let jobs = JobSystem::new(1);
    let mut w = grid();
    let desc = humanoid();
    let doll = hung(&mut w, &desc, wp(FAR, 5.0, FAR + 90.0));
    let targets = posed(1.0);
    for _ in 0..120 {
        w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        w.step(&jobs, DT);
    }
    let off = error(&w, &doll, &targets);
    assert!(off < 0.05, "{off}");
}

#[test]
fn targets_given_once_cross_a_seam_with_the_ragdoll() {
    let jobs = JobSystem::new(1);
    let mut w = grid();
    let desc = humanoid();
    let doll = w
        .spawn_ragdoll(
            &desc,
            &placed(&desc, FAR - 20.0, 60.0, FAR + 90.0, 0.3),
            &vec![(Vec3::new(20.0, 8.0, 0.0), Vec3::ZERO); 9],
        )
        .unwrap();
    let home = w.body_region(doll.bodies[0]);
    let targets = posed(1.0);
    w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
    for _ in 0..120 {
        w.step(&jobs, DT);
    }
    assert_ne!(w.body_region(doll.bodies[0]), home);
    assert!(error(&w, &doll, &targets) < 0.02);
    // In free flight nothing pulls on the pose, so knock an arm out of it: the drive, which
    // crossed with its joint, brings it back.
    let (v, _) = w.body_velocity(doll.bodies[3]).unwrap();
    w.set_velocity(doll.bodies[3], v, Vec3::new(0.0, 0.0, 60.0))
        .unwrap();
    let mut knocked = 0.0f32;
    for _ in 0..40 {
        w.step(&jobs, DT);
        knocked = knocked.max(error(&w, &doll, &targets));
    }
    let off = error(&w, &doll, &targets);
    eprintln!("knocked {knocked} rad off, back to {off} rad");
    assert!(knocked > 0.05, "{knocked}");
    assert!(off < 0.02, "{off}");
}
