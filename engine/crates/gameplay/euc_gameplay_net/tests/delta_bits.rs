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
        // Raw `f32` fields: owner only; the params sent once (GAME-53).
        ("NetSprintParams", false),
        ("NetSprint", false),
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
        // Two integers: 0 bits a tick while unchanged (NETC-41).
        ("NetTeleport", true),
        // Quantised: the flow that carries a pawn (GAME-71).
        ("NetCarried", true),
        // Raw `f32` and varint fields; sent once.
        ("NetSightBlocker", false),
    ];
    expected.sort_unstable();
    assert_eq!(got, expected);
}

// ---------- Both paths on the real components (TRAN-22 review, R5) ----------

use euc_math::{Rng, StreamId};
use euc_transport::{BitError, BitReader, BitWriter, NetCodec};

const CASES: usize = 2_000;

/// What a path wrote, and the bits it left unread in each encoding.
type Outcome = Result<(Vec<u8>, u64, u64, u64), BitError>;

fn by_value<T: NetCodec>(base: &[u8], target: &[u8]) -> Outcome {
    let mut buf = vec![0u8; (T::MAX_DELTA_BITS as usize).div_ceil(8) + 8];
    let (mut rb, mut rt) = (BitReader::new(base), BitReader::new(target));
    let mut w = BitWriter::new(&mut buf);
    let b = T::decode(&mut rb)?;
    let t = T::decode(&mut rt)?;
    t.encode_delta(&b, &mut w)?;
    let bits = w.bits_written();
    buf.truncate((bits as usize).div_ceil(8));
    Ok((buf, bits, rb.bits_remaining(), rt.bits_remaining()))
}

fn by_bits<T: NetCodec>(base: &[u8], target: &[u8]) -> Outcome {
    let mut buf = vec![0u8; (T::MAX_DELTA_BITS as usize).div_ceil(8) + 8];
    let (mut rb, mut rt) = (BitReader::new(base), BitReader::new(target));
    let mut w = BitWriter::new(&mut buf);
    T::encode_delta_bits(&mut rb, &mut rt, &mut w)?;
    let bits = w.bits_written();
    buf.truncate((bits as usize).div_ceil(8));
    Ok((buf, bits, rb.bits_remaining(), rt.bits_remaining()))
}

fn same<T: NetCodec>(name: &str, base: &[u8], target: &[u8]) -> bool {
    let (value, bits) = (by_value::<T>(base, target), by_bits::<T>(base, target));
    assert_eq!(
        value, bits,
        "{name}: by value, then from bits, for base {base:02x?} and target {target:02x?}"
    );
    value.is_ok()
}

fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.next_u32() as u8).collect()
}

/// Both paths over random bit strings of `MAX_BITS`, valid and invalid, one-bit flips and
/// encodings cut short: the same bytes, bit counts and unread bits, or the same error.
fn agree<T: NetCodec>(name: &str) {
    assert!(T::DELTA_BITS, "{name}: {}", T::DELTA_BITS_WHY);
    let mut rng = Rng::stream(22, StreamId::from_name(name));
    let len = (T::MAX_BITS as usize).div_ceil(8);
    let valid = |rng: &mut Rng| loop {
        let bytes = random_bytes(rng, len);
        if T::decode(&mut BitReader::new(&bytes)).is_ok() {
            return bytes;
        }
    };
    let mut decoded = 0;
    for case in 0..CASES {
        let (base, target) = (valid(&mut rng), valid(&mut rng));
        assert!(same::<T>(name, &base, &target));
        assert!(same::<T>(name, &base, &base));
        let mut one = base.clone();
        let bit = rng.range_u32(0..T::MAX_BITS) as usize;
        one[bit / 8] ^= 1 << (bit % 8);
        same::<T>(name, &base, &one);
        same::<T>(name, &one, &base);
        let (a, b) = (random_bytes(&mut rng, len), random_bytes(&mut rng, len));
        decoded += usize::from(same::<T>(name, &a, &b));
        same::<T>(name, &base, &b);
        same::<T>(name, &a, &target);
        if case % 16 == 0 {
            let cut = rng.range_u32(0..len as u32) as usize;
            same::<T>(name, &base[..cut], &target);
            same::<T>(name, &base, &target[..cut]);
        }
    }
    let _ = decoded;
}

#[test]
fn the_opted_in_components_write_the_same_bits_by_either_path() {
    agree::<euc_gameplay_net::NetPawn>("NetPawn");
    agree::<euc_gameplay_net::NetAimStance>("NetAimStance");
    agree::<euc_gameplay_net::NetProjectile>("NetProjectile");
    agree::<euc_gameplay_net::NetLoadout>("NetLoadout");
    agree::<euc_gameplay_net::NetCarried>("NetCarried");
    agree::<euc_netcode::SpawnKey>("SpawnKey");
}

/// GAME-53 adds `NetSprintParams` and `NetSprint`, which moves the registry's `schema_hash`:
/// `Hello` carries it, so a build from before GAME-53 and one after it refuse each other with
/// `SchemaMismatch` (replication's `hello_rules_on_the_client` and `hello_rules_on_the_server`
/// prove the refusal on the wire). The class table is the game's and does not move.
#[test]
fn the_sprint_mirrors_move_the_schema_hash() {
    /// `schema_hash` of this registry at 97c362d (before GAME-53).
    const BEFORE_GAME_53: u64 = 0x97c3_62d6_996e_446e;
    let mut builder = ReplicationRegistryBuilder::default();
    GameplayNetPlugin::register_replication(&mut builder).unwrap();
    let mut world = World::new(WorldDesc::default());
    let registry = builder.finish(&mut world).unwrap();
    assert_ne!(registry.schema_hash(), BEFORE_GAME_53);
    match registry.check_remote(BEFORE_GAME_53, registry.class_table_hash()) {
        Err(euc_replication::ReplicationError::SchemaMismatch { local, remote }) => {
            assert_eq!((local, remote), (registry.schema_hash(), BEFORE_GAME_53));
        }
        other => panic!("a build from before GAME-53 was not refused: {other:?}"),
    }
}

/// The gameplay registry with networked animation's types, as a game that networks animation
/// registers it: `GameplayNetPlugin`'s, then `NetAnimPlugin`'s.
fn anim_registry_hash(before_anim_26: bool) -> (u64, u64) {
    let mut builder = ReplicationRegistryBuilder::default();
    GameplayNetPlugin::register_replication(&mut builder).unwrap();
    if before_anim_26 {
        builder.register::<euc_gameplay_net::NetAnim>().unwrap();
        builder
            .register::<euc_gameplay_net::NetAnimMotion>()
            .unwrap();
        builder
            .register::<euc_gameplay_net::NetAnimGraph>()
            .unwrap();
    } else {
        euc_gameplay_net::NetAnimPlugin::register_replication(&mut builder).unwrap();
    }
    let mut world = World::new(WorldDesc::default());
    let registry = builder.finish(&mut world).unwrap();
    (registry.schema_hash(), registry.class_table_hash())
}

/// ANIM-26 adds `NetMotionWarp` and `NetRiderSeat` to `NetAnimPlugin`'s types, which moves the
/// animation registry's `schema_hash` (the gameplay registry without animation does not move):
/// a build from before ANIM-26 and one after it refuse each other with `SchemaMismatch`.
#[test]
fn the_mount_and_warp_mirrors_move_the_anim_schema_hash() {
    /// `schema_hash` of this registry without ANIM-26's types. NETC-41 adds `NetTeleport` to
    /// gameplay's registry, which moves it: 0x504d_5543_e78f_f7a5 before NETC-41 (at 50869615).
    /// REPL-25's schema encoding 3 and `owner_exact` mirrors moved it from 0xad25_6ae8_d2c6_3626,
    /// and GAME-69 and GAME-71 (two modes, the swim params, `thrown_left`, `NetCarried`) from
    /// 0xd2d4_50bf_a1d5_2828, and PHYS-37 (three contact fields in `NetMovementParams`) from
    /// 0x5a64_e5bf_3dfd_1e6e.
    const BEFORE_ANIM_26: u64 = 0x0812_6834_c40e_2cfc;
    let (old, _) = anim_registry_hash(true);
    let (new, classes) = anim_registry_hash(false);
    println!("before {old:#018x}, after {new:#018x}");
    assert_eq!(old, BEFORE_ANIM_26, "the registry before ANIM-26 moved");
    assert_ne!(new, old);
    // ANIM-26's registry (`NetMotionWarp` and `NetRiderSeat`): any later change to the animation
    // wire is a deliberate edit of this value.
    // NETC-41's `NetTeleport` moved it from 0xfded_86c9_d4f1_7b2b, and REPL-25 (schema
    // encoding 3, `owner_exact` mirrors) from 0x8769_c41b_95dd_b79f, and
    // GAME-69 and GAME-71 from 0xba32_a58c_eeeb_60a9, and PHYS-37 from 0x9c54_27ad_5b2f_f43a.
    assert_eq!(
        new, 0xd91b_3c55_0f24_1990,
        "the registry after ANIM-26 moved"
    );
    let mut builder = ReplicationRegistryBuilder::default();
    GameplayNetPlugin::register_replication(&mut builder).unwrap();
    euc_gameplay_net::NetAnimPlugin::register_replication(&mut builder).unwrap();
    let mut world = World::new(WorldDesc::default());
    let registry = builder.finish(&mut world).unwrap();
    assert_eq!(registry.class_table_hash(), classes);
    match registry.check_remote(BEFORE_ANIM_26, classes) {
        Err(euc_replication::ReplicationError::SchemaMismatch { local, remote }) => {
            assert_eq!((local, remote), (new, BEFORE_ANIM_26));
        }
        other => panic!("a build from before ANIM-26 was not refused: {other:?}"),
    }
}
