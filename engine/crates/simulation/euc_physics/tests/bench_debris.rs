//! PHYS-13b's costs: a storm of 20,000 pieces that all move, and what those cost a step once they are frozen, whether they were
//! asleep then or not. `bench_debris_20k` has a row (physics.md). The rest is printed and not logged for the perf gate. Run in
//! release with `--ignored --nocapture`.
// A bench measures wall time.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_kernel::JobSystem;
use euc_math::{DVec3, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::{exclusive, record};

const DT: f64 = 1.0 / 60.0;
const PIECES: usize = 20_000;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn of([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn ms(f: impl FnOnce()) -> f64 {
    let started = Instant::now();
    f();
    started.elapsed().as_secs_f64() * 1000.0
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

/// Chunks of 0.3 m in layers over a floor, `apart` metres from each other, each thrown its own way.
fn storm(count: usize, apart: f64, middle: f64) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let floor = w
        .create_body(&BodyDesc::fixed(at(middle, -1.0, 0.0)))
        .unwrap();
    let ground = ShapeRef::cuboid(Vec3::new(200.0, 1.0, 200.0));
    w.attach_collider(floor, &ColliderDesc::new(ground))
        .unwrap();
    let side = (count as f64 / 4.0).sqrt().ceil() as usize;
    let pieces = (0..count).map(|i| {
        let [x, y, z] = [i % side, i / (side * side), i / side % side].map(|n| n as f64 * apart);
        let half = side as f64 * apart * 0.5;
        let flies = [i * 7 % 13, i * 5 % 11, i * 3 % 17].map(|n| n as f32 * 0.4 - 2.4);
        let body = BodyDesc {
            linear_velocity: of(flies),
            angular_velocity: of(flies) * 2.0,
            ..BodyDesc::dynamic(at(middle + x - half, 0.3 + y, z - half))
        };
        let size = [0.1, 0.15, 0.2].map(|s| s * (0.7 + (i % 5) as f32 * 0.1));
        (body, vec![ColliderDesc::new(ShapeRef::cuboid(of(size)))])
    });
    let pieces: Vec<_> = pieces.collect();
    let list: Vec<_> = pieces.iter().map(|(b, c)| (b.clone(), &c[..])).collect();
    let made = w.create_bodies(&list).unwrap();
    (w, made.into_iter().map(|b| b.body).collect())
}

fn steps(w: &mut PhysicsWorld, jobs: &JobSystem, count: usize) -> f64 {
    median((0..count).map(|_| ms(|| w.step(jobs, DT))).collect())
}

#[test]
#[ignore = "a bench: run it in release"]
fn bench_debris() {
    let _alone = exclusive();
    let workers = JobSystem::new(3);
    let alone = JobSystem::new(0);
    let count = 60;
    // Falling, landing and coming to rest.
    let mut storms = Vec::new();
    for (jobs, name) in [(&alone, "one core"), (&workers, "four")] {
        let (mut w, _) = storm(PIECES, 0.8, 0.0);
        let first: Vec<f64> = (0..count).map(|_| ms(|| w.step(jobs, DT))).collect();
        println!(
            "bench_debris_20k {name}: median {:.2} ms, at tick 60 {:.2}",
            median(first.clone()),
            first[count - 1]
        );
        storms = first;
    }
    record("euc_physics::bench_debris_20k", "ms", &storms);
    // As many as a client's `destruction.max_active_debris` lets move.
    for (jobs, name) in [(&alone, "one core"), (&workers, "four")] {
        let (mut w, _) = storm(1_500, 0.8, 0.0);
        println!(
            "1,500 pieces, {name}: median {:.2} ms",
            steps(&mut w, jobs, count)
        );
    }
    // The same storm on a client that freezes debris when its steps take too long.
    let (mut w, all) = storm(PIECES, 0.8, 0.0);
    let mut lod = DebrisLod::new(4.5, PIECES);
    let (mut moving, mut under) = (PIECES, None);
    for tick in 0..300 {
        let took = ms(|| w.step(&workers, DT));
        if took < 4.5 && under.is_none() {
            under = Some((tick, moving));
        }
        let keep = lod.keep(took as f32, moving);
        if keep < moving {
            moving -= w.freeze_to_count(&all, keep).unwrap().len();
        }
    }
    println!("20,000 frozen past 4.5 ms: under it at (tick, moving) {under:?}, and {moving} move after 300");
    // Frozen as they fly, or once they sleep.
    for wait in [5, 900] {
        let (mut w, all) = storm(PIECES, 0.8, 0.0);
        (0..wait).for_each(|_| w.step(&workers, DT));
        let awake = all
            .iter()
            .filter(|b| w.is_sleeping(**b) != Some(true))
            .count();
        let before = steps(&mut w, &alone, 5);
        // All but ten, and then those as well: a world in which nothing moves ends its steps early.
        let took = ms(|| drop(w.freeze_to_count(&all, 10).unwrap()));
        let next = ms(|| w.step(&alone, DT));
        let let_go = w.unfreeze_bodies(&all[..1], 1).unwrap();
        let frozen = steps(&mut w, &alone, 20);
        w.freeze_to_count(&all, 0).unwrap();
        w.step(&alone, DT);
        let quiet = steps(&mut w, &alone, 20);
        let back = ms(|| drop(w.unfreeze_bodies(&all, 1000).unwrap()));
        println!(
            "{PIECES} pieces, {awake} awake: a step {before:.2} ms; freezing all but ten {took:.2}, the next step {next:.2}, \
             then {frozen:.3} with ten and {} let go, and {quiet:.3} with none; 1,000 let go in {back:.2}",
            let_go.len()
        );
    }
}

/// A joined train 200 m long, that goes on from region to region, with 40,000 frozen pieces about: a step in which it comes to new
/// ground, and any other.
#[test]
#[ignore = "a bench: run it in release"]
fn bench_debris_by_a_long_group() {
    let _alone = exclusive();
    let jobs = JobSystem::new(0);
    for (pieces, aside) in [(0, 0.0), (40_000, 0.0), (40_000, 64.0)] {
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            max_active_bodies: 50_000,
            regions: Some(RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap()),
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let floor = w
            .create_body(&BodyDesc::fixed(at(300.0, -0.5, 32.0)))
            .unwrap();
        let ground = ShapeRef::cuboid(Vec3::new(700.0, 0.5, 32.0));
        w.attach_collider(floor, &ColliderDesc::new(ground))
            .unwrap();
        let mut cars = Vec::new();
        for i in 0..40 {
            let car = w
                .create_body(&BodyDesc::dynamic(at(
                    -300.0 + 5.0 * f64::from(i),
                    0.5,
                    32.0,
                )))
                .unwrap();
            w.attach_collider(car, &ColliderDesc::new(ShapeRef::sphere(0.5)))
                .unwrap();
            cars.push(car);
        }
        let frame = |x| Transform {
            translation: Vec3::new(x, 0.0, 0.0),
            ..Transform::IDENTITY
        };
        for two in cars.windows(2) {
            w.create_joint(&JointDesc {
                frame_a: frame(2.5),
                frame_b: frame(-2.5),
                ..JointDesc::new(two[0], Some(two[1]), JointKind::Spherical)
            })
            .unwrap();
        }
        let chunk = [ColliderDesc::new(ShapeRef::cuboid(Vec3::ONE * 0.15))];
        let debris: Vec<_> = (0..pieces)
            .map(|i| {
                let [x, z] = [i % 1_000, i / 1_000].map(f64::from);
                (
                    BodyDesc::dynamic(at(x - 340.0, 0.15, 4.0 + aside + 1.25 * z)),
                    &chunk[..],
                )
            })
            .filter(|(b, _)| (b.position.0.z - 32.0).abs() > 1.5)
            .collect();
        let made = w.create_bodies(&debris).unwrap();
        let made: Vec<_> = made.iter().map(|b| b.body).collect();
        w.freeze_to_count(&made, 0).unwrap();
        w.step(&jobs, DT);
        let (mut new, mut same) = (Vec::new(), Vec::new());
        let mut squares = w.stats().far_squares;
        for _ in 0..900 {
            for car in &cars {
                let down = w.body_velocity(*car).unwrap().0.y;
                w.set_velocity(*car, Vec3::new(40.0, down, 0.0), Vec3::ZERO)
                    .unwrap();
            }
            let took = ms(|| w.step(&jobs, DT));
            let now = w.stats().far_squares;
            if now == squares { &mut same } else { &mut new }.push(took);
            squares = now;
        }
        let worst = new.iter().copied().fold(0.0, f64::max);
        println!(
            "a long group, {} pieces, {aside} m aside: {:.2} ms at the {} steps to new ground, {worst:.2} at the most; {:.2} at others",
            made.len(), median(new.clone()), new.len(), median(same)
        );
    }
}
