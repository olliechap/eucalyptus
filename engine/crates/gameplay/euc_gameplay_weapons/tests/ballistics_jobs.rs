//! Ballistics runs its batched sweep on the simulation's jobs when they have workers (PHYS-36):
//! every fate is the same as the inline batch's, at any worker count.

use euc_ecs::{World, WorldDesc};
use euc_gameplay::ShotPasses;
use euc_gameplay_weapons::*;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

const DT: f32 = 1.0 / 60.0;

/// A deterministic stream in [0, 1).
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

/// A ground slab and an 8 × 8 grid of blocks, with `workers` simulation workers.
fn scene(workers: usize) -> World {
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let mut fixed = |at: WorldPos, half: Vec3| {
        let body = physics.create_body(&BodyDesc::fixed(at)).unwrap();
        physics
            .attach_collider(body, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
    };
    fixed(wp(0.0, -0.5, 0.0), Vec3::new(100.0, 0.5, 100.0));
    for gx in 0..8 {
        for gz in 0..8 {
            let h = 4.0 + f64::from(gx * 8 + gz) % 7.0 * 3.0;
            fixed(
                wp(
                    f64::from(gx) * 20.0 - 70.0,
                    h / 2.0,
                    f64::from(gz) * 20.0 - 70.0,
                ),
                Vec3::new(5.0, h as f32 / 2.0, 5.0),
            );
        }
    }
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(physics);
    world.insert_resource(SimJobs::new(workers));
    world
}

/// 500 shots from street level, half points and half 2 cm balls, some falling short.
fn shots(world: &mut World) -> Vec<(euc_ecs::Entity, ProjectileShot)> {
    let mut rng = Lcg(0x0b01_1e75);
    (0..500u32)
        .map(|i| {
            let owner = world.spawn();
            let yaw = rng.next() * std::f32::consts::TAU;
            let pitch = (rng.next() - 0.5) * 0.6;
            let speed = 100.0 + 800.0 * rng.next();
            let shot = ProjectileShot {
                weapon: owner,
                owner,
                def: WeaponId(0),
                shot_seq: i,
                pellet: 0,
                position: wp(
                    f64::from(rng.next() - 0.5) * 150.0,
                    1.5,
                    f64::from(i % 8) * 20.0 - 60.0,
                ),
                velocity: Vec3::new(yaw.cos(), pitch, yaw.sin()) * speed,
                radius: if i % 2 == 0 { 0.0 } else { 0.02 },
                gravity: Vec3::new(0.0, -9.81, 0.0),
                drag: 0.01,
                ticks_left: 3,
                travelled: 0.0,
                passes: ShotPasses {
                    shooter: owner,
                    mount: None,
                    seen: None,
                },
            };
            (owner, shot)
        })
        .collect()
}

#[test]
fn projectile_fates_are_the_same_on_jobs() {
    let mut reference = Vec::new();
    for workers in [0, 1, 3, 13] {
        let mut world = scene(workers);
        let shots = shots(&mut world);
        let mut fates = Vec::new();
        fly_projectiles(&world, DT, &shots, &mut fates);
        assert_eq!(fates.len(), shots.len());
        if workers == 0 {
            let hits = fates
                .iter()
                .filter(|f| matches!(f, ProjectileFate::Hit { .. }))
                .count();
            assert!(hits > 50 && hits < 450, "{hits} of 500 hit");
            reference = fates;
        } else {
            assert_eq!(fates, reference, "{workers} workers");
        }
    }
}
