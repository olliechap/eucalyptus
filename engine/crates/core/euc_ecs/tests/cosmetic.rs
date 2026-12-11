//! ECS-24: cosmetic components stay in snapshots and out of the state view and state hash.

use euc_ecs::{Component, World, WorldDesc};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// Simulation state, through serde.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Position(i32);
impl Component for Position {}

/// Presentation state, through serde: a camera's lag, moved by frame times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Lag {
    smoothed: f32,
}
impl Component for Lag {}

/// Presentation state, through reflection.
#[derive(Clone, Debug, PartialEq, Reflect)]
struct Shake {
    phase: f32,
}
impl Component for Shake {}

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Position>("test::Position");
    world.register_reflected_cosmetic::<Lag>("test::Lag");
    world.register_reflect_cosmetic::<Shake>();
    world
}

fn populated(lag: f32, shake: f32, position: i32) -> World {
    let mut world = world();
    let e = world.spawn();
    world.insert(e, Position(position)).unwrap();
    world.insert(e, Lag { smoothed: lag }).unwrap();
    world.insert(e, Shake { phase: shake }).unwrap();
    world
}

#[test]
fn cosmetic_components_are_named() {
    let world = world();
    assert!(world.is_cosmetic("test::Lag"));
    assert!(world.is_cosmetic("cosmetic::Shake"));
    assert!(!world.is_cosmetic("test::Position"));
    assert_eq!(
        world.cosmetic_names().collect::<Vec<_>>(),
        ["test::Lag", "cosmetic::Shake"]
    );
}

#[test]
fn a_cosmetic_component_round_trips_through_a_snapshot() {
    let world = populated(0.25, 1.5, 7);
    let text = world.snapshot_ron().unwrap();
    assert!(
        text.contains("test::Lag") && text.contains("cosmetic::Shake"),
        "{text}"
    );
    let mut restored = self::world();
    restored.restore_ron(&text).unwrap();
    let e = restored.entities().next().unwrap();
    assert_eq!(restored.get::<Lag>(e), Some(&Lag { smoothed: 0.25 }));
    assert_eq!(restored.get::<Shake>(e), Some(&Shake { phase: 1.5 }));
    assert_eq!(restored.get::<Position>(e), Some(&Position(7)));
    assert_eq!(restored.snapshot_ron().unwrap(), text);
}

#[test]
fn worlds_that_differ_only_in_cosmetic_components_hash_the_same() {
    let (a, b) = (populated(0.25, 1.5, 7), populated(0.75, -3.0, 7));
    assert_ne!(a.snapshot_ron().unwrap(), b.snapshot_ron().unwrap());
    assert_eq!(a.state_view_ron().unwrap(), b.state_view_ron().unwrap());
    assert_eq!(a.state_hash().unwrap(), b.state_hash().unwrap());
    let view = a.state_view_ron().unwrap();
    assert!(
        !view.contains("test::Lag") && !view.contains("cosmetic::Shake"),
        "{view}"
    );
    // A cosmetic component on one world only hashes the same too.
    let mut bare = world();
    let e = bare.spawn();
    bare.insert(e, Position(7)).unwrap();
    assert_eq!(bare.state_hash().unwrap(), a.state_hash().unwrap());
}

#[test]
fn a_non_cosmetic_difference_still_diverges() {
    let (a, b) = (populated(0.25, 1.5, 7), populated(0.25, 1.5, 8));
    assert_ne!(a.state_hash().unwrap(), b.state_hash().unwrap());
}

#[test]
fn without_cosmetic_components_the_view_is_the_snapshot() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Position>("test::Position");
    let e = world.spawn();
    world.insert(e, Position(3)).unwrap();
    let text = world.snapshot_ron().unwrap();
    assert_eq!(world.state_view_ron().unwrap(), text);
    // FNV-1a 64 over the text: the hash agent sessions gave before ECS-24.
    let fnv = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    assert_eq!(world.state_hash().unwrap(), fnv);
}
