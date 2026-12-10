//! Batched projectile sweeps (PHYS-03): no tunnelling through thin walls at speed, batch results
//! equal one-at-a-time sweeps in input order, and the budget benchmark.

use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::measure;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A world of `n` walls 1 cm thick, 1 m apart along -Z, the first at z = -5.
fn thin_walls(n: u32) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for i in 0..n {
        let body = world
            .create_body(&BodyDesc::fixed(wp(0.0, 0.0, -5.0 - f64::from(i))))
            .unwrap();
        world
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 20.0, 0.005))),
            )
            .unwrap();
    }
    world
}

/// Projectiles from around the origin aimed into the walls at up to 45° off -Z.
fn volley(count: u32, speed: f32, radius: f32) -> Vec<Projectile> {
    (0..count)
        .map(|i| {
            let a = (i as f32 / count as f32 - 0.5) * std::f32::consts::FRAC_PI_2;
            let b = ((i * 7) % count) as f32 / count as f32 - 0.5;
            let dir = Vec3::new(a.sin(), b * 0.5, -a.cos()).normalize_or_zero();
            Projectile {
                from: wp(f64::from(i % 5) * 0.1, f64::from(i % 3) * 0.1, 0.0),
                velocity: dir * speed,
                radius,
                dt: 1.0 / 60.0,
            }
        })
        .collect()
}

#[test]
fn thin_walls_stop_fast_projectiles() {
    let world = thin_walls(1);
    let q = world.query();
    for radius in [0.0, 0.02, 0.1] {
        let batch = volley(64, 1_000.0, radius);
        // 1,000 m/s for one 60 Hz tick is 16.7 m, far past the 1 cm wall.
        assert!(batch.iter().all(|p| p.velocity.length() * p.dt > 16.0));
        let mut out = Vec::new();
        q.sweep_projectiles(&batch, &QueryFilter::default(), &mut out);
        assert_eq!(out.len(), batch.len());
        for (i, hit) in out.iter().enumerate() {
            let hit = hit.unwrap_or_else(|| panic!("radius {radius}: projectile {i} tunnelled"));
            assert!(
                hit.position.0.z > -5.0 - f64::from(radius) - 0.02,
                "radius {radius}: stopped at the front face, z {}",
                hit.position.0.z
            );
            assert!(hit.normal.z > 0.9, "the wall's face points back at it");
        }
    }
}

#[test]
fn faster_still_and_many_walls_hit_the_first() {
    let world = thin_walls(10);
    let q = world.query();
    let batch = volley(32, 20_000.0, 0.0);
    let mut out = Vec::new();
    q.sweep_projectiles(&batch, &QueryFilter::default(), &mut out);
    for hit in &out {
        let hit = hit.expect("hit");
        assert!(
            hit.position.0.z > -5.01,
            "first wall, z {}",
            hit.position.0.z
        );
    }
}

#[test]
fn batch_equals_serial_in_input_order() {
    let world = thin_walls(3);
    let q = world.query();
    let mut batch = volley(200, 600.0, 0.05);
    // Some that miss, some that start past the walls, some bad.
    batch.push(Projectile {
        from: wp(0.0, 0.0, 0.0),
        velocity: Vec3::new(0.0, 0.0, 300.0),
        radius: 0.05,
        dt: 1.0 / 60.0,
    });
    batch.push(Projectile {
        from: wp(0.0, 0.0, -20.0),
        velocity: Vec3::new(0.0, 0.0, -300.0),
        radius: 0.0,
        dt: 1.0 / 60.0,
    });
    batch.push(Projectile {
        from: wp(0.0, 0.0, 0.0),
        velocity: Vec3::new(f32::NAN, 0.0, -300.0),
        radius: 0.0,
        dt: 1.0 / 60.0,
    });
    batch.push(Projectile {
        from: wp(0.0, 0.0, 0.0),
        velocity: Vec3::new(0.0, 0.0, -300.0),
        radius: -1.0,
        dt: 1.0 / 60.0,
    });
    let serial: Vec<_> = batch
        .iter()
        .map(|p| q.sweep_projectile(p, &QueryFilter::default()))
        .collect();
    let mut out = vec![None; 3];
    q.sweep_projectiles(&batch, &QueryFilter::default(), &mut out);
    assert_eq!(out, serial);
    let n = batch.len();
    assert!(out[..n - 4].iter().filter(|h| h.is_some()).count() > 150);
    assert!(out[n - 4..].iter().all(Option::is_none));
    // Shuffled input gives the same answers per projectile.
    let mut reversed = batch.clone();
    reversed.reverse();
    let mut back = Vec::new();
    q.sweep_projectiles(&reversed, &QueryFilter::default(), &mut back);
    back.reverse();
    assert_eq!(back, serial);
}

#[test]
fn filters_apply_to_projectiles() {
    let world = thin_walls(1);
    let q = world.query();
    let batch = volley(8, 500.0, 0.0);
    let mut out = Vec::new();
    q.sweep_projectiles(
        &batch,
        &QueryFilter::default().layers(LayerMask::NONE),
        &mut out,
    );
    assert!(out.iter().all(Option::is_none));
}

/// A small deterministic generator for the city scene.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The budget row's scene (PHYS-36): city statics and dynamics. A 240 m ground slab, a 12 × 12
/// grid of blocks 20 m apart (12 m footprints, 6 to 60 m tall, each with a 1 m parapet and a
/// rooftop box), and 300 dynamic crates and cars in the streets, stepped once so they rest.
fn city() -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let fixed = |world: &mut PhysicsWorld, at: WorldPos, half: Vec3| {
        let body = world.create_body(&BodyDesc::fixed(at)).unwrap();
        world
            .attach_collider(body, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
    };
    fixed(&mut world, wp(0.0, -0.5, 0.0), Vec3::new(120.0, 0.5, 120.0));
    let mut rng = Lcg(0x5eed_c17e);
    for gx in 0..12 {
        for gz in 0..12 {
            let x = (f64::from(gx) - 5.5) * 20.0;
            let z = (f64::from(gz) - 5.5) * 20.0;
            let h = 6.0 + 54.0 * rng.next();
            fixed(
                &mut world,
                wp(x, f64::from(h) / 2.0, z),
                Vec3::new(6.0, h / 2.0, 6.0),
            );
            fixed(
                &mut world,
                wp(x, f64::from(h) + 0.5, z - 5.75),
                Vec3::new(6.0, 0.5, 0.25),
            );
            fixed(
                &mut world,
                wp(x + 2.0, f64::from(h) + 1.5, z + 2.0),
                Vec3::new(1.5, 1.5, 1.5),
            );
        }
    }
    for i in 0..300 {
        let x = (f64::from(rng.next()) - 0.5) * 230.0;
        let street = (f64::from(i % 12) - 5.0) * 20.0;
        let (px, pz) = if i % 2 == 0 { (x, street) } else { (street, x) };
        let half = if i % 3 == 0 {
            Vec3::new(2.2, 0.75, 1.0)
        } else {
            Vec3::new(0.4, 0.4, 0.4)
        };
        let body = world
            .create_body(&BodyDesc::dynamic(wp(px, f64::from(half.y) + 0.01, pz)))
            .unwrap();
        world
            .attach_collider(body, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
    }
    world.step(&euc_kernel::JobSystem::new(0), 1.0 / 60.0);
    world
}

/// 2,000 rounds fired in the city's streets at 900 m/s, half points and half 2 cm balls, from
/// 1.5 m up in any direction within 30° of level.
fn city_volley(count: u32) -> Vec<Projectile> {
    let mut rng = Lcg(0x0b01_1e75);
    (0..count)
        .map(|i| {
            let street = (f64::from(i % 12) - 5.0) * 20.0;
            let along = (f64::from(rng.next()) - 0.5) * 230.0;
            let from = if i % 2 == 0 {
                wp(along, 1.5, street)
            } else {
                wp(street, 1.5, along)
            };
            let yaw = rng.next() * std::f32::consts::TAU;
            let pitch = (rng.next() - 0.5) * std::f32::consts::FRAC_PI_3;
            let dir = Vec3::new(
                yaw.cos() * pitch.cos(),
                pitch.sin(),
                yaw.sin() * pitch.cos(),
            );
            Projectile {
                from,
                velocity: dir * 900.0,
                radius: if i % 2 == 0 { 0.0 } else { 0.02 },
                dt: 1.0 / 60.0,
            }
        })
        .collect()
}

#[test]
fn city_batches_match_on_jobs() {
    let world = city();
    let q = world.query();
    let batch = city_volley(400);
    let mut serial = Vec::new();
    q.sweep_projectiles(&batch, &QueryFilter::default(), &mut serial);
    let hits = serial.iter().filter(|h| h.is_some()).count();
    assert!(hits > 200 && hits < 400, "{hits} hits");
    for workers in [0, 1, 3, 13] {
        let mut out = Vec::new();
        q.sweep_projectiles_on(
            &euc_kernel::JobSystem::new(workers),
            &batch,
            &QueryFilter::default(),
            &mut out,
        );
        assert_eq!(out, serial, "{workers} workers");
    }
}

/// The simulation's jobs a world ends up with (PHYS-43): a count set in `physics.sim_workers`
/// is that many workers, 0 is one fewer than the cores (at most 8), and jobs a game or a
/// dedicated server inserts before the plugin are kept as they are.
#[test]
fn the_plugin_keeps_an_explicit_worker_count() {
    use euc_ecs::{World, WorldDesc};
    let workers_of = |world: &World| world.resource::<SimJobs>().unwrap().0.worker_count();
    let desc = |sim_workers| PhysicsWorldDesc {
        deterministic: true,
        sim_workers,
        ..PhysicsWorldDesc::default()
    };
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc(5)).install(&mut world).unwrap();
    assert_eq!(workers_of(&world), 5);
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc(0)).install(&mut world).unwrap();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    assert_eq!(workers_of(&world), (cores - 1).min(8));
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(2));
    PhysicsPlugin::new(desc(0)).install(&mut world).unwrap();
    assert_eq!(workers_of(&world), 2);
}

/// PHYS-44: worlds share their workers. Two worlds installed without an app run on one pool,
/// a different count is a pool of its own, a world given the app's pool runs on it, and a
/// pool nothing holds any more is let go.
#[test]
fn physics_worlds_share_the_process_pool() {
    use euc_ecs::{World, WorldDesc};
    use euc_kernel::{App, AppDesc};
    use std::sync::Arc;
    let jobs_of = |world: &World| Arc::clone(&world.resource::<SimJobs>().unwrap().0);
    let desc = |sim_workers| PhysicsWorldDesc {
        deterministic: true,
        sim_workers,
        ..PhysicsWorldDesc::default()
    };
    // A count no other test in this binary uses, so their worlds do not hold this pool.
    let world_with = |workers| {
        let mut world = World::new(WorldDesc::default());
        PhysicsPlugin::new(desc(workers))
            .install(&mut world)
            .unwrap();
        world
    };
    let a = world_with(11);
    let b = world_with(11);
    assert!(Arc::ptr_eq(&jobs_of(&a), &jobs_of(&b)), "one pool for both");
    assert_eq!(jobs_of(&a).worker_count(), 11);
    let c = world_with(10);
    assert!(!Arc::ptr_eq(&jobs_of(&a), &jobs_of(&c)));
    assert_eq!(jobs_of(&c).worker_count(), 10);

    // The pool lives while a world holds it.
    let weak = Arc::downgrade(&jobs_of(&a));
    drop((a, b));
    assert_eq!(weak.strong_count(), 0, "the last world let it go");
    let again = world_with(11);
    assert_eq!(jobs_of(&again).worker_count(), 11);

    // A world given the app's pool runs on it, whatever its own count says.
    let app = App::new(AppDesc::default()).unwrap();
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc(11))
        .with_jobs(Arc::clone(app.shared_jobs()))
        .install(&mut world)
        .unwrap();
    assert!(Arc::ptr_eq(&jobs_of(&world), app.shared_jobs()));
    assert!(Arc::ptr_eq(&SimJobs::of_app(&app).0, app.shared_jobs()));
}

/// A batch swept from inside a job of the same pool, several at once: a scope's wait helps run
/// any queued job on its thread, so one thread may start a batch while its own is waiting. Each
/// result still equals the serial batch's, and nothing panics on the per-thread buffers (PHYS-43
/// review, S3).
#[test]
fn nested_batches_on_one_pool() {
    let world = city();
    let q = world.query();
    let batch = city_volley(400);
    let mut serial = Vec::new();
    q.sweep_projectiles(&batch, &QueryFilter::default(), &mut serial);
    for workers in [0, 1, 3] {
        let jobs = euc_kernel::JobSystem::new(workers);
        let mut outs: Vec<Vec<Option<SweepHit>>> = vec![Vec::new(); 8];
        jobs.parallel_chunks_mut(&mut outs[..], 1, |_, part| {
            for out in part {
                q.sweep_projectiles_on(&jobs, &batch, &QueryFilter::default(), out);
            }
        });
        for (k, out) in outs.iter().enumerate() {
            assert_eq!(out, &serial, "{workers} workers, batch {k}");
        }
    }
}

/// The spec's `sweep_projectiles` budget row: 2,000 projectiles, ball and point, against city
/// statics and dynamics, on the path a default game takes: the jobs `PhysicsPlugin` gives the
/// simulation by default (`physics.sim_workers` 0, one fewer than the cores; PHYS-43). The serial
/// batch's median is printed too.
#[test]
#[ignore = "a benchmark"]
fn bench_projectile_sweeps() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = city();
    let q = world.query();
    let batch = city_volley(2_000);
    let workers = euc_physics::PhysicsWorldDesc::default().sim_job_workers();
    let jobs = euc_kernel::JobSystem::new(workers);
    let mut out = Vec::with_capacity(batch.len());
    // Wall time for the serial reference only; it never steers the simulation.
    #[allow(clippy::disallowed_methods)]
    let mut serial: Vec<f64> = (0..15)
        .map(|_| {
            let t = std::time::Instant::now();
            q.sweep_projectiles(&batch, &QueryFilter::default(), &mut out);
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    serial.sort_by(f64::total_cmp);
    println!(
        "serial batch: median {:.4} ms; {} of {} hit; {workers} workers",
        serial[serial.len() / 2],
        out.iter().filter(|h| h.is_some()).count(),
        out.len()
    );
    measure("euc_physics::bench_projectile_sweeps", || {
        q.sweep_projectiles_on(&jobs, &batch, &QueryFilter::default(), &mut out);
        out.len()
    });
}

/// What casting every candidate gives: each body swept alone, the nearest contact winning, ties
/// to the lower collider handle, as the culled sweep orders them.
fn sweep_every_body(
    world: &PhysicsWorld,
    shape: &ShapeRef,
    from: WorldPos,
    dir: Vec3,
    dist: f32,
) -> Option<SweepHit> {
    let q = world.query();
    world
        .bodies()
        .into_iter()
        .filter_map(|b| {
            let mut only = QueryFilter::default();
            only.only = Some(b);
            q.sweep(shape, from, euc_math::Quat::IDENTITY, dir, dist, &only)
        })
        .min_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.collider.to_bits().cmp(&b.collider.to_bits()))
        })
}

/// 160 walls 10 cm apart along -Z, each 2 m wide at its own offset across X, so a sweep down
/// the stack has more candidates than the sorted path keeps and misses some of them.
fn ragged_walls() -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let mut rng = Lcg(0x7a11_5eed);
    for i in 0..160 {
        let x = (f64::from(rng.next()) - 0.5) * 4.0;
        let body = world
            .create_body(&BodyDesc::fixed(wp(x, 0.0, -2.0 - 0.1 * f64::from(i))))
            .unwrap();
        world
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 0.02))),
            )
            .unwrap();
    }
    world
}

/// The culled sweep equals casting every candidate (PHYS-36), on the sorted path (the city,
/// a few dozen candidates) and past it (the ragged walls, over 64), for balls, capsules, boxes
/// and points. Leaving candidates out, on either path, changes some result.
#[test]
fn culled_sweeps_equal_casting_every_candidate() {
    let shapes = [
        ShapeRef::sphere(0.3),
        ShapeRef::capsule(0.6, 0.3),
        ShapeRef::cuboid(Vec3::new(0.4, 0.2, 0.3)),
    ];
    let city = city();
    let mut compared = 0;
    let mut hits = 0;
    for (i, p) in city_volley(240).iter().enumerate() {
        let dist = p.velocity.length() * p.dt * 0.1;
        let dir = p.velocity * (1.0 / p.velocity.length());
        let shape = &shapes[i % shapes.len()];
        let want = sweep_every_body(&city, shape, p.from, dir, dist);
        let got = city.query().sweep(
            shape,
            p.from,
            euc_math::Quat::IDENTITY,
            dir,
            dist,
            &QueryFilter::default(),
        );
        assert_eq!(got, want, "city sweep {i}");
        compared += 1;
        hits += usize::from(got.is_some());
    }
    assert!(
        hits > 40 && hits < compared,
        "{hits} of {compared} city sweeps hit"
    );
    let walls = ragged_walls();
    let mut wall_hits = std::collections::BTreeSet::new();
    for i in 0..60u32 {
        let x = f64::from(i) / 60.0 * 5.0 - 2.5;
        let y = f64::from(i % 7) * 0.25 - 0.75;
        let from = wp(x, y, 0.0);
        let dir = Vec3::new(0.02 * (i % 3) as f32 - 0.02, 0.0, -1.0).normalize_or_zero();
        for shape in &shapes {
            let want = sweep_every_body(&walls, shape, from, dir, 30.0);
            let got = walls.query().sweep(
                shape,
                from,
                euc_math::Quat::IDENTITY,
                dir,
                30.0,
                &QueryFilter::default(),
            );
            assert_eq!(got, want, "wall sweep {i}, {shape:?}");
            if let Some(h) = got {
                wall_hits.insert(h.collider.to_bits());
            }
        }
        // Points through the batch take the same culling.
        let batch = [Projectile {
            from,
            velocity: dir * 1800.0,
            radius: 0.0,
            dt: 1.0 / 60.0,
        }];
        let mut out = Vec::new();
        walls
            .query()
            .sweep_projectiles(&batch, &QueryFilter::default(), &mut out);
        let ray = walls
            .query()
            .raycast(&Ray::new(from, dir, 30.0), &QueryFilter::default());
        assert_eq!(
            out[0].map(|h| h.collider),
            ray.map(|h| h.collider),
            "wall point {i}"
        );
    }
    // Different walls are hit first from different places, so the first wall in the stack is
    // not always the answer.
    assert!(wall_hits.len() > 3, "{} walls hit first", wall_hits.len());
}

/// PHYS-46: `install_in` runs a world's physics on the app's pool, in the app's job mode. A
/// Deterministic app's physics takes the Deterministic pool, never the process's Normal one; a
/// Normal app's world takes the app's pool too, with no `with_jobs`. A pool in another mode,
/// named by `with_jobs` or already in the world, is refused and the world is left as it was.
#[test]
fn physics_runs_on_the_apps_pool_in_the_apps_mode() {
    use euc_ecs::{World, WorldDesc};
    use euc_kernel::{App, AppDesc, JobMode, JobSystem};
    use std::sync::Arc;
    let jobs_of = |world: &World| Arc::clone(&world.resource::<SimJobs>().unwrap().0);
    let desc = PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    };
    let deterministic = JobMode::Deterministic {
        single_thread: false,
    };
    let app_in = |job_mode| {
        App::new(AppDesc {
            job_mode,
            workers: Some(2),
            ..AppDesc::default()
        })
        .unwrap()
    };

    // A Deterministic app: the plugin as games make it runs on the app's pool.
    let app = app_in(deterministic);
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc.clone())
        .install_in(&app, &mut world)
        .unwrap();
    assert!(Arc::ptr_eq(&jobs_of(&world), app.shared_jobs()));
    assert_eq!(jobs_of(&world).mode(), deterministic);
    assert!(world.resource::<PhysicsWorld>().is_some());

    // A Normal app's world takes the app's pool as well, without `with_jobs`.
    let normal = app_in(JobMode::Normal);
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc.clone())
        .install_in(&normal, &mut world)
        .unwrap();
    assert!(Arc::ptr_eq(&jobs_of(&world), normal.shared_jobs()));

    // A Normal pool for a Deterministic app is refused, named or already in the world, and a
    // refused install adds nothing.
    let other = Arc::new(JobSystem::new(2));
    let mut world = World::new(WorldDesc::default());
    let refused = PhysicsPlugin::new(desc.clone())
        .with_jobs(Arc::clone(&other))
        .install_in(&app, &mut world);
    assert_eq!(
        refused.err(),
        Some(PhysicsError::JobModeMismatch {
            app: deterministic,
            pool: JobMode::Normal,
        })
    );
    assert!(world.resource::<SimJobs>().is_none());
    assert!(world.resource::<PhysicsWorld>().is_none());
    world.insert_resource(SimJobs(other));
    assert!(matches!(
        PhysicsPlugin::new(desc.clone()).install_in(&app, &mut world),
        Err(PhysicsError::JobModeMismatch { .. })
    ));
    assert!(world.resource::<PhysicsWorld>().is_none());

    // A Deterministic pool for a Normal app is refused the other way round (#981 review C1).
    let mut world = World::new(WorldDesc::default());
    let refused = PhysicsPlugin::new(desc.clone())
        .with_jobs(Arc::clone(app.shared_jobs()))
        .install_in(&normal, &mut world);
    assert_eq!(
        refused.err(),
        Some(PhysicsError::JobModeMismatch {
            app: JobMode::Normal,
            pool: deterministic,
        })
    );
    assert!(world.resource::<SimJobs>().is_none());

    // An invalid description is refused as such, and leaves nothing behind (#981 review C1).
    let mut world = World::new(WorldDesc::default());
    let refused =
        PhysicsPlugin::new(PhysicsWorldDesc { tick_hz: 5, ..desc }).install_in(&app, &mut world);
    assert!(
        matches!(refused, Err(PhysicsError::InvalidDesc(_))),
        "{refused:?}"
    );
    assert!(world.resource::<SimJobs>().is_none());
    assert!(world.resource::<PhysicsWorld>().is_none());
}

/// PHYS-46: a `physics.sim_workers` count that the supplied pool does not run is noted (and
/// logged once per install, so once per world); 0, the default, or a count the pool runs, is not.
#[test]
fn a_sim_worker_count_a_supplied_pool_ignores_is_noted() {
    use euc_kernel::JobSystem;
    let plugin = |sim_workers| {
        PhysicsPlugin::new(PhysicsWorldDesc {
            sim_workers,
            ..PhysicsWorldDesc::default()
        })
    };
    let pool = JobSystem::new(3);
    let note = plugin(6).unrun_workers_note(&pool).expect("6 asked, 3 run");
    assert!(
        note.contains("physics.sim_workers is 6") && note.contains("3 workers"),
        "{note}"
    );
    assert_eq!(plugin(0).unrun_workers_note(&pool), None, "the default");
    assert_eq!(
        plugin(3).unrun_workers_note(&pool),
        None,
        "the count it runs"
    );
}
