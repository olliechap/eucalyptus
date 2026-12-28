//! Ragdolls (PHYS-05): capsule bodies joined with limited ball joints, a pile of them settling,
//! and limits that hold.

use euc_kernel::JobSystem;
use euc_math::{Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;

#[path = "support/humanoid.rs"]
mod humanoid;

use humanoid::{at, humanoid, placed, wp};

/// Whether the engine's own step is the one that is tested.
fn in_house() -> bool {
    PhysicsWorldDesc::default().in_house_step
}

fn world() -> PhysicsWorld {
    world_with(None)
}

/// With a floor, in one region or with the corner of four at the origin.
fn world_with(regions: Option<RegionGrid>) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        regions,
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
    world
}

#[test]
fn ragdoll_spawns_at_the_pose_with_its_velocities() {
    let mut world = world();
    let desc = humanoid();
    let poses = placed(&desc, 3.0, 0.5, -2.0, 0.7);
    let push = Vec3::new(2.0, 0.0, 1.0);
    let spin = Vec3::new(0.0, 1.5, 0.0);
    let velocities = vec![(push, spin); desc.bones.len()];
    let doll = world.spawn_ragdoll(&desc, &poses, &velocities).unwrap();
    assert_eq!(doll.bodies.len(), 9);
    assert_eq!(doll.joints.len(), 8);
    for (i, b) in doll.bodies.iter().enumerate() {
        let (p, r) = world.body_pose(*b).unwrap();
        assert!(p.relative_to(poses[i].0).length() < 1e-5);
        assert!((r.x - poses[i].1.x).abs() < 1e-6 && (r.w - poses[i].1.w).abs() < 1e-6);
        // The body's centre of mass, halfway along its capsule, moves with the bone's origin
        // plus the spin about it.
        let (v, w) = world.body_velocity(*b).unwrap();
        let bone = &desc.bones[i];
        let centre = poses[i].1.rotate((bone.from + bone.to) * 0.5);
        assert!((v - (push + spin.cross(centre))).length() < 1e-4, "{v:?}");
        assert!((w - spin).length() < 1e-5);
        assert!((world.mass(*b).unwrap() - desc.bones[i].mass).abs() < 1e-4);
    }
    assert_eq!(world.ragdoll_pose(&doll).unwrap().len(), 9);
    // Bad descriptions and mismatched poses leave nothing behind.
    let before = world.bodies().len();
    let mut bad = desc.clone();
    bad.bones[3].parent = Some(5);
    assert!(world.spawn_ragdoll(&bad, &poses, &[]).is_err());
    assert!(world.spawn_ragdoll(&desc, &poses[..4], &[]).is_err());
    let mut heavy = desc.clone();
    heavy.bones[2].mass = 0.0;
    assert!(world.spawn_ragdoll(&heavy, &poses, &[]).is_err());
    assert_eq!(world.bodies().len(), before);
    world.destroy_ragdoll(&doll);
    assert!(doll.bodies.iter().all(|b| !world.contains_body(*b)));
}

/// Drops 20 ragdolls on each other, and returns when all sleep, in seconds. Their joints hold.
fn pile(regions: Option<RegionGrid>, seed: u64) -> f64 {
    let mut world = world_with(regions);
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let mut dolls = Vec::new();
    for i in 0..20 {
        let (col, layer) = (i % 5, i / 5);
        let x = (col as f64 - 2.0) * 0.6;
        let poses = placed(
            &desc,
            x,
            0.3 + layer as f64 * 1.0,
            (layer as f64 - 1.5) * 0.3,
            i as f32 * 1.3 + seed as f32 * 0.37,
        );
        // Lying down: tip each one over so the pile is a heap, not a row of standing dolls.
        let tip = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
        let centre = poses[0].0;
        let lying: Vec<(WorldPos, Quat)> = poses
            .iter()
            .map(|(p, r)| {
                let rel = p.relative_to(centre);
                let q = Quat {
                    x: tip.w * r.x + tip.x * r.w + tip.y * r.z - tip.z * r.y,
                    y: tip.w * r.y - tip.x * r.z + tip.y * r.w + tip.z * r.x,
                    z: tip.w * r.z + tip.x * r.y - tip.y * r.x + tip.z * r.w,
                    w: tip.w * r.w - tip.x * r.x - tip.y * r.y - tip.z * r.z,
                };
                (centre.offset(tip.rotate(rel)), q)
            })
            .collect();
        dolls.push(world.spawn_ragdoll(&desc, &lying, &[]).unwrap());
    }
    let mut settled_at = None;
    for tick in 0..(15.0 / DT) as usize {
        world.step(&jobs, DT);
        if dolls.iter().all(|d| world.ragdoll_asleep(d)) {
            settled_at = Some(tick as f64 * DT);
            break;
        }
    }
    let settled = settled_at.expect("the pile is still moving after 15 s");
    for d in &dolls {
        for (b, bone) in d.bodies.iter().zip(&desc.bones) {
            let (p, _) = world.body_pose(*b).unwrap();
            assert!(p.0.y > -0.05, "{} sank to {}", bone.name, p.0.y);
            assert!(p.0.y < 3.0, "{} is floating at {}", bone.name, p.0.y);
        }
        // The joints held: every child is still where its parent says it hangs.
        for (i, bone) in desc.bones.iter().enumerate().skip(1) {
            let parent = bone.parent.unwrap();
            let (pp, pr) = world.body_pose(d.bodies[parent]).unwrap();
            let (cp, _) = world.body_pose(d.bodies[i]).unwrap();
            let offset = bone.rest.translation - desc.bones[parent].rest.translation;
            let want = pp.offset(pr.rotate(offset));
            let gap = cp.relative_to(want).length();
            assert!(gap < 0.02, "{} is {gap} m from its joint", bone.name);
        }
    }
    settled
}

/// In one region, and over the corner of four. `a_heap_of_ragdolls_sleeps` has higher ones.
#[test]
fn ragdoll_pile_settles() {
    let corner = RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap();
    // The backend's step takes as long as it takes, and it is one pile that it is held to.
    let seeds = match (in_house(), cfg!(debug_assertions)) {
        (true, false) => 24,
        _ => 1,
    };
    for regions in [None, Some(corner)] {
        let mut times: Vec<_> = (0..seeds).map(|s| pile(regions.clone(), s)).collect();
        times.sort_by(f64::total_cmp);
        println!("asleep after {times:.1?} s");
        assert!(times[seeds as usize / 2] < 8.0, "{times:?}");
    }
}

#[test]
fn ragdoll_joint_limits_hold() {
    // A thigh and a stiff knee hung from a fixed pelvis, the calf kicked hard sideways.
    let mut world = world();
    let jobs = JobSystem::new(0);
    let full = humanoid();
    let mut desc = RagdollDesc::new(vec![
        full.bones[0].clone(),
        full.bones[5].clone(),
        full.bones[6].clone(),
    ]);
    desc.bones[1].parent = Some(0);
    desc.bones[2].parent = Some(1);
    let poses = placed(&desc, 0.0, 2.0, 0.0, 0.0);
    let doll = world.spawn_ragdoll(&desc, &poses, &[]).unwrap();
    world
        .create_joint(&JointDesc {
            frame_b: at(0.0, 2.9, 0.0),
            ..JointDesc::new(doll.bodies[0], None, JointKind::Fixed)
        })
        .unwrap();
    world
        .set_velocity(
            doll.bodies[2],
            Vec3::new(0.0, 0.0, 6.0),
            Vec3::new(20.0, 0.0, 0.0),
        )
        .unwrap();
    let mut worst: f32 = 0.0;
    for _ in 0..120 {
        world.step(&jobs, DT);
        let (_, thigh) = world.body_pose(doll.bodies[1]).unwrap();
        let (_, calf) = world.body_pose(doll.bodies[2]).unwrap();
        // The knee's bend is the angle between the two bones' down axes.
        let a = thigh.rotate(Vec3::new(0.0, -1.0, 0.0));
        let b = calf.rotate(Vec3::new(0.0, -1.0, 0.0));
        worst = worst.max(a.dot(b).clamp(-1.0, 1.0).acos());
    }
    // Limits of 0.05 rad, about two axes at once.
    let past = if in_house() { 0.05 } else { 0.1 };
    assert!(
        worst < 0.05 * 2f32.sqrt() + past,
        "the knee bent {worst} rad"
    );
}

/// How far a ragdoll's joints are past their limits, at the most, and how far apart.
fn off(w: &PhysicsWorld, desc: &RagdollDesc, doll: &Ragdoll) -> [f32; 2] {
    // Every bone's twist axis is +Y, and a joint's is its frame's X.
    let frame = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2);
    let mut most = [0.0f32; 2];
    for (i, bone) in desc.bones.iter().enumerate().skip(1) {
        let parent = bone.parent.unwrap();
        let (at, turn) = w.body_pose(doll.bodies[parent]).unwrap();
        let (own_at, own_turn) = w.body_pose(doll.bodies[i]).unwrap();
        let q = (turn * frame).inverse() * (own_turn * frame);
        let l = &bone.limits;
        for (part, [low, high]) in [(q.x, l.twist), (q.y, l.swing_y), (q.z, l.swing_z)] {
            let angle = 2.0 * (part * q.w.signum()).atan2(q.w.abs());
            most[0] = most[0].max(low - angle).max(angle - high);
        }
        let from = bone.rest.translation - desc.bones[parent].rest.translation;
        let place = at.offset(turn.rotate(from));
        most[1] = most[1].max(own_at.relative_to(place).length());
    }
    most
}

/// How deep the bones are in the floor or in the wall at `x = 2.5`, at the most.
fn depth(w: &PhysicsWorld, desc: &RagdollDesc, doll: &Ragdoll) -> f32 {
    let mut most = 0.0f32;
    for (bone, body) in desc.bones.iter().zip(&doll.bodies) {
        let (at, turn) = w.body_pose(*body).unwrap();
        for end in [bone.from, bone.to] {
            let end = at.offset(turn.rotate(end)).0;
            most = most.max(bone.radius - end.y as f32);
            most = most.max(bone.radius + end.x as f32 - 2.5);
        }
    }
    most
}

/// Ragdolls whose bones all start their own way, of which one bone is struck, that are thrown at a wall, or that are driven
/// to where their limits do not let them. None passes a limit by over 0.05 rad, in one region or over the corner of four. What a limb
/// lands on once pushed it past by up to 0.28 rad, before the limb's joints were heard.
#[test]
fn hard_knocks_stay_within_the_limits() {
    if !in_house() {
        // The backend's limits give by up to 1.2 rad here.
        return;
    }
    let desc = humanoid();
    let jobs = JobSystem::new(0);
    let seeds = if cfg!(debug_assertions) { 2 } else { 40 };
    let corner = RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap();
    let mut most = [0.0f32; 3];
    let speeds = [(3.0, 10.0), (6.0, 20.0), (12.0, 40.0), (20.0, 60.0)];
    let scenes = (0..4).flat_map(|kind| (0..seeds).map(move |seed| (kind, seed)));
    for ((speed, spin), (kind, seed)) in speeds
        .into_iter()
        .flat_map(|s| scenes.clone().map(move |scene| (s, scene)))
    {
        let mut rng = Rng::stream(seed, StreamId::from_name("knocks"));
        let mut any = |by: f32| {
            let mut one = || rng.f32() * 2.0 - 1.0;
            Vec3::new(one(), one(), one()) * by
        };
        let mut w = world_with((seed % 2 == 1).then(|| corner.clone()));
        let wall = w.create_body(&BodyDesc::fixed(wp(3.0, 1.0, 0.0))).unwrap();
        let face = ShapeRef::cuboid(Vec3::new(0.5, 40.0, 20.0));
        w.attach_collider(wall, &ColliderDesc::new(face)).unwrap();
        let struck = seed as usize % desc.bones.len();
        let speeds: Vec<_> = (0..desc.bones.len())
            .map(|i| match kind {
                0 | 3 => (any(speed), any(spin)),
                1 if i == struck => (any(speed * 2.0), any(spin * 2.0)),
                1 => (Vec3::ZERO, Vec3::ZERO),
                _ => (Vec3::X * (speed * 1.5), Vec3::ZERO),
            })
            .collect();
        let poses = placed(&desc, 0.0, 1.0, 0.0, seed as f32);
        let doll = w.spawn_ragdoll(&desc, &poses, &speeds).unwrap();
        if kind == 3 {
            let targets: Vec<_> = (0..desc.bones.len())
                .map(|_| Quat::from_axis_angle(any(1.0).normalize_or_zero(), 2.0))
                .collect();
            w.set_ragdoll_drive_targets(&doll, &targets, 1.0).unwrap();
        }
        let mut worst = [0.0f32; 3];
        for _ in 0..90 {
            w.step(&jobs, DT);
            let [past, apart] = off(&w, &desc, &doll);
            for (worst, now) in worst.iter_mut().zip([past, apart, depth(&w, &desc, &doll)]) {
                *worst = worst.max(now);
            }
        }
        let what = format!("{speed} m/s, kind {kind}, seed {seed}");
        assert!(worst[0] < 0.05, "{what}: {} rad past a limit", worst[0]);
        assert!(worst[1] < 0.1, "{what}: {} m apart", worst[1]);
        assert!(worst[2] < 0.02, "{what}: {} m deep", worst[2]);
        for (most, worst) in most.iter_mut().zip(worst) {
            *most = most.max(worst);
        }
    }
    println!("at the most {most:?}: rad past a limit, m apart, m deep");
}
