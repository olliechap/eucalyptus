//! PHYS-06d's cost: the query, mover and rewind rows on a grid world against the same scene in a
//! one-region world, with the scene inside one region and with it on the corner of four. Run with
//! `--release -- --ignored --nocapture`. The three worlds' samples are interleaved, so a busy
//! host slows all of them alike, and each row prints its medians and the median of the
//! per-round ratios to the one-region world.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::{exclusive, record, sample_count};

/// Where four regions of 2,048 m meet, 150 km out.
const CORNER: f64 = 73.0 * 2048.0;

/// Where a row's scene sits.
#[derive(Clone, Copy)]
struct Place {
    name: &'static str,
    /// The scene's centre on x and z.
    centre: f64,
    grid: bool,
}

/// The reference first: no grid, the origin at the scene's centre.
const PLACES: [Place; 3] = [
    Place {
        name: "one",
        centre: CORNER,
        grid: false,
    },
    Place {
        name: "inside",
        centre: CORNER + 1024.0,
        grid: true,
    },
    Place {
        name: "corner",
        centre: CORNER,
        grid: true,
    },
];

impl Place {
    fn at(self, x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(self.centre + x, y, self.centre + z))
    }

    fn world(self, rewind_ticks: u16) -> PhysicsWorld {
        let grid = RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap();
        PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            rewind_ticks,
            origin: self.at(0.0, 0.0, 0.0),
            regions: self.grid.then_some(grid),
            ..PhysicsWorldDesc::default()
        })
        .unwrap()
    }
}

/// A small deterministic generator.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform in `[-r, r)`.
    fn sym(&mut self, r: f64) -> f64 {
        (f64::from(self.next()) - 0.5) * 2.0 * r
    }
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) {
    let b = w.create_body(body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
}

/// The projectile row's city (`tests/projectiles.rs`): 12 × 12 blocks 20 m apart on a slab, and
/// 300 crates and cars. The slab is four tiles, so on the corner each quarter has its own.
fn city(p: Place) -> PhysicsWorld {
    let mut w = p.world(0);
    for (x, z) in [(-60.0, -60.0), (-60.0, 60.0), (60.0, -60.0), (60.0, 60.0)] {
        add(
            &mut w,
            &BodyDesc::fixed(p.at(x, -0.5, z)),
            ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0)),
        );
    }
    let mut rng = Lcg(0x5eed_c17e);
    for gx in 0..12 {
        for gz in 0..12 {
            let x = (f64::from(gx) - 5.5) * 20.0;
            let z = (f64::from(gz) - 5.5) * 20.0;
            let h = 6.0 + 54.0 * rng.next();
            let top = f64::from(h);
            for (at, half) in [
                (p.at(x, top / 2.0, z), Vec3::new(6.0, h / 2.0, 6.0)),
                (p.at(x, top + 0.5, z - 5.75), Vec3::new(6.0, 0.5, 0.25)),
                (p.at(x + 2.0, top + 1.5, z + 2.0), Vec3::new(1.5, 1.5, 1.5)),
            ] {
                add(&mut w, &BodyDesc::fixed(at), ShapeRef::cuboid(half));
            }
        }
    }
    for i in 0..300 {
        let along = rng.sym(115.0);
        let street = (f64::from(i % 12) - 5.0) * 20.0;
        let (x, z) = if i % 2 == 0 {
            (along, street)
        } else {
            (street, along)
        };
        let half = if i % 3 == 0 {
            Vec3::new(2.2, 0.75, 1.0)
        } else {
            Vec3::new(0.4, 0.4, 0.4)
        };
        add(
            &mut w,
            &BodyDesc::dynamic(p.at(x, f64::from(half.y) + 0.01, z)),
            ShapeRef::cuboid(half),
        );
    }
    w.step(&JobSystem::new(0), 1.0 / 60.0);
    w
}

/// A start in the city's streets and a direction within 30° of level.
fn shot(p: Place, rng: &mut Lcg, i: u32) -> (WorldPos, Vec3) {
    let street = (f64::from(i % 12) - 5.0) * 20.0;
    let along = rng.sym(115.0);
    let from = if i.is_multiple_of(2) {
        p.at(along, 1.5, street)
    } else {
        p.at(street, 1.5, along)
    };
    let yaw = rng.next() * std::f32::consts::TAU;
    let pitch = (rng.next() - 0.5) * std::f32::consts::FRAC_PI_3;
    let dir = Vec3::new(
        yaw.cos() * pitch.cos(),
        pitch.sin(),
        yaw.sin() * pitch.cos(),
    );
    (from, dir)
}

/// `players` turning players of 20 hitboxes on a 20 m circle, stepped until the window is full
/// (`tests/rewind.rs`).
fn crowd(p: Place, players: u32) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut w = p.world(32);
    let bodies: Vec<BodyHandle> = (0..players)
        .map(|k| {
            let a = f64::from(k) * std::f64::consts::TAU / f64::from(players);
            let at = p.at(20.0 * a.cos(), 0.0, 20.0 * a.sin());
            let body = w.create_body(&BodyDesc::kinematic(at)).unwrap();
            for b in 0..20 {
                let collider = ColliderDesc {
                    hit_relevant: true,
                    local: Transform {
                        translation: Vec3::new(0.0, 0.1 * b as f32, 0.0),
                        ..Transform::IDENTITY
                    },
                    ..ColliderDesc::new(ShapeRef::sphere(0.12))
                };
                w.attach_collider(body, &collider).unwrap();
            }
            body
        })
        .collect();
    for _ in 0..40 {
        drive(p, &mut w, &bodies);
    }
    (w, bodies)
}

fn drive(p: Place, w: &mut PhysicsWorld, bodies: &[BodyHandle]) {
    let t = w.tick() as f64 + 1.0;
    for (i, body) in bodies.iter().enumerate() {
        // Each player turns on the spot and sways 0.2 m, so none crosses a seam.
        let a = i as f64 * std::f64::consts::TAU / bodies.len() as f64;
        let r = 20.0 + 0.2 * (0.1 * t).sin();
        w.set_kinematic_target(
            *body,
            p.at(r * a.cos(), 0.0, r * a.sin()),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), (0.1 * t) as f32),
        )
        .unwrap();
    }
    w.step(&JobSystem::new(0), 1.0 / 60.0);
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Times the three bodies in turn, starting each round with another, and records each.
fn compare(row: &str, mut bodies: [Box<dyn FnMut() -> usize + '_>; 3]) {
    let rounds = sample_count();
    let mut ms = [const { Vec::new() }; 3];
    for body in &mut bodies {
        std::hint::black_box(body());
    }
    for round in 0..rounds {
        for k in 0..3 {
            let k = (k + round) % 3;
            // Wall time measures the queries; it never steers the simulation.
            #[allow(clippy::disallowed_methods)]
            let started = std::time::Instant::now();
            std::hint::black_box(bodies[k]());
            // The same measurement.
            #[allow(clippy::disallowed_methods)]
            ms[k].push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let ratio = |k: usize| {
        let r: Vec<f64> = ms[k].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
        median(&r)
    };
    println!(
        "ROW {row}: one {:.4} ms, inside {:.4} ms ({:+.1}%), corner {:.4} ms ({:+.1}%)",
        median(&ms[0]),
        median(&ms[1]),
        (ratio(1) - 1.0) * 100.0,
        median(&ms[2]),
        (ratio(2) - 1.0) * 100.0,
    );
    for (k, p) in PLACES.iter().enumerate() {
        record(
            &format!("euc_physics::bench_region_{row}_{}", p.name),
            "ms",
            &ms[k],
        );
    }
}

/// Rays, projectile sweeps, ball sweeps, overlaps and closest points against the city.
#[test]
#[ignore = "a benchmark"]
fn bench_region_city_queries() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = exclusive();
    let worlds = PLACES.map(city);
    let all = QueryFilter::default();
    compare(
        "rays_10k",
        std::array::from_fn(|k| {
            let (p, q) = (PLACES[k], worlds[k].query());
            let mut rng = Lcg(0x0b01_1e75);
            let rays: Vec<Ray> = (0..10_000)
                .map(|i| {
                    let (from, dir) = shot(p, &mut rng, i);
                    Ray::new(from, dir, 100.0)
                })
                .collect();
            let mut out = vec![None; rays.len()];
            let jobs = JobSystem::new(0);
            Box::new(move || {
                q.batch_raycast(&jobs, &rays, &all, &mut out);
                out.iter().flatten().count()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
    compare(
        "projectiles_2k",
        std::array::from_fn(|k| {
            let (p, q) = (PLACES[k], worlds[k].query());
            let mut rng = Lcg(0x0b01_1e75);
            let batch: Vec<Projectile> = (0..2_000)
                .map(|i| {
                    let (from, dir) = shot(p, &mut rng, i);
                    Projectile {
                        from,
                        velocity: dir * 900.0,
                        radius: if i % 2 == 0 { 0.0 } else { 0.02 },
                        dt: 1.0 / 60.0,
                    }
                })
                .collect();
            let mut out = Vec::new();
            Box::new(move || {
                q.sweep_projectiles(&batch, &all, &mut out);
                out.iter().flatten().count()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
    let probes = |p: Place| -> Vec<(WorldPos, Vec3)> {
        let mut rng = Lcg(0x0b01_1e75);
        (0..2_000).map(|i| shot(p, &mut rng, i)).collect()
    };
    compare(
        "sweeps_2k",
        std::array::from_fn(|k| {
            let (at, q) = (probes(PLACES[k]), worlds[k].query());
            Box::new(move || {
                let ball = ShapeRef::sphere(0.3);
                at.iter()
                    .filter(|(from, dir)| {
                        q.sweep(&ball, *from, Quat::IDENTITY, *dir, 20.0, &all)
                            .is_some()
                    })
                    .count()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
    compare(
        "overlaps_2k",
        std::array::from_fn(|k| {
            let (at, q) = (probes(PLACES[k]), worlds[k].query());
            let mut out = Vec::new();
            Box::new(move || {
                let ball = ShapeRef::sphere(3.0);
                at.iter()
                    .map(|(from, _)| {
                        q.overlap(&ball, *from, Quat::IDENTITY, &all, &mut out);
                        out.len()
                    })
                    .sum()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
    compare(
        "closest_2k",
        std::array::from_fn(|k| {
            let (at, q) = (probes(PLACES[k]), worlds[k].query());
            Box::new(move || {
                at.iter()
                    .filter(|(from, _)| q.closest_point(*from, 5.0, &all).is_some())
                    .count()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
}

/// 1,000 moves of a character in the city's streets, over the whole city and all within a
/// metre of the scene's centre, which on the corner is where every move takes the merged view.
#[test]
#[ignore = "a benchmark"]
fn bench_region_moves() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = exclusive();
    let worlds = PLACES.map(city);
    for (row, reach) in [("moves_1k", 115.0), ("moves_at_centre_1k", 1.0)] {
        compare(
            row,
            std::array::from_fn(|k| {
                let (p, q) = (PLACES[k], worlds[k].query());
                let mut rng = Lcg(0x3a1c);
                let from: Vec<WorldPos> = (0..1_000)
                    .map(|i| {
                        let street = if reach > 1.0 {
                            (f64::from(i % 12) - 5.0) * 20.0
                        } else {
                            rng.sym(reach)
                        };
                        p.at(rng.sym(reach), 0.02, street)
                    })
                    .collect();
                Box::new(move || {
                    let shape = CharacterShape::default();
                    from.iter()
                        .filter(|at| {
                            move_and_slide(
                                &q,
                                &shape,
                                **at,
                                Vec3::new(0.07, 0.0, 0.03),
                                &MoveSettings::default(),
                                &QueryFilter::default(),
                            )
                            .grounded
                            .is_some()
                        })
                        .count()
                }) as Box<dyn FnMut() -> usize>
            }),
        );
    }
}

/// Rewound views and rays: 100 views of 16 players, and 500 rays against 150.
#[test]
#[ignore = "a benchmark"]
fn bench_region_rewind() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = exclusive();
    let few = PLACES.map(|p| crowd(p, 16));
    compare(
        "rewind_views_100",
        std::array::from_fn(|k| {
            let w = &few[k].0;
            let (live, rewind) = (w.query(), w.rewind().unwrap());
            let t = TickTime::new(rewind.newest_tick() - 8, 0.5);
            Box::new(move || {
                (0..100)
                    .map(|_| rewind.view_at(&live, t).unwrap().collider_count())
                    .sum()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
    let many = PLACES.map(|p| crowd(p, 150));
    compare(
        "rewind_rays_500",
        std::array::from_fn(|k| {
            let w = &many[k].0;
            let (live, rewind) = (w.query(), w.rewind().unwrap());
            let t = TickTime::new(rewind.newest_tick() - 8, 0.5);
            let rays: Vec<Ray> = (0..500)
                .map(|i| {
                    let a = i as f32 * 0.0126;
                    let from = PLACES[k].at(0.0, 0.5, 0.0);
                    Ray::new(from, Vec3::new(a.cos(), 0.0, a.sin()), 50.0)
                })
                .collect();
            let mut out = vec![None; rays.len()];
            let jobs = JobSystem::new(0);
            Box::new(move || {
                rewind
                    .rewound_batch_raycast(
                        &jobs,
                        &live,
                        t,
                        &rays,
                        &QueryFilter::default(),
                        &mut out,
                    )
                    .unwrap();
                out.iter().flatten().count()
            }) as Box<dyn FnMut() -> usize>
        }),
    );
}

/// Recording: ten steps of 16 turning players with the query published after each.
#[test]
#[ignore = "a benchmark"]
fn bench_region_record() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = exclusive();
    let mut worlds = PLACES.map(|p| crowd(p, 16));
    let mut each = worlds.iter_mut();
    compare(
        "record_16_x10",
        std::array::from_fn(|k| {
            let (w, bodies) = each.next().expect("three worlds");
            Box::new(move || {
                for _ in 0..10 {
                    drive(PLACES[k], w, bodies.as_slice());
                    std::hint::black_box(w.query());
                }
                w.tick() as usize
            }) as Box<dyn FnMut() -> usize + '_>
        }),
    );
}
