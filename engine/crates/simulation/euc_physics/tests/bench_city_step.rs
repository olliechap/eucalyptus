//! The module spec's client step (`bench_city_step`): a city block's worth of bodies stepped with the
//! backend's contact detection, with the in-house kernel's (PHYS-09c) and all in-house (PHYS-10b), and the nested round bodies whose
//! overlaps are the kernel's dearest. Run with `--release -- --ignored --nocapture`. The worlds'
//! samples are interleaved, so a busy host slows both alike.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::{exclusive, record, sample_count};

#[path = "support/humanoid.rs"]
mod humanoid;

use humanoid::{humanoid, placed};

const DT: f64 = 1.0 / 60.0;
/// Steps in one sample.
const STEPS: usize = 4;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

/// How much of a step is in-house: nothing, the contact detection (PHYS-09c), or all of it (PHYS-10b).
#[derive(Clone, Copy, PartialEq)]
enum InHouse {
    Nothing,
    Detection,
    Step,
}

/// Each with how many workers there are beside the caller. The backend's step uses none.
const ALL: [(InHouse, usize, &str); 5] = [
    (InHouse::Nothing, 0, "backend"),
    (InHouse::Detection, 0, "in_house"),
    (InHouse::Step, 0, "whole_step"),
    (InHouse::Step, 1, "whole_step_2_cores"),
    (InHouse::Step, 3, "whole_step_4_cores"),
];

fn world(in_house: InHouse, gravity: f32) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        gravity: Vec3::new(0.0, gravity, 0.0),
        deterministic: true,
        rewind_ticks: 0,
        in_house_detection: in_house != InHouse::Nothing,
        in_house_step: in_house == InHouse::Step,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
    b
}

fn awake(p: WorldPos) -> BodyDesc {
    BodyDesc {
        can_sleep: false,
        ..BodyDesc::dynamic(p)
    }
}

/// A prism of `sides` sides lying along Y.
fn prism(sides: usize, radius: f32, half: f32) -> ShapeRef {
    let ring = |y: f32| {
        (0..sides).map(move |i| {
            let turn = i as f32 / sides as f32 * std::f32::consts::TAU;
            let (sin, cos) = turn.sin_cos();
            Vec3::new(radius * sin, y, radius * cos)
        })
    };
    ShapeRef::ConvexHull {
        points: ring(-half).chain(ring(half)).collect(),
    }
}

/// What lies about a street: crates, barrels, rubble, cans and balls, about half a metre across.
fn thing(i: usize) -> ShapeRef {
    let rubble = [
        [-0.3, -0.2, -0.25],
        [0.35, -0.2, -0.2],
        [0.25, -0.2, 0.3],
        [-0.3, -0.2, 0.2],
        [-0.2, 0.2, -0.2],
        [0.25, 0.15, -0.1],
        [0.2, 0.2, 0.2],
        [-0.25, 0.1, 0.15],
        [0.0, 0.25, 0.0],
    ];
    match i % 6 {
        0 | 1 => ShapeRef::cuboid(Vec3::new(0.3, 0.25, 0.3)),
        2 => ShapeRef::Cylinder {
            half_height: 0.3,
            radius: 0.22,
        },
        3 => ShapeRef::ConvexHull {
            points: rubble.map(|[x, y, z]| Vec3::new(x, y, z)).to_vec(),
        },
        4 => ShapeRef::capsule(0.2, 0.15),
        _ => ShapeRef::Sphere { radius: 0.25 },
    }
}

/// Streets of rough ground, 192 m each way, and a pavement of slabs in one compound in the middle.
fn ground(w: &mut PhysicsWorld) {
    let mut rng = Rng::stream(9, StreamId(1));
    let side = 193usize;
    let field = ShapeRef::HeightField {
        rows: side as u32,
        cols: side as u32,
        heights: (0..side * side).map(|_| 0.02 * rng.f32()).collect(),
        scale: Vec3::new(192.0, 1.0, 192.0),
    };
    add(w, &BodyDesc::fixed(at(0.0, 0.0, 0.0)), field);
    let slab = |i: usize| {
        let (col, row) = ((i % 16) as f32, (i / 16) as f32);
        StaticBatchPart {
            shape: PartShape::Cuboid([2.0, 0.1, 2.0]),
            translation: [4.0 * col - 30.0, 0.1, 4.0 * row - 30.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 0,
            layer: 0,
            user_tag: 0,
        }
    };
    let pavement = StaticBatchData {
        origin: [0.0; 3],
        shapes: Vec::new(),
        parts: (0..256).map(slab).collect(),
    };
    let pavement = PreparedStaticBatch::prepare(&pavement, None).unwrap();
    w.insert_static_batch(&pavement).unwrap();
}

struct City {
    cars: Vec<(BodyHandle, f32)>,
    dolls: Vec<Ragdoll>,
}

/// 2,000 awake things in heaps of four, 300 stacks of three asleep, 50 ragdolls and 40 cars.
/// `dolls` says whether the ragdolls are there.
fn city(w: &mut PhysicsWorld, dolls: bool) -> City {
    ground(w);
    for i in 0..2_000 {
        let (heap, level) = (i / 4, (i % 4) as f32);
        let (col, row) = ((heap % 25) as f32, (heap / 25) as f32);
        let side = if level == 0.0 { 0.0 } else { 0.1 };
        let p = at(
            2.4 * col - 29.0 + side,
            0.55 + 0.6 * level,
            2.4 * row - 24.0,
        );
        add(w, &awake(p), thing(i * 7 / 4));
    }
    for i in 0..900 {
        let (stack, level) = (i / 3, (i % 3) as f32);
        let (col, row) = ((stack % 30) as f32, (stack / 30) as f32);
        let p = at(3.0 * col - 45.0, 0.28 + 0.5 * level, 3.0 * row + 45.0);
        add(w, &BodyDesc::dynamic(p), thing(0));
    }
    let doll = humanoid();
    let dolls = (0..if dolls { 50 } else { 0 }).map(|i| {
        let (col, row) = (f64::from(i % 25), f64::from(i / 25));
        let poses = placed(
            &doll,
            3.0 * col - 36.0,
            0.3,
            -45.0 - 3.0 * row,
            0.3 * i as f32,
        );
        w.spawn_ragdoll(&doll, &poses, &[]).unwrap()
    });
    let dolls = dolls.collect();
    let wheel = ShapeRef::Sphere { radius: 0.33 };
    let cars = (0..40).map(|i| {
        let way = if i % 2 == 0 { 1.0 } else { -1.0 };
        let p = at(
            4.0 * (i % 20) as f32 - 40.0,
            0.4,
            -60.0 - 14.0 * (i / 20) as f32,
        );
        let car = add(w, &awake(p), ShapeRef::cuboid(Vec3::new(0.9, 0.3, 2.1)));
        for (x, z) in [(-0.8, -1.4), (0.8, -1.4), (-0.8, 1.4), (0.8, 1.4)] {
            let mut c = ColliderDesc::new(wheel.clone());
            c.local.translation = Vec3::new(x, -0.05, z);
            w.attach_collider(car, &c).unwrap();
        }
        (car, way)
    });
    City {
        cars: cars.collect(),
        dolls,
    }
}

/// The cars go up and down their street at 10 m/s, and the ragdolls stay awake.
fn drive(w: &mut PhysicsWorld, city: &City) {
    let way = if (w.tick() / 40).is_multiple_of(2) {
        1.0
    } else {
        -1.0
    };
    for (car, side) in &city.cars {
        let (v, spin) = w.body_velocity(*car).unwrap();
        let ahead = Vec3::new(0.0, v.y, 10.0 * way * side);
        w.set_velocity(*car, ahead, spin).unwrap();
    }
    for b in city.dolls.iter().map(|d| d.bodies[0]) {
        w.wake_up(b).unwrap();
    }
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Steps the worlds in turn and gives each one's milliseconds a step.
fn compare<S, const N: usize>(
    worlds: &mut [(PhysicsWorld, S); N],
    workers: [usize; N],
    drive: impl Fn(&mut PhysicsWorld, &mut S),
) -> [Vec<f64>; N] {
    let jobs = workers.map(JobSystem::new);
    let mut ms = [const { Vec::new() }; N];
    for round in 0..sample_count() {
        for k in 0..N {
            let k = (k + round) % N;
            let (w, s) = &mut worlds[k];
            // Wall time measures the step; it never steers the simulation.
            #[allow(clippy::disallowed_methods)]
            let started = std::time::Instant::now();
            for _ in 0..STEPS {
                drive(w, s);
                w.step(&jobs[k], DT);
            }
            // The same measurement.
            #[allow(clippy::disallowed_methods)]
            ms[k].push(started.elapsed().as_secs_f64() * 1000.0 / STEPS as f64);
        }
    }
    ms
}

#[test]
#[ignore = "a benchmark"]
fn bench_city_step() {
    let _alone = exclusive();
    let jobs = JobSystem::new(0);
    let made = |in_house, dolls| {
        let mut w = world(in_house, -9.81);
        let city = city(&mut w, dolls);
        for _ in 0..120 {
            drive(&mut w, &city);
            w.step(&jobs, DT);
        }
        (w, city)
    };
    report("city", &mut ALL.map(|(h, ..)| made(h, true)));
    report("city_no_dolls", &mut ALL.map(|(h, ..)| made(h, false)));
}

fn report(what: &str, worlds: &mut [(PhysicsWorld, City); ALL.len()]) {
    let ms = compare(worlds, ALL.map(|a| a.1), |w, city| drive(w, city));
    for (((w, _), ms), (.., name)) in worlds.iter().zip(&ms).zip(ALL) {
        let stats = w.stats();
        println!(
            "ROW {what} {name}: {:.3} ms a step; {} awake, {} asleep, {} unproven",
            median(ms),
            stats.dynamic - stats.sleeping,
            stats.sleeping,
            stats.unproven_pushes,
        );
        // What a rollback keeps of each tick.
        let kept: Vec<f64> = (0..10)
            .map(|_| {
                #[allow(clippy::disallowed_methods)]
                let started = std::time::Instant::now();
                let kept = std::hint::black_box(w.snapshot());
                #[allow(clippy::disallowed_methods)]
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                drop(kept);
                ms
            })
            .collect();
        println!("ROW {what} {name}: {:.3} ms a snapshot", median(&kept));
        let bench = match what {
            "city" => format!("euc_physics::bench_city_step_{name}"),
            _ => format!("euc_physics::bench_{what}_step_{name}"),
        };
        record(&bench, "ms", ms);
    }
}

/// 1,000 awake things on rough ground of one field and of 144 tiles, each over a border between two tiles:
/// what the ground beside a contact costs (PHYS-09d) where every body has some.
#[test]
#[ignore = "a benchmark"]
fn bench_tiles_step() {
    let _alone = exclusive();
    let jobs = JobSystem::new(0);
    const TILES: usize = 12;
    const CELLS: usize = 16;
    let side = TILES * CELLS + 1;
    let mut rng = Rng::stream(9, StreamId(3));
    let heights: Vec<f32> = (0..side * side).map(|_| 0.1 * rng.f32()).collect();
    let half = (TILES * CELLS) as f32 * 0.5;
    let mut worlds = [1, TILES].map(|tiles| {
        let mut w = world(InHouse::Step, -9.81);
        let cells = CELLS * TILES / tiles;
        let across = cells as f32;
        for (i, k) in (0..tiles).flat_map(|i| (0..tiles).map(move |k| (i, k))) {
            let row = |z: usize| (k * cells + z) * side + i * cells;
            let field = ShapeRef::HeightField {
                rows: cells as u32 + 1,
                cols: cells as u32 + 1,
                heights: (0..=cells)
                    .flat_map(|z| heights[row(z)..=row(z) + cells].iter().copied())
                    .collect(),
                scale: Vec3::new(across, 1.0, across),
            };
            let middle = |i: usize| (i as f32 + 0.5) * across - half;
            add(
                &mut w,
                &BodyDesc::fixed(at(middle(i), 0.0, middle(k))),
                field,
            );
        }
        for i in 0..1_000 {
            let line = (i % 10 + 1) as f32 * CELLS as f32 - half;
            let along = (i / 10) as f32 * 1.7 - half + 8.0;
            add(&mut w, &awake(at(line, 0.6, along)), thing(i));
        }
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        (w, ())
    });
    let ms = compare(&mut worlds, [0; 2], |_, ()| {});
    for (ms, name) in ms.iter().zip(["one_field", "tiles"]) {
        println!("ROW {name}: {:.3} ms a step", median(ms));
        record(&format!("euc_physics::bench_tiles_step_{name}"), "ms", ms);
    }
}

/// 20 round bodies overlapping cylinders near their axes, moved a little every step. A cold step is the
/// first after they are put there.
#[test]
#[ignore = "a benchmark"]
fn bench_nested_step() {
    let _alone = exclusive();
    let outer = ShapeRef::Cylinder {
        half_height: 1.0,
        radius: 0.5,
    };
    let inner = |i: usize| match i % 4 {
        0 | 1 => prism(32, 0.3, 0.6),
        2 => ShapeRef::Cylinder {
            half_height: 0.6,
            radius: 0.3,
        },
        _ => ShapeRef::capsule(0.4, 0.25),
    };
    let place = |w: &mut PhysicsWorld, bodies: &[BodyHandle], rng: &mut Rng| {
        for (i, b) in bodies.iter().enumerate() {
            let mut near = || 0.004 * (rng.f32() - 0.5);
            let off = Vec3::new(near(), near(), near());
            let tilt = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), 0.05 + near());
            let p = at(4.0 * i as f32 + off.x, off.y, off.z);
            w.teleport_body(*b, p, tilt).unwrap();
            w.set_velocity(*b, Vec3::ZERO, Vec3::ZERO).unwrap();
        }
    };
    let build = |in_house, rng: &mut Rng| {
        let mut w = world(in_house, 0.0);
        let bodies: Vec<_> = (0..20)
            .map(|i| {
                let p = at(4.0 * i as f32, 0.0, 0.0);
                add(&mut w, &BodyDesc::fixed(p), outer.clone());
                add(&mut w, &awake(p), inner(i))
            })
            .collect();
        place(&mut w, &bodies, rng);
        (w, bodies)
    };
    for (in_house, workers, name) in ALL {
        let jobs = JobSystem::new(workers);
        let mut rng = Rng::stream(9, StreamId(2));
        let (mut cold, mut warm) = (Vec::new(), Vec::new());
        for _ in 0..sample_count().min(40) {
            let (mut w, bodies) = build(in_house, &mut rng);
            for step in 0..6 {
                place(&mut w, &bodies, &mut rng);
                #[allow(clippy::disallowed_methods)]
                let started = std::time::Instant::now();
                w.step(&jobs, DT);
                #[allow(clippy::disallowed_methods)]
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                if step == 0 { &mut cold } else { &mut warm }.push(ms);
            }
        }
        println!(
            "ROW nested {name}: {:.3} ms a cold step, {:.3} a warm one",
            median(&cold),
            median(&warm)
        );
        record(
            &format!("euc_physics::bench_nested_step_{name}"),
            "ms",
            &warm,
        );
    }
}

/// Boxes that all lie in one pit and touch, which is one island (PHYS-65). `body` makes each.
fn heap(w: &mut PhysicsWorld, count: usize, body: fn(WorldPos) -> BodyDesc) {
    let across = 12;
    let half = 0.3 * across as f32 + 0.3;
    let wall = |w: &mut PhysicsWorld, p: WorldPos, size: Vec3| {
        add(w, &BodyDesc::fixed(p), ShapeRef::cuboid(size));
    };
    wall(w, at(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0));
    for side in [-1.0, 1.0] {
        let away = side * (half + 0.5);
        wall(w, at(away, 10.0, 0.0), Vec3::new(0.5, 10.0, 20.0));
        wall(w, at(0.0, 10.0, away), Vec3::new(20.0, 10.0, 0.5));
    }
    let mut rng = Rng::stream(9, StreamId(4));
    for i in 0..count {
        let place = |i: usize| (i % across) as f32 * 0.6 - half + 0.6;
        let mut off = || 0.1 * (rng.f32() - 0.5);
        let level = (i / (across * across)) as f32;
        let p = at(
            place(i) + off(),
            0.3 + 0.55 * level,
            place(i / across) + off(),
        );
        add(w, &body(p), ShapeRef::cuboid(Vec3::ONE * 0.25));
    }
}

/// 1,000 and 4,000 boxes in one island.
#[test]
#[ignore = "a benchmark"]
fn bench_heap_step() {
    let _alone = exclusive();
    let jobs = JobSystem::new(3);
    for count in [1_000, 4_000] {
        let mut worlds = ALL.map(|(in_house, ..)| {
            let mut w = world(in_house, -9.81);
            heap(&mut w, count, awake);
            for _ in 0..180 {
                w.step(&jobs, DT);
            }
            (w, ())
        });
        let ms = compare(&mut worlds, ALL.map(|a| a.1), |_, ()| {});
        for (ms, (.., name)) in ms.iter().zip(ALL) {
            println!("ROW heap of {count} {name}: {:.3} ms a step", median(ms));
            record(
                &format!("euc_physics::bench_heap_{count}_step_{name}"),
                "ms",
                ms,
            );
        }
    }
}

/// The same heaps let fall and left: what 20 s of them cost, and when the last box sleeps (PHYS-76).
/// It is only told, for how long a heap takes to lie still hangs on how it falls.
#[test]
#[ignore = "a benchmark"]
fn bench_heap_rests() {
    let _alone = exclusive();
    const LENGTH: usize = 20 * 60;
    for count in [1_000, 4_000] {
        for (in_house, workers, name) in ALL {
            let jobs = JobSystem::new(workers);
            let mut w = world(in_house, -9.81);
            heap(&mut w, count, BodyDesc::dynamic);
            let mut slept = None;
            #[allow(clippy::disallowed_methods)]
            let started = std::time::Instant::now();
            for tick in 0..LENGTH {
                w.step(&jobs, DT);
                let stats = w.stats();
                if slept.is_none() && stats.sleeping == stats.dynamic {
                    slept = Some(tick as f64 * DT);
                }
            }
            #[allow(clippy::disallowed_methods)]
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            println!("ROW heap of {count} {name}: {ms:.0} ms in all, asleep after {slept:.1?} s");
            let bench = format!("euc_physics::bench_heap_{count}_rests_{name}");
            record(&bench, "ms", &[ms / LENGTH as f64]);
        }
    }
}
