//! Which of the module's replicated components write their deltas from two encodings' bits,
//! without decoding them (TRAN-22). The send path's cost at scale rests on the pawn's; this
//! list is the record of the rest. Changing a component so that it gains or loses the bitwise
//! path changes this test.

use euc_ecs::{World, WorldDesc};
use euc_gameplay_net::GameplayNetPlugin;
use euc_replication::ReplicationRegistryBuilder;

#[test]
fn the_registered_components_and_their_delta_paths() {
    let mut builder = ReplicationRegistryBuilder::default();
    GameplayNetPlugin::register_replication(&mut builder).unwrap();
    let mut world = World::new(WorldDesc::default());
    let registry = builder.finish(&mut world).unwrap();
    let mut got: Vec<(&str, bool)> = registry
        .components()
        .map(|c| (c.name.rsplit("::").next().unwrap_or(c.name), c.delta_bits))
        .collect();
    got.sort_unstable();
    let mut expected = [
        // Ranged floats, an enum and flags: every tick, for every pawn in view.
        ("NetPawn", true),
        // Raw `f32` fields: owner only.
        ("NetPawnMotion", false),
        ("NetAimStance", true),
        // Raw `f32` fields; sent once.
        ("NetPawnRig", false),
        ("NetMovementParams", false),
        // `NetEntity` is not yet one word (TRAN-22 review, N3).
        ("NetWeaponBinding", false),
        // A varint.
        ("NetWeaponSeed", false),
        // Owner only; its `fired` history is an `i64`, a varint.
        ("NetWeapon", false),
        ("NetLoadout", true),
        ("NetProjectile", true),
        ("NetProjectileSpec", false),
        ("SpawnKey", true),
        // Raw `f32` and varint fields; sent once.
        ("NetSightBlocker", false),
    ];
    expected.sort_unstable();
    assert_eq!(got, expected);
}
