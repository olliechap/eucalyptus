//! PHYS-06e's cost: a step of a grid world whose bodies lie at a region edge against the same
//! scene in a world with no grid. Run with `--release -- --ignored --nocapture`. The two worlds'
//! samples are interleaved, so a busy host slows both alike, and each row prints its medians and
//! the median of the per-round ratios.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::{exclusive, record, sample_count};

/// An edge between two columns of 2,048 m regions, 150 km out, halfway along a region.
const EDGE: f64 = 73.0 * 2048.0;
const ALONG: f64 = EDGE + 1024.0;
const DT: f64 = 1.0 / 60.0;
/// Steps in one sample.
const STEPS: usize = 5;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(EDGE + x, y, ALONG + z))
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
    b
}

/// A world with a floor on both sides of the edge, its top at 0.
fn world(grid: bool) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        origin: at(0.0, 0.0, 0.0),
        regions: grid.then(|| RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap()),
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for x in [-500.0, 500.0] {
        let floor = ShapeRef::cuboid(Vec3::new(500.0, 0.5, 950.0));
        add(&mut w, &BodyDesc::fixed(at(x, -0.5, 0.0)), floor);
    }
    w
}

fn awake(p: WorldPos) -> BodyDesc {
    BodyDesc {
        can_sleep: false,
        ..BodyDesc::dynamic(p)
    }
}

/// 4,000 awake boxes on the floor, 6 m apart, from 370 m on one side to 14 m from the edge.
fn field(w: &mut PhysicsWorld) {
    for i in 0..4_000 {
        let (col, row) = (f64::from(i % 60), f64::from(i / 60));
        let p = at(-14.0 - 6.0 * col, 0.4, -200.0 + 6.0 * row);
        add(w, &awake(p), ShapeRef::cuboid(Vec3::new(0.4, 0.4, 0.4)));
    }
}

/// 64 balls that fly over the edge, half of them each way, and how fast.
fn balls(w: &mut PhysicsWorld) -> Vec<(BodyHandle, f32)> {
    (0..64)
        .map(|i| {
            let x = -1.0 + 2.0 * f64::from(i % 10) / 10.0;
            let v = if i % 2 == 0 { 12.0 } else { -12.0 };
            let ball = BodyDesc {
                linear_velocity: Vec3::new(v, 0.0, 0.0),
                gravity_scale: 0.0,
                ..awake(at(x, 3.0, 3.0 * f64::from(i)))
            };
            (add(w, &ball, ShapeRef::sphere(0.3)), v)
        })
        .collect::<Vec<_>>()
}

/// Sends each ball that is well past the edge back over it.
fn turn_back(w: &mut PhysicsWorld, balls: &mut [(BodyHandle, f32)]) {
    for (b, v) in balls {
        let x = w.body_pose(*b).unwrap().0 .0.x - EDGE;
        if x * f64::from(*v) > 12.0 {
            *v = -*v;
            w.set_velocity(*b, Vec3::new(*v, 0.0, 0.0), Vec3::ZERO)
                .unwrap();
        }
    }
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Steps the scene in both worlds in turn, after `settle` steps of each.
fn compare<S>(
    row: &str,
    settle: usize,
    scene: impl Fn(&mut PhysicsWorld) -> S,
    drive: impl Fn(&mut PhysicsWorld, &mut S),
) {
    let jobs = JobSystem::new(0);
    let mut worlds = [false, true].map(|grid| {
        let mut w = world(grid);
        let mut s = scene(&mut w);
        for _ in 0..settle {
            drive(&mut w, &mut s);
            w.step(&jobs, DT);
        }
        (w, s)
    });
    let mut ms = [const { Vec::new() }; 2];
    for round in 0..sample_count() {
        for k in 0..2 {
            let k = (k + round) % 2;
            let (w, s) = &mut worlds[k];
            // Wall time measures the step; it never steers the simulation.
            #[allow(clippy::disallowed_methods)]
            let started = std::time::Instant::now();
            for _ in 0..STEPS {
                drive(w, s);
                w.step(&jobs, DT);
            }
            // The same measurement.
            #[allow(clippy::disallowed_methods)]
            ms[k].push(started.elapsed().as_secs_f64() * 1000.0 / STEPS as f64);
        }
    }
    let ratios: Vec<f64> = ms[1].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
    println!(
        "ROW {row}: no grid {:.4} ms, grid {:.4} ms ({:+.1}%) a step; {:?}",
        median(&ms[0]),
        median(&ms[1]),
        (median(&ratios) - 1.0) * 100.0,
        worlds[1].0.stats(),
    );
    for (name, ms) in ["one", "grid"].iter().zip(&ms) {
        record(&format!("euc_physics::bench_seam_{row}_{name}"), "ms", ms);
    }
}

/// Thousands of awake bodies, of which few are near the edge.
#[test]
#[ignore = "a benchmark"]
fn bench_seam_field_4k() {
    let _alone = exclusive();
    compare("field_4k", 30, field, |_, _| {});
}

/// The same field, 1,000 of whose neighbours are joined, while 64 balls fly over the edge and
/// back: several cross in every step.
#[test]
#[ignore = "a benchmark"]
fn bench_seam_crossings() {
    let _alone = exclusive();
    compare(
        "crossings",
        30,
        |w| {
            field(w);
            for i in 0..1_000 {
                let p = |x| {
                    at(
                        -14.0 - 3.0 * f64::from(i % 40),
                        5.0,
                        x + 3.0 * f64::from(i / 40),
                    )
                };
                let half = ShapeRef::cuboid(Vec3::new(0.4, 0.4, 0.4));
                let hung = |p| BodyDesc {
                    gravity_scale: 0.0,
                    ..awake(p)
                };
                let a = add(w, &hung(p(0.0)), half.clone());
                let b = add(w, &hung(p(1.2)), half);
                let frame = |z| Transform {
                    translation: Vec3::new(0.0, 0.0, z),
                    ..Transform::IDENTITY
                };
                w.create_joint(&JointDesc {
                    frame_a: frame(0.6),
                    frame_b: frame(-0.6),
                    ..JointDesc::new(a, Some(b), JointKind::Fixed)
                })
                .unwrap();
            }
            balls(w)
        },
        |w, balls| turn_back(w, balls),
    );
}

/// 20,000 fixed bodies on both sides of the edge, whose handles the maps hold too, while 64 balls fly over it and
/// back and the queries are taken after each step, as a server does (PHYS-54). The step itself is short, so what a
/// crossing copies shows.
#[test]
#[ignore = "a benchmark"]
fn bench_seam_crossings_20k() {
    let _alone = exclusive();
    compare(
        "crossings_20k",
        30,
        |w| {
            for i in 0..20_000 {
                let (col, row) = (f64::from(i % 200), f64::from(i / 200));
                let p = at(-300.0 + 3.0 * col, 8.0, -200.0 + 3.0 * row);
                add(
                    w,
                    &BodyDesc::fixed(p),
                    ShapeRef::cuboid(Vec3::new(0.4, 0.4, 0.4)),
                );
            }
            balls(w)
        },
        |w, balls| {
            turn_back(w, balls);
            std::hint::black_box(w.query());
        },
    );
}

/// 2,000 boxes asleep in a wall that lies on the edge, beside one body that is awake.
#[test]
#[ignore = "a benchmark"]
fn bench_seam_sleeping_pile() {
    let _alone = exclusive();
    compare(
        "sleeping_pile",
        400,
        |w| {
            for i in 0..2_000 {
                let (col, row) = (f64::from(i % 400), f64::from(i / 400));
                let p = at(if i % 2 == 0 { -0.02 } else { 0.02 }, 0.5 + row, 1.01 * col);
                add(
                    w,
                    &BodyDesc::dynamic(p),
                    ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)),
                );
            }
            add(w, &awake(at(-20.0, 0.5, -20.0)), ShapeRef::sphere(0.5));
        },
        |_, _| {},
    );
}

/// 2,000 awake boxes in a line along the edge, half of them each side of it.
#[test]
#[ignore = "a benchmark"]
fn bench_seam_line_2k() {
    let _alone = exclusive();
    compare(
        "line_2k",
        30,
        |w| {
            for i in 0..2_000 {
                let x = if i % 2 == 0 { -0.35 } else { 0.35 };
                let p = at(x, 0.4, -900.0 + 0.9 * f64::from(i));
                add(w, &awake(p), ShapeRef::cuboid(Vec3::new(0.4, 0.4, 0.4)));
            }
        },
        |_, _| {},
    );
}
