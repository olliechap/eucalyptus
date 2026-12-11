//! Fixtures: a seeded synthetic world for tests that need a populated ECS world.
//!
//! The world is a function of the seed and the description only. Its components are reflected,
//! so [`state_hash`] and ECS snapshots see them.

use euc_ecs::{Component, SystemDesc, World, WorldDesc};
use euc_math::{Rng, StreamId};
use serde::{Deserialize, Serialize};

/// Where an entity is, in metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Position(pub [f32; 3]);
impl Component for Position {}

/// Metres per second. The `fixtures.drift` system moves [`Position`] by it every tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Velocity(pub [f32; 3]);
impl Component for Velocity {}

/// Kilograms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mass(pub f32);
impl Component for Mass {}

/// What [`seeded_world`] builds.
#[derive(Clone, Debug, PartialEq)]
pub struct SyntheticWorldDesc {
    pub entities: u32,
    /// Share of entities that get a [`Velocity`], 0 to 1.
    pub moving: f32,
    /// Entities start inside a cube this many metres across, centred on the origin.
    pub extent_m: f32,
    /// Ticks per simulated second, for the drift system.
    pub tick_hz: u32,
}

impl Default for SyntheticWorldDesc {
    fn default() -> Self {
        Self {
            entities: 1000,
            moving: 0.5,
            extent_m: 100.0,
            tick_hz: 60,
        }
    }
}

/// The component names [`seeded_world`] registers, in registration order.
pub const COMPONENTS: [&str; 3] = ["Position", "Velocity", "Mass"];

/// A headless world with `desc.entities` entities placed and weighted from `seed`, and a
/// `fixtures.drift` system. The same seed and description give the same world every time.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn seeded_world(seed: u64, desc: &SyntheticWorldDesc) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Position>(COMPONENTS[0]);
    world.register_reflected::<Velocity>(COMPONENTS[1]);
    world.register_reflected::<Mass>(COMPONENTS[2]);
    let mut rng = Rng::stream(seed, StreamId::from_name("euc_verify_harness.fixtures"));
    let half = desc.extent_m * 0.5;
    let coordinate = |rng: &mut Rng| rng.f32() * desc.extent_m - half;
    for _ in 0..desc.entities {
        let entity = world.spawn();
        let position = [
            coordinate(&mut rng),
            coordinate(&mut rng),
            coordinate(&mut rng),
        ];
        let _ = world.insert(entity, Position(position));
        let _ = world.insert(entity, Mass(1.0 + rng.f32() * 99.0));
        if rng.f32() < desc.moving {
            let speed = |rng: &mut Rng| rng.f32() * 4.0 - 2.0;
            let velocity = [speed(&mut rng), speed(&mut rng), speed(&mut rng)];
            let _ = world.insert(entity, Velocity(velocity));
        }
    }
    let dt = 1.0 / desc.tick_hz.max(1) as f32;
    world.add_system_with(
        SystemDesc {
            name: "fixtures.drift",
            reads: &["Velocity"],
            writes: &["Position"],
        },
        move |world: &mut World| {
            for entity in world.entities_with_both::<Position, Velocity>() {
                let Some(velocity) = world.get::<Velocity>(entity).map(|v| v.0) else {
                    continue;
                };
                if let Some(position) = world.get_mut::<Position>(entity) {
                    for (axis, speed) in position.0.iter_mut().zip(velocity) {
                        *axis += speed * dt;
                    }
                }
            }
        },
    );
    world
}

/// The world's state hash, `World::state_hash` (ECS-24): FNV-1a over its state view, the
/// snapshot without cosmetic components. Equal hashes mean equal simulation state. Zero when
/// the world cannot be snapshotted.
pub fn state_hash(world: &World) -> u64 {
    world.state_hash().unwrap_or(0)
}

/// FNV-1a, 64 bit.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use super::*;

    #[test]
    fn the_world_follows_its_description() {
        let desc = SyntheticWorldDesc {
            entities: 2000,
            moving: 0.25,
            extent_m: 10.0,
            tick_hz: 4,
        };
        let mut world = seeded_world(3, &desc);
        let all = world.entities_with::<Position>();
        assert_eq!(all.len(), 2000);
        assert_eq!(world.entities_with::<Mass>().len(), 2000);
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for &entity in &all {
            let position = world.get::<Position>(entity).unwrap().0;
            for axis in 0..3 {
                assert!((-5.0..=5.0).contains(&position[axis]), "{position:?}");
                low[axis] = low[axis].min(position[axis]);
                high[axis] = high[axis].max(position[axis]);
            }
            let mass = world.get::<Mass>(entity).unwrap().0;
            assert!((1.0..=100.0).contains(&mass), "{mass}");
        }
        // The cube is filled on both sides of the origin.
        for axis in 0..3 {
            assert!(low[axis] < -4.0 && high[axis] > 4.0, "{low:?} {high:?}");
        }
        let masses: Vec<f32> = all
            .iter()
            .map(|&e| world.get::<Mass>(e).unwrap().0)
            .collect();
        assert!(masses.iter().any(|m| *m > 90.0) && masses.iter().any(|m| *m < 10.0));
        let moving = world.entities_with::<Velocity>();
        // A quarter moves, give or take the draw.
        assert!((400..600).contains(&moving.len()), "{}", moving.len());
        let before: Vec<([f32; 3], [f32; 3])> = moving
            .iter()
            .map(|&e| {
                let velocity = world.get::<Velocity>(e).unwrap().0;
                assert!(
                    velocity.iter().all(|v| (-2.0..=2.0).contains(v)),
                    "{velocity:?}"
                );
                (world.get::<Position>(e).unwrap().0, velocity)
            })
            .collect();
        assert!(before.iter().any(|(_, v)| v[0] < -1.5));
        assert!(before.iter().any(|(_, v)| v[0] > 1.5));
        // One tick at 4 Hz moves each mover by a quarter of its velocity.
        world.run_fixed_ticks(1);
        for (&entity, (position, velocity)) in moving.iter().zip(&before) {
            let now = world.get::<Position>(entity).unwrap().0;
            for axis in 0..3 {
                let expected = position[axis] + velocity[axis] * 0.25;
                assert!((now[axis] - expected).abs() < 1e-5, "{now:?} {expected}");
            }
        }
        // Every component is reflected, so snapshots and state hashes see it.
        let snapshot = world.snapshot_ron().unwrap();
        for name in COMPONENTS {
            assert!(snapshot.contains(name), "{name} is not in the snapshot");
        }
        assert_eq!(
            seeded_world(
                3,
                &SyntheticWorldDesc {
                    moving: 0.0,
                    ..desc.clone()
                }
            )
            .entities_with::<Velocity>()
            .len(),
            0
        );
        assert_eq!(
            seeded_world(
                3,
                &SyntheticWorldDesc {
                    moving: 1.0,
                    ..desc
                }
            )
            .entities_with::<Velocity>()
            .len(),
            2000
        );
    }

    #[test]
    fn the_same_seed_gives_the_same_world_and_ticks() {
        let desc = SyntheticWorldDesc {
            entities: 200,
            ..SyntheticWorldDesc::default()
        };
        let mut a = seeded_world(7, &desc);
        let mut b = seeded_world(7, &desc);
        let other = seeded_world(8, &desc);
        assert_eq!(a.alive_count(), 200);
        assert_eq!(state_hash(&a), state_hash(&b));
        assert_ne!(state_hash(&a), state_hash(&other));
        let before = state_hash(&a);
        a.run_fixed_ticks(10);
        b.run_fixed_ticks(10);
        assert_eq!(state_hash(&a), state_hash(&b));
        assert_ne!(state_hash(&a), before, "drift moved something");
    }
}
