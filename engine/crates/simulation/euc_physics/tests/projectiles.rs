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

/// The spec's `sweep_projectiles` budget row: 2,000 projectiles against a scene of walls.
#[test]
#[ignore = "a benchmark"]
fn bench_projectile_sweeps() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = thin_walls(50);
    let q = world.query();
    let batch = volley(2_000, 900.0, 0.02);
    let mut out = Vec::with_capacity(batch.len());
    measure("euc_physics::bench_projectile_sweeps", || {
        q.sweep_projectiles(&batch, &QueryFilter::default(), &mut out);
        out.len()
    });
}
