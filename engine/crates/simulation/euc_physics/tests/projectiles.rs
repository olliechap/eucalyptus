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
    for workers in [0, 1, 3] {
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

/// The spec's `sweep_projectiles` budget row: 2,000 projectiles, ball and point, against city
/// statics and dynamics, on kernel jobs with a worker per core. The serial batch's median is
/// printed too.
#[test]
#[ignore = "a benchmark"]
fn bench_projectile_sweeps() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = city();
    let q = world.query();
    let batch = city_volley(2_000);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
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
